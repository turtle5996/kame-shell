import {
  createContext,
  useContext,
  useEffect,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from "react";
import { api } from "../api";
import { FILE_MANAGER, revealInFinder } from "../finder";
import type { AiProfile, Node, Project, Worktree } from "../types";
import {
  clearWorkspaceStatus,
  dismissPermissions,
  useWorkspaceStatus,
  type PendingToolRef,
  type WorkspaceStatus,
} from "../useChat";
import { childWorktrees, mainWorktree, workspaceKey } from "../useWorktrees";
import { BranchModal } from "./BranchModal";
import { ContextMenu, type ContextMenuItem } from "./ContextMenu";
import { ExternalFolderIcon, SettingsIcon, TerminalIcon } from "./Icons";

/** How long a note about something that worked stays. A failure stays until it is closed. */
const NOTE_MS = 4000;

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
  const { onOpenHub, hubOpen, onOpenTasks, tasksOpen, taskCount } = props;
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

const STATUS_LABEL = {
  running: "AI 작업 중",
  done: "작업 완료",
  error: "작업 오류",
  permission: "권한 허용 필요",
};

function permissionTitle(permissions?: readonly PendingToolRef[]) {
  if (!permissions?.length) return STATUS_LABEL.permission;
  const tools = [...new Set(permissions.map((p) => p.toolName))];
  const shown = tools.slice(0, 3).join(", ");
  const more = tools.length > 3 ? ` 외 ${tools.length - 3}건` : "";
  return `${STATUS_LABEL.permission}: ${shown}${more} (우클릭 → 권한 경고 지우기)`;
}

function dismissPermissionItems(info?: WorkspaceStatus): ContextMenuItem[] {
  const ids = info?.status === "permission" ? info.permissions?.map((p) => p.id) ?? [] : [];
  if (ids.length === 0) return [];
  return [
    {
      label: "권한 경고 지우기",
      icon: <CheckIcon size={14} />,
      onClick: () => void dismissPermissions(ids),
    },
  ];
}

/** Whether an AI is at work in a workspace, waits for a permission, or how that ended. */
export function StatusMark({
  status,
  permissions,
}: {
  status?: WorkspaceStatus["status"];
  permissions?: readonly PendingToolRef[];
}) {
  if (!status) return null;
  if (status === "permission") {
    const title = permissionTitle(permissions);
    return (
      <span
        role="img"
        aria-label={title}
        title={title}
        data-status={status}
        className="permission-pulse shrink-0 text-amber-400"
      >
        <svg width={13} height={13} viewBox="0 0 12 12" fill="none" aria-hidden className="block">
          <path d="M6 1 11.25 10.5H.75L6 1Z" fill="currentColor" opacity="0.2" />
          <path d="M6 1 11.25 10.5H.75L6 1Z" stroke="currentColor" strokeWidth={1.25} strokeLinejoin="round" />
          <path d="M6 4.5v2.75" stroke="currentColor" strokeWidth={1.4} strokeLinecap="round" />
          <circle cx="6" cy="8.85" r="0.75" fill="currentColor" />
        </svg>
      </span>
    );
  }
  const color = {
    running: "text-emerald-400",
    done: "text-emerald-400",
    error: "text-red-400",
  }[status];
  return (
    <span
      role="img"
      aria-label={STATUS_LABEL[status]}
      title={STATUS_LABEL[status]}
      data-status={status}
      className={`shrink-0 ${color}`}
    >
      <svg
        width={12}
        height={12}
        viewBox="0 0 12 12"
        fill="none"
        stroke="currentColor"
        strokeWidth={status === "running" ? 1.5 : 1.75}
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden
        className={`block ${status === "running" ? "spinner" : ""}`}
      >
        {status === "running" && (
          <>
            <circle cx="6" cy="6" r="4.75" opacity="0.25" />
            <path d="M6 1.25A4.75 4.75 0 0 1 10.75 6" />
          </>
        )}
        {status === "done" && <path d="M2 6.5 4.75 9.25 10 3.25" />}
        {status === "error" && <path d="M2.75 2.75l6.5 6.5M9.25 2.75l-6.5 6.5" />}
      </svg>
    </span>
  );
}

interface Note {
  ok: boolean;
  message: string;
}

/** The menu of a row, and the note below it about what came of a choice. */
function useRowMenu(label: string, items: () => ContextMenuItem[]) {
  const [menu, setMenu] = useState<{
    x: number;
    y: number;
    items: ContextMenuItem[];
  }>();
  const [note, setNote] = useState<Note>();

  useEffect(() => {
    if (!note?.ok) return;
    const timer = setTimeout(() => setNote(undefined), NOTE_MS);
    return () => clearTimeout(timer);
  }, [note]);

  return {
    open: (e: MouseEvent) => {
      e.preventDefault();
      setMenu({ x: e.clientX, y: e.clientY, items: items() });
    },
    setNote,
    menu: menu && <ContextMenu {...menu} label={label} onClose={() => setMenu(undefined)} />,
    note: note && (
      <div
        role={note.ok ? "status" : "alert"}
        className={`my-0.5 flex items-start gap-1 rounded-md px-2 py-1 text-[11px] ${
          note.ok ? "bg-shell/10 text-shell" : "bg-danger/10 text-danger"
        }`}
      >
        <p className="selectable min-w-0 flex-1 break-words whitespace-pre-wrap">{note.message}</p>
        <button type="button" aria-label="알림 닫기" onClick={() => setNote(undefined)} className="px-0.5">
          ✕
        </button>
      </div>
    ),
  };
}

/** What can be done with the folder of a project or a worktree. */
function folderItems(path: string, inFinder: boolean, setNote: (note: Note) => void): ContextMenuItem[] {
  const failed = (e: unknown) => setNote({ ok: false, message: e instanceof Error ? e.message : String(e) });
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(path);
      setNote({ ok: true, message: "경로를 복사했습니다." });
    } catch {
      setNote({ ok: false, message: "경로를 복사하지 못했습니다." });
    }
  };
  return [
    ...(inFinder
      ? [
          {
            label: `${FILE_MANAGER}에서 보기`,
            icon: <ExternalFolderIcon size={14} />,
            onClick: () => void revealInFinder(path).catch(failed),
          },
        ]
      : []),
    { label: "경로 복사", icon: <CopyIcon />, onClick: () => void copy() },
  ];
}

