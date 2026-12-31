import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { api, onEvent } from "../api";
import { useMotion } from "../preferences";
import type { AiProfile, Node, WorkerActivity, WorkerInfo } from "../types";
import { useSessionTurns } from "../useChat";
import { usePermissions, workerElapsed, workerState, type WorkerState } from "../useWorkers";
import { Bubble, Spinner } from "./Chat";
import { StopIcon } from "./Icons";
import { PermissionCard } from "./PermissionCard";
import { STATE_DOTS, STATE_LABELS, WorkerBadge } from "./WorkerProgressCard";

/** How often a running worker is looked at again: not every node sends its events here. */
const POLL_MS = 2000;

/** How the workers of open tabs stand, for the tabs themselves. */
const states = new Map<string, WorkerState>();
const stateListeners = new Set<() => void>();
const subscribeStates = (listener: () => void) => {
  stateListeners.add(listener);
  return () => void stateListeners.delete(listener);
};
function publishState(id: string, state: WorkerState) {
  if (states.get(id) === state) return;
  states.set(id, state);
  stateListeners.forEach((listener) => listener());
}

/** Tells in a tab how its worker stands. Neutral until that is known. */
export function WorkerTabDot({ id }: { id: string }) {
  const known = () => states.get(id);
  const state = useSyncExternalStore(subscribeStates, known, known);
  const pulse = useMotion() && state === "running" ? "animate-pulse" : "";
  return (
    <span
      role="img"
      aria-label={state ? `워커 ${STATE_LABELS[state]}` : "워커"}
      className={`size-2 shrink-0 rounded-full ${pulse} ${STATE_DOTS[state ?? "canceled"]}`}
    />
  );
}

/** Enough to find where one text goes on in the other. */
const OVERLAP = 64;

/**
 * The reply so far, from what the server had when last asked and what was heard
 * since. This window may have missed the beginning, and the server is asked only
 * now and then.
 */
export function mergePartial(polled: string, live: string): string {
  if (!polled || live.startsWith(polled)) return live || polled;
  if (!live) return polled;
  const head = live.slice(0, OVERLAP);
  for (let at = polled.indexOf(head); at >= 0; at = polled.indexOf(head, at + 1)) {
    const rest = polled.slice(at);
    if (live.startsWith(rest)) return polled.slice(0, at) + live;
    if (rest.startsWith(live)) return polled;
  }
  return live.length > polled.length ? live : polled;
}

