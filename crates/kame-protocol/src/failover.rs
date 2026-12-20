use crate::{AiProfile, Message, Node};
use serde::{Deserialize, Serialize};

/// How this instance follows an upstream Main Host. Never contains the token.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailoverConfig {
    /// `None` when this instance is the hub itself.
    pub main_host_url: Option<String>,
    pub has_main_host_token: bool,
    pub heartbeat_interval_secs: u64,
    pub heartbeat_timeout_secs: u64,
    /// Watch the Main Host and work alone while it does not answer.
    pub auto_standalone: bool,
    pub updated_at: String,
}

/// Fields left out are unchanged; an empty `main_host_url` or `main_host_token`
/// clears it. Not `Debug`, as it carries a secret.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct UpdateFailoverConfig {
    pub main_host_url: Option<String>,
    pub main_host_token: Option<String>,
    pub heartbeat_interval_secs: Option<u64>,
    pub heartbeat_timeout_secs: Option<u64>,
    pub auto_standalone: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailoverStatus {
    /// `hub` (no upstream), `connected`, `standalone` or `resyncing`.
    pub state: String,
    pub main_host_url: Option<String>,
    /// When the Main Host last answered, since this server started.
    pub last_contact_at: Option<String>,
    /// Messages the Main Host does not have yet. Always 0 for a hub.
    pub unsynced_messages: i64,
    pub heartbeat_timeout_secs: u64,
    pub auto_standalone: bool,
}

/// Messages a node sends to its Main Host to catch up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResyncBatch {
    /// The node's id for itself.
    pub source_node_id: String,
    /// The node as it describes itself, to register it if it is unknown.
    #[serde(default)]
    pub source_node: Option<Node>,
    pub messages: Vec<ResyncMessage>,
    /// Projects of the node, so that every app connected to the Main Host shows
    /// them, also ones added while it was away. Added there unless known.
    #[serde(default)]
    pub projects: Vec<ResyncProject>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResyncProject {
    pub name: String,
    pub root_path: String,
    pub kind: crate::ProjectKind,
    #[serde(default)]
    pub default_branch: Option<String>,
    /// When the node created it; empty from older nodes.
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResyncMessage {
    #[serde(flatten)]
    pub message: Message,
    /// Needed when the Main Host does not have the session yet.
    #[serde(default)]
    pub session: Option<ResyncSession>,
}

/// What it takes to create the session of a [`ResyncMessage`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResyncSession {
    pub ai_profile: AiProfile,
    pub model: Option<String>,
    pub source: String,
    /// Finds the project on the Main Host, where its id differs.
    pub project_root: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResyncResult {
    /// Messages that were new to the Main Host.
    pub accepted: usize,
    /// Paths of projects of the node that were deleted on the Main Host. The
    /// node removes its copies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_projects: Vec<String>,
}

/// Tells a node that the Main Host deleted some of its projects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeletedProjects {
    pub root_paths: Vec<String>,
}
