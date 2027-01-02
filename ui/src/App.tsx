import { useDirectCu } from "./useDirectCu";
import { ComputerApprovals } from "./components/ComputerApprovals";
import { FloatingMusicPlayer } from "./components/LiveMusicControls";
import { api } from "./api";
import { inWorkspace } from "./useWorktrees";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { HostChat } from "./components/HostChat";
import { Hub } from "./components/Hub";
import { LiveCallBar } from "./components/LiveCallBar";
import { LiveFileDrawer } from "./components/LiveFileDrawer";
import { PermissionsOnboarding } from "./components/PermissionsOnboarding";
import { ProjectModal } from "./components/ProjectModal";
import { RightPanel } from "./components/RightPanel";
import { SettingsView, type SectionId } from "./components/SettingsView";
import { Sidebar } from "./components/Sidebar";
import { StatusBar } from "./components/StatusBar";
import { outdatedCount, useClusterUpdate } from "./components/UpdateSettings";
import { Workspace } from "./components/Workspace";

const TasksView = lazy(() =>
  import("./components/TasksView").then((m) => ({ default: m.TasksView })),
);

const GoogleView = lazy(() =>
  import("./components/GoogleView").then((m) => ({ default: m.GoogleView })),
);
const TerminalView = lazy(() =>
  import("./components/TerminalView").then((m) => ({ default: m.TerminalView })),
);
import { isDesktopFinderAvailable, isLocalProject } from "./finder";
import { BROWSER_TAB, TERMINAL_TAB, useOpenTabs, workerTab, type TabTarget } from "./openTabs";
import { getPreferences, setPreferences, usePreferences } from "./preferences";
import { hasAi, isOffered, toSystems, withMainHost } from "./systems";
import type { Project, WorkerInfo, Worktree } from "./types";
import { useCore } from "./useCore";
import { isLiveBackend } from "./liveAudio";
import { useOverlayBridge } from "./overlayBridge";
import { usePointerBridge, type TaskControl } from "./pointerBridge";
import { LiveVoiceContext, useLiveVoice } from "./useLiveVoice";
import { columnOf, useTasks } from "./useTasks";
import { useVoice, VoiceContext } from "./useVoice";
import { useWorktrees, workspaceKey } from "./useWorktrees";

interface Target {
  profileId: string;
  project: Project | null;
  /** The branch workspace of the project; null for its main checkout. */
  worktree: Worktree | null;
}

/** The AI last used in each project and branch, picked again on coming back. */
const LAST_AI = "kame.lastAi";
const aiKey = (projectId: string, worktreeId: string | null) => `${projectId}:${worktreeId ?? ""}`;
function lastAi(projectId: string, worktreeId: string | null): string | undefined {
  try {
    return JSON.parse(localStorage.getItem(LAST_AI) ?? "{}")[aiKey(projectId, worktreeId)];
  } catch {
    return undefined;
  }
}
function rememberAi(projectId: string, worktreeId: string | null, profileId: string) {
  let all: Record<string, string> = {};
  try {
    all = JSON.parse(localStorage.getItem(LAST_AI) ?? "{}");
  } catch {}
  all[aiKey(projectId, worktreeId)] = profileId;
  localStorage.setItem(LAST_AI, JSON.stringify(all));
}

