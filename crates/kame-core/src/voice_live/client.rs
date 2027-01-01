//! The client's end of a call.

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
}

/// A failure to deliver is noted in `client`, for the session to deal with.
pub(super) async fn tell(client: &mut WebSocket, message: LiveServerMsg) -> Result<(), axum::Error> {
    let json = serde_json::to_string(&message).map_err(axum::Error::new)?;
    client.send(ClientFrame::text(json)).await;
    Ok(())
}
