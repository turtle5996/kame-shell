use serde::{Deserialize, Serialize};

/// Paths are relative to the project root and always use `/`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileTree {
    pub path: String,
    /// Direct children only: directories first, then by name.
    pub entries: Vec<FileEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileContent {
    pub path: String,
    pub content: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteFile {
    pub content: String,
}

/// Creates a folder, with its parents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MakeDirectory {
    pub project_id: String,
    #[serde(default)]
    pub worktree_id: Option<String>,
    pub path: String,
}

/// Renames or moves a file or folder to a path that is free.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenameFile {
    pub project_id: String,
    #[serde(default)]
    pub worktree_id: Option<String>,
    pub from: String,
    pub to: String,
}

/// Copies a file or folder to a free name next to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplicateFile {
    pub project_id: String,
    #[serde(default)]
    pub worktree_id: Option<String>,
    pub path: String,
}

/// Where a file or folder is after a change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangedPath {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GitDiff {
    pub path: String,
    pub diff: String,
    /// The diff was longer than the server is willing to return.
    pub truncated: bool,
}

/// A directory on a node that a project could be made of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrowseEntry {
    pub name: String,
    /// Absolute, in the notation of the node.
    pub path: String,
    pub is_git: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrowseResponse {
    pub current_path: String,
    /// `None` at the root of the filesystem.
    pub parent_path: Option<String>,
    /// Direct subdirectories by name, without hidden ones.
    pub entries: Vec<BrowseEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveredProject {
    pub name: String,
    pub path: String,
    pub is_git: bool,
}
