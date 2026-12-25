import { useCallback, useEffect, useRef, useState } from "react";
import { call as request, onEvent, type Link } from "./api";
import type { CreateTaskRequest, TaskColumn, TaskItem } from "./types";

export type Tasks = ReturnType<typeof useTasks>;

const call = <T,>(method: string, path: string, body?: unknown) =>
  request<T>(method, `/tasks${path}`, body);

/** States other than the four columns come from tasks that the AIs run themselves. */
export function columnOf({ status }: Pick<TaskItem, "status">): TaskColumn {
  switch (status) {
    case "running":
    case "in_progress":
    case "started":
      return "running";
    case "review":
    case "failed":
    case "error":
      return "review";
    case "done":
    case "completed":
    case "cancelled":
    case "canceled":
      return "done";
    default:
      return "todo";
  }
}

/** The task board, kept up to date by `task.status` events. */
export function useTasks(link: Link) {
  /** Undefined until the server has answered. */
  const [list, setList] = useState<TaskItem[]>();
  const [error, setError] = useState("");
  /** Tasks with a change on its way to the server. */
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  /** Only the answer to the latest request counts; a change outdates those before it. */
  const latest = useRef(0);

  const reload = useCallback(async () => {
    const request = ++latest.current;
    try {
      const all = await call<TaskItem[] | undefined>("GET", "");
      if (request !== latest.current) return;
      setList(all ?? []);
      setError("");
    } catch (e) {
      if (request === latest.current) setError((e as Error).message);
    }
  }, []);

  useEffect(() => {
    if (link !== "online") return;
    void reload();
    return onEvent((event) => {
      if (event.type === "task.status") void reload();
    });
  }, [link, reload]);

  const create = useCallback(
    async (request: CreateTaskRequest) => {
      await call<unknown>("POST", "", request);
      await reload();
    },
    [reload],
  );

  /** Whatever the outcome, the list ends up as the server has it. */
  const change = useCallback(
    async (id: string, request: () => Promise<unknown>) => {
      setBusy((all) => new Set(all).add(id));
      try {
        await request();
      } finally {
        await reload();
        setBusy((all) => new Set([...all].filter((other) => other !== id)));
      }
    },
    [reload],
  );
  /** Shown at once, before the server has answered. */
  const move = useCallback(
    (id: string, status: TaskColumn) => {
      latest.current++;
      setList((all) => all?.map((t) => (t.id === id ? { ...t, status } : t)));
      return change(id, () => call("PATCH", `/${encodeURIComponent(id)}`, { status }));
    },
    [change],
  );
  const remove = useCallback(
    (id: string) => change(id, () => call("DELETE", `/${encodeURIComponent(id)}`)),
    [change],
  );
  const removeMany = useCallback(
    async (ids: string[]) => {
      if (ids.length === 0) return;
      const target = new Set(ids);
      setBusy((all) => new Set([...all, ...target]));
      try {
        const results = await Promise.allSettled(
          ids.map((id) => call("DELETE", `/${encodeURIComponent(id)}`)),
        );
        const failed = results.find(
          (r): r is PromiseRejectedResult => r.status === "rejected",
        );
        if (failed) throw failed.reason;
      } finally {
        await reload();
        setBusy((all) => new Set([...all].filter((id) => !target.has(id))));
      }
    },
    [reload],
  );

  return { list, error, busy, reload, create, move, remove, removeMany };
}
