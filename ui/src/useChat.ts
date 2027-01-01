import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api, onEvent, type ModelChange } from "./api";
import type { Attachment, ClientEvent, Message, Session, TurnState } from "./types";
import { useAttachments } from "./useAttachments";
import { formatElapsed } from "./useWorkers";
import { inWorkspace, workspaceKey } from "./useWorktrees";

/** Quicker replies are not worth telling how long they took. */
const SLOW_MS = 2000;

/** Such as "42s"; undefined for a reply that was quick, or not timed. */
export const replyDuration = (ms: number | undefined) =>
  ms !== undefined && ms >= SLOW_MS ? formatElapsed(ms) : undefined;

const upsert = (all: Message[], message: Message) =>
  all.some((m) => m.id === message.id) ? all : [...all, message];

/** Undefined on servers that do not know about effort. */
const effortOf = (session: (Session & { effort?: string | null }) | null) => session?.effort;

/** A reply as far as it was heard of, whether or not its conversation is on screen. */
export interface Turn {
  running: boolean;
  /** In ms. */
  startedAt: number;
  /** What was written so far. */
  text: string;
  /** Error message when the turn ended in failure. */
  error?: string;
  /** Grows with every event, over all sessions. */
  seq: number;
}

/** Now for a time that is missing; a server whose clock is ahead must not count from the future. */
const since = (time: string | null | undefined, now: number) => Math.min(Date.parse(time ?? "") || now, now);

/** The turn of a session after an event about it. */
export function nextTurn(turn: Turn | undefined, event: ClientEvent, seq: number, now = Date.now()): Turn | undefined {
  const live = turn?.running ? turn : undefined;
  const started = live ?? { running: true, startedAt: now, text: "" };
  if (event.type === "message.delta") return { ...started, text: started.text + event.data.text, seq };
  if (event.type === "turn.state" && event.data.status === "running") {
    // A new turn, even if the end of the one before was missed.
    return { running: true, startedAt: since(event.data.started_at, now), text: "", seq };
  }
  if (event.type === "message.failed") {
    return { ...started, running: false, text: "", error: event.data.error, seq };
  }
  if (event.type === "turn.state") {
    const error = event.data.status === "error" ? (event.data.error ?? turn?.error) : undefined;
    return error ? { ...started, running: false, text: "", error, seq } : { ...started, running: false, text: "", seq };
  }
  if (event.type === "message.done") {
    return { ...started, running: false, text: "", seq };
  }
  return turn;
}

/**
 * The reply under way in a session that was just read from the server; null if
 * there is none, undefined if nobody can tell. What was heard after `asked`,
 * the `seq` when the server was asked, is newer than its answer.
 */
export function resumeTurn(
  session: Pick<Session, "busy" | "busy_since">,
  turn: Turn | undefined,
  asked: number,
  now = Date.now(),
): Pick<Turn, "startedAt" | "text"> | null | undefined {
  if (turn && turn.seq > asked) return turn.running ? turn : null;
  if (session.busy === undefined) return undefined;
  if (!session.busy) return null;
  const live = turn?.running ? turn : undefined;
  return { startedAt: since(session.busy_since, live?.startedAt ?? now), text: live?.text ?? "" };
}

/** By session id. Workspaces are unmounted when another one is opened, but their replies go on. */
const MAX_TURNS = 100;
const turns = new Map<string, Turn>();
const turnListeners = new Map<string, Set<(delta: boolean) => void>>();
let lastSeq = 0;


function subscribeTurn(sessionId: string, listener: (delta: boolean) => void) {
  let set = turnListeners.get(sessionId);
  if (!set) {
    set = new Set();
    turnListeners.set(sessionId, set);
  }
  set.add(listener);
  return () => {
    set?.delete(listener);
    if (set?.size === 0) turnListeners.delete(sessionId);
  };
}

