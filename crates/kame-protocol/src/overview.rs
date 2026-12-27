use serde::{Deserialize, Serialize};

/// What is running and waiting across all servers and projects.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OverviewResponse {
    pub nodes: Vec<OverviewNode>,
    /// Chats with a reply in progress, without those of workers.
    pub active_sessions: Vec<OverviewSession>,
    pub workers: Vec<OverviewWorker>,
    pub tasks: Vec<OverviewTask>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OverviewNode {
    pub id: String,
    pub name: String,
    /// `hub`, `connected`, `standalone` or `offline`.
    pub status: String,
    pub is_main_host: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OverviewSession {
    pub id: String,
    pub node_id: String,
    pub node_name: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub ai_profile_id: String,
    pub ai_name: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Where the chat comes from, such as `ui` or `voice`.
    pub source: String,
    pub started_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OverviewWorker {
    pub id: String,
    pub title: String,
    pub status: String,
    pub node_id: String,
    pub node_name: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub ai_profile_id: String,
    pub ai_name: String,
    pub worktree_path: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
    /// The start of its answer or error.
    pub summary: Option<String>,
}

/// A card on the task board.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OverviewTask {
    pub id: String,
    pub title: String,
    pub status: String,
    pub node_id: String,
    pub node_name: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub ai_profile_id: Option<String>,
    pub ai_name: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub summary: Option<String>,
}
