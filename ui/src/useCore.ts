import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { flushSync } from "react-dom";
import {
  api,
  getConnectionGeneration,
  getConnectionInfo,
  onConnectionChange,
  onEvent,
  openEvents,
  recheckConnection,
  switchToLocalFallback,
  syncMainHostToLocal,
  type Link,
} from "./api";
import { findLocalNodeId, isReachable, onWake, watchHub, type ConnectionMode } from "./connection";
import { getPreferences, setPreferences } from "./preferences";
import { isLiveCallActive, playNotificationSound, unlockSoundOnInput } from "./sound";
import type {
  AiProfile,
  CreateNodeRequest,
  CreateProjectRequest,
  Node,
  Project,
  UpdateNodeRequest,
  UsageSummary,
} from "./types";
import { useActivity } from "./useActivity";
import { useAutomations } from "./useAutomations";
import { useBrowser } from "./useBrowser";
import {
  clearWorkspaceStatus,
  NO_TURNS,
  updateTurnBook,
  useWorkspaceStatus,
  withAsking,
  withSessions,
  withTurn,
} from "./useChat";
import { useTransfers } from "./useTransfers";

const withNode = (all: Node[], node: Node) =>
  all.some((n) => n.id === node.id)
    ? all.map((n) => (n.id === node.id ? node : n))
    : [...all, node];

const withoutNode = (all: Node[], id: string) => all.filter((n) => n.id !== id);

/** How often a Main Host that was lost is looked for. */
const HUB_CHECK_MS = 15_000;
/** When the servers have told each other about a new Main Host. */
const MESH_DELAYS_MS = [2_000, 6_000];

/** A reply that ends in a permission request would sound twice otherwise. */
const SOUND_GAP_MS = 1500;
let lastSound = 0;

/** `urgent` sounds also while the window is in front: the AI waits for the user. */
function notify(kind: "soundOnReply" | "soundOnTask", urgent = false) {
  const preferences = getPreferences();
  if (!preferences[kind]) return;
  if (!urgent && isLiveCallActive()) return;
  if (!urgent && preferences.soundOnlyBackground && !document.hidden && document.hasFocus()) return;
  const now = Date.now();
  if (now - lastSound < SOUND_GAP_MS) return;
  lastSound = now;
  void playNotificationSound(preferences.soundId, preferences.soundVolume);
}

