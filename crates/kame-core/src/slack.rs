//! Slack apps in Socket Mode: each enabled binding keeps one WebSocket open and
//! has the AI of its node answer what the app is asked.

use crate::{
    bot_chat::{self, changed_secret, Desk, Manager, FIRST_WAIT, MAX_ERROR_CHARS, MAX_WAIT},
    discord::shorten,
    discord_gateway::split,
    error::{AppError, Result},
    settings::{mask, trimmed},
    store::now,
    AppState, Core, Store,
};
use axum::{
    extract::{Path, State},
    routing::{get, post, put},
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use kame_protocol::*;
use reqwest::{redirect::Policy, Client};
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row};
use std::{convert::Infallible, sync::OnceLock, time::Duration};
use tokio::{
    sync::oneshot,
    time::{sleep, timeout, Instant},
};
use tokio_tungstenite::{connect_async, tungstenite::Message as Frame};

const API: &str = "https://slack.com/api";
const TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// A connection that lasted this long was fine, so the next wait starts over.
const STABLE: Duration = Duration::from_secs(60);
/// Slack allows 4000 characters in the text of a message.
const MAX_REPLY_CHARS: usize = 3900;
const SOURCE: &str = "slack";

pub(crate) struct SlackAdapter {
    client: Client,
    api: OnceLock<String>,
}

/// Why a Slack request failed.
pub(crate) enum CallError {
    /// Slack knows the secret as wrong, which stays so until it is changed.
    Refused(String),
    Failed(String),
}

impl CallError {
    fn message(self) -> String {
        match self {
            Self::Refused(message) | Self::Failed(message) => message,
        }
    }
}

impl SlackAdapter {
    pub fn new() -> reqwest::Result<Self> {
        // A redirect would hand the token to somebody else.
        let client = Client::builder().redirect(Policy::none()).timeout(TIMEOUT).build()?;
        Ok(Self { client, api: OnceLock::new() })
    }

    pub fn set_api(&self, base_url: &str) {
        let _ = self.api.set(base_url.trim_end_matches('/').to_owned());
    }

    /// Calls a method of the Web API with a token and returns the whole answer.
    async fn call(&self, token: &str, method: &str, body: &Value) -> Result<Value, CallError> {
        let url = format!("{}/{method}", self.api.get().map_or(API, String::as_str));
        let request = self.client.post(url).bearer_auth(token).json(body);
        let reply = request.send().await.map_err(|e| {
            let e = e.without_url();
            let reason = if e.is_timeout() { "no answer in time".into() } else { e.to_string() };
            CallError::Failed(format!("cannot reach Slack: {reason}"))
        })?;
        let status = reply.status();
        let body: Value = reply.json().await.unwrap_or_default();
        if body["ok"] == true {
            return Ok(body);
        }
        let reason = body["error"].as_str().unwrap_or("no reason given");
        let message = format!("Slack refused the request ({status}): {}", shorten(reason, 300));
        let refused = ["invalid_auth", "not_authed", "account_inactive", "token_revoked"];
        Err(if refused.contains(&reason) {
            CallError::Refused(message)
        } else {
            CallError::Failed(message)
        })
    }

    async fn post_message(
        &self,
        token: &str,
        channel: &str,
        text: &str,
        thread_ts: Option<&str>,
    ) -> Result<(), CallError> {
        let mut body = json!({"channel": channel, "text": text, "unfurl_links": false});
        if let Some(thread) = thread_ts {
            body["thread_ts"] = thread.into();
        }
        self.call(token, "chat.postMessage", &body).await.map(|_| ())
    }
}

// ---- bindings ----

struct Saved {
    node_id: String,
    bot_token: Option<String>,
    app_token: Option<String>,
    channel_id: Option<String>,
    enabled: bool,
    updated_at: String,
}

fn saved(r: SqliteRow) -> sqlx::Result<Saved> {
    Ok(Saved {
        node_id: r.try_get("node_id")?,
        bot_token: r.try_get("bot_token")?,
        app_token: r.try_get("app_token")?,
        channel_id: r.try_get("channel_id")?,
        enabled: r.try_get("enabled")?,
        updated_at: r.try_get("updated_at")?,
    })
}

impl Saved {
    fn public(self) -> SlackBinding {
        SlackBinding {
            node_id: self.node_id,
            has_bot_token: self.bot_token.is_some(),
            bot_token: self.bot_token.as_deref().map(mask),
            has_app_token: self.app_token.is_some(),
            app_token: self.app_token.as_deref().map(mask),
            channel_id: self.channel_id,
            enabled: self.enabled,
            updated_at: self.updated_at,
        }
    }
}

