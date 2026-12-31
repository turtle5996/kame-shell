import { useEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { FILE_MANAGER } from "../finder";
import type { OpenTab, ProjectTabs } from "../openTabs";
import type { Project } from "../types";
import { ContextMenu, type ContextMenuItem } from "./ContextMenu";
import { FileIcon } from "./FileIcon";
import { useDirty } from "./FileTabView";
import { CopyIcon, ExternalFolderIcon, GlobeIcon, TerminalIcon } from "./Icons";
import { WorkerTabDot } from "./WorkerTabView";

interface TabMenuActions {
  onClose: (id: string) => void;
  /** Takes the path within the project, as the next one does. */
  onCopyPath: (path: string) => void;
  /** Missing when the files are not on this machine. */
  onReveal?: (path: string) => void;
}

/** The menu of a tab; `id` is null for the chat, which always stays. Empty if there is nothing to do. */
export function tabMenuItems(
  tabs: readonly OpenTab[],
  id: string | null,
  { onClose, onCopyPath, onReveal }: TabMenuActions,
): ContextMenuItem[] {
  const at = tabs.findIndex((t) => t.id === id);
  const tab = tabs[at];
  // Closed in the meantime.
  if (id !== null && !tab) return [];
  const close = (label: string, closing: readonly OpenTab[]): ContextMenuItem[] =>
    closing.length > 0 ? [{ label, onClick: () => closing.forEach((t) => onClose(t.id)) }] : [];

  const items = close("다른 탭 모두 닫기", tabs.filter((t) => t !== tab));
  if (!tab) return items;
  items.unshift(...close("탭 닫기", [tab]));
  items.push(...close("오른쪽 탭 모두 닫기", tabs.slice(at + 1)));
  if (tab.kind === "file") {
    items.push(
      { type: "separator" },
      { label: "경로 복사", icon: <CopyIcon size={14} />, onClick: () => onCopyPath(tab.path) },
    );
    if (onReveal) {
      items.push({
        label: `${FILE_MANAGER}에서 보기`,
        icon: <ExternalFolderIcon size={14} />,
        onClick: () => onReveal(tab.path),
      });
    }
  }
  return items;
}

interface Props extends TabMenuActions {
  /** Null in a chat without a project, which can only have the browser open. */
  project: Project | null;
  worktreeId?: string | null;
  files: ProjectTabs;
  /** Shows a tab; null for the chat. */
  onSelect: (id: string | null) => void;
}

/** Below the header of a workspace: the chat, and the files, the terminal, the browser and the workers open next to it. */
export function TabBar({ project, worktreeId, files, onSelect, onClose, onCopyPath, onReveal }: Props) {
  const [menu, setMenu] = useState<{ x: number; y: number; items: ContextMenuItem[] }>();
  const openMenu = (e: MouseEvent, id: string | null) => {
    e.preventDefault();
    const items = tabMenuItems(files.tabs, id, { onClose, onCopyPath, onReveal });
    setMenu(items.length > 0 ? { x: e.clientX, y: e.clientY, items } : undefined);
  };
  return (
    <nav
      aria-label="열린 탭"
      className="flex shrink-0 overflow-x-auto border-b border-line bg-panel text-xs [scrollbar-width:none]"
    >
      <Tab active={files.activeId === null} onContextMenu={(e) => openMenu(e, null)}>
        <button
          type="button"
          aria-pressed={files.activeId === null}
          onClick={() => onSelect(null)}
          className="px-4 py-1.5 -outline-offset-2"
        >
          채팅
        </button>
      </Tab>
      {files.tabs.map((tab) => (
        <FileTab
          key={tab.id}
          project={project}
          worktreeId={worktreeId}
          tab={tab}
          folder={
            (tab.kind === "file" || tab.kind === "diff") && files.tabs.some((t) => t !== tab && t.label === tab.label)
              ? folderOf(tab.path)
              : ""
          }
          active={tab.id === files.activeId}
          onSelect={() => onSelect(tab.id)}
          onClose={() => onClose(tab.id)}
          onContextMenu={(e) => openMenu(e, tab.id)}
        />
      ))}
      {menu && <ContextMenu {...menu} label="탭 메뉴" onClose={() => setMenu(undefined)} />}
    </nav>
  );
}

/** Name of the folder a file is in, to tell files of the same name apart. */
const folderOf = (path: string) => path.split(/[/\\]/).at(-2) ?? "/";

interface FileTabProps {
  project: Project | null;
  worktreeId?: string | null;
  tab: OpenTab;
  folder: string;
  active: boolean;
  onSelect: () => void;
  onClose: () => void;
  onContextMenu: (e: MouseEvent) => void;
}

function FileTab({ project, worktreeId, tab, folder, active, onSelect, onClose, onContextMenu }: FileTabProps) {
  const dirty = useDirty(project, worktreeId, tab);
  const terminal = tab.kind === "terminal";
  const browser = tab.kind === "browser";
  const worker = tab.kind === "worker";
  return (
    <Tab active={active} onMiddleClick={onClose} onContextMenu={onContextMenu}>
      <button
        type="button"
        aria-pressed={active}
        title={terminal ? "터미널 (Ctrl+`)" : browser ? "AI 브라우저" : worker ? `워커: ${tab.label}` : tab.path || "커밋되지 않은 변경"}
        onClick={onSelect}
        className="flex items-center gap-1.5 py-1.5 pl-3 -outline-offset-2"
      >
        {terminal ? (
          <TerminalIcon size={13} />
        ) : browser ? (
          <GlobeIcon size={13} />
        ) : worker ? (
          <WorkerTabDot id={tab.path} />
        ) : (
          <FileIcon name={tab.kind === "diff" ? ".git" : tab.label} />
        )}
        <span className="max-w-48 truncate">{tab.label}</span>
        {folder && <span className="max-w-24 truncate text-muted/70">{folder}</span>}
        {dirty && (
          <span role="img" aria-label="저장하지 않음" className="text-[10px] text-shell">
            ●
          </span>
        )}
      </button>
      <button
        type="button"
        aria-label={`${tab.label} 닫기`}
        title={
          terminal
            ? "닫기 · 실행 중인 셸이 종료됩니다"
            : dirty
              ? "닫기 · 저장하지 않은 수정은 다시 열면 남아 있습니다"
              : "닫기"
        }
        onClick={onClose}
        className={`mx-1 size-5 rounded text-muted -outline-offset-2 group-hover:opacity-100 hover:bg-line hover:text-text focus-visible:opacity-100 ${
          active ? "" : "opacity-0"
        }`}
      >
        ×
      </button>
    </Tab>
  );
}

interface TabProps {
  active: boolean;
  onMiddleClick?: () => void;
  onContextMenu: (e: MouseEvent) => void;
  children: ReactNode;
}

function Tab({ active, onMiddleClick, onContextMenu, children }: TabProps) {
  const element = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (active) element.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active]);
  return (
    <div
      ref={element}
      // Otherwise the middle button starts scrolling on Windows.
      onMouseDown={(e) => e.button === 1 && e.preventDefault()}
      onAuxClick={(e) => e.button === 1 && onMiddleClick?.()}
      onContextMenu={onContextMenu}
      className={`group flex shrink-0 items-center border-r border-b-2 border-r-line whitespace-nowrap ${
        active ? "border-b-shell bg-ink text-text" : "border-b-transparent text-muted hover:bg-raised hover:text-text"
      }`}
    >
      {children}
    </div>
  );
}
