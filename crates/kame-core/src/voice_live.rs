//! Talking with an AI in real time on `/ws/voice/live`. Audio goes through this
//! server to the model and back, which keeps the API key here and lets the model
//! use the other machines.

mod calls;
mod catalog;
mod client;
mod converse;
mod dialect;
mod expressions;
pub(crate) mod fast_cu;
pub(crate) mod gemini;
mod instructions;
mod link;
pub(crate) mod music;
mod notes;
mod openai;
mod session;
mod speaker;
#[cfg(test)]
mod tests;
mod tools;

pub(crate) use calls::LiveSessionStore;
pub(crate) use tools::{plain_key, voice_session, COMPUTER_TASK_TAG, COMPUTER_THREAD_PREFIX};

use crate::{error::AppError, voice, voice_live_log::CallLog, AppState};
use axum::{
    extract::{
        ws::{Message as ClientFrame, WebSocket as ClientSocket, WebSocketUpgrade},
        Query, State,
    },
    response::Response,
};
use calls::Seat;
use client::WebSocket;
use converse::converse;
use expressions::parse_expressions;
use instructions::instructions;
use kame_protocol::{LiveFileItem, LiveServerMsg};
use serde::Deserialize;
use session::Session;
use speaker::Speaker;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};

pub(crate) const LIVE_BACKENDS: [&str; 3] = ["off", "gemini_live", "openai_realtime"];
pub(crate) const LIVE_OUTPUTS: [&str; 2] = ["model", "tts"];
/// How long a new call waits for a parked one to end.
const PARKED_END_WAIT: Duration = Duration::from_secs(2);
/// Clients may send up to 4 MiB images base64-encoded (~5.6 MiB JSON).
const MAX_CLIENT_MESSAGE: usize = 8 * 1024 * 1024;
/// What the model gets to read out or sum up.
/// Kept short: all of it stays in the context of the call, which is paid for.
const MAX_ANSWER_BYTES: usize = 1500;
const MAX_SUMMARY_CHARS: usize = 200;

/// An image read from the Live Box that should be shown to the live model.
#[derive(Debug, Clone)]
pub(crate) struct PendingLiveImage {
    pub mime_type: String,
    pub data: String,
    pub name: Option<String>,
}

