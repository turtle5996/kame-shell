import { useCallback, useEffect, useRef, useState } from "react";
import { api, onEvent, type Link } from "./api";
import type { Project, Session, Worktree } from "./types";

/** Windows servers may answer with either separator. */
const samePath = (a: string, b: string) => {
  const plain = (path: string) => path.replace(/\\/g, "/").replace(/\/+$/, "");
  return plain(a) === plain(b);
};

/** The branch workspaces of a project, without its main checkout, which the server lists as well. */
export const childWorktrees = (project: Project, all: readonly Worktree[] = []): Worktree[] =>
  project.kind === "git"
    ? all.filter((w) => w.project_id === project.id && !samePath(w.path, project.root_path))
    : [];

/** The main checkout of a git project, which carries its currently checked-out branch. */
export const mainWorktree = (project: Project, all: readonly Worktree[] = []): Worktree | undefined =>
  project.kind === "git"
    ? all.find((w) => w.project_id === project.id && samePath(w.path, project.root_path))
    : undefined;

/** What is wrong with the name of a new branch, by the rules of git; empty when it can be used. */
export function branchError(name: string, taken: readonly string[] = []): string {
  if (!name) return "브랜치 이름을 입력하세요.";
  if (/\s/.test(name)) return "브랜치 이름에는 공백을 쓸 수 없습니다.";
  const invalid = /[\x00-\x1f\x7f~^:?*[\\]|\.\.|@\{|\/\/|^[-/]|[/.]$|^@$/.test(name);
  if (invalid || name.split("/").some((part) => part.startsWith(".") || part.endsWith(".lock"))) {
    return "브랜치 이름으로 쓸 수 없는 형식입니다.";
  }
  if (taken.includes(name)) return `'${name}' 브랜치의 작업공간이 이미 있습니다.`;
  return "";
}

/** Whether a conversation belongs to this workspace; without a worktree, to the main checkout. */
export const inWorkspace = (
  session: Pick<Session, "project_id" | "worktree_id">,
  projectId: string | null,
  worktreeId: string | null = null,
): boolean => session.project_id === projectId && (session.worktree_id ?? null) === worktreeId;

/** Tells the workspaces of a project apart, for what is kept by each: open tabs, drafts, chats. */
export const workspaceKey = (projectId: string, worktreeId?: string | null): string =>
  worktreeId ? `${projectId}@${worktreeId}` : projectId;

type ByProject = Readonly<Record<string, Worktree[]>>;

/** The worktrees of all git projects, by project id. */
export function useWorktrees(projects: readonly Project[], link: Link) {
  const [all, setAll] = useState<ByProject>({});
  /** Counts reads and changes by project, so an answer from before a change is dropped. */
  const turns = useRef<Record<string, number>>({});

  const change = useCallback((projectId: string, update: (list: Worktree[]) => Worktree[]) => {
    turns.current[projectId] = (turns.current[projectId] ?? 0) + 1;
    setAll((now) => ({ ...now, [projectId]: update(now[projectId] ?? []) }));
  }, []);

  /** Workers make worktrees too, so the list is read again whenever a project is opened. */
  const reload = useCallback((projectId: string) => {
    const turn = (turns.current[projectId] ?? 0) + 1;
    turns.current[projectId] = turn;
    api.worktrees(projectId).then(
      (list) => {
        if (turns.current[projectId] === turn) setAll((now) => ({ ...now, [projectId]: list }));
      },
      // The project itself still works; what was known stays.
      () => undefined,
    );
  }, []);

  const ids = projects.filter((p) => p.kind === "git").map((p) => p.id).join(" ");
  useEffect(() => {
    if (link === "online" && ids) ids.split(" ").forEach(reload);
  }, [ids, link, reload]);

  // Also made, merged and deleted by AIs, the CLI and other windows.
  useEffect(
    () =>
      onEvent((event) => {
        if (event.type === "worktrees.updated") reload(event.data.project_id);
      }),
    [reload],
  );

  const create = useCallback(
    async (projectId: string, branch: string, base?: string) => {
      const made = await api.createWorktree(projectId, branch, base);
      change(projectId, (list) => [...list.filter((w) => w.id !== made.id), made]);
      return made;
    },
    [change],
  );
  /** Deletes the branch as well. */
  const remove = useCallback(
    async (projectId: string, id: string) => {
      await api.deleteWorktree(projectId, id, true);
      change(projectId, (list) => list.filter((w) => w.id !== id));
    },
    [change],
  );

  return { all, reload, create, remove };
}
