//! Keeps Discord bots online and has the AI of their node answer what they are
//! asked. Each bot is one task with one connection to Discord's Gateway.

use crate::{
    attachments, chat,
    discord::{self, shorten},
    discord_voice::{self, JoinVoice},
    error::{AppError, Result},
    transfer, AppState, Core,
};
use axum::http::StatusCode;
use futures::{SinkExt, StreamExt};
use kame_protocol::{Attachment, Node, Session, TokenUsageRecord};
use reqwest::Method;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
    task::{JoinHandle, JoinSet},
    time::{interval, interval_at, sleep, timeout, Instant, Interval},
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{
        protocol::{frame::coding::CloseCode, CloseFrame},
        Message as Frame,
    },
    MaybeTlsStream, WebSocketStream,
};

/// `GUILDS | GUILD_VOICE_STATES | GUILD_MESSAGES | DIRECT_MESSAGES | MESSAGE_CONTENT`.
/// The last one has to be allowed in Discord's developer portal.
const INTENTS: u64 = 1 | 1 << 7 | 1 << 9 | 1 << 12 | 1 << 15;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const FIRST_WAIT: Duration = Duration::from_secs(2);
const MAX_WAIT: Duration = Duration::from_secs(30);
/// A connection that lasted this long was fine. Starting over after each short
/// one would use up the bot's 1000 logins per day, and Discord revokes the token.
const STABLE: Duration = Duration::from_secs(60);
/// Discord shows the typing indicator for 10 seconds.
const TYPING_INTERVAL: Duration = Duration::from_secs(8);
/// Discord allows 2000.
const MAX_REPLY_CHARS: usize = 1950;
const MAX_ERROR_CHARS: usize = 300;
/// Unanswered messages per channel; more than that are ignored.
const MAX_QUEUE: usize = 16;
const QUEUE_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// What Discord sets for messages recorded in its apps: `IS_VOICE_MESSAGE`.
const VOICE_MESSAGE: u64 = 1 << 13;
/// Tells the AI, and whoever reads the chat, why the text may have odd words.
const VOICE_PREFIX: &str = "[음성 메시지]";
const SESSION_SOURCE: &str = "discord";

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// A bot as it is configured. Not `Debug`, as it holds the token.
#[derive(Clone, PartialEq)]
pub(crate) struct Bot {
    pub node_id: String,
    pub token: String,
    /// Where it answers everything, not only what mentions it.
    pub channel_id: Option<String>,
    /// Default voice server & channel, and whether to auto-follow humans into it.
    pub voice_guild_id: Option<String>,
    pub voice_channel_id: Option<String>,
    pub voice_auto_follow: bool,
}

struct Running {
    bot: Bot,
    /// Dropping it ends the task.
    _stop: oneshot::Sender<Infallible>,
    task: JoinHandle<()>,
}

/// The bots that are online, by node.
#[derive(Default)]
pub(crate) struct DiscordGatewayManager {
    running: Mutex<HashMap<String, Running>>,
    /// Keeps an older state of the database from being applied after a newer one.
    syncing: tokio::sync::Mutex<()>,
}

impl DiscordGatewayManager {
    /// Starts and stops bots until they match the enabled bindings. Those that
    /// did not change stay connected.
    pub async fn sync(&self, core: &AppState) {
        let _one_at_a_time = self.syncing.lock().await;
        core.discord_voice.sync(core).await;
        let wanted = match discord::bots(&core.store).await {
            Ok(bots) => bots,
            Err(error) => return tracing::warn!(%error, "cannot load the Discord bots"),
        };
        if !wanted.is_empty() {
            discord_voice::maybe_install_in_background(core);
        }
        let mut running = self.running.lock().unwrap();
        running.retain(|_, r| !r.task.is_finished() && wanted.contains(&r.bot));
        for bot in wanted {
            running.entry(bot.node_id.clone()).or_insert_with(|| {
                let (stop, stopped) = oneshot::channel();
                let task = tokio::spawn(run(core.clone(), bot.clone(), stopped));
                Running { bot, _stop: stop, task }
            });
        }
    }
}

/// Takes all bots offline when the server ends.
pub(crate) struct StopOnDrop(pub AppState);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.discord_gateway.running.lock().unwrap().clear();
        self.0.discord_voice.clear();
    }
}

// ---- connection ----

/// Why a connection ended.
enum End {
    Stopped,
    /// Worth another try.
    Lost(String),
    /// Would happen again until the user changes something.
    Refused(String),
}

impl End {
    fn lost(error: impl std::fmt::Display) -> Self {
        Self::Lost(error.to_string())
    }
}

