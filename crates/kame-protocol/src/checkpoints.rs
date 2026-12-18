use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CreateCheckpoint {
    /// Defaults to `Checkpoint`.
    pub label: Option<String>,
}

/// The tracked files of a project at some point in time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckpointInfo {
    pub id: String,
    pub project_id: String,
    pub label: String,
    /// The commit that holds the files. The same as `head_sha` if nothing was changed.
    pub git_ref: String,
    pub head_sha: String,
    /// How many files differed from `HEAD`, including untracked ones, which a
    /// checkpoint does not contain.
    pub changed_files: i64,
    pub created_at: String,
}

/// What has changed since a checkpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckpointDiff {
    pub diff: String,
    /// The diff was cut off, as it is too long.
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestoreCheckpointResponse {
    pub restored: bool,
    pub checkpoint_id: String,
    /// Made of the changes there were, if any.
    pub backup_checkpoint_id: Option<String>,
}
