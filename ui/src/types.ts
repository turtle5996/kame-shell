// Mirrors crates/kame-protocol.

export type BackendType = "api" | "cli" | "local";
export type NodeMode = "hub" | "connected" | "standalone" | "offline";

export interface Node {
  id: string;
  name: string;
  os: "macos" | "windows" | "linux";
  is_main_host: boolean;
  mode: NodeMode;
  accent_color: string;
  address?: string | null;
  /** Missing on servers that predate GUI detection; read it through `hasGui`. */
  has_gui?: boolean;
  computer_use_enabled?: boolean;
  /** The AI at the centre of this server's solar system; see systems.ts for the default. */
  primary_ai_profile_id?: string | null;
  /** Whether a token for this server's own kame-core is stored; the token itself is never sent. */
  has_api_token?: boolean;
  /** Wake-on-LAN; missing on older servers. */
  wol_enabled?: boolean;
  wol_mac?: string | null;
  wol_broadcast?: string | null;
  /** The server that sends the packet; all that are online when missing. */
  wol_relay_node_id?: string | null;
}

export interface CreateNodeRequest {
  name: string;
  os: Node["os"];
  address: string;
  accent_color?: string;
  has_gui?: boolean;
  /** Lets the Main Host manage the AIs of the kame-core at `address`. */
  api_token?: string;
}

/** Omitted fields keep their value; an empty text clears it. */
export interface UpdateNodeRequest {
  api_token?: string;
  wol_enabled?: boolean;
  wol_mac?: string;
  wol_broadcast?: string;
  wol_relay_node_id?: string;
}

/** Whether a Wake-on-LAN packet was sent, not whether the server woke up. */
export interface WolResult {
  ok: boolean;
  /** Ids of servers, like `failed`. */
  sent_from: string[];
  failed: string[];
  message: string;
}

/** Lets another kame-core add this server in one step. */
export interface PairCode {
  /** `kame://pair?...`; whoever holds it can connect to the server. */
  pairing_code: string;
  host: string;
  name: string;
  os: string;
}

/** What came of telling every server about all others. */
export interface MeshBroadcast {
  total_peers: number;
  synced_nodes: string[];
  failed_nodes: { node_id: string; error: string }[];
}

export interface NodePing {
  ok: boolean;
  status: string;
  latency_ms: number;
  message: string;
}

export const hasGui = (node: Node) => node.has_gui ?? (node.is_main_host || node.os === "macos");

export const OS_NAMES: Record<Node["os"], string> = {
  macos: "macOS",
  windows: "Windows",
  linux: "Linux",
};

export interface Project {
  id: string;
  node_id: string;
  name: string;
  root_path: string;
  kind: "git" | "folder";
  default_branch: string | null;
  default_ai_profile_id?: string | null;
  /**
   * The first commit of a git project, the same in every clone: copies on other
   * servers with the same one are the same project. Missing until known.
   */
  repo_id?: string | null;
}

/** A checkout of one branch of a git project; the main checkout counts as one too. */
export interface Worktree {
  id: string;
  project_id: string;
  branch: string;
  path: string;
  status: string;
  created_at: string;
}

export interface MergeWorktreeResult {
  merged: boolean;
  branch: string;
  target_branch: string;
  message: string;
}

export interface CreateProjectRequest {
  name: string;
  root_path: string;
  /** Main Host when omitted. */
  node_id?: string;
  /** Detected by the server when omitted. */
  kind?: Project["kind"];
  default_ai_profile_id?: string | null;
  /** Makes the folder at `root_path` first. */
  create_dir?: boolean;
  /** Runs `git init` in it. */
  init_git?: boolean;
}

/** A folder on a server. */
export interface BrowseEntry {
  name: string;
  path: string;
  is_git: boolean;
}

export interface BrowseResponse {
  current_path: string;
  /** Missing at the top of the file system. */
  parent_path?: string | null;
  entries: BrowseEntry[];
}

/** A folder that looks like a project, whether or not it has been added. */
export interface DiscoveredProject {
  name: string;
  path: string;
  is_git: boolean;
}

