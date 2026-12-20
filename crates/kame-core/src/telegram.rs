//! Telegram bots: each enabled binding long-polls `getUpdates` and has the AI of
//! its node answer what the bot is sent.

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
use kame_protocol::*;
use reqwest::{redirect::Policy, Client};
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row};
use std::{convert::Infallible, fmt, sync::OnceLock, time::Duration};
use tokio::{
    sync::oneshot,
    time::{interval, sleep},
};

const API: &str = "https://api.telegram.org";
const TIMEOUT: Duration = Duration::from_secs(10);
/// How long Telegram holds a `getUpdates` request open without news.
const POLL_SECONDS: u64 = 25;
const POLL_TIMEOUT: Duration = Duration::from_secs(POLL_SECONDS + 10);
/// Telegram shows the typing indicator for 5 seconds.
const TYPING_INTERVAL: Duration = Duration::from_secs(4);
/// Telegram allows 4096.
const MAX_REPLY_CHARS: usize = 4000;
const SOURCE: &str = "telegram";

/// An error of Telegram or of reaching it. Never contains the token.
#[derive(Debug)]
pub(crate) struct CallError {
    code: u16,
    message: String,
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

pub(crate) struct TelegramAdapter {
    client: Client,
    api: OnceLock<String>,
}

impl TelegramAdapter {
    pub fn new() -> reqwest::Result<Self> {
        // A redirect would hand the token to somebody else.
        let client = Client::builder().redirect(Policy::none()).timeout(TIMEOUT).build()?;
        Ok(Self { client, api: OnceLock::new() })
    }

    pub fn set_api(&self, base_url: &str) {
        let _ = self.api.set(base_url.trim_end_matches('/').to_owned());
    }

