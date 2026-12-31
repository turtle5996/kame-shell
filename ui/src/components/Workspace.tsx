import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { api } from "../api";
import { FILE_MANAGER, joinProjectPath, revealInFinder } from "../finder";
import { BROWSER_TAB, TERMINAL_TAB, workerTab, type ProjectTabs, type TabTarget } from "../openTabs";
import type { AiProfile, Node, Project, Worktree } from "../types";
import type { Browser } from "../useBrowser";
import { clearWorkspaceStatus, useChat, useWorkspaceStatus } from "../useChat";
import { workspaceKey } from "../useWorktrees";
import { isOffered } from "../systems";
import { AiSwitcher } from "./AiSwitcher";
import { RoleBadge } from "./Badge";
import { CompactButton, Composer, MessageLog } from "./Chat";
import { FileTabView } from "./FileTabView";
import { ExternalFolderIcon, GlobeIcon, TerminalIcon } from "./Icons";
import { BranchIcon } from "./Sidebar";
import { ModelSwitcher } from "./ModelSwitcher";
import { copyText } from "./PairCode";
import { TabBar } from "./TabBar";
import { WorkerTabView } from "./WorkerTabView";

const TerminalView = lazy(() =>
  import("./TerminalView").then((m) => ({ default: m.TerminalView })),
);
const BrowserPanel = lazy(() =>
  import("./BrowserPanel").then((m) => ({ default: m.BrowserPanel })),
);

/** How long the note about a finished merge stays. A failure stays until it is closed. */
const MERGE_NOTE_MS = 6000;

interface MergeOutcome {
  ok: boolean;
  message: string;
}

interface Props {
  profile: AiProfile;
  project: Project | null;
  /** The branch workspace it is in; null for the main checkout. Give each its own `key`. */
  activeWorktree: Worktree | null;
  /** The folder of this workspace, if it can be shown in the Finder of this machine. */
  finderRoot: string | null;
  /** Removes the worktree and its branch, then leaves for the main checkout. */
  onDeleteWorktree: (worktree: Worktree) => Promise<void>;
  profiles: AiProfile[];
  nodes: Node[];
  active: boolean;
  onBack: () => void;
  /** Hands this workspace to another AI. */
  onSelectProfile: (profile: AiProfile) => void;
  /** Opens the role and memory of an AI in the settings. */
  onPersona: (profileId: string) => void;
  /** The AI's Chromium, shown in a tab of its own. */
  browser: Browser;
  /** The files, the diffs, the terminal, the browser and the workers open next to the chat. */
  files: ProjectTabs;
  onOpenTab: (target: TabTarget) => void;
  /** Shows a tab; null for the chat. */
  onSelectTab: (id: string | null) => void;
  onCloseTab: (id: string) => void;
}