interface ConfirmProps {
  title: string;
  text: string;
  /** Names the button that goes ahead. */
  action: string;
  danger?: boolean;
  working: boolean;
  error: string;
  onCancel: () => void;
  onConfirm: () => void;
}

/** Takes the place of a row until it is answered. */
function InlineConfirm({ title, text, action, danger, working, error, onCancel, onConfirm }: ConfirmProps) {
  return (
    <div
      role="group"
      aria-label={`${title} ${action}`}
      className="my-0.5 rounded-md border border-line bg-raised px-2 py-1.5"
      onKeyDown={(e: KeyboardEvent) => {
        if (e.key !== "Escape") return;
        e.preventDefault(); // Escape also leaves the workspace
        if (!working) onCancel();
      }}
    >
      <p className="truncate font-medium">{title}</p>
      <p className="text-[11px] text-muted">{text}</p>
      {error && (
        <p role="alert" className="selectable text-[11px] break-words text-danger">
          {error}
        </p>
      )}
      <div className="mt-1.5 flex justify-end gap-1.5 text-xs">
        <button
          type="button"
          autoFocus
          disabled={working}
          onClick={onCancel}
          className="rounded-md px-2 py-0.5 text-muted hover:bg-line hover:text-text disabled:opacity-40"
        >
          취소
        </button>
        <button
          type="button"
          disabled={working}
          onClick={onConfirm}
          className={`rounded-md border px-2 py-0.5 disabled:opacity-40 ${
            danger ? "border-danger/50 text-danger hover:bg-danger/10" : "border-shell/50 text-shell hover:bg-shell/10"
          }`}
        >
          {working ? `${action} 중…` : action}
        </button>
      </div>
    </div>
  );
}

/** One copy of a project, on one server, with what can be done with it. */
interface Place {
  project: Project;
  node?: Node;
  /** The branch currently checked out in the main copy. */
  mainBranch?: string;
  /** Without the main checkout. */
  worktrees: Worktree[];
  activeWorktreeId: string | null;
  mainSelected: boolean;
  statusOf: (worktree?: Worktree) => WorkspaceStatus | undefined;
  onSelect: (worktree?: Worktree) => void;
  onTerminal: (worktree?: Worktree) => void;
  onDeleteWorktree: (worktree: Worktree) => Promise<void>;
  /** Asks for a new branch workspace, starting at this one's branch. */
  onBranchFrom: (worktree?: Worktree) => void;
  inFinder: boolean;
}

