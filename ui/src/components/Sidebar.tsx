import { useState, type ReactNode } from "react";
import type { AiProfile, Node, Project, Worktree } from "../types";
import { clearWorkspaceStatus, useWorkspaceStatus } from "../useChat";
import { childWorktrees, mainWorktree, workspaceKey } from "../useWorktrees";
import { BranchModal } from "./BranchModal";
import { SettingsIcon } from "./Icons";
import {
  PlaceRows,
  ProjectRow,
  SelectionBar,
  SelectionContext,
  type Picked,
  type Place,
  type Selection,
} from "./SidebarRows";

export { BranchIcon, StatusMark } from "./SidebarRows";

/** Copies of one project on several servers, shown as one. */
export interface ProjectGroup {
  key: string;
  /** In the order they came in. */
  members: Project[];
}

/**
 * Git projects with the same first commit are the same project on other servers,
 * whatever they are named there. A name alone proves nothing, so without a known
 * repository a project stays on its own. The order stays.
 */
export function groupProjects(projects: readonly Project[]): ProjectGroup[] {
  const groups = new Map<string, ProjectGroup>();
  for (const project of projects) {
    const key =
      project.kind === "git" && project.repo_id ? `repo:${project.repo_id}` : `id:${project.id}`;
    const group = groups.get(key);
    if (group) group.members.push(project);
    else groups.set(key, { key, members: [project] });
  }
  return [...groups.values()];
}

/** Why projects of the same name are shown apart; undefined when the name is not shared. */
export function namesakeNote(group: ProjectGroup, all: readonly ProjectGroup[]): string | undefined {
  const name = group.members[0]?.name;
  if (all.filter((g) => g.members[0]?.name === name).length < 2) return undefined;
  return group.members[0]?.repo_id
    ? "이름은 같지만 다른 git 저장소입니다"
    : "같은 저장소인지 확인할 수 없어 따로 표시합니다";
}

/** Pinned projects first; otherwise the order stays. */
export function pinnedFirst<T extends { id: string }>(projects: readonly T[], pinnedIds: readonly string[]): T[] {
  const pinned = new Set(pinnedIds);
  return [...projects.filter((p) => pinned.has(p.id)), ...projects.filter((p) => !pinned.has(p.id))];
}

interface Props {
  projects: Project[];
  nodes: Node[];
  profiles: AiProfile[];
  selectedId?: string;
  /** By project id, the main checkouts included. */
  worktrees: Readonly<Record<string, Worktree[]>>;
  /** The branch workspace that is open; null for the main checkout. */
  activeWorktreeId: string | null;
  /** Without a worktree, the main checkout is opened. */
  onSelect: (project: Project, worktree?: Worktree) => void;
  /**
   * Makes a branch workspace and opens it; a new branch starts at `base`. With a
   * `nodeId`, the repository is copied to that server first.
   */
  onCreateWorktree: (project: Project, branch: string, base?: string, nodeId?: string) => Promise<void>;
  /** Deletes a branch workspace together with its branch. */
  onDeleteWorktree: (worktree: Worktree) => Promise<void>;
  /** Opens a workspace with its terminal; without a worktree, that of the main checkout. */
  onTerminal: (project: Project, worktree?: Worktree) => void;
  /** Whether the files of a project can be shown in the Finder of this machine. */
  inFinder: (project: Project) => boolean;
  pinnedIds: readonly string[];
  onPin: (project: Project, pinned: boolean) => void;
  onAdd: () => void;
  onDelete: (project: Project) => Promise<void>;
  onSettings: () => void;
  onAutomations: () => void;
  onOpenHub: () => void;
  /** The all-servers hub is showing. */
  hubOpen: boolean;
  onOpenTasks: () => void;
  /** The task board is showing. */
  tasksOpen: boolean;
  onOpenGoogle: () => void;
  /** The Google calendar/mail view is showing. */
  googleOpen: boolean;
  playlistsOpen: boolean;
  onOpenPlaylists: () => void;
  /** Tasks that are not done yet. */
  taskCount: number;
  /** Automations that are switched on. */
  automationCount: number;
}

