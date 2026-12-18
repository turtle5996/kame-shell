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