function NodeTag({ node }: { node: Node }) {
  return (
    <span
      className="max-w-28 shrink-0 truncate rounded-sm border px-1 text-[10px] leading-4"
      style={{
        borderColor: `color-mix(in srgb, ${node.accent_color} 45%, transparent)`,
      }}
    >
      {node.name}
    </span>
  );
}

/** The main checkout of a copy on one server, and its branch workspaces. */
function PlaceRows({ place }: { place: Place }) {
  const { project, node, worktrees, activeWorktreeId, mainSelected, statusOf, onSelect, onTerminal } = place;
  const terminalReady = node !== undefined && node.mode !== "offline";
  const mainStatus = statusOf();
  const branchLabel = place.mainBranch || project.default_branch || "폴더";
  const row = useRowMenu(`${branchLabel} 메뉴`, () => {
    const dismiss = dismissPermissionItems(mainStatus);
    return [
      ...dismiss,
      ...(dismiss.length > 0 ? [{ type: "separator" as const }] : []),
      {
        label: "터미널 열기",
        icon: <TerminalIcon size={14} />,
        disabled: !terminalReady,
        onClick: () => onTerminal(),
      },
      ...folderItems(project.root_path, place.inFinder, row.setNote),
    ];
  });
  return (
    <>
      <li onContextMenu={row.open}>
        <button
          type="button"
          aria-current={mainSelected || undefined}
          title={`${node?.name ?? ""}\n${project.root_path}`}
          onClick={() => onSelect()}
          className={`flex w-full items-center gap-1.5 rounded-md px-2 py-1 text-left text-xs ${
            mainSelected ? "bg-shell-deep/50 text-text" : "text-muted hover:bg-raised hover:text-text"
          }`}
        >
          <BranchIcon size={13} />
          <span className="truncate">{branchLabel}</span>
          {node && <NodeTag node={node} />}
          <StatusMark status={mainStatus?.status} permissions={mainStatus?.permissions} />
        </button>
        {row.menu}
        {row.note}
      </li>
      {worktrees.map((worktree) => (
        <WorktreeRow
          key={worktree.id}
          project={project}
          worktree={worktree}
          node={node}
          open={worktree.id === activeWorktreeId}
          status={statusOf(worktree)}
          terminalReady={terminalReady}
          inFinder={place.inFinder}
          onSelect={() => onSelect(worktree)}
          onTerminal={() => onTerminal(worktree)}
          onBranchFrom={() => place.onBranchFrom(worktree)}
          onDelete={() => place.onDeleteWorktree(worktree)}
        />
      ))}
    </>
  );
}

interface RowProps {
  project: Project;
  node?: Node;
  /** The servers of the other copies of the same project. */
  otherNodes?: Node[];
  /** Why another project of this name is shown apart. */
  namesake?: string;
  /** The main checkout of this very project is open. */
  mainSelected: boolean;
  /** Below the row, such as the copies on other servers. */
  children?: ReactNode;
  /** The AI assigned to the project. */
  profile?: AiProfile;
  /** Open, in its main checkout or in one of its worktrees. */
  selected: boolean;
  /** The branch currently checked out in the main copy. */
  mainBranch?: string;
  /** Without the main checkout. */
  worktrees: Worktree[];
  activeWorktreeId: string | null;
  /** Without a worktree, that of the main checkout. */
  statusOf: (worktree?: Worktree) => WorkspaceStatus | undefined;
  onSelect: (worktree?: Worktree) => void;
  /** Asks for a new branch workspace; from a worktree, starting at its branch. */
  onBranchFrom: (worktree?: Worktree) => void;
  onDeleteWorktree: (worktree: Worktree) => Promise<void>;
  onTerminal: (worktree?: Worktree) => void;
  inFinder: boolean;
  pinned: boolean;
  onPin: (pinned: boolean) => void;
  onDelete: () => Promise<void>;
}