async fn find(store: &Store, node_id: &str) -> Result<Option<Saved>> {
    Ok(sqlx::query("SELECT * FROM slack_bindings WHERE node_id = ?")
        .bind(node_id)
        .try_map(saved)
        .fetch_optional(&store.db)
        .await?)
}

/// A bot as it is configured. Not `Debug`, as it holds the tokens.
#[derive(Clone, PartialEq)]
pub(crate) struct Bot {
    node_id: String,
    bot_token: String,
    app_token: String,
    /// Where it answers everything, not only what mentions it.
    channel_id: Option<String>,
}

async fn bots(store: &Store) -> Result<Vec<(String, Bot)>> {
    let enabled = sqlx::query("SELECT * FROM slack_bindings WHERE enabled = 1 ORDER BY node_id")
        .try_map(saved)
        .fetch_all(&store.db)
        .await?;
    let bot = |b: Saved| {
        let node_id = b.node_id.clone();
        let (bot_token, app_token) = (b.bot_token?, b.app_token?);
        Some((node_id, Bot { node_id: b.node_id, bot_token, app_token, channel_id: b.channel_id }))
    };
    Ok(enabled.into_iter().filter_map(bot).collect())
}

async fn update(store: &Store, node_id: &str, change: UpdateSlackBinding) -> Result<SlackBinding> {
    store.node(node_id).await?;
    let mut new = find(store, node_id).await?.unwrap_or_else(|| Saved {
        node_id: node_id.to_owned(),
        bot_token: None,
        app_token: None,
        channel_id: None,
        enabled: true,
        updated_at: String::new(),
    });
    new.enabled = change.enabled.unwrap_or(new.enabled);
    new.bot_token = changed_secret(change.bot_token, new.bot_token.take(), "bot_token")?;
    new.app_token = changed_secret(change.app_token, new.app_token.take(), "app_token")?;
    if new.app_token.as_ref().is_some_and(|t| !t.starts_with("xapp-")) {
        return Err(AppError::bad_request("app_token must start with xapp-"));
    }
    if let Some(given) = change.channel_id {
        let given = trimmed(Some(&given));
        // It is sent to Slack and compared with what Slack sends.
        let valid = |id: &str| id.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        if given.as_deref().is_some_and(|id| !valid(id)) {
            return Err(AppError::bad_request("channel_id must look like C0123456789"));
        }
        new.channel_id = given;
    }
    if new.enabled {
        let missing = if new.bot_token.is_none() {
            Some("bot_token")
        } else if new.app_token.is_none() {
            Some("app_token")
        } else {
            None
        };
        if let Some(field) = missing {
            return Err(AppError::bad_request(format!("{field} is required")));
        }
    }
    Ok(sqlx::query(
        "INSERT INTO slack_bindings
            (node_id, bot_token, app_token, channel_id, enabled, updated_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (node_id) DO UPDATE SET bot_token = excluded.bot_token,
            app_token = excluded.app_token, channel_id = excluded.channel_id,
            enabled = excluded.enabled, updated_at = excluded.updated_at
         RETURNING *",
    )
    .bind(&new.node_id)
    .bind(&new.bot_token)
    .bind(&new.app_token)
    .bind(&new.channel_id)
    .bind(new.enabled)
    .bind(now())
    .try_map(saved)
    .fetch_one(&store.db)
    .await?
    .public())
}

async fn test(core: &Core, node_id: &str) -> Result<IntegrationTestResult> {
    let node = core.store.node(node_id).await?;
    let binding = find(&core.store, node_id).await?;
    let binding = binding.ok_or_else(|| AppError::not_found("Slack binding", node_id))?;
    let (Some(bot_token), Some(app_token)) = (binding.bot_token, binding.app_token) else {
        let message = "the bot token and the app token must both be saved".into();
        return Ok(IntegrationTestResult { ok: false, message });
    };
    let outcome = async {
        let slack = &core.slack;
        let me = slack.call(&bot_token, "auth.test", &json!({})).await;
        let me = me.map_err(|e| format!("bot token: {}", e.message()))?;
        let who = me["user"].as_str().unwrap_or("the app").to_owned();
        let socket = slack.call(&app_token, "apps.connections.open", &json!({})).await;
        socket.map_err(|e| format!("app token: {}", e.message()))?;
        let Some(channel) = binding.channel_id else {
            return Ok(format!("verified {who}; it answers direct messages and mentions"));
        };
        let text = format!("{} is connected to Slack.", node.name);
        let sent = slack.post_message(&bot_token, &channel, &text, None).await;
        sent.map_err(CallError::message)?;
        Ok(format!("test message sent as {who}"))
    };
    Ok(match outcome.await {
        Ok(message) => IntegrationTestResult { ok: true, message },
        Err(message) => IntegrationTestResult { ok: false, message },
    })
}

// ---- routes ----

/// Relative to `/api/v1`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/integrations/slack", get(list_bindings))
        .route("/integrations/slack/{node_id}", put(put_binding))
        .route("/integrations/slack/{node_id}/test", post(test_binding))
}

