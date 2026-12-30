import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { CONNECT_TIMEOUT_MS, getConnectionInfo, onConnectionChange, onEvent, request } from "./api";
import { getPreferences } from "./preferences";
import type { ClientEvent, ComputerPointer, ComputerStatus } from "./types";

/** The same action told by both servers is drawn once. */
const ECHO_MS = 1500;
const RETRY_MS = 5000;

/** Draws one action of the AI's input on this computer's screen. */
export function showPointer(data: ComputerPointer): Promise<void> {
  return invoke("pointer_show", { payload: { ...data, shape: getPreferences().pointerShape } });
}

/** One after another, so that an older status does not overtake a newer one. */
let statusShown: Promise<unknown> = Promise.resolve();

function showStatus(payload: ComputerStatus) {
  statusShown = statusShown
    .then(() => invoke("pointer_status", { payload }))
    .catch((e) => console.error("pointer_status failed", e));
}

/** The computer task on this computer, and the server that runs it. */
interface Task {
  local: boolean;
  server: { url: string; token: string };
  nodeId: string;
}

/** Shows the AI's virtual cursor, when its input lands on this computer. */
export function usePointerBridge(machineNodeId: string | null | undefined) {
  const machine = useRef(machineNodeId);
  machine.current = machineNodeId;
  const info = useSyncExternalStore(onConnectionChange, getConnectionInfo);
  const seen = useRef({ key: "", local: false, at: 0 });
  const task = useRef<Task | null>(null);
  const follow = useRef((data: ComputerStatus, local: boolean) => {
    if (data.state === "running" || data.state === "confirming") {
      const info = getConnectionInfo();
      if (!info) return;
      const server = local
        ? { url: info.local_url, token: info.local_token }
        : { url: info.url, token: info.token };
      task.current = { local, server, nodeId: data.node_id };
    } else {
      // The end of another server's task does not end this one.
      if (task.current && task.current.local !== local) return;
      task.current = null;
    }
    showStatus(data);
  });
  const show = useRef((event: ClientEvent, nodeId: string | null | undefined, local: boolean) => {
    if (event.type === "computer.status") {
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
      if (!task.current) return;
      const { server, nodeId } = task.current;
      const path = `/nodes/${encodeURIComponent(nodeId)}/computer/control`;
      request(server, "POST", path, { action: "abort" }).catch((e) => console.error("abort failed", e));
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
}