function ProjectRow(props: RowProps) {
  const { project, node, profile, mainBranch, worktrees, activeWorktreeId } = props;
  const { statusOf, onSelect, onBranchFrom, onDeleteWorktree, onDelete } = props;
  const { onTerminal, inFinder, pinned, onPin, otherNodes = [], namesake, mainSelected } = props;
  const isGit = project.kind === "git";
  const [step, setStep] = useState<"idle" | "asking" | "deleting">("idle");
  const [error, setError] = useState("");

  // A shell runs on the server of the project.
  const terminalReady = node !== undefined && node.mode !== "offline";
  const mainStatus = statusOf();
  const row = useRowMenu(`${project.name} 메뉴`, () => [
    ...dismissPermissionItems(mainStatus),
    ...(isGit
      ? [
          {
            label: "새 브랜치 작업공간…",
            icon: <BranchIcon size={14} />,
            onClick: () => onBranchFrom(),
          },
        ]
      : []),
    {
      label: "터미널 열기",
      icon: <TerminalIcon size={14} />,
      disabled: !terminalReady,
      onClick: () => onTerminal(),
    },
    ...folderItems(project.root_path, inFinder, row.setNote),
    {
      label: pinned ? "고정 해제" : "상단 고정",
      icon: <PinIcon size={14} />,
      onClick: () => onPin(!pinned),
    },
    { type: "separator" },
    {
      label: "kame-shell에서 프로젝트 제거",
      icon: <TrashIcon />,
      danger: true,
      onClick: () => setStep("asking"),
    },
  ]);

  const cancel = () => {
    setStep("idle");
    setError("");
  };
  // The row goes away with the project, so only a failure needs an answer here.
  const remove = () => {
    setStep("deleting");
    setError("");
    onDelete().catch((e: Error) => {
      setError(e.message);
      setStep("asking");
    });
  };

  if (step !== "idle") {
    return (
      <li>
        <InlineConfirm
          title={project.name}
          text="목록에서 제거할까요? 파일은 그대로 남습니다."
          action="제거"
          danger
          working={step === "deleting"}
          error={error}
          onCancel={cancel}
          onConfirm={remove}
        />
      </li>
    );
  }

  return (
    <li>
      <div className="group relative" onContextMenu={row.open}>
        <button
          type="button"
          aria-current={mainSelected || undefined}
          title={project.root_path}
          onClick={() => onSelect()}
          className={`w-full rounded-md px-2 py-1.5 text-left ${mainSelected ? "bg-shell-deep/50" : "hover:bg-raised"}`}
        >
          <span className={`flex items-center gap-2 ${isGit ? "pr-12" : "pr-6"}`}>
            {profile && (
              <span
                role="img"
                aria-label={`에이전트 ${profile.name}`}
                title={profile.name}
                className="size-2 shrink-0 rounded-full"
                style={{ background: profile.color }}
              />
            )}
            <span className="truncate font-medium">{project.name}</span>
            <StatusMark status={mainStatus?.status} permissions={mainStatus?.permissions} />
            {pinned && (
              <span role="img" aria-label="고정됨" title="상단에 고정됨" className="shrink-0 text-muted">
                <PinIcon size={11} />
              </span>
            )}
          </span>
          <span className="mt-0.5 flex items-center gap-1.5 text-[11px] text-muted">
            {node && <NodeTag node={node} />}
            {otherNodes.map((other) => (
              <NodeTag key={other.id} node={other} />
            ))}
            {otherNodes.length === 0 && (
              <span className="truncate">{mainBranch || project.default_branch || "폴더"}</span>
            )}
            {namesake && (
              <span title={namesake} className="shrink-0 truncate text-amber-400/80">
                {project.repo_id ? "다른 저장소" : "확인 불가"}
              </span>
            )}
          </span>
        </button>
        {isGit && (
          <button
            type="button"
            aria-label={`${project.name} 새 브랜치 작업공간`}
            title="새 브랜치 작업공간"
            onClick={() => onBranchFrom()}
            className="absolute top-1 right-7 size-6 rounded-md text-base leading-none text-muted opacity-50 group-hover:opacity-100 hover:bg-line hover:text-text focus-visible:opacity-100"
          >
            +
          </button>
        )}
        <button
          type="button"
          aria-label={`${project.name} 제거`}
          title="목록에서 제거"
          onClick={() => setStep("asking")}
          className="absolute top-1 right-1 size-6 rounded-md text-base leading-none text-muted opacity-0 group-hover:opacity-100 hover:bg-line hover:text-text focus-visible:opacity-100"
        >
          ×
        </button>
      </div>
      {row.menu}
      {row.note}
      {worktrees.length > 0 && (
        <ul aria-label={`${project.name} 브랜치 작업공간`} className="mb-1 ml-3.5 border-l border-line pl-1.5">
          {worktrees.map((worktree) => (
            <WorktreeRow
              key={worktree.id}
              project={project}
              worktree={worktree}
              open={worktree.id === activeWorktreeId}
              status={statusOf(worktree)}
              terminalReady={terminalReady}
              inFinder={inFinder}
              onSelect={() => onSelect(worktree)}
              onTerminal={() => onTerminal(worktree)}
              onBranchFrom={() => onBranchFrom(worktree)}
              onDelete={() => onDeleteWorktree(worktree)}
            />
          ))}
        </ul>
      )}
      {props.children}
    </li>
  );
}

