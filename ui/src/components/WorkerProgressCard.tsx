import { useState } from "react";
import { useMotion } from "../preferences";
import type { WorkerInfo } from "../types";
import { useWorkers, workerElapsed, workerState, workerSummary, type WorkerState } from "../useWorkers";
import { StopIcon } from "./Icons";
import { Markdown } from "./Markdown";
import { ProviderLogo, resolveProvider } from "./ProviderLogo";

export const STATE_LABELS: Record<WorkerState, string> = {
  running: "작업 중",
  done: "완료",
  failed: "실패",
  canceled: "중단됨",
};

/** In the line style of Icons.tsx. */
function Line({ d, className = "" }: { d: string; className?: string }) {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 14 14"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className={`shrink-0 ${className}`}
    >
      <path d={d} />
    </svg>
  );
}

export const Chevron = ({ open }: { open: boolean }) => (
  <Line
    d="M5 3l4 4-4 4"
    className={`text-muted transition-transform ${open ? "rotate-90" : ""}`}
  />
);

function StateIcon({ state }: { state: WorkerState }) {
  const motion = useMotion();
  if (state === "running") {
    return (
      <span aria-hidden className="grid size-3.5 shrink-0 place-items-center">
        <span className={`size-2 rounded-full bg-shell ${motion ? "animate-pulse" : ""}`} />
      </span>
    );
  }
  if (state === "done") return <Line d="M2.5 7.5l3 3 6-7" className="text-shell" />;
  if (state === "failed") return <Line d="M3.5 3.5l7 7M10.5 3.5l-7 7" className="text-danger" />;
  return <Line d="M3 7h8" className="text-muted" />;
}

export const STATE_DOTS: Record<WorkerState, string> = {
  running: "bg-emerald-400",
  done: "bg-emerald-400",
  failed: "bg-red-400",
  canceled: "bg-neutral-500",
};

/** Which AI it is, with how its work stands in the corner. */
export function WorkerBadge({ id, name, state }: { id: string; name?: string; state: WorkerState }) {
  const pulse = useMotion() && state === "running" ? "animate-pulse" : "";
  return (
    <span
      aria-hidden
      className="relative grid size-[22px] shrink-0 place-items-center rounded-md border border-white/[0.08] bg-white/[0.04]"
    >
      <ProviderLogo id={id} name={name} size={14} />
      <span
        className={`absolute -right-0.5 -bottom-0.5 size-2 rounded-full ring-2 ring-raised ${pulse} ${STATE_DOTS[state]}`}
      />
    </span>
  );
}

/** The AIs at work, each once and three at most. */
function ActiveLogos({ workers, names }: { workers: WorkerInfo[]; names: ReadonlyMap<string, string> }) {
  const ais = new Map(
    workers
      .filter((w) => workerState(w) === "running")
      .map((w) => {
        const ai = { id: w.ai_profile_id, name: names.get(w.ai_profile_id) };
        return [resolveProvider(ai), ai] as const;
      }),
  );
  if (ais.size === 0) return null;
  return (
    <span aria-hidden className="flex shrink-0 -space-x-1.5">
      {[...ais].slice(0, 3).map(([kind, ai]) => (
        <span
          key={kind}
          className="grid size-[18px] place-items-center rounded-md border border-line bg-panel ring-1 ring-raised"
        >
          <ProviderLogo {...ai} size={11} />
        </span>
      ))}
    </span>
  );
}

interface RowProps {
  worker: WorkerInfo;
  /** Name of the AI doing the work, when known. */
  profileName?: string;
  now: number;
  onCancel: (id: string) => Promise<void>;
  /** Shows the worker in a tab of its own; without it, a finished one unfolds its result here. */
  onOpenWorker?: (worker: WorkerInfo) => void;
}

