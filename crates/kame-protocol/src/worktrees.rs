use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CreateWorktree {
    /// Checked out if it exists, else created.
    pub branch: String,
    /// What a new branch starts at. Defaults to the current commit of the project.
    #[serde(default)]
    pub base_branch: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MergeWorktree {
    /// Defaults to the default branch of the project, then to its current one.
    #[serde(default)]
    pub target_branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeWorktreeResult {
    pub merged: bool,
    pub branch: String,
    pub target_branch: String,
    /// For the user.
    pub message: String,
}
