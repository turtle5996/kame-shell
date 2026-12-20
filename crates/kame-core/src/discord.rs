//! Posting to Discord over plain HTTPS: with a channel's webhook or, for a node
//! that is its own bot, with a bot token.

use crate::{
    discord_gateway::Bot,
    error::{AppError, Result},
    settings::{mask, trimmed},
    store::{now, parsed},
    AppState, Core, Store,
};
use async_trait::async_trait;
use axum::{
    extract::{Path, State},
    routing::{get, post, put},
    Json, Router,
};
use kame_protocol::*;
use reqwest::{redirect::Policy, Client, Method, RequestBuilder, Response, StatusCode, Url};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row};
use std::{sync::OnceLock, time::Duration};

const API: &str = "https://discord.com/api/v10";
const TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);
/// How often a request is made that Discord puts off.
const MAX_ATTEMPTS: usize = 5;
/// Discord's own limits are 256 and 4096.
const MAX_TITLE_CHARS: usize = 200;
const MAX_TEXT_CHARS: usize = 4000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct VoiceChannelInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct VoiceGuild {
    pub id: String,
    pub name: String,
    pub channels: Vec<VoiceChannelInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct VoiceChannelsResponse {
    pub guilds: Vec<VoiceGuild>,
}

/// Where a message goes, with the secret that allows it. Not `Debug`.
pub(crate) enum MessageTarget {
    Webhook { url: String },
    Bot { token: String, channel_id: Option<String> },
}

pub(crate) struct OutgoingMessage {
    /// The node that speaks.
    pub sender: String,
    /// HEX, like `#38bdf8`.
    pub accent_color: String,
    pub title: String,
    pub text: String,
}

/// Errors are texts for the user and never contain a secret.
#[async_trait]
pub(crate) trait MessengerAdapter: Send + Sync {
    fn platform(&self) -> &'static str;
    /// Returns a description of who would be speaking.
    async fn verify(&self, target: &MessageTarget) -> Result<String, String>;
    async fn send_message(
        &self,
        target: &MessageTarget,
        message: &OutgoingMessage,
    ) -> Result<(), String>;
}

pub(crate) struct DiscordAdapter {
    client: Client,
    api: OnceLock<String>,
}

impl DiscordAdapter {
    pub fn new() -> reqwest::Result<Self> {
        // A redirect would hand the token to somebody else.
        let client = Client::builder().redirect(Policy::none()).timeout(TIMEOUT).build()?;
        Ok(Self { client, api: OnceLock::new() })
    }

    pub fn set_api(&self, base_url: &str) {
        let _ = self.api.set(base_url.trim_end_matches('/').to_owned());
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.api.get().map_or(API, String::as_str))
    }

    /// Makes a request as the bot, waiting when Discord says it is asked too often.
    pub async fn call(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: &Value,
    ) -> Result<Value, String> {
        let mut attempt = 1;
        loop {
            let request = self.client.request(method.clone(), self.url(path));
            let request = request.header("Authorization", format!("Bot {token}")).json(body);
            let reply = reach(request).await?;
            if reply.status() != StatusCode::TOO_MANY_REQUESTS || attempt == MAX_ATTEMPTS {
                // Some answers have no body.
                return Ok(checked(reply).await?.json().await.unwrap_or_default());
            }
            attempt += 1;
            let limit: Value = reply.json().await.unwrap_or_default();
            let seconds = limit["retry_after"].as_f64().unwrap_or(1.0).clamp(0.1, 60.0);
            tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
        }
    }

    /// Where to connect the bot. The inner `None` means that the token is wrong.
    pub async fn gateway(&self, token: &str) -> Result<Option<Value>, String> {
        let request = self.client.get(self.url("/gateway/bot"));
        let reply = reach(request.header("Authorization", format!("Bot {token}"))).await?;
        if reply.status() == StatusCode::UNAUTHORIZED {
            return Ok(None);
        }
        let reply = checked(reply).await?;
        reply.json().await.map(Some).map_err(|_| "Discord sent an unexpected reply".into())
    }

    /// The voice channel a member of a server is in.
    pub async fn voice_channel(
        &self,
        token: &str,
        guild_id: &str,
        user_id: &str,
    ) -> Result<Option<String>, String> {
        let request =
            self.client.get(self.url(&format!("/guilds/{guild_id}/voice-states/{user_id}")));
        let reply = reach(request.header("Authorization", format!("Bot {token}"))).await?;
        // What Discord says about somebody who is in none.
        if reply.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let state: Value = checked(reply).await?.json().await.unwrap_or_default();
        Ok(state["channel_id"].as_str().map(str::to_owned))
    }

    /// Lists guilds the bot is in along with their voice (type 2) and stage (type 13) channels.
    pub async fn voice_channels(&self, token: &str) -> Result<Vec<VoiceGuild>, String> {
        let req = self
            .client
            .get(self.url("/users/@me/guilds"))
            .header("Authorization", format!("Bot {token}"));
        let guilds_val: Value = execute(req)
            .await?
            .json()
            .await
            .map_err(|_| "Discord sent an unexpected guilds reply".to_owned())?;
        let Some(guild_items) = guilds_val.as_array() else {
            return Err("Discord sent an unexpected guilds reply".into());
        };
        let mut result = Vec::with_capacity(guild_items.len());
        for g in guild_items {
            let (Some(id), Some(name)) = (g["id"].as_str(), g["name"].as_str()) else {
                continue;
            };
            let req = self
                .client
                .get(self.url(&format!("/guilds/{id}/channels")))
                .header("Authorization", format!("Bot {token}"));
            let channels_val: Value = match execute(req).await {
                Ok(resp) => resp.json().await.unwrap_or_default(),
                Err(error) => {
                    tracing::warn!(guild_id = id, error, "failed to list guild channels");
                    continue;
                }
            };
            let mut channels = Vec::new();
            if let Some(items) = channels_val.as_array() {
                for ch in items {
                    if !matches!(ch["type"].as_u64(), Some(2 | 13)) {
                        continue;
                    }
                    if let (Some(ch_id), Some(ch_name)) =
                        (ch["id"].as_str(), ch["name"].as_str())
                    {
                        channels.push(VoiceChannelInfo {
                            id: ch_id.to_owned(),
                            name: ch_name.to_owned(),
                        });
                    }
                }
            }
            result.push(VoiceGuild { id: id.to_owned(), name: name.to_owned(), channels });
        }
        Ok(result)
    }

    /// A file that was posted, if it is not larger than `limit`.
    pub async fn download(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        // The address is public, so the token is not sent.
        let mut reply = execute(self.client.get(url).timeout(DOWNLOAD_TIMEOUT)).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = reply.chunk().await.map_err(root_cause)? {
            if bytes.len() + chunk.len() > limit {
                return Err("the file is too large".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    async fn identity(&self, token: &str) -> Result<String, String> {
        let request = self.client.get(self.url("/users/@me"));
        let reply = execute(request.header("Authorization", format!("Bot {token}"))).await?;
        let user: Value =
            reply.json().await.map_err(|_| "Discord sent an unexpected reply".to_owned())?;
        match user["username"].as_str() {
            Some(name) => Ok(name.to_owned()),
            None => Err("Discord sent an unexpected reply".into()),
        }
    }
}

#[async_trait]
impl MessengerAdapter for DiscordAdapter {
    fn platform(&self) -> &'static str {
        "discord"
    }

    async fn verify(&self, target: &MessageTarget) -> Result<String, String> {
        match target {
            // Has no identity to ask for; only posting shows whether it works.
            MessageTarget::Webhook { .. } => Ok("the webhook".into()),
            MessageTarget::Bot { token, .. } => {
                self.identity(token).await.map(|name| format!("bot {name}"))
            }
        }
    }

    async fn send_message(
        &self,
        target: &MessageTarget,
        message: &OutgoingMessage,
    ) -> Result<(), String> {
        let mut body = payload(message);
        let request = match target {
            MessageTarget::Webhook { url } => {
                if let Some(name) = webhook_name(&message.sender) {
                    body["username"] = name.into();
                }
                self.client.post(url)
            }
            MessageTarget::Bot { channel_id: None, .. } => {
                return Err("no channel is set for the bot".into());
            }
            MessageTarget::Bot { token, channel_id: Some(channel) } => self
                .client
                .post(self.url(&format!("/channels/{channel}/messages")))
                .header("Authorization", format!("Bot {token}")),
        };
        execute(request.json(&body)).await.map(|_| ())
    }
}

async fn execute(request: RequestBuilder) -> Result<Response, String> {
    checked(reach(request).await?).await
}

/// Any answer, including a refusal.
async fn reach(request: RequestBuilder) -> Result<Response, String> {
    request.send().await.map_err(|e| {
        // The URL of a webhook is a secret.
        let reason = if e.is_timeout() { "no answer in time".into() } else { root_cause(e) };
        format!("cannot reach Discord: {reason}")
    })
}

async fn checked(reply: Response) -> Result<Response, String> {
    let status = reply.status();
    if status.is_success() {
        return Ok(reply);
    }
    let body: Value = reply.json().await.unwrap_or_default();
    let reason = body["message"].as_str().unwrap_or("no reason given");
    Err(format!("Discord refused the request ({status}): {}", shorten(reason, 300)))
}

fn root_cause(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut cause: &dyn std::error::Error = &error;
    while let Some(source) = cause.source() {
        cause = source;
    }
    cause.to_string()
}

fn payload(message: &OutgoingMessage) -> Value {
    json!({
        "embeds": [{
            "author": {"name": shorten(&message.sender, MAX_TITLE_CHARS)},
            "title": shorten(&message.title, MAX_TITLE_CHARS),
            "description": shorten(&message.text, MAX_TEXT_CHARS),
            "color": color(&message.accent_color),
        }],
        // What an AI writes must not be able to ping anybody.
        "allowed_mentions": {"parse": []},
    })
}

/// Discord refuses some names. Without one, the webhook uses its own.
fn webhook_name(node: &str) -> Option<String> {
    let name = shorten(node.trim(), 80);
    let lower = name.to_lowercase();
    let refused = ["discord", "clyde", "everyone", "here"];
    let allowed = !name.is_empty()
        && !lower.contains(refused[0])
        && !lower.contains(refused[1])
        && !refused.contains(&lower.as_str());
    allowed.then_some(name)
}

fn color(hex: &str) -> u32 {
    let hex = hex.trim_start_matches('#');
    let full: String =
        if hex.len() == 3 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.into() };
    u32::from_str_radix(&full, 16).unwrap_or(0x34d399) & 0xff_ffff
}

/// At most `max` characters, the last one being `…` when something is missing.
pub(crate) fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    text.chars().take(max - 1).chain(['…']).collect()
}

// ---- bindings ----

struct Saved {
    node_id: String,
    mode: DiscordMode,
    webhook_url: Option<String>,
    bot_token: Option<String>,
    channel_id: Option<String>,
    voice_guild_id: Option<String>,
    voice_channel_id: Option<String>,
    voice_auto_follow: bool,
    enabled: bool,
    updated_at: String,
}

fn saved(r: SqliteRow) -> sqlx::Result<Saved> {
    Ok(Saved {
        node_id: r.try_get("node_id")?,
        mode: parsed(&r, "mode")?,
        webhook_url: r.try_get("webhook_url")?,
        bot_token: r.try_get("bot_token")?,
        channel_id: r.try_get("channel_id")?,
        voice_guild_id: r.try_get("voice_guild_id")?,
        voice_channel_id: r.try_get("voice_channel_id")?,
        voice_auto_follow: r.try_get("voice_auto_follow")?,
        enabled: r.try_get("enabled")?,
        updated_at: r.try_get("updated_at")?,
    })
}

impl Saved {
    /// `None` when it lacks the secret its mode needs.
    fn target(&self) -> Option<MessageTarget> {
        match self.mode {
            DiscordMode::Webhook => {
                self.webhook_url.clone().map(|url| MessageTarget::Webhook { url })
            }
            DiscordMode::BotToken => self
                .bot_token
                .clone()
                .map(|token| MessageTarget::Bot { token, channel_id: self.channel_id.clone() }),
        }
    }

    fn public(self) -> DiscordBinding {
        DiscordBinding {
            node_id: self.node_id,
            mode: self.mode,
            has_webhook: self.webhook_url.is_some(),
            webhook_url: self.webhook_url.as_deref().map(mask_webhook),
            has_bot_token: self.bot_token.is_some(),
            bot_token: self.bot_token.as_deref().map(mask),
            channel_id: self.channel_id,
            voice_guild_id: self.voice_guild_id,
            voice_channel_id: self.voice_channel_id,
            voice_auto_follow: self.voice_auto_follow,
            enabled: self.enabled,
            updated_at: self.updated_at,
        }
    }

    fn into_bot(self) -> Option<Bot> {
        Some(Bot {
            node_id: self.node_id,
            token: self.bot_token?,
            channel_id: self.channel_id,
            voice_guild_id: self.voice_guild_id,
            voice_channel_id: self.voice_channel_id,
            voice_auto_follow: self.voice_auto_follow,
        })
    }
}

/// Only the last part of the path is a secret.
fn mask_webhook(url: &str) -> String {
    match url.rsplit_once('/') {
        Some((start, token)) => format!("{start}/{}", mask(token)),
        None => "...".into(),
    }
}

async fn find(store: &Store, node_id: &str) -> Result<Option<Saved>> {
    Ok(sqlx::query("SELECT * FROM discord_bindings WHERE node_id = ?")
        .bind(node_id)
        .try_map(saved)
        .fetch_optional(&store.db)
        .await?)
}

/// The bots that should be online.
pub(crate) async fn bots(store: &Store) -> Result<Vec<Bot>> {
    let enabled = sqlx::query(
        "SELECT * FROM discord_bindings WHERE enabled = 1 AND mode = 'bot_token' ORDER BY node_id",
    )
    .try_map(saved)
    .fetch_all(&store.db)
    .await?;
    Ok(enabled.into_iter().filter_map(Saved::into_bot).collect())
}

/// The bot with which the node takes part in voice calls. Whether it also posts
/// as that bot or with a webhook does not matter.
pub(crate) async fn voice_bot(store: &Store, node_id: &str) -> Result<Option<Bot>> {
    let binding = find(store, node_id).await?.filter(|b| b.enabled);
    Ok(binding.and_then(Saved::into_bot))
}

/// The node's bot token even if the binding is currently disabled (e.g. for listing voice channels).
pub(crate) async fn voice_bot_any(store: &Store, node_id: &str) -> Result<Option<Bot>> {
    let binding = find(store, node_id).await?;
    Ok(binding.and_then(Saved::into_bot))
}

/// Webhooks of Discord itself. Those of a local stand-in may use plain HTTP.
fn webhook_url(text: &str) -> Result<String> {
    let invalid = || {
        AppError::bad_request(
            "webhook_url must look like https://discord.com/api/webhooks/<id>/<token>",
        )
    };
    let url = Url::parse(text).map_err(|_| invalid())?;
    let host = url.host_str().unwrap_or_default();
    let discord = ["discord.com", "discordapp.com"]
        .iter()
        .any(|d| host == *d || host.strip_suffix(d).is_some_and(|sub| sub.ends_with('.')));
    let local = matches!(host, "localhost" | "127.0.0.1");
    let parts: Vec<&str> = url.path().split('/').collect();
    // `/api` may be followed by a version.
    let at = parts.iter().position(|p| *p == "webhooks");
    let complete = at.is_some_and(|i| {
        parts.len() == i + 3 && parts[i + 1..].iter().all(|part| !part.is_empty())
    });
    let plain = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    let secure = url.scheme() == "https" && discord && url.port().is_none();
    let stand_in = matches!(url.scheme(), "http" | "https") && local;
    if !complete || !plain || !(secure || stand_in) {
        return Err(invalid());
    }
    Ok(url.into())
}

async fn update(
    store: &Store,
    node_id: &str,
    change: UpdateDiscordBinding,
) -> Result<DiscordBinding> {
    store.node(node_id).await?;
    let mut new = match (find(store, node_id).await?, change.mode) {
        (Some(old), mode) => Saved { mode: mode.unwrap_or(old.mode), ..old },
        (None, Some(mode)) => Saved {
            node_id: node_id.to_owned(),
            mode,
            webhook_url: None,
            bot_token: None,
            channel_id: None,
            voice_guild_id: None,
            voice_channel_id: None,
            voice_auto_follow: false,
            enabled: true,
            updated_at: String::new(),
        },
        (None, None) => return Err(AppError::bad_request("mode is required")),
    };
    new.enabled = change.enabled.unwrap_or(new.enabled);
    if let Some(auto_follow) = change.voice_auto_follow {
        new.voice_auto_follow = auto_follow;
    }

    // A form may send back the masked value it was shown, which changes nothing.
    if let Some(given) = change.webhook_url {
        let given = trimmed(Some(&given));
        if given.is_none() || given != new.webhook_url.as_deref().map(mask_webhook) {
            new.webhook_url = given.as_deref().map(webhook_url).transpose()?;
        }
    }
    if let Some(given) = change.bot_token {
        let given = trimmed(Some(&given));
        if given.is_none() || given != new.bot_token.as_deref().map(mask) {
            // Discord's site shows tokens with this prefix in its examples.
            let token = given.map(|t| t.strip_prefix("Bot ").unwrap_or(&t).trim().to_owned());
            // Anything else could not be sent in an HTTP header.
            if token.as_ref().is_some_and(|t| !t.bytes().all(|b| b.is_ascii_graphic())) {
                return Err(AppError::bad_request("bot_token contains invalid characters"));
            }
            new.bot_token = token;
        }
    }
    if let Some(given) = change.channel_id {
        let given = trimmed(Some(&given));
        // It becomes part of a URL.
        if given.as_ref().is_some_and(|id| !id.bytes().all(|b| b.is_ascii_digit())) {
            return Err(AppError::bad_request("channel_id must be a number"));
        }
        new.channel_id = given;
    }
    if let Some(given) = change.voice_guild_id {
        let given = trimmed(Some(&given));
        if given.as_ref().is_some_and(|id| !id.bytes().all(|b| b.is_ascii_digit())) {
            return Err(AppError::bad_request("voice_guild_id must be a number"));
        }
        new.voice_guild_id = given;
    }
    if let Some(given) = change.voice_channel_id {
        let given = trimmed(Some(&given));
        if given.as_ref().is_some_and(|id| !id.bytes().all(|b| b.is_ascii_digit())) {
            return Err(AppError::bad_request("voice_channel_id must be a number"));
        }
        new.voice_channel_id = given;
    }
    if new.enabled {
        let missing = match new.mode {
            DiscordMode::Webhook if new.webhook_url.is_none() => Some("webhook_url"),
            DiscordMode::BotToken if new.bot_token.is_none() => Some("bot_token"),
            DiscordMode::BotToken if new.channel_id.is_none() => Some("channel_id"),
            _ => None,
        };
        if let Some(field) = missing {
            return Err(AppError::bad_request(format!("{field} is required in this mode")));
        }
    }

    Ok(sqlx::query(
        "INSERT INTO discord_bindings
            (node_id, mode, webhook_url, bot_token, channel_id,
             voice_guild_id, voice_channel_id, voice_auto_follow, enabled, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (node_id) DO UPDATE SET mode = excluded.mode,
            webhook_url = excluded.webhook_url, bot_token = excluded.bot_token,
            channel_id = excluded.channel_id,
            voice_guild_id = excluded.voice_guild_id,
            voice_channel_id = excluded.voice_channel_id,
            voice_auto_follow = excluded.voice_auto_follow,
            enabled = excluded.enabled,
            updated_at = excluded.updated_at
         RETURNING *",
    )
    .bind(&new.node_id)
    .bind(new.mode.as_str())
    .bind(&new.webhook_url)
    .bind(&new.bot_token)
    .bind(&new.channel_id)
    .bind(&new.voice_guild_id)
    .bind(&new.voice_channel_id)
    .bind(new.voice_auto_follow)
    .bind(new.enabled)
    .bind(now())
    .try_map(saved)
    .fetch_one(&store.db)
    .await?
    .public())
}

/// Posts as a node, if its binding is enabled. Failures are only logged.
pub(crate) async fn notify(core: &Core, node_id: &str, title: String, text: String) {
    let send = async {
        let binding = find(&core.store, node_id).await.map_err(|e| e.message)?;
        let target = binding.filter(|b| b.enabled).and_then(|b| b.target());
        let target = target.ok_or("the node has no enabled binding")?;
        let node = core.store.node(node_id).await.map_err(|e| e.message)?;
        let message =
            OutgoingMessage { sender: node.name, accent_color: node.accent_color, title, text };
        core.discord.send_message(&target, &message).await
    };
    if let Err(error) = send.await {
        tracing::warn!(platform = core.discord.platform(), node_id, error, "message not sent");
    }
}

async fn test(core: &Core, node_id: &str) -> Result<DiscordTestResult> {
    let node = core.store.node(node_id).await?;
    let binding = find(&core.store, node_id).await?;
    let binding = binding.ok_or_else(|| AppError::not_found("Discord binding", node_id))?;
    let Some(target) = binding.target() else {
        let message = "no webhook URL or bot token is saved".into();
        return Ok(DiscordTestResult { ok: false, message });
    };
    let message = OutgoingMessage {
        text: format!("{} is connected to Discord.", node.name),
        sender: node.name,
        accent_color: node.accent_color,
        title: "kame-shell test message".into(),
    };
    let outcome = async {
        let who = core.discord.verify(&target).await?;
        if matches!(target, MessageTarget::Bot { channel_id: None, .. }) {
            return Ok(format!("verified {who}; set a channel to receive messages"));
        }
        core.discord.send_message(&target, &message).await?;
        Ok(format!("test message sent as {who}"))
    };
    Ok(match outcome.await {
        Ok(message) => DiscordTestResult { ok: true, message },
        Err(message) => DiscordTestResult { ok: false, message },
    })
}

// ---- routes ----

/// Relative to `/api/v1`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/integrations/discord", get(list_bindings))
        .route("/integrations/discord/{node_id}", put(put_binding))
        .route("/integrations/discord/{node_id}/test", post(test_binding))
}

async fn list_bindings(State(core): State<AppState>) -> Result<Json<Vec<DiscordBinding>>> {
    let all = sqlx::query("SELECT * FROM discord_bindings ORDER BY node_id")
        .try_map(saved)
        .fetch_all(&core.store.db)
        .await?;
    Ok(Json(all.into_iter().map(Saved::public).collect()))
}

async fn put_binding(
    State(core): State<AppState>,
    Path(node_id): Path<String>,
    Json(body): Json<UpdateDiscordBinding>,
) -> Result<Json<DiscordBinding>> {
    let binding = update(&core.store, &node_id, body).await?;
    core.discord_gateway.sync(&core).await;
    Ok(Json(binding))
}

async fn test_binding(
    State(core): State<AppState>,
    Path(node_id): Path<String>,
) -> Result<Json<DiscordTestResult>> {
    Ok(Json(test(&core, &node_id).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_discord_webhooks_are_accepted() {
        for good in [
            "https://discord.com/api/webhooks/1/abc",
            "https://canary.discord.com/api/v10/webhooks/1/abc",
            "https://discordapp.com/api/webhooks/1/abc",
            "http://127.0.0.1:9/webhooks/1/abc",
        ] {
            assert_eq!(webhook_url(good).unwrap(), good);
        }
        for bad in [
            "",
            "discord.com/api/webhooks/1/abc",
            "http://discord.com/api/webhooks/1/abc",
            "https://evildiscord.com/api/webhooks/1/abc",
            "https://discord.com.evil.com/api/webhooks/1/abc",
            "https://discord.com@evil.com/api/webhooks/1/abc",
            "https://discord.com/api/webhooks/1",
            "https://discord.com/api/webhooks/1/",
            "https://discord.com/api/webhooks/1/abc?wait=true",
            "file:///api/webhooks/1/abc",
        ] {
            assert!(webhook_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn messages_fit_the_limits() {
        assert_eq!(color("#34d399"), 0x34d399);
        assert_eq!(color("#fff"), 0xffffff);
        assert_eq!(shorten("거북이", 3), "거북이");
        assert_eq!(shorten("거북이들", 3), "거북…");
        assert_eq!(webhook_name("GPU box").unwrap(), "GPU box");
        assert_eq!(webhook_name("My Discord box"), None);
        assert_eq!(webhook_name("where"), Some("where".into()));
    }

    #[test]
    fn webhook_tokens_are_masked() {
        let masked = mask_webhook("https://discord.com/api/webhooks/12/abcdefghijklmnopqrstuvwxyz");
        assert_eq!(masked, "https://discord.com/api/webhooks/12/...wxyz");
    }
}
