import { useCallback, useState } from "react";

/** A file of a project, its uncommitted changes, a shell in its folder, the AI's browser, or a worker by its id. */
export interface TabTarget {
  kind: "file" | "diff" | "terminal" | "browser" | "worker";
  path: string;
  label: string;
}

export interface OpenTab extends TabTarget {
  id: string;
}

export interface ProjectTabs {
  tabs: OpenTab[];
  /** The tab on screen; null for the chat. */
  activeId: string | null;
  /** Grows whenever the tab on screen should be read again from the server. */
  revision: number;
}

/** Each workspace has one terminal, so opening it again shows the running shell. */
export const TERMINAL_TAB: OpenTab = { id: "terminal:", kind: "terminal", path: "", label: "터미널" };

/** There is one AI browser, so each workspace has one tab for it. */
export const BROWSER_TAB: OpenTab = { id: "browser:", kind: "browser", path: "", label: "브라우저" };

export const NO_TABS: ProjectTabs = { tabs: [], activeId: null, revision: 0 };

/** What a worker is doing. */
export const workerTab = ({ id, title }: { id: string; title: string }): TabTarget => ({
  kind: "worker",
  path: id,
  label: title,
});

/** Shows the target, in its own tab if it has one already. */
export function openTab(state: ProjectTabs, target: TabTarget): ProjectTabs {
  const id = `${target.kind}:${target.path}`;
  const known = state.tabs.some((t) => t.id === id);
  return {
    tabs: known ? state.tabs : [...state.tabs, { ...target, id }],
    activeId: id,
    revision: state.revision + 1,
  };
}

/** The neighbor takes over when the tab on screen closes; after the last one, the chat. */
export function closeTab(state: ProjectTabs, id: string): ProjectTabs {
  const at = state.tabs.findIndex((t) => t.id === id);
  if (at < 0) return state;
  const tabs = state.tabs.filter((t) => t.id !== id);
  const activeId = state.activeId === id ? ((tabs[at] ?? tabs[at - 1])?.id ?? null) : state.activeId;
  return { ...state, tabs, activeId };
}

/** The open tabs of every project, so they survive switching the AI or the project. */
export function useOpenTabs() {
  const [all, setAll] = useState<Record<string, ProjectTabs>>({});
  const update = useCallback(
    (projectId: string, change: (state: ProjectTabs) => ProjectTabs) =>
      setAll((current) => ({ ...current, [projectId]: change(current[projectId] ?? NO_TABS) })),
    [],
  );
  return {
    of: (projectId: string | undefined) => (projectId && all[projectId]) || NO_TABS,
    open: useCallback((projectId: string, target: TabTarget) => update(projectId, (s) => openTab(s, target)), [update]),
    close: useCallback((projectId: string, id: string) => update(projectId, (s) => closeTab(s, id)), [update]),
    select: useCallback(
      (projectId: string, activeId: string | null) => update(projectId, (s) => ({ ...s, activeId })),
      [update],
    ),
    refresh: useCallback(
      (projectId: string) => update(projectId, (s) => ({ ...s, revision: s.revision + 1 })),
      [update],
    ),
  };
}
