//! Node agent library: identity of this machine and sandboxed project access.
//!
//! In Phase 1 the Main Host embeds it directly. The `/ws/node` transport that
//! exposes the same operations on remote machines is Phase 2.

pub mod computer_use;
mod files;
mod fs;
mod git;
mod machine;
pub mod paths;
mod sandbox;

pub use computer_use::ComputerUseDriver;
pub use fs::MAX_FILE_BYTES;
pub use git::{
    bundle, create_worktree, list_branches, list_worktrees, merge_finished_worktree,
    merge_worktree_branch, origin_url, remove_worktree, repo_id, unbundle, validate_branch_name,
    worktree_paths, FinishedWork, GitCheckpoint, GitWorktree, MAX_DIFF_BYTES,
};
pub use machine::{slugify, Machine};
pub use sandbox::ProjectRoot;

#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    #[error("프로젝트 폴더 밖의 경로는 사용할 수 없습니다: {0}")]
    OutsideProject(String),
    #[error(".git은 변경하거나 삭제할 수 없습니다.")]
    GitInternals,
    #[error("파일이나 폴더를 찾을 수 없습니다: {0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
    #[error("file is too large to open ({size} bytes, limit {limit})")]
    TooLarge { size: u64, limit: u64 },
    #[error("not a UTF-8 text file")]
    NotText,
    /// The state of the repository does not allow it.
    #[error("{0}")]
    Conflict(String),
    #[error("git: {0}")]
    Git(String),
    #[error("node `{0}` has no desktop session, so Computer Use is not available")]
    NoGui(String),
    #[error("Computer Use is disabled on node `{0}`; enable it there first")]
    ComputerUseDisabled(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("computer use: {0}")]
    ComputerUse(String),
    #[error("{0}")]
    PermissionDenied(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = NodeError> = std::result::Result<T, E>;