/** Ticks on its own, so that the conversation is not drawn again every second. */
function Timer({ worker }: { worker: WorkerInfo }) {
  const [now, setNow] = useState(Date.now);
  const running = workerState(worker) === "running";
  useEffect(() => {
    if (!running) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [running]);
  return <span className="shrink-0 text-xs text-muted tabular-nums">{workerElapsed(worker, now)}</span>;
}

interface Props {
  workerId: string;
  /** Shown until the worker is loaded. */
  title: string;
  /** Whether the tab is on screen. */
  active: boolean;
  profiles: AiProfile[];
  nodes: Node[];
}

/** What a single worker is doing, or did: its conversation as it goes on. */
export function WorkerTabView({ workerId, title, active, profiles, nodes }: Props) {
  const [activity, setActivity] = useState<WorkerActivity>();
  const [loadError, setLoadError] = useState("");
  const worker = activity?.worker;
  const state = worker && workerState(worker);
  const sessionId = worker?.session_id ?? undefined;
  const turn = useSessionTurns(sessionId ? [sessionId] : [])[sessionId ?? ""];
  const turnRunning = turn?.running ?? false;
  /** Allowing a tool may have it answer once more after it has ended. */
  const live = state === "running" || turnRunning;

  const loading = useRef(false);
  const again = useRef(false);
  const load = useCallback(async () => {
    if (loading.current) {
      again.current = true;
      return;
    }
    loading.current = true;
    do {
      again.current = false;
      try {
        setActivity(await api.workerActivity(workerId));
        setLoadError("");
      } catch (e) {
        setLoadError((e as Error).message);
      }
    } while (again.current);
    loading.current = false;
  }, [workerId]);

  const send = useCallback(
    async (prompt: string) => (sessionId ? (await api.sendMessage(sessionId, prompt)).user_message : null),
    [sessionId],
  );
  const permissions = usePermissions({ sessionId, blocked: live, send });
  const asking = permissions.pending.map((request) => request.id).join("\n");

  // At first, and whenever something begins or ends.
  useEffect(() => void load(), [load, active, state, turnRunning, asking]);
  useEffect(() => {
    if (!live || !active) return;
    const timer = setInterval(() => void load(), POLL_MS);
    return () => clearInterval(timer);
  }, [live, active, load]);
  useEffect(
    () =>
      onEvent((event) => {
        if (event.type !== "worker.updated" || event.data.id !== workerId) return;
        setActivity((known) => known && { ...known, worker: event.data });
      }),
    [workerId],
  );
  useEffect(() => {
    if (state) publishState(workerId, state);
  }, [workerId, state]);

  const [cancelling, setCancelling] = useState(false);
  const [cancelError, setCancelError] = useState("");
  const cancel = async () => {
    setCancelling(true);
    setCancelError("");
    try {
      await api.cancelWorker(workerId);
      await load();
    } catch (e) {
      setCancelError(`중단하지 못했습니다: ${(e as Error).message}`);
    } finally {
      setCancelling(false);
    }
  };

  const messages = activity?.messages ?? [];
  const answered = messages.some((m) => m.role === "assistant");
  const polled = activity?.partial ?? "";
  const heard = turnRunning ? (turn?.text ?? "") : "";
  const written = useMemo(() => mergePartial(polled, heard), [polled, heard]);
  // Once the reply is saved, it is one of the messages.
  const partial = live && messages.at(-1)?.role !== "assistant" ? written : "";
  const pending = activity?.permissions ?? [];

  // Follow the reply unless the user has scrolled up to read.
  const log = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  const follow = () => {
    const el = log.current;
    if (el && following.current) el.scrollTop = el.scrollHeight;
  };
  useLayoutEffect(follow, [activity, partial, active]);
  useEffect(() => {
    if (!content.current) return;
    const observer = new ResizeObserver(follow);
    observer.observe(content.current);
    return () => observer.disconnect();
  }, []);

  const profile = profiles.find((p) => p.id === worker?.ai_profile_id);
  const color = profile?.color ?? "var(--color-shell)";
  const nodeName = worker && (nodes.find((n) => n.id === worker.node_id)?.name ?? worker.node_id);
  const name = worker?.title ?? title;

  return (
    <section aria-label={`워커 ${name}`} className={`min-h-0 flex-1 flex-col ${active ? "flex" : "hidden"}`}>
      <header className="flex shrink-0 flex-wrap items-center gap-x-2.5 gap-y-1 border-b border-line px-4 py-2">
        {worker && <WorkerBadge id={worker.ai_profile_id} name={profile?.name} state={state!} />}
        <h2 className="selectable min-w-0 flex-1 basis-60 font-medium break-words">{name}</h2>
        {worker && (
          <>
            <span
              role="status"
              className="flex shrink-0 items-center gap-1.5 rounded-full border border-line px-2 text-xs leading-5"
            >
              <span aria-hidden className={`size-1.5 rounded-full ${STATE_DOTS[state!]}`} />
              {STATE_LABELS[state!]}
            </span>
            <Timer worker={worker} />
            {state === "running" && (
              <button
                type="button"
                disabled={cancelling}
                onClick={() => void cancel()}
                className="flex shrink-0 items-center gap-1 rounded-md px-2 py-0.5 text-xs text-muted hover:bg-danger/10 hover:text-danger disabled:opacity-40"
              >
                <StopIcon size={12} /> {cancelling ? "중단하는 중…" : "중단"}
              </button>
            )}
            <p className="flex w-full min-w-0 items-center gap-2 text-xs text-muted">
              <span className="max-w-40 shrink-0 truncate rounded-full border border-line px-2 text-[11px] leading-4.5">
                {profile?.name ?? worker.ai_profile_id}
              </span>
              <span className="shrink-0">{nodeName}</span>
              {worker.worktree_path && (
                <span title={worker.worktree_path} className="selectable min-w-0 truncate font-mono text-[11px]">
                  {worker.worktree_path}
                </span>
              )}
            </p>
          </>
        )}
        {cancelError && (
          <p role="alert" className="w-full text-xs break-words text-danger">
            {cancelError}
          </p>
        )}
      </header>
      <div
        ref={log}
        className="selectable min-h-0 flex-1 overflow-y-auto"
        // Images take up room only once they have loaded.
        onLoadCapture={follow}
        onScroll={(e) => {
          const el = e.currentTarget;
          // Hidden, it has no size that would tell where the reader is.
          if (el.clientHeight === 0) return;
          following.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        <div ref={content} className="mx-auto flex max-w-3xl flex-col gap-5 px-6 py-6">
          {!activity && !loadError && <p className="text-muted">불러오는 중…</p>}
          {!activity && loadError && (
            <div role="alert" className="flex flex-col items-start gap-2">
              <p className="break-words text-danger">워커를 불러오지 못했습니다: {loadError}</p>
              <button
                type="button"
                onClick={() => void load()}
                className="rounded-md border border-line px-3 py-1 text-xs hover:bg-raised"
              >
                다시 시도
              </button>
            </div>
          )}
          {messages.map((m) => (
            <Bubble key={m.id} id={m.id} role={m.role} content={m.content} files={m.attachments} color={color} />
          ))}
          {partial && <Bubble id="partial" role="assistant" content={partial} color={color} />}
          {live && (
            <p
              role="status"
              className="flex items-center gap-2 self-start rounded-full border border-line bg-raised px-3 py-0.5 text-xs text-muted"
            >
              <Spinner color={color} /> {cancelling ? "중단하는 중" : "작업 중"}
            </p>
          )}
          {!live && !answered && worker?.output && (
            <Bubble id="output" role="assistant" content={worker.output} color={color} />
          )}
          {!live && state === "canceled" && <p className="text-muted">작업이 중단되었습니다.</p>}
          {!live && state === "failed" && worker?.error && (
            <p role="alert" className="break-words whitespace-pre-wrap text-danger">
              {worker.error}
            </p>
          )}
          {pending.map((request) => (
            <PermissionCard
              key={request.id}
              request={request}
              busy={permissions.deciding.has(request.id)}
              error={permissions.errors[request.id]}
              onDecide={(decision) => void permissions.decide(request, decision).then(load)}
            />
          ))}
        </div>
      </div>
    </section>
  );
}