export function Workspace(props: Props) {
  const { profile: entry, project, profiles, nodes, active, onBack, onSelectProfile, onPersona, browser } = props;
  const { files, onOpenTab, onSelectTab, onCloseTab, activeWorktree, finderRoot, onDeleteWorktree } = props;
  const worktreeId = activeWorktree?.id ?? null;
  const chat = useChat(entry.id, project?.id ?? null, active, worktreeId);
  const { session } = chat;
  const input = useRef<HTMLDivElement>(null);
  const projectId = project?.id;
  const status = useWorkspaceStatus()[workspaceKey(projectId ?? "", worktreeId)]?.status;
  // Also when the reply ends while the workspace is on screen.
  useEffect(() => {
    if (active && projectId && status && status !== "running") clearWorkspaceStatus(projectId, worktreeId);
  }, [active, projectId, worktreeId, status]);

  const [merge, setMerge] = useState<MergeOutcome>();
  const openFinder = (root: string) =>
    revealInFinder(root).catch((e: Error) => setMerge({ ok: false, message: e.message }));

  const copyPath = async (root: string, path: string) => {
    const ok = await copyText(Promise.resolve(joinProjectPath(root, path)));
    setMerge({ ok, message: ok ? "경로를 복사했습니다." : "경로를 복사하지 못했습니다." });
  };
  const restart = () => {
    chat.restart();
    onSelectTab(null);
    input.current?.focus();
  };

  const chatShown = files.activeId === null;
  const terminalShown = files.activeId === TERMINAL_TAB.id;
  const browserShown = files.activeId === BROWSER_TAB.id;

  useEffect(() => {
    if (!merge?.ok) return;
    const timer = setTimeout(() => setMerge(undefined), MERGE_NOTE_MS);
    return () => clearTimeout(timer);
  }, [merge]);

  useEffect(() => {
    if (active && chatShown) input.current?.focus({ preventScroll: true });
  }, [active, chatShown]);

  const section = useRef<HTMLElement>(null);
  /** Grows whenever the terminal is asked for, so it takes the keyboard even if it is showing already. */
  const [terminalCalls, setTerminalCalls] = useState(0);
  const openTerminal = () => {
    onOpenTab(TERMINAL_TAB);
    setTerminalCalls((n) => n + 1);
  };
  // A shell runs on the server of the project, wherever the AI is.
  const terminalNode = nodes.find((n) => n.id === project?.node_id);
  const terminalReady = project !== null && terminalNode !== undefined && terminalNode.mode !== "offline";
  useEffect(() => {
    if (!active || !terminalReady) return;
    const onKey = (e: KeyboardEvent) => {
      // By its place on the keyboard: Korean layouts type ₩ with it.
      if (e.code !== "Backquote" || !e.ctrlKey || e.metaKey || e.altKey || e.shiftKey || e.defaultPrevented) return;
      // The settings or a dialog may cover the workspace.
      if (section.current?.closest("[inert]") || document.querySelector("dialog[open]")) return;
      e.preventDefault();
      if (!e.repeat) openTerminal();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  // The session may have been switched to another AI since it was opened.
  const profile = profiles.find((p) => p.id === session?.ai_profile_id) ?? entry;
  const nodeId = session?.node_id ?? project?.node_id ?? profile.default_node_id;
  const node = nodes.find((n) => (nodeId ? n.id === nodeId : n.is_main_host));
  // The browser tab shows the Chromium of the machine the AI works on, which its `kame browser` uses.
  const { setNode: setBrowserNode } = browser;
  useEffect(() => {
    if (active) setBrowserNode(node?.id);
  }, [active, node?.id, setBrowserNode]);

  // The AIs of the project's server; the current one may have come from elsewhere.
  const choices = profiles.filter(
    (p) => p.id === profile.id || (isOffered(p) && p.default_node_id === (project?.node_id ?? node?.id)),
  );

  return (
    <section
      ref={section}
      {...chat.attachments.dropZone}
      onDrop={(e) => {
        chat.attachments.dropZone.onDrop(e);
        // Dropped on an open file, it still goes to the message.
        if (e.defaultPrevented) onSelectTab(null);
      }}
      data-dragging={chat.attachments.dragging}
      className="drop-zone flex h-full flex-col"
      aria-label={`${profile.name} 작업 공간`}
    >
      <header className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-line px-3 py-2">
        <button
          type="button"
          onClick={onBack}
          title="Esc"
          className="shrink-0 rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text"
        >
          ← 서버로
        </button>
        <AiSwitcher
          profile={profile}
          profiles={choices}
          onSelect={(next) => {
            // Already this workspace's own AI: only its session had moved to another one.
            if (next.id === entry.id) void chat.switchModel({ ai_profile_id: next.id });
            // The conversation goes along, so that the other AI carries on with it.
            else if (session && chat.messages.length > 0 && !chat.busy && !chat.compacting) {
              void chat.switchModel({ ai_profile_id: next.id }).then((moved) => moved && onSelectProfile(next));
            } else onSelectProfile(next);
          }}
        />
        <RoleBadge role={profile.role_title} color={profile.color} />
        <span className="truncate text-muted">
          {[node?.name, project?.name].filter(Boolean).join(" / ")}
        </span>
        {project && activeWorktree && (
          <WorktreeActions
            project={project}
            worktree={activeWorktree}
            busy={chat.busy}
            onOutcome={setMerge}
            onDelete={() => onDeleteWorktree(activeWorktree)}
          />
        )}
        <div className="ml-auto flex flex-wrap justify-end gap-x-2 gap-y-1">
          {project && (
            <button
              type="button"
              aria-pressed={terminalShown}
              disabled={!terminalReady}
              onClick={openTerminal}
              title={terminalReady ? "터미널 열기 (Ctrl+`)" : "서버가 오프라인입니다"}
              className={`flex items-center gap-1.5 rounded-md px-2 py-1 hover:bg-raised hover:text-text disabled:opacity-40 ${
                terminalShown ? "bg-raised text-text" : "text-muted"
              }`}
            >
              <TerminalIcon size={14} /> 터미널
            </button>
          )}
          {finderRoot && (
            <button
              type="button"
              onClick={() => void openFinder(finderRoot)}
              title={`${FILE_MANAGER}에서 열기`}
              className="flex items-center gap-1.5 rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text"
            >
              <ExternalFolderIcon size={14} /> {FILE_MANAGER}
            </button>
          )}
          <button
            type="button"
            aria-pressed={browserShown}
            onClick={() => onOpenTab(BROWSER_TAB)}
            title="AI 브라우저 화면을 보고 직접 조작합니다"
            className={`flex items-center gap-1.5 rounded-md px-2 py-1 hover:bg-raised hover:text-text ${
              browserShown ? "bg-raised text-text" : "text-muted"
            }`}
          >
            <GlobeIcon size={14} /> 브라우저
          </button>
          <button
            type="button"
            onClick={() => onPersona(profile.id)}
            title={`${profile.name}의 역할 · SOUL.md · MEMORY.md 편집`}
            className="rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text"
          >
            역할/메모리
          </button>
          <button
            type="button"
            onClick={restart}
            disabled={chat.busy || chat.compacting || chat.messages.length === 0}
            className="rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text disabled:opacity-40"
          >
            새 대화
          </button>
          <CompactButton chat={chat} />
          <ModelSwitcher
            profile={profile}
            nodeId={node?.id}
            model={session?.model ?? null}
            effort={chat.effort}
            onSwitch={chat.switchModel}
          />
        </div>
      </header>
      {merge && (
        <div
          role={merge.ok ? "status" : "alert"}
          className={`flex items-start gap-2 border-b border-line px-4 py-1.5 text-xs ${
            merge.ok ? "bg-shell/10 text-shell" : "bg-danger/10 text-danger"
          }`}
        >
          <p className="selectable min-w-0 flex-1 break-words whitespace-pre-wrap">
            {merge.ok ? "✓" : "✕"} {merge.message}
          </p>
          <button type="button" aria-label="알림 닫기" onClick={() => setMerge(undefined)} className="px-1">
            ✕
          </button>
        </div>
      )}

      {(project || files.tabs.length > 0) && (
        <TabBar
          project={project}
          worktreeId={worktreeId}
          files={files}
          onSelect={onSelectTab}
          onClose={onCloseTab}
          onCopyPath={(path) => project && void copyPath(finderRoot ?? activeWorktree?.path ?? project.root_path, path)}
          onReveal={finderRoot ? (path) => void openFinder(joinProjectPath(finderRoot, path)) : undefined}
        />
      )}
      {/* Only hidden behind a file, so the draft, the scroll position and a running reply carry on. */}
      <div className={`min-h-0 flex-1 flex-col ${chatShown ? "flex" : "hidden"}`}>
        <MessageLog
          chat={chat}
          projectId={project?.id}
          nodeId={node?.id}
          color={profile.color}
          visible={chatShown}
          intro={
            project
              ? `${project.name} ${activeWorktree ? `${activeWorktree.branch} 브랜치` : "폴더"}에서 ${profile.name}와 작업합니다.`
              : `${profile.name}에게 메시지를 보내 시작하세요.`
          }
          className="mx-auto max-w-3xl gap-5 px-6 py-6"
          onReset={restart}
          onOpenPersona={() => onPersona(profile.id)}
          onOpenLink={(url) => {
            void browser.open(url);
            onOpenTab(BROWSER_TAB);
          }}
          onOpenWorker={(worker) => onOpenTab(workerTab(worker))}
        />
        <Composer
          chat={chat}
          inputRef={input}
          draftKey={`${entry.id}:${projectId ?? ""}:${worktreeId ?? ""}`}
          placeholder="메시지 입력 (Shift+Enter로 줄바꿈)"
          className="mx-auto w-full max-w-3xl px-6 pb-4"
        />
      </div>
      {files.tabs.map((tab) =>
        tab.kind === "browser" ? (
          <div key={tab.id} className={`min-h-0 flex-1 flex-col ${browserShown ? "flex" : "hidden"}`}>
            <Suspense fallback={null}>
              <BrowserPanel browser={browser} visible={active && browserShown} />
            </Suspense>
          </div>
        ) : tab.kind === "worker" ? (
          <WorkerTabView
            key={tab.id}
            workerId={tab.path}
            title={tab.label}
            active={active && tab.id === files.activeId}
            profiles={profiles}
            nodes={nodes}
          />
        ) : !project ? null : tab.kind === "terminal" ? (
          <Suspense key={tab.id} fallback={null}>
            <TerminalView
              nodeId={project.node_id}
              nodeName={terminalNode?.name ?? project.node_id}
              projectId={project.id}
              worktreeId={activeWorktree?.id}
              active={active && terminalShown}
              focusRequest={terminalCalls}
            />
          </Suspense>
        ) : (
          <FileTabView
            key={tab.id}
            project={project}
            worktreeId={worktreeId}
            tab={tab}
            active={active && tab.id === files.activeId}
            revision={files.revision}
            finderRoot={finderRoot}
          />
        ),
      )}
    </section>
  );
}

interface WorktreeActionsProps {
  project: Project;
  worktree: Worktree;
  /** The AI is working on the branch right now. */
  busy: boolean;
  onOutcome: (outcome: MergeOutcome | undefined) => void;
  onDelete: () => Promise<void>;
}

/** The branch of this workspace, and what ends the work on it. Both ask first. */
function WorktreeActions({ project, worktree, busy, onOutcome, onDelete }: WorktreeActionsProps) {
  const [asking, setAsking] = useState<"merge" | "delete">();
  const [working, setWorking] = useState(false);
  const target = project.default_branch || "main";

  const confirm = async () => {
    setWorking(true);
    onOutcome(undefined);
    try {
      if (asking === "delete") {
        await onDelete();
      } else {
        const result = await api.mergeWorktree(project.id, worktree.id, target);
        onOutcome({
          ok: result.merged,
          message:
            result.message ||
            (result.merged
              ? `${result.branch} 브랜치를 ${result.target_branch}에 병합했습니다.`
              : "병합하지 못했습니다."),
        });
      }
    } catch (e) {
      const failed = asking === "delete" ? "삭제하지" : "병합하지";
      onOutcome({ ok: false, message: `${failed} 못했습니다: ${(e as Error).message}` });
    } finally {
      setWorking(false);
      setAsking(undefined);
    }
  };

  const action =
    "shrink-0 rounded-md border border-line px-2 text-xs leading-5.5 text-muted hover:bg-raised hover:text-text disabled:opacity-40";
  const danger =
    "shrink-0 rounded-md border border-danger/50 px-2 text-xs leading-5.5 text-danger hover:bg-danger/15 disabled:opacity-40";
  const wait = busy ? "답변이 끝난 뒤에 할 수 있습니다" : undefined;

  return (
    <div className="flex min-w-0 items-center gap-1.5">
      <span
        title={worktree.path}
        className="flex min-w-0 items-center gap-1 rounded-full border border-shell/40 bg-shell/10 px-2 text-xs leading-5.5 text-shell"
      >
        <BranchIcon size={12} />
        <span className="max-w-48 truncate">{worktree.branch}</span>
      </span>
      {asking ? (
        <div
          role="group"
          aria-label={asking === "merge" ? "병합 확인" : "삭제 확인"}
          className="flex items-center gap-1.5"
          onKeyDown={(e) => {
            if (e.key !== "Escape") return;
            // This Escape must not leave the workspace as well.
            e.preventDefault();
            if (!working) setAsking(undefined);
          }}
        >
          <span
            className="text-xs whitespace-nowrap"
            title={asking === "delete" ? "작업공간 폴더와 브랜치를 함께 삭제합니다" : undefined}
          >
            {asking === "merge" ? `${target}에 병합?` : "삭제?"}
          </span>
          <button
            type="button"
            disabled={working || busy}
            title={wait}
            onClick={() => void confirm()}
            className={asking === "delete" ? danger : action}
          >
            {working ? "처리 중…" : "확인"}
          </button>
          <button
            type="button"
            autoFocus
            disabled={working}
            onClick={() => setAsking(undefined)}
            className={action}
          >
            취소
          </button>
        </div>
      ) : (
        <>
          <button
            type="button"
            disabled={busy}
            title={wait ?? `${target} 브랜치에 병합`}
            onClick={() => setAsking("merge")}
            className={action}
          >
            병합
          </button>
          <button
            type="button"
            disabled={busy}
            title={wait ?? "작업공간과 브랜치 삭제"}
            onClick={() => setAsking("delete")}
            className={danger}
          >
            삭제
          </button>
        </>
      )}
    </div>
  );
}