    /// Calls a method of the Bot API and returns its `result`.
    async fn call(
        &self,
        token: &str,
        method: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        let url = format!("{}/bot{token}/{method}", self.api.get().map_or(API, String::as_str));
        let reply = self.client.post(url).timeout(timeout).json(body).send().await;
        let reply = reply.map_err(|e| {
            // The URL holds the token.
            let reason = if e.is_timeout() { "no answer in time".into() } else { cause(e) };
            CallError { code: 0, message: format!("cannot reach Telegram: {reason}") }
        })?;
        let status = reply.status().as_u16();
        let mut body: Value = reply.json().await.unwrap_or_default();
        if body["ok"] == true {
            return Ok(body["result"].take());
        }
        let code = body["error_code"].as_u64().map_or(status, |c| c as u16);
        let reason = body["description"].as_str().unwrap_or("no reason given");
        let message = format!("Telegram refused the request ({code}): {}", shorten(reason, 300));
        Err(CallError { code, message })
    }
}

fn cause(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut cause: &dyn std::error::Error = &error;
    while let Some(source) = cause.source() {
        cause = source;
    }
    cause.to_string()
}

// ---- bindings ----

struct Saved {
    node_id: String,
    bot_token: Option<String>,
    chat_id: Option<String>,
    enabled: bool,
    updated_at: String,
}

fn saved(r: SqliteRow) -> sqlx::Result<Saved> {
    Ok(Saved {
        node_id: r.try_get("node_id")?,
        bot_token: r.try_get("bot_token")?,
        chat_id: r.try_get("chat_id")?,
        enabled: r.try_get("enabled")?,
        updated_at: r.try_get("updated_at")?,
    })
}

impl Saved {
    fn public(self) -> TelegramBinding {
        TelegramBinding {
            node_id: self.node_id,
            has_bot_token: self.bot_token.is_some(),
            bot_token: self.bot_token.as_deref().map(mask),
            chat_id: self.chat_id,
            enabled: self.enabled,
            updated_at: self.updated_at,
        }
    }
}

async fn find(store: &Store, node_id: &str) -> Result<Option<Saved>> {
    Ok(sqlx::query("SELECT * FROM telegram_bindings WHERE node_id = ?")
        .bind(node_id)
        .try_map(saved)
        .fetch_optional(&store.db)
        .await?)
}

/// A bot as it is configured. Not `Debug`, as it holds the token.
#[derive(Clone, PartialEq)]
pub(crate) struct Bot {
    node_id: String,
    token: String,
    /// The only chat it answers in; without one, every chat.
    chat_id: Option<String>,
}

async fn bots(store: &Store) -> Result<Vec<(String, Bot)>> {
    let enabled = sqlx::query("SELECT * FROM telegram_bindings WHERE enabled = 1 ORDER BY node_id")
        .try_map(saved)
        .fetch_all(&store.db)
        .await?;
    let bot = |b: Saved| {
        let bot = Bot { node_id: b.node_id.clone(), token: b.bot_token?, chat_id: b.chat_id };
        Some((b.node_id, bot))
    };
    Ok(enabled.into_iter().filter_map(bot).collect())
}

/// A number, as for groups it is negative, or `@name` of a channel.
fn chat_id(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let name = text.strip_prefix('@');
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        || name.is_some_and(|n| {
            !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

async fn update(
    store: &Store,
    node_id: &str,
    change: UpdateTelegramBinding,
) -> Result<TelegramBinding> {
    store.node(node_id).await?;
    let mut new = find(store, node_id).await?.unwrap_or_else(|| Saved {
        node_id: node_id.to_owned(),
        bot_token: None,
        chat_id: None,
        enabled: true,
        updated_at: String::new(),
    });
    new.enabled = change.enabled.unwrap_or(new.enabled);
    new.bot_token = changed_secret(change.bot_token, new.bot_token.take(), "bot_token")?;
    if let Some(given) = change.chat_id {
        let given = trimmed(Some(&given));
        // It becomes part of a request and is compared with what Telegram sends.
        if given.as_deref().is_some_and(|id| !chat_id(id)) {
            return Err(AppError::bad_request("chat_id must be a number or @name"));
        }
        new.chat_id = given;
    }
    if new.enabled && new.bot_token.is_none() {
        return Err(AppError::bad_request("bot_token is required"));
    }
    Ok(sqlx::query(
        "INSERT INTO telegram_bindings (node_id, bot_token, chat_id, enabled, updated_at)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (node_id) DO UPDATE SET bot_token = excluded.bot_token,
            chat_id = excluded.chat_id, enabled = excluded.enabled,
            updated_at = excluded.updated_at
         RETURNING *",
    )
    .bind(&new.node_id)
    .bind(&new.bot_token)
    .bind(&new.chat_id)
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
    let binding = binding.ok_or_else(|| AppError::not_found("Telegram binding", node_id))?;
    let Some(token) = binding.bot_token else {
        let message = "no bot token is saved".into();
        return Ok(IntegrationTestResult { ok: false, message });
    };
    let outcome = async {
        let me = core.telegram.call(&token, "getMe", &json!({}), TIMEOUT).await;
        let who = me.map_err(|e| e.message)?["username"].as_str().unwrap_or("the bot").to_owned();
        let Some(chat) = binding.chat_id else {
            return Ok(format!("verified @{who}; it answers in every chat"));
        };
        let text = format!("{} is connected to Telegram.", node.name);
        let body = json!({"chat_id": chat, "text": text});
        core.telegram.call(&token, "sendMessage", &body, TIMEOUT).await.map_err(|e| e.message)?;
        Ok(format!("test message sent as @{who}"))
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
        .route("/integrations/telegram", get(list_bindings))
        .route("/integrations/telegram/{node_id}", put(put_binding))
        .route("/integrations/telegram/{node_id}/test", post(test_binding))
}

async fn list_bindings(State(core): State<AppState>) -> Result<Json<Vec<TelegramBinding>>> {
    let all = sqlx::query("SELECT * FROM telegram_bindings ORDER BY node_id")
        .try_map(saved)
        .fetch_all(&core.store.db)
        .await?;
    Ok(Json(all.into_iter().map(Saved::public).collect()))
}

async fn put_binding(
    State(core): State<AppState>,
    Path(node_id): Path<String>,
    Json(body): Json<UpdateTelegramBinding>,
) -> Result<Json<TelegramBinding>> {
    let binding = update(&core.store, &node_id, body).await?;
    core.telegram_bots.sync(&core).await;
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
pub(crate) struct TelegramBotManager(Manager<Bot>);

impl TelegramBotManager {
    /// Starts and stops bots until they match the enabled bindings.
    pub async fn sync(&self, core: &AppState) {
        let start = |bot, stopped| run(core.clone(), bot, stopped);
        self.0.sync("Telegram", bots(&core.store), start).await;
    }
}

/// Takes all bots offline when the server ends.
pub(crate) struct StopOnDrop(pub AppState);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.telegram_bots.0.clear();
    }
}

#[derive(Debug, PartialEq)]
struct Question {
    chat_id: String,
    message_id: i64,
    text: String,
}

/// The question in an update, if it is one for the bot.
fn question(update: &Value, own_chat: Option<&str>) -> Option<Question> {
    let message = &update["message"];
    if message["from"]["is_bot"] == true {
        return None;
    }
    let chat_id = message["chat"]["id"].as_i64()?.to_string();
    // A bot bound to a chat does not answer in others. `@name` cannot be told
    // from the number Telegram sends, so it is compared with the chat's username.
    let username = message["chat"]["username"].as_str().map(|u| format!("@{u}"));
    if own_chat.is_some_and(|own| own != chat_id && Some(own) != username.as_deref()) {
        return None;
    }
    let text = message["text"].as_str()?.trim();
    (!text.is_empty()).then(|| Question {
        chat_id,
        message_id: message["message_id"].as_i64().unwrap_or_default(),
        text: text.to_owned(),
    })
}

async fn run(core: AppState, bot: Bot, mut stop: oneshot::Receiver<Infallible>) {
    let mut desk = Desk::new();
    let mut offset: Option<i64> = None;
    let mut wait = FIRST_WAIT;
    loop {
        let body =
            json!({"timeout": POLL_SECONDS, "offset": offset, "allowed_updates": ["message"]});
        let poll = core.telegram.call(&bot.token, "getUpdates", &body, POLL_TIMEOUT);
        let polled = tokio::select! {
            _ = &mut stop => return,
            polled = poll => polled,
        };
        match polled {
            Ok(updates) => {
                wait = FIRST_WAIT;
                for update in updates.as_array().map(Vec::as_slice).unwrap_or_default() {
                    let id = update["update_id"].as_i64();
                    offset = offset.max(id.map(|id| id + 1));
                    if let Some(question) = question(update, bot.chat_id.as_deref()) {
                        let (core, bot) = (core.clone(), bot.clone());
                        desk.take(&question.chat_id.clone(), question, move |question| {
                            let (core, bot) = (core.clone(), bot.clone());
                            async move {
                                if let Err(error) = respond(&core, &bot, question).await {
                                    let node_id = &bot.node_id;
                                    tracing::warn!(node_id, error, "cannot answer on Telegram");
                                }
                            }
                        });
                    }
                }
                continue;
            }
            // Would happen again until the user changes something.
            Err(CallError { code: 401 | 404, .. }) => {
                return tracing::error!(
                    node_id = bot.node_id,
                    "Telegram refuses the bot token; it stays offline until its settings are saved again"
                );
            }
            Err(error) => {
                tracing::warn!(node_id = bot.node_id, %error, "Telegram bot cannot poll");
            }
        }
        tokio::select! {
            _ = &mut stop => return,
            () = sleep(wait) => {}
        }
        wait = (wait * 2).min(MAX_WAIT);
    }
}

async fn respond(core: &AppState, bot: &Bot, question: Question) -> Result<(), String> {
    let chat = &question.chat_id;
    let typing = async || {
        let body = json!({"chat_id": chat, "action": "typing"});
        // Only decoration, so it does not matter whether it works.
        let _ = core.telegram.call(&bot.token, "sendChatAction", &body, TIMEOUT).await;
    };
    typing().await;
    let keep_typing = async {
        let mut tick = interval(TYPING_INTERVAL);
        tick.tick().await;
        loop {
            tick.tick().await;
            typing().await;
        }
    };
    let thread = format!("{SOURCE}:{}:{chat}", bot.node_id);
    let asked = bot_chat::ask(core, SOURCE, &bot.node_id, &thread, question.text.clone());
    let reply = tokio::select! {
        reply = asked => reply,
        () = keep_typing => unreachable!("never ends"),
    };
    let reply = reply.unwrap_or_else(|e| bot_chat::failure(&e));
    for (i, part) in split(&reply, MAX_REPLY_CHARS).into_iter().enumerate() {
        let mut body = json!({"chat_id": chat, "text": part});
        if i == 0 {
            // The question may have been deleted meanwhile.
            body["reply_parameters"] =
                json!({"message_id": question.message_id, "allow_sending_without_reply": true});
        }
        let sent = core.telegram.call(&bot.token, "sendMessage", &body, TIMEOUT).await;
        sent.map_err(|e| shorten(&e.message, MAX_ERROR_CHARS))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(extra: Value) -> Value {
        let mut message = json!({
            "message_id": 7, "text": " hi ", "chat": {"id": -100, "username": "room"},
            "from": {"id": 5, "is_bot": false},
        });
        message.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json!({"update_id": 1, "message": message})
    }

    #[test]
    fn only_text_from_people_in_the_chat_is_taken() {
        let asked = |extra, own| question(&update(extra), own);
        let q = asked(json!({}), None).unwrap();
        assert_eq!(q, Question { chat_id: "-100".into(), message_id: 7, text: "hi".into() });
        assert!(asked(json!({}), Some("-100")).is_some());
        assert!(asked(json!({}), Some("@room")).is_some());
        for (ignored, own) in [
            (json!({}), Some("-1")),
            (json!({"text": "  "}), None),
            (json!({"text": null}), None),
            (json!({"from": {"id": 1, "is_bot": true}}), None),
        ] {
            assert_eq!(asked(ignored.clone(), own), None, "{ignored}");
        }
        assert_eq!(question(&json!({"update_id": 2, "edited_message": {}}), None), None);
    }

    #[test]
    fn chat_ids_are_checked() {
        for good in ["123", "-100123", "@room_1"] {
            assert!(chat_id(good), "{good}");
        }
        for bad in ["", "-", "@", "12a", "@a b", "1/2"] {
            assert!(!chat_id(bad), "{bad}");
        }
    }

    #[test]
    fn replies_fit_telegram() {
        let long = "거북이 ".repeat(3000);
        let parts = split(&long, MAX_REPLY_CHARS);
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|p| p.chars().count() <= MAX_REPLY_CHARS));
    }
}
