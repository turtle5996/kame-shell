import {
  createContext,
  memo,
  useCallback,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type DragEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { api } from "../api";
import { downloadFile, FILE_MANAGER, joinProjectPath, revealInFinder } from "../finder";
import type { TabTarget } from "../openTabs";
import { baseName, nameProblem } from "../paths";
import type { FileEntry, Node, Project } from "../types";
import { KAME_FILE } from "../useAttachments";
import type { Transfers } from "../useTransfers";
import { workspaceKey } from "../useWorktrees";
import { CheckpointPanel } from "./CheckpointPanel";
import { FileIcon } from "./FileIcon";
import {
  CopyIcon,
  DownloadIcon,
  DuplicateIcon,
  ExternalFolderIcon,
  FilePlusIcon,
  FolderPlusIcon,
  GlobeIcon,
  PaperclipIcon,
  PencilIcon,
  RefreshIcon,
  TrashIcon,
} from "./Icons";
import { copyText } from "./PairCode";

interface Props {
  project: Project;
  /** The main checkout when omitted. */
  worktreeId?: string | null;
  /** The folder of the files, if it can be shown in the Finder of this machine. */
  finderRoot: string | null;
  nodes: Node[];
  transfers: Transfers;
  /** Path of the file on screen in the center. */
  selected?: string;
  /** Opens a tab in the center. */
  onOpen: (target: TabTarget) => void;
  /** The files may have changed, also the one on screen. */
  onRefresh: () => void;
  /** Shows a page in the built-in browser, if the connected server has the files of this project. */
  onOpenBrowserUrl?: (url: string) => void;
}

/** The folder an entry is in; empty for the project itself. Paths of entries always use `/`. */
export const parentOf = (path: string): string => path.slice(0, Math.max(0, path.lastIndexOf("/")));

export const childPath = (folder: string, name: string): string => (folder ? `${folder}/${name}` : name);

/** Where an entry ends up when only its name changes. */
export const renamedPath = (path: string, name: string): string => childPath(parentOf(path), name);

/** `path` after `from`, which may be a folder around it, became `to`. */
export const movedPath = (path: string, from: string, to: string): string =>
  path === from || path.startsWith(`${from}/`) ? to + path.slice(from.length) : path;

/**
 * Why an entry cannot get this name; empty when it can. Names that differ only in
 * case are the same file on macOS and Windows, where one would replace the other.
 */
export function entryNameProblem(name: string, siblings: readonly FileEntry[], own?: string): string {
  if (!name) return "이름을 입력하세요.";
  const same = (other: string) => other.normalize("NFC").toLowerCase() === name.normalize("NFC").toLowerCase();
  if (siblings.some((e) => e.path !== own && same(e.name))) return `'${name}' 항목이 이미 있습니다.`;
  return nameProblem(name);
}

/** What the server can show as a page of its own. */
export const isPage = (name: string): boolean => /\.(html?|svg)$/i.test(name);

/** The one thing that is being done in the tree. */
type Edit =
  | { kind: "new-file" | "new-folder"; folder: string }
  | { kind: "rename" | "delete" | "send"; path: string };

interface Menu {
  x: number;
  y: number;
  /** Omitted for the empty area. */
  entry?: FileEntry;
}

interface Tree {
  project: Project;
  worktreeId?: string | null;
  /** Grows whenever the folders should be read again. */
  version: number;
  selected?: string;
  /** Servers a file of this project can be sent to. */
  targets: Node[];
  expanded: ReadonlySet<string>;
  edit: Edit | null;
  /** Path of the entry whose menu is open. */
  menuPath?: string;
  /** Shows an entry in the Finder; omitted for files of another machine. */
  reveal?: (path: string) => void;
  onToggle: (path: string) => void;
  onOpen: (target: TabTarget) => void;
  onEdit: (edit: Edit | null) => void;
  onMenu: (e: MouseEvent, entry?: FileEntry) => void;
  onCopy: (path: string, relative: boolean) => void;
  onCreate: (kind: "new-file" | "new-folder", folder: string, name: string) => Promise<void>;
  onRename: (entry: FileEntry, name: string) => Promise<void>;
  onDelete: (entry: FileEntry) => Promise<void>;
  onDownload: (entry: FileEntry) => void;
}

const TreeContext = createContext<Tree | null>(null);
const TransfersContext = createContext<Transfers | null>(null);

const MAC = FILE_MANAGER === "Finder";
const COPY_KEYS = MAC ? "⌥⌘C" : "Ctrl+Alt+C";
const COPY_RELATIVE_KEYS = MAC ? "⇧⌥⌘C" : "Ctrl+Alt+Shift+C";

/** Files of the selected project, shown in the right panel. */
export const FilePanel = memo(function FilePanel(props: Props) {
  const { project, worktreeId, finderRoot, nodes, transfers, selected, onOpen, onRefresh, onOpenBrowserUrl } = props;
  const targets = useMemo(
    // Transfers read from the main checkout, so from a worktree they would send the wrong file.
    () => (worktreeId ? [] : nodes.filter((n) => n.id !== project.node_id)),
    [nodes, project.node_id, worktreeId],
  );
  const [notice, setNotice] = useState<{ text: string; failed: boolean } | null>(null);
  useEffect(() => {
    if (!notice || notice.failed) return;
    const timer = setTimeout(() => setNotice(null), 2000);
    return () => clearTimeout(timer);
  }, [notice]);
  const fail = useCallback((e: Error) => setNotice({ text: e.message, failed: true }), []);
  const reveal = useCallback(
    (path: string) => {
      if (!finderRoot) return;
      setNotice(null);
      revealInFinder(joinProjectPath(finderRoot, path)).catch(fail);
    },
    [finderRoot, fail],
  );
  const [version, setVersion] = useState(0);
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
  const [edit, setEdit] = useState<Edit | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [checkpointsOpen, setCheckpointsOpen] = useState(false);
  const isGit = project.kind === "git";
  const workspace = workspaceKey(project.id, worktreeId);
  const showCheckpoints = isGit && checkpointsOpen;
  const refresh = useCallback(() => {
    setVersion((v) => v + 1);
    onRefresh();
  }, [onRefresh]);

  const onToggle = useCallback(
    (path: string) =>
      setExpanded((current) => {
        const next = new Set(current);
        if (!next.delete(path)) next.add(path);
        return next;
      }),
    [],
  );
  const startNew = useCallback((kind: "new-file" | "new-folder", folder: string) => {
    setCheckpointsOpen(false);
    if (folder) setExpanded((current) => new Set(current).add(folder));
    setEdit({ kind, folder });
  }, []);
  const onMenu = useCallback((e: MouseEvent, entry?: FileEntry) => {
    e.preventDefault();
    e.stopPropagation();
    setMenu({ x: e.clientX, y: e.clientY, entry });
  }, []);
  const closeMenu = useCallback(() => setMenu(null), []);

  /** The whole path of an entry, on the server of the project. */
  const fullPath = useCallback(
    async (path: string) => {
      let root: string | undefined = finderRoot ?? project.root_path;
      if (worktreeId && !finderRoot) {
        root = (await api.worktrees(project.id)).find((w) => w.id === worktreeId)?.path;
        if (!root) throw new Error("작업공간의 경로를 찾을 수 없습니다.");
      }
      return joinProjectPath(root, path);
    },
    [finderRoot, project, worktreeId],
  );
  const onCopy = useCallback(
    (path: string, relative: boolean) => {
      void copyText(relative ? Promise.resolve(path) : fullPath(path)).then((ok) =>
        setNotice(
          ok
            ? { text: relative ? "상대 경로를 복사했습니다." : "경로를 복사했습니다.", failed: false }
            : { text: "경로를 복사하지 못했습니다.", failed: true },
        ),
      );
    },
    [fullPath],
  );
  const openInBrowser = async (path: string) => {
    try {
      const url = api.previewUrl(await fullPath(path));
      // Told apart from the last time, or the browser would keep showing the file as it was.
      if (url) onOpenBrowserUrl?.(`${url}&v=${Date.now()}`);
    } catch (e) {
      fail(e as Error);
    }
  };

  const onCreate = useCallback(
    async (kind: "new-file" | "new-folder", folder: string, name: string) => {
      // Read again, as writing would empty a file that an AI made meanwhile.
      const problem = entryNameProblem(name, (await api.tree(project, folder, worktreeId)).entries);
      if (problem) throw new Error(problem);
      const path = childPath(folder, name);
      if (kind === "new-folder") await api.mkdir(project, path, worktreeId);
      else await api.writeFile(project, path, "", worktreeId);
      setEdit(null);
      refresh();
      if (kind === "new-file") onOpen({ kind: "file", path, label: name });
    },
    [project, worktreeId, refresh, onOpen],
  );
  const onRename = useCallback(
    async (entry: FileEntry, name: string) => {
      const siblings = (await api.tree(project, parentOf(entry.path), worktreeId)).entries;
      const problem = entryNameProblem(name, siblings, entry.path);
      if (problem) throw new Error(problem);
      const to = renamedPath(entry.path, name);
      await api.renameFile(project, entry.path, to, worktreeId);
      setExpanded((current) => new Set([...current].map((path) => movedPath(path, entry.path, to))));
      setEdit(null);
      refresh();
      // What is on screen stays on screen, under its new path.
      const shown = selected && movedPath(selected, entry.path, to);
      if (shown && shown !== selected) onOpen({ kind: "file", path: shown, label: baseName(shown) });
    },
    [project, worktreeId, selected, refresh, onOpen],
  );
  const onDelete = useCallback(
    async (entry: FileEntry) => {
      await api.deleteFile(project, entry.path, worktreeId);
      setExpanded(
        (current) => new Set([...current].filter((p) => p !== entry.path && !p.startsWith(`${entry.path}/`))),
      );
      setEdit(null);
      refresh();
    },
    [project, worktreeId, refresh],
  );
  const duplicate = async (path: string) => {
    setNotice(null);
    try {
      await api.duplicateFile(project, path, worktreeId);
      refresh();
    } catch (e) {
      fail(e as Error);
    }
  };

  const onDownload = useCallback(
    (entry: FileEntry) => {
      setNotice(null);
      void downloadFile(api.downloadUrl(project, entry.path, worktreeId), entry.name).then(
        (saved) =>
          setNotice({
            text: saved ? `${entry.name} 저장됨: ${saved}` : `${entry.name} 다운로드를 시작했습니다.`,
            failed: false,
          }),
        (e: Error) => fail(e),
      );
    },
    [project, worktreeId, fail],
  );

  const menuPath = menu?.entry?.path;
  const tree = useMemo<Tree>(
    () => ({
      project, worktreeId, version, selected, targets, expanded, edit, menuPath,
      reveal: finderRoot ? reveal : undefined,
      onToggle, onOpen, onEdit: setEdit, onMenu, onCopy, onCreate, onRename, onDelete, onDownload,
    }),
    [
      project, worktreeId, version, selected, targets, expanded, edit, menuPath,
      finderRoot, reveal, onToggle, onOpen, onMenu, onCopy, onCreate, onRename, onDelete, onDownload,
    ],
  );

  const menuGroups = ({ entry }: Menu): MenuItem[][] => {
    const folder = !entry ? "" : entry.is_dir ? entry.path : parentOf(entry.path);
    const create: MenuItem[] = [
      { label: "새 파일", icon: <FilePlusIcon />, run: () => startNew("new-file", folder) },
      { label: "새 폴더", icon: <FolderPlusIcon />, run: () => startNew("new-folder", folder) },
    ];
    const finder: MenuItem[] = finderRoot
      ? [{ label: `${FILE_MANAGER}에서 보기`, icon: <ExternalFolderIcon />, run: () => reveal(entry?.path ?? "") }]
      : [];
    if (!entry) return [[...create, { label: "새로고침", icon: <RefreshIcon />, run: refresh }, ...finder]];

    const { path, name, is_dir } = entry;
    const middle: MenuItem[] = [
      { label: "경로 복사", icon: <CopyIcon />, keys: COPY_KEYS, run: () => onCopy(path, false) },
      { label: "상대 경로 복사", icon: <CopyIcon />, keys: COPY_RELATIVE_KEYS, run: () => onCopy(path, true) },
      { label: "복제", icon: <DuplicateIcon />, run: () => void duplicate(path) },
    ];
    if (!is_dir) {
      middle.push({
        label: "파일 보기",
        icon: <FileIcon name="" />,
        run: () => onOpen({ kind: "file", path, label: name }),
      });
      if (onOpenBrowserUrl && isPage(name)) {
        middle.push({ label: "내장 브라우저에서 열기", icon: <GlobeIcon />, run: () => void openInBrowser(path) });
      }
      middle.push({ label: "다운로드", icon: <DownloadIcon />, run: () => onDownload(entry) });
    }
    middle.push(...finder);
    if (!is_dir && targets.some((n) => n.mode !== "offline")) {
      middle.push({ label: "다른 서버로 전송", icon: <PaperclipIcon />, run: () => setEdit({ kind: "send", path }) });
    }
    return [
      create,
      middle,
      [
        { label: "이름 바꾸기", icon: <PencilIcon />, run: () => setEdit({ kind: "rename", path }) },
        { label: "삭제", icon: <TrashIcon />, danger: true, run: () => setEdit({ kind: "delete", path }) },
      ],
    ];
  };

  const tab =
    "shrink-0 whitespace-nowrap rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text aria-expanded:bg-raised aria-expanded:text-shell";
  const tool = "shrink-0 rounded-md p-1.5 text-muted hover:bg-raised hover:text-text";

  return (
    <section className="flex h-full flex-col" aria-label={`${project.name} 파일`}>
      <header className="flex items-center gap-1 border-b border-line py-2 pr-2 pl-3">
        <h2 className="min-w-0 flex-1 truncate font-semibold" title={project.root_path}>
          {project.name}
        </h2>
        {isGit && (
          <>
            <button type="button" className={tab} onClick={() => onOpen({ kind: "diff", path: "", label: "Git Diff" })}>
              Git Diff
            </button>
            <button
              type="button"
              className={tab}
              aria-expanded={showCheckpoints}
              onClick={() => setCheckpointsOpen(!checkpointsOpen)}
            >
              체크포인트
            </button>
          </>
        )}
        <button type="button" className={tool} aria-label="새 파일" title="새 파일" onClick={() => startNew("new-file", "")}>
          <FilePlusIcon size={14} />
        </button>
        <button type="button" className={tool} aria-label="새 폴더" title="새 폴더" onClick={() => startNew("new-folder", "")}>
          <FolderPlusIcon size={14} />
        </button>
        {finderRoot && (
          <button
            type="button"
            className={tool}
            aria-label={`${FILE_MANAGER}에서 열기`}
            title={`${FILE_MANAGER}에서 열기`}
            onClick={() => reveal("")}
          >
            <ExternalFolderIcon size={14} />
          </button>
        )}
        <button type="button" className={tool} aria-label="새로고침" title="새로고침" onClick={refresh}>
          <RefreshIcon size={14} />
        </button>
      </header>
      {notice && (
        <div
          role={notice.failed ? "alert" : "status"}
          className={`flex items-start gap-2 border-b border-line px-3 py-1.5 text-xs ${notice.failed ? "text-danger" : "text-shell"}`}
        >
          <p className="selectable min-w-0 flex-1 break-words">
            {notice.failed ? "✕" : "✓"} {notice.text}
          </p>
          <button type="button" aria-label="알림 닫기" onClick={() => setNotice(null)} className="px-1">
            ✕
          </button>
        </div>
      )}
      {showCheckpoints && (
        <CheckpointPanel
          key={workspace}
          projectId={project.id}
          worktreeId={worktreeId}
          revision={version}
          onRestored={refresh}
        />
      )}
      {/* Stays mounted below the checkpoints, so open folders are still open afterwards. */}
      <div className="min-h-0 flex-1 overflow-y-auto py-1" hidden={showCheckpoints} onContextMenu={(e) => onMenu(e)}>
        <TreeContext value={tree}>
          <TransfersContext value={transfers}>
            <Folder key={workspace} path="" depth={0} />
          </TransfersContext>
        </TreeContext>
      </div>
      {menu && <ContextMenu key={`${menu.x}:${menu.y}`} x={menu.x} y={menu.y} groups={menuGroups(menu)} onClose={closeMenu} />}
    </section>
  );
});

interface MenuItem {
  label: string;
  icon: ReactNode;
  /** The keys that do the same on a focused row. */
  keys?: string;
  danger?: boolean;
  run: () => void;
}

interface ContextMenuProps {
  /** Where the pointer was, in the window. */
  x: number;
  y: number;
  groups: MenuItem[][];
  onClose: () => void;
}

function ContextMenu({ x, y, groups, onClose }: ContextMenuProps) {
  const ref = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState({ left: x, top: y });

  useLayoutEffect(() => {
    const menu = ref.current!;
    const inside = (from: number, size: number, limit: number) => Math.max(8, Math.min(from, limit - size - 8));
    setAt({
      left: inside(x, menu.offsetWidth, window.innerWidth),
      top: inside(y, menu.offsetHeight, window.innerHeight),
    });
    const before = document.activeElement;
    menu.focus({ preventScroll: true });
    return () => {
      // Not when an input has taken over.
      if (document.activeElement === document.body || menu.contains(document.activeElement)) {
        (before as HTMLElement | null)?.focus?.({ preventScroll: true });
      }
    };
  }, [x, y]);

  useEffect(() => {
    const outside = (e: Event) => {
      if (!ref.current?.contains(e.target as globalThis.Node)) onClose();
    };
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // This Escape must not leave the workspace as well.
      e.preventDefault();
      e.stopPropagation();
      onClose();
    };
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("wheel", outside, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("resize", onClose);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("wheel", outside, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("resize", onClose);
      window.removeEventListener("blur", onClose);
    };
  }, [onClose]);

  const move = (e: KeyboardEvent) => {
    if (e.key === "Tab") {
      e.preventDefault();
      return onClose();
    }
    const items = [...ref.current!.querySelectorAll<HTMLElement>("[role=menuitem]")];
    const now = items.indexOf(document.activeElement as HTMLElement);
    const next = {
      ArrowDown: now + 1,
      ArrowUp: now < 0 ? items.length - 1 : now - 1 + items.length,
      Home: 0,
      End: items.length - 1,
    }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    items[next % items.length]?.focus();
  };

  // In the body, as the panel around the tree clips and may be moving.
  return createPortal(
    <div
      ref={ref}
      role="menu"
      tabIndex={-1}
      aria-label="파일 메뉴"
      style={at}
      onKeyDown={move}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
      className="fixed z-50 max-h-[calc(100vh-16px)] min-w-[200px] overflow-y-auto rounded-xl border border-white/10 bg-[#161b20]/95 py-1.5 shadow-2xl outline-none focus:outline-none focus-visible:outline-none backdrop-blur-md"
    >
      {groups.map((items, i) => (
        <div key={i} role="group" className={i > 0 ? "mt-1.5 border-t border-white/10 pt-1.5" : undefined}>
          {items.map((item) => (
            <button
              key={item.label}
              type="button"
              role="menuitem"
              tabIndex={-1}
              onClick={() => {
                onClose();
                item.run();
              }}
              className={`mx-1.5 flex w-[calc(100%-0.75rem)] items-center gap-2.5 rounded-md px-2 py-1 text-left whitespace-nowrap -outline-offset-2 ${
                item.danger ? "text-danger hover:bg-danger/15" : "hover:bg-white/10"
              }`}
            >
              <span className={`flex w-4 shrink-0 justify-center ${item.danger ? "" : "text-muted"}`}>{item.icon}</span>
              <span className="flex-1">{item.label}</span>
              {item.keys && <span className="pl-4 text-xs text-muted">{item.keys}</span>}
            </button>
          ))}
        </div>
      ))}
    </div>,
    document.body,
  );
}

/** Dropped on a chat, the entry is mentioned; dragged out in Chromium, files download. */
function startDrag(
  e: DragEvent,
  project: Project,
  path: string,
  name: string,
  isDir: boolean,
  worktreeId?: string | null,
) {
  e.dataTransfer.setData(KAME_FILE, path);
  e.dataTransfer.setData("text/plain", `@${path}`);
  if (!isDir) {
    const url = api.downloadUrl(project, path, worktreeId);
    if (url) e.dataTransfer.setData("DownloadURL", `application/octet-stream:${name}:${url}`);
  }
  e.dataTransfer.effectAllowed = "copy";
}

const indentOf = (depth: number) => ({ paddingLeft: 12 + depth * 14 });

/** Memoized, so the progress of a transfer does not redraw the whole tree. */
const Folder = memo(function FolderList({ path, depth }: { path: string; depth: number }) {
  const { project, worktreeId, version, edit, onCreate, onEdit } = useContext(TreeContext)!;
  const [entries, setEntries] = useState<FileEntry[]>();
  const [error, setError] = useState("");

  // What was read before stays on screen meanwhile.
  useEffect(() => {
    let stale = false;
    api.tree(project, path, worktreeId).then(
      (tree) => {
        if (stale) return;
        setEntries(tree.entries);
        setError("");
      },
      (e: Error) => stale || setError(e.message),
    );
    return () => {
      stale = true;
    };
  }, [project, worktreeId, path, version]);

  const adding = (edit?.kind === "new-file" || edit?.kind === "new-folder") && edit.folder === path ? edit.kind : null;
  return (
    <>
      {adding && (
        <NameInput
          key={adding}
          label={adding === "new-file" ? "새 파일 이름" : "새 폴더 이름"}
          initial=""
          isDir={adding === "new-folder"}
          depth={depth}
          onSubmit={(name) => onCreate(adding, path, name)}
          onClose={() => onEdit(null)}
        />
      )}
      {error ? (
        <p className="selectable pr-2 break-words text-danger" style={indentOf(depth)}>{error}</p>
      ) : entries?.length === 0 ? (
        !adding && <p className="text-muted" style={indentOf(depth)}>비어 있음</p>
      ) : (
        <ul>
          {entries?.map((entry) => (
            <Entry key={entry.path} entry={entry} depth={depth} />
          ))}
        </ul>
      )}
    </>
  );
});

/** A row of the tree, with what is being done to it and, for an open folder, what is in it. */
function Entry({ entry, depth }: { entry: FileEntry; depth: number }) {
  const tree = useContext(TreeContext)!;
  const { project, worktreeId, selected, targets, edit, menuPath, reveal, onToggle, onOpen, onEdit, onMenu, onCopy, onDownload } = tree;
  const pickerId = useId();
  const { name, path, is_dir: isDir } = entry;
  const expanded = isDir && tree.expanded.has(path);
  const doing = edit && "path" in edit && edit.path === path ? edit.kind : null;
  const sending = doing === "send";
  const close = () => onEdit(null);

  return (
    <li>
      {doing === "rename" ? (
        <NameInput
          label={`${name} 새 이름`}
          initial={name}
          isDir={isDir}
          depth={depth}
          onSubmit={(next) => tree.onRename(entry, next)}
          onClose={close}
        />
      ) : (
        <div
          draggable
          onDragStart={(e) => startDrag(e, project, path, name, isDir, worktreeId)}
          onContextMenu={(e) => onMenu(e, entry)}
          onKeyDown={(e) => {
            // By its place on the keyboard: with Option held, the key types another letter.
            if (e.code !== "KeyC" || !e.altKey || !(MAC ? e.metaKey : e.ctrlKey)) return;
            e.preventDefault();
            onCopy(path, e.shiftKey);
          }}
          className={`group flex items-center hover:bg-raised ${
            path === selected ? "bg-shell-deep/50" : path === menuPath ? "bg-raised" : ""
          }`}
        >
          <button
            type="button"
            style={indentOf(depth)}
            aria-expanded={isDir ? expanded : undefined}
            onClick={() => (isDir ? onToggle(path) : onOpen({ kind: "file", path, label: name }))}
            className="flex min-w-0 flex-1 items-center gap-1.5 py-0.5 pr-2 text-left"
          >
            <span className="w-3 shrink-0 text-muted">{isDir && (expanded ? "▾" : "▸")}</span>
            <FileIcon name={name} isDir={isDir} open={expanded} />
            <span className="truncate">{name}</span>
          </button>
          {reveal && (
            <button
              type="button"
              aria-label={`${name} ${FILE_MANAGER}에서 보기`}
              title={`${FILE_MANAGER}에서 보기`}
              onClick={() => reveal(path)}
              className="mr-1 shrink-0 rounded p-0.5 text-muted opacity-0 group-hover:opacity-100 hover:bg-line hover:text-text focus-visible:opacity-100"
            >
              <ExternalFolderIcon size={14} />
            </button>
          )}
          {!isDir && (
            <button
              type="button"
              aria-label={`${name} 다운로드`}
              title="다운로드 폴더에 저장"
              onClick={() => onDownload(entry)}
              className="mr-1 shrink-0 rounded p-0.5 text-muted opacity-0 group-hover:opacity-100 hover:bg-line hover:text-text focus-visible:opacity-100"
            >
              <DownloadIcon size={14} />
            </button>
          )}
          {!isDir && targets.length > 0 && (
            <button
              type="button"
              aria-label={`${name} 다른 서버로 전송`}
              aria-expanded={sending}
              aria-controls={sending ? pickerId : undefined}
              onClick={() => onEdit(sending ? null : { kind: "send", path })}
              className="mr-2 shrink-0 rounded px-1.5 text-[11px] leading-4.5 text-muted opacity-0 group-hover:opacity-100 hover:bg-line hover:text-text focus-visible:opacity-100 aria-expanded:text-shell aria-expanded:opacity-100"
            >
              전송
            </button>
          )}
        </div>
      )}
      {doing === "delete" && (
        <ConfirmDelete entry={entry} depth={depth} onConfirm={() => tree.onDelete(entry)} onClose={close} />
      )}
      {sending && <SendFile id={pickerId} project={project} path={path} depth={depth} onClose={close} />}
      {expanded && <Folder path={path} depth={depth + 1} />}
    </li>
  );
}

interface NameInputProps {
  label: string;
  initial: string;
  isDir: boolean;
  depth: number;
  /** Closes the input itself once it is done. */
  onSubmit: (name: string) => Promise<void>;
  onClose: () => void;
}

/** In place of a row: the name of a new entry, or another one for it. */
function NameInput({ label, initial, isDir, depth, onSubmit, onClose }: NameInputProps) {
  const [name, setName] = useState(initial);
  const [working, setWorking] = useState(false);
  const [error, setError] = useState("");
  const errorId = useId();
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const field = input.current!;
    field.focus();
    // The extension mostly stays.
    const dot = isDir ? -1 : initial.lastIndexOf(".");
    field.setSelectionRange(0, dot > 0 ? dot : initial.length);
  }, [initial, isDir]);

  const submit = async () => {
    const next = name.trim();
    if (working) return;
    if (name === initial) return onClose();
    const problem = entryNameProblem(next, []);
    if (problem) return setError(problem);
    setWorking(true);
    setError("");
    try {
      await onSubmit(next);
    } catch (e) {
      setError((e as Error).message);
      setWorking(false);
    }
  };

  return (
    // Keeps the menu of the system, which can paste.
    <div className="py-0.5 pr-2" style={indentOf(depth)} onContextMenu={(e) => e.stopPropagation()}>
      <div className="flex items-center gap-1.5">
        <span className="w-3 shrink-0" />
        <FileIcon name={name} isDir={isDir} />
        <input
          ref={input}
          value={name}
          readOnly={working}
          aria-label={label}
          aria-invalid={error !== ""}
          aria-describedby={error ? errorId : undefined}
          placeholder={label}
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          autoComplete="off"
          onChange={(e) => {
            setName(e.target.value);
            setError("");
          }}
          // Left without an edit. The window itself losing the focus does not count.
          onBlur={() => document.hasFocus() && !working && name === initial && onClose()}
          onKeyDown={(e) => {
            // These keys also end the composition of a Korean letter.
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Enter") {
              e.preventDefault();
              void submit();
            } else if (e.key === "Escape") {
              // This Escape must not leave the workspace as well.
              e.preventDefault();
              if (!working) onClose();
            }
          }}
          className={`min-w-0 flex-1 rounded border bg-ink px-1.5 leading-5 ${error ? "border-danger" : "border-line"}`}
        />
      </div>
      {error && (
        <p id={errorId} role="alert" className="selectable mt-0.5 pl-4.5 text-xs break-words text-danger">
          {error}
        </p>
      )}
    </div>
  );
}

