import { useCallback, useEffect, useState } from "react";
import { api, onEvent } from "./api";
import type { Message, Session } from "./types";

/** Work sent here from elsewhere: `kame ask` from another AI, or a live voice call. */
export interface Dispatch {
  id: string;
  sessionId: string;
  replyId?: string;
  source: "ask" | "voice";
  prompt: string;
  /** Missing while it is being written. */
  reply?: string;
  busy: boolean;
}

const MAX_SESSIONS = 5;
const MAX_DISPATCHES = 6;
/** Events of several sessions often come together. */
const REFRESH_MS = 500;

const isDispatch = (s: Session) => s.source === "ask" || s.source === "voice";

/** The exchanges of a session, the newest first. */
export function toDispatches(session: Session, messages: Message[]): Dispatch[] {
  const found: Dispatch[] = [];
  messages.forEach((m, i) => {
    if (m.role !== "user") return;
    const next = messages.slice(i + 1).find((n) => n.role === "user" || n.role === "assistant");
    const reply = next?.role === "assistant" ? next.content : undefined;
    found.push({
      id: m.id,
      sessionId: session.id,
      replyId: next?.role === "assistant" ? next.id : undefined,
      source: session.source as Dispatch["source"],
      prompt: m.content,
      reply,
      busy: reply === undefined && !!session.busy,
    });
  });
  return found.reverse();
}

/** Recent dispatches to a project, or to a node's chats outside any project when `projectId` is null. */
export function useDispatches(projectId: string | null, nodeId: string | undefined, active: boolean) {
  const [dispatches, setDispatches] = useState<Dispatch[]>([]);
  const load = useCallback(async () => {
    if (!active || (projectId === null && !nodeId)) {
      setDispatches([]);
      return;
    }
    const sessions = projectId ? await api.projectSessions(projectId) : await api.allSessions();
    const mine = sessions
      .filter((s) => isDispatch(s) && (projectId ? s.project_id === projectId : !s.project_id && s.node_id === nodeId))
      .slice(0, MAX_SESSIONS);
    const found = await Promise.all(mine.map(async (s) => toDispatches(s, await api.messages(s.id))));
    setDispatches(found.flat().slice(0, MAX_DISPATCHES));
  }, [projectId, nodeId, active]);

  useEffect(() => {
    if (!active || (projectId === null && !nodeId)) {
      setDispatches([]);
      return;
    }
    let stale = false;
    const refresh = () => {
      void load().catch(() => {});
    };
    refresh();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const stop = onEvent((event) => {
      if (event.type !== "turn.state" && event.type !== "message.done" && event.type !== "message.failed") return;
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (!stale) refresh();
      }, REFRESH_MS);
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

  const clearAll = useCallback(async () => {
    const busySessions = new Set(dispatches.filter((d) => d.busy).map((d) => d.sessionId));
    const sessions = projectId ? await api.projectSessions(projectId) : await api.allSessions();
    const mine = sessions.filter(
      (s) =>
        isDispatch(s) &&
        !s.busy &&
        !busySessions.has(s.id) &&
        (projectId ? s.project_id === projectId : !s.project_id && s.node_id === nodeId),
    );
    await Promise.all(mine.map((s) => api.deleteSession(s.id).catch(() => {})));
    await load().catch(() => {});
  }, [dispatches, load, projectId, nodeId]);

  return { dispatches, remove, clearAll };
}
