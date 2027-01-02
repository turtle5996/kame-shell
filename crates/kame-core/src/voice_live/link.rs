//! The connection to the backend.

use super::dialect::{Action, Dialect};
use futures::{SinkExt, StreamExt};
use kame_protocol::LiveClientMsg;
use serde_json::Value;
use std::time::Duration;
use tokio::{
    net::TcpStream,
    time::{timeout, Instant},
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{self, handshake::client::Request, Message as Frame},
    MaybeTlsStream, WebSocketStream,
};

pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) type Upstream = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The connection to the backend. A failure is kept for the session to deal
/// with, as it may be resumed on a new connection.
pub(super) struct Link {
    service: &'static str,
    pub(super) socket: Upstream,
    pub(super) lost: Option<String>,
    /// When input was last sent.
    pub(super) sent_at: Instant,
}

impl Link {
    pub(super) async fn open(service: &'static str, request: Request) -> Result<Self, String> {
        let (socket, _) = timeout(CONNECT_TIMEOUT, connect_async(request))
            .await
            .map_err(|_| too_slow(service))?
            .map_err(|error| refused(service, &error))?;
        Ok(Self { service, socket, lost: None, sent_at: Instant::now() })
    }

    pub(super) async fn send(&mut self, event: Value) {
        self.sent_at = Instant::now();
        if self.lost.is_none() {
            self.lost = send(&mut self.socket, self.service, event).await.err();
        }
    }

    pub(super) async fn send_all(&mut self, events: Vec<Value>) {
        for event in events {
            self.send(event).await;
        }
    }

    /// Has the model hear something as if it was typed. `failure` is for the log.
    pub(super) async fn inject(&mut self, dialect: &mut dyn Dialect, text: String, failure: &str) {
        match dialect.on_client(LiveClientMsg::Text { text }) {
            Ok(events) => self.send_all(events).await,
            Err(error) => tracing::warn!(%error, "{failure}"),
        }
    }
}

/// A new connection that goes on with the session, once its setup is accepted.
pub(super) async fn resume(
    service: &str,
    request: Request,
    dialect: &mut dyn Dialect,
    instructions: &str,
    spectator: bool,
    remember: impl Fn(&dyn Dialect),
) -> Result<Upstream, String> {
    let attempt = async {
        let (mut upstream, _) =
            connect_async(request).await.map_err(|error| refused(service, &error))?;
        send(&mut upstream, service, dialect.setup(instructions, spectator)).await?;
        loop {
            let frame = upstream.next().await;
            let Some(event) = parse(service, frame)? else { continue };
            let actions = dialect.on_server(&event);
            remember(dialect);
            for action in actions {
                match action {
                    Action::Ready => return Ok(upstream),
                    Action::Fail(message) => return Err(format!("{service}: {message}")),
                    _ => {}
                }
            }
        }
    };
    timeout(CONNECT_TIMEOUT, attempt).await.map_err(|_| too_slow(service))?
}

async fn send(upstream: &mut Upstream, service: &str, event: Value) -> Result<(), String> {
    match upstream.send(Frame::text(event.to_string())).await {
        Ok(()) => Ok(()),
        // It may have said why before it hung up.
        Err(error) => loop {
            match timeout(Duration::from_secs(1), upstream.next()).await {
                Ok(Some(Ok(Frame::Close(reason)))) => break Err(closed(service, reason.as_ref())),
                Ok(Some(Ok(_))) => {}
                _ => break Err(format!("{service} 연결이 끊어졌습니다: {error}")),
            }
        },
    }
}

/// The event in a frame, if there is one. Gemini sends its JSON as binary.
pub(super) fn parse(
    service: &str,
    frame: Option<Result<Frame, tungstenite::Error>>,
) -> Result<Option<Value>, String> {
    match frame {
        Some(Ok(Frame::Close(reason))) => Err(closed(service, reason.as_ref())),
        Some(Ok(frame @ (Frame::Text(_) | Frame::Binary(_)))) => {
            Ok(serde_json::from_slice(&frame.into_data()).ok())
        }
        Some(Ok(_)) => Ok(None),
        Some(Err(error)) => Err(format!("{service} 연결이 끊어졌습니다: {error}")),
        None => Err(closed(service, None)),
    }
}

pub(super) fn too_slow(service: &str) -> String {
    format!("{service}이(가) 제때 응답하지 않았습니다.")
}

fn closed(service: &str, reason: Option<&tungstenite::protocol::CloseFrame>) -> String {
    match reason.filter(|r| !r.reason.is_empty()) {
        Some(reason) => format!("{service}이(가) 연결을 닫았습니다: {}", reason.reason),
        None => format!("{service}이(가) 연결을 닫았습니다."),
    }
}

/// Why there is no connection. The address is left out, as it can have the key.
fn refused(service: &str, error: &tungstenite::Error) -> String {
    let tungstenite::Error::Http(response) = error else {
        return format!("{service}에 연결할 수 없습니다: {error}");
    };
    let body = response.body().as_deref().unwrap_or_default();
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    let detail = body["error"]["message"].as_str().unwrap_or_default();
    let status = response.status();
    format!("{service}이(가) 연결을 거부했습니다: {status} {detail}").trim_end().to_owned()
}