/** Server state shared by the whole window. Updated by push events, never by polling. */
export function useCore() {
  const [link, setLink] = useState<Link>("connecting");
  const [error, setError] = useState<string>();
  const [nodes, setNodes] = useState<Node[]>([]);
  /** The machine running the connected kame-core, whoever is Main Host. */
  const [localNodeId, setLocalNodeId] = useState<string>();
  const [profiles, setProfiles] = useState<AiProfile[]>([]);
  const [projects, setProjects] = useState<Project[]>([]);
  const [usage, setUsage] = useState<UsageSummary>();
  const connection = useSyncExternalStore(onConnectionChange, getConnectionInfo);
  /** Differs after every switch to another server. */
  const generation = useSyncExternalStore(onConnectionChange, getConnectionGeneration);
  const connectionMode: ConnectionMode = connection?.mode ?? "local";
  /** The Main Host that was lost answers again. */
  const [remoteAvailable, setRemoteAvailable] = useState(false);
  /** Counts reads and changes, so an answer from before a change is dropped. */
  const projectsTurn = useRef(0);
  const activity = useActivity(link);
  const browser = useBrowser(link);
  const transfers = useTransfers(link);
  const automations = useAutomations(link);
  const workspaceStatus = useWorkspaceStatus();

  useEffect(() => {
    const fail = (e: Error) => setError(e.message);
    const loadNodes = () => api.nodes().then(setNodes, fail);
    const loadProjects = () => {
      const turn = ++projectsTurn.current;
      api.projects().then((all) => {
        if (projectsTurn.current === turn) setProjects(all);
      }, fail);
    };
    const loadUsage = () => {
      const midnight = new Date();
      midnight.setHours(0, 0, 0, 0);
      api.usageSince(midnight).then(setUsage, fail);
    };

    let rechecks: number[] = [];
    const recheckLater = () => {
      rechecks.forEach(clearTimeout);
      rechecks = MESH_DELAYS_MS.map((delay) =>
        window.setTimeout(() => void recheckConnection(true).catch(() => undefined), delay),
      );
    };

    /** Sessions heard of since the newest list was asked for. */
    let touched = new Set<string>();
    const loadTurns = async (all: AiProfile[]) => {
      const mine = (touched = new Set());
      const lists = await Promise.all(all.map((p) => api.sessions(p.id, null)));
      if (touched === mine) updateTurnBook((book) => withSessions(book, lists.flat(), mine));
    };
    /** Read anew on every change, as the events do not say which workspace waits. */
    let permissionsTurn = 0;
    const loadPermissions = () => {
      const turn = ++permissionsTurn;
      api.pendingPermissions().then(
        (pending) => {
          if (turn === permissionsTurn) updateTurnBook((book) => withAsking(book, pending));
        },
        // Older servers cannot tell; the chat still shows its own requests.
        () => undefined,
      );
    };

    const stopUnlock = unlockSoundOnInput();
    /** When each task was finished: editing a finished task announces it again. */
    const MAX_FINISHED_TASKS = 200;
    const finished = new Map<string, string>();
    const stopEvents = onEvent((event) => {
      if (event.type === "node.status") {
        setNodes((all) => withNode(all, event.data));
      } else if (event.type === "node.deleted") {
        setNodes((all) => withoutNode(all, event.data.node_id));
      } else if (event.type === "profiles.updated") {
        api.profiles().then(setProfiles, fail);
      } else if (event.type === "projects.updated") {
        loadProjects();
      } else if (event.type === "main_host.changed") {
        loadNodes();
        recheckLater();
      } else if (event.type === "usage.recorded") {
        loadUsage();
      } else if (event.type === "turn.state") {
        touched.add(event.data.session_id);
        updateTurnBook((book) => withTurn(book, event.data));
      } else if (event.type === "permission.requested") {
        notify("soundOnReply", true);
        loadPermissions();
      } else if (event.type === "permission.decided") {
        loadPermissions();
      } else if (event.type === "message.done") {
        if (event.data.role === "assistant") notify("soundOnReply");
      } else if (event.type === "task.status") {
        const { id, status, finished_at } = event.data;
        if (status !== "done" && status !== "completed") return;
        if (id && finished_at) {
          if (finished.get(id) === finished_at) return;
          if (!finished.has(id) && finished.size >= MAX_FINISHED_TASKS) {
            const oldest = finished.keys().next().value;
            if (oldest !== undefined) finished.delete(oldest);
          }
          finished.set(id, finished_at);
        }
        notify("soundOnTask");
      }
    });
    const follow = (next: Link, reason?: string) => {
      setLink(next);
      setError(reason);
      if (next !== "online") return;
      // Anything may have changed while disconnected.
      loadNodes();
      // Older servers cannot tell; everything else works without it.
      api.ownNode().then((node) => setLocalNodeId(node.id), () => undefined);
      loadUsage();
      api.profiles().then((all) => {
        setProfiles(all);
        // Only the marks in the sidebar depend on it.
        loadTurns(all).catch(() => undefined);
      }, fail);
      loadPermissions();
      loadProjects();
    };
    const close = openEvents(follow, () => {
      // At once, so that everything that loads when online does so again even if
      // the next server answers right away.
      projectsTurn.current++;
      permissionsTurn++;
      touched = new Set();
      flushSync(() => {
        updateTurnBook(() => NO_TURNS);
        setLink("connecting");
        setNodes([]);
        setLocalNodeId(undefined);
        setProfiles([]);
        setProjects([]);
        setUsage(undefined);
      });
    });
    return () => {
      stopUnlock();
      stopEvents();
      close();
      rechecks.forEach(clearTimeout);
    };
  }, []);

  useEffect(() => {
    setRemoteAvailable(false);
    const { url, token, local_url, remote_url, remote_token } = getConnectionInfo() ?? {};
    if (connectionMode === "remote_hub" && url && local_url && local_url !== url) {
      return watchHub({
        // Not whether events arrive, as their stream reconnects by itself.
        probe: () => isReachable(url, token),
        onLost: async () => {
          if (!(await isReachable(local_url))) return false;
          // It may have been left while we asked.
          const now = getConnectionInfo();
          if (now?.url === url && now.token === token) switchToLocalFallback();
          return true;
        },
      });
    }
    if (connectionMode === "standalone_fallback" && remote_url) {
      let stopped = false;
      const check = async () => {
        const found = await isReachable(remote_url, remote_token ?? undefined);
        if (stopped) return;
        setRemoteAvailable(found);
        // Back by itself, so that every app shows the same projects and chats again.
        if (found) await recheckConnection().catch(() => undefined);
      };
      void check();
      const timer = setInterval(check, HUB_CHECK_MS);
      const stopWaking = onWake(() => void check());
      return () => {
        stopped = true;
        clearInterval(timer);
        stopWaking();
      };
    }
  }, [connectionMode, connection?.remote_url, connection?.remote_token, generation]);

  /** Returns whether the Main Host is in use again. */
  const reconnectHub = useCallback(async () => {
    await recheckConnection().catch(() => undefined);
    const back = getConnectionInfo()?.mode !== "standalone_fallback";
    if (!back) setRemoteAvailable(false);
    return back;
  }, []);

  const keepProject = useCallback((project: Project) => {
    projectsTurn.current++;
    // The event that announces it may have been faster.
    setProjects((all) => [...all.filter((p) => p.id !== project.id), project].sort((a, b) => a.name.localeCompare(b.name)));
    return project;
  }, []);
  const addProject = useCallback(async (request: CreateProjectRequest) => {
    const created = await api.createProject(request);
    // Older servers do not return the chosen agent.
    return keepProject({
      ...created,
      default_ai_profile_id: created.default_ai_profile_id ?? request.default_ai_profile_id,
    });
  }, [keepProject]);
  const copyProject = useCallback(
    async (project: Project, nodeId: string) => keepProject(await api.copyProject(project.id, nodeId)),
    [keepProject],
  );
  const deleteProject = useCallback(async (projectId: string) => {
    await api.deleteProject(projectId);
    projectsTurn.current++;
    setProjects((all) => all.filter((p) => p.id !== projectId));
  }, []);

  /** Shown at once; the `node.status` event that follows carries the same data. */
  const setPrimaryAi = useCallback(async (nodeId: string, profileId: string) => {
    const node = await api.setPrimaryAi(nodeId, profileId);
    setNodes((all) => withNode(all, node));
  }, []);
  const setMainHost = useCallback(async (nodeId: string) => {
    const node = await api.setMainHost(nodeId);
    // New work goes to the new Main Host, not to a default chosen earlier.
    setPreferences({ defaultHostId: "" });
    setNodes((all) =>
      withNode(all.map((n) => (n.is_main_host ? { ...n, is_main_host: false } : n)), node),
    );
    // Changed by now, so nothing below may look like a failed change.
    if (getConnectionInfo()?.mode === "remote_hub") {
      // If this fails, the servers tell each other, which is checked for later.
      await syncMainHostToLocal(node).catch(() => undefined);
    }
    // The next server sends everything anew.
    if (await recheckConnection().catch(() => false)) return;
    await api.nodes().then(setNodes, () => undefined);
  }, []);
  const setComputerUse = useCallback(async (nodeId: string, enabled: boolean) => {
    const node = await api.setComputerUse(nodeId, enabled);
    setNodes((all) => withNode(all, node));
  }, []);

  const addNode = useCallback(async (request: CreateNodeRequest) => {
    const node = await api.createNode(request);
    setNodes((all) => withNode(all, node));
  }, []);
  const updateNode = useCallback(async (nodeId: string, request: UpdateNodeRequest) => {
    const node = await api.updateNode(nodeId, request);
    setNodes((all) => withNode(all, node));
  }, []);
  const deleteNode = useCallback(async (nodeId: string) => {
    await api.deleteNode(nodeId);
    setNodes((all) => withoutNode(all, nodeId));
  }, []);

  /** Call this after anything that may add, remove or rename AIs; older servers do not announce it. */
  const refresh = useCallback(async () => {
    const [nextNodes, nextProfiles] = await Promise.all([api.nodes(), api.profiles()]);
    setNodes(nextNodes);
    setProfiles(nextProfiles);
  }, []);

  const pairNode = useCallback(
    async (code: string) => {
      const node = await api.pairNode(code);
      setNodes((all) => withNode(all, node));
      // Paired by now, so a failed refresh must not look like a failed pairing.
      await refresh().catch(() => undefined);
      return node;
    },
    [refresh],
  );

  return {
    connectionMode,
    hubName: connection?.hub_name ?? null,
    generation,
    remoteAvailable,
    reconnectHub,
    link,
    error,
    nodes,
    localNodeId,
    /** This computer, which need not be the one running the connected kame-core. */
    machineNodeId: findLocalNodeId(connection, nodes),
    profiles,
    projects,
    usage,
    activity,
    browser,
    transfers,
    automations,
    workspaceStatus,
    clearWorkspaceStatus,
    addProject,
    copyProject,
    deleteProject,
    setPrimaryAi,
    setMainHost,
    setComputerUse,
    addNode,
    pairNode,
    updateNode,
    deleteNode,
    refresh,
  };
}