export interface AiProfile {
  id: string;
  name: string;
  color: string;
  backend_type: BackendType;
  provider: string;
  model: string;
  default_node_id: string | null;
  /** What this AI is for, such as "총괄 지휘"; the rest of its persona is loaded on demand. */
  role_title?: string | null;
}

export interface ProfilePersona {
  ai_profile_id: string;
  role_title: string;
  role_description: string;
  /** Persona and rules of conduct, as Markdown. */
  soul_md: string;
  /** Long-term memory, as Markdown. */
  memory_md: string;
  /** `memory_md` is the server's, as this is its main AI; it stays when another AI becomes the main AI. */
  server_memory?: boolean;
  /** What its CLI may do without asking: "safe", "auto_approve", or "" for the server's own setting. */
  permission_mode?: string;
}

/** What every AI on every server is told. */
export interface SharedMemory {
  content: string;
  /** Empty if nothing was ever saved. */
  updated_at: string;
  max_bytes: number;
  /** The other servers, and why one does not have it yet. */
  servers: { name: string; error?: string | null }[];
}

export type PersonaUpdate = Omit<ProfilePersona, "ai_profile_id" | "server_memory">;

export interface ProviderStatus {
  provider: string;
  backend_type: BackendType;
  configured: boolean;
  has_api_key: boolean;
  api_key_masked?: string | null;
  base_url?: string | null;
  cli_path?: string | null;
  /** CLI found on the server's PATH without any setting. */
  detected_binary?: string | null;
  default_model?: string | null;
}

/** Omitted fields keep their value; an empty string clears one. */
export interface ProviderUpdate {
  api_key?: string;
  clear_api_key?: boolean;
  base_url?: string;
  cli_path?: string;
  default_model?: string;
}

export interface ProviderTest {
  ok: boolean;
  message: string;
  latency_ms?: number;
}

export interface Session {
  id: string;
  ai_profile_id: string;
  node_id: string;
  project_id: string | null;
  /** The branch workspace it works in; none for the main checkout. */
  worktree_id?: string | null;
  model: string | null;
  /** A reply is being written right now; missing on servers that cannot tell. */
  busy?: boolean;
  /** When that reply was asked for. */
  busy_since?: string | null;
  /** Who started it: `ui`, `ask` (the CLI), `voice` (a live call), `discord`, … */
  source?: string;
  created_at?: string;
  updated_at?: string;
}

/** Where the reply of a session stands, whoever asked for it. */
export interface TurnState {
  session_id: string;
  project_id?: string | null;
  worktree_id?: string | null;
  status: "running" | "done" | "error";
  started_at?: string | null;
  error?: string | null;
}

/** A file stored by kame-core; `path` is where it lies on the server. */
export interface Attachment {
  id: string;
  name: string;
  mime_type: string;
  size_bytes: number;
  path: string;
}

export interface Message {
  id: string;
  session_id: string;
  role: "user" | "assistant" | "tool" | "system";
  content: string;
  attachments?: Attachment[];
  created_at?: string;
}

export interface Usage {
  model: string;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  estimated_cost_usd: number;
}

export interface PostMessageResponse {
  user_message: Message;
  assistant_message: Message;
  usage: Usage;
}

export interface UsageTotals extends Omit<Usage, "model"> {
  requests: number;
}

export interface UsageSummary {
  totals: UsageTotals;
  groups: (UsageTotals & { key: string })[];
}

/** A saved state of a git project, files that are not committed included. */
export interface CheckpointInfo {
  id: string;
  project_id: string;
  label: string;
  git_ref: string;
  head_sha: string;
  changed_files: number;
  created_at: string;
}

export interface RestoreCheckpointResult {
  restored: boolean;
  checkpoint_id: string;
  /** The state just before the restore. */
  backup_checkpoint_id?: string | null;
}

export interface QuotaBucket {
  id: string;
  label: string;
  window: string;
  used_percent: number;
  remaining_percent: number;
  reset_at?: string | null;
}

export interface ProviderQuota {
  provider: string;
  name: string;
  plan?: string | null;
  reset_at?: string | null;
  buckets: QuotaBucket[];
  today_cost_usd?: number | null;
  status: "live" | "estimated" | "unavailable";
  error?: string | null;
}

