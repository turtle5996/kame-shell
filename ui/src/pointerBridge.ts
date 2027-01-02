import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { CONNECT_TIMEOUT_MS, getConnectionInfo, onConnectionChange, onEvent, request } from "./api";
import { getPreferences } from "./preferences";
import type { ClientEvent, ComputerPointer, ComputerStatus } from "./types";

/** The same action told by both servers is drawn once. */
const ECHO_MS = 1500;
const RETRY_MS = 5000;
/** A task silent for this long has ended unseen, as `TASK_SILENCE` in `pointer.rs`. */
const TASK_SILENCE_MS = 330_000;

/** Draws one action of the AI's input on this computer's screen. */
export function showPointer(data: ComputerPointer): Promise<void> {
  return invoke("pointer_show", { payload: { ...data, shape: getPreferences().pointerShape } });
}

/** One after another, so that an older status does not overtake a newer one. */
let statusShown: Promise<unknown> = Promise.resolve();

export function showNotch(notch: import("./types").DirectCuNotch | null) {
  if (isTauri()) showStatus({ notch });
}

function showStatus(payload: ComputerStatus | { notch: import("./types").DirectCuNotch | null }) {
  statusShown = statusShown
    .then(() => invoke("pointer_status", { payload }))
    .catch((e) => console.error("pointer_status failed", e));
}

/** A computer task on this computer, and the server that runs it. */
interface Task {
  local: boolean;
  server: { url: string; token: string };
  nodeId: string;
}

/** A computer task's request for approval, or how it ended. */
export interface ComputerApproval {
  id: string;
  nodeId: string;
  prompt: string;
  /** Closes the result of a task that has ended; there is nothing to approve then. */
  dismiss?: () => void;
  answer: (action: "approve" | "reject") => Promise<void>;
}

export type TaskControl = () => (() => Promise<void>) | null;

