//! Voice calls on Discord. A Node.js program, the bridge, is in the voice channel
//! for as long as a call lasts, so that this server needs no audio codecs.

use crate::{
    discord::{self, shorten},
    discord_gateway,
    error::{AppError, Result},
    local_url, AppState, Core,
};
use axum::{
    extract::{Path as UrlPath, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use kame_ai::ProviderSettings;
use kame_protocol::Provider;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    convert::Infallible,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::{Child, Command},
    sync::{oneshot, watch},
    task::JoinHandle,
    time::timeout,
};

/// Longer than the bridge itself waits for Discord.
const JOIN_TIMEOUT: Duration = Duration::from_secs(60);
/// How long the bridge may take to leave the channel.
const LEAVE_TIMEOUT: Duration = Duration::from_secs(5);
/// Recognition on this machine may have to load its model first.
const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_ERROR_CHARS: usize = 300;

/// The bridge's files, for installations without the source code.
const BRIDGE_FILES: [(&str, &str); 4] = [
    ("package.json", include_str!("../../../scripts/discord-voice-bridge/package.json")),
    ("package-lock.json", include_str!("../../../scripts/discord-voice-bridge/package-lock.json")),
    ("index.mjs", include_str!("../../../scripts/discord-voice-bridge/index.mjs")),
    ("lib.mjs", include_str!("../../../scripts/discord-voice-bridge/lib.mjs")),
];

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct JoinVoice {
    pub guild_id: String,
    pub channel_id: String,
    /// Where the conversation is written down, and whose chat it continues. By
    /// default the channel of the node's binding, else that of the voice channel.
    pub text_channel_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct VoiceStatus {
    pub connected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    pub bridge_installed: bool,
    /// Why the last call ended, if nobody ended it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum CallState {
    Connecting,
    Connected,
    Failed(String),
    Left,
}

struct Call {
    guild_id: String,
    channel_id: String,
    token: String,
    state: watch::Receiver<CallState>,
    /// Dropping it ends the call.
    stop: oneshot::Sender<Infallible>,
    task: JoinHandle<()>,
}

impl Call {
    async fn end(self) {
        drop(self.stop);
        // Not for long, as the task kills a bridge that does not leave.
        let _ = self.task.await;
    }
}

/// The calls in progress and those that failed, by node.
#[derive(Default)]
pub(crate) struct DiscordVoiceManager {
    calls: Mutex<HashMap<String, Call>>,
    /// A bot can only be in one voice channel of a server, so the old call has to
    /// be over before the next one starts.
    changing: tokio::sync::Mutex<()>,
    bridge_dir: OnceLock<PathBuf>,
}

impl DiscordVoiceManager {
    /// Only the first call has an effect.
    pub fn set_bridge_dir(&self, dir: &Path) {
        let _ = self.bridge_dir.set(dir.to_owned());
    }

    /// Ends all calls when the server ends.
    pub fn clear(&self) {
        self.calls.lock().unwrap().clear();
    }

    /// Ends the calls of bots that were changed, disabled or deleted.
    pub async fn sync(&self, core: &Core) {
        let known: Vec<_> = {
            let calls = self.calls.lock().unwrap();
            calls.iter().map(|(id, call)| (id.clone(), call.token.clone())).collect()
        };
        for (node_id, token) in known {
            match discord::voice_bot(&core.store, &node_id).await {
                Ok(bot) if bot.as_ref().is_some_and(|bot| bot.token == token) => {}
                // Dropped without waiting, which ends it as well.
                Ok(_) => drop(self.calls.lock().unwrap().remove(&node_id)),
                Err(error) => tracing::warn!(%error, node_id, "cannot check a voice call"),
            }
        }
    }
}

// ---- the bridge's files ----

/// The source code's directory where there is one, else a copy in the data directory.
fn bridge_dir(core: &Core) -> PathBuf {
    if let Some(dir) = core.discord_voice.bridge_dir.get() {
        return dir.clone();
    }
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/discord-voice-bridge");
    match Path::new(source).canonicalize() {
        Ok(dir) if dir.join("index.mjs").is_file() => dir,
        _ => own_copy(core),
    }
}

fn own_copy(core: &Core) -> PathBuf {
    core.store.data_dir().join("discord-voice-bridge")
}

fn is_installed(dir: &Path) -> bool {
    dir.join("node_modules/@discordjs/voice/package.json").is_file()
}

/// Writes the files that are missing or from another version.
async fn unpack(dir: &Path) -> std::io::Result<()> {
    tokio::fs::create_dir_all(dir).await?;
    for (name, content) in BRIDGE_FILES {
        let path = dir.join(name);
        if tokio::fs::read(&path).await.ok().as_deref() != Some(content.as_bytes()) {
            tokio::fs::write(path, content).await?;
        }
    }
    Ok(())
}

/// Node.js, looked for where agent CLIs are, as GUI apps have a short `PATH`.
fn find_node() -> Option<PathBuf> {
    let node = ProviderSettings { cli_path: Some("node".into()), ..Default::default() };
    // Which provider does not matter when the program is named.
    kame_ai::find_cli(Provider::ClaudeCli, &node).ok()
}

/// `PATH` for the bridge, which looks for `ffmpeg` in it.
fn bridge_path(node: &Path) -> OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = node.parent().map(Path::to_owned).into_iter().collect();
    dirs.extend(std::env::split_paths(&current));
    if !cfg!(windows) {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    std::env::join_paths(dirs).unwrap_or(current)
}

// ---- calls ----

/// Connects the node to a voice channel, instead of the one it may be in.
pub(crate) async fn join(
    core: &AppState,
    node_id: &str,
    request: JoinVoice,
) -> Result<VoiceStatus> {
    core.store.node(node_id).await?;
    let JoinVoice { guild_id, channel_id, text_channel_id } = request;
    let guild_id = snowflake("guild_id", &guild_id)?;
    let channel_id = snowflake("channel_id", &channel_id)?;
    let text_channel_id = text_channel_id.filter(|id| !id.trim().is_empty());
    let text_channel_id =
        text_channel_id.map(|id| snowflake("text_channel_id", &id)).transpose()?;

    let bot = discord::voice_bot(&core.store, node_id).await?.ok_or_else(|| {
        AppError::bad_request(
            "This node has no Discord bot: save a bot_token for it and enable it first.",
        )
    })?;
    let dir = bridge_dir(core);
    if dir == own_copy(core) {
        unpack(&dir).await.map_err(AppError::internal)?;
    }
    if !is_installed(&dir) {
        return Err(AppError::bad_request(format!(
            "The Discord voice bridge is not installed yet. Run: npm install --prefix \"{}\"",
            dir.display()
        )));
    }
    let node = find_node().ok_or_else(|| {
        AppError::bad_request("Discord voice calls need Node.js 22.12 or newer: https://nodejs.org")
    })?;
    let text_channel_id = text_channel_id.or(bot.channel_id).unwrap_or_else(|| channel_id.clone());
    let (_, session) = discord_gateway::session(core, node_id, &text_channel_id).await?;

    let mut command = Command::new(&node);
    command
        .arg(dir.join("index.mjs"))
        .current_dir(&dir)
        .env("PATH", bridge_path(&node))
        .env("DISCORD_BOT_TOKEN", &bot.token)
        .env("GUILD_ID", &guild_id)
        .env("VOICE_CHANNEL_ID", &channel_id)
        .env("TEXT_CHANNEL_ID", &text_channel_id)
        .env("NODE_ID", node_id)
        .env("SESSION_ID", &session.id)
        .env("KAME_URL", local_url(core.address()))
        .env("KAME_TOKEN", &core.token)
        .env("BRIDGE_STDIN", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let manager = &core.discord_voice;
    let mut state = {
        let _one_at_a_time = manager.changing.lock().await;
        let old = manager.calls.lock().unwrap().remove(node_id);
        if let Some(old) = old {
            old.end().await;
        }
        let child = command.spawn().map_err(|e| {
            AppError::new(StatusCode::BAD_GATEWAY, format!("cannot start Node.js: {e}"))
        })?;
        let (stop, stopped) = oneshot::channel();
        let (tx, state) = watch::channel(CallState::Connecting);
        let task = tokio::spawn(supervise(node_id.to_owned(), child, tx, stopped));
        let call =
            Call { guild_id, channel_id, token: bot.token, state: state.clone(), stop, task };
        manager.calls.lock().unwrap().insert(node_id.to_owned(), call);
        state
    };

    let connected = async {
        let state = state.wait_for(|s| *s != CallState::Connecting).await;
        state.map_or(CallState::Left, |state| state.clone())
    };
    let outcome = match timeout(JOIN_TIMEOUT, connected).await {
        Ok(state) => state,
        Err(_) => {
            end_call(core, node_id, &state).await;
            CallState::Failed("Discord did not answer in time.".into())
        }
    };
    match outcome {
        CallState::Failed(error) => Err(AppError::new(StatusCode::BAD_GATEWAY, error)),
        CallState::Left => Err(AppError::conflict("The call was ended before it was connected.")),
        _ => Ok(status(core, node_id)),
    }
}

/// Ends a call, unless another one took its place.
async fn end_call(core: &Core, node_id: &str, state: &watch::Receiver<CallState>) {
    let call = {
        let mut calls = core.discord_voice.calls.lock().unwrap();
        let same = calls.get(node_id).is_some_and(|call| call.state.same_channel(state));
        same.then(|| calls.remove(node_id)).flatten()
    };
    if let Some(call) = call {
        call.end().await;
    }
}

/// Disconnects the node. Returns whether it was in a call.
pub(crate) async fn leave(core: &Core, node_id: &str) -> bool {
    let _one_at_a_time = core.discord_voice.changing.lock().await;
    let call = core.discord_voice.calls.lock().unwrap().remove(node_id);
    let Some(call) = call else { return false };
    let active = !matches!(*call.state.borrow(), CallState::Failed(_) | CallState::Left);
    call.end().await;
    active
}

fn status(core: &Core, node_id: &str) -> VoiceStatus {
    let bridge_installed = is_installed(&bridge_dir(core));
    let calls = core.discord_voice.calls.lock().unwrap();
    let Some(call) = calls.get(node_id) else {
        return VoiceStatus { bridge_installed, ..Default::default() };
    };
    let state = call.state.borrow().clone();
    VoiceStatus {
        connected: state == CallState::Connected,
        guild_id: Some(call.guild_id.clone()),
        channel_id: Some(call.channel_id.clone()),
        bridge_installed,
        error: match state {
            CallState::Failed(error) => Some(error),
            _ => None,
        },
    }
}

/// Discord's IDs are numbers.
fn snowflake(name: &str, id: &str) -> Result<String> {
    let id = id.trim();
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::bad_request(format!("{name} must be a number")));
    }
    Ok(id.to_owned())
}

/// Follows what the bridge says until it ends, or ends it.
async fn supervise(
    node_id: String,
    mut child: Child,
    state: watch::Sender<CallState>,
    mut stop: oneshot::Receiver<Infallible>,
) {
    // Closing it asks the bridge to leave.
    let stdin = child.stdin.take();
    let mut events = BufReader::new(child.stdout.take().expect("is piped")).lines();
    let problems = tokio::spawn(log(node_id.clone(), child.stderr.take().expect("is piped")));
    let mut failure = None;
    loop {
        let line = tokio::select! {
            _ = &mut stop => {
                drop(stdin);
                if timeout(LEAVE_TIMEOUT, child.wait()).await.is_err() {
                    tracing::warn!(node_id, "the Discord voice bridge had to be killed");
                    let _ = child.kill().await;
                }
                state.send_replace(CallState::Left);
                return;
            }
            line = events.next_line() => line,
        };
        let Ok(Some(line)) = line else { break };
        let event: Value = serde_json::from_str(&line).unwrap_or_default();
        match event["event"].as_str() {
            Some("ready") => {
                tracing::info!(node_id, "joined a Discord voice channel");
                state.send_replace(CallState::Connected);
            }
            // While it is connecting for the first time, `join` is still waiting.
            Some("reconnecting") => {
                state.send_replace(CallState::Connecting);
            }
            Some("error") => failure = event["message"].as_str().map(str::to_owned),
            _ => tracing::debug!(node_id, line, "Discord voice bridge"),
        }
    }
    let _ = child.kill().await; // It has nothing more to say.
    let failure = match failure {
        Some(failure) => failure,
        None => match timeout(Duration::from_secs(1), problems).await {
            Ok(Ok(Some(problem))) => problem,
            _ => "The Discord voice bridge ended unexpectedly.".into(),
        },
    };
    tracing::warn!(node_id, failure, "a Discord voice call failed");
    state.send_replace(CallState::Failed(shorten(&failure, MAX_ERROR_CHARS)));
}

/// Logs what the bridge complains about. Returns the line that explains the most.
async fn log(node_id: String, stderr: impl AsyncRead + Unpin) -> Option<String> {
    let mut lines = BufReader::new(stderr).lines();
    let mut problem = None;
    while let Ok(Some(line)) = lines.next_line().await {
        tracing::debug!(node_id, line, "Discord voice bridge");
        // Node.js ends a crash with a stack trace and its version.
        if problem.is_none() || line.contains("Error:") {
            problem = Some(line);
        }
    }
    problem
}

// ---- speech recognition ----

/// The text of a recording, from this server's own API.
pub(crate) async fn transcribe(
    core: &Core,
    audio: &[u8],
    mime_type: &str,
) -> Result<String, String> {
    transcribe_at(&local_url(core.address()), &core.token, audio, mime_type).await
}

async fn transcribe_at(
    url: &str,
    token: &str,
    audio: &[u8],
    mime_type: &str,
) -> Result<String, String> {
    // This machine is never reached through a proxy.
    let client = Client::builder().no_proxy().timeout(TRANSCRIBE_TIMEOUT).build();
    let request = client
        .map_err(|e| e.to_string())?
        .post(format!("{url}/api/v1/voice/transcribe"))
        .bearer_auth(token)
        .json(&json!({"audio_base64": STANDARD.encode(audio), "mime_type": mime_type}));
    let reply = request.send().await.map_err(|e| e.without_url().to_string())?;
    let status = reply.status();
    let body: Value = reply.json().await.unwrap_or_default();
    if !status.is_success() {
        let reason = body["error"].as_str().map(str::to_owned);
        return Err(reason.unwrap_or_else(|| format!("speech recognition failed ({status})")));
    }
    match body["text"].as_str().map(str::trim) {
        Some(text) if !text.is_empty() => Ok(text.to_owned()),
        _ => Err("no speech was recognized".into()),
    }
}

// ---- routes ----

/// Relative to `/api/v1`.
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/integrations/discord/{node_id}/voice/status", get(get_status))
        .route("/integrations/discord/{node_id}/voice/join", post(post_join))
        .route("/integrations/discord/{node_id}/voice/leave", post(post_leave))
}

