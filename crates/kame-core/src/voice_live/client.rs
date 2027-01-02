//! The client's end of a call.

use super::MAX_SUMMARY_CHARS;
use crate::discord::shorten;
use axum::extract::ws::{Message as ClientFrame, WebSocket as ClientSocket};
use kame_protocol::LiveServerMsg;
use std::time::Duration;
use tokio::time::timeout;

/// A client that takes longer to be sent something is given up.
const CLIENT_SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// The client's end of a call, which is empty while the client is away.
pub(super) struct WebSocket {
    pub(super) socket: Option<ClientSocket>,
    /// The connection failed, which the session has yet to deal with.
    pub(super) broken: bool,
}

impl WebSocket {
    pub(super) fn new(socket: ClientSocket) -> Self {
        Self { socket: Some(socket), broken: false }
    }

    pub(super) async fn recv(&mut self) -> Option<Result<ClientFrame, axum::Error>> {
        match &mut self.socket {
            Some(socket) => socket.recv().await,
            None => std::future::pending().await,
        }
    }

    /// Does nothing while there is no working connection.
    pub(super) async fn send(&mut self, frame: ClientFrame) {
        let Some(socket) = self.socket.as_mut().filter(|_| !self.broken) else { return };
        self.broken = !matches!(timeout(CLIENT_SEND_TIMEOUT, socket.send(frame)).await, Ok(Ok(())));
    }
    /// A failure to deliver is noted, for the session to deal with.
    pub(super) async fn tell(&mut self, message: LiveServerMsg) {
        if let Ok(json) = serde_json::to_string(&message) {
            self.send(ClientFrame::text(json)).await;
        }
    }
}

pub(super) fn tool_running(name: &str) -> LiveServerMsg {
    tool_running_for(name, None)
}

/// Shows where a request goes, so that the user can tell if it is the wrong project.
pub(super) fn tool_running_for(name: &str, target: Option<&str>) -> LiveServerMsg {
    let summary = target.map(|target| shorten(&format!("{target}에 요청 중…"), MAX_SUMMARY_CHARS));
    LiveServerMsg::ToolStatus { name: name.into(), status: "running".into(), summary }
}

pub(super) fn tool_done(name: &str, summary: &str) -> LiveServerMsg {
    LiveServerMsg::ToolStatus {
        name: name.into(),
        status: "done".into(),
        summary: Some(shorten(summary, MAX_SUMMARY_CHARS)),
    }
}