export function WorkerRow({ worker, profileName, now, onCancel, onOpenWorker }: RowProps) {
  const [open, setOpen] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [error, setError] = useState("");
  const state = workerState(worker);
  const running = state === "running";
  const expandable = !onOpenWorker && !running && Boolean(worker.error || worker.output);
  const shown = open && expandable;

  const cancel = async () => {
    setCancelling(true);
    setError("");
    try {
      await onCancel(worker.id);
    } catch (e) {
      setError(`중단하지 못했습니다: ${(e as Error).message}`);
    } finally {
      setCancelling(false);
    }
  };

  return (
    <li>
      <div className="flex items-center gap-2 pr-2">
        <button
          type="button"
          disabled={!expandable && !onOpenWorker}
          aria-expanded={expandable ? open : undefined}
          onClick={() => (onOpenWorker ? onOpenWorker(worker) : setOpen(!open))}
          className="flex min-w-0 flex-1 items-center gap-2 rounded-md px-3 py-1.5 text-left enabled:hover:bg-line/50"
        >
          <WorkerBadge id={worker.ai_profile_id} name={profileName} state={state} />
          <span className="sr-only">{STATE_LABELS[state]}</span>
          <span className="min-w-0 truncate" title={worker.title}>
            {worker.title}
          </span>
          {profileName && (
            <span
              title={profileName}
              className="max-w-32 shrink-0 truncate rounded-full border border-line px-2 text-[11px] leading-4.5 text-muted"
            >
              {profileName}
            </span>
          )}
          <span className="ml-auto shrink-0 text-muted tabular-nums">{workerElapsed(worker, now)}</span>
          {(expandable || onOpenWorker) && <Chevron open={shown} />}
        </button>
        {running && (
          <button
            type="button"
            disabled={cancelling}
            onClick={() => void cancel()}
            aria-label={`${worker.title} 중단`}
            className="flex shrink-0 items-center gap-1 rounded-md px-2 py-0.5 text-muted hover:bg-danger/10 hover:text-danger disabled:opacity-40"
          >
            <StopIcon size={12} /> {cancelling ? "중단하는 중…" : "중단"}
          </button>
        )}
      </div>
      {error && (
        <p role="alert" className="px-3 pb-1.5 pl-[42px] break-words text-danger">
          {error}
        </p>
      )}
      {shown && (
        <div className="mr-3 mb-2 ml-[42px] flex max-h-60 flex-col gap-2 overflow-y-auto rounded-md border border-line bg-panel px-3 py-2">
          {worker.error && <p className="break-words whitespace-pre-wrap text-danger">{worker.error}</p>}
          {worker.output && <Markdown content={worker.output} />}
        </div>
      )}
    </li>
  );
}

interface Props {
  /** Only the workers of this project; null for those of the whole cluster. */
  projectId: string | null;
  /** Shows a worker in a tab of its own. */
  onOpenWorker?: (worker: WorkerInfo) => void;
}

/** What AIs are doing in the background. Takes no room while there is nothing to tell. */
export function WorkerProgressCard({ projectId, onOpenWorker }: Props) {
  const { workers, names, now, cancel, clearFinished } = useWorkers(projectId);
  const [open, setOpen] = useState(true);
  if (workers.length === 0) return null;

  const states = workers.map(workerState);
  const overall = (["running", "failed", "done", "canceled"] as const).find((s) => states.includes(s))!;
  const anyFinished = states.some((s) => s !== "running");
  return (
    <section aria-label="워커 진행 상황" className="rounded-lg border border-line bg-raised text-xs">
      <div className="flex items-center rounded-lg hover:bg-line/50">
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
          className="flex min-w-0 flex-1 items-center gap-2 px-3 py-1.5 text-left"
        >
          <StateIcon state={overall} />
          <span role="status" className="min-w-0 truncate font-medium">
            {workerSummary(workers)}
          </span>
          <ActiveLogos workers={workers} names={names} />
          <span className="ml-auto">
            <Chevron open={open} />
          </span>
        </button>
        {anyFinished && (
          <button
            type="button"
            onClick={clearFinished}
            title="끝난 워커를 목록에서 지웁니다"
            className="mr-1.5 shrink-0 rounded-md px-2 py-0.5 text-muted hover:bg-line hover:text-text"
          >
            지우기
          </button>
        )}
      </div>
      {open && (
        <ul className="max-h-80 overflow-y-auto border-t border-line py-1">
          {workers.map((w) => (
            <WorkerRow
              key={w.id}
              worker={w}
              profileName={names.get(w.ai_profile_id)}
              now={now}
              onCancel={cancel}
              onOpenWorker={onOpenWorker}
            />
          ))}
        </ul>
      )}
    </section>
  );
}
