use crate::{Attachment, BackendType, InputModality, NodeMode, Os, ProjectKind, Provider, Role};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub os: Os,
    pub is_main_host: bool,
    pub mode: NodeMode,
    pub accent_color: String,
    pub address: Option<String>,
    pub last_seen_at: Option<String>,
    /// The machine has a desktop session, so Computer Use is possible at all.
    #[serde(default)]
    pub has_gui: bool,
    /// The user opted in to Computer Use. Never true without `has_gui`.
    #[serde(default)]
    pub computer_use_enabled: bool,
    /// The node's main AI, shown as the Sun in the hub.
    #[serde(default)]
    pub primary_ai_profile_id: Option<String>,
    /// A token for the node's own API is saved. The token itself is never sent.
    #[serde(default)]
    pub has_api_token: bool,
    /// The user opted in to turning the machine on with Wake-on-LAN.
    #[serde(default)]
    pub wol_enabled: bool,
    /// `AA:BB:CC:DD:EE:FF`.
    #[serde(default)]
    pub wol_mac: Option<String>,
    /// An IPv4 address with an optional port; `255.255.255.255:9` when missing.
    #[serde(default)]
    pub wol_broadcast: Option<String>,
    /// The node that sends the packet; every one that is online when missing.
    #[serde(default)]
    pub wol_relay_node_id: Option<String>,
}

/// Chooses the main AI of a node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetPrimaryAi {
    pub ai_profile_id: String,
}

/// Not `Debug`, as it carries a secret.
#[derive(Clone, Serialize, Deserialize)]
pub struct CreateNodeRequest {
    /// Derived from `name` when omitted.
    pub id: Option<String>,
    pub name: String,
    pub os: Os,
    /// Where its `kame-core` listens: an HTTP(S) URL, `host:port` or a host name.
    /// May be empty for a node that only sends heartbeats.
    #[serde(default)]
    pub address: String,
    pub accent_color: Option<String>,
    /// Defaults to `false` on Linux and `true` elsewhere.
    pub has_gui: Option<bool>,
    /// The API token of the `kame-core` at `address`.
    pub api_token: Option<String>,
}

/// Fields left out are unchanged; an empty `address`, `api_token` or `wol_*` text clears it.
/// Not `Debug`, as it carries a secret.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct UpdateNodeRequest {
    pub name: Option<String>,
    pub address: Option<String>,
    pub api_token: Option<String>,
    pub accent_color: Option<String>,
    pub has_gui: Option<bool>,
    pub wol_enabled: Option<bool>,
    pub wol_mac: Option<String>,
    pub wol_broadcast: Option<String>,
    pub wol_relay_node_id: Option<String>,
}

/// Asks a server to send a Wake-on-LAN packet from its own network.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WolSendRequest {
    pub mac: String,
    #[serde(default)]
    pub broadcast: Option<String>,
}

/// Whether a packet was sent, which does not tell if the machine woke up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WolResult {
    pub ok: bool,
    /// Ids of the nodes that sent it.
    pub sent_from: Vec<String>,
    /// Ids of the nodes that could not.
    pub failed: Vec<String>,
    pub message: String,
}

/// Outcome of a connection test. An unreachable node is a result, not an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodePingResult {
    pub ok: bool,
    /// The node's mode after the test, e.g. `connected` or `offline`.
    pub status: String,
    pub latency_ms: u64,
    pub message: String,
    /// How many AI profiles were copied from the node; `None` if that failed.
    #[serde(default)]
    pub synced_profiles: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub node_id: String,
    pub name: String,
    pub root_path: String,
    pub kind: ProjectKind,
    pub default_branch: Option<String>,
    /// The AI that new sessions in this project start with.
    #[serde(default)]
    pub default_ai_profile_id: Option<String>,
    pub created_at: String,
    /// The first commit of a git project's history, the same in every clone, so
    /// that copies on other servers are known to be the same project. Missing
    /// until the server that has the files has looked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateProject {
    pub name: String,
    pub root_path: String,
    /// Defaults to the Main Host when omitted.
    pub node_id: Option<String>,
    /// Detected from the presence of `.git` when omitted.
    pub kind: Option<ProjectKind>,
    pub default_branch: Option<String>,
    pub default_ai_profile_id: Option<String>,
    /// Create `root_path` on the node first; only possible in the user's home directory.
    #[serde(default)]
    pub create_dir: bool,
    /// Run `git init` in `root_path` unless it is a repository already.
    #[serde(default)]
    pub init_git: bool,
}

