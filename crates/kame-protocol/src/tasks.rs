use crate::TaskStatus;
use serde::{Deserialize, Serialize};

/// A card on the task board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskItem {
    pub id: String,
    pub title: String,
    /// What the AI is asked to do; may be empty.
    pub prompt: String,
    pub status: TaskStatus,
    pub node_id: String,
    pub ai_profile_id: Option<String>,
    pub project_id: Option<String>,
    pub summary: Option<String>,
    pub created_at: String,
    /// When it last became `running`.
    pub started_at: Option<String>,
    /// When it became `done` or `failed`.
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateTaskRequest {
    pub title: String,
    pub prompt: Option<String>,
    /// Defaults to `todo`.
    pub status: Option<TaskStatus>,
    /// Defaults to the Main Host.
    pub node_id: Option<String>,
    pub ai_profile_id: Option<String>,
    pub project_id: Option<String>,
}

/// Fields that are left out stay as they are. An empty `ai_profile_id` or
/// `summary` clears it, and an empty `node_id` means the Main Host.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateTaskRequest {
    pub title: Option<String>,
    pub prompt: Option<String>,
    pub status: Option<TaskStatus>,
    pub node_id: Option<String>,
    pub ai_profile_id: Option<String>,
    pub summary: Option<String>,
}
