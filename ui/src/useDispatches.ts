import { useCallback, useEffect, useRef, useState } from "react";
import { api, onEvent } from "./api";
import type { Message, Session } from "./types";

/** Work sent here from elsewhere: `kame ask` from another AI, or a live voice call. */
export interface Dispatch {
  id: string;
  sessionId: string;
  aiProfileId: string;
  replyId?: string;
  source: "ask" | "voice";
  prompt: string;
  createdAt?: string;
  /** Missing while it is being written. */
  reply?: string;
  replyCreatedAt?: string;
  busy: boolean;
  busySince?: string | null;
  /** True only for the newest unanswered prompt in this session, where a live turn belongs. */
  latestUnanswered: boolean;
}

export type TimelineItem =
  | { kind: "message"; key: string; time: number; order: number; message: Message }
  | { kind: "dispatch"; key: string; time: number; order: number; dispatch: Dispatch };

const MAX_SESSIONS = 6;
const MAX_DISPATCHES = 12;
/** Short coalesce window so rapid turn/message events settle together. */
const REFRESH_MS = 120;
const COMPUTER_TASK_TAG = "[라이브 음성 컴퓨터 작업]";

const isDispatch = (s: Session) => s.source === "ask" || s.source === "voice";
const matchesScope = (s: Session, projectId: string | null, nodeId: string | undefined) =>
  projectId ? s.project_id === projectId : !s.project_id && s.node_id === nodeId;

const parseTime = (iso?: string | null) => {
  if (!iso) return Number.MAX_SAFE_INTEGER;
  const ms = Date.parse(iso);
  return Number.isFinite(ms) ? ms : Number.MAX_SAFE_INTEGER;
};

/** Cleans internal wrapper text (such as live voice computer-task instructions) for display in chat. */
export function formatDispatchPrompt(source: Dispatch["source"], prompt: string): { label: string; body: string } {
  if (source === "voice") {
    if (prompt.startsWith(COMPUTER_TASK_TAG)) {
      const match = /\n+요청:\s*/.exec(prompt);
      const body = match ? prompt.slice(match.index + match[0].length).trim() : prompt;
      return { label: "클로버 · 컴퓨터 작업", body: body || prompt };
    }
    return { label: "클로버 지시", body: prompt };
  }
  return { label: "외부 지시", body: prompt };
}

/** The exchanges of a session, oldest first so they sit chronologically in chat. */
export function toDispatches(session: Session, messages: Message[]): Dispatch[] {
  const found: Dispatch[] = [];
  messages.forEach((m, i) => {
    if (m.role !== "user") return;
    const next = messages.slice(i + 1).find((n) => n.role === "user" || n.role === "assistant");
    const reply = next?.role === "assistant" ? next.content : undefined;
    const latestUnanswered = next === undefined;
    found.push({
      id: m.id,
      sessionId: session.id,
      aiProfileId: session.ai_profile_id,
      replyId: next?.role === "assistant" ? next.id : undefined,
      source: session.source as Dispatch["source"],
      prompt: m.content,
      createdAt: m.created_at,
      reply,
      replyCreatedAt: next?.role === "assistant" ? next.created_at : undefined,
      busy: latestUnanswered && !!session.busy,
      busySince: latestUnanswered ? session.busy_since : undefined,
      latestUnanswered,
    });
  });
  return found;
}

/** When there is an older UI session before the current one, ignore dispatches from before that reset. */
export function previousUiCutoff(
  sessions: readonly Session[],
  projectId: string | null,
  nodeId: string | undefined,
): string | undefined {
  const ui = sessions
    .filter((s) => s.source === "ui" && matchesScope(s, projectId, nodeId))
    .sort((a, b) => parseTime(b.updated_at ?? b.created_at) - parseTime(a.updated_at ?? a.created_at));
  return ui.length > 1 ? (ui[1]?.updated_at ?? ui[1]?.created_at) : undefined;
}

export function filterDispatchesSince(dispatches: readonly Dispatch[], since?: string): Dispatch[] {
  const cutoff = since ? Date.parse(since) : NaN;
  const filtered = Number.isFinite(cutoff)
    ? dispatches.filter((d) => d.busy || !d.createdAt || (Date.parse(d.createdAt) || 0) > cutoff)
    : [...dispatches];
  return filtered
    .sort((a, b) => parseTime(a.createdAt) - parseTime(b.createdAt))
    .slice(-MAX_DISPATCHES);
}

