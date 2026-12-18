use serde::{Deserialize, Serialize};

/// What every AI on every server is told, as Markdown written by the user.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SharedMemory {
    pub content: String,
    /// Empty if nothing was ever saved. The newest text wins between servers.
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateSharedMemoryRequest {
    pub content: String,
}

/// The memory, and which of the other servers have it now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedMemoryStatus {
    #[serde(flatten)]
    pub memory: SharedMemory,
    /// The largest content that can be saved.
    pub max_bytes: usize,
    pub servers: Vec<SharedMemoryServer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedMemoryServer {
    pub name: String,
    /// Why it does not have the memory yet.
    pub error: Option<String>,
}
