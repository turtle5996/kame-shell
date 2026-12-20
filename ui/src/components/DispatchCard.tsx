import { useState } from "react";
import type { Dispatch } from "../useDispatches";
import { Markdown } from "./Markdown";
import { Chevron } from "./WorkerProgressCard";

const LABELS: Record<Dispatch["source"], string> = { ask: "외부 지시", voice: "음성 지시" };

function DispatchRow({ dispatch }: { dispatch: Dispatch }) {
  const [open, setOpen] = useState(false);
  const { source, prompt, reply, busy } = dispatch;
  return (
    <li>
      <button
        type="button"
        aria-expanded={open}
        disabled={!reply}
        onClick={() => setOpen(!open)}
        className="flex w-full min-w-0 items-center gap-2 px-3 py-1 text-left enabled:hover:bg-line/50"
      >
        <span
          className={`shrink-0 rounded-full border px-1.5 text-[10px] ${source === "voice" ? "border-shell/40 text-shell" : "border-line text-muted"}`}
        >
          {LABELS[source]}
        </span>
        <span className="min-w-0 flex-1 truncate" title={prompt}>
          {prompt}
        </span>
        <span className="shrink-0 text-muted">{busy ? "진행 중…" : reply !== undefined ? "완료" : "응답 없음"}</span>
        {reply && <Chevron open={open} />}
      </button>
      {open && reply && (
        <div className="mx-3 mb-1.5 max-h-60 overflow-y-auto rounded-md border border-line px-3 py-2 text-text">
          <Markdown content={reply} />
        </div>
      )}
    </li>
  );
}

/** What other AIs and voice calls asked for here, kept apart from the conversation. */
export function DispatchCard({ dispatches }: { dispatches: Dispatch[] }) {
  const [open, setOpen] = useState(false);
  if (dispatches.length === 0) return null;
  const busy = dispatches.filter((d) => d.busy).length;
  return (
    <section aria-label="외부·음성 지시" className="rounded-lg border border-line bg-raised text-xs text-muted">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex w-full items-center gap-2 rounded-lg px-3 py-1.5 text-left hover:bg-line/50"
      >
        <span className="min-w-0 truncate">
          외부·음성 지시 {dispatches.length}건{busy > 0 && <span className="text-shell"> · {busy}건 진행 중</span>}
        </span>
        <span className="ml-auto">
          <Chevron open={open} />
        </span>
      </button>
      {open && (
        <ul className="max-h-80 overflow-y-auto border-t border-line py-1">
          {dispatches.map((d) => (
            <DispatchRow key={d.id} dispatch={d} />
          ))}
        </ul>
      )}
    </section>
  );
}