/** Live turn states for a set of sessions (such as active voice/external dispatches), throttled per frame on deltas. */
export function useSessionTurns(sessionIds: readonly string[]): Readonly<Record<string, Turn>> {
  const key = sessionIds.join("\n");
  const snapshot = () => {
    const out: Record<string, Turn> = {};
    for (const id of sessionIds) {
      const t = turns.get(id);
      if (t) out[id] = t;
    }
    return out;
  };
  const [state, setState] = useState<Readonly<Record<string, Turn>>>(snapshot);

  useEffect(() => {
    setState(snapshot());
    if (sessionIds.length === 0) return;
    let frame = 0;
    const flush = () => {
      frame = 0;
      setState(snapshot());
    };
    const onChange = (delta: boolean) => {
      if (delta) {
        frame ||= requestAnimationFrame(flush);
      } else {
        if (frame) {
          cancelAnimationFrame(frame);
          frame = 0;
        }
        setState(snapshot());
      }
    };
    const unsubs = sessionIds.map((id) => subscribeTurn(id, onChange));
    return () => {
      unsubs.forEach((u) => u());
      if (frame) cancelAnimationFrame(frame);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  return state;
}

// Added before any chat, so a chat finds its turn up to date when it hears of an event.
onEvent((event) => {
  if (
    event.type === "message.delta" ||
    event.type === "message.done" ||
    event.type === "message.failed" ||
    event.type === "turn.state"
  ) {
    const id = event.data.session_id;
    const turn = nextTurn(turns.get(id), event, ++lastSeq);
    if (turn) {
      turns.delete(id);
      turns.set(id, turn);
      if (turns.size > MAX_TURNS) {
        for (const [key, entry] of turns) {
          if (turns.size <= MAX_TURNS) break;
          if (!entry.running) turns.delete(key);
        }
      }
      const delta = event.type === "message.delta";
      turnListeners.get(id)?.forEach((listener) => listener(delta));
    }
  }
});

export interface PendingToolRef {
  id: string;
  toolName: string;
}

export interface WorkspaceStatus {
  /** `permission`: an AI waits for the user to allow a tool, which matters most. */
  status: "running" | "done" | "error" | "permission";
  startedAt?: string;
  /** Open permission requests behind `status === "permission"`. */
  permissions?: readonly PendingToolRef[];
}
/** By `workspaceKey`; a workspace with nothing to tell is left out. */
export type WorkspaceStatuses = Readonly<Record<string, WorkspaceStatus>>;

/** What is known about the replies of all workspaces. Several sessions can work in the same one. */
export interface TurnBook {
  /** By session id. */
  running: Readonly<Record<string, { key: string; startedAt?: string }>>;
  /** How the last reply ended, by `workspaceKey`, until it was looked at. */
  ended: Readonly<Record<string, "done" | "error">>;
  /** By `workspaceKey`, those with a permission request that was not answered yet. */
  asking?: readonly string[];
  /** Details of open permission requests by `workspaceKey`. */
  askingDetails?: Readonly<Record<string, readonly PendingToolRef[]>>;
}
export const NO_TURNS: TurnBook = { running: {}, ended: {} };

function without<T>(all: Readonly<Record<string, T>>, key: string): Readonly<Record<string, T>> {
  if (!(key in all)) return all;
  const { [key]: _, ...rest } = all;
  return rest;
}

/** Conversations outside of projects have no workspace to show it at. */
export function withTurn(book: TurnBook, turn: TurnState): TurnBook {
  if (!turn.project_id) return book;
  const key = workspaceKey(turn.project_id, turn.worktree_id);
  if (turn.status === "running") {
    const startedAt = turn.started_at ?? undefined;
    return {
      ...book,
      running: { ...book.running, [turn.session_id]: { key, startedAt } },
      ended: without(book.ended, key),
    };
  }
  return {
    ...book,
    running: without(book.running, turn.session_id),
    ended: { ...book.ended, [key]: turn.status },
  };
}

/** `touched` are sessions heard of since the list was asked for, which know better than the list. */
export function withSessions(
  book: TurnBook,
  sessions: readonly Session[],
  touched: ReadonlySet<string> = new Set(),
): TurnBook {
  const running = Object.fromEntries(Object.entries(book.running).filter(([id]) => touched.has(id)));
  for (const { id, busy, busy_since, project_id, worktree_id } of sessions) {
    if (!busy || !project_id || touched.has(id)) continue;
    running[id] = { key: workspaceKey(project_id, worktree_id), startedAt: busy_since ?? undefined };
  }
  return { ...book, running };
}

/** The user has seen how it ended. What is still running stays. */
export function withVisit(book: TurnBook, key: string): TurnBook {
  const ended = without(book.ended, key);
  return ended === book.ended ? book : { ...book, ended };
}

export function statusesOf({ running, ended, asking = [], askingDetails = {} }: TurnBook): WorkspaceStatuses {
  const all: Record<string, WorkspaceStatus> = {};
  for (const [key, status] of Object.entries(ended)) all[key] = { status };
  for (const { key, startedAt } of Object.values(running)) all[key] = { status: "running", startedAt };
  for (const key of asking) {
    const permissions = askingDetails[key];
    all[key] = permissions?.length
      ? { ...all[key], status: "permission", permissions }
      : { ...all[key], status: "permission" };
  }
  return all;
}

/** The workspaces of the open permission requests; those outside of projects have none. */
export function withAsking(
  book: TurnBook,
  pending: readonly {
    id?: string;
    tool_name?: string;
    project_id?: string | null;
    worktree_id?: string | null;
  }[],
): TurnBook {
  const details: Record<string, PendingToolRef[]> = {};
  for (const r of pending) {
    if (!r.project_id) continue;
    const key = workspaceKey(r.project_id, r.worktree_id);
    const list = (details[key] ??= []);
    if (r.id && r.tool_name) list.push({ id: r.id, toolName: r.tool_name });
  }
  const asking = Object.keys(details).sort();
  const prevDetails = book.askingDetails ?? {};
  const same =
    asking.length === (book.asking ?? []).length &&
    asking.every((k, i) => {
      if (book.asking?.[i] !== k) return false;
      const a = details[k] ?? [];
      const b = prevDetails[k] ?? [];
      return a.length === b.length && a.every((item, j) => item.id === b[j]?.id && item.toolName === b[j]?.toolName);
    });
  return same ? book : { ...book, asking, askingDetails: details };
}

/** Dismisses open permission requests for a workspace by denying them. */
export async function dismissPermissions(ids: readonly string[]) {
  if (ids.length === 0) return;
  const results = await Promise.allSettled(ids.map((id) => api.decidePermission(id, "deny")));
  const dismissed = new Set(ids.filter((_, i) => results[i]?.status === "fulfilled"));
  if (dismissed.size === 0) return;
  updateTurnBook((book) => {
    const nextDetails: Record<string, PendingToolRef[]> = {};
    for (const [key, list] of Object.entries(book.askingDetails ?? {})) {
      const kept = list.filter((item) => !dismissed.has(item.id));
      if (kept.length > 0) nextDetails[key] = kept;
    }
    const asking = Object.keys(nextDetails).sort();
    return { ...book, asking, askingDetails: nextDetails };
  });
}

// Kept outside of the hook, so the sidebar and the workspaces reach it without passing it around.
let turnBook = NO_TURNS;
let workspaceStatuses = statusesOf(turnBook);
const statusListeners = new Set<() => void>();

/** `useCore` keeps it up to date with the server. */
export function updateTurnBook(change: (book: TurnBook) => TurnBook) {
  const next = change(turnBook);
  if (next === turnBook) return;
  turnBook = next;
  workspaceStatuses = statusesOf(next);
  statusListeners.forEach((listener) => listener());
}
const onStatusChange = (listener: () => void) => {
  statusListeners.add(listener);
  return () => void statusListeners.delete(listener);
};
const getWorkspaceStatuses = () => workspaceStatuses;

/** Which workspaces have an AI at work, or an outcome that was not looked at yet. */
export const useWorkspaceStatus = (): WorkspaceStatuses =>
  useSyncExternalStore(onStatusChange, getWorkspaceStatuses, getWorkspaceStatuses);

/** A message written while the AI was still busy, sent once it is free. */
export interface Queued {
  id: string;
  content: string;
  files: Attachment[];
}

/** By AI and workspace, so that they outlive the chat when another workspace is opened. */
const queues = new Map<string, Queued[]>();
const clearedAts = new Map<string, string>();
/** Session ids explicitly cleared via "새 대화", so returning before the new session is ready won't restore them. */
const clearedSessionIds = new Map<string, string>();
let queuedSeq = 0;

const queueKey = (profileId: string, projectId: string | null, worktreeId: string | null) =>
  `${profileId}\n${projectId ? workspaceKey(projectId, worktreeId) : ""}`;

/** Moves the queued message with `id` to the front, preserving the order of the rest. */
export function promoteQueued(queue: readonly Queued[], id: string): Queued[] {
  const index = queue.findIndex((q) => q.id === id);
  if (index <= 0) return [...queue];
  return [queue[index]!, ...queue.slice(0, index), ...queue.slice(index + 1)];
}

/** Call this when a workspace is looked at; it keeps showing that an AI is at work. */
export const clearWorkspaceStatus = (projectId: string, worktreeId?: string | null) =>
  updateTurnBook((book) => withVisit(book, workspaceKey(projectId, worktreeId)));

/**
 * One conversation with an AI, optionally inside a project or one of its
 * worktrees, which must stay the same while it is mounted. `active` says
 * whether it is on screen: the hub and a workspace can show the same
 * conversation, so each catches up when it comes back into view.
 */
export function useChat(
  profileId: string,
  projectId: string | null,
  active: boolean,
  worktreeId: string | null = null,
) {
  const [session, setSession] = useState<Session | null>(null);
  const [ready, setReady] = useState(false);
  const [messages, setMessages] = useState<Message[]>([]);
  const [partial, setPartial] = useState("");
  const [busy, setBusy] = useState(false);
  /** When the reply under way was asked for; null while there is none. */
  const [startedAt, setStartedAt] = useState<number | null>(null);
  /** The same for a reply whose real start is known, so it can be timed in full. */
  const began = useRef<number | null>(null);
  /** How long replies took, in ms by message id. */
  const [durations, setDurations] = useState<Readonly<Record<string, number>>>({});
  const [error, setError] = useState("");
  const attachments = useAttachments();
  const [compacting, setCompacting] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const sending = useRef(false);
  /** The same as state: a reply is announced before its request ends, and what waits must go out after both. */
  const [requesting, setRequesting] = useState(false);
  /** The server was still busy, so the last message was not taken. */
  const refused = useRef(false);
  /** The user stopped the reply, so its failure is not an error. */
  const cancelled = useRef(false);
  /** The reply so far; rendered at most once per frame. */
  const stream = useRef("");
  const current = useRef<Session | null>(null);
  /** The last event that was taken into account when the conversation was loaded. */
  const loadedSeq = useRef(0);
  const creating = useRef<Promise<Session> | null>(null);
  const sessionId = session?.id;
  const key = queueKey(profileId, projectId, worktreeId);
  const [clearedAt, setClearedAt] = useState<string | undefined>(() => clearedAts.get(key));

  useEffect(() => {
    setClearedAt(clearedAts.get(key));
  }, [key]);

  const adopt = (next: Session | null, opts?: { keepCleared?: boolean }) => {
    current.current = next;
    setSession(next);
    if (next) {
      if (clearedSessionIds.get(key) !== next.id) clearedSessionIds.delete(key);
      if (!opts?.keepCleared) {
        clearedAts.delete(key);
        setClearedAt(undefined);
      }
    }
  };

  /** Only the first to tell counts: the event of a reply, or the answer to its request. */
  const timed = (id: string) => {
    const start = began.current;
    began.current = null;
    if (start === null) return;
    const took = Date.now() - start;
    setDurations((all) => ({ ...all, [id]: took }));
  };

  /** Picks up a reply that is being written already. */
  const resume = (turn: Pick<Turn, "startedAt" | "text">) => {
    began.current ??= turn.startedAt;
    setBusy(true);
    setStartedAt((at) => at ?? turn.startedAt);
    stream.current = turn.text;
    setPartial(turn.text);
  };
  const settle = () => {
    stream.current = "";
    setPartial("");
    setBusy(false);
    setStartedAt(null);
  };

  /** Reads a reply that ended without being announced by itself. */
  const catchUp = async (id: string) => {
    const start = began.current;
    try {
      const history = await api.messages(id);
      // A message sent meanwhile is not part of it yet.
      if (current.current?.id !== id || sending.current) return;
      setMessages(history);
      const last = history.at(-1);
      if (began.current !== start) return;
      if (last?.role === "assistant") timed(last.id);
      began.current = null;
    } catch (e) {
      setError((e as Error).message);
    }
  };

  // Continue the latest conversation with this AI in this project.
  useEffect(() => {
    if (!active || sending.current) return;
    let stale = false;
    (async () => {
      const asked = lastSeq;
      const known = current.current;
      // Read again even if it is known: its reply may have ended while nobody listened.
      const sessions = await api.sessions(known?.ai_profile_id ?? profileId, projectId);
      // Not one that `kame ask` or a voice call started: those go on apart from what is typed here.
      const here = known ? [] : sessions.filter((s) => inWorkspace(s, projectId, worktreeId));
      const candidate = known ? sessions.find((s) => s.id === known.id) : here.find((s) => s.source === "ui");
      const found = !known && candidate && candidate.id === clearedSessionIds.get(key) ? undefined : candidate;
      const latest = known ?? found;
      let history: Message[] = [];
      if (latest) {
        const read = lastSeq;
        history = await api.messages(latest.id);
        const turn = turns.get(latest.id);
        // The reply may have been saved right after the messages were read.
        if (turn && !turn.running && turn.seq > read) history = await api.messages(latest.id);
      }
      if (stale || sending.current) return;
      adopt(latest ?? null, { keepCleared: history.length === 0 });
      setMessages(history);
      setReady(true);
      loadedSeq.current = lastSeq;
      const turn = latest && resumeTurn(found ?? {}, turns.get(latest.id), asked);
      if (turn) resume(turn);
      else if (turn === null) {
        settle();
        began.current = null;
      }
    })().catch((e: Error) => {
      if (!stale) setError(e.message);
    });
    return () => {
      stale = true;
    };
  }, [profileId, projectId, worktreeId, active]);

  useEffect(() => {
    if (!sessionId) return;
    const heard = turns.get(sessionId);
    stream.current = heard?.running ? heard.text : "";
    let frame = 0;
    /** The message that ends the turn was announced, so `turn.state` has nothing to add. */
    let over = false;
    const reset = () => {
      cancelAnimationFrame(frame);
      frame = 0;
      settle();
    };
    // Between loading and listening.
    if (heard && heard.seq > loadedSeq.current && !sending.current) {
      if (heard.running) resume(heard);
      else {
        reset();
        void catchUp(sessionId);
      }
    }
    const stop = onEvent((event) => {
      if (event.type === "message.delta" && event.data.session_id === sessionId) {
        over = false;
        stream.current += event.data.text;
        frame ||= requestAnimationFrame(() => {
          frame = 0;
          if (!stream.current) return; // ended in the meantime
          setBusy(true);
          // Asked for elsewhere, it counts from its first words.
          setStartedAt((at) => at ?? Date.now());
          setPartial(stream.current);
        });
      } else if (event.type === "message.done" && event.data.session_id === sessionId) {
        over = true;
        reset();
        timed(event.data.id);
        setMessages((all) => upsert(all, event.data));
      } else if (event.type === "message.failed" && event.data.session_id === sessionId) {
        over = true;
        reset();
        began.current = null;
        if (!cancelled.current) setError(event.data.error);
        // A turn of our own also fails its request, which still has to know.
        if (!sending.current) cancelled.current = false;
      } else if (event.type === "turn.state" && event.data.session_id === sessionId) {
        const { status, error } = event.data;
        const turn = turns.get(sessionId);
        if (status === "running") {
          over = false;
          if (turn) resume(turn);
          return;
        }
        reset();
        // Our own request brings the reply, or tells why there is none.
        if (over || sending.current) return;
        if (status === "done") {
          void catchUp(sessionId);
        } else {
          began.current = null;
          if (error && !cancelled.current) setError(error);
        }
        cancelled.current = false;
      }
    });
    return () => {
      stop();
      cancelAnimationFrame(frame);
    };
  }, [sessionId]);

  const ensureSession = async (opts?: { keepCleared?: boolean }) => {
    if (current.current) return current.current;
    // Two quick changes must not start two sessions.
    creating.current ??= api.createSession(profileId, projectId, worktreeId).finally(() => {
      creating.current = null;
    });
    const created = await creating.current;
    if (!current.current) adopt(created, opts);
    return current.current ?? created;
  };

  const reload = async () => {
    const id = current.current?.id;
    if (!id) return;
    try {
      const history = await api.messages(id);
      if (current.current?.id === id) setMessages(history);
    } catch (e) {
      setError((e as Error).message);
    }
  };

  /** Never fails; gives the reply once it is complete, or null when there is none. */
  const send = async (content: string, files: Attachment[] = []): Promise<Message | null> => {
    const pending: Message = {
      id: `pending-${Date.now()}`,
      session_id: "",
      role: "user",
      content,
      attachments: files,
      created_at: new Date().toISOString(),
    };
    const start = Date.now();
    sending.current = true;
    setRequesting(true);
    refused.current = false;
    began.current = start;
    cancelled.current = false;
    stream.current = "";
    setError("");
    setBusy(true);
    setStartedAt(start);
    setMessages((all) => [...all, pending]);
    let keepBusy = false;
    try {
      const { id } = await ensureSession();
      const reply = await api.sendMessage(id, content, files);
      if (began.current === start) timed(reply.assistant_message.id);
      setMessages((all) =>
        upsert(
          all.map((m) => (m.id === pending.id ? reply.user_message : m)),
          reply.assistant_message,
        ),
      );
      return reply.assistant_message;
    } catch (e) {
      // What was written before the stop may have been saved.
      if (cancelled.current) await reload();
      else if ((e as { status?: number }).status === 409) {
        // The server rejected this message because a reply is already running in this session.
        keepBusy = true;
        refused.current = true;
        setMessages((all) => all.filter((m) => m.id !== pending.id));
        setError("이전 응답이 아직 진행 중입니다. 완료된 뒤 다시 보내세요.");
      } else setError((e as Error).message);
      return null;
    } finally {
      sending.current = false;
      setRequesting(false);
      cancelled.current = false;
      if (!keepBusy) {
        began.current = null;
        settle();
      }
    }
  };

  const cancel = async (options?: { hold?: boolean }) => {
    const id = current.current?.id;
    if (!id || cancelling) return;
    cancelled.current = true;
    // Stopping means to think again, also about what was to come next.
    if (options?.hold ?? true) setHeld(true);
    setCancelling(true);
    setError("");
    try {
      await api.cancelSession(id);
      // Otherwise `send` cleans up once its own request has ended.
      if (!sending.current) {
        settle();
        began.current = null;
        await reload();
      }
    } catch (e) {
      cancelled.current = false;
      setError(`중단하지 못했습니다: ${(e as Error).message}`);
    } finally {
      setCancelling(false);
    }
  };

  const compact = async () => {
    const id = current.current?.id;
    if (!id || busy || compacting) return;
    setCompacting(true);
    setError("");
    try {
      await api.compactSession(id);
      await reload();
    } catch (e) {
      setError(`압축하지 못했습니다: ${(e as Error).message}`);
    } finally {
      setCompacting(false);
    }
  };

  // ---- messages waiting for the reply under way ----
  const [queue, setQueue] = useState<Queued[]>(() => queues.get(key) ?? []);
  /** The user stopped the reply, or one failed: what waits is not sent by itself. */
  const [held, setHeld] = useState(false);
  useEffect(() => {
    setQueue(queues.get(key) ?? []);
    setHeld(false);
  }, [key]);
  const changeQueue = (change: (all: Queued[]) => Queued[]) =>
    setQueue((all) => {
      const next = change(all);
      queues.set(key, next);
      return next;
    });
  const enqueue = (content: string, files: Attachment[] = []) =>
    changeQueue((all) => [...all, { id: `queued-${++queuedSeq}`, content, files }]);
  const editQueued = (id: string, content: string) =>
    changeQueue((all) => all.map((q) => (q.id === id ? { ...q, content } : q)));
  const removeQueued = (id: string) => changeQueue((all) => all.filter((q) => q.id !== id));
  const resumeQueue = () => setHeld(false);
  /** Stops any reply under way and sends the queued message as soon as the turn settles. */
  const sendQueuedNow = (id: string) => {
    if (cancelling || compacting || !ready) return;
    if (busy && !current.current) return;
    changeQueue((all) => promoteQueued(all, id));
    setHeld(false);
    if (busy) void cancel({ hold: false });
  };
  /** Stops any reply under way and sends this message ahead of anything else in the queue. */
  const sendNow = (content: string, files: Attachment[] = []) => {
    if (cancelling || compacting || !ready) return;
    if (!busy) {
      void send(content, files);
      return;
    }
    if (!current.current) return;
    changeQueue((all) => [{ id: `queued-${++queuedSeq}`, content, files }, ...all]);
    setHeld(false);
    void cancel({ hold: false });
  };

  const next = queue[0];
  useEffect(() => {
    if (!next || held || busy || requesting || cancelling || compacting || !ready || !active || sending.current) return;
    changeQueue((all) => all.filter((q) => q.id !== next.id));
    void send(next.content, next.files).then((reply) => {
      if (reply) return;
      setHeld(true);
      if (refused.current) changeQueue((all) => [next, ...all]);
    });
  }, [next, held, busy, requesting, cancelling, compacting, ready, active]);

  /** Whether it was switched. */
  const switchModel = async (change: ModelChange) => {
    try {
      setError("");
      const next = await api.switchModel((await ensureSession()).id, change);
      adopt(next);
      // Older servers ignore the field, which must not look like it worked.
      if (change.effort && effortOf(next) === undefined) {
        setError("이 서버는 아직 추론 강도 설정을 지원하지 않습니다.");
      }
      return true;
    } catch (e) {
      setError((e as Error).message);
      return false;
    }
  };

  const restart = () => {
    const prevId = current.current?.id;
    const at = new Date().toISOString();
    clearedAts.set(key, at);
    if (prevId) clearedSessionIds.set(key, prevId);
    setClearedAt(at);
    adopt(null);
    setMessages([]);
    setPartial("");
    setError("");
    void ensureSession({ keepCleared: true }).catch((e: Error) => setError(e.message));
  };

  return {
    /** The AI of the conversation, also before it has a session. */
    profileId: session?.ai_profile_id ?? profileId,
    session,
    clearedAt,
    effort: effortOf(session) ?? null,
    ready,
    messages,
    partial,
    busy,
    startedAt,
    durations,
    cancelling,
    compacting,
    error,
    attachments,
    send,
    cancel,
    compact,
    switchModel,
    restart,
    queue,
    /** What waits is not sent by itself until `resumeQueue`. */
    held,
    enqueue,
    editQueued,
    removeQueued,
    resumeQueue,
    sendQueuedNow,
    sendNow,
  };
}

export type Chat = ReturnType<typeof useChat>;
