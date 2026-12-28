import { invoke, isTauri } from "@tauri-apps/api/core";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { getConnectionInfo, onConnectionChange, onEvent } from "./api";
import { getPreferences } from "./preferences";
import type { ClientEvent, ComputerPointer } from "./types";

/** The same action told by both servers is drawn once. */
const ECHO_MS = 1500;
const RETRY_MS = 5000;

/** Draws one action of the AI's input on this computer's screen. */
export function showPointer(data: ComputerPointer): Promise<void> {
  return invoke("pointer_show", { payload: { ...data, shape: getPreferences().pointerShape } });
}

/** Shows the AI's virtual cursor, when its input lands on this computer. */
export function usePointerBridge(machineNodeId: string | null | undefined) {
  const machine = useRef(machineNodeId);
  machine.current = machineNodeId;
  const info = useSyncExternalStore(onConnectionChange, getConnectionInfo);
  const seen = useRef({ key: "", local: false, at: 0 });
  const show = useRef((event: ClientEvent, nodeId: string | null | undefined, local: boolean) => {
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
    let closed = false;
    const open = () => {
      socket = new WebSocket(`${url.replace(/^http/, "ws")}/ws/client?${new URLSearchParams({ token })}`);
      socket.onmessage = (frame) => show.current(JSON.parse(frame.data) as ClientEvent, ownId, true);
      socket.onclose = () => {
        if (!closed) timer = window.setTimeout(open, RETRY_MS);
      };
    };
    open();
    return () => {
      closed = true;
      clearTimeout(timer);
      socket.close();
    };
  }, [away, url, token, ownId]);
}
