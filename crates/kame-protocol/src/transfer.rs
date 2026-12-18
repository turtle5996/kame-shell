use crate::TransferStatus;
use serde::{Deserialize, Serialize};

/// Largest file that can be transferred.
pub const MAX_TRANSFER_BYTES: u64 = 64 * 1024 * 1024;

/// A file copied from one node to another, as kept in the history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileTransfer {
    pub id: String,
    pub source_node_id: String,
    pub target_node_id: String,
    pub source_path: String,
    /// Where the file was saved. Until then what was asked for, possibly empty.
    pub target_path: String,
    /// Unknown until the source was read.
    pub size_bytes: Option<u64>,
    pub sha256: Option<String>,
    pub status: TransferStatus,
    /// `chat_command`, `natural_lang`, `ui_drag` or `cli`.
    pub triggered_by: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateTransferRequest {
    /// Defaults to the machine of the server that is asked.
    pub source_node_id: Option<String>,
    pub target_node_id: String,
    /// Absolute inside a project or the inbox of the source, or relative to the
    /// project if it is there, else to the inbox.
    pub source_path: String,
    /// Like `source_path`, on the target. Names a directory when it is one or ends
    /// with `/`. Defaults to the inbox.
    pub target_path: Option<String>,
    /// A project on the source or the target.
    pub project_id: Option<String>,
    /// Defaults to `ui_drag`.
    pub triggered_by: Option<String>,
}

/// Query of `POST /transfers/receive`, whose body is the file itself.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReceiveTransfer {
    pub filename: String,
    pub sha256: String,
    pub target_path: Option<String>,
    /// The receiving server's own id of a project.
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReceivedFile {
    pub saved_path: String,
    pub size_bytes: u64,
    pub sha256: String,
}