export interface NodeQuotasResponse {
  node_id: string;
  fetched_at: string;
  providers: ProviderQuota[];
}

export interface FileEntry {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
}

/** Both ids are equal when the Main Host does the work itself. */
export interface NodeActivity {
  from_node_id: string;
  to_node_id: string;
  kind: "chat" | "computer_use";
  active: boolean;
}

/** Any one of the ids is enough to find the node on the hub. */
export interface TaskStatus {
  id?: string;
  finished_at?: string | null;
  node_id?: string | null;
  ai_profile_id?: string | null;
  session_id?: string | null;
  status: string;
}

/** The columns of the task board, in order. */
export type TaskColumn = "todo" | "running" | "review" | "done";

export interface TaskItem {
  id: string;
  title: string;
  prompt: string;
  /** A `TaskColumn`, or a state that `columnOf` places in one. */
  status: string;
  node_id: string;
  ai_profile_id: string;
  project_id?: string | null;
  /** What came out of it, once the AI has reported. */
  summary?: string | null;
  created_at?: string;
}

export interface CreateTaskRequest {
  title: string;
  prompt: string;
  node_id: string;
  ai_profile_id: string;
  project_id?: string;
}

/** The headless Chromium that the AIs drive through kame-core. */
export interface BrowserState {
  url: string;
  title: string;
  active: boolean;
  error_count: number;
  /** The page had not finished loading at the last operation. */
  loading?: boolean;
  /** Whether the page is laid out as on a phone. */
  mobile?: boolean;
}

export interface BrowserLog {
  level: "error" | "warning" | "info";
  text: string;
  /** Milliseconds since the epoch, when the server recorded it. */
  time?: number;
  /** Where in the page's code it came from. */
  source?: string;
}

/** CSS pixels to lay the page out at. */
export interface BrowserViewport {
  width: number;
  height: number;
  mobile: boolean;
}

export interface FileTransfer {
  id: string;
  source_node_id: string;
  target_node_id: string;
  source_path: string;
  target_path: string;
  size_bytes?: number | null;
  sha256?: string | null;
  status: "queued" | "transferring" | "completed" | "failed";
  triggered_by?: string | null;
  created_at: string;
}

export interface CreateTransferRequest {
  /** Main Host when omitted. */
  source_node_id?: string;
  target_node_id: string;
  /** Relative to the project's folder when `project_id` is given. */
  source_path: string;
  /** Decided by the server when omitted. */
  target_path?: string;
  project_id?: string;
  triggered_by?: "ui_drag";
}

export interface TransferProgress {
  id: string;
  status: string;
  bytes_sent: number;
  total_bytes: number;
}

/** How the connected kame-core gets along with the Main Host above it. */
export interface FailoverStatus {
  state: "hub" | "connected" | "standalone" | "resyncing";
  main_host_url: string | null;
  last_contact_at: string | null;
  unsynced_messages: number;
  heartbeat_timeout_secs: number;
  auto_standalone: boolean;
}

/** Omitted fields keep their value; null clears one. */
export interface FailoverConfig {
  main_host_url?: string | null;
  main_host_token?: string | null;
  heartbeat_timeout_secs?: number;
  auto_standalone?: boolean;
}

export type DiscordMode = "webhook" | "bot_token";

/** Secrets are only ever received masked. */
export interface DiscordBinding {
  node_id: string;
  mode: DiscordMode;
  has_webhook: boolean;
  has_bot_token: boolean;
  webhook_masked?: string | null;
  bot_token_masked?: string | null;
  channel_id?: string | null;
  voice_guild_id?: string | null;
  voice_channel_id?: string | null;
  voice_auto_follow?: boolean;
  enabled: boolean;
  updated_at: string;
}

/** Omitted fields keep their value. */
export interface DiscordUpdate {
  mode: DiscordMode;
  webhook_url?: string;
  bot_token?: string;
  channel_id?: string;
  voice_guild_id?: string;
  voice_channel_id?: string;
  voice_auto_follow?: boolean;
  enabled?: boolean;
}