interface ConfirmDeleteProps {
  entry: FileEntry;
  depth: number;
  /** Closes the question itself once it is done. */
  onConfirm: () => Promise<void>;
  onClose: () => void;
}

/** Below a row: whether to really delete it. */
function ConfirmDelete({ entry, depth, onConfirm, onClose }: ConfirmDeleteProps) {
  const [working, setWorking] = useState(false);
  const [error, setError] = useState("");
  const confirm = async () => {
    setWorking(true);
    setError("");
    try {
      await onConfirm();
    } catch (e) {
      setError((e as Error).message);
      setWorking(false);
    }
  };
  const button = "shrink-0 rounded-md border px-2 leading-5.5 disabled:opacity-40";
  return (
    <div
      role="group"
      aria-label="삭제 확인"
      className="my-1 mr-2 rounded-md border border-danger/40 bg-danger/10 px-2 py-1.5 text-xs"
      style={{ marginLeft: 28 + depth * 14 }}
      onContextMenu={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        // This Escape must not leave the workspace as well.
        e.preventDefault();
        if (!working) onClose();
      }}
    >
      <p className="break-words">
        {entry.is_dir ? `'${entry.name}' 폴더와 그 안의 모든 항목을 삭제할까요?` : `'${entry.name}' 파일을 삭제할까요?`}
      </p>
      {error && <p role="alert" className="selectable mt-1 break-words text-danger">✕ {error}</p>}
      <div className="mt-1.5 flex justify-end gap-1.5">
        <button
          type="button"
          autoFocus
          disabled={working}
          onClick={onClose}
          className={`${button} border-line text-muted hover:bg-raised hover:text-text`}
        >
          취소
        </button>
        <button
          type="button"
          disabled={working}
          onClick={() => void confirm()}
          className={`${button} border-danger/50 text-danger hover:bg-danger/15`}
        >
          {working ? "삭제 중…" : "삭제"}
        </button>
      </div>
    </div>
  );
}

