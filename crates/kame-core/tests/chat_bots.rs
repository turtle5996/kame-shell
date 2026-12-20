//! Telegram and Slack bindings over real HTTP, with a scripted AI and stand-ins
//! for their APIs.

use async_trait::async_trait;
use axum::{
    extract::{Request, State},
    http::StatusCode as Status,
    routing::any,
    Json, Router,
};
use kame_ai::{AiProvider, ProviderFactory, ProviderSettings};
use kame_core::Core;
use kame_node::{ComputerUseDriver, Machine};
use kame_protocol::*;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, sync::mpsc};

const TOKEN: &str = "test-token";
const TG: &str = "123456:telegram-token-0123456789-abcd";
const XOXB: &str = "xoxb-slack-bot-token-0123456789-abcd";
const XAPP: &str = "xapp-1-slack-app-token-0123456789-abcd";

struct FakeAi(AiProfile);
#[async_trait]
impl AiProvider for FakeAi {
    fn backend_type(&self) -> BackendType {
        self.0.backend_type
    }
    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> anyhow::Result<TokenUsageRecord> {
        let prompt = &req.messages.last().unwrap().content;
        if prompt == "fail" {
            anyhow::bail!("backend exploded");
        }
        if prompt == "slow" {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let text = if prompt == "long" { "x".repeat(4000) } else { format!("echo:{prompt}") };
        tx.send(StreamEvent::Delta { text }).await?;
        Ok(TokenUsageRecord {
            backend_type: self.0.backend_type,
            provider: self.0.provider,
            model: req.model,
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost_usd: 0.0,
        })
    }
}

struct FakeFactory;
impl ProviderFactory for FakeFactory {
    fn create(&self, p: &AiProfile, _: &ProviderSettings) -> anyhow::Result<Arc<dyn AiProvider>> {
        Ok(Arc::new(FakeAi(p.clone())))
    }
    fn detect_binary(&self, provider: Provider) -> Option<std::path::PathBuf> {
        (provider == Provider::ClaudeCli).then(|| "/fake/bin".into())
    }
}

struct NoDesktop;
#[async_trait]
impl ComputerUseDriver for NoDesktop {}

/// What was asked: method and path, authorization, body.
type Requests = Arc<Mutex<Vec<(String, String, Value)>>>;

async fn stand_in(State(seen): State<Requests>, request: Request) -> (Status, Json<Value>) {
    let what = format!("{} {}", request.method(), request.uri().path());
    let auth = request.headers().get("authorization").map(|v| v.to_str().unwrap().to_owned());
    let body = axum::body::to_bytes(request.into_body(), 1 << 20).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    let auth = auth.unwrap_or_default();
    let ok = |result: Value| (Status::OK, Json(json!({"ok": true, "result": result})));
    let slack = |extra: Value| {
        let mut reply = json!({"ok": true});
        reply.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        (Status::OK, Json(reply))
    };
    let tg = format!("POST /bot{TG}");
    match what.strip_prefix(&tg) {
        Some("/getMe") => {
            return record(&seen, what, auth, body, ok(json!({"username": "kamebot"})))
        }
        Some("/getUpdates") => {
            // One question, then nothing.
            let first = seen.lock().unwrap().iter().all(|(w, ..)| !w.ends_with("/getUpdates"));
            let updates = if first {
                json!([
                    {"update_id": 1, "message": {"message_id": 9, "text": "gd",
                        "chat": {"id": 42}, "from": {"is_bot": false}}},
                    {"update_id": 2, "message": {"message_id": 10, "text": "other chat",
                        "chat": {"id": 7}, "from": {"is_bot": false}}},
                    {"update_id": 3, "message": {"message_id": 11, "text": "long",
                        "chat": {"id": 42}, "from": {"is_bot": false}}},
                ])
            } else {
                tokio::time::sleep(Duration::from_millis(200)).await;
                json!([])
            };
            return record(&seen, what, auth, body, ok(updates));
        }
        Some("/sendMessage" | "/sendChatAction") => {
            return record(&seen, what, auth, body, ok(json!({"message_id": 1})));
        }
        _ => {}
    }
    let reply = match what.as_str() {
        "POST /auth.test" if auth == format!("Bearer {XOXB}") => {
            slack(json!({"user": "kame", "user_id": "U9"}))
        }
        "POST /apps.connections.open" if auth == format!("Bearer {XAPP}") => {
            slack(json!({"url": "ws://127.0.0.1:1"}))
        }
        "POST /chat.postMessage" if auth == format!("Bearer {XOXB}") => slack(json!({})),
        "POST /auth.test" | "POST /apps.connections.open" => {
            slack(json!({"ok": false, "error": "invalid_auth"}))
        }
        _ => (Status::NOT_FOUND, Json(json!({"ok": false, "description": "Not Found"}))),
    };
    record(&seen, what, auth, body, reply)
}

fn record(
    seen: &Requests,
    what: String,
    auth: String,
    body: Value,
    reply: (Status, Json<Value>),
) -> (Status, Json<Value>) {
    seen.lock().unwrap().push((what, auth, body));
    reply
}

struct Server {
    address: String,
    requests: Requests,
    client: reqwest::Client,
    _dir: tempfile::TempDir,
}

impl Server {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let machine =
            Machine { id: "hub".into(), name: "Hub".into(), os: Os::current(), has_gui: false };
        let core = Core::open_on(
            dir.path(),
            TOKEN.into(),
            Box::new(FakeFactory),
            &machine,
            Box::new(NoDesktop),
        );
        let core = core.await.unwrap();

