import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api, onConnectionChange, onEvent } from "./api";
import type { Message, PermissionDecision, PermissionRequest, WorkerInfo } from "./types";

/** How long a finished worker stays listed. */
export const RECENT_MS = 3 * 60_000;
/** How often the list is looked at again while only finished workers are shown. */
const FINISHED_TICK_MS = 5000;
/** While an AI replies it may start workers at any time. */
const TURN_CHECK_MS = 3000;

const ENDED = new Set(["done", "completed", "failed", "error", "canceled", "cancelled"]);

export type WorkerState = "running" | "done" | "failed" | "canceled";

export function workerState({ status, finished_at }: Pick<WorkerInfo, "status" | "finished_at">): WorkerState {
  if (status === "failed" || status === "error") return "failed";
  if (status === "canceled" || status === "cancelled") return "canceled";
  return ENDED.has(status) || finished_at ? "done" : "running";
}

/** Such as "12s", "1m 05s" or "1h 02m". Never negative: the server's clock may be ahead. */
export function formatElapsed(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000)) || 0;
  const two = (n: number) => String(n).padStart(2, "0");
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${two(seconds % 60)}s`;
  return `${Math.floor(minutes / 60)}h ${two(minutes % 60)}m`;
}

/** Stands still once the worker has ended; undefined when the server did not say when that was. */
export function workerElapsed(worker: WorkerInfo, now: number): string | undefined {
  const end = worker.finished_at
    ? Date.parse(worker.finished_at)
    : workerState(worker) === "running"
      ? now
      : NaN;
  const elapsed = end - Date.parse(worker.started_at);
  return Number.isNaN(elapsed) ? undefined : formatElapsed(elapsed);
}

/**
 * Running and recently finished workers of a project, oldest first. Those of no
 * project belong to the hub, where `projectId` is null; the CLI names the project
 * that an AI starts a worker from, so they are rare.
 */
export function visibleWorkers(all: WorkerInfo[], projectId: string | null, now: number): WorkerInfo[] {
  return all
    .filter((w) => (w.project_id ?? null) === projectId)
    .filter(
      (w) => workerState(w) === "running" || now - Date.parse(w.finished_at ?? w.started_at) < RECENT_MS,
    )
    .sort((a, b) => Date.parse(a.started_at) - Date.parse(b.started_at));
}

/** Such as "워커 2개 작업 중" or "워커 2개 완료 · 1개 실패". */
export function workerSummary(workers: WorkerInfo[]): string {
  const count = (state: WorkerState) => workers.filter((w) => workerState(w) === state).length;
  const running = count("running");
  if (running > 0) return `워커 ${running}개 작업 중`;
  const parts = [
    [count("done"), "완료"],
    [count("failed"), "실패"],
    [count("canceled"), "중단됨"],
  ] as const;
  return `워커 ${parts.flatMap(([n, label]) => (n > 0 ? [`${n}개 ${label}`] : [])).join(" · ")}`;
}

export const upsertById = <T extends { id: string }>(all: T[], next: T): T[] =>
  all.some((item) => item.id === next.id)
    ? all.map((item) => (item.id === next.id ? next : item))
    : [...all, next];

const DECIDED = { allow: "allowed", always_allow: "always_allowed", deny: "denied" } as const;

/** The first decision stands, whichever window it came from. */
export function applyDecision(
  all: PermissionRequest[],
  id: string,
  decision: PermissionDecision,
): PermissionRequest[] {
  return all.map((r) => (r.id === id && r.status === "pending" ? { ...r, status: DECIDED[decision] } : r));
}

export const pendingPermissions = (all: PermissionRequest[], sessionIds: string | readonly string[] | undefined) => {
  if (!sessionIds) return [];
  const allowed = typeof sessionIds === "string" ? new Set([sessionIds]) : new Set(sessionIds);
  return all.filter((r) => r.status === "pending" && allowed.has(r.session_id));
};

type Change<T> = (all: T[]) => T[];

/** A list from the server that events keep changing, also while it is being loaded. */
export function syncedList<T>(fetchAll: () => Promise<T[]>, publish: (all: T[]) => void) {
  let rows: T[] = [];
  /** What happened since the request under way was sent; its answer may not know. */
  let late: Change<T>[] | null = null;
  let again = false;
  /** The last request failed in a way that may pass. */
  let failed = false;
  /** The server does not have the list. */
  let missing = false;

  const load = async (): Promise<void> => {
    if (late) {
      again = true;
      return;
    }
    const changes: Change<T>[] = (late = []);
    try {
      const fresh = await fetchAll();
      rows = changes.reduce((all, change) => change(all), Array.isArray(fresh) ? fresh : []);
      failed = false;
      missing = false;
      publish(rows);
    } catch (e) {
      // Older servers do not have the list; everything else works without it.
      missing = (e as Error).message === "HTTP 404";
      failed = !missing;
    }
    late = null;
    if (again) {
      again = false;
      await load();
    }
  };
  const change = (apply: Change<T>) => {
    late?.push(apply);
    rows = apply(rows);
    publish(rows);
  };
  return { load, change, failed: () => failed, missing: () => missing };
}

interface WorkerSnapshot {
  workers: WorkerInfo[];
  /** Names of the AI profiles by id. */
  names: ReadonlyMap<string, string>;
  /** Finished workers the user cleared away. */
  dismissed: ReadonlySet<string>;
}

/** Shared by every conversation on screen. */
let snapshot: WorkerSnapshot = { workers: [], names: new Map(), dismissed: new Set() };
const listeners = new Set<() => void>();
let stop: (() => void) | undefined;
/** Profiles looked for already, so one that is gone is not asked for again and again. */
const asked = new Set<string>();

function publish(next: Partial<WorkerSnapshot>) {
  snapshot = { ...snapshot, ...next };
  listeners.forEach((listener) => listener());
}

const loadNames = () =>
  api.profiles().then(
    (all) => publish({ names: new Map(all.map((p) => [p.id, p.name])) }),
    () => asked.clear(),
  );

const list = syncedList<WorkerInfo>(api.listWorkers, (workers) => {
  publish({ workers });
  const unknown = workers.map((w) => w.ai_profile_id).filter((id) => !snapshot.names.has(id) && !asked.has(id));
  if (unknown.length === 0) return;
  unknown.forEach((id) => asked.add(id));
  void loadNames();
});

function start() {
  const load = () => void list.load();
  const stopEvents = onEvent((event) => {
    if (event.type === "worker.updated") list.change((all) => upsertById(all, event.data));
    // The AI may have started workers during its turn.
    else if (event.type === "local.turn" && !event.data.active) load();
    else if (event.type === "profiles.updated" && snapshot.workers.length > 0) void loadNames();
  });
  const stopSwitches = onConnectionChange((switched) => {
    if (!switched) return;
    asked.clear();
    list.change(() => []);
    load();
  });
  let ticks = 0;
  const timer = window.setInterval(() => {
    ticks = (ticks + 1) % 6;
    const running = snapshot.workers.some((w) => workerState(w) === "running");
    if (running || (ticks === 0 && list.failed())) load();
  }, 5000);
  window.addEventListener("focus", load);
  load();
  return () => {
    stopEvents();
    stopSwitches();
    clearInterval(timer);
    window.removeEventListener("focus", load);
  };
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  stop ??= start();
  return () => {
    listeners.delete(listener);
    if (listeners.size > 0) return;
    stop?.();
    stop = undefined;
  };
}

/** The workers to show for a project, or for all of them when null, with a clock for their timers. */
export function useWorkers(projectId: string | null) {
  const { workers: all, names, dismissed } = useSyncExternalStore(subscribe, () => snapshot);
  const [now, setNow] = useState(Date.now);
  const workers = visibleWorkers(all, projectId, now).filter((w) => !dismissed.has(w.id));
  const running = workers.some((w) => workerState(w) === "running");
  const shown = workers.length > 0;

  useEffect(() => {
    if (!shown) return;
    const tick = () => setNow(Date.now());
    tick();
    const timer = setInterval(tick, running ? 1000 : FINISHED_TICK_MS);
    return () => clearInterval(timer);
  }, [shown, running]);

  /** Takes the finished ones off the list, in every chat of this window. */
  const clearFinished = () => {
    const ended = workers.filter((w) => workerState(w) !== "running").map((w) => w.id);
    publish({ dismissed: new Set([...snapshot.dismissed, ...ended]) });
  };

  /** Fails when the server could not stop it. */
  const cancel = useCallback(async (id: string) => {
    await api.cancelWorker(id);
    await list.load();
  }, []);

  return { workers, names, now, cancel, clearFinished };
}

/** Looks for new workers right away and often while an AI replies, in case an event was missed. */
export function useWorkerChecks(replying: boolean) {
  useEffect(() => {
    if (!replying) return;
    const load = () => {
      if (!list.missing()) void list.load();
    };
    load();
    const timer = setInterval(load, TURN_CHECK_MS);
    return () => {
      clearInterval(timer);
      // Those started just before the end.
      load();
    };
  }, [replying]);
}

interface PermissionTarget {
  sessionId: string | undefined;
  extraSessionIds?: readonly string[];
  /** A message cannot be sent right now. */
  blocked: boolean;
  send: (prompt: string) => Promise<Message | null>;
}

const without = <T,>(all: ReadonlySet<T>, item: T) => new Set([...all].filter((other) => other !== item));

/** What the AI of a conversation waits to be allowed. An allowed request is sent again by itself. */
export function usePermissions({ sessionId, extraSessionIds = [], blocked, send }: PermissionTarget) {
  const [all, setAll] = useState<PermissionRequest[]>([]);
  const [deciding, setDeciding] = useState<ReadonlySet<string>>(new Set());
  const [errors, setErrors] = useState<Record<string, string>>({});
  /** Prompts to send once the conversation is free. */
  const [retries, setRetries] = useState<{ sessionId: string; prompt: string }[]>([]);
  const requests = useRef<ReturnType<typeof syncedList<PermissionRequest>>>(null);
  const watchedIds = [...new Set([sessionId, ...extraSessionIds].filter((id): id is string => Boolean(id)))];
  const watchedKey = watchedIds.join("\n");

  useEffect(() => {
    if (watchedIds.length === 0) {
      setAll([]);
      return;
    }
    const watched = new Set(watchedIds);
    let closed = false;
    const synced = syncedList<PermissionRequest>(
      async () => (await Promise.all(watchedIds.map((id) => api.listSessionPermissions(id)))).flat(),
      (next) => {
        if (!closed) setAll(next);
      },
    );
    requests.current = synced;
    const load = () => void synced.load();
    const stopEvents = onEvent((event) => {
      if (event.type === "permission.requested" && watched.has(event.data.session_id)) {
        synced.change((rows) => upsertById(rows, event.data));
      } else if (event.type === "permission.decided" && watched.has(event.data.session_id)) {
        synced.change((rows) => applyDecision(rows, event.data.id, event.data.decision));
      } else if (event.type === "local.turn" && !event.data.active && watched.has(event.data.session_id)) {
        load();
      }
    });
    window.addEventListener("focus", load);
    load();
    return () => {
      closed = true;
      requests.current = null;
      stopEvents();
      window.removeEventListener("focus", load);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [watchedKey]);

  const next = retries[0];
  useEffect(() => {
    if (!next) return;
    if (next.sessionId !== sessionId) {
      setRetries((queue) => queue.filter((r) => r !== next));
      void api.sendMessage(next.sessionId, next.prompt, []);
      return;
    }
    if (blocked) return;
    setRetries((queue) => queue.filter((r) => r !== next));
    void send(next.prompt);
  }, [next, blocked, sessionId, send]);

  const decide = async (request: PermissionRequest, decision: PermissionDecision) => {
    const { id, session_id } = request;
    if (deciding.has(id)) return;
    setDeciding((ids) => new Set(ids).add(id));
    setErrors(({ [id]: _, ...others }) => others);
    try {
      const { retry_prompt: prompt } = await api.decidePermission(id, decision);
      requests.current?.change((rows) => applyDecision(rows, id, decision));
      if (decision !== "deny" && prompt) {
        setRetries((queue) =>
          // Two tools allowed for the same message need it only once.
          queue.some((r) => r.sessionId === session_id && r.prompt === prompt)
            ? queue
            : [...queue, { sessionId: session_id, prompt }],
        );
      }
    } catch (e) {
      setErrors((known) => ({ ...known, [id]: (e as Error).message }));
      // It may have been decided elsewhere.
      void requests.current?.load();
    } finally {
      setDeciding((ids) => without(ids, id));
    }
  };

  return { pending: pendingPermissions(all, watchedIds), deciding, errors, decide };
}