/** Secrets are only ever received masked. */
export interface TelegramBinding {
  node_id: string;
  has_bot_token: boolean;
  bot_token?: string | null;
  chat_id?: string | null;
  enabled: boolean;
  updated_at: string;
}

/** Omitted fields keep their value; an empty string clears one. */
export interface TelegramUpdate {
  bot_token?: string;
  chat_id?: string;
  enabled?: boolean;
}

export interface SlackBinding {
  node_id: string;
  has_bot_token: boolean;
  bot_token?: string | null;
  has_app_token: boolean;
  app_token?: string | null;
  channel_id?: string | null;
  enabled: boolean;
  updated_at: string;
}

export interface SlackUpdate {
  bot_token?: string;
  app_token?: string;
  channel_id?: string;
  enabled?: boolean;
}

/** The Google account of the Main Host. */
/** Firebase Cloud Messaging, for notifications on phones. */
export interface PushStatus {
  configured: boolean;
  project_id: string | null;
  device_count: number;
}

export interface PushReport {
  sent: number;
  failed: number;
  errors: string[];
}

export interface GoogleAccount {
  client_id?: string | null;
  has_client_secret: boolean;
  connected: boolean;
  email?: string | null;
  /** What the user consented to. */
  calendar: boolean;
  mail: boolean;
  mail_modify?: boolean;
  mail_delete?: boolean;
  drive: boolean;
  drive_modify?: boolean;
}

/** Those the app itself makes; see `GoogleRequest` in kame-protocol for all. */
export type GoogleRequest =
  | { action: "brief"; days?: number }
  | { action: "events"; from?: string; to?: string; query?: string }
  | {
      action: "create_event";
      title: string;
      start: string;
      end?: string;
      location?: string;
      description?: string;
    }
  | {
      action: "update_event";
      id: string;
      calendar?: string;
      title?: string;
      start?: string;
      end?: string;
      location?: string;
      description?: string;
    }
  | { action: "delete_event"; id: string; calendar?: string }
  | { action: "mail"; query?: string; limit?: number }
  | { action: "read_mail"; id: string }
  | {
      action: "modify_mail";
      id?: string;
      ids?: string[];
      starred?: boolean;
      unread?: boolean;
      archive?: boolean;
      trash?: boolean;
    }
  | { action: "empty_mail_trash" }
  | { action: "drive"; query?: string; limit?: number; folder_id?: string; page_token?: string }
  | { action: "read_file"; id: string }
  | { action: "modify_drive"; ids: string[]; move_to?: string; trash?: boolean }
  | { action: "empty_drive_trash" };

export interface GoogleEvent {
  id: string;
  calendar: string;
  calendar_name: string;
  writable: boolean;
  title: string;
  all_day: boolean;
  /** RFC 3339, or a date when it is `all_day`. */
  start: string;
  /** Like `start`; the last day when it is `all_day`. */
  end: string;
  location?: string | null;
  description?: string | null;
  link?: string | null;
}

export interface GoogleMailAttachment {
  id: string;
  /** Empty when the sender gave none. */
  filename: string;
  mime_type: string;
  size?: number | null;
  content_id?: string | null;
  inline: boolean;
}

export interface GoogleMail {
  id: string;
  from: string;
  subject: string;
  date: string;
  snippet: string;
  unread: boolean;
  starred?: boolean;
  in_inbox?: boolean;
  trashed?: boolean;
  to?: string | null;
  body?: string | null;
  attachments?: string[];
  /** As it was sent, with its inline images in it: to be sanitized. */
  html_body?: string | null;
  attachment_items?: GoogleMailAttachment[];
}

export interface GoogleFile {
  id: string;
  name: string;
  mime_type: string;
  modified_at: string;
  link?: string | null;
  content?: string | null;
  size?: number | null;
  parents?: string[];
}

export interface GoogleReply {
  text: string;
  events: GoogleEvent[];
  mails?: GoogleMail[];
  files?: GoogleFile[];
  next_page_token?: string | null;
}

export interface IntegrationTestResult {
  ok: boolean;
  message: string;
}

export type TriggerType = "cron" | "once" | "webhook";

