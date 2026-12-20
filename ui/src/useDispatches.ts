import { useEffect, useState } from "react";
import { api, onEvent } from "./api";
import type { Message, Session } from "./types";

/** Work sent here from elsewhere: `kame ask` from another AI, or a live voice call. */
export interface Dispatch {
  id: string;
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
      source: session.source as Dispatch["source"],
      prompt: m.content,
      reply,
      busy: reply === undefined && !!session.busy,
    });
  });
  return found.reverse();
}

/** Recent dispatches to a project, or to a node's chats outside any project when `projectId` is null. */
export function useDispatches(projectId: string | null, nodeId: string | undefined, active: boolean): Dispatch[] {
  const [dispatches, setDispatches] = useState<Dispatch[]>([]);
  useEffect(() => {
    if (!active || (projectId === null && !nodeId)) {
      setDispatches([]);
      return;
    }
    let stale = false;
    const load = async () => {
      const sessions = projectId ? await api.projectSessions(projectId) : await api.allSessions();
      const mine = sessions
        .filter((s) => isDispatch(s) && (projectId ? s.project_id === projectId : !s.project_id && s.node_id === nodeId))
        .slice(0, MAX_SESSIONS);
      const found = await Promise.all(mine.map(async (s) => toDispatches(s, await api.messages(s.id))));
      if (!stale) setDispatches(found.flat().slice(0, MAX_DISPATCHES));
    };
    const refresh = () => void load().catch(() => {});
    refresh();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const stop = onEvent((event) => {
      if (event.type !== "turn.state" && event.type !== "message.done" && event.type !== "message.failed") return;
      clearTimeout(timer);
      timer = setTimeout(refresh, REFRESH_MS);
    });
    return () => {
      stale = true;
      clearTimeout(timer);
      stop();
    };
  }, [projectId, nodeId, active]);
  return dispatches;
}