export function App() {
  const core = useCore();
  const tasks = useTasks(core.link);
  const worktrees = useWorktrees(core.projects, core.link);
  const clusterUpdate = useClusterUpdate(core.link, core.generation);
  /** Server whose AIs are showing; null for the galaxy of all servers. */
  const [visiting, setVisiting] = useState<string | null>(null);
  /** The last server other than the Main Host, whose chat outlives the zoom out. */
  const [remoteId, setRemoteId] = useState<string | null>(null);
  const [target, setTarget] = useState<Target | null>(null);
  // Outlives `target` so the workspace keeps its content while zooming out.
  const [shown, setShown] = useState<Target | null>(null);
  const [page, setPage] = useState<"tasks" | "google" | null>(null);
  const tasksOpen = page === "tasks";
  const googleOpen = page === "google";
  /** Server whose terminal covers the hub. It keeps running behind a workspace or the task board. */
  const [terminalId, setTerminalId] = useState<string | null>(null);
  /** Open when set; `nodeId` is the server that is chosen at first. */
  const [adding, setAdding] = useState<{ nodeId?: string } | null>(null);
  const { defaultHostId, pinnedProjects, directCuEnabled } = usePreferences();
  /** Open when set; `nodeId` goes straight to that server's AI providers, `profileId` to that AI's role. */
  const [settings, setSettings] = useState<{
    section?: SectionId;
    nodeId?: string;
    profileId?: string;
  } | null>(null);
  const liveContextRef = useRef<{
    nodeId: string | null;
    deviceNodeId: string | null;
    projectId: string | null;
    directCuSupported: boolean;
  }>({
    nodeId: null,
    deviceNodeId: null,
    projectId: null,
    directCuSupported: false,
  });
  const live = useLiveVoice(liveContextRef.current);
  // A call has the microphone and the speaker for itself, as the settings do.
  const voice = useVoice(core.link === "online", settings !== null, live.active || directCuEnabled);
  const { phase, cancelListening, endLoop } = voice;
  useEffect(() => {
    // The push-to-talk key and the microphone buttons stay within reach.
    if (!live.active || phase === "idle") return;
    endLoop();
    cancelListening();
  }, [live.active, phase, endLoop, cancelListening]);
  const [chatOpen, setChatOpen] = useState(false);
  /** The drawer is a modal dialog, so it takes Escape before this window does. */
  const [liveFilesOpen, setLiveFilesOpen] = useState(false);
  const openLiveFiles = useCallback(() => setLiveFilesOpen(true), []);
  const closeLiveFiles = useCallback(() => setLiveFilesOpen(false), []);
  const openTabs = useOpenTabs();
  const hostInput = useRef<HTMLDivElement>(null);
  const remoteInput = useRef<HTMLDivElement>(null);

  // Projects, AIs and conversations of one server mean nothing to another.
  useEffect(() => {
    setVisiting(null);
    setRemoteId(null);
    setTarget(null);
    setShown(null);
    setAdding(null);
    setTerminalId(null);
  }, [core.generation]);

  const alone = core.connectionMode === "standalone_fallback" ? core.localNodeId : undefined;
  /** While the Main Host is away, this machine takes its place everywhere but in the settings. */
  const nodes = useMemo(() => withMainHost(core.nodes, alone), [core.nodes, alone]);
  const mainHost = nodes.find((n) => n.is_main_host);
  const systems = useMemo(() => toSystems(nodes, core.profiles), [nodes, core.profiles]);
  const savedSystems = useMemo(
    () => toSystems(core.nodes, core.profiles),
    [core.nodes, core.profiles],
  );
  // A server may be deleted while it is showing.
  const current = systems.find((s) => s.node.id === visiting);
  const serverId = current?.node.id ?? null;
  const remote = systems.find((s) => s.node.id === remoteId && !s.node.is_main_host);
  const terminalNode = nodes.find((n) => n.id === terminalId);
  const terminalShowing = terminalNode !== undefined && target === null && !page;
  const remoteShowing = serverId !== null && serverId === remote?.node.id;
  liveContextRef.current.nodeId =
    target?.project?.node_id ?? current?.node.id ?? mainHost?.id ?? null;
  liveContextRef.current.deviceNodeId = core.machineNodeId;
  liveContextRef.current.directCuSupported = core.link === "online" && Boolean(core.machineNodeId);
  liveContextRef.current.projectId = target?.project?.id ?? null;
  const [defaultLiveBackend, setDefaultLiveBackend] = useState<string | null>(null);
  useEffect(() => {
    if (core.link !== "online") return;
    api.voiceSettings().then(
      (v) => setDefaultLiveBackend(v.live_backend && v.live_backend !== "off" ? v.live_backend : null),
      () => {},
    );
  }, [core.link]);
  const configuredLiveBackend = isLiveBackend(voice.settings.live_backend)
    ? voice.settings.live_backend
    : defaultLiveBackend;
  const taskControl = useRef<TaskControl | null>(null);
  const approvals = usePointerBridge(core.machineNodeId, core.link === "online", taskControl);
  useDirectCu(core.link === "online" ? core.machineNodeId : null, voice.settings, live, approvals, taskControl);
  useOverlayBridge({
    live,
    activeNodeName: nodes.find((n) => n.id === liveContextRef.current.nodeId)?.name ?? "",
    defaultBackend: configuredLiveBackend ?? live.backend ?? "gemini_live",
  });

  const visit = useCallback(
    (id: string | null) => {
      setVisiting(id);
      if (id !== null && id !== mainHost?.id) setRemoteId(id);
      setChatOpen(false);
    },
    [mainHost?.id],
  );
  const enter = useCallback(
    (next: Target) => {
      if (next.project) rememberAi(next.project.id, next.worktree?.id ?? null, next.profileId);
      setPage(null);
      setTarget(next);
      setShown(next);
      // Coming from the sidebar: the way back leads to the server this AI is on.
      if (!current || !hasAi(current, next.profileId)) {
        visit(systems.find((s) => hasAi(s, next.profileId))?.node.id ?? null);
      }
    },
    [current, systems, visit],
  );
  const leave = useCallback(() => setTarget(null), []);
  const openHub = useCallback(() => {
    setTarget(null);
    setPage(null);
    setTerminalId(null);
    visit(null);
  }, [visit]);
  const openHubPage = (next: NonNullable<typeof page>) => {
    setTarget(null);
    setPage(next);
  };
  const closePage = useCallback(() => {
    setPage(null);
    visit(null);
  }, [visit]);
  const openChat = useCallback(() => {
    setChatOpen(true);
    (remoteShowing ? remoteInput : hostInput).current?.focus({ preventScroll: true });
  }, [remoteShowing]);
  const openSettings = useCallback(() => setSettings({}), []);
  const openAutomations = useCallback(() => setSettings({ section: "automations" }), []);
  // Until the settings have that section, they open with their first one.
  const openVoice = useCallback(() => setSettings({ section: "voice" as string as SectionId }), []);
  const closeSettings = useCallback(() => setSettings(null), []);
  const openUsage = useCallback(() => setSettings({ section: "usage" }), []);
  const openProviders = useCallback((nodeId?: string) => setSettings({ section: "providers", nodeId }), []);
  const openServers = useCallback(() => setSettings({ section: "servers" }), []);
  const openUpdates = useCallback(() => setSettings({ section: "updates" }), []);
  const closeChat = useCallback(() => setChatOpen(false), []);
  const openPersona = useCallback((profileId: string) => setSettings({ profileId }), []);

  const openProfile = useCallback(
    (profileId: string) => enter({ profileId, project: null, worktree: null }),
    [enter],
  );
  const { reload: reloadWorktrees } = worktrees;
  const openProject = useCallback(
    (project: Project, worktree: Worktree | null = null) => {
      if (project.kind === "git") reloadWorktrees(project.id);
      const offered = core.profiles.filter(isOffered);
      const worktreeId = worktree?.id ?? null;
      const pick = (talkedWith?: string) =>
        offered.find((p) => p.id === lastAi(project.id, worktreeId)) ??
        offered.find((p) => p.id === talkedWith) ??
        offered.find((p) => p.id === project.default_ai_profile_id) ??
        offered.find((p) => p.id === target?.profileId) ??
        offered.find((p) => p.default_node_id === project.node_id) ??
        offered[0];
      const go = (talkedWith?: string) => {
        const profile = pick(talkedWith);
        if (profile) enter({ profileId: profile.id, project, worktree });
      };
      if (lastAi(project.id, worktreeId)) return go();
      // Not opened here before: the AI of the latest conversation in it carries on.
      api
        .projectSessions(project.id)
        .then((sessions) => go(sessions.find((s) => inWorkspace(s, project.id, worktreeId))?.ai_profile_id))
        .catch(() => go());
    },
    [core.profiles, target?.profileId, enter, reloadWorktrees],
  );
  const addProjectTo = useCallback((nodeId?: string) => setAdding({ nodeId }), []);
  /** Whether this machine has the files of a project and can show them. */
  const inFinder = (project: Project) =>
    isDesktopFinderAvailable() && isLocalProject(project.node_id, core.nodes, core.machineNodeId);
  /** The folder that is open, if this machine has it and can show it. */
  const finderRoot = ({ project, worktree }: Target) =>
    project && inFinder(project)
      ? (worktree?.path ?? project.root_path)
      : null;
  const activeWorktreeId = target?.worktree?.id ?? null;
  /** Open files belong to one checkout, so those of two branches never mix. */
  const tabsKey = target?.project ? workspaceKey(target.project.id, activeWorktreeId) : undefined;
  /** A chat without a project keeps its tabs (only the browser) per AI. */
  const shownKey = shown
    ? shown.project
      ? workspaceKey(shown.project.id, shown.worktree?.id)
      : `ai:${shown.profileId}`
    : undefined;
  const { open: openTab, refresh: refreshTabs } = openTabs;
  const openFile = useCallback(
    (file: TabTarget) => {
      if (tabsKey) openTab(tabsKey, file);
    },
    [tabsKey, openTab],
  );
  const { open: openPage, setNode: setBrowserNode } = core.browser;
  /** A page of the project's server, in the AI's Chromium. */
  const openBrowserUrl = useCallback(
    (url: string) => {
      if (!tabsKey) return;
      void openPage(url);
      openTab(tabsKey, BROWSER_TAB);
    },
    [tabsKey, openTab, openPage],
  );
  /** A link of a hub chat: the hub has no tabs, so the chat goes on in the workspace of its AI. */
  const openHubLink = useCallback(
    (url: string, profileId: string, nodeId?: string) => {
      setBrowserNode(nodeId);
      void openPage(url);
      openProfile(profileId);
      openTab(`ai:${profileId}`, BROWSER_TAB);
    },
    [setBrowserNode, openPage, openProfile, openTab],
  );
  /** Like a link, a worker of a hub chat is shown in a workspace: that of its project, if it has one. */
  const openHubWorker = useCallback(
    (worker: WorkerInfo, profileId: string) => {
      const project = core.projects.find((p) => p.id === worker.project_id);
      if (project) openProject(project);
      else openProfile(profileId);
      openTab(project ? workspaceKey(project.id) : `ai:${profileId}`, workerTab(worker));
    },
    [core.projects, openProject, openProfile, openTab],
  );
  const refreshFiles = useCallback(() => {
    if (tabsKey) refreshTabs(tabsKey);
  }, [tabsKey, refreshTabs]);
  const projectTabs = openTabs.of(tabsKey);
  const activeTab = projectTabs.tabs.find((t) => t.id === projectTabs.activeId);
  const openTerminal = (project: Project, worktree?: Worktree) => {
    openProject(project, worktree);
    openTab(workspaceKey(project.id, worktree?.id), TERMINAL_TAB);
  };
  const setPinned = (projectId: string, pinned: boolean) => {
    const others = getPreferences().pinnedProjects.filter((id) => id !== projectId);
    setPreferences({ pinnedProjects: pinned ? [...others, projectId] : others });
  };
  const createWorktree = async (source: Project, branch: string, base?: string, nodeId?: string) => {
    const project = nodeId ? await core.copyProject(source, nodeId) : source;
    openProject(project, await worktrees.create(project.id, branch, base));
  };
  const deleteWorktree = async (worktree: Worktree) => {
    await worktrees.remove(worktree.project_id, worktree.id);
    // Another workspace may have been opened meanwhile.
    const toMain = (open: Target | null) =>
      open?.worktree?.id === worktree.id ? { ...open, worktree: null } : open;
    setTarget(toMain);
    setShown(toMain);
  };
  const deleteProject = async (project: Project) => {
    await core.deleteProject(project.id);
    setPinned(project.id, false);
    // The workspace outlives the way back to the hub; its shell should not.
    if (shownKey && shown?.project?.id === project.id) openTabs.close(shownKey, TERMINAL_TAB.id);
    // Another project may have been opened meanwhile.
    setTarget((open) => (open?.project?.id === project.id ? null : open));
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Escape also closes menus and cancels Korean/Japanese input composition.
      if (e.key !== "Escape" || e.defaultPrevented || e.isComposing) return;
      // The settings cover the window and close themselves.
      if (settings || document.querySelector("dialog[open]")) return;
      if (page) closePage();
      else if (target) leave();
      // Closing it would end whatever runs there, so that takes its button.
      else if (terminalShowing) return;
      else if (chatOpen) setChatOpen(false);
      else visit(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [leave, visit, closePage, target, page, terminalShowing, chatOpen, settings]);

  const profile = useMemo(
    () => core.profiles.find((p) => p.id === shown?.profileId),
    [core.profiles, shown],
  );

  // The Main Host's main AI answers for it; any AI can be picked in the chat.
  // Without one there is no chat: another server's AI would not run there.
  const hostProfile = systems[0]?.sun;

  return (
    <VoiceContext value={voice}>
    <LiveVoiceContext value={live}>
    <div className="relative h-screen overflow-hidden">
      <ComputerApprovals approvals={approvals} nodes={nodes} />
      {/* Stays mounted below the settings, so chats and previews carry on. */}
      <div className={`flex h-full flex-col ${settings ? "invisible" : ""}`} inert={settings !== null}>
        <div className="flex min-h-0 flex-1">
          <Sidebar
            projects={core.projects}
            nodes={nodes}
            profiles={core.profiles}
            selectedId={target?.project?.id}
            worktrees={worktrees.all}
            activeWorktreeId={activeWorktreeId}
            onSelect={openProject}
            onCreateWorktree={createWorktree}
            onDeleteWorktree={deleteWorktree}
            onTerminal={openTerminal}
            inFinder={inFinder}
            pinnedIds={pinnedProjects}
            onPin={(project, pinned) => setPinned(project.id, pinned)}
            onAdd={() => setAdding({})}
            onDelete={deleteProject}
            onSettings={openSettings}
            onAutomations={openAutomations}
            onOpenHub={openHub}
            hubOpen={target === null && !page && !terminalShowing && serverId === null}
            onOpenTasks={() => openHubPage("tasks")}
            tasksOpen={tasksOpen}
            onOpenGoogle={() => openHubPage("google")}
            googleOpen={googleOpen}
            taskCount={tasks.list?.filter((t) => columnOf(t) !== "done").length ?? 0}
            automationCount={core.automations.list?.filter((a) => a.enabled).length ?? 0}
          />
          <main className="flex min-w-0 flex-1 flex-col overflow-hidden">
            <div className="relative min-h-0 flex-1 overflow-hidden">
              <div className="contents" inert={!!page || terminalShowing}>
                <Hub
                  systems={systems}
                  projects={core.projects}
                  link={core.link}
                  error={core.error}
                  activity={core.activity}
                  serverId={serverId}
                  focusId={target?.profileId ?? null}
                  chatOpen={chatOpen && (remoteShowing || Boolean(hostProfile))}
                  covered={settings !== null || !!page || terminalShowing}
                  onVisit={visit}
                  onOpen={openProfile}
                  onChat={openChat}
                  onAddAi={openProviders}
                  onProject={openProject}
                  onAddProject={addProjectTo}
                  onTerminal={setTerminalId}
                  onCloseChat={closeChat}
                  onServers={openServers}
                  onPersona={openPersona}
                  onSetMainHost={core.setMainHost}
                  onPrimaryAi={core.setPrimaryAi}
                  onUpdateNode={clusterUpdate.trigger}
                  onOpenUpdateSettings={openUpdates}
                  onRefresh={core.refresh}
                />
                {hostProfile && (
                  <HostChat
                    key={`${core.generation}:${hostProfile.id}`}
                    profile={hostProfile}
                    profiles={core.profiles}
                    nodeId={mainHost?.id}
                    hostName={mainHost?.name ?? "Main Host"}
                    recipient="Main Host"
                    active={target === null && !page && (serverId === null || serverId === mainHost?.id)}
                    open={chatOpen}
                    onToggle={setChatOpen}
                    onPersona={openPersona}
                    onOpenLink={openHubLink}
                    onOpenWorker={openHubWorker}
                    inputRef={hostInput}
                  />
                )}
                {remote?.sun && (
                  <HostChat
                    key={`${core.generation}:${remote.node.id}:${remote.sun.id}`}
                    profile={remote.sun}
                    profiles={core.profiles}
                    nodeId={remote.node.id}
                    hostName={remote.node.name}
                    recipient={remote.sun.name}
                    active={target === null && !page && remoteShowing && remote.node.mode !== "offline"}
                    open={chatOpen}
                    onToggle={setChatOpen}
                    onPersona={openPersona}
                    onOpenLink={openHubLink}
                    onOpenWorker={openHubWorker}
                    inputRef={remoteInput}
                  />
                )}
              </div>
              {terminalNode && (
                <div className={`absolute inset-0 flex-col ${terminalShowing ? "flex" : "hidden"}`}>
                  <Suspense fallback={null}>
                    <TerminalView
                      key={`${core.generation}:${terminalNode.id}`}
                      nodeId={terminalNode.id}
                      nodeName={terminalNode.name}
                      active={terminalShowing}
                      onClose={() => setTerminalId(null)}
                      closeLabel="← 허브로"
                    />
                  </Suspense>
                </div>
              )}
              <div className="layer workspace-layer" data-hidden={!target}>
                {shown && profile && (
                  <Workspace
                    key={`${core.generation}:${shown.profileId}:${shownKey ?? ""}`}
                    profile={profile}
                    project={shown.project}
                    activeWorktree={shown.worktree}
                    finderRoot={finderRoot(shown)}
                    onDeleteWorktree={deleteWorktree}
                    profiles={core.profiles}
                    nodes={nodes}
                    active={target !== null}
                    onBack={leave}
                    onSelectProfile={(next) => enter({ ...shown, profileId: next.id })}
                    onPersona={openPersona}
                    browser={core.browser}
                    files={openTabs.of(shownKey)}
                    onOpenTab={(tab) => shownKey && openTabs.open(shownKey, tab)}
                    onSelectTab={(id) => shownKey && openTabs.select(shownKey, id)}
                    onCloseTab={(id) => shownKey && openTabs.close(shownKey, id)}
                  />
                )}
              </div>
              {tasksOpen && (
                <Suspense fallback={null}>
                  <TasksView
                    tasks={tasks}
                    systems={systems}
                    projects={core.projects}
                    online={core.link === "online"}
                    onBack={closePage}
                  />
                </Suspense>
              )}
              {googleOpen && (
                <Suspense fallback={null}>
                  <GoogleView
                    online={core.link === "online"}
                    onBack={closePage}
                    onOpenGoogleSettings={() => {
                      closePage();
                      setSettings({ section: "google" });
                    }}
                  />
                </Suspense>
              )}
            </div>
            {!target?.project && (live.music || live.musicLoading || live.musicError) && (
              <FloatingMusicPlayer live={live} />
            )}
          </main>
          {target?.project && (
            <RightPanel
              key={`${core.generation}:${tabsKey ?? ""}`}
              project={target.project}
              worktreeId={activeWorktreeId}
              finderRoot={finderRoot(target)}
              nodes={nodes}
              transfers={core.transfers}
              onOpenBrowserUrl={openBrowserUrl}
              selectedPath={activeTab?.kind === "file" ? activeTab.path : undefined}
              onOpenFile={openFile}
              onRefreshFiles={refreshFiles}
            />
          )}
        </div>
        <StatusBar
          link={core.link}
          nodes={nodes}
          mainHost={mainHost}
          mode={core.connectionMode}
          hubName={core.hubName}
          remoteAvailable={core.remoteAvailable}
          onReconnect={core.reconnectHub}
          usage={core.usage}
          voice={voice}
          live={live}
          onVoiceSettings={openVoice}
          onUsageSettings={openUsage}
          onProviderSettings={openProviders}
          outdatedCount={outdatedCount(clusterUpdate.status)}
          onOpenUpdateSettings={openUpdates}
          onOpenLiveFiles={openLiveFiles}
        />
      </div>
      {settings && (
        <SettingsView
          initial={settings.section}
          systems={savedSystems}
          localNodeId={core.localNodeId}
          providersOf={settings.nodeId}
          personaOf={settings.profileId}
          profiles={core.profiles}
          projects={core.projects}
          usage={core.usage}
          browser={core.browser}
          transfers={core.transfers}
          automations={core.automations}
          updates={clusterUpdate}
          online={core.link === "online"}
          onPrimaryAi={core.setPrimaryAi}
          onComputerUse={core.setComputerUse}
          onSetMainHost={core.setMainHost}
          onAddNode={core.addNode}
          onPairNode={core.pairNode}
          onUpdateNode={core.updateNode}
          onDeleteNode={core.deleteNode}
          onRefresh={core.refresh}
          onOpenGoogle={() => {
            closeSettings();
            openHubPage("google");
          }}
          onClose={closeSettings}
        />
      )}
      {adding && (
        <ProjectModal
          nodes={nodes}
          initialNodeId={adding.nodeId ?? defaultHostId}
          profiles={core.profiles}
          projects={core.projects}
          onCreate={async (request) => openProject(await core.addProject(request))}
          onClose={() => setAdding(null)}
        />
      )}
      <PermissionsOnboarding />
      <LiveCallBar live={live} onOpenFiles={openLiveFiles} />
      <LiveFileDrawer
        key={core.generation}
        open={liveFilesOpen}
        onClose={closeLiveFiles}
        live={live}
        projects={core.projects}
        nodes={nodes}
      />
    </div>
    </LiveVoiceContext>
    </VoiceContext>
  );
}