export interface Automation {
  id: string;
  name: string;
  node_id: string;
  ai_profile_id: string;
  enabled: boolean;
  trigger_type: TriggerType;
  /** A cron expression, or the time of a `once` automation. */
  schedule?: string | null;
  prompt: string;
  notify_discord: boolean;
  /** The IANA zone cron fields are read in; without one, the server's. */
  timezone?: string | null;
  last_run_at?: string | null;
  next_run_at?: string | null;
  created_at: string;
}

export interface CreateAutomationRequest {
  name: string;
  node_id: string;
  ai_profile_id: string;
  trigger_type: TriggerType;
  schedule?: string;
  prompt: string;
  notify_discord?: boolean;
  timezone?: string;
  enabled?: boolean;
}

export interface AutomationRun {
  id: string;
  automation_id: string;
  status: string;
  output_summary?: string | null;
  started_at: string;
  finished_at?: string | null;
}

export type VoiceMode = "off" | "push_to_talk" | "hands_free_vad";

export interface VoiceSettings {
  /** "browser", "local_whisper", "openai_api" or "google_api". */
  stt_backend: string;
  /** "browser", "macos_say", "edge_tts", "local_piper", "openai_api", "custom_http" or "custom_cmd". */
  tts_backend: string;
  voice_mode: VoiceMode;
  auto_speak_reply: boolean;
  /** "ko", "en" or "auto". */
  language: string;
  /** A voice of the TTS backend; its default one when empty. */
  voice_id?: string | null;
  /** 1 is the normal speed. Servers that do not know it leave it out. */
  speech_rate?: number;
  /** For "custom_http". */
  custom_tts_url?: string | null;
  /** For "custom_cmd". */
  custom_tts_cmd?: string | null;
  /** Who answers live calls. Servers that do not know them leave it out. */
  live_backend?: "off" | "gemini_live" | "openai_realtime";
  /** The backend's default one when empty. */
  live_model?: string | null;
  /** Fallback model used automatically when the primary live model hits quota/rate limits. */
  live_fallback_model?: string | null;
  /** Built-in voice name of the live backend; its default one when empty. */
  live_voice?: string | null;
  /** Whose voice Gemini Live calls are heard in. Servers that do not know it leave it out. */
  live_output?: "model" | "tts";
  /** Minutes without talk before a live call is ended; 0 never. Servers that do not know it leave it out. */
  live_idle_minutes?: number;
  /** Whether a key only for Gemini Live calls is saved; the key itself is never sent. */
  live_google_key_set?: boolean;
  /** Whether a key only for OpenAI Realtime calls is saved; the key itself is never sent. */
  live_openai_key_set?: boolean;
  /** Whether a fallback API key for Gemini Live calls is saved; the key itself is never sent. */
  live_google_fallback_key_set?: boolean;
  /** Whether a fallback API key for OpenAI Realtime calls is saved; the key itself is never sent. */
  live_openai_fallback_key_set?: boolean;
  /** On a non-hub node: whether its own live settings replace the hub's. */
  live_override?: boolean;
  /** Default AI profile id/name or provider used for live voice computer-use tasks. */
  live_computer_use_ai?: string | null;
  /** Default model used for live voice computer-use tasks; empty uses the AI's default. */
  live_computer_use_model?: string | null;
  /** Default reasoning effort (`low`, `medium`, `high`, `max`) for computer-use tasks. */
  live_computer_use_effort?: string | null;
  /** Optional character name used for live voice calls. */
  live_character_name?: string | null;
  /** Optional personality / tone instructions for live voice calls. */
  live_character_persona?: string | null;
  /** What the on-screen character looks like. Servers that do not know it leave it out. */
  live_character_appearance?: string | null;
}

/** What a server has of its hub for live calls. */
export interface LiveSyncStatus {
  /** False on the hub itself. */
  follows_hub: boolean;
  /** Whether the latest attempt worked; null before the first one. */
  hub_reachable: boolean | null;
  error: string | null;
  synced_at: string | null;
  /** Whether there are settings to use while the hub is away. */
  cached: boolean;
  settings: Pick<
    VoiceSettings,
    | "live_backend"
    | "live_model"
    | "live_fallback_model"
    | "live_voice"
    | "live_output"
    | "live_idle_minutes"
    | "live_character_name"
    | "live_character_persona"
  > | null;
  calls_synced_at: string | null;
  calls_error: string | null;
}

