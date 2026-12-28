use crate::{QuotaBucket, Role, TokenUsageRecord};
use serde::{Deserialize, Serialize};

/// How hard a model may think before it answers.
pub const EFFORT_LEVELS: [&str; 4] = ["low", "medium", "high", "max"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

/// A file the user sent along with a message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub size_bytes: u64,
    /// Absolute, on the server that stores the file.
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadAttachment {
    pub name: String,
    pub mime_type: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatRequest {
    pub model: String,
    pub system: Option<String>,
    /// Oldest first; the last entry is the prompt being answered.
    pub messages: Vec<ChatMessage>,
    /// Working directory for CLI backends.
    pub working_dir: Option<String>,
    pub max_output_tokens: Option<u32>,
    /// One of [`EFFORT_LEVELS`]. Only used by CLIs that have such a setting.
    #[serde(default)]
    pub effort: Option<String>,
    /// A session of the CLI itself to go on with. It knows everything but the last
    /// of the messages, which are still given in full. Only used by `claude`.
    #[serde(default)]
    pub cli_session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    Delta {
        text: String,
    },
    /// What a subscription's limits are at, for backends that tell along the way.
    RateLimit {
        buckets: Vec<QuotaBucket>,
    },
    /// Tools an agent CLI was not allowed to use. The turn may have failed for it.
    Denied {
        tools: Vec<String>,
    },
    Done {
        usage: TokenUsageRecord,
        /// What [`ChatRequest::cli_session_id`] continues the conversation.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cli_session_id: Option<String>,
        /// Tokens the model was given at its last step, as far as it is known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context_tokens: Option<i64>,
    },
}

/// A notice to add to a chat, such as that background work has ended.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NotifySessionRequest {
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelResponse {
    /// `false` when there was no reply in progress to stop.
    pub canceled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CompactResponse {
    pub compacted: bool,
    /// Why nothing was compacted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// How many messages the summary replaced.
    #[serde(default)]
    pub removed_messages: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}
