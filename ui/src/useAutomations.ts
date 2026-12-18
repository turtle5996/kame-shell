import { useCallback, useEffect, useRef, useState } from "react";
import { api, onEvent, type Link } from "./api";
import type { Automation, CreateAutomationRequest } from "./types";

export type Automations = ReturnType<typeof useAutomations>;

/** Prompts that the server runs by itself. */
export function useAutomations(link: Link) {
  /** Undefined until the server has answered. */
  const [list, setList] = useState<Automation[]>();
  const [error, setError] = useState("");
  /** Grows with every run, which tells the run history to load again. */
  const [runCount, setRunCount] = useState(0);

  /** Counts the reads, so that an answer overtaken by a later one is dropped. */
  const turn = useRef(0);

  const reload = useCallback(() => {
    const own = ++turn.current;
    return api.automations().then(
      (all) => {
        if (turn.current !== own) return;
        setList(all ?? []);
        setError("");
      },
      (e: Error) => {
        if (turn.current === own) setError(e.message);
      },
    );
  }, []);

  useEffect(() => {
    if (link !== "online") return;
    void reload();
    return onEvent((event) => {
      // A run also moves the last and next run times.
      if (event.type === "automation.triggered") setRunCount((n) => n + 1);
      else if (event.type !== "automations.updated") return;
      void reload();
    });
  }, [link, reload]);

  const create = useCallback(async (request: CreateAutomationRequest) => {
    const created = await api.createAutomation(request);
    setList((all) => [...(all ?? []).filter((a) => a.id !== created.id), created]);
    return created;
  }, []);
  const update = useCallback(async (id: string, change: Partial<CreateAutomationRequest>) => {
    const updated = await api.updateAutomation(id, change);
    setList((all) => all?.map((a) => (a.id === id ? updated : a)));
  }, []);
  const remove = useCallback(async (id: string) => {
    await api.deleteAutomation(id);
    setList((all) => all?.filter((a) => a.id !== id));
  }, []);
  const runNow = useCallback(
    async (id: string) => {
      const run = await api.runAutomation(id);
      setRunCount((n) => n + 1);
      void reload();
      return run;
    },
    [reload],
  );

  return { list, error, runCount, reload, create, update, remove, runNow };
}