/// Body of `POST /projects/{id}/copy`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CopyProject {
    /// The server that gets the repository.
    pub node_id: String,
    /// The folder there to put it in. Defaults to where projects usually are.
    #[serde(default)]
    pub parent: Option<String>,
}

/// Query of `POST /projects/receive`, whose body is a git bundle.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReceiveProject {
    pub name: String,
    /// See [`Project::repo_id`].
    pub repo_id: String,
    /// Checked out at first.
    pub branch: Option<String>,
    /// The URL of the remote `origin`.
    pub origin: Option<String>,
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Worktree {
    pub id: String,
    pub project_id: String,
    pub branch: String,
    pub path: String,
    pub status: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiProfile {
    pub id: String,
    pub name: String,
    pub color: String,
    pub backend_type: BackendType,
    pub provider: Provider,
    /// Empty means "whatever the backend defaults to" (CLI backends only).
    pub model: String,
    /// The machine it runs on. `None` only in data of earlier versions.
    pub default_node_id: Option<String>,
    pub voice_id: Option<String>,
    pub home_dir: Option<String>,
    /// Overrides the provider's endpoint, e.g. an OpenAI-compatible server.
    pub base_url: Option<String>,
    /// What the AI is responsible for, e.g. "Backend reviewer". Part of its persona.
    #[serde(default)]
    pub role_title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateProfile {
    /// Derived from `name` when omitted.
    pub id: Option<String>,
    pub name: String,
    pub color: Option<String>,
    pub provider: Provider,
    #[serde(default)]
    pub model: String,
    pub default_node_id: Option<String>,
    pub voice_id: Option<String>,
    pub base_url: Option<String>,
}

/// Fields left out are unchanged.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateProfile {
    pub name: Option<String>,
    pub color: Option<String>,
    pub provider: Option<Provider>,
    pub model: Option<String>,
    pub default_node_id: Option<String>,
    pub voice_id: Option<String>,
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub ai_profile_id: String,
    pub node_id: String,
    pub project_id: Option<String>,
    pub worktree_id: Option<String>,
    /// Overrides the profile's model for this session.
    pub model: Option<String>,
    /// Reasoning effort, or `None` for the CLI's own default.
    #[serde(default)]
    pub effort: Option<String>,
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
    /// Whether a reply is in progress.
    #[serde(default)]
    pub busy: bool,
    /// When that reply was started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy_since: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateSession {
    pub ai_profile_id: String,
    pub project_id: Option<String>,
    /// Work there rather than in the project's own checkout.
    #[serde(default)]
    pub worktree_id: Option<String>,
    /// Defaults to the project's node, then the profile's node, then the Main Host.
    pub node_id: Option<String>,
    pub source: Option<String>,
}

/// Switches what answers the next message; the history is kept.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SwitchModel {
    /// Also switches backend and provider. Resets the model and the effort
    /// unless they are given.
    pub ai_profile_id: Option<String>,
    /// An empty string returns to the profile's own model.
    pub model: Option<String>,
    /// `low`, `medium`, `high` or `max`. An empty string returns to the default.
    #[serde(default)]
    pub effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub session_id: String,
    pub role: Role,
    pub content: String,
    pub input_modality: InputModality,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostMessage {
    /// May be empty when there are attachments.
    pub content: String,
    /// Uploaded before. Only their ids count; the server knows the rest.
    #[serde(default)]
    pub attachments: Vec<Attachment>,
}

/// Returned once the assistant turn has finished. Deltas arrive on `/ws/client`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostMessageResponse {
    pub user_message: Message,
    pub assistant_message: Message,
    pub usage: crate::TokenUsageRecord,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Health {
    /// Always `kame-core`, so clients can tell it from other local servers.
    pub service: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}