/** Fields left out are unchanged; an empty key clears it. */
export type VoiceSettingsChange = Partial<VoiceSettings> & {
  live_google_api_key?: string;
  live_openai_api_key?: string;
  live_google_fallback_api_key?: string;
  live_openai_fallback_api_key?: string;
};

/** A Korean or Japanese voice of Gemini's extended library. */
export interface LiveVoice {
  id: string;
  name: string;
  language?: string | null;
  gender?: string | null;
  description?: string | null;
}

export interface VoiceInfo {
  id: string;
  name: string;
  /** Such as "ko-KR" or "ko_KR"; "multi" for any, empty when unknown. */
  language: string;
  /** The TTS backend it belongs to. */
  backend: string;
  /** False while the server lacks the program or API key for it. */
  installed?: boolean;
  /** True for a user-cloned voice that can be deleted. */
  is_cloned?: boolean;
  /** True when the TTS server offers a direct sample preview clip. */
  has_preview?: boolean;
}

export interface VoiceList {
  voices: VoiceInfo[];
  /** Where the server looks for Piper voices. */
  voices_dir: string | null;
}

export interface VoiceTestResult {
  stt_ok: boolean;
  stt_message: string;
  tts_ok: boolean;
  tts_message: string;
}

export interface ResolvedMusicTrack {
  track_id: string;
  title: string;
  channel?: string | null;
  duration_secs?: number | null;
  url?: string | null;
}

export interface MusicPlaylistTrack {
  id: string;
  playlist_id: string;
  title: string;
  channel: string | null;
  query: string;
  duration_secs: number | null;
  position: number;
  created_at: string;
}

export interface MusicPlaylist {
  id: string;
  name: string;
  created_at: string;
  updated_at: string;
  tracks: MusicPlaylistTrack[];
}

/** A recorded live voice call; LiveCallSummary in kame-protocol. */
export interface LiveCallSummary {
  id: string;
  backend: string;
  model: string;
  started_at: string;
  ended_at: string | null;
  end_reason: string | null;
  entry_count: number;
  preview: string | null;
}

export interface LiveCallEntry {
  id: number;
  kind: "transcript" | "tool";
  /** `user` or `assistant` for a transcript; `call` or `result` for a tool. */
  role: string | null;
  tool_name: string | null;
  text: string;
  created_at: string;
}

export interface LiveCallDetail {
  call: LiveCallSummary;
  entries: LiveCallEntry[];
}

/** A voice note or file kept for live calls; LiveFileItem in kame-protocol. */
export interface LiveFileItem {
  id: string;
  name: string;
  title?: string | null;
  kind: "note" | "file" | string;
  source: "dictation" | "ai" | "user" | string;
  mime_type: string;
  size_bytes: number;
  created_at: string;
  updated_at: string;
  project?: string | null;
  node?: string | null;
  preview?: string | null;
}

export interface LiveFileDetail {
  item: LiveFileItem;
  /** Missing for what is not text. */
  text?: string | null;
}

export interface UploadLiveFile {
  name: string;
  mime_type: string;
  data_base64: string;
  title?: string;
}

export interface DispatchLiveFileRequest {
  project_id?: string;
  node_id?: string;
  mode?: "chat" | "worker";
  instruction?: string;
}

export interface DispatchLiveFileResponse {
  mode: string;
  session_id?: string | null;
  worker_id?: string | null;
  message: string;
}

export interface TranscribeResponse {
  text: string;
  backend: string;
}

export interface SpeakResponse {
  mime_type: string;
  audio_base64: string;
  spoken_text: string;
  backend: string;
}

export interface DiscordVoiceStatus {
  connected: boolean;
  guild_id?: string | null;
  channel_id?: string | null;
  bridge_installed: boolean;
  bridge_installing?: boolean;
  install_error?: string | null;
  error?: string | null;
}

export interface DiscordVoiceJoin {
  guild_id?: string;
  channel_id?: string;
  text_channel_id?: string;
}

export interface DiscordVoiceChannel {
  id: string;
  name: string;
}

