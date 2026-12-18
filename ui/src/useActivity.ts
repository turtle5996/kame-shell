import { useEffect, useState } from "react";
import { findSession, onEvent, type Link } from "./api";
import type { TaskStatus } from "./types";

/**
 * Everything working right now: `ai:<profile id>`, `node:<node id>` (the
 * machine itself), or `chat:<node id>` (some AI there, but not known which).
 */
export type ActiveKeys = ReadonlySet<string>;

const NOBODY: ActiveKeys = new Set();
/** A stream that goes quiet is over; an announced turn ends with its own event. */
const STREAM_MS = 2_500;
const TURN_MS = 60 * 60_000;
const WORKING = new Set(["active", "busy", "working", "running", "started", "in_progress"]);

async function keyOf(task: Partial<TaskStatus>): Promise<string | undefined> {
  if (task.ai_profile_id) return `ai:${task.ai_profile_id}`;
  const session = task.session_id ? await findSession(task.session_id) : undefined;
  if (session) return `ai:${session.ai_profile_id}`;
  return task.node_id ? `node:${task.node_id}` : undefined;
}

/** Re-renders only when something starts or stops working, not on every delta. */
export function useActivity(link: Link): ActiveKeys {
  const [active, setActive] = useState<ActiveKeys>(NOBODY);

  useEffect(() => {
    // Ends of turns may have been missed while disconnected.
    if (link !== "online") return;
    const entries = new Map<string, { until: number; timer: number }>();
    /** Jobs on one node can overlap, so starts and ends are counted. */
    const jobs = new Map<string, number>();
    let closed = false;

    const publish = () => setActive(new Set(entries.keys()));
    const end = (key: string) => {
      clearTimeout(entries.get(key)?.timer);
      if (entries.delete(key)) publish();
    };
    const begin = (key: string, duration: number) => {
      const known = entries.get(key);
      const until = Math.max(known?.until ?? 0, performance.now() + duration);
      if (known?.until === until) return;
      clearTimeout(known?.timer);
      const timer = window.setTimeout(() => end(key), until - performance.now());
      entries.set(key, { until, timer });
      if (!known) publish();
    };
    const apply = async (task: Partial<TaskStatus>, duration: number | null) => {
      const key = await keyOf(task);
      if (!key || closed) return;
      if (duration === null) end(key);
      else begin(key, duration);
    };

    const stop = onEvent((event) => {
      switch (event.type) {
        case "node.activity": {
          const { to_node_id, kind, active } = event.data;
          const key = `${kind === "chat" ? "chat" : "node"}:${to_node_id}`;
          const count = Math.max(0, (jobs.get(key) ?? 0) + (active ? 1 : -1));
          jobs.set(key, count);
          if (count > 0) begin(key, TURN_MS);
          else end(key);
          break;
        }
        case "task.status":
          void apply(event.data, WORKING.has(event.data.status) ? TURN_MS : null);
          break;
        case "local.turn":
          void apply({ session_id: event.data.session_id }, event.data.active ? TURN_MS : null);
          break;
        case "message.delta":
          void apply({ session_id: event.data.session_id }, STREAM_MS);
          break;
        case "message.done":
        case "message.failed":
          void apply({ session_id: event.data.session_id }, null);
      }
    });
    return () => {
      closed = true;
      stop();
      entries.forEach((e) => clearTimeout(e.timer));
      setActive(NOBODY);
    };
  }, [link]);

  return active;
}
