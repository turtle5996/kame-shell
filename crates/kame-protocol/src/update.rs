use serde::{Deserialize, Serialize};

/// What a server runs, and whether it can be updated now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeUpdateStatus {
    pub node_id: String,
    pub node_name: String,
    /// This and the next ones are `unknown` if the server did not tell.
    pub version: String,
    pub git_sha: String,
    pub built_at: String,
    pub os: String,
    pub arch: String,
    pub online: bool,
    /// Sessions with a reply in progress.
    pub busy_turns: usize,
    pub running_workers: usize,
    pub update_available: bool,
    /// The build to update to, if there is one.
    pub latest_sha: Option<String>,
    pub updating: bool,
    /// How the last update went, or why the server cannot be asked.
    pub last_message: Option<String>,
    /// The latest release, for a server that updates from releases. It then
    /// tells by itself whether it is outdated.
    #[serde(default)]
    pub release: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClusterUpdateStatus {
    /// Of the server that was asked.
    pub hub_sha: String,
    pub hub_version: String,
    pub nodes: Vec<NodeUpdateStatus>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TriggerUpdateRequest {
    /// Update even while AIs are working.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerUpdateResponse {
    pub accepted: bool,
    pub node_id: String,
    pub message: String,
}

/// Installed and latest version of a single AI CLI on a server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiCliStatus {
    pub provider: crate::Provider,
    pub name: String,
    #[serde(default)]
    pub installed_version: Option<String>,
    #[serde(default)]
    pub latest_version: Option<String>,
    pub update_available: bool,
    #[serde(default)]
    pub update_command: Option<String>,
    #[serde(default)]
    pub updating: bool,
    #[serde(default)]
    pub last_message: Option<String>,
}

/// All AI CLI update statuses reported by one server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeAiUpdateStatus {
    pub node_id: String,
    pub node_name: String,
    pub online: bool,
    #[serde(default)]
    pub checked_at: Option<String>,
    #[serde(default)]
    pub clis: Vec<AiCliStatus>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClusterAiUpdateStatus {
    pub nodes: Vec<NodeAiUpdateStatus>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerAiUpdateRequest {
    pub provider: crate::Provider,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerAiUpdateResponse {
    pub accepted: bool,
    pub node_id: String,
    pub provider: crate::Provider,
    pub message: String,
}