export interface DiscordVoiceGuild {
  id: string;
  name: string;
  channels: DiscordVoiceChannel[];
}

export interface DiscordVoiceChannelsResponse {
  guilds: DiscordVoiceGuild[];
}

/** A job that an AI does in the background. */
export interface WorkerInfo {
  id: string;
  title: string;
  status: "running" | "done" | "failed" | "canceled" | string;
  node_id: string;
  ai_profile_id: string;
  project_id?: string | null;
  worktree_path?: string | null;
  session_id?: string | null;
  output?: string | null;
  error?: string | null;
  started_at: string;
  finished_at?: string | null;
}

/** Live conversation log and state of a worker, for viewing it in its own tab. */
export interface WorkerActivity {
  worker: WorkerInfo;
  messages: Message[];
  /** Streamed output produced so far while the worker is still running. */
  partial?: string | null;
  permissions?: PermissionRequest[];
}

export type PermissionDecision = "allow" | "always_allow" | "deny";

/** A tool that the AI of a session may not use without being allowed. */
export interface PermissionRequest {
  id: string;
  session_id: string;
  node_id: string;
  ai_profile_id: string;
  tool_name: string;
  prompt: string;
  status: "pending" | "allowed" | "always_allowed" | "denied";
  created_at: string;
  decided_at?: string | null;
}

/** Where a computer task stands; shown on the screen it runs on. */
export interface ComputerStatus {
  task_id?: string | null;
  epoch?: number | null;
  approval_id?: string | null;
  node_id: string;
  state: "running" | "confirming" | "aborted" | "idle";
  status_text: string | null;
  /** Screen points of what is about to be clicked or scrolled. */
  highlight_x: number | null;
  highlight_y: number | null;
  highlight_label: string | null;
  /** What the user is asked to approve while `confirming`. */
  confirm_prompt: string | null;
}

/** The AI's input on a node's screen, in screen points; keys have no position. */
export interface ComputerPointer {
  node_id: string;
  action: "click" | "double_click" | "right_click" | "scroll" | "type" | "hotkey" | "open";
  x: number | null;
  y: number | null;
  text_preview: string | null;
}

export type ClientEvent =
  | { type: "worker.updated"; data: WorkerInfo }
  | { type: "permission.requested"; data: PermissionRequest }
  | {
      type: "permission.decided";
      data: { id: string; session_id: string; tool_name: string; decision: PermissionDecision };
    }
  | { type: "transfer.progress"; data: TransferProgress }
  | { type: "transfer.done"; data: FileTransfer }
  | { type: "transfer.failed"; data: { id: string; error: string } }
  | { type: "automation.triggered"; data: { automation_id: string; run_id: string; status: string } }
  | { type: "browser.updated"; data: BrowserState }
  | { type: "node.activity"; data: NodeActivity }
  | { type: "computer.pointer"; data: ComputerPointer }
  | { type: "computer.status"; data: ComputerStatus }
  | { type: "task.status"; data: TaskStatus }
  /** Sent by this window only, around each message it posts. */
  | { type: "local.turn"; data: { session_id: string; active: boolean } }
  | { type: "node.status"; data: Node }
  | { type: "node.deleted"; data: { node_id: string } }
  | { type: "profiles.updated"; data: { node_id: string } }
  | { type: "projects.updated"; data: Record<string, never> }
  | { type: "worktrees.updated"; data: { project_id: string } }
  | { type: "automations.updated"; data: Record<string, never> }
  | { type: "main_host.changed"; data: { node_id: string } }
  | { type: "message.delta"; data: { session_id: string; message_id: string; text: string } }
  | { type: "message.done"; data: Message }
  | { type: "message.failed"; data: { session_id: string; message_id: string; error: string } }
  | { type: "turn.state"; data: TurnState }
  | { type: "usage.recorded"; data: { session_id: string; usage: Usage } };

export interface DirectCuResult {
  ok: boolean;
  reflex: boolean;
  steered: boolean;
  summary: string;
}

export interface DirectCuNotch {
  focus: boolean;
  label: string;
  tone: "idle" | "listen" | "busy" | "done" | "error";
}
