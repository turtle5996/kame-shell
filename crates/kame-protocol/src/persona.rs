use serde::{Deserialize, Serialize};

/// Who an AI is and what it remembers. Empty strings mean "not set".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfilePersona {
    pub ai_profile_id: String,
    pub role_title: String,
    pub role_description: String,
    /// `SOUL.md`: character and rules, written by the user.
    pub soul_md: String,
    /// `MEMORY.md`: long-term memory, which the AI may also write itself.
    pub memory_md: String,
    /// `memory_md` is the memory of the server, as this AI is its main AI. It
    /// stays with the server when another AI becomes the main AI.
    #[serde(default)]
    pub server_memory: bool,
    /// What its agent CLI may do on the server it runs on. `None` follows
    /// `KAME_PERMISSION_MODE` there.
    #[serde(default)]
    pub permission_mode: Option<PermissionMode>,
}

/// Nobody can answer the questions of an agent CLI that runs in the background,
/// so what it may do is settled beforehand.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Only what is allowed in advance; everything else is refused.
    #[default]
    Safe,
    /// Like `Safe`, and files may be changed without asking. Only Claude can tell
    /// edits apart; other CLIs work as with `Safe`.
    AcceptEdits,
    /// Every tool, without asking.
    AutoApprove,
}

impl PermissionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::AcceptEdits => "accept_edits",
            Self::AutoApprove => "auto_approve",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Safe, Self::AcceptEdits, Self::AutoApprove]
            .into_iter()
            .find(|mode| mode.as_str() == text.trim())
    }
}

/// Fields left out are unchanged; an empty string clears one.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdatePersonaRequest {
    pub role_title: Option<String>,
    pub role_description: Option<String>,
    pub soul_md: Option<String>,
    pub memory_md: Option<String>,
    /// `safe` or `auto_approve`.
    #[serde(default)]
    pub permission_mode: Option<String>,
}