async fn get_status(
    State(core): State<AppState>,
    UrlPath(node_id): UrlPath<String>,
) -> Result<Json<VoiceStatus>> {
    core.store.node(&node_id).await?;
    Ok(Json(status(&core, &node_id)))
}

async fn post_join(
    State(core): State<AppState>,
    UrlPath(node_id): UrlPath<String>,
    Json(body): Json<JoinVoice>,
) -> Result<Json<VoiceStatus>> {
    Ok(Json(join(&core, &node_id, body).await?))
}

async fn post_leave(
    State(core): State<AppState>,
    UrlPath(node_id): UrlPath<String>,
) -> Result<Json<VoiceStatus>> {
    core.store.node(&node_id).await?;
    leave(&core, &node_id).await;
    Ok(Json(status(&core, &node_id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;

    #[tokio::test]
    async fn recordings_are_transcribed_by_the_api() {
        async fn voice(headers: HeaderMap, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
            assert_eq!(headers["authorization"], "Bearer secret");
            assert_eq!(body["mime_type"], "audio/ogg");
            match body["audio_base64"].as_str().unwrap() {
                "aGk=" => (StatusCode::OK, Json(json!({"text": " 안녕 ", "backend": "test"}))),
                "IA==" => (StatusCode::OK, Json(json!({"text": " ", "backend": "test"}))),
                _ => (StatusCode::BAD_GATEWAY, Json(json!({"error": "no model"}))),
            }
        }
        let app = Router::new().route("/api/v1/voice/transcribe", post(voice));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let text = async |audio| transcribe_at(&url, "secret", audio, "audio/ogg").await;
        assert_eq!(text(b"hi").await.unwrap(), "안녕");
        assert_eq!(text(b" ").await.unwrap_err(), "no speech was recognized");
        assert_eq!(text(b"?").await.unwrap_err(), "no model");
    }

    #[tokio::test]
    async fn the_bridge_is_unpacked() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("bridge");
        unpack(&dir).await.unwrap();
        std::fs::write(dir.join("index.mjs"), "old").unwrap();
        unpack(&dir).await.unwrap();
        for (name, content) in BRIDGE_FILES {
            assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), content);
        }
        assert!(!is_installed(&dir));
    }

    #[test]
    fn ids_are_numbers() {
        assert_eq!(snowflake("guild_id", " 42 ").unwrap(), "42");
        for bad in ["", "abc", "-1", "123456789012345678901"] {
            assert!(snowflake("guild_id", bad).is_err(), "{bad}");
        }
    }
}
