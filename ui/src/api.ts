import { invoke, isTauri } from "@tauri-apps/api/core";
import {
  findLocalNodeId,
  findSameNode,
  liveCallConnection,
  localConnection,
  onWake,
  sameTarget,
  toLocalFallback,
  toRemoteHub,
  type ConnectionInfo,
  type LiveCallServer,
} from "./connection";
import type {
  AiProfile,
  Attachment,
  Automation,
  AutomationRun,
  BrowseResponse,
  BrowserLog,
  BrowserState,
  BrowserViewport,
  CheckpointInfo,
  ClientEvent,
  CreateAutomationRequest,
  CreateNodeRequest,
  CreateProjectRequest,
  CreateTransferRequest,
  DiscordBinding,
  DiscordUpdate,
  DiscordVoiceChannelsResponse,
  DiscordVoiceJoin,
  DiscordVoiceStatus,
  DiscoveredProject,
  FailoverConfig,
  FailoverStatus,
  FileEntry,
  FileTransfer,
  IntegrationTestResult,
  MergeWorktreeResult,
  MeshBroadcast,
  Message,
  Node,
  NodePing,
  NodeQuotasResponse,
  PairCode,
  PermissionDecision,
  PermissionRequest,
  PersonaUpdate,
  PostMessageResponse,
  ProfilePersona,
  SharedMemory,
  Project,
  ProviderStatus,
  ProviderTest,
  ProviderUpdate,
  RestoreCheckpointResult,
  Session,
  GoogleAccount,
  GoogleReply,
  GoogleRequest,
  SlackBinding,
  SlackUpdate,
  SpeakResponse,
  PushReport,
  PushStatus,
  TelegramBinding,
  TelegramUpdate,
  TranscribeResponse,
  UpdateNodeRequest,
  UsageSummary,
  VoiceSettings,
  VoiceSettingsChange,
  VoiceTestResult,
  MusicPlaylist,
  MusicPlaylistTrack,
  ResolvedMusicTrack,
  LiveCallDetail,
  LiveCallSummary,
  DispatchLiveFileRequest,
  DispatchLiveFileResponse,
  LiveFileDetail,
  LiveFileItem,
  LiveSyncStatus,
  UploadLiveFile,
  WorkerActivity,
  WorkerInfo,
  Worktree,
  WolResult,
} from "./types";
import { toVoiceList } from "./voices";

let connection: Promise<ConnectionInfo> | undefined;
/** Set once connected, for URLs that are needed while rendering. */
let connected: ConnectionInfo | undefined;
/** Grows whenever another server takes over; nothing known from the one before holds then. */
let generation = 0;
/** Ends the reads that the server before has not answered. */
let reads = new AbortController();
const connectionListeners = new Set<(switched: boolean) => void>();

/** The desktop shell starts (or finds) kame-core; a plain browser uses Vite env vars. */
function connect(): Promise<ConnectionInfo> {
  connection ??= (
    isTauri()
      ? invoke<ConnectionInfo>("core_connection")
      : Promise.resolve(
          localConnection(
            import.meta.env?.VITE_KAME_URL ?? "http://127.0.0.1:7878",
            import.meta.env?.VITE_KAME_TOKEN ?? "",
          ),
        )
  ).then(
    (found) => {
      adopt(found);
      return found;
    },
    (error) => {
      connection = undefined; // allow a retry
      throw new Error(String(error));
    },
  );
  return connection;
}

/** Returns whether this is another server than before. */
function adopt(next: ConnectionInfo): boolean {
  const switched = connected !== undefined && !sameTarget(connected, next);
  connected = next;
  connection = Promise.resolve(next);
  if (switched) {
    generation++;
    browserOfNodes = true;
    knownSessions.clear();
    missingSessions.clear();
    lookups.clear();
    const unanswered = reads;
    reads = new AbortController();
    unanswered.abort();
  }
  connectionListeners.forEach((listener) => listener(switched));
  return switched;
}

/** Undefined until connected. */
export const getConnectionInfo = (): ConnectionInfo | undefined => connected;

/** Differs after every switch to another server. */
export const getConnectionGeneration = (): number => generation;

/** `switched` tells whether another server is used now, or only the mode changed. */
export function onConnectionChange(listener: (switched: boolean) => void): () => void {
  connectionListeners.add(listener);
  return () => void connectionListeners.delete(listener);
}

/** Goes on with the server of this machine while the Main Host is away. */
export function switchToLocalFallback(): boolean {
  return connected !== undefined && adopt(toLocalFallback(connected));
}

export function switchToRemoteHub(url: string, token: string, hubName: string): boolean {
  return connected !== undefined && adopt(toRemoteHub(connected, url, token, hubName));
}

/**
 * Asks the desktop shell for the current Main Host and uses it if it can be
 * reached. Returns whether that is another server than before. With
 * `onlyNewHost`, one that merely went away or came back changes nothing.
 */
export async function recheckConnection(onlyNewHost = false): Promise<boolean> {
  if (!isTauri()) return false;
  const before = await connect();
  const found = await invoke<ConnectionInfo>("resolve_connection");
  if (onlyNewHost && found.remote_url === before.remote_url) return false;
  // Something else has switched in the meantime, and knows better.
  return connected === before && adopt(found);
}

/**
 * Tells the server of this machine about a Main Host that was chosen on
 * another one, as the choice is looked up there. Returns false when it does not
 * know that machine; the servers then have to tell each other.
 */
export async function syncMainHostToLocal(chosen: Node): Promise<boolean> {
  const { local_url, local_token } = await connect();
  const local = { url: local_url, token: local_token };
  const node = findSameNode(chosen, await request<Node[]>(local, "GET", "/nodes"));
  if (!node) return false;
  await request<Node>(local, "POST", `/nodes/${encodeURIComponent(node.id)}/set-main`);
  return true;
}

/** Asks the server of this machine, whichever one is in use. */
async function callLocal<T>(method: string, path: string, body?: unknown): Promise<T> {
  const { local_url: url, local_token: token } = await connect();
  return request<T>({ url, token }, method, path, body);
}

/** For endpoints that `api` does not cover. */
export async function call<T>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const server = await connect();
  const asked = generation;
  // Writes are left alone: ending the request could end the work as well.
  const read = method === "GET";
  const outdated = () => read && asked !== generation && !signal?.aborted;
  try {
    const answer = await request<T>(server, method, path, body, signal ?? (read ? reads.signal : undefined));
    if (!outdated()) return answer;
  } catch (error) {
    if (!outdated()) throw error;
  }
  return call(method, path, body, signal);
}

