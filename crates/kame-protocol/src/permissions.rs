use serde::{Deserialize, Serialize};

/// A tool that an agent CLI was refused while it worked on `prompt`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRequest {
    pub id: String,
    pub session_id: String,
    pub node_id: String,
    pub ai_profile_id: String,
    pub tool_name: String,
    pub prompt: String,
    /// `pending`, `allowed`, `always_allowed` or `denied`.
    pub status: String,
    pub created_at: String,
    pub decided_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDecision {
    /// Only until the prompt was answered.
    Allow,
    /// For everything the AI does from now on.
    AlwaysAllow,
    Deny,
}

impl PermissionDecision {
    /// The status of a request after this decision.
    pub fn status(self) -> &'static str {
        match self {
            Self::Allow => "allowed",
            Self::AlwaysAllow => "always_allowed",
            Self::Deny => "denied",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DecidePermission {
    pub decision: PermissionDecision,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecidePermissionResponse {
    pub id: String,
    pub status: String,
    pub tool_name: String,
    /// What to send again, now that the tool is allowed.
    pub retry_prompt: Option<String>,
}
