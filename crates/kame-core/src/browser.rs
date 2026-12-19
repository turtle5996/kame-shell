//! The headless browser with which AIs test web apps on this machine. It
//! announces what it does as `browser.updated` by itself. The app reaches the
//! browser of another node through `/nodes/{id}/browser/...`.

use crate::{
    error::{AppError, Result},
    remote::{self, Remote},
    remote_exec::ACTION_TIMEOUT,
    AppState,
};
use axum::{
    body::{Body, Bytes},
    extract::{
        ws::{Message as Frame, WebSocket, WebSocketUpgrade},
        Path, Request, State,
    },
    http::{header::CONTENT_TYPE, HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use kame_browser::{BrowserError, BrowserFrame, ViewportChange};
use kame_protocol::*;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::watch,
    time::{interval, timeout, timeout_at, Instant},
};
use tokio_tungstenite::{connect_async, tungstenite};
use tower::ServiceExt;

/// What the app does with the browser of a node.
const ON_NODES: [&str; 8] =
    ["state", "open", "screenshot", "click-at", "scroll", "key", "console", "close"];
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The node is pinged, and is gone when it does not answer for longer.
const PING_INTERVAL: Duration = Duration::from_secs(30);
const SILENCE_LIMIT: Duration = Duration::from_secs(90);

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
        .route("/nodes/{id}/browser/{action}", get(on_node).post(on_node))
}

/// `/nodes/{id}/browser/{action}`: the route `/browser/{action}` of that node.
async fn on_node(
    State(core): State<AppState>,
    Path((id, action)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response> {
    if !ON_NODES.contains(&action.as_str()) {
        return Err(AppError::new(StatusCode::NOT_FOUND, format!("no browser action '{action}'")));
    }
    let path = format!("/browser/{action}");
    let content_type = headers.get(CONTENT_TYPE);
    let Some(remote) = remote::of(&core, &id).await? else {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(value) = content_type {
            request = request.header(CONTENT_TYPE, value);
        }
        let request = request.body(Body::from(body)).map_err(AppError::internal)?;
        let Ok(response) = routes().with_state(core).oneshot(request).await;
        return Ok(response);
    };
    let mut request = remote.request(method, &path).timeout(ACTION_TIMEOUT);
    if let Some(value) = content_type {
        request = request.header(CONTENT_TYPE, value).body(body);
    }
    Ok(Json(remote.send(request).await?).into_response())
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

/// `/ws/nodes/{id}/browser`: [`connect`] for the browser of that node.
pub async fn connect_node(
    State(core): State<AppState>,
    Path(id): Path<String>,
    upgrade: WebSocketUpgrade,
) -> Response {
    // Problems close the socket: browsers do not show why one was refused.
    upgrade.max_message_size(4096).on_upgrade(move |mut socket| async move {
        let relayed = match remote::of(&core, &id).await {
            Ok(None) => return push_frames(core.browser.frames(), socket).await,
            Ok(Some(remote)) => relay(&remote, &mut socket).await,
            Err(error) => Err(error),
        };
        if let Err(error) = relayed {
            tracing::warn!(%error, node_id = id, "browser frames failed");
        }
        let _ = socket.send(Frame::Close(None)).await;
    })
}

/// Passes on the frames of the node's `/ws/browser`.
async fn relay(remote: &Remote, socket: &mut WebSocket) -> Result<()> {
    use tungstenite::Message;
    let url = remote.socket_url("/ws/browser", &[])?;
    let (mut upstream, _) = timeout(CONNECT_TIMEOUT, connect_async(url.as_str()))
        .await
        .map_err(|_| remote.failed("연결 시간이 초과되었습니다."))?
        .map_err(|error| match error {
            tungstenite::Error::Http(response) => remote.refused(response.status()),
            error => remote.failed(format!("브라우저 화면에 연결할 수 없습니다: {error}")),
        })?;
    let lost = || remote.failed("브라우저 화면 연결이 끊어졌습니다.");
    let mut ping = interval(PING_INTERVAL);
    let mut heard = Instant::now();
    loop {
        tokio::select! {
            frame = timeout_at(heard + SILENCE_LIMIT, upstream.next()) => {
                heard = Instant::now();
                let frame = match frame {
                    Ok(Some(Ok(Message::Binary(jpeg)))) => Frame::Binary(jpeg),
                    Ok(Some(Ok(Message::Text(text)))) => Frame::text(text.as_str()),
                    Ok(Some(Ok(Message::Close(_)))) => return Ok(()),
                    Ok(Some(Ok(_))) => continue,
                    Ok(Some(Err(_)) | None) | Err(_) => return Err(lost()),
                };
                if socket.send(frame).await.is_err() {
                    return Ok(());
                }
            }
            _ = ping.tick() => {
                if upstream.send(Message::Ping(Default::default())).await.is_err() {
                    return Err(lost());
                }
            }
            frame = socket.recv() => match frame {
                Some(Ok(Frame::Close(_)) | Err(_)) | None => {
                    let _ = upstream.close(None).await;
                    return Ok(());
                }
                Some(Ok(_)) => {}
            },
        }
    }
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
