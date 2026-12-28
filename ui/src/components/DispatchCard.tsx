import { useState } from "react";
import type { Dispatch } from "../useDispatches";
import { Markdown } from "./Markdown";
import { Chevron } from "./WorkerProgressCard";

const LABELS: Record<Dispatch["source"], string> = { ask: "외부 지시", voice: "음성 지시" };

function DispatchRow({
  dispatch,
  onDelete,
}: {
  dispatch: Dispatch;
  onDelete?: (dispatch: Dispatch) => void;
}) {
  const [open, setOpen] = useState(false);
  const { source, prompt, reply, busy } = dispatch;
  return (
    <li className="group">
      <div className="flex w-full min-w-0 items-center pr-2 hover:bg-line/50">
        <button
          type="button"
          aria-expanded={open}
          disabled={!reply}
          onClick={() => setOpen(!open)}
          className="flex min-w-0 flex-1 items-center gap-2 px-3 py-1 text-left"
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
        {onDelete && !busy && (
          <button
            type="button"
            aria-label="지시 삭제"
            title="삭제"
            onClick={() => onDelete(dispatch)}
            className="shrink-0 rounded px-1 py-0.5 text-[11px] text-muted opacity-0 transition-opacity hover:text-danger focus:opacity-100 group-hover:opacity-100"
          >
            ✕
          </button>
        )}
      </div>
      {open && reply && (
        <div className="mx-3 mb-1.5 max-h-60 overflow-y-auto rounded-md border border-line px-3 py-2 text-text">
          <Markdown content={reply} />
        </div>
      )}
    </li>
  );
}

/** What other AIs and voice calls asked for here, kept apart from the conversation. */
export function DispatchCard({
  dispatches,
  onDelete,
  onClearAll,
}: {
  dispatches: Dispatch[];
  onDelete?: (dispatch: Dispatch) => void;
  onClearAll?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  if (dispatches.length === 0) return null;
  const busy = dispatches.filter((d) => d.busy).length;
  const deletable = dispatches.some((d) => !d.busy);
  return (
    <section aria-label="외부·음성 지시" className="rounded-lg border border-line bg-raised text-xs text-muted">
      <div className="flex w-full items-center gap-2 rounded-lg pr-2 hover:bg-line/50">
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
          className="flex min-w-0 flex-1 items-center gap-2 px-3 py-1.5 text-left"
        >
          <span className="min-w-0 truncate">
            외부·음성 지시 {dispatches.length}건{busy > 0 && <span className="text-shell"> · {busy}건 진행 중</span>}
          </span>
        </button>
        {onClearAll && deletable && (
          confirmClear ? (
            <span className="flex shrink-0 items-center gap-1 text-[11px]">
              <button
                type="button"
                onClick={() => setConfirmClear(false)}
                className="rounded px-1.5 py-0.5 text-muted hover:bg-line"
              >
                취소
              </button>
              <button
                type="button"
                onClick={() => {
                  setConfirmClear(false);
                  onClearAll();
                }}
                className="rounded px-1.5 py-0.5 text-danger hover:bg-line"
              >
                삭제
              </button>
            </span>
          ) : (
            <button
              type="button"
              onClick={() => setConfirmClear(true)}
              className="shrink-0 rounded px-1.5 py-0.5 text-[11px] text-muted hover:bg-line hover:text-danger"
            >
              모두 삭제
            </button>
          )
        )}
        <button
          type="button"
          aria-label={open ? "접기" : "펼치기"}
          onClick={() => setOpen(!open)}
          className="shrink-0 p-1"
        >
          <Chevron open={open} />
        </button>
      </div>
      {open && (
        <ul className="max-h-80 overflow-y-auto border-t border-line py-1">
          {dispatches.map((d) => (
            <DispatchRow key={d.id} dispatch={d} onDelete={onDelete} />
          ))}
        </ul>
      )}
    </section>
  );
}