export function Sidebar(props: Props) {
  const { projects, nodes, profiles, selectedId, onSelect, onAdd, onDelete } = props;
  const { worktrees, activeWorktreeId, onCreateWorktree, onDeleteWorktree } = props;
  const { onTerminal, inFinder, pinnedIds, onPin } = props;
  const { onSettings, onAutomations, automationCount } = props;
  const { onOpenHub, hubOpen, onOpenTasks, tasksOpen, onOpenGoogle, googleOpen, playlistsOpen, onOpenPlaylists, taskCount } = props;
  const statuses = useWorkspaceStatus();
  const [collapsed, setCollapsed] = useState(false);
  const [query, setQuery] = useState("");
  const [branching, setBranching] = useState<{
    copies: Project[];
    projectId: string;
    base?: string;
  }>();
  const [picked, setPicked] = useState<ReadonlyMap<string, Picked>>(new Map());

  // Those deleted meanwhile, also elsewhere, are no longer chosen.
  const chosen = [...picked.values()].filter(({ project, worktree }) =>
    (worktrees[project.id] ?? []).some((w) => w.id === worktree.id),
  );
  const selection: Selection = {
    count: chosen.length,
    has: (worktree) => chosen.some((c) => c.worktree.id === worktree.id),
    toggle: (project, worktree) =>
      setPicked((now) => {
        const next = new Map(now);
        if (next.has(worktree.id)) next.delete(worktree.id);
        else next.set(worktree.id, { project, worktree });
        return next;
      }),
    clear: () => setPicked(new Map()),
  };

  if (collapsed) {
    return (
      <nav className="flex w-10 shrink-0 flex-col justify-between border-r border-line bg-panel p-1.5">
        <IconButton label="사이드바 펼치기" onClick={() => setCollapsed(false)}>
          »
        </IconButton>
        <IconButton label="설정" onClick={onSettings}>
          <SettingsIcon />
        </IconButton>
      </nav>
    );
  }

  const wanted = query.trim().toLowerCase();
  const visible = pinnedFirst(projects, pinnedIds).filter((p) =>
    `${p.name} ${p.root_path}`.toLowerCase().includes(wanted),
  );
  const groups = groupProjects(visible);

  return (
    <nav className="flex w-60 shrink-0 flex-col border-r border-line bg-panel">
      <div className="flex items-center gap-1 p-2">
        <input
          type="search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="프로젝트 검색"
          aria-label="프로젝트 검색"
          className="min-w-0 flex-1 rounded-md border border-line bg-ink px-2 py-1 placeholder:text-muted"
        />
        <IconButton label="사이드바 접기" onClick={() => setCollapsed(true)}>
          «
        </IconButton>
      </div>
      <div className="px-2 text-muted">
        <button
          type="button"
          aria-current={hubOpen ? "page" : undefined}
          onClick={onOpenHub}
          className={`flex w-full items-center justify-between rounded-md px-2 py-1.5 hover:text-text ${
            hubOpen ? "bg-shell-deep/50 text-text" : "hover:bg-raised"
          }`}
        >
          전체 서버
          {nodes.length > 0 && (
            <span className="text-[11px] tabular-nums" aria-label={`서버 ${nodes.length}대`}>
              {nodes.length}
            </span>
          )}
        </button>
        <button
          type="button"
          aria-current={tasksOpen ? "page" : undefined}
          onClick={onOpenTasks}
          className={`flex w-full items-center justify-between rounded-md px-2 py-1.5 hover:text-text ${
            tasksOpen ? "bg-shell-deep/50 text-text" : "hover:bg-raised"
          }`}
        >
          작업
          {taskCount > 0 && (
            <span className="text-[11px] tabular-nums" aria-label={`남은 작업 ${taskCount}개`}>
              {taskCount}
            </span>
          )}
        </button>
        <button
          type="button"
          aria-current={googleOpen ? "page" : undefined}
          onClick={onOpenGoogle}
          className={`flex w-full items-center justify-between rounded-md px-2 py-1.5 hover:text-text ${
            googleOpen ? "bg-shell-deep/50 text-text" : "hover:bg-raised"
          }`}
        >
          캘린더 · 메일
        </button>
        <button
          type="button"
          aria-current={playlistsOpen ? "page" : undefined}
          onClick={onOpenPlaylists}
          className={`flex w-full items-center justify-between rounded-md px-2 py-1.5 hover:text-text ${
            playlistsOpen ? "bg-shell-deep/50 text-text" : "hover:bg-raised"
          }`}
        >
          재생목록
        </button>
        <button
          type="button"
          onClick={onAutomations}
          className="flex w-full items-center justify-between rounded-md px-2 py-1.5 hover:bg-raised hover:text-text"
        >
          자동화
          {automationCount > 0 && (
            <span className="text-[11px] tabular-nums" aria-label={`켜진 자동화 ${automationCount}개`}>
              {automationCount}
            </span>
          )}
        </button>
      </div>

      <div className="mt-3 flex items-center justify-between pr-2 pl-4">
        <h2 className="font-semibold text-muted">프로젝트</h2>
        <IconButton label="프로젝트 추가" onClick={onAdd}>
          +
        </IconButton>
      </div>
      <SelectionContext.Provider value={selection}>
        <ul className="min-h-0 flex-1 overflow-y-auto p-2">
          {groups.map((group) => {
            const { members } = group;
            // The same one always, so that the row does not change when another copy is opened.
            const primary = members[0]!;
            const merged = members.length > 1;
            const placeOf = (project: Project): Place => ({
              project,
              node: nodes.find((n) => n.id === project.node_id),
              mainBranch: mainWorktree(project, worktrees[project.id])?.branch,
              worktrees: childWorktrees(project, worktrees[project.id]),
              activeWorktreeId: project.id === selectedId ? activeWorktreeId : null,
              mainSelected: project.id === selectedId && activeWorktreeId === null,
              statusOf: (worktree) => statuses[workspaceKey(project.id, worktree?.id)],
              onSelect: (worktree) => {
                clearWorkspaceStatus(project.id, worktree?.id);
                onSelect(project, worktree);
              },
              onTerminal: (worktree) => onTerminal(project, worktree),
              onDeleteWorktree,
              onBranchFrom: (worktree) =>
                setBranching({
                  copies: members,
                  projectId: project.id,
                  base: worktree?.branch,
                }),
              inFinder: inFinder(project),
            });
            const places = members.map(placeOf);
            const main = places.find((p) => p.project === primary)!;
            return (
              <ProjectRow
                key={group.key}
                project={primary}
                node={main.node}
                otherNodes={places.flatMap((p) => (p.project !== primary && p.node ? [p.node] : []))}
                namesake={namesakeNote(group, groups)}
                profile={profiles.find((p) => p.id === primary.default_ai_profile_id)}
                selected={members.some((p) => p.id === selectedId)}
                mainBranch={main.mainBranch}
                worktrees={merged ? [] : main.worktrees}
                activeWorktreeId={main.activeWorktreeId}
                // Several servers: their checkouts are listed below, each with its server.
                statusOf={merged ? (worktree) => (worktree ? main.statusOf(worktree) : undefined) : main.statusOf}
                mainSelected={!merged && main.mainSelected}
                onSelect={main.onSelect}
                onBranchFrom={(worktree) =>
                  setBranching({
                    copies: members,
                    projectId: primary.id,
                    base: worktree?.branch,
                  })
                }
                onDeleteWorktree={onDeleteWorktree}
                onTerminal={main.onTerminal}
                inFinder={main.inFinder}
                pinned={members.some((p) => pinnedIds.includes(p.id))}
                onPin={(pinned) => members.forEach((p) => onPin(p, pinned))}
                onDelete={() => onDelete(primary)}
              >
                {merged && (
                  <ul
                    aria-label={`${primary.name} 서버별 작업공간`}
                    className="mb-1 ml-3.5 border-l border-line pl-1.5"
                  >
                    {places.map((place) => (
                      <PlaceRows key={place.project.id} place={place} />
                    ))}
                  </ul>
                )}
              </ProjectRow>
            );
          })}
          {visible.length === 0 && (
            <li className="px-2 text-muted">
              {wanted ? "일치하는 프로젝트가 없습니다." : "+ 를 눌러 프로젝트를 추가하세요."}
            </li>
          )}
        </ul>
      </SelectionContext.Provider>
      {chosen.length > 0 && (
        <SelectionBar chosen={chosen} onDeleteWorktree={onDeleteWorktree} onClear={selection.clear} />
      )}
      {branching && (
        <BranchModal
          copies={branching.copies}
          nodes={nodes}
          worktrees={worktrees}
          initialProjectId={branching.projectId}
          initialBase={branching.base}
          onCreate={onCreateWorktree}
          onClose={() => setBranching(undefined)}
        />
      )}
      <div className="border-t border-line p-2">
        <button
          type="button"
          onClick={onSettings}
          className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-muted hover:bg-raised hover:text-text"
        >
          <SettingsIcon />
          설정
        </button>
      </div>
    </nav>
  );
}

function IconButton(props: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-label={props.label}
      title={props.label}
      onClick={props.onClick}
      className="grid size-7 shrink-0 place-items-center rounded-md text-base leading-none text-muted hover:bg-raised hover:text-text"
    >
      {props.children}
    </button>
  );
}
