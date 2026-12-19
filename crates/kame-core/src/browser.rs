//! The headless browser with which AIs test web apps on this machine. It
//! announces what it does as `browser.updated` by itself.

use crate::{
    error::{AppError, Result},
    AppState,
};
use axum::{
    extract::{
        ws::{Message as Frame, WebSocket, WebSocketUpgrade},
        State,
    },
    http::StatusCode,
    response::Response,
    routing::{get, post},
    Json, Router,
};
use kame_browser::{BrowserError, BrowserFrame, ViewportChange};
use kame_protocol::*;
use std::sync::Arc;
use tokio::sync::watch;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/browser/state", get(state))
        .route("/browser/open", post(open))
        .route("/browser/screenshot", post(screenshot))
        .route("/browser/click", post(click))
        .route("/browser/click-at", post(click_at))
        .route("/browser/scroll", post(scroll))
        .route("/browser/key", post(key))
        .route("/browser/type", post(type_text))
        .route("/browser/eval", post(eval))
        .route("/browser/console", get(console))
        .route("/browser/close", post(close))
}

async fn state(State(core): State<AppState>) -> Json<BrowserState> {
    Json(core.browser.state())
}

async fn open(
    State(core): State<AppState>,
    Json(body): Json<BrowserOpenRequest>,
) -> Result<Json<BrowserState>> {
    let BrowserOpenRequest { url, width, height, mobile } = body;
    Ok(Json(core.browser.open(&url, ViewportChange { width, height, mobile }).await?))
}

/// The body is optional.
async fn screenshot(
    State(core): State<AppState>,
    body: Option<Json<BrowserScreenshotRequest>>,
) -> Result<Json<BrowserScreenshotResponse>> {
    let Json(BrowserScreenshotRequest { full_page, width, height, mobile }) =
        body.unwrap_or_default();
    let viewport = ViewportChange { width, height, mobile };
    Ok(Json(core.browser.screenshot(full_page, viewport).await?))
}

async fn click(
    State(core): State<AppState>,
    Json(body): Json<BrowserClickRequest>,
) -> Result<Json<BrowserState>> {
    Ok(Json(core.browser.click(&body.selector).await?))
}

async fn click_at(
    State(core): State<AppState>,
    Json(body): Json<BrowserClickAtRequest>,
) -> Result<Json<BrowserState>> {
    Ok(Json(core.browser.click_at(body.x, body.y, body.button.as_deref()).await?))
}

async fn scroll(
    State(core): State<AppState>,
    Json(body): Json<BrowserScrollRequest>,
) -> Result<Json<BrowserState>> {
    let BrowserScrollRequest { x, y, delta_x, delta_y } = body;
    Ok(Json(core.browser.scroll(x, y, delta_x.unwrap_or(0.0), delta_y).await?))
}

async fn key(
    State(core): State<AppState>,
    Json(body): Json<BrowserKeyRequest>,
) -> Result<Json<BrowserState>> {
    Ok(Json(core.browser.send_key(body.key.as_deref(), body.text.as_deref()).await?))
}

async fn type_text(
    State(core): State<AppState>,
    Json(body): Json<BrowserTypeRequest>,
) -> Result<Json<BrowserState>> {
    Ok(Json(core.browser.type_text(&body.selector, &body.text).await?))
}

async fn eval(
    State(core): State<AppState>,
    Json(body): Json<BrowserEvalRequest>,
) -> Result<Json<BrowserEvalResponse>> {
    Ok(Json(BrowserEvalResponse { result: core.browser.eval(&body.js).await? }))
}

async fn console(State(core): State<AppState>) -> Json<Vec<BrowserConsoleEntry>> {
    Json(core.browser.console_logs())
}

async fn close(State(core): State<AppState>) -> Json<BrowserState> {
    Json(core.browser.close().await)
}

/// `/ws/browser`: the page as it is repainted, each frame one binary message
/// with the JPEG, and `{"type":"closed"}` while the browser is not running.
/// Starts with what is there now.
pub async fn connect(State(core): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    // Clients only ever send control frames; input goes through the routes above.
    let frames = core.browser.frames();
    upgrade.max_message_size(4096).on_upgrade(move |socket| push_frames(frames, socket))
}

async fn push_frames(
    mut frames: watch::Receiver<Option<Arc<BrowserFrame>>>,
    mut socket: WebSocket,
) {
    frames.mark_changed();
    loop {
        tokio::select! {
            changed = frames.changed() => {
                if changed.is_err() {
                    return;
                }
                // Frames that came while the last one was sent are skipped.
                let message = match frames.borrow_and_update().clone() {
                    Some(frame) => Frame::binary(frame.jpeg.clone()),
                    None => Frame::text(r#"{"type":"closed"}"#),
                };
                if socket.send(message).await.is_err() {
                    return;
                }
            }
            frame = socket.recv() => match frame {
                Some(Ok(Frame::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
        }
    }
}

impl From<BrowserError> for AppError {
    fn from(error: BrowserError) -> Self {
        let status = match &error {
            BrowserError::Invalid(_) => StatusCode::BAD_REQUEST,
            BrowserError::NotOpen => StatusCode::CONFLICT,
            BrowserError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            BrowserError::Element { .. } | BrowserError::Script(_) => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            BrowserError::NotInstalled | BrowserError::BadPath(_) => StatusCode::NOT_IMPLEMENTED,
            BrowserError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
            BrowserError::Launch(_)
            | BrowserError::Navigation { .. }
            | BrowserError::Gone
            | BrowserError::Protocol(_)
            | BrowserError::Io(_) => StatusCode::BAD_GATEWAY,
        };
        Self::new(status, error.to_string())
    }
}
