import { invoke, isTauri } from "@tauri-apps/api/core";
import { useEffect, useRef } from "react";
import { onEvent } from "./api";
import { getPreferences } from "./preferences";

/** Shows the AI's virtual cursor, when its input lands on this computer. */
export function usePointerBridge(machineNodeId: string | null | undefined) {
  const machine = useRef(machineNodeId);
  machine.current = machineNodeId;
  useEffect(() => {
    if (!isTauri()) return;
    return onEvent((event) => {
      if (event.type !== "computer.pointer" || !machine.current || event.data.node_id !== machine.current) return;
      const { pointerEnabled, pointerShape } = getPreferences();
      if (!pointerEnabled) return;
      void invoke("pointer_show", { payload: { ...event.data, shape: pointerShape } }).catch(() => {});
    });
  }, []);
}
