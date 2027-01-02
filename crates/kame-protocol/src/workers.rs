use crate::{Message, PermissionRequest};
use serde::{Deserialize, Serialize};

/// Hands a prompt to another AI, which works on it in the background.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SpawnWorkerRequest {
    /// Defaults to the first line of the prompt.
    pub title: Option<String>,
    pub prompt: String,
    /// Id or name of an AI of the node, in any case. Defaults to the node's main AI.
    pub ai_profile_id: Option<String>,
    /// Defaults to the node of the project or of the AI, then to the Main Host.
    pub node_id: Option<String>,
    pub project_id: Option<String>,
    /// Work in a git worktree of this name instead of the project's own checkout.
    /// It is created on first use.
    pub worktree_name: Option<String>,
    /// Where a new `worktree_name` branches off, such as the branch the caller works on.
    /// Defaults to the project's current commit.
    #[serde(default)]
    pub base_branch: Option<String>,
    /// Work in this existing workspace of the project, unless `worktree_name` is given.
    #[serde(default)]
    pub worktree_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The chat to tell when the worker has ended, unless it is busy then.
    #[serde(default)]
    pub notify_session_id: Option<String>,
}

/// A worker has the same id as its card on the task board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerInfo {
    pub id: String,
    pub title: String,
    /// `running`, `done`, `failed` or `canceled`.
    pub status: String,
    pub node_id: String,
    pub ai_profile_id: String,
    pub project_id: Option<String>,
    pub worktree_path: Option<String>,
    /// The chat it works in. Workers from before this was recorded have none.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The chat of the AI that started it, which is told of its end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify_session_id: Option<String>,
    /// The AI's answer, once it is `done`.
    pub output: Option<String>,
    pub error: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

/// What a worker has done so far, for a view of its own.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerActivity {
    pub worker: WorkerInfo,
    /// The latest messages of its chat, oldest first.
    pub messages: Vec<Message>,
    /// The reply it is still writing.
    #[serde(default)]
    pub partial: Option<String>,
    /// Tools it waits to be allowed.
    #[serde(default)]
    pub permissions: Vec<PermissionRequest>,
}