async fn run(core: AppState, bot: Bot, mut stop: oneshot::Receiver<Infallible>) {
    let node_id = bot.node_id.clone();
    // Outlives connections, so that an answer in progress is still posted.
    let mut desk = Desk::new(core.clone(), bot.clone());
    let mut wait = FIRST_WAIT;
    loop {
        let started = Instant::now();
        let connected = tokio::select! {
            _ = &mut stop => return,
            connected = connect(&core, &bot.token) => connected,
        };
        let end = match connected {
            Ok((socket, beat)) => listen(socket, beat, &mut desk, &mut stop).await,
            Err(end) => end,
        };
        match end {
            End::Stopped => return,
            End::Refused(reason) => {
                return tracing::error!(
                    node_id,
                    reason,
                    "Discord refuses the bot; it stays offline until its settings are saved again"
                );
            }
            End::Lost(reason) => tracing::warn!(node_id, reason, "Discord bot disconnected"),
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

/// Connects and logs in. Also returns the pace of the heartbeats.
async fn connect(core: &Core, token: &str) -> Result<(Socket, Interval), End> {
    let info = core.discord.gateway(token).await.map_err(End::Lost)?;
    let info = info.ok_or_else(|| End::Refused("the bot token is not valid".into()))?;
    if info["session_start_limit"]["remaining"] == 0 {
        return Err(End::lost("the bot logged in too often today"));
    }
    let url = info["url"].as_str().ok_or_else(|| End::lost("no gateway address"))?;
    let url = format!("{}/?v=10&encoding=json", url.trim_end_matches('/'));
    let log_in = async {
        let (mut socket, _) = connect_async(url).await.map_err(End::lost)?;
        let hello = loop {
            let frame = socket.next().await.ok_or_else(|| End::lost("closed"))?;
            let payload = parse(&frame.map_err(End::lost)?);
            if let Some(payload) = payload.filter(|p| p["op"] == 10) {
                break payload;
            }
        };
        let millis = hello["d"]["heartbeat_interval"].as_u64().unwrap_or(41_250).max(1);
        let period = Duration::from_millis(millis);
        // Discord wants the first one at a random moment, so that bots do not
        // send them all at once.
        let random = chrono::Utc::now().timestamp_subsec_millis() % 1000;
        let beat = interval_at(Instant::now() + period * random / 1000, period);
        send(&mut socket, identify(token)).await?;
        Ok((socket, beat))
    };
    timeout(CONNECT_TIMEOUT, log_in).await.map_err(|_| End::lost("no answer in time"))?
}

fn identify(token: &str) -> Value {
    json!({"op": 2, "d": {
        "token": token,
        "intents": INTENTS,
        "properties": {
            "os": std::env::consts::OS, "browser": "kame-shell", "device": "kame-shell",
        },
        "presence": {
            "status": "online",
            "afk": false,
            "since": null,
            "activities": [{"name": "kame-shell", "type": 0}],
        },
    }})
}

async fn send(socket: &mut Socket, payload: Value) -> Result<(), End> {
    socket.send(Frame::text(payload.to_string())).await.map_err(End::lost)
}

fn parse(frame: &Frame) -> Option<Value> {
    serde_json::from_str(frame.to_text().ok()?).ok()
}

async fn listen(
    mut socket: Socket,
    mut beat: Interval,
    desk: &mut Desk,
    stop: &mut oneshot::Receiver<Infallible>,
) -> End {
    let mut sequence = Value::Null;
    let mut acknowledged = true;
    loop {
        let heartbeat_due = tokio::select! {
            _ = &mut *stop => {
                let goodbye = CloseFrame { code: CloseCode::Normal, reason: "".into() };
                let _ = timeout(FIRST_WAIT, socket.close(Some(goodbye))).await;
                return End::Stopped;
            }
            _ = beat.tick() => {
                if !acknowledged {
                    return End::lost("heartbeats are not answered");
                }
                acknowledged = false;
                true
            }
            frame = socket.next() => {
                let frame = match frame {
                    Some(Ok(frame)) => frame,
                    Some(Err(error)) => return End::lost(error),
                    None => return End::lost("closed"),
                };
                if let Frame::Close(reason) = &frame {
                    return closed(reason.as_ref());
                }
                let Some(mut payload) = parse(&frame) else { continue };
                if !payload["s"].is_null() {
                    sequence = payload["s"].take();
                }
                match payload["op"].as_u64() {
                    Some(0) => {
                        desk.dispatch(payload["t"].as_str().unwrap_or_default(), &payload["d"]);
                        false
                    }
                    Some(1) => true,
                    Some(7) => return End::lost("Discord asked to reconnect"),
                    Some(9) => return End::lost("the session is not valid"),
                    Some(11) => {
                        acknowledged = true;
                        false
                    }
                    _ => false,
                }
            }
        };
        if heartbeat_due {
            if let Err(end) = send(&mut socket, json!({"op": 1, "d": sequence})).await {
                return end;
            }
        }
    }
}

fn closed(reason: Option<&CloseFrame>) -> End {
    let Some(reason) = reason else { return End::lost("closed") };
    let code = u16::from(reason.code);
    match code {
        4014 => End::Refused(
            "enable the Message Content Intent of the bot in Discord's developer portal".into(),
        ),
        // Wrong token, sharding required, or an intent or version that is gone.
        4004 | 4010..=4013 => End::Refused(format!("{code} {}", reason.reason)),
        _ => End::Lost(format!("{code} {}", reason.reason)),
    }
}

// ---- messages ----

#[derive(Debug, PartialEq)]
struct Question {
    channel_id: String,
    message_id: String,
    author_id: String,
    /// The server it was asked in, unless it is a direct message.
    guild_id: Option<String>,
    text: String,
    files: Vec<Value>,
    /// Recorded in Discord's app, so that its file is the whole message.
    is_voice: bool,
    /// Asked outside the bot's own channel.
    elsewhere: bool,
}

/// The question in a message, if it is one for this bot.
fn question(message: &Value, bot_user_id: &str, own_channel: Option<&str>) -> Option<Question> {
    let author = &message["author"];
    // Webhooks count as well, as kame-shell itself posts through them.
    if author["bot"] == true || author["id"] == bot_user_id || !message["webhook_id"].is_null() {
        return None;
    }
    // Only messages and replies, not "somebody joined".
    if !matches!(message["type"].as_u64(), None | Some(0 | 19)) {
        return None;
    }
    let channel_id = message["channel_id"].as_str()?;
    let content = message["content"].as_str().unwrap_or_default();
    let mentions = [format!("<@{bot_user_id}>"), format!("<@!{bot_user_id}>")];
    let mentioned = message["mentions"].as_array().map(Vec::as_slice).unwrap_or_default();
    // A reply to the bot mentions it without saying so in the text.
    let is_mentioned = mentions.iter().any(|m| content.contains(m))
        || mentioned.iter().any(|user| user["id"] == bot_user_id);
    let elsewhere = own_channel != Some(channel_id);
    // In a channel of several bots, the one that is called answers.
    let for_another_bot = mentioned.iter().any(|user| user["bot"] == true);
    if !is_mentioned && (elsewhere || for_another_bot) {
        return None;
    }
    let text = mentions.iter().fold(content.to_owned(), |text, m| text.replace(m, ""));
    let text = text.trim().to_owned();
    let files = message["attachments"].as_array().cloned().unwrap_or_default();
    if text.is_empty() && files.is_empty() {
        return None;
    }
    Some(Question {
        channel_id: channel_id.to_owned(),
        message_id: message["id"].as_str()?.to_owned(),
        author_id: author["id"].as_str().unwrap_or_default().to_owned(),
        guild_id: message["guild_id"].as_str().map(str::to_owned),
        text,
        files,
        is_voice: message["flags"].as_u64().is_some_and(|flags| flags & VOICE_MESSAGE != 0),
        elsewhere,
    })
}

/// What a bot does itself instead of asking its AI.
#[derive(Debug, PartialEq)]
enum VoiceCommand {
    /// To the voice channel with this ID, or the one the author is in.
    Join(Option<String>),
    Leave,
    /// Live status across all nodes and projects, optionally filtered by name.
    Status(Option<String>),
}

fn voice_command(text: &str) -> Option<VoiceCommand> {
    let mut words = text.split_whitespace();
    let command = match (words.next()?, words.next()) {
        // `<#1>` is what Discord makes of a channel's name.
        ("!join" | "/join", channel) => VoiceCommand::Join(
            channel.map(|id| id.trim_start_matches("<#").trim_end_matches('>').to_owned()),
        ),
        ("!leave" | "/leave", None) => VoiceCommand::Leave,
        ("!status" | "/status", filter) => VoiceCommand::Status(filter.map(str::to_owned)),
        _ => return None,
    };
    // Anything longer is a sentence.
    words.next().is_none().then_some(command)
}

/// The type of an attached recording, `None` for other files.
fn audio_type(file: &Value) -> Option<String> {
    let given = file["content_type"].as_str().unwrap_or_default();
    let given = given.split(';').next().unwrap_or_default().trim().to_lowercase();
    if given.starts_with("audio/") {
        return Some(given);
    }
    let name = file["filename"].as_str().unwrap_or_default().to_lowercase();
    let known = match name.rsplit_once('.')?.1 {
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        _ => return None,
    };
    Some(known.into())
}

/// Tracks non-bot users in voice channels so the bot can auto-follow and auto-leave.
#[derive(Default)]
struct VoiceTracker {
    /// `(guild_id, user_id)` -> `channel_id`
    user_channel: HashMap<(String, String), String>,
    /// `(guild_id, channel_id)` -> set of non-bot `user_id`s
    channel_users: HashMap<(String, String), HashSet<String>>,
}

#[derive(Debug, PartialEq)]
enum VoiceAction {
    Join { guild_id: String, channel_id: String },
    Leave { guild_id: String, channel_id: String },
}

impl VoiceTracker {
    fn seed_guild(&mut self, data: &Value, bot_user_id: Option<&str>) {
        let Some(guild_id) = data["id"].as_str() else { return };
        let bot_members: HashSet<&str> = data["members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["user"]["bot"] == true)
            .filter_map(|m| m["user"]["id"].as_str())
            .collect();
        let Some(states) = data["voice_states"].as_array() else { return };
        for state in states {
            let Some(user_id) = state["user_id"].as_str() else { continue };
            if bot_user_id == Some(user_id) || bot_members.contains(user_id) {
                continue;
            }
            if let Some(channel_id) = state["channel_id"].as_str() {
                self.set_user(guild_id, user_id, Some(channel_id));
            }
        }
    }

    fn set_user(
        &mut self,
        guild_id: &str,
        user_id: &str,
        new_channel: Option<&str>,
    ) -> Option<String> {
        let key = (guild_id.to_owned(), user_id.to_owned());
        let prev = self.user_channel.remove(&key);
        if let Some(ref old_ch) = prev {
            let ch_key = (guild_id.to_owned(), old_ch.clone());
            if let Some(users) = self.channel_users.get_mut(&ch_key) {
                users.remove(user_id);
                if users.is_empty() {
                    self.channel_users.remove(&ch_key);
                }
            }
        }
        if let Some(ch) = new_channel {
            self.user_channel.insert(key, ch.to_owned());
            self.channel_users
                .entry((guild_id.to_owned(), ch.to_owned()))
                .or_default()
                .insert(user_id.to_owned());
        }
        prev
    }

    fn human_count(&self, guild_id: &str, channel_id: &str) -> usize {
        self.channel_users
            .get(&(guild_id.to_owned(), channel_id.to_owned()))
            .map_or(0, HashSet::len)
    }

    fn on_voice_state_update(
        &mut self,
        data: &Value,
        bot: &Bot,
        bot_user_id: Option<&str>,
        current_bot_channel: Option<(String, String)>,
    ) -> Option<VoiceAction> {
        let guild_id = data["guild_id"].as_str()?;
        let user_id = data["user_id"].as_str()?;
        if bot_user_id == Some(user_id) || data["member"]["user"]["bot"] == true {
            return None;
        }
        let new_channel = data["channel_id"].as_str();
        let prev_channel = self.set_user(guild_id, user_id, new_channel);

        if !bot.voice_auto_follow {
            return None;
        }

        if let Some(ch) = new_channel {
            let matches_target = match (&bot.voice_guild_id, &bot.voice_channel_id) {
                (Some(g), Some(c)) => g == guild_id && c == ch,
                (None, Some(c)) => c == ch,
                (Some(g), None) => g == guild_id,
                (None, None) => false,
            };
            if matches_target {
                let already_there = current_bot_channel
                    .as_ref()
                    .is_some_and(|(g, c)| g == guild_id && c == ch);
                if !already_there {
                    return Some(VoiceAction::Join {
                        guild_id: guild_id.to_owned(),
                        channel_id: ch.to_owned(),
                    });
                }
            }
        }

        if let Some(old_ch) = prev_channel {
            if new_channel != Some(old_ch.as_str())
                && self.human_count(guild_id, &old_ch) == 0
                && current_bot_channel
                    .as_ref()
                    .is_some_and(|(g, c)| g == guild_id && c == &old_ch)
            {
                return Some(VoiceAction::Leave {
                    guild_id: guild_id.to_owned(),
                    channel_id: old_ch,
                });
            }
        }

        None
    }
}

/// Takes questions and answers them in the background: one after the other in a
/// channel, as they share a chat, and independently of other channels.
struct Desk {
    core: AppState,
    bot: Arc<Bot>,
    user_id: Option<String>,
    voice: VoiceTracker,
    queues: HashMap<String, mpsc::Sender<Question>>,
    /// Stops when it is dropped.
    workers: JoinSet<()>,
}

impl Desk {
    fn new(core: AppState, bot: Bot) -> Self {
        let (queues, workers) = (HashMap::new(), JoinSet::new());
        Self {
            core,
            bot: Arc::new(bot),
            user_id: None,
            voice: VoiceTracker::default(),
            queues,
            workers,
        }
    }

    fn dispatch(&mut self, event: &str, data: &Value) {
        match event {
            "READY" => {
                self.user_id = data["user"]["id"].as_str().map(str::to_owned);
                tracing::info!(
                    node_id = self.bot.node_id,
                    bot = data["user"]["username"].as_str(),
                    "Discord bot is online"
                );
            }
            "GUILD_CREATE" => {
                self.voice.seed_guild(data, self.user_id.as_deref());
            }
            "VOICE_STATE_UPDATE" => {
                let current = discord_voice::current_channel(&self.core, &self.bot.node_id);
                if let Some(action) = self.voice.on_voice_state_update(
                    data,
                    &self.bot,
                    self.user_id.as_deref(),
                    current,
                ) {
                    while self.workers.try_join_next().is_some() {}
                    let (core, bot) = (self.core.clone(), self.bot.clone());
                    self.workers.spawn(async move {
                        match action {
                            VoiceAction::Join { guild_id, channel_id } => {
                                tracing::info!(
                                    node_id = bot.node_id,
                                    guild_id,
                                    channel_id,
                                    "auto-following user into Discord voice channel"
                                );
                                let req = JoinVoice {
                                    guild_id: Some(guild_id),
                                    channel_id: Some(channel_id),
                                    text_channel_id: None,
                                };
                                if let Err(error) =
                                    discord_voice::join(&core, &bot.node_id, req).await
                                {
                                    tracing::warn!(
                                        node_id = bot.node_id,
                                        %error,
                                        "auto-follow voice join failed"
                                    );
                                }
                            }
                            VoiceAction::Leave { guild_id, channel_id } => {
                                tracing::info!(
                                    node_id = bot.node_id,
                                    guild_id,
                                    channel_id,
                                    "auto-leaving empty Discord voice channel"
                                );
                                discord_voice::leave(&core, &bot.node_id).await;
                            }
                        }
                    });
                }
            }
            "MESSAGE_CREATE" => {
                let Some(user_id) = &self.user_id else { return };
                let own_channel = self.bot.channel_id.as_deref();
                if let Some(question) = question(data, user_id, own_channel) {
                    self.take(question);
                }
            }
            _ => {}
        }
    }

    fn take(&mut self, question: Question) {
        // Commands do not wait for the answers of the AI.
        if voice_command(&question.text).is_some() {
            while self.workers.try_join_next().is_some() {}
            let (core, bot) = (self.core.clone(), self.bot.clone());
            self.workers.spawn(async move {
                if let Err(error) = respond(&core, &bot, question).await {
                    tracing::warn!(node_id = bot.node_id, error, "cannot answer on Discord");
                }
            });
            return;
        }
        while self.workers.try_join_next().is_some() {}
        self.queues.retain(|_, tx| !tx.is_closed());
        let mut question = question;
        if let Some(queue) = self.queues.get(&question.channel_id) {
            match queue.try_send(question) {
                Ok(()) => return,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    tracing::warn!(node_id = self.bot.node_id, "too many questions on Discord");
                    return;
                }
                Err(mpsc::error::TrySendError::Closed(q)) => {
                    self.queues.remove(&q.channel_id);
                    question = q;
                }
            }
        }
        let channel_id = question.channel_id.clone();
        let (tx, mut rx) = mpsc::channel(MAX_QUEUE);
        let (core, bot) = (self.core.clone(), self.bot.clone());
        self.workers.spawn(async move {
            while let Ok(Some(question)) = timeout(QUEUE_IDLE_TIMEOUT, rx.recv()).await {
                if let Err(error) = respond(&core, &bot, question).await {
                    tracing::warn!(node_id = bot.node_id, error, "cannot answer on Discord");
                }
            }
            rx.close();
            while let Some(question) = rx.recv().await {
                if let Err(error) = respond(&core, &bot, question).await {
                    tracing::warn!(node_id = bot.node_id, error, "cannot answer on Discord");
                }
            }
        });
        if tx.try_send(question).is_err() {
            tracing::warn!(node_id = self.bot.node_id, "too many questions on Discord");
        }
        self.queues.insert(channel_id, tx);
    }
}

async fn respond(core: &AppState, bot: &Bot, question: Question) -> Result<(), String> {
    if question.elsewhere && taken_by_another(core, bot, &question.channel_id).await? {
        return Ok(());
    }
    let channel = format!("/channels/{}", question.channel_id);
    let typing = async || {
        let path = format!("{channel}/typing");
        // Only decoration, so it does not matter whether it works.
        let _ = core.discord.call(&bot.token, Method::POST, &path, &json!({})).await;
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
    let reply = tokio::select! {
        reply = answer(core, bot, &question) => reply,
        () = keep_typing => unreachable!("never ends"),
    };
    let reply = reply.unwrap_or_else(|e| format!("⚠️ {}", shorten(&e.message, MAX_ERROR_CHARS)));
    for (i, part) in split(&reply, MAX_REPLY_CHARS).into_iter().enumerate() {
        let mut body = json!({
            "content": part,
            // What an AI writes must not be able to ping anybody; only the reply ping fires.
            "allowed_mentions": {"parse": []},
        });
        if i == 0 {
            // The question may have been deleted meanwhile.
            body["message_reference"] =
                json!({"message_id": question.message_id, "fail_if_not_exists": false});
            body["allowed_mentions"] = json!({"parse": [], "replied_user": true});
        }
        core.discord.call(&bot.token, Method::POST, &format!("{channel}/messages"), &body).await?;
    }
    Ok(())
}

/// Nodes may share a bot, and then all of them see a message that mentions it.
/// The node bound to the channel answers, or else the first one.
async fn taken_by_another(core: &Core, bot: &Bot, channel_id: &str) -> Result<bool, String> {
    let bots = discord::bots(&core.store).await.map_err(|e| e.message)?;
    Ok(bots.iter().any(|other| {
        other.token == bot.token
            && other.node_id != bot.node_id
            && (other.channel_id.as_deref() == Some(channel_id) || other.node_id < bot.node_id)
    }))
}

async fn answer(core: &AppState, bot: &Bot, question: &Question) -> Result<String> {
    match voice_command(&question.text) {
        Some(VoiceCommand::Join(channel)) => join(core, bot, question, channel).await,
        Some(VoiceCommand::Leave) => Ok(match discord_voice::leave(core, &bot.node_id).await {
            true => "👋 Left the voice channel.".into(),
            false => "I am not in a voice channel.".into(),
        }),
        Some(VoiceCommand::Status(project)) => {
            let filter = crate::overview::OverviewFilter {
                project,
                limit: Some(10),
                ..Default::default()
            };
            let snap = crate::overview::snapshot(core, &filter).await?;
            Ok(crate::overview::format_korean_summary(&snap, 10))
        }
        None => ask(core, bot, question).await,
    }
}

async fn join(
    core: &AppState,
    bot: &Bot,
    question: &Question,
    channel: Option<String>,
) -> Result<String> {
    let guild_id = question.guild_id.clone().ok_or_else(|| {
        AppError::bad_request("Voice channels can only be joined from a channel of their server.")
    })?;
    let channel = match channel {
        Some(id) => Some(id),
        None => core
            .discord
            .voice_channel(&bot.token, &guild_id, &question.author_id)
            .await
            .map_err(|e| AppError::new(StatusCode::BAD_GATEWAY, e))?,
    };
    let channel_id = channel.ok_or_else(|| {
        AppError::bad_request("Join a voice channel first, or use `!join <voice_channel_id>`.")
    })?;
    let reply = format!("🎙️ Joined <#{channel_id}>. Just start talking; `!leave` ends the call.");
    let text_channel_id = Some(question.channel_id.clone());
    let request = JoinVoice {
        guild_id: Some(guild_id),
        channel_id: Some(channel_id),
        text_channel_id,
    };
    discord_voice::join(core, &bot.node_id, request).await?;
    Ok(reply)
}

/// The chat of a channel with the node's primary AI.
pub(crate) async fn session(
    core: &Core,
    node_id: &str,
    channel_id: &str,
) -> Result<(Node, Session)> {
    let node = core.store.node(node_id).await?;
    let profile = node.primary_ai_profile_id.as_deref().ok_or_else(|| {
        AppError::new(StatusCode::CONFLICT, format!("{} has no primary AI.", node.name))
    })?;
    let thread = format!("discord:{node_id}:{channel_id}");
    let session = core.store.thread_session(SESSION_SOURCE, &thread, node_id, profile).await?;
    Ok((node, session))
}

async fn ask(core: &AppState, bot: &Bot, question: &Question) -> Result<String> {
    // They copy files without the AI, which is not for everybody in a channel.
    if transfer::slash_command(&question.text).is_some() {
        return Err(AppError::bad_request("/send and /pull cannot be used from Discord."));
    }
    let (node, session) = session(core, &bot.node_id, &question.channel_id).await?;

    let mut text = question.text.clone();
    let mut files = Vec::new();
    for file in &question.files {
        match read(core, file, question.is_voice).await {
            Ok(Content { spoken, file }) => {
                if let Some(spoken) = spoken {
                    let gap = if text.is_empty() { "" } else { "\n" };
                    text.push_str(&format!("{gap}{VOICE_PREFIX} {spoken}"));
                }
                files.extend(file);
            }
            // Without its recording, there is nothing to ask the AI.
            Err(error) if question.is_voice => {
                let message = format!("The voice message cannot be understood: {error}");
                return Err(AppError::new(StatusCode::BAD_GATEWAY, message));
            }
            Err(error) => {
                let name = shorten(file["filename"].as_str().unwrap_or("file"), 100);
                text.push_str(&format!("\n[The attached file {name} is missing: {error}]"));
            }
        }
    }
    let reply = chat::send(core.clone(), session.id, text, files).await?;
    let content = reply.assistant_message.content;
    if !kame_ai::is_blank(&content) {
        return Ok(content);
    }
    // The server that ran the AI has logged what the AI sent instead.
    tracing::warn!(
        node_id = bot.node_id,
        session_id = reply.assistant_message.session_id,
        message_id = reply.assistant_message.id,
        usage = ?reply.usage,
        content,
        "the AI sent an empty reply"
    );
    Ok(empty_reply(&node.name, &reply.usage))
}

/// What to say when the AI said nothing.
pub(crate) fn empty_reply(node: &str, usage: &TokenUsageRecord) -> String {
    let what = if usage.output_tokens > 0 {
        "It did work on it, so it most likely stopped at a tool it has no permission for. Allow \
         the tool in the CLI's settings, or set `KAME_PERMISSION_MODE=auto_approve` there."
    } else {
        "It produced no output at all. Check its login and model in the settings."
    };
    format!(
        "⚠️ {} on {node} ended without an answer ({} tokens in, {} out). {what}",
        usage.provider,
        usage.input_tokens + usage.cache_read_tokens + usage.cache_write_tokens,
        usage.output_tokens
    )
}

/// What a message's file adds to the question.
struct Content {
    spoken: Option<String>,
    file: Option<Attachment>,
}

/// Downloads a file. Recordings are transcribed; unless they are voice messages,
/// the AI also gets the file, as it may be music or something to work on.
async fn read(core: &Core, file: &Value, is_voice: bool) -> Result<Content, String> {
    if file["size"].as_u64().is_some_and(|size| size > attachments::MAX_BYTES as u64) {
        return Err("it is too large".into());
    }
    let url = file["url"].as_str().ok_or("it has no address")?;
    let bytes = core.discord.download(url, attachments::MAX_BYTES).await?;
    let audio_type = audio_type(file).or_else(|| is_voice.then(|| "audio/ogg".into()));
    let spoken = match &audio_type {
        Some(mime_type) => Some(discord_voice::transcribe(core, &bytes, mime_type).await),
        None => None,
    };
    if is_voice {
        return Ok(Content { spoken: spoken.transpose()?, file: None });
    }
    let name = file["filename"].as_str().unwrap_or_default();
    if let Some(Err(error)) = &spoken {
        tracing::warn!(name, error, "cannot transcribe an attached file");
    }
    let mime_type = file["content_type"].as_str().unwrap_or_default();
    let saved = attachments::save(core, name, mime_type, &bytes).await.map_err(|e| e.message)?;
    Ok(Content { spoken: spoken.and_then(Result::ok), file: Some(saved) })
}

/// Parts of at most `max` characters, preferably whole lines or else words.
pub(crate) fn split(text: &str, max: usize) -> Vec<&str> {
    let mut rest = text.trim();
    let mut parts = Vec::new();
    while let Some((limit, _)) = rest.char_indices().nth(max) {
        let window = &rest[..limit];
        // Not so early that the parts become tiny.
        let late = |at: &usize| *at >= limit / 2;
        let at = window.rfind('\n').filter(late).or_else(|| window.rfind(' ').filter(late));
        let (part, remaining) = rest.split_at(at.unwrap_or(limit));
        parts.push(part.trim_end());
        // Spaces at the start of a line may be indentation.
        rest = remaining.strip_prefix(['\n', ' ']).unwrap_or(remaining);
    }
    if !rest.trim().is_empty() {
        parts.push(rest);
    }
    parts.retain(|part| !part.is_empty());
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "900";

    fn message(extra: Value) -> Value {
        let mut message = json!({
            "id": "1", "type": 0, "channel_id": "42", "content": "gd",
            "author": {"id": "5"}, "mentions": [], "attachments": [],
        });
        message.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        message
    }

    #[test]
    fn only_questions_for_the_bot_are_taken() {
        let asked = |extra| question(&message(extra), ME, Some("42")).map(|q| q.text);
        assert_eq!(asked(json!({})).unwrap(), "gd");
        for content in ["<@900> gd", "<@!900> gd", "gd <@900>"] {
            let elsewhere = json!({"channel_id": "7", "content": content});
            assert_eq!(asked(elsewhere).unwrap(), "gd", "{content}");
        }
        let reply = json!({"channel_id": "7", "type": 19, "mentions": [{"id": ME, "bot": true}]});
        assert_eq!(asked(reply).unwrap(), "gd");
        assert_eq!(asked(json!({"content": "", "attachments": [{}]})).unwrap(), "");
        for ignored in [
            json!({"channel_id": "7"}),
            json!({"channel_id": "7", "content": "<@901> gd"}),
            json!({"author": {"id": "5", "bot": true}}),
            json!({"author": {"id": ME}}),
            json!({"webhook_id": "3"}),
            json!({"type": 7}),
            json!({"content": "<@900> "}),
            json!({"content": "<@901> gd", "mentions": [{"id": "901", "bot": true}]}),
        ] {
            assert_eq!(asked(ignored.clone()), None, "{ignored}");
        }
        // Without a channel, a bot only answers when it is called.
        assert_eq!(question(&message(json!({})), ME, None), None);
    }

    #[test]
    fn recordings_are_recognized() {
        let audio =
            |name: &str, mime: Value| audio_type(&json!({"filename": name, "content_type": mime}));
        assert_eq!(audio("x", json!("audio/ogg; codecs=opus")).unwrap(), "audio/ogg");
        assert_eq!(audio("voice.OGG", Value::Null).unwrap(), "audio/ogg");
        assert_eq!(audio("a.b.m4a", json!("application/octet-stream")).unwrap(), "audio/mp4");
        assert_eq!(audio("a.txt", json!("text/plain")), None);
        assert_eq!(audio("ogg", Value::Null), None);

        let voice = |flags| {
            let sent = message(json!({"content": "", "attachments": [{}], "flags": flags}));
            question(&sent, ME, Some("42")).unwrap().is_voice
        };
        assert!(voice(1 << 13));
        assert!(!voice(1 << 12));
    }

    #[test]
    fn voice_commands() {
        let join = |id: Option<&str>| Some(VoiceCommand::Join(id.map(str::to_owned)));
        assert_eq!(voice_command("!join"), join(None));
        assert_eq!(voice_command("!join  123"), join(Some("123")));
        assert_eq!(voice_command("/join <#123>"), join(Some("123")));
        assert_eq!(voice_command("!leave"), Some(VoiceCommand::Leave));
        assert_eq!(voice_command("!status"), Some(VoiceCommand::Status(None)));
        assert_eq!(
            voice_command("/status kame-shell"),
            Some(VoiceCommand::Status(Some("kame-shell".into())))
        );
        for other in ["", "join", "!joined", "!join us for dinner", "!leave it", "a !join", "!status a b"] {
            assert_eq!(voice_command(other), None, "{other}");
        }
    }

    #[test]
    fn long_replies_are_split() {
        assert_eq!(split("hi", 5), ["hi"]);
        assert!(split(" \n", 5).is_empty()); // Discord refuses messages without text.
        assert_eq!(split("12345", 5), ["12345"]);
        assert_eq!(split("1234567", 5), ["12345", "67"]);
        assert_eq!(split("abcd\n  ef", 6), ["abcd", "  ef"]);
        assert_eq!(split("abc def", 5), ["abc", "def"]);
        assert_eq!(split("가나다라마", 2), ["가나", "다라", "마"]);
        let long = "거북이 ".repeat(2000);
        let parts = split(&long, MAX_REPLY_CHARS);
        assert!(parts.iter().all(|p| p.chars().count() <= MAX_REPLY_CHARS));
        assert_eq!(parts.join(" "), long.trim());
    }

    #[test]
    fn empty_replies_are_explained() {
        let reply = |output_tokens| {
            let usage = json!({"backend_type": "cli", "provider": "agy-cli", "model": "default",
                "input_tokens": 10290, "output_tokens": output_tokens, "cache_read_tokens": 0,
                "cache_write_tokens": 0, "estimated_cost_usd": 0.0});
            empty_reply("myserver", &serde_json::from_value(usage).unwrap())
        };
        let stopped = reply(300);
        for part in ["agy-cli on myserver", "10290 tokens in, 300 out", "permission"] {
            assert!(stopped.contains(part), "{part} not in {stopped}");
        }
        assert!(reply(0).contains("login"));
    }

    #[test]
    fn configuration_errors_are_not_retried() {
        let end = |code: u16| closed(Some(&CloseFrame { code: code.into(), reason: "".into() }));
        assert!(matches!(end(4004), End::Refused(_)));
        assert!(matches!(end(4014), End::Refused(_)));
        assert!(matches!(end(4000), End::Lost(_)));
        assert!(matches!(closed(None), End::Lost(_)));
    }

    #[test]
    fn voice_tracker_auto_follows_and_auto_leaves() {
        let mut tracker = VoiceTracker::default();
        let bot = Bot {
            node_id: "n1".into(),
            token: "tok".into(),
            channel_id: Some("10".into()),
            voice_guild_id: Some("100".into()),
            voice_channel_id: Some("200".into()),
            voice_auto_follow: true,
        };
        let bot_uid = Some("999");

        // Bot itself is ignored.
        let ev = json!({"guild_id": "100", "channel_id": "200", "user_id": "999"});
        assert_eq!(tracker.on_voice_state_update(&ev, &bot, bot_uid, None), None);

        // Other bot is ignored.
        let ev = json!({
            "guild_id": "100", "channel_id": "200", "user_id": "888",
            "member": {"user": {"bot": true}}
        });
        assert_eq!(tracker.on_voice_state_update(&ev, &bot, bot_uid, None), None);

        // Human joins configured channel -> Join.
        let ev = json!({"guild_id": "100", "channel_id": "200", "user_id": "1"});
        assert_eq!(
            tracker.on_voice_state_update(&ev, &bot, bot_uid, None),
            Some(VoiceAction::Join { guild_id: "100".into(), channel_id: "200".into() })
        );

        // Second human joins while bot is already there -> None.
        let ev = json!({"guild_id": "100", "channel_id": "200", "user_id": "2"});
        let current = Some(("100".into(), "200".into()));
        assert_eq!(tracker.on_voice_state_update(&ev, &bot, bot_uid, current.clone()), None);
        assert_eq!(tracker.human_count("100", "200"), 2);

        // First human leaves -> still 1 human, bot stays.
        let ev = json!({"guild_id": "100", "channel_id": null, "user_id": "1"});
        assert_eq!(tracker.on_voice_state_update(&ev, &bot, bot_uid, current.clone()), None);
        assert_eq!(tracker.human_count("100", "200"), 1);

        // Last human leaves -> Leave.
        let ev = json!({"guild_id": "100", "channel_id": null, "user_id": "2"});
        assert_eq!(
            tracker.on_voice_state_update(&ev, &bot, bot_uid, current),
            Some(VoiceAction::Leave { guild_id: "100".into(), channel_id: "200".into() })
        );
        assert_eq!(tracker.human_count("100", "200"), 0);
    }

    #[test]
    fn voice_tracker_guild_only_follows_any_channel_in_guild() {
        let mut tracker = VoiceTracker::default();
        let bot = Bot {
            node_id: "n1".into(),
            token: "tok".into(),
            channel_id: Some("10".into()),
            voice_guild_id: Some("100".into()),
            voice_channel_id: None,
            voice_auto_follow: true,
        };
        let ev = json!({"guild_id": "100", "channel_id": "333", "user_id": "1"});
        assert_eq!(
            tracker.on_voice_state_update(&ev, &bot, Some("999"), None),
            Some(VoiceAction::Join { guild_id: "100".into(), channel_id: "333".into() })
        );
        // Different guild is ignored.
        let ev = json!({"guild_id": "999", "channel_id": "333", "user_id": "2"});
        assert_eq!(tracker.on_voice_state_update(&ev, &bot, Some("999"), None), None);
    }
}
