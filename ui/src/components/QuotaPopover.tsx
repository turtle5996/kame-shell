import { useEffect, useRef, useState, type RefObject } from "react";
import type { Node } from "../types";
import { loadQuotas, useQuotas } from "../useQuotas";
import { SettingsIcon } from "./Icons";
import { QuotaControls, QuotaList, QuotaModeToggle } from "./QuotaList";

interface Props {
  nodes: Node[];
  /** Server that is shown first. */
  initialNodeId?: string;
  online: boolean;
  /** The button that toggles this popover; it gets the focus back. */
  trigger: RefObject<HTMLButtonElement | null>;
  onClose: () => void;
  onUsage: () => void;
  onProviders: (nodeId?: string) => void;
}

/** The quotas of every AI, right above the status bar. */
export function QuotaPopover({
  nodes,
  initialNodeId,
  online,
  trigger,
  onClose,
  onUsage,
  onProviders,
}: Props) {
  const root = useRef<HTMLDivElement>(null);
  const [chosen, setChosen] = useState<string>();
  // The chosen server may be deleted while it is showing.
  const nodeId = (nodes.find((n) => n.id === chosen) ?? nodes.find((n) => n.id === initialNodeId) ?? nodes[0])?.id;
  const quotas = useQuotas(nodeId);

  useEffect(() => {
    if (nodeId && online) loadQuotas(nodeId, 15_000);
  }, [nodeId, online]);

  useEffect(() => root.current?.focus({ preventScroll: true }), []);

  useEffect(() => {
    const onPointer = (e: PointerEvent) => {
      const target = e.target as globalThis.Node;
      if (!root.current?.contains(target) && !trigger.current?.contains(target)) onClose();
    };
    // Capture phase, so Escape closes the popover before it can leave the workspace.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      onClose();
      trigger.current?.focus();
    };
    // Clicks inside a frame only show as the focus moving there.
    const onBlur = () => {
      if (document.activeElement instanceof HTMLIFrameElement) onClose();
    };
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", onBlur);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", onBlur);
    };
  }, [trigger, onClose]);

  /** The settings return the focus to whatever has it now. */
  const leaveTo = (open: () => void) => {
    trigger.current?.focus();
    onClose();
    open();
  };

  return (
    <div
      ref={root}
      role="dialog"
      aria-label="사용량"
      tabIndex={-1}
      className="absolute right-0 bottom-full z-30 mb-3 flex max-h-[min(36rem,calc(100vh-5rem))] w-96 max-w-[calc(100vw-2rem)] flex-col overflow-hidden rounded-xl border border-line bg-panel text-[13px] text-text shadow-2xl shadow-black/60 outline-none"
    >
      <header className="flex shrink-0 items-center gap-1.5 border-b border-line py-2 pr-2 pl-4">
        <h2 className="mr-auto shrink-0 font-semibold">사용량</h2>
        <QuotaModeToggle />
        <QuotaControls nodes={nodes} nodeId={nodeId} quotas={quotas} online={online} onSelect={setChosen} />
        <button
          type="button"
          aria-label="사용량 설정"
          title="설정 → 통계 및 사용량"
          onClick={() => leaveTo(onUsage)}
          className="grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-line hover:text-text"
        >
          <SettingsIcon size={14} />
        </button>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <QuotaList nodeId={nodeId} quotas={quotas} online={online} />
      </div>
      <footer className="shrink-0 border-t border-line p-1.5">
        {(
          [
            ["사용량 세부 정보 및 기록", onUsage],
            ["AI 프로바이더 관리...", () => onProviders(nodeId)],
          ] as const
        ).map(([label, open]) => (
          <button
            key={label}
            type="button"
            onClick={() => leaveTo(open)}
            className="flex w-full items-center justify-between rounded-md px-2.5 py-1.5 text-left text-xs text-muted hover:bg-raised hover:text-text"
          >
            {label}
            <span aria-hidden>&gt;</span>
          </button>
        ))}
      </footer>
    </div>
  );
}