/** Combines regular UI messages and external/voice dispatches in chronological order. */
export function mergeChatTimeline(messages: readonly Message[], dispatches: readonly Dispatch[]): TimelineItem[] {
  const items: TimelineItem[] = [
    ...messages.map((message, i) => ({
      kind: "message" as const,
      key: message.id,
      time: parseTime(message.created_at),
      order: i,
      message,
    })),
    ...dispatches.map((dispatch, i) => ({
      kind: "dispatch" as const,
      key: `dispatch:${dispatch.id}`,
      time: parseTime(dispatch.createdAt),
      order: messages.length + i,
      dispatch,
    })),
  ];
  return items.sort((a, b) => a.time - b.time || a.order - b.order);
}

/** Recent dispatches to a project, or to a node's chats outside any project when `projectId` is null. */
export function useDispatches(
  projectId: string | null,
  nodeId: string | undefined,
  active: boolean,
  clearedAt?: string,
) {
  const [dispatches, setDispatches] = useState<Dispatch[]>([]);
  const knownUnanswered = useRef<Set<string>>(new Set());

  const load = useCallback(async () => {
    if (!active || (projectId === null && !nodeId)) {
      knownUnanswered.current = new Set();
      setDispatches([]);
      return;
    }
    const sessions = projectId ? await api.projectSessions(projectId) : await api.allSessions();
    const uiCutoff = previousUiCutoff(sessions, projectId, nodeId);
    const since =
      clearedAt && uiCutoff
        ? Date.parse(clearedAt) >= Date.parse(uiCutoff)
          ? clearedAt
          : uiCutoff
        : (clearedAt ?? uiCutoff);

    const mine = sessions
      .filter((s) => isDispatch(s) && matchesScope(s, projectId, nodeId))
      .slice(0, MAX_SESSIONS);
    const found = await Promise.all(mine.map(async (s) => toDispatches(s, await api.messages(s.id))));
    const visible = filterDispatchesSince(found.flat(), since);
    knownUnanswered.current = new Set(visible.filter((d) => d.latestUnanswered).map((d) => d.sessionId));
    setDispatches(visible);
  }, [projectId, nodeId, active, clearedAt]);

  useEffect(() => {
    if (!active || (projectId === null && !nodeId)) {
      knownUnanswered.current = new Set();
      setDispatches([]);
      return;
    }
    let stale = false;
    const refresh = () => {
      void load().catch(() => {});
    };
    refresh();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const deltaLoaded = new Set<string>();
    const schedule = (ms: number) => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (!stale) refresh();
      }, ms);
    };
    const stop = onEvent((event) => {
      if (event.type === "message.done" || event.type === "message.failed") {
        deltaLoaded.delete(event.data.session_id);
        schedule(20);
      } else if (event.type === "turn.state") {
        if (event.data.status !== "running") deltaLoaded.delete(event.data.session_id);
        schedule(event.data.status === "running" ? REFRESH_MS : 20);
      } else if (event.type === "message.delta") {
        const sid = event.data.session_id;
        // `turn.state(running)` fires right before the prompt row commits; reload once on first delta if missing.
        if (!knownUnanswered.current.has(sid) && !deltaLoaded.has(sid)) {
          deltaLoaded.add(sid);
          schedule(20);
        }
      }
    });
    return () => {
      stale = true;
      clearTimeout(timer);
      stop();
    };
  }, [load, projectId, nodeId, active]);

  const remove = useCallback(
    async (dispatch: Dispatch) => {
      if (dispatch.busy) return;
      await api.deleteMessage(dispatch.sessionId, dispatch.id);
      if (dispatch.replyId) {
        await api.deleteMessage(dispatch.sessionId, dispatch.replyId).catch(() => {});
      }
      const remaining = await api.messages(dispatch.sessionId).catch(() => []);
      if (!remaining.some((m) => m.role === "user")) {
        await api.deleteSession(dispatch.sessionId).catch(() => {});
      }
      await load().catch(() => {});
    },
    [load],
  );

  return { dispatches, remove };
}