interface SendFileProps {
  id: string;
  project: Project;
  path: string;
  depth: number;
  onClose: () => void;
}

/** Below a file: where to send it, and then how that went. */
function SendFile({ id, project, path, depth, onClose }: SendFileProps) {
  const { targets } = useContext(TreeContext)!;
  const transfers = useContext(TransfersContext)!;
  const [sent, setSent] = useState<{ node: Node; id?: string }>();
  const [error, setError] = useState("");
  const transfer = transfers.list?.find((t) => t.id === sent?.id);
  const failure =
    error ||
    (transfer?.status === "failed" ? (transfers.errors[transfer.id] ?? "서버가 전송하지 못했습니다.") : "");
  const done = transfer?.status === "completed";
  const working = sent !== undefined && !failure && !done;

  const send = async (node: Node) => {
    setSent({ node });
    setError("");
    try {
      const { id: transferId } = await transfers.send({
        source_node_id: project.node_id,
        target_node_id: node.id,
        source_path: path,
        project_id: project.id,
        triggered_by: "ui_drag",
      });
      setSent({ node, id: transferId });
    } catch (e) {
      setError((e as Error).message);
    }
  };

  return (
    <div
      id={id}
      className="my-1 mr-2 rounded-md border border-line bg-ink px-2 py-1.5 text-xs"
      style={{ marginLeft: 28 + depth * 14 }}
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        // This Escape must not leave the workspace as well.
        e.preventDefault();
        onClose();
      }}
    >
      <div className="flex items-center gap-2">
        <span className="min-w-0 flex-1 text-muted">보낼 서버</span>
        <button type="button" aria-label="전송 닫기" onClick={onClose} className="px-1 text-muted hover:text-text">
          ✕
        </button>
      </div>
      <div className="mt-1 flex flex-wrap gap-1">
        {targets.map((node, i) => (
          <button
            key={node.id}
            type="button"
            autoFocus={i === 0}
            disabled={working || node.mode === "offline"}
            title={node.mode === "offline" ? `${node.name} · 오프라인` : `${node.name}(으)로 전송`}
            onClick={() => void send(node)}
            className="flex max-w-full items-center gap-1.5 rounded-full border border-line px-2 leading-5 hover:bg-raised disabled:opacity-40"
          >
            <span className="size-1.5 shrink-0 rounded-full" style={{ background: node.accent_color }} />
            <span className="truncate">{node.name}</span>
          </button>
        ))}
      </div>
      <p role="status" className={`selectable mt-1 break-words empty:hidden ${failure ? "text-danger" : done ? "text-shell" : "text-muted"}`}>
        {failure
          ? `✕ ${failure}`
          : done
            ? `✓ ${sent!.node.name}(으)로 보냈습니다.`
            : working && `${sent.node.name}(으)로 보내는 중…`}
      </p>
    </div>
  );
}