export async function request<T>(
  { url, token }: Pick<ConnectionInfo, "url" | "token">,
  method: string,
  path: string,
  body?: unknown,
  signal?: AbortSignal,
): Promise<T> {
  const response = await fetch(`${url}/api/v1${path}`, {
    method,
    headers: {
      Authorization: `Bearer ${token}`,
      ...(body !== undefined && { "Content-Type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal,
  });
  if (!response.ok) {
    const detail = await response.json().catch(() => null);
    const error = new Error(detail?.error ?? `HTTP ${response.status}`) as Error & { status?: number };
    error.status = response.status;
    throw error;
  }
  // Some writes may answer with an empty body.
  const text = await response.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

export type Effort = "low" | "medium" | "high" | "max";

/** Omitted fields keep their value; an empty model returns to the profile's own. */
export interface ModelChange {
  ai_profile_id?: string;
  model?: string;
  effort?: string;
}

/** The version of a server, and whether it can be updated right now. */
export interface NodeUpdateStatus {
  node_id: string;
  node_name: string;
  version: string;
  git_sha: string;
  built_at: string;
  os: string;
  arch: string;
  online: boolean;
  busy_turns: number;
  running_workers: number;
  update_available: boolean;
  latest_sha?: string | null;
  updating: boolean;
  last_message?: string | null;
}

export interface ClusterUpdateStatus {
  hub_sha: string;
  hub_version: string;
  nodes: NodeUpdateStatus[];
}

export interface AiCliStatus {
  provider: string;
  name: string;
  installed_version?: string | null;
  latest_version?: string | null;
  update_available: boolean;
  update_command?: string | null;
  updating: boolean;
  last_message?: string | null;
}

export interface NodeAiUpdateStatus {
  node_id: string;
  node_name: string;
  online: boolean;
  checked_at?: string | null;
  clis: AiCliStatus[];
  error?: string | null;
}

export interface ClusterAiUpdateStatus {
  nodes: NodeAiUpdateStatus[];
}

/** For whatever has the focus in the page: a key such as "Enter", or text to insert. */
export type BrowserKeyInput = { key: string } | { text: string };

const providerUrl = (nodeId: string, provider: string) =>
  `/nodes/${nodeId}/settings/providers/${encodeURIComponent(provider)}`;

const worktreesUrl = (projectId: string) => `/projects/${encodeURIComponent(projectId)}/worktrees`;

/** `rest` goes between the path and the query; without a worktree the main checkout is meant. */
const checkpointsUrl = (projectId: string, worktreeId?: string | null, rest = "") =>
  `/projects/${encodeURIComponent(projectId)}/checkpoints${rest}${
    worktreeId ? `?${new URLSearchParams({ worktree_id: worktreeId })}` : ""
  }`;

const discordVoiceUrl = (nodeId: string) =>
  `/integrations/discord/${encodeURIComponent(nodeId)}/voice`;

function fileUrl(project: Project, operation: string, path: string, worktreeId?: string | null): string {
  const query = new URLSearchParams({ project_id: project.id, path });
  if (worktreeId) query.set("worktree_id", worktreeId);
  return `/nodes/${project.node_id}/${operation}?${query}`;
}

/** Sessions seen so far: stream events name only the session, not its AI. */
const MAX_KNOWN_SESSIONS = 500;
const MAX_MISSING_SESSIONS = 200;
const knownSessions = new Map<string, Session>();
/** Session IDs looked up and not found in the recent list, to avoid repeated list fetches. */
const missingSessions = new Set<string>();

function remember(session: Session): Session {
  missingSessions.delete(session.id);
  knownSessions.delete(session.id);
  if (knownSessions.size >= MAX_KNOWN_SESSIONS) {
    const oldest = knownSessions.keys().next().value;
    if (oldest !== undefined) knownSessions.delete(oldest);
  }
  knownSessions.set(session.id, session);
  return session;
}

async function listSessions(query: string): Promise<Session[]> {
  const sessions = await call<Session[]>("GET", `/sessions${query}`);
  sessions.forEach(remember);
  return sessions;
}

const lookups = new Map<string, Promise<Session | undefined>>();

/** Sessions started elsewhere (CLI, Discord) are looked up once. */
export async function findSession(id: string): Promise<Session | undefined> {
  const known = knownSessions.get(id);
  if (known) return known;
  if (missingSessions.has(id)) return undefined;
  let lookup = lookups.get(id);
  if (!lookup) {
    lookup = listSessions("")
      .then(
        () => {
          const found = knownSessions.get(id);
          if (!found) {
            if (missingSessions.size >= MAX_MISSING_SESSIONS) {
              const oldest = missingSessions.values().next().value;
              if (oldest !== undefined) missingSessions.delete(oldest);
            }
            missingSessions.add(id);
          }
          return found;
        },
        () => undefined,
      )
      .finally(() => {
        lookups.delete(id);
      });
    lookups.set(id, lookup);
  }
  return lookup;
}

const MAX_ATTACHMENT_BYTES = 100 * 1024 * 1024;

export const readBase64 = (file: Blob, name: string) => blobToBase64(file, `'${name}' 파일을 읽지 못했습니다.`);

/** Fails with `problem` as its message. */
export function blobToBase64(blob: Blob, problem: string): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    // A data URL: everything after the comma is the content.
    reader.onload = () => resolve((reader.result as string).split(",")[1] ?? "");
    reader.onerror = () => reject(new Error(problem));
    reader.readAsDataURL(blob);
  });
}

type Json = Record<string, unknown>;

/** The first of `keys` that holds a non-empty string. */
const textOf = (data: Json, ...keys: string[]) =>
  keys.map((key) => data[key]).find((v): v is string => typeof v === "string" && v !== "");

/** Accepts bare base64 as well as a complete data URL. */
function toImage(data: Json): string {
  const image = textOf(data, "data_base64", "image_base64", "png_base64", "screenshot", "data");
  if (!image) throw new Error("서버가 캡처 이미지를 보내지 않았습니다.");
  if (image.startsWith("data:image/")) return image;
  return `data:${textOf(data, "mime_type") ?? "image/png"};base64,${image}`;
}

function toTime(value: unknown): number | undefined {
  // CDP timestamps may come in seconds.
  if (typeof value === "number") return value < 1e11 ? value * 1000 : value;
  const time = typeof value === "string" ? Date.parse(value) : NaN;
  return Number.isNaN(time) ? undefined : time;
}

function toLog(item: Json | string): BrowserLog {
  if (typeof item === "string") return { level: "info", text: item };
  const level = textOf(item, "level", "type", "kind")?.toLowerCase() ?? "";
  return {
    level: /error|exception|assert|severe/.test(level)
      ? "error"
      : level.startsWith("warn")
        ? "warning"
        : "info",
    text: textOf(item, "text", "message") ?? JSON.stringify(item),
    time: toTime(item.timestamp ?? item.created_at),
    source: textOf(item, "source", "url"),
  };
}

function toLogs(data: unknown): BrowserLog[] {
  const list = Array.isArray(data)
    ? data
    : Object.values((data ?? {}) as Json).find((value) => Array.isArray(value));
  return ((list ?? []) as (Json | string)[]).map(toLog);
}

/** False once the server turned out to be from before the browsers of nodes; it only has its own. */
let browserOfNodes = true;

const browserPath = (nodeId: string | undefined, prefix: string, action: string) =>
  `${prefix}${nodeId && browserOfNodes ? `/nodes/${encodeURIComponent(nodeId)}` : ""}/browser${action && `/${action}`}`;

/** `/browser/{action}` of a node. A server that does not know the route answers 404 without a reason. */
async function browserCall<T>(nodeId: string | undefined, method: string, action: string, body?: unknown): Promise<T> {
  const onNode = Boolean(nodeId && browserOfNodes);
  try {
    return await call<T>(method, browserPath(nodeId, "", action), body);
  } catch (error) {
    if (!onNode || (error as Error).message !== "HTTP 404") throw error;
    browserOfNodes = false;
    return call<T>(method, browserPath(undefined, "", action), body);
  }
}

/** Reads binary data. Without a `mimeType`, the type is what the server says. */
async function fetchBlob(path: string, mimeType?: string, signal?: AbortSignal): Promise<Blob> {
  const { url, token } = await connect();
  const response = await fetch(`${url}/api/v1${path}`, {
    method: "GET",
    headers: { Authorization: `Bearer ${token}` },
    signal,
  });
  if (!response.ok) {
    const detail = await response.json().catch(() => null);
    const error = new Error(detail?.error ?? `HTTP ${response.status}`) as Error & { status?: number };
    error.status = response.status;
    throw error;
  }
  return new Blob([await response.arrayBuffer()], {
    type: mimeType ?? response.headers.get("content-type") ?? "application/octet-stream",
  });
}

export type MusicServer = Pick<ConnectionInfo, "url" | "token">;
const playlistsPath = "/voice/live/playlists";
const playlistPath = (id: string) => `${playlistsPath}/${encodeURIComponent(id)}`;

export async function musicConnection(server: MusicServer | LiveCallServer = "auto") {
  return typeof server === "string" ? liveCallConnection(await connect(), server) : server;
}

async function musicRequest<T>(server: MusicServer | LiveCallServer = "auto", method: string, path: string, body?: unknown) {
  const target = await musicConnection(server);
  return request<T>(target, method, path, body);
}

/** With `prepare` the server also downloads the song, to play it later. */
const resolveMusicTrack = (query: string, server?: MusicServer | LiveCallServer, prepare?: boolean) =>
  musicRequest<ResolvedMusicTrack>(server, "POST", "/voice/live/music/resolve", { query, prepare });

const recommendNextMusicTrack = (
  body: { url?: string; title?: string; channel?: string; exclude_urls?: string[]; prepare?: boolean },
  server?: MusicServer | LiveCallServer,
) => musicRequest<ResolvedMusicTrack>(server, "POST", "/voice/live/music/next-recommended", body);

const listMusicPlaylists = (server?: MusicServer | LiveCallServer) =>
  musicRequest<MusicPlaylist[]>(server, "GET", playlistsPath);

const createMusicPlaylist = (name: string, server?: MusicServer | LiveCallServer) =>
  musicRequest<MusicPlaylist>(server, "POST", playlistsPath, { name });

const deleteMusicPlaylist = (id: string, server?: MusicServer | LiveCallServer) =>
  musicRequest<void>(server, "DELETE", playlistPath(id));

const addMusicPlaylistTrack = (
  playlistId: string,
  body: { query: string; title?: string; channel?: string | null; duration_secs?: number | null },
  server?: MusicServer | LiveCallServer,
) => musicRequest<MusicPlaylistTrack>(server, "POST", `${playlistPath(playlistId)}/tracks`, body);

const deleteMusicPlaylistTrack = (playlistId: string, trackId: string, server?: MusicServer | LiveCallServer) =>
  musicRequest<void>(server, "DELETE", `${playlistPath(playlistId)}/tracks/${encodeURIComponent(trackId)}`);

export const warmComputerUse = (nodeId: string) =>
  call<{ ok: boolean; warmed: boolean }>("POST", `/nodes/${encodeURIComponent(nodeId)}/computer/warm`);

export const runDirectComputerUse = (nodeId: string, goal: string, source?: "voice" | "ui") =>
  call<import("./types").DirectCuResult>("POST", `/nodes/${encodeURIComponent(nodeId)}/computer/run`, { goal, source });

export const api = {
  warmComputerUse,
  runDirectComputerUse,
  browserState: (nodeId?: string) => browserCall<BrowserState>(nodeId, "GET", "state"),
  browserOpen: (nodeId: string | undefined, url: string, viewport: BrowserViewport) =>
    browserCall<unknown>(nodeId, "POST", "open", { url, ...viewport }),
  /** A data URL of the page as the AI sees it, one pixel for each CSS pixel of its viewport. */
  browserScreenshot: (nodeId?: string) => browserCall<Json>(nodeId, "POST", "screenshot", {}).then(toImage),
  /** In CSS pixels of the page's viewport, like everything below. */
  browserClickAt: (nodeId: string | undefined, x: number, y: number, button: "left" | "right" = "left") =>
    browserCall<BrowserState>(nodeId, "POST", "click-at", { x, y, button }),
  browserScroll: (nodeId: string | undefined, x: number, y: number, delta_x: number, delta_y: number) =>
    browserCall<BrowserState>(nodeId, "POST", "scroll", { x, y, delta_x, delta_y }),
  browserKey: (nodeId: string | undefined, input: BrowserKeyInput) =>
    browserCall<BrowserState>(nodeId, "POST", "key", input),
  browserConsole: (nodeId?: string) => browserCall<unknown>(nodeId, "GET", "console").then(toLogs),
  browserClose: (nodeId?: string) => browserCall<unknown>(nodeId, "POST", "close"),
  /** The machine running the kame-core this window is connected to. */
  ownNode: () => call<Node>("GET", "/node"),
  nodes: () => call<Node[]>("GET", "/nodes"),
  createNode: (request: CreateNodeRequest) => call<Node>("POST", "/nodes", request),
  updateNode: (nodeId: string, request: UpdateNodeRequest) =>
    call<Node>("PATCH", `/nodes/${nodeId}`, request),
  deleteNode: (nodeId: string) => call<void>("DELETE", `/nodes/${nodeId}`),
  pingNode: (nodeId: string) => call<NodePing>("POST", `/nodes/${nodeId}/ping`),
  /** Sends a Wake-on-LAN packet to a server that has it enabled. */
  wakeNode: (nodeId: string) => call<WolResult>("POST", `/nodes/${nodeId}/wake`),
  /** The code other servers use to add the one this window is connected to. */
  getPairCode: () => call<PairCode>("GET", "/pair"),
  pairNode: (pairing_code: string) => call<Node>("POST", "/nodes/pair", { pairing_code }),
  /** Makes all paired servers know each other. */
  meshBroadcast: () => call<MeshBroadcast>("POST", "/nodes/mesh-broadcast"),
  /** Of the server this window is connected to. */
  updateStatus: (refresh = false) =>
    call<NodeUpdateStatus>("GET", refresh ? "/update/status?refresh=true" : "/update/status"),
  clusterUpdateStatus: (refresh = false) =>
    call<ClusterUpdateStatus>("GET", refresh ? "/update/cluster?refresh=true" : "/update/cluster"),
  /** Refused while an AI works on that server, unless forced. */
  triggerNodeUpdate: (nodeId: string, force = false) =>
    call<{ accepted: boolean; node_id: string; message: string }>(
      "POST",
      `/nodes/${encodeURIComponent(nodeId)}/update`,
      { force },
    ),
  clusterAiUpdateStatus: (refresh = false) =>
    call<ClusterAiUpdateStatus>("GET", refresh ? "/ai-updates/cluster?refresh=true" : "/ai-updates/cluster"),
  triggerAiUpdate: (nodeId: string, provider: string) =>
    call<{ accepted: boolean; node_id: string; provider: string; message: string }>(
      "POST",
      `/nodes/${encodeURIComponent(nodeId)}/ai-updates`,
      { provider },
    ),
  /** Fails while the server is offline. */
  setMainHost: (nodeId: string): Promise<Node> =>
    call<Node>("POST", `/nodes/${encodeURIComponent(nodeId)}/set-main`),
  setPrimaryAi: (nodeId: string, ai_profile_id: string) =>
    call<Node>("PATCH", `/nodes/${nodeId}/primary-ai`, { ai_profile_id }),
  setComputerUse: (nodeId: string, computer_use_enabled: boolean) =>
    call<Node>("PATCH", `/nodes/${nodeId}/computer-use`, { computer_use_enabled }),
  /** Looks for installed AI CLIs on the server; nodes and profiles may change. */
  discover: (nodeId: string) => call<unknown>("POST", `/nodes/${nodeId}/discover`),
  providers: (nodeId: string) =>
    call<ProviderStatus[]>("GET", `/nodes/${nodeId}/settings/providers`),
  saveProvider: (nodeId: string, provider: string, update: ProviderUpdate) =>
    call<unknown>("PUT", providerUrl(nodeId, provider), update),
  testProvider: (nodeId: string, provider: string) =>
    call<ProviderTest>("POST", `${providerUrl(nodeId, provider)}/test`),
  /** The models this AI offers on that server right now. Fails on servers that predate the list. */
  listProviderModels: (nodeId: string, provider: string): Promise<{ models: string[]; source?: string }> =>
    call("GET", `/nodes/${encodeURIComponent(nodeId)}/providers/${encodeURIComponent(provider)}/models`),
  profiles: () => call<AiProfile[]>("GET", "/profiles"),
  getPersona: (profileId: string) =>
    call<ProfilePersona>("GET", `/profiles/${encodeURIComponent(profileId)}/persona`),
  savePersona: (profileId: string, update: Partial<PersonaUpdate>) =>
    call<ProfilePersona | undefined>(
      "PUT",
      `/profiles/${encodeURIComponent(profileId)}/persona`,
      update,
    ),
  sharedMemory: () => call<SharedMemory>("GET", "/shared-memory"),
  saveSharedMemory: (content: string) => call<SharedMemory>("PUT", "/shared-memory", { content }),
  projects: () => call<Project[]>("GET", "/projects"),
  createProject: (request: CreateProjectRequest) => call<Project>("POST", "/projects", request),
  /** Only forgets the project; its files stay on the server. */
  deleteProject: (projectId: string) =>
    call<void>("DELETE", `/projects/${encodeURIComponent(projectId)}`),
  /** Includes the main checkout. */
  /** Puts the repository on another server, unless it is there, and adds it as a project. */
  copyProject: (projectId: string, node_id: string) =>
    call<Project>("POST", `/projects/${encodeURIComponent(projectId)}/copy`, { node_id }),
  worktrees: (projectId: string) => call<Worktree[]>("GET", worktreesUrl(projectId)),
  /** Local branches; one without a worktree is checked out as it is by `createWorktree`. */
  branches: (projectId: string) =>
    call<string[]>("GET", `/projects/${encodeURIComponent(projectId)}/branches`),
  createWorktree: (projectId: string, branch: string, base_branch?: string) =>
    call<Worktree>("POST", worktreesUrl(projectId), { branch, base_branch }),
  mergeWorktree: (projectId: string, worktreeId: string, target_branch?: string) =>
    call<MergeWorktreeResult>(
      "POST",
      `${worktreesUrl(projectId)}/${encodeURIComponent(worktreeId)}/merge`,
      { target_branch },
    ),
  deleteWorktree: (projectId: string, worktreeId: string, deleteBranch = false) =>
    call<void>(
      "DELETE",
      `${worktreesUrl(projectId)}/${encodeURIComponent(worktreeId)}${deleteBranch ? "?delete_branch=1" : ""}`,
    ),
  /** The folders in `path` on that server; its home folder when omitted. */
  browse: (nodeId: string, path?: string) =>
    call<BrowseResponse>(
      "GET",
      `/nodes/${encodeURIComponent(nodeId)}/browse${path ? `?${new URLSearchParams({ path })}` : ""}`,
    ),
  /** Folders on that server that look like projects. */
  discoverProjects: (nodeId: string) =>
    call<DiscoveredProject[]>("GET", `/nodes/${encodeURIComponent(nodeId)}/discover-projects`),
  sessions: (profileId: string, projectId: string | null) => {
    const query = new URLSearchParams({ ai_profile_id: profileId });
    if (projectId) query.set("project_id", projectId);
    return listSessions(`?${query}`);
  },
  /** Every conversation, latest first. */
  allSessions: () => listSessions(""),
  /** Every AI's conversations in a project, latest first. */
  projectSessions: (projectId: string) => listSessions(`?${new URLSearchParams({ project_id: projectId })}`),
  createSession: (ai_profile_id: string, project_id: string | null, worktreeId?: string | null) =>
    call<Session>("POST", "/sessions", {
      ai_profile_id,
      project_id,
      ...(worktreeId && { worktree_id: worktreeId }),
    }).then(remember),
  switchModel: (sessionId: string, change: ModelChange) =>
    call<Session>("PATCH", `/sessions/${sessionId}/model`, change).then(remember),
  /** Stops the reply that is being written. */
  cancelSession: (sessionId: string) =>
    call<unknown>("POST", `/sessions/${sessionId}/cancel`),
  /** Replaces a long history with a summary; reload the messages afterwards. */
  compactSession: (sessionId: string) =>
    call<unknown>("POST", `/sessions/${sessionId}/compact`),
  messages: (sessionId: string) => call<Message[]>("GET", `/sessions/${sessionId}/messages`),
  deleteSession: (sessionId: string) =>
    call<void>("DELETE", `/sessions/${encodeURIComponent(sessionId)}`).then(() => {
      knownSessions.delete(sessionId);
    }),
  deleteMessage: (sessionId: string, messageId: string) =>
    call<void>(
      "DELETE",
      `/sessions/${encodeURIComponent(sessionId)}/messages/${encodeURIComponent(messageId)}`,
    ),
  uploadAttachment: async (file: File) => {
    if (file.size > MAX_ATTACHMENT_BYTES) {
      throw new Error(`'${file.name}' 파일이 너무 큽니다. 100MB 이하의 파일만 첨부할 수 있습니다.`);
    }
    return call<Attachment>("POST", "/attachments", {
      name: file.name,
      mime_type: file.type || "application/octet-stream",
      data_base64: await readBase64(file, file.name),
    });
  },
  /** For `<img src>`, which cannot send a header. Attachments are only known once connected. */
  attachmentUrl: (id: string) =>
    connected
      ? `${connected.url}/api/v1/attachments/${encodeURIComponent(id)}?token=${encodeURIComponent(connected.token)}`
      : "",
  /** For `<img src>` and `<iframe src>`: an image or HTML file on the server's disk. */
  previewUrl: (filePath: string, download = false): string =>
    connected
      ? `${connected.url}/api/v1/preview?path=${encodeURIComponent(filePath)}&token=${encodeURIComponent(connected.token)}${download ? "&download=true" : ""}`
      : "",
  /** Raw download URL for a file in a project (local or remote node). */
  downloadUrl: (project: Project, path: string, worktreeId?: string | null): string => {
    if (!connected) return "";
    const query = new URLSearchParams({
      project_id: project.id,
      path,
      token: connected.token,
    });
    if (worktreeId) query.set("worktree_id", worktreeId);
    return `${connected.url}/api/v1/nodes/${encodeURIComponent(project.node_id)}/files/download?${query}`;
  },
  /** For `new WebSocket`: JPEG frames of the Chromium page of that node (or the server's), as it repaints. */
  browserWsUrl: (nodeId?: string): string =>
    connected
      ? `${connected.url.replace(/^http/, "ws")}${browserPath(nodeId, "/ws", "")}?${new URLSearchParams({ token: connected.token })}`
      : "",
  /** For `new WebSocket`: a shell on that server, in the folder of the project or its worktree if given. */
  terminalWsUrl: (
    nodeId: string,
    opts: { projectId?: string; worktreeId?: string; cols?: number; rows?: number } = {},
  ): string => {
    if (!connected) return "";
    const query = new URLSearchParams({ token: connected.token });
    if (opts.projectId) query.set("project_id", opts.projectId);
    if (opts.worktreeId) query.set("worktree_id", opts.worktreeId);
    if (opts.cols) query.set("cols", String(opts.cols));
    if (opts.rows) query.set("rows", String(opts.rows));
    return `${connected.url.replace(/^http/, "ws")}/ws/nodes/${encodeURIComponent(nodeId)}/terminal?${query}`;
  },
  sendMessage: async (sessionId: string, content: string, attachments: Attachment[] = []) => {
    // Announced locally too: the first delta can be many seconds away.
    emit({ type: "local.turn", data: { session_id: sessionId, active: true } });
    try {
      return await call<PostMessageResponse>("POST", `/sessions/${sessionId}/messages`, {
        content,
        ...(attachments.length > 0 && { attachments }),
      });
    } finally {
      emit({ type: "local.turn", data: { session_id: sessionId, active: false } });
    }
  },
  /** Without a worktree, this and what follows are about the main checkout. */
  tree: (project: Project, path: string, worktreeId?: string | null) =>
    call<{ entries: FileEntry[] }>("GET", fileUrl(project, "files/tree", path, worktreeId)),
  readFile: (project: Project, path: string, worktreeId?: string | null) =>
    call<{ content: string }>("GET", fileUrl(project, "files/content", path, worktreeId)),
  readFileBlob: (
    project: Project,
    path: string,
    mimeType: string,
    worktreeId?: string | null,
    signal?: AbortSignal,
  ): Promise<Blob> => fetchBlob(fileUrl(project, "files/download", path, worktreeId), mimeType, signal),
  writeFile: (project: Project, path: string, content: string, worktreeId?: string | null) =>
    call<unknown>("PUT", fileUrl(project, "files/content", path, worktreeId), { content }),
  /** Like the two below, answers with the path of what it made. */
  mkdir: (project: Project, path: string, worktreeId?: string | null) =>
    call<{ path: string }>("POST", `/nodes/${project.node_id}/files/mkdir`, {
      project_id: project.id,
      ...(worktreeId && { worktree_id: worktreeId }),
      path,
    }),
  /** Both paths are relative to the project, so this can move an entry as well. */
  renameFile: (project: Project, from: string, to: string, worktreeId?: string | null) =>
    call<{ path: string }>("POST", `/nodes/${project.node_id}/files/rename`, {
      project_id: project.id,
      ...(worktreeId && { worktree_id: worktreeId }),
      from,
      to,
    }),
  duplicateFile: (project: Project, path: string, worktreeId?: string | null) =>
    call<{ path: string }>("POST", `/nodes/${project.node_id}/files/duplicate`, {
      project_id: project.id,
      ...(worktreeId && { worktree_id: worktreeId }),
      path,
    }),
  /** A folder goes with everything in it. */
  deleteFile: (project: Project, path: string, worktreeId?: string | null) =>
    call<void>("DELETE", fileUrl(project, "files", path, worktreeId)),
  diff: (project: Project, path: string, worktreeId?: string | null) =>
    call<{ diff: string; truncated: boolean }>("GET", fileUrl(project, "git/diff", path, worktreeId)),
  listCheckpoints: (projectId: string, worktreeId?: string | null) =>
    call<CheckpointInfo[]>("GET", checkpointsUrl(projectId, worktreeId)),
  createCheckpoint: (projectId: string, label?: string, worktreeId?: string | null) =>
    call<CheckpointInfo>("POST", checkpointsUrl(projectId, worktreeId), { label }),
  checkpointDiff: (projectId: string, id: string, worktreeId?: string | null) =>
    call<{ diff: string }>("GET", checkpointsUrl(projectId, worktreeId, `/${encodeURIComponent(id)}/diff`)),
  restoreCheckpoint: (projectId: string, id: string, worktreeId?: string | null) =>
    call<RestoreCheckpointResult>(
      "POST",
      checkpointsUrl(projectId, worktreeId, `/${encodeURIComponent(id)}/restore`),
    ),
  /** Days are cut at midnight of `tzOffsetMinutes` east of UTC, by default the time zone of this device. */
  usageSince: (
    from: Date,
    group_by: "backend" | "model" | "profile" | "day" = "backend",
    tzOffsetMinutes = -new Date().getTimezoneOffset(),
  ) =>
    call<UsageSummary>(
      "GET",
      `/usage/summary?${new URLSearchParams({
        group_by,
        from: from.toISOString(),
        tz_offset_minutes: String(tzOffsetMinutes),
      })}`,
    ),
  /** `refresh` asks the providers again instead of using the server's cache. */
  nodeQuotas: (nodeId: string, refresh = false) =>
    call<NodeQuotasResponse>(
      "GET",
      `/nodes/${encodeURIComponent(nodeId)}/quotas${refresh ? "?refresh=1" : ""}`,
    ),
  transfers: () => call<FileTransfer[]>("GET", "/transfers"),
  createTransfer: (request: CreateTransferRequest) =>
    call<FileTransfer>("POST", "/transfers", request),
  failoverStatus: () => call<FailoverStatus>("GET", "/failover/status"),
  saveFailover: (config: FailoverConfig) => call<unknown>("PUT", "/failover/config", config),
  resyncNow: () => call<{ accepted: number }>("POST", "/failover/resync-now"),
  discordBindings: () => call<DiscordBinding[]>("GET", "/integrations/discord"),
  saveDiscord: (nodeId: string, update: DiscordUpdate) =>
    call<DiscordBinding>("PUT", `/integrations/discord/${encodeURIComponent(nodeId)}`, update),
  testDiscord: (nodeId: string) =>
    call<ProviderTest>("POST", `/integrations/discord/${encodeURIComponent(nodeId)}/test`),
  pushStatus: () => call<PushStatus>("GET", "/push/status"),
  savePushConfig: (json: string) => call<unknown>("POST", "/push/config", { service_account_json: json }),
  deletePushConfig: () => call<unknown>("DELETE", "/push/config"),
  testPush: () => call<PushReport>("POST", "/push/test"),
  telegramBindings: () => call<TelegramBinding[]>("GET", "/integrations/telegram"),
  saveTelegram: (nodeId: string, update: TelegramUpdate) =>
    call<TelegramBinding>("PUT", `/integrations/telegram/${encodeURIComponent(nodeId)}`, update),
  testTelegram: (nodeId: string) =>
    call<IntegrationTestResult>("POST", `/integrations/telegram/${encodeURIComponent(nodeId)}/test`),
  slackBindings: () => call<SlackBinding[]>("GET", "/integrations/slack"),
  saveSlack: (nodeId: string, update: SlackUpdate) =>
    call<SlackBinding>("PUT", `/integrations/slack/${encodeURIComponent(nodeId)}`, update),
  testSlack: (nodeId: string) =>
    call<IntegrationTestResult>("POST", `/integrations/slack/${encodeURIComponent(nodeId)}/test`),
  googleAccount: () => call<GoogleAccount>("GET", "/integrations/google"),
  saveGoogle: (update: { client_id?: string; client_secret?: string }) =>
    call<GoogleAccount>("PUT", "/integrations/google", update),
  connectGoogle: () => call<{ url: string }>("POST", "/integrations/google/connect"),
  finishGoogle: (url: string) => call<GoogleAccount>("POST", "/integrations/google/callback", { url }),
  disconnectGoogle: () => call<GoogleAccount>("DELETE", "/integrations/google"),
  google: (request: GoogleRequest) => call<GoogleReply>("POST", "/google", request),
  googleDriveMediaBlob: (fileId: string, signal?: AbortSignal): Promise<Blob> =>
    fetchBlob(`/google/drive/${encodeURIComponent(fileId)}/media`, undefined, signal),
  googleMailAttachmentBlob: (
    mailId: string,
    attachmentId: string,
    mimeType?: string,
    signal?: AbortSignal,
  ): Promise<Blob> =>
    fetchBlob(
      `/google/mail/${encodeURIComponent(mailId)}/attachments/${encodeURIComponent(attachmentId)}${
        mimeType ? `?mime=${encodeURIComponent(mimeType)}` : ""
      }`,
      mimeType,
      signal,
    ),
  discordVoiceStatus: (nodeId: string) =>
    call<DiscordVoiceStatus>("GET", `${discordVoiceUrl(nodeId)}/status`),
  discordVoiceChannels: (nodeId: string) =>
    call<DiscordVoiceChannelsResponse>("GET", `${discordVoiceUrl(nodeId)}/channels`),
  discordVoiceJoin: (nodeId: string, body: DiscordVoiceJoin) =>
    call<unknown>("POST", `${discordVoiceUrl(nodeId)}/join`, body),
  discordVoiceLeave: (nodeId: string) =>
    call<unknown>("POST", `${discordVoiceUrl(nodeId)}/leave`),
  voiceSettings: () => call<VoiceSettings>("GET", "/voice/settings"),
  /** Omitted fields keep their value. */
  saveVoiceSettings: async (update: VoiceSettingsChange) => {
    const saved = await call<VoiceSettings>("PUT", "/voice/settings", update);
    const { live_character_appearance } = update;
    // Servers do not pass it on, and calls may also run on this machine.
    if (live_character_appearance !== undefined && connected && connected.url !== connected.local_url) {
      await callLocal("PUT", "/voice/settings", { live_character_appearance }).catch(() => {});
    }
    return saved;
  },
  /** A node's own voice settings, through the hub. */
  nodeVoiceSettings: (nodeId: string) =>
    call<VoiceSettings>("GET", `/nodes/${encodeURIComponent(nodeId)}/voice/settings`),
  saveNodeVoiceSettings: (nodeId: string, update: VoiceSettingsChange) =>
    call<Partial<VoiceSettings> | undefined>("PUT", `/nodes/${encodeURIComponent(nodeId)}/voice/settings`, update),
  /** The voices installed on the server or offered by its TTS backends. */
  voiceList: async () => toVoiceList(await call<unknown>("GET", "/voice/voices")),
  /** Korean voices for Gemini Live, listed with the key saved on the server. */
  liveVoices: () => call<import("./types").LiveVoice[]>("GET", "/voice/live-voices"),
  /** Clone a new voice on the custom HTTP TTS server. */
  cloneVoice: (payload: { name: string; audio_base64: string; filename?: string; language?: string }) =>
    call<{ voice: import("./types").VoiceInfo }>("POST", "/voice/clone", payload),
  /** Delete a cloned voice from the custom HTTP TTS server. */
  deleteVoice: (id: string) => call<void>("DELETE", `/voice/voices/${encodeURIComponent(id)}`),
  /** Fetch a voice preview clip blob from the server. */
  voicePreviewUrl: async (id: string): Promise<string> => {
    const { url, token } = await connect();
    const res = await fetch(`${url}/api/v1/voice/voices/${encodeURIComponent(id)}/preview`, {
      headers: { Authorization: `Bearer ${token}` },
    });
    if (!res.ok) throw new Error(`미리 듣기 실패 (HTTP ${res.status})`);
    return URL.createObjectURL(await res.blob());
  },
  testVoice: () => call<VoiceTestResult>("POST", "/voice/test"),
  resolveMusicTrack,
  recommendNextMusicTrack,
  listMusicPlaylists,
  createMusicPlaylist,
  deleteMusicPlaylist,
  addMusicPlaylistTrack,
  deleteMusicPlaylistTrack,
  /** Past live voice calls, the newest first. */
  liveCalls: () => call<LiveCallSummary[]>("GET", "/voice/live/calls"),
  liveCall: (id: string) => call<LiveCallDetail>("GET", `/voice/live/calls/${encodeURIComponent(id)}`),
  deleteLiveCall: (id: string) => call<void>("DELETE", `/voice/live/calls/${encodeURIComponent(id)}`),
  /** Voice notes and files of the live box. */
  liveFiles: () => call<LiveFileItem[]>("GET", "/voice/live/files"),
  liveFile: (id: string) => call<LiveFileDetail>("GET", `/voice/live/files/${encodeURIComponent(id)}`),
  uploadLiveFile: (body: UploadLiveFile) => call<LiveFileItem>("POST", "/voice/live/files", body),
  updateLiveFile: (id: string, content: string) =>
    call<LiveFileDetail>("PUT", `/voice/live/files/${encodeURIComponent(id)}`, { content }),
  deleteLiveFile: (id: string) => call<void>("DELETE", `/voice/live/files/${encodeURIComponent(id)}`),
  dispatchLiveFile: (id: string, body: DispatchLiveFileRequest) =>
    call<DispatchLiveFileResponse>("POST", `/voice/live/files/${encodeURIComponent(id)}/dispatch`, body),
  /** For `<img src>` and downloads, which cannot send a header. */
  liveFileDownloadUrl: (id: string, download = false): string =>
    connected
      ? `${connected.url}/api/v1/voice/live/files/${encodeURIComponent(id)}/download?token=${encodeURIComponent(connected.token)}${download ? "&download=1" : ""}`
      : "",
  /** What this machine has of the hub for live calls. */
  liveSyncStatus: () => callLocal<LiveSyncStatus>("GET", "/voice/live/sync-status"),
  syncLive: () => callLocal<LiveSyncStatus>("POST", "/voice/live/sync"),
  /** The language of the voice settings applies when omitted. */
  transcribeAudio: (audio_base64: string, mime_type: string, language?: string) =>
    call<TranscribeResponse>("POST", "/voice/transcribe", { audio_base64, mime_type, language }),
  speakText: (text: string, voice_id?: string, signal?: AbortSignal) =>
    call<SpeakResponse>("POST", "/voice/speak", { text, voice_id }, signal),
  automations: () => call<Automation[]>("GET", "/automations"),
  createAutomation: (request: CreateAutomationRequest) =>
    call<Automation>("POST", "/automations", request),
  updateAutomation: (id: string, update: Partial<CreateAutomationRequest>) =>
    call<Automation>("PATCH", `/automations/${encodeURIComponent(id)}`, update),
  deleteAutomation: (id: string) =>
    call<void>("DELETE", `/automations/${encodeURIComponent(id)}`),
  runAutomation: (id: string) =>
    call<AutomationRun>("POST", `/automations/${encodeURIComponent(id)}/run`),
  automationRuns: (id: string) =>
    call<AutomationRun[]>("GET", `/automations/${encodeURIComponent(id)}/runs`),
  /** Fails on servers that predate workers, as permissions do below. */
  listWorkers: () => call<WorkerInfo[]>("GET", "/workers"),
  workerActivity: (id: string) =>
    call<WorkerActivity>("GET", `/workers/${encodeURIComponent(id)}/activity`),
  cancelWorker: (id: string) =>
    call<unknown>("POST", `/workers/${encodeURIComponent(id)}/cancel`),
  /** Open requests of every session, with the workspace whose AI waits; fails on older servers. */
  pendingPermissions: () =>
    call<(PermissionRequest & { project_id: string | null; worktree_id: string | null })[]>(
      "GET",
      "/permissions/pending",
    ),
  listSessionPermissions: (sessionId: string) =>
    call<PermissionRequest[]>("GET", `/sessions/${encodeURIComponent(sessionId)}/permissions`),
  /** `retry_prompt` is the message to send again now that the tool is allowed. */
  decidePermission: (id: string, decision: PermissionDecision) =>
    call<Pick<PermissionRequest, "id" | "status" | "tool_name"> & { retry_prompt?: string | null }>(
      "POST",
      `/permissions/${encodeURIComponent(id)}/decide`,
      { decision },
    ),
  /** Where other services send their requests to start a webhook automation. */
  hookUrl: async (id: string) => `${(await connect()).url}/hooks/${encodeURIComponent(id)}`,
};

export interface LiveVoiceContextParams {
  nodeId?: string | null;
  /** The node of the machine this UI runs on, if the server knows it. */
  deviceNodeId?: string | null;
  projectId?: string | null;
  expressions?: string[];
  /** The character the user sees; left out for the orb. */
  avatarKind?: "live2d" | "image";
  /** Stays the same across reconnects, so that the server resumes the call. */
  callId?: string;
  /** Whether this client can run local hands-free Direct Computer Use. */
  directCuSupported?: boolean;
}

/** Where a live call sends what it hears and gets the answers from. */
export async function liveVoiceUrl(
  context?: LiveVoiceContextParams,
  choice: LiveCallServer = "auto",
  spectator = false,
): Promise<string> {
  const inUse = await connect();
  const server = await liveCallConnection(inUse, choice);
  const { url, token } = server;
  if (!sameTarget(server, inUse)) {
    // The ids of the server in use mean nothing to another one.
    const nodes =
      url === server.local_url
        ? []
        : await request<Node[]>(server, "GET", "/nodes", undefined, AbortSignal.timeout(3_000)).catch(() => []);
    const deviceNodeId = findLocalNodeId(server, nodes);
    context = { ...context, nodeId: deviceNodeId, deviceNodeId, projectId: null };
  }
  // `speech`: this client can play what TTS says, not only the model's PCM.
  const query = new URLSearchParams({ token, speech: "1" });
  const directCuSupported = context?.directCuSupported ?? Boolean(context?.deviceNodeId);
  if (directCuSupported) query.set("direct_cu", "1");
  if (spectator && directCuSupported) query.set("spectator", "1");
  if (context?.nodeId) query.set("node_id", context.nodeId);
  if (context?.deviceNodeId) query.set("device_node_id", context.deviceNodeId);
  if (context?.projectId) query.set("project_id", context.projectId);
  if (context?.expressions && context.expressions.length > 0) {
    query.set("expressions", JSON.stringify(context.expressions));
  }
  if (context?.avatarKind) query.set("avatar_kind", context.avatarKind);
  if (context?.callId) query.set("call_id", context.callId);
  return `${url.replace(/^http/, "ws")}/ws/voice/live?${query}`;
}

export type Link = "connecting" | "online" | "offline";

const listeners = new Set<(event: ClientEvent) => void>();

function emit(event: ClientEvent) {
  listeners.forEach((listener) => listener(event));
}

export function onEvent(listener: (event: ClientEvent) => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** A socket can hang while connecting, as after sleep. */
export const CONNECT_TIMEOUT_MS = 6_000;
const FIRST_RETRY_MS = 500;
const WS_PING_MS = 20_000;
const WS_PONG_TIMEOUT_MS = 10_000;

/**
 * Keeps one event stream open, reconnecting with backoff, until the returned
 * function is called. `onSwitch` is called when another server takes over, before
 * the stream to it opens.
 */
export function openEvents(
  onLink: (link: Link, error?: string) => void,
  onSwitch?: () => void,
): () => void {
  let socket: WebSocket | undefined;
  let timer: number | undefined;
  let connectTimer: number | undefined;
  let pingTimer: number | undefined;
  let pongTimer: number | undefined;
  let supportsPong = false;
  let delay = FIRST_RETRY_MS;
  /** Only the newest attempt counts. */
  let attempt = 0;

  const clearHeartbeat = () => {
    clearTimeout(pingTimer);
    clearTimeout(pongTimer);
  };
  const schedulePing = (mine: number, opened: WebSocket) => {
    clearTimeout(pingTimer);
    pingTimer = window.setTimeout(() => {
      if (mine !== attempt || opened.readyState !== WebSocket.OPEN) return;
      try {
        opened.send("ping");
      } catch {
        close();
        retry();
        return;
      }
      if (supportsPong) {
        clearTimeout(pongTimer);
        pongTimer = window.setTimeout(() => {
          if (mine !== attempt) return;
          close();
          retry();
        }, WS_PONG_TIMEOUT_MS);
      }
      schedulePing(mine, opened);
    }, WS_PING_MS);
  };

  const retry = (error?: string) => {
    // Most drops are over by the first retry.
    onLink(delay === FIRST_RETRY_MS ? "connecting" : "offline", error);
    timer = window.setTimeout(open, delay);
    // A Main Host that is back should be noticed before it is given up.
    delay = Math.min(delay * 2, connected?.mode === "remote_hub" ? 2_000 : 10_000);
  };
  const open = async () => {
    const mine = ++attempt;
    supportsPong = false;
    let opened: WebSocket;
    try {
      const { url, token } = await connect();
      if (mine !== attempt) return;
      const query = new URLSearchParams({ token });
      opened = new WebSocket(`${url.replace(/^http/, "ws")}/ws/client?${query}`);
    } catch (error) {
      if (mine === attempt) retry((error as Error).message);
      return;
    }
    socket = opened;
    connectTimer = window.setTimeout(() => {
      if (mine !== attempt || opened.readyState !== WebSocket.CONNECTING) return;
      // Not left to `onclose`, which may be late for a socket that hangs.
      close();
      retry();
    }, CONNECT_TIMEOUT_MS);
    opened.onopen = () => {
      if (mine !== attempt) return;
      clearTimeout(connectTimer);
      delay = FIRST_RETRY_MS;
      onLink("online");
      schedulePing(mine, opened);
    };
    opened.onmessage = (frame) => {
      if (mine !== attempt) return;
      clearTimeout(pongTimer);
      schedulePing(mine, opened);
      if (frame.data === "pong") {
        supportsPong = true;
        return;
      }
      emit(JSON.parse(frame.data) as ClientEvent);
    };
    opened.onclose = () => {
      if (mine !== attempt) return;
      clearTimeout(connectTimer);
      clearHeartbeat();
      retry();
    };
  };
  const close = () => {
    attempt++;
    clearTimeout(timer);
    clearTimeout(connectTimer);
    clearHeartbeat();
    socket?.close();
  };
  const stopWaking = onWake(() => {
    if (socket?.readyState === WebSocket.OPEN) return;
    close();
    delay = FIRST_RETRY_MS;
    void open();
  });
  const stopWatching = onConnectionChange((switched) => {
    if (!switched) return;
    close();
    delay = FIRST_RETRY_MS;
    onSwitch?.();
    onLink("connecting");
    void open();
  });

  onLink("connecting");
  void open();
  return () => {
    stopWatching();
    stopWaking();
    close();
  };
}
