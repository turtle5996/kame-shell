//! A minimal Chrome DevTools Protocol client: JSON-RPC over one WebSocket.

use crate::{BrowserError, Result};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{collections::HashMap, time::Duration};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
};

/// Screenshots arrive as one frame, for which the default limit is too small.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;

type Reply = oneshot::Sender<std::result::Result<Value, String>>;

struct Command {
    session: Option<String>,
    method: &'static str,
    params: Value,
    reply: Option<Reply>,
}

/// The connection closes when this is dropped.
pub(crate) struct Cdp {
    commands: mpsc::UnboundedSender<Command>,
}

/// A command with which an event is answered, in the session it came from.
pub(crate) type Answer = Option<(&'static str, Value)>;

impl Cdp {
    /// `on_event` gets each event's method and parameters, and is dropped when
    /// the connection ends.
    pub async fn connect(
        url: &str,
        mut on_event: impl FnMut(&str, &Value) -> Answer + Send + 'static,
    ) -> Result<Self> {
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let (mut ws, _) = connect_async_with_config(url, Some(config), true)
            .await
            .map_err(|e| BrowserError::Launch(format!("cannot connect to it: {e}")))?;
        let (commands, mut queue) = mpsc::unbounded_channel::<Command>();
        tokio::spawn(async move {
            let mut pending: HashMap<u64, Reply> = HashMap::new();
            let mut last_id = 0;
            loop {
                let command = tokio::select! {
                    command = queue.recv() => match command {
                        Some(command) => command,
                        None => break,
                    },
                    frame = ws.next() => {
                        let text = match frame {
                            Some(Ok(Message::Text(text))) => text,
                            Some(Ok(_)) => continue,
                            Some(Err(error)) => {
                                tracing::debug!(%error, "browser connection failed");
                                break;
                            }
                            None => break,
                        };
                        match parse(&text) {
                            Some(Incoming::Response { id, result }) => {
                                if let Some(reply) = pending.remove(&id) {
                                    // Whoever asked may have given up.
                                    let _ = reply.send(result);
                                }
                                continue;
                            }
                            Some(Incoming::Event { session, method, params }) => {
                                let Some((method, params)) = on_event(&method, &params) else {
                                    continue;
                                };
                                Command { session, method, params, reply: None }
                            }
                            None => continue,
                        }
                    }
                };
                last_id += 1;
                let text = request(last_id, command.session, command.method, command.params);
                if let Some(reply) = command.reply {
                    pending.insert(last_id, reply);
                }
                if ws.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
        });
        Ok(Self { commands })
    }

    pub async fn call(
        &self,
        session: Option<&str>,
        method: &'static str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        let (reply, result) = oneshot::channel();
        let session = session.map(str::to_owned);
        self.commands
            .send(Command { session, method, params, reply: Some(reply) })
            .map_err(|_| BrowserError::Gone)?;
        match tokio::time::timeout(timeout, result).await {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(message))) => Err(BrowserError::Protocol(message)),
            Ok(Err(_)) => Err(BrowserError::Gone),
            Err(_) => Err(BrowserError::Timeout(timeout)),
        }
    }
}

fn request(id: u64, session: Option<String>, method: &str, params: Value) -> String {
    let mut request = json!({"id": id, "method": method, "params": params});
    if let Some(session) = session {
        request["sessionId"] = session.into();
    }
    request.to_string()
}

#[derive(Debug, PartialEq)]
enum Incoming {
    Response { id: u64, result: std::result::Result<Value, String> },
    Event { session: Option<String>, method: String, params: Value },
}

fn parse(text: &str) -> Option<Incoming> {
    let mut message: Value = serde_json::from_str(text).ok()?;
    if let Some(id) = message["id"].as_u64() {
        let result = match message.get("error") {
            Some(error) => Err(error["message"].as_str().unwrap_or("unknown error").to_owned()),
            None => Ok(message["result"].take()),
        };
        return Some(Incoming::Response { id, result });
    }
    Some(Incoming::Event {
        session: message["sessionId"].as_str().map(str::to_owned),
        method: message["method"].as_str()?.to_owned(),
        params: message["params"].take(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc as std_mpsc;
    use tokio::net::TcpListener;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn framing() {
        let text = request(7, Some("S".into()), "Page.navigate", json!({"url": "http://한글"}));
        let sent: Value = serde_json::from_str(&text).unwrap();
        let expected = json!({"id": 7, "sessionId": "S", "method": "Page.navigate",
            "params": {"url": "http://한글"}});
        assert_eq!(sent, expected);
        assert!(!request(1, None, "Browser.close", json!({})).contains("sessionId"));

        let response = |id, result| Some(Incoming::Response { id, result });
        assert_eq!(parse(r#"{"id":1,"result":{"a":2}}"#), response(1, Ok(json!({"a": 2}))));
        assert_eq!(
            parse(r#"{"id":2,"error":{"code":-32000,"message":"nope"}}"#),
            response(2, Err("nope".into()))
        );
        let event = Incoming::Event {
            session: Some("S".into()),
            method: "Page.loadEventFired".into(),
            params: json!({"timestamp": 1}),
        };
        let text = r#"{"method":"Page.loadEventFired","params":{"timestamp":1},"sessionId":"S"}"#;
        assert_eq!(parse(text), Some(event));
        assert_eq!(parse("nonsense"), None);
        assert_eq!(parse("{}"), None);
    }

    /// Replies arrive out of order, between events, and not at all.
    #[tokio::test]
    async fn matches_replies_to_calls() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let mut received: Vec<Value> = Vec::new();
            while received.len() < 3 {
                let frame = ws.next().await.unwrap().unwrap();
                received.push(serde_json::from_str(frame.to_text().unwrap()).unwrap());
            }
            let event = json!({"method": "Dialog", "params": {"n": 1}, "sessionId": "S"});
            ws.send(Message::text(event.to_string())).await.unwrap();
            for request in received[..2].iter().rev() {
                let reply = json!({"id": request["id"], "result": request["method"]});
                ws.send(Message::text(reply.to_string())).await.unwrap();
            }
            let answer = ws.next().await.unwrap().unwrap();
            serde_json::from_str::<Value>(answer.to_text().unwrap()).unwrap()
        });

        let (dropped, closed) = std_mpsc::channel::<()>();
        let on_event = move |method: &str, params: &Value| {
            let _alive = &dropped;
            assert_eq!((method, &params["n"]), ("Dialog", &json!(1)));
            Some(("Accept", json!({})))
        };
        let cdp = Cdp::connect(&url, on_event).await.unwrap();
        let (a, b, c) = tokio::join!(
            cdp.call(None, "A", json!({}), SECOND),
            cdp.call(Some("S"), "B", json!({}), SECOND),
            cdp.call(None, "C", json!({}), SECOND),
        );
        assert_eq!((a.unwrap(), b.unwrap()), (json!("A"), json!("B")));
        assert!(matches!(c, Err(BrowserError::Gone)), "{c:?}");
        let answer = server.await.unwrap();
        assert_eq!((&answer["method"], &answer["sessionId"]), (&json!("Accept"), &json!("S")));

        let after = cdp.call(None, "D", json!({}), SECOND).await;
        assert!(matches!(after, Err(BrowserError::Gone)));
        assert_eq!(closed.try_recv(), Err(std_mpsc::TryRecvError::Disconnected));
    }
}