async fn list_bindings(State(core): State<AppState>) -> Result<Json<Vec<SlackBinding>>> {
    let all = sqlx::query("SELECT * FROM slack_bindings ORDER BY node_id")
        .try_map(saved)
        .fetch_all(&core.store.db)
        .await?;
    Ok(Json(all.into_iter().map(Saved::public).collect()))
}

async fn put_binding(
    State(core): State<AppState>,
    Path(node_id): Path<String>,
    Json(body): Json<UpdateSlackBinding>,
) -> Result<Json<SlackBinding>> {
    let binding = update(&core.store, &node_id, body).await?;
    core.slack_bots.sync(&core).await;
    Ok(Json(binding))
}

async fn test_binding(
    State(core): State<AppState>,
    Path(node_id): Path<String>,
) -> Result<Json<IntegrationTestResult>> {
    Ok(Json(test(&core, &node_id).await?))
}

// ---- bots ----

/// The bots that are online, by node.
#[derive(Default)]
pub(crate) struct SlackBotManager(Manager<Bot>);

impl SlackBotManager {
    /// Starts and stops bots until they match the enabled bindings.
    pub async fn sync(&self, core: &AppState) {
        let start = |bot, stopped| run(core.clone(), bot, stopped);
        self.0.sync("Slack", bots(&core.store), start).await;
    }
}

/// Takes all bots offline when the server ends.
pub(crate) struct StopOnDrop(pub AppState);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.slack_bots.0.clear();
    }
}

/// Why a connection ended.
enum End {
    /// Worth another try.
    Lost(String),
    /// Would happen again until the user changes something.
    Refused(String),
}

async fn run(core: AppState, bot: Bot, mut stop: oneshot::Receiver<Infallible>) {
    let mut desk = Desk::new();
    let mut wait = FIRST_WAIT;
    loop {
        let started = Instant::now();
        let end = tokio::select! {
            _ = &mut stop => return,
            end = session(&core, &bot, &mut desk) => end,
        };
        match end {
            End::Refused(reason) => {
                return tracing::error!(
                    node_id = bot.node_id,
                    reason,
                    "Slack refuses the app; it stays offline until its settings are saved again"
                );
            }
            End::Lost(reason) => {
                tracing::warn!(node_id = bot.node_id, reason, "Slack bot disconnected");
            }
        }
        if started.elapsed() >= STABLE {
            wait = FIRST_WAIT;
        }
        tokio::select! {
            _ = &mut stop => return,
            () = sleep(wait) => {}
        }
        wait = (wait * 2).min(MAX_WAIT);
    }
}

