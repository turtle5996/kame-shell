use crate::{AutomationStatus, AutomationTrigger, DiscordMode};
use serde::{Deserialize, Serialize};

/// How a node posts to Discord. Never contains a whole secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscordBinding {
    pub node_id: String,
    pub mode: DiscordMode,
    pub has_webhook: bool,
    /// Masked, for example `https://discord.com/api/webhooks/123/...a1b2`.
    pub webhook_url: Option<String>,
    pub has_bot_token: bool,
    /// Masked, for example `...a1b2`.
    pub bot_token: Option<String>,
    pub channel_id: Option<String>,
    #[serde(default)]
    pub voice_guild_id: Option<String>,
    #[serde(default)]
    pub voice_channel_id: Option<String>,
    #[serde(default)]
    pub voice_auto_follow: bool,
    pub enabled: bool,
    pub updated_at: String,
}

/// Fields left out are unchanged; an empty string clears a field. Not `Debug`,
/// as it carries secrets.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct UpdateDiscordBinding {
    /// Required the first time.
    pub mode: Option<DiscordMode>,
    pub webhook_url: Option<String>,
    pub bot_token: Option<String>,
    pub channel_id: Option<String>,
    #[serde(default)]
    pub voice_guild_id: Option<String>,
    #[serde(default)]
    pub voice_channel_id: Option<String>,
    #[serde(default)]
    pub voice_auto_follow: Option<bool>,
    /// Only a disabled binding may lack what its mode needs.
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscordTestResult {
    pub ok: bool,
    pub message: String,
}

/// A node's Telegram bot. Never contains a whole secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelegramBinding {
    pub node_id: String,
    pub has_bot_token: bool,
    /// Masked, for example `...a1b2`.
    pub bot_token: Option<String>,
    /// Without one, the bot answers in every chat.
    pub chat_id: Option<String>,
    pub enabled: bool,
    pub updated_at: String,
}

/// Fields left out are unchanged; an empty string clears a field. Not `Debug`,
/// as it carries secrets.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct UpdateTelegramBinding {
    pub bot_token: Option<String>,
    pub chat_id: Option<String>,
    pub enabled: Option<bool>,
}

/// A node's Slack app, connected through Socket Mode. Never contains a whole secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlackBinding {
    pub node_id: String,
    pub has_bot_token: bool,
    /// Masked, for example `...a1b2`.
    pub bot_token: Option<String>,
    pub has_app_token: bool,
    /// Masked, for example `...a1b2`.
    pub app_token: Option<String>,
    pub channel_id: Option<String>,
    pub enabled: bool,
    pub updated_at: String,
}

/// Fields left out are unchanged; an empty string clears a field. Not `Debug`,
/// as it carries secrets.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct UpdateSlackBinding {
    pub bot_token: Option<String>,
    pub app_token: Option<String>,
    pub channel_id: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntegrationTestResult {
    pub ok: bool,
    pub message: String,
}

/// A prompt that is sent to an AI on a schedule or on request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Automation {
    pub id: String,
    pub name: String,
    pub node_id: String,
    pub ai_profile_id: String,
    pub enabled: bool,
    pub trigger_type: AutomationTrigger,
    /// For `cron`, five cron fields in the server's time zone, `@daily` and the
    /// like, or an interval such as `@every 30m`. For `once`, an RFC 3339 time,
    /// or one without an offset in the server's time zone.
    pub schedule: Option<String>,
    pub prompt: String,
    /// Posts the outcome with the Discord binding of the node.
    pub notify_discord: bool,
    /// The IANA zone, like `Asia/Seoul`, that cron fields are read in.
    /// Without one, the server's.
    #[serde(default)]
    pub timezone: Option<String>,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAutomation {
    pub name: String,
    /// Defaults to the profile's node, then the server that is asked.
    #[serde(default)]
    pub node_id: Option<String>,
    /// Defaults to the main AI of the node.
    #[serde(default)]
    pub ai_profile_id: Option<String>,
    /// Defaults to `true`.
    pub enabled: Option<bool>,
    pub trigger_type: AutomationTrigger,
    pub schedule: Option<String>,
    pub prompt: String,
    #[serde(default)]
    pub notify_discord: bool,
    /// Defaults to the zone of the server that is asked.
    #[serde(default)]
    pub timezone: Option<String>,
}

/// Fields left out are unchanged.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateAutomation {
    pub name: Option<String>,
    pub node_id: Option<String>,
    pub ai_profile_id: Option<String>,
    pub enabled: Option<bool>,
    pub trigger_type: Option<AutomationTrigger>,
    pub schedule: Option<String>,
    pub prompt: Option<String>,
    pub notify_discord: Option<bool>,
    pub timezone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationRun {
    pub id: String,
    pub automation_id: String,
    pub status: AutomationStatus,
    /// The reply, shortened, or why there is none.
    pub output_summary: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}