/** Shows the AI's virtual cursor, when its input lands on this computer. */
export function usePointerBridge(machineNodeId: string | null | undefined, online: boolean, control?: { current: TaskControl | null }): ComputerApproval[] {
  const [pending, setPending] = useState<(Task & { id: string; prompt: string; terminal?: boolean })[]>([]);
  const machine = useRef(machineNodeId);
  machine.current = machineNodeId;
  const info = useSyncExternalStore(onConnectionChange, getConnectionInfo);
  const serverUrl = info?.url;
  useEffect(() => {
    // The approvals of a server that is gone, or no longer the one in use, cannot be given.
    setPending((items) => items.filter((item) => item.local || (online && item.server.url === serverUrl)));
  }, [online, serverUrl]);
  const seen = useRef({ key: "", local: false, at: 0 });
  /** The tasks on this computer: at most one of its own server and one of another. */
  const tasks = useRef(new Map<boolean, Task & { status: ComputerStatus; at: number }>());
  const follow = useRef((data: ComputerStatus, local: boolean) => {
    if (data.state === "running" || data.state === "confirming") {
      const info = getConnectionInfo();
      if (info) {
        const server = local
          ? { url: info.local_url, token: info.local_token }
          : { url: info.url, token: info.token };
        tasks.current.set(local, { local, server, nodeId: data.node_id, status: data, at: Date.now() });
      }
    } else {
      tasks.current.delete(local);
      // The end of one server's task does not end the other's, which `Esc` must still stop.
      const other = tasks.current.get(!local);
      if (other && Date.now() - other.at < TASK_SILENCE_MS) return showStatus(other.status);
      tasks.current.clear();
    }
    showStatus(data);
  });
  const show = useRef((event: ClientEvent, nodeId: string | null | undefined, local: boolean) => {
    if (event.type === "computer.status") {
      const info = getConnectionInfo();
      const { node_id, state, approval_id, confirm_prompt, status_text } = event.data;
      if (info) {
        const server = local
          ? { url: info.local_url, token: info.local_token }
          : { url: info.url, token: info.token };
        setPending((items) => {
          const next = items.filter((item) => item.local !== local || item.nodeId !== node_id);
          if (state === "confirming" && approval_id && confirm_prompt) {
            next.push({ local, server, nodeId: node_id, id: approval_id, prompt: confirm_prompt });
          }
          if (state === "idle" && status_text) {
            next.push({ local, server, nodeId: node_id, id: `result-${local}-${node_id}`, prompt: status_text, terminal: true });
          }
          return next;
        });
      }
      // Shown even without the virtual cursor: it is how the user can stop the task.
      if (nodeId && event.data.node_id === nodeId) follow.current(event.data, local);
      return;
    }
    if (event.type !== "computer.pointer" || !nodeId || event.data.node_id !== nodeId) return;
    if (!getPreferences().pointerEnabled) return;
    const { action, x, y, text_preview } = event.data;
    const key = JSON.stringify([action, x, y, text_preview]);
    const now = Date.now();
    if (seen.current.key === key && seen.current.local !== local && now - seen.current.at < ECHO_MS) return;
    seen.current = { key, local, at: now };
    showPointer(event.data).catch((e) => console.error("pointer_show failed", e));
  });

  useEffect(() => {
    if (!isTauri()) return;
    return onEvent((event) => show.current(event, machine.current, false));
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    // `Esc` pressed twice on this computer.
    const off = listen("kame://computer-abort", () => {
      // Native Esc monitoring runs while a task is displayed. Fence locally even if the hub is offline.
      const info = getConnectionInfo();
      if (!info) return;
      const ownId = info.local_node_id ?? machine.current;
      if (ownId) {
        const local = { url: info.local_url, token: info.local_token };
        const path = `/nodes/${encodeURIComponent(ownId)}/computer-use/fence`;
        request(local, "POST", path, { reason: "local_esc" }).catch((e) => console.error("fence failed", e));
      }
      const abort = ({ server, nodeId }: Pick<Task, "server" | "nodeId">) => {
        const path = `/nodes/${encodeURIComponent(nodeId)}/computer/control`;
        request(server, "POST", path, { action: "abort" }).catch((e) => console.error("abort failed", e));
      };
      if (tasks.current.size > 0) tasks.current.forEach(abort);
      // The watcher outlives a reload of this page, which forgets the task.
      else if (machine.current) abort({ server: { url: info.url, token: info.token }, nodeId: machine.current });
    });
    return () => void off.then((f) => f());
  }, []);

  // While connected to another server, input asked for on this one (by an AI CLI
  // running here) is only told by this one.
  const away = Boolean(info && info.url !== info.local_url);
  const url = info?.local_url;
  const token = info?.local_token;
  const ownId = info?.local_node_id;
  useEffect(() => {
    if (!isTauri() || !away || !url || !token || !ownId) return;
    let socket: WebSocket;
    let timer: number | undefined;
    let connectTimer: number | undefined;
    let closed = false;
    const open = () => {
      socket = new WebSocket(`${url.replace(/^http/, "ws")}/ws/client?${new URLSearchParams({ token })}`);
      // One that hangs, as after sleep, is closed and so tried again.
      connectTimer = window.setTimeout(() => socket.close(), CONNECT_TIMEOUT_MS);
      socket.onopen = () => clearTimeout(connectTimer);
      socket.onmessage = (frame) => show.current(JSON.parse(frame.data) as ClientEvent, ownId, true);
      socket.onclose = () => {
        clearTimeout(connectTimer);
        if (!closed) setPending((items) => items.filter((item) => !item.local));
        if (!closed) timer = window.setTimeout(open, RETRY_MS);
      };
    };
    open();
    return () => {
      closed = true;
      clearTimeout(timer);
      clearTimeout(connectTimer);
      socket.close();
    };
  }, [away, url, token, ownId]);

  if (control) control.current = () => {
    const active = Array.from(tasks.current.values()).filter(
      (task) => task.nodeId === machine.current && Date.now() - task.at < TASK_SILENCE_MS,
    );
    if (!active.length) return null;
    return () => Promise.all(active.map(({ server, nodeId }) =>
      request(server, "POST", `/nodes/${encodeURIComponent(nodeId)}/computer/control`, { action: "abort" }),
    )).then(() => undefined);
  };
  return pending.map(({ nodeId, server, id, prompt, terminal }) => ({
    dismiss: terminal ? () => setPending((items) => items.filter((item) => item.id !== id)) : undefined,
    id, nodeId, prompt,
    answer: async (action: "approve" | "reject") => {
      const path = `/nodes/${encodeURIComponent(nodeId)}/computer/control`;
      await request(server, "POST", path, { action, approval_id: id });
      setPending((items) => items.filter((item) => item.id !== id));
    },
  }));
}