/// One connection, until it ends.
async fn session(core: &AppState, bot: &Bot, desk: &mut Desk<Question>) -> End {
    let lost = |e: &dyn std::fmt::Display| End::Lost(e.to_string());
    let open = async {
        let me = core.slack.call(&bot.bot_token, "auth.test", &json!({})).await;
        let me = me.map_err(|e| match e {
            CallError::Refused(m) => End::Refused(m),
            CallError::Failed(m) => End::Lost(m),
        })?;
        let socket = core.slack.call(&bot.app_token, "apps.connections.open", &json!({})).await;
        let socket = socket.map_err(|e| match e {
            CallError::Refused(m) => End::Refused(m),
            CallError::Failed(m) => End::Lost(m),
        })?;
        let url = socket["url"].as_str().ok_or_else(|| End::Lost("no socket address".into()))?;
        let (socket, _) = connect_async(url).await.map_err(|e| lost(&e))?;
        Ok((socket, me["user_id"].as_str().unwrap_or_default().to_owned()))
    };
    let opened = timeout(CONNECT_TIMEOUT, open).await;
    let (mut socket, user_id) = match opened {
        Ok(Ok(opened)) => opened,
        Ok(Err(end)) => return end,
        Err(_) => return End::Lost("no answer in time".into()),
    };
    tracing::info!(node_id = bot.node_id, "Slack bot is online");
    loop {
        let frame = match socket.next().await {
            Some(Ok(frame)) => frame,
            Some(Err(error)) => return lost(&error),
            None => return End::Lost("closed".into()),
        };
        if matches!(frame, Frame::Close(_)) {
            return End::Lost("closed".into());
        }
        let Some(envelope) =
            frame.to_text().ok().and_then(|t| serde_json::from_str::<Value>(t).ok())
        else {
            continue;
        };
        // Slack sends it again when it is not acknowledged at once.
        if let Some(id) = envelope["envelope_id"].as_str() {
            if let Err(error) =
                socket.send(Frame::text(json!({"envelope_id": id}).to_string())).await
            {
                return lost(&error);
            }
        }
        match envelope["type"].as_str() {
            Some("disconnect") => return End::Lost("Slack asked to reconnect".into()),
            // A resend of what was already taken.
            Some("events_api") if envelope["retry_attempt"].as_u64().unwrap_or(0) == 0 => {
                let own = bot.channel_id.as_deref();
                if let Some(question) = question(&envelope["payload"]["event"], &user_id, own) {
                    let (core, bot) = (core.clone(), bot.clone());
                    desk.take(&question.channel_id.clone(), question, move |question| {
                        let (core, bot) = (core.clone(), bot.clone());
                        async move {
                            if let Err(error) = respond(&core, &bot, question).await {
                                let node_id = &bot.node_id;
                                tracing::warn!(node_id, error, "cannot answer on Slack");
                            }
                        }
                    });
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, PartialEq)]
struct Question {
    channel_id: String,
    /// Set when it was asked in a thread, which the answer continues.
    thread_ts: Option<String>,
    text: String,
}

/// The question in an event, if it is one for the app.
fn question(event: &Value, bot_user_id: &str, own_channel: Option<&str>) -> Option<Question> {
    // Bots, including this one, and edits, joins and the like.
    if !event["bot_id"].is_null() || event["subtype"].as_str().is_some_and(|s| !s.is_empty()) {
        return None;
    }
    if event["user"].as_str().is_none_or(|user| user == bot_user_id) {
        return None;
    }
    let channel_id = event["channel"].as_str()?;
    let mention = format!("<@{bot_user_id}>");
    let content = event["text"].as_str().unwrap_or_default();
    let mentioned = content.contains(&mention);
    let wanted = match event["type"].as_str()? {
        "app_mention" => true,
        // A message that mentions the app also arrives as `app_mention`.
        "message" if mentioned => false,
        "message" => {
            event["channel_type"] == "im" || own_channel.is_some_and(|own| own == channel_id)
        }
        _ => false,
    };
    let text = content.replace(&mention, "");
    let text = text.trim();
    (wanted && !text.is_empty()).then(|| Question {
        channel_id: channel_id.to_owned(),
        thread_ts: event["thread_ts"].as_str().map(str::to_owned),
        text: text.to_owned(),
    })
}

async fn respond(core: &AppState, bot: &Bot, question: Question) -> Result<(), String> {
    let thread = format!("{SOURCE}:{}:{}", bot.node_id, question.channel_id);
    let reply = bot_chat::ask(core, SOURCE, &bot.node_id, &thread, question.text.clone()).await;
    let reply = reply.unwrap_or_else(|e| bot_chat::failure(&e));
    let thread_ts = question.thread_ts.as_deref();
    for part in split(&reply, MAX_REPLY_CHARS) {
        let sent = core.slack.post_message(&bot.bot_token, &question.channel_id, part, thread_ts);
        sent.await.map_err(|e| shorten(&e.message(), MAX_ERROR_CHARS))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "U900";

    fn event(extra: Value) -> Value {
        let mut event = json!({
            "type": "message", "user": "U5", "channel": "C1", "text": " hi ",
            "channel_type": "channel",
        });
        event.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        event
    }

    #[test]
    fn only_questions_for_the_app_are_taken() {
        let asked = |extra, own| question(&event(extra), ME, own).map(|q| q.text);
        assert_eq!(asked(json!({"channel_type": "im"}), None).unwrap(), "hi");
        assert_eq!(asked(json!({}), Some("C1")).unwrap(), "hi");
        let mention = json!({"type": "app_mention", "text": "<@U900> hi"});
        assert_eq!(asked(mention, None).unwrap(), "hi");
        for (ignored, own) in [
            (json!({}), None),
            (json!({}), Some("C2")),
            (json!({"channel_type": "im", "bot_id": "B1"}), None),
            (json!({"channel_type": "im", "subtype": "message_changed"}), None),
            (json!({"channel_type": "im", "user": ME}), None),
            (json!({"channel_type": "im", "text": "  "}), None),
            // Handled as the `app_mention` that comes with it.
            (json!({"text": "<@U900> hi"}), Some("C1")),
            (json!({"type": "reaction_added", "channel_type": "im"}), None),
        ] {
            assert_eq!(asked(ignored.clone(), own), None, "{ignored}");
        }
        let threaded = json!({"channel_type": "im", "thread_ts": "1.2"});
        let q = question(&event(threaded), ME, None).unwrap();
        assert_eq!(q.thread_ts.as_deref(), Some("1.2"));
    }

    #[test]
    fn replies_fit_slack() {
        let long = "거북이 ".repeat(3000);
        let parts = split(&long, MAX_REPLY_CHARS);
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|p| p.chars().count() <= MAX_REPLY_CHARS));
    }
}