/// Context passed when opening `/ws/voice/live` plus saved computer-use defaults.
#[derive(Debug, Clone, Default)]
pub(crate) struct LiveContext {
    pub spectator: bool,
    /// `true` when the connected client can run local hands-free Direct Computer Use.
    pub direct_cu_supported: bool,
    // Copied when a tool starts, so later speech cannot authorize a queued call.
    last_user: Option<std::time::Instant>,
    pub active_node_id: Option<String>,
    /// The node of the machine the user is on, as far as the client knows it.
    pub device_node_id: Option<String>,
    /// Workers this call started, whose end is reported back into the call.
    pub started_workers: Arc<Mutex<HashSet<String>>>,
    /// Files the AI put into the Live Box, which the client is yet to be told of.
    pub shared_files: Arc<Mutex<Vec<LiveFileItem>>>,
    /// Images read from the Live Box or captured by quick actions that are yet to be forwarded to the live model.
    pub pending_images: Arc<Mutex<Vec<PendingLiveImage>>>,
    /// Only one live input at a time. Never queue clicks against an outdated screen.
    quick: Arc<tokio::sync::Mutex<HashMap<String, fast_cu::QuickState>>>,
    pub active_project_id: Option<String>,
    pub avatar_expressions: Vec<String>,
    pub avatar_kind: Option<String>,
    pub computer_use_ai: Option<String>,
    pub computer_use_model: Option<String>,
    pub computer_use_effort: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct LiveQuery {
    pub spectator: Option<String>,
    /// `1` if the client can enable local hands-free Direct Computer Use mode.
    pub direct_cu: Option<String>,
    pub node_id: Option<String>,
    /// The node of the device the client runs on.
    pub device_node_id: Option<String>,
    pub project_id: Option<String>,
    /// `1` if the client can play `speech` messages, so TTS may be used.
    pub speech: Option<String>,
    /// JSON array (or comma-separated list) of expression names supported by the active Live2D model.
    pub expressions: Option<String>,
    /// `live2d` or `image` if the user sees such a character.
    pub avatar_kind: Option<String>,
    /// Kept by the client over reconnects, to get back into the same call.
    pub call_id: Option<String>,
}

/// `GET /ws/voice/live`
pub(crate) async fn connect(
    State(core): State<AppState>,
    Query(query): Query<LiveQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let clean = |v: Option<String>| v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let ctx = LiveContext {
        spectator: matches!(query.spectator.as_deref(), Some("1" | "true")),
        direct_cu_supported: matches!(query.direct_cu.as_deref(), Some("1" | "true")),
        active_node_id: clean(query.node_id),
        device_node_id: clean(query.device_node_id),
        active_project_id: clean(query.project_id),
        avatar_expressions: parse_expressions(query.expressions),
        avatar_kind: clean(query.avatar_kind),
        ..Default::default()
    };
    let speech = query.speech.as_deref() == Some("1");
    let call_id = clean(query.call_id);
    upgrade
        .max_message_size(MAX_CLIENT_MESSAGE)
        .on_upgrade(move |socket| serve_call(core, socket, ctx, speech, call_id))
}

/// Hands the connection to the call it belongs to, or starts one.
async fn serve_call(
    core: AppState,
    mut socket: ClientSocket,
    ctx: LiveContext,
    speech: bool,
    call_id: Option<String>,
) {
    let mut seat = loop {
        match Seat::claim(&core, call_id.as_deref()) {
            Ok(seat) => break seat,
            Err(call) => match call.send(socket).await {
                Ok(()) => return,
                // It ended just now.
                Err(mpsc::error::SendError(back)) => socket = back,
            },
        }
    };
    // They close first, which keeps their latest handle for this call.
    for mut done in core.live_sessions.cancel_parked() {
        let _ = timeout(PARKED_END_WAIT, done.wait_for(|done| *done)).await;
    }
    let mut client = WebSocket::new(socket);
    if let Err(message) = run(&core, &mut client, ctx, speech, &mut seat).await {
        tracing::warn!(message, "live voice ended");
        // Fails if it is the client who is gone.
        client.tell(LiveServerMsg::Error { message }).await;
    }
    drop(seat);
    client.send(ClientFrame::Close(None)).await;
}

async fn run(
    core: &AppState,
    client: &mut WebSocket,
    mut ctx: LiveContext,
    speech: bool,
    seat: &mut Seat,
) -> Result<(), String> {
    let text = |error: AppError| error.message;
    let (settings, keys) = voice::effective_live(core).await.map_err(text)?;
    ctx.computer_use_ai = settings.live_computer_use_ai.clone();
    ctx.computer_use_model = settings.live_computer_use_model.clone();
    ctx.computer_use_effort = settings.live_computer_use_effort.clone();
    let through_tts = speech
        && settings.live_output == "tts"
        && settings.live_backend == gemini::BACKEND
        && settings.tts_backend != "browser";
    let fallback_keys = voice::live_fallback_api_keys(core).await.map_err(text)?;
    let session = Session::new(
        &settings,
        &keys,
        &fallback_keys,
        through_tts,
        ctx.spectator,
        &core.live_sessions,
    )?;
    let speaker = if through_tts {
        // Those of the AI providers: the keys for live calls are only for those.
        let keys = voice::api_keys(core).await.map_err(text)?;
        Speaker::new(settings.clone(), keys, voice::voices_dir(core))
    } else {
        Speaker::default()
    };
    let instructions = instructions(
        core,
        &ctx,
        settings.live_character_name.as_deref(),
        settings.live_character_persona.as_deref(),
        settings.live_character_appearance.as_deref(),
    )
    .await
    .map_err(text)?;
    let mut log = CallLog::new(&core.store.db);
    let result = converse(client, seat, session, speaker, &instructions, &ctx, &mut log).await;
    log.end(result.as_ref().err()).await;
    result
}