interface WorktreeRowProps {
  project: Project;
  worktree: Worktree;
  /** Named when copies of the project on several servers are listed together. */
  node?: Node;
  /** On screen. */
  open: boolean;
  status?: WorkspaceStatus;
  terminalReady: boolean;
  inFinder: boolean;
  onSelect: () => void;
  onTerminal: () => void;
  onBranchFrom: () => void;
  onDelete: () => Promise<void>;
}

function WorktreeRow(props: WorktreeRowProps) {
  const { project, worktree, open, status, terminalReady, inFinder, onSelect, onTerminal, onDelete } = props;
  const selection = useContext(SelectionContext);
  const checked = selection.has(worktree);
  const [asking, setAsking] = useState<"merge" | "delete">();
  const [working, setWorking] = useState(false);
  const [error, setError] = useState("");
  const target = project.default_branch || "main";

  const ask = (what: "merge" | "delete") => {
    row.setNote(undefined);
    setError("");
    setAsking(what);
  };
  const row = useRowMenu(`${worktree.branch} 메뉴`, () => [
    // With others chosen too, the menu is about all of them, which the bar below handles.
    ...(checked && selection.count > 1
      ? [
          {
            label: `선택 해제 (${selection.count}개 선택됨)`,
            icon: <CheckIcon />,
            onClick: selection.clear,
          },
        ]
      : [
          {
            label: checked ? "선택 해제" : "선택 (여러 개)",
            icon: <CheckIcon />,
            onClick: () => selection.toggle(project, worktree),
          },
        ]),
    { type: "separator" as const },
    ...dismissPermissionItems(status),
    {
      label: "여기서 새 브랜치…",
      icon: <BranchIcon size={14} />,
      onClick: props.onBranchFrom,
    },
    {
      label: "터미널 열기",
      icon: <TerminalIcon size={14} />,
      disabled: !terminalReady,
      onClick: onTerminal,
    },
    ...folderItems(worktree.path, inFinder, row.setNote),
    {
      label: "메인 브랜치에 병합",
      icon: <MergeIcon />,
      onClick: () => ask("merge"),
    },
    { type: "separator" },
    {
      label: "워크트리 삭제",
      icon: <TrashIcon />,
      danger: true,
      onClick: () => ask("delete"),
    },
  ]);

  const confirm = async () => {
    setWorking(true);
    setError("");
    try {
      if (asking === "delete") {
        // The row goes away with the worktree.
        await onDelete();
      } else {
        const result = await api.mergeWorktree(project.id, worktree.id, target);
        row.setNote({
          ok: result.merged,
          message:
            result.message ||
            (result.merged
              ? `${result.branch} 브랜치를 ${result.target_branch}에 병합했습니다.`
              : "병합하지 못했습니다."),
        });
      }
      setAsking(undefined);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setWorking(false);
    }
  };

  if (asking) {
    return (
      <li>
        <InlineConfirm
          title={worktree.branch}
          text={
            asking === "merge"
              ? `${target} 브랜치에 병합할까요?`
              : "작업공간 폴더(저장 파일)와 브랜치를 삭제할까요? 커밋하지 않은 변경은 사라집니다."
          }
          action={asking === "merge" ? "병합" : "삭제"}
          danger={asking === "delete"}
          working={working}
          error={error}
          onCancel={() => setAsking(undefined)}
          onConfirm={() => void confirm()}
        />
      </li>
    );
  }

  return (
    <li>
      <div className="group/wt relative" onContextMenu={row.open}>
        <button
          type="button"
          aria-current={open || undefined}
          aria-pressed={selection.count > 0 ? checked : undefined}
          title={`브랜치: ${worktree.branch}\n폴더: ${worktree.path.split(/[\\/]/).filter(Boolean).pop() ?? worktree.path}\n${worktree.path}\n${MULTI_KEY}+클릭으로 여러 개 선택`}
          onClick={(e) => {
            if (e.metaKey || e.ctrlKey || e.shiftKey) {
              e.preventDefault();
              selection.toggle(project, worktree);
            } else onSelect();
          }}
          className={`flex w-full items-center gap-1.5 rounded-md py-1 pr-7 pl-2 text-left text-xs ${
            checked
              ? "bg-shell/15 text-text ring-1 ring-shell/40 ring-inset"
              : open
                ? "bg-shell-deep/50 text-text"
                : "text-muted hover:bg-raised hover:text-text"
          }`}
        >
          {checked ? (
            <span className="shrink-0 text-shell">
              <CheckIcon size={13} />
            </span>
          ) : (
            <BranchIcon size={13} />
          )}
          <span className="min-w-0 truncate">{worktree.branch}</span>
          {props.node && <NodeTag node={props.node} />}
          <StatusMark status={status?.status} permissions={status?.permissions} />
        </button>
        <button
          type="button"
          aria-label={`${worktree.branch} 삭제`}
          title="브랜치 작업공간 및 저장 파일 삭제"
          onClick={() => ask("delete")}
          className="absolute top-1/2 right-1 size-5 -translate-y-1/2 rounded-md text-sm leading-none text-muted opacity-50 group-hover/wt:opacity-100 hover:bg-line hover:text-text focus-visible:opacity-100"
        >
          ×
        </button>
      </div>
      {row.menu}
      {row.note}
    </li>
  );
}