        let requests = Requests::default();
        let app = Router::new().fallback(any(stand_in)).with_state(requests.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        core.set_telegram_api(&api);
        core.set_slack_api(&api);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(kame_core::serve(listener, core.clone()));
        let client = reqwest::Client::new();
        Self { address, requests, client, _dir: dir }
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let url = format!("http://{}/api/v1{path}", self.address);
        let request = self.client.request(method, url).bearer_auth(TOKEN).json(&body);
        let response = request.send().await.unwrap();
        (response.status(), response.json().await.unwrap_or_default())
    }
    async fn test_binding(&self, platform: &str) -> Value {
        let path = format!("/integrations/{platform}/hub/test");
        let (status, body) = self.call(Method::POST, &path, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }
    /// Waits until a request with this path was seen.
    async fn seen(&self, what: &str, count: usize) -> Vec<(String, String, Value)> {
        for _ in 0..200 {
            let all = self.requests.lock().unwrap().clone();
            let found: Vec<_> = all.into_iter().filter(|(w, ..)| w.ends_with(what)).collect();
            if found.len() >= count {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{what} was not requested {count} times");
    }
}

#[tokio::test]
async fn telegram_bindings_are_saved_masked_and_tested() {
    let server = Server::start().await;
    let path = "/integrations/telegram/hub";
    let put = |body| server.call(Method::PUT, path, body);

    // Enabling needs a token.
    assert_eq!(put(json!({})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(put(json!({"bot_token": "a b"})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(put(json!({"bot_token": TG, "chat_id": "x"})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        server.call(Method::PUT, "/integrations/telegram/nope", json!({"bot_token": TG})).await.0,
        StatusCode::NOT_FOUND
    );

    let (status, saved) = put(json!({"bot_token": TG, "enabled": false})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["has_bot_token"], true);
    assert_eq!(saved["bot_token"], "...abcd");
    assert_eq!(saved["enabled"], false);
    assert!(!saved.to_string().contains("telegram-token"));

    // The masked value sent back changes nothing; an empty chat clears it.
    let (_, again) = put(json!({"bot_token": "...abcd", "chat_id": "-100"})).await;
    assert_eq!(again["chat_id"], "-100");
    let (_, listed) = server.call(Method::GET, "/integrations/telegram", Value::Null).await;
    assert_eq!(listed[0]["bot_token"], "...abcd");
    let test = server.test_binding("telegram").await;
    assert_eq!(test["ok"], true, "{test}");
    let sent = server.seen("/sendMessage", 1).await;
    assert_eq!(sent[0].2["chat_id"], "-100");
    let (_, cleared) = put(json!({"chat_id": ""})).await;
    assert_eq!(cleared["chat_id"], Value::Null);
    let test = server.test_binding("telegram").await;
    assert!(test["message"].as_str().unwrap().contains("@kamebot"), "{test}");

    // A wrong token is reported without being repeated.
    put(json!({"bot_token": "1:wrong-token-wrong-token-wrong"})).await;
    let test = server.test_binding("telegram").await;
    assert_eq!(test["ok"], false);
    assert!(!test.to_string().contains("wrong-token"), "{test}");
}

#[tokio::test]
async fn telegram_bots_answer_in_their_chat() {
    let server = Server::start().await;
    let primary = json!({"ai_profile_id": "claude"});
    server.call(Method::PATCH, "/nodes/hub/primary-ai", primary).await;
    let binding = json!({"bot_token": TG, "chat_id": "42"});
    assert_eq!(
        server.call(Method::PUT, "/integrations/telegram/hub", binding).await.0,
        StatusCode::OK
    );

    let sent = server.seen("/sendMessage", 2).await;
    assert_eq!(sent[0].2["chat_id"], "42");
    assert_eq!(sent[0].2["text"], "echo:gd");
    assert_eq!(sent[0].2["reply_parameters"]["message_id"], 9);
    // The reply of 4000 characters stays within one message.
    assert!(sent[1].2["text"].as_str().unwrap().chars().count() <= 4000);
    let polls = server.seen("/getUpdates", 2).await;
    assert_eq!(polls[0].2["timeout"], 25);
    assert_eq!(polls[1].2["offset"], 4);
    // The chat of another id was not answered.
    let all = server.requests.lock().unwrap().clone();
    assert!(all.iter().all(|(_, _, body)| body["chat_id"] != "7"));
}

#[tokio::test]
async fn slack_bindings_are_saved_masked_and_tested() {
    let server = Server::start().await;
    let path = "/integrations/slack/hub";
    let put = |body| server.call(Method::PUT, path, body);

    // Enabling needs both tokens.
    assert_eq!(put(json!({"bot_token": XOXB})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        put(json!({"bot_token": XOXB, "app_token": "xoxb-no"})).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        put(json!({"bot_token": XOXB, "app_token": XAPP, "channel_id": "c 1"})).await.0,
        StatusCode::BAD_REQUEST
    );

    let (status, saved) =
        put(json!({"bot_token": XOXB, "app_token": XAPP, "channel_id": "C123"})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["has_bot_token"], true);
    assert_eq!(saved["has_app_token"], true);
    assert_eq!(saved["bot_token"], "...abcd");
    assert_eq!(saved["app_token"], "...abcd");
    assert!(!saved.to_string().contains("slack-bot-token"));
    let (_, listed) = server.call(Method::GET, "/integrations/slack", Value::Null).await;
    assert_eq!(listed[0]["channel_id"], "C123");

    let test = server.test_binding("slack").await;
    assert_eq!(test["ok"], true, "{test}");
    let posted = server.seen("/chat.postMessage", 1).await;
    assert_eq!(posted[0].2["channel"], "C123");
    assert_eq!(posted[0].1, format!("Bearer {XOXB}"));

    // A wrong app token is reported without being repeated.
    put(json!({"app_token": "xapp-1-wrong-wrong-wrong-wrong"})).await;
    let test = server.test_binding("slack").await;
    assert_eq!(test["ok"], false);
    assert!(test["message"].as_str().unwrap().contains("invalid_auth"), "{test}");
    assert!(!test.to_string().contains("xapp-1-wrong"), "{test}");

    // Disabling and deleting the node's binding with it.
    let (_, off) = put(json!({"enabled": false})).await;
    assert_eq!(off["enabled"], false);
}