const MULTI_KEY = /Mac|iP/.test(navigator.platform) ? "⌘" : "Ctrl";

/** A worktree chosen for doing something with several at once. */
interface Picked {
  project: Project;
  worktree: Worktree;
}

interface Selection {
  count: number;
  has: (worktree: Worktree) => boolean;
  toggle: (project: Project, worktree: Worktree) => void;
  clear: () => void;
}

const SelectionContext = createContext<Selection>({
  count: 0,
  has: () => false,
  toggle: () => undefined,
  clear: () => undefined,
});

interface SelectionBarProps {
  chosen: Picked[];
  onDeleteWorktree: (worktree: Worktree) => Promise<void>;
  onClear: () => void;
}

/** What can be done with all chosen worktrees at once. */
function SelectionBar({ chosen, onDeleteWorktree, onClear }: SelectionBarProps) {
  const [asking, setAsking] = useState<"merge" | "delete">();
  const [working, setWorking] = useState(false);
  const [notes, setNotes] = useState<Note[]>([]);

  // One by one, as git changes one repository at a time; what fails is told, the rest goes on.
  const run = async (what: "merge" | "delete") => {
    setWorking(true);
    const done: Note[] = [];
    for (const { project, worktree } of chosen) {
      try {
        if (what === "delete") {
          await onDeleteWorktree(worktree);
        } else {
          const result = await api.mergeWorktree(project.id, worktree.id, project.default_branch || "main");
          done.push({
            ok: result.merged,
            message: `${worktree.branch}: ${result.message || (result.merged ? "병합함" : "병합 못 함")}`,
          });
        }
      } catch (e) {
        done.push({
          ok: false,
          message: `${worktree.branch}: ${(e as Error).message}`,
        });
      }
    }
    setNotes(done);
    setWorking(false);
    setAsking(undefined);
    if (what === "delete" && done.length === 0) onClear();
  };

  return (
    <div
      role="region"
      aria-label="선택한 작업공간"
      className="border-t border-line bg-raised/60 p-2 text-xs"
      onKeyDown={(e: KeyboardEvent) => {
        if (e.key !== "Escape" || working) return;
        e.preventDefault();
        if (asking) setAsking(undefined);
        else onClear();
      }}
    >
      <div className="flex items-center justify-between gap-2 px-1">
        <span className="font-medium">{chosen.length}개 선택됨</span>
        <button
          type="button"
          disabled={working}
          onClick={onClear}
          className="rounded-md px-1.5 py-0.5 text-muted hover:bg-line hover:text-text disabled:opacity-40"
        >
          선택 해제
        </button>
      </div>
      {asking ? (
        <div className="mt-1.5 rounded-md border border-line bg-panel px-2 py-1.5">
          <p className="text-[11px] text-muted">
            {asking === "delete"
              ? `작업공간 ${chosen.length}개와 그 브랜치를 삭제할까요? 커밋하지 않은 변경은 사라집니다.`
              : `${chosen.length}개 브랜치를 각 프로젝트의 기본 브랜치에 병합할까요?`}
          </p>
          <div className="mt-1.5 flex justify-end gap-1.5">
            <button
              type="button"
              autoFocus
              disabled={working}
              onClick={() => setAsking(undefined)}
              className="rounded-md px-2 py-0.5 text-muted hover:bg-line hover:text-text disabled:opacity-40"
            >
              취소
            </button>
            <button
              type="button"
              disabled={working}
              onClick={() => void run(asking)}
              className={`rounded-md border px-2 py-0.5 disabled:opacity-40 ${
                asking === "delete"
                  ? "border-danger/50 text-danger hover:bg-danger/10"
                  : "border-shell/50 text-shell hover:bg-shell/10"
              }`}
            >
              {working ? "하는 중…" : asking === "delete" ? "모두 삭제" : "모두 병합"}
            </button>
          </div>
        </div>
      ) : (
        <div className="mt-1.5 grid grid-cols-2 gap-1.5">
          <button
            type="button"
            onClick={() => {
              setNotes([]);
              setAsking("merge");
            }}
            className="flex items-center justify-center gap-1 rounded-md border border-line py-1 hover:bg-line"
          >
            <MergeIcon /> 병합
          </button>
          <button
            type="button"
            onClick={() => {
              setNotes([]);
              setAsking("delete");
            }}
            className="flex items-center justify-center gap-1 rounded-md border border-danger/40 py-1 text-danger hover:bg-danger/10"
          >
            <TrashIcon /> 삭제
          </button>
        </div>
      )}
      {notes.length > 0 && (
        <ul className="mt-1.5 max-h-24 space-y-0.5 overflow-y-auto">
          {notes.map((note, i) => (
            <li
              key={i}
              role={note.ok ? "status" : "alert"}
              className={`selectable rounded-md px-1.5 py-0.5 text-[11px] break-words ${
                note.ok ? "bg-shell/10 text-shell" : "bg-danger/10 text-danger"
              }`}
            >
              {note.message}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function LineIcon({ size = 14, children }: { size?: number; children: ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={(1.25 * 24) / size}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className="shrink-0"
    >
      {children}
    </svg>
  );
}

export const BranchIcon = ({ size }: { size?: number }) => (
  <LineIcon size={size}>
    <circle cx="6" cy="5.5" r="2.5" />
    <circle cx="6" cy="18.5" r="2.5" />
    <circle cx="18" cy="7.5" r="2.5" />
    <path d="M6 8v8M18 10c0 4-4 4.5-7 4.5-2.5 0-5 .5-5 1.5" />
  </LineIcon>
);

const MergeIcon = () => (
  <LineIcon>
    <circle cx="6" cy="5.5" r="2.5" />
    <circle cx="6" cy="18.5" r="2.5" />
    <circle cx="18" cy="14.5" r="2.5" />
    <path d="M6 8v8M6 8c0 4 4 6.5 9.5 6.5" />
  </LineIcon>
);

const PinIcon = ({ size }: { size?: number }) => (
  <LineIcon size={size}>
    <path d="M8.5 3.5h7M9.5 3.5v6L6 14.5h12l-3.5-5v-6M12 14.5v6.5" />
  </LineIcon>
);

const CopyIcon = () => (
  <LineIcon>
    <rect x="8.5" y="8.5" width="12" height="12" rx="2" />
    <path d="M15.5 8.5v-3a2 2 0 0 0-2-2h-8a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3" />
  </LineIcon>
);

const CheckIcon = ({ size }: { size?: number }) => (
  <LineIcon size={size}>
    <rect x="3.5" y="3.5" width="17" height="17" rx="4" />
    <path d="M8 12.5l3 3 5.5-6.5" />
  </LineIcon>
);

const TrashIcon = () => (
  <LineIcon>
    <path d="M4 6.5h16M9 6.5v-3h6v3M6 6.5l1 14h10l1-14M10 10.5v6M14 10.5v6" />
  </LineIcon>
);
