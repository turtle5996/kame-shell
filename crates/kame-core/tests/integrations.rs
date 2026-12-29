//! Discord bindings and automations over real HTTP, with a scripted AI and a
//! stand-in for Discord's API.

use async_trait::async_trait;
use axum::{
    extract::{Request, State},
    http::StatusCode as Status,
    routing::any,
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use kame_ai::{AiProvider, ProviderFactory, ProviderSettings};
use kame_core::{AppState, Core};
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
const BOT: &str = "bot-token-0123456789-abcd";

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

/// What Discord was asked: method and path, authorization, body.
type Requests = Arc<Mutex<Vec<(String, String, Value)>>>;

/// Also knows the address of the stand-in for the Gateway.
type Discord = (Requests, String);

async fn discord(
    State((seen, gateway)): State<Discord>,
    request: Request,
) -> (Status, Json<Value>) {
    let what = format!("{} {}", request.method(), request.uri().path());
    let auth = request.headers().get("authorization").map(|v| v.to_str().unwrap().to_owned());
    let auth = auth.unwrap_or_default();
    // Bots connect by themselves, so this is not part of what tests look at.
    if what == "GET /gateway/bot" {
        return if auth == format!("Bot {BOT}") {
            (Status::OK, Json(json!({"url": gateway})))
        } else {
            (Status::UNAUTHORIZED, Json(json!({"message": "401: Unauthorized"})))
        };
    }
    if what == "GET /cdn/a.txt" {
        assert_eq!(auth, "");
        return (Status::OK, Json(json!("file")));
    }
    let body = axum::body::to_bytes(request.into_body(), 1 << 20).await.unwrap();
    seen.lock().unwrap().push((
        what.clone(),
        auth.clone(),
        serde_json::from_slice(&body).unwrap_or_default(),
    ));
    let bot = auth == format!("Bot {BOT}");
    match what.as_str() {
        "POST /webhooks/1/good-webhook-token-wxyz" => (Status::NO_CONTENT, Json(Value::Null)),
        "GET /users/@me" if bot => (Status::OK, Json(json!({"id": "9", "username": "kame"}))),
        "POST /channels/42/messages" if bot => (Status::OK, Json(json!({"id": "m"}))),
        "POST /channels/42/typing" | "POST /channels/7/typing" if bot => {
            (Status::NO_CONTENT, Json(Value::Null))
        }
        "GET /guilds/1/voice-states/5" if bot => (Status::OK, Json(json!({"channel_id": "77"}))),
        "POST /channels/7/messages" if bot => (Status::OK, Json(json!({"id": "m"}))),
        "GET /users/@me" => (Status::UNAUTHORIZED, Json(json!({"message": "401: Unauthorized"}))),
        _ => (Status::NOT_FOUND, Json(json!({"message": "Unknown"}))),
    }
}

struct Server {
    core: AppState,
    address: String,
    discord: String,
    requests: Requests,
    gateway: TcpListener,
    client: reqwest::Client,
    _dir: tempfile::TempDir,
}

async fn serve(core: AppState) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(kame_core::serve(listener, core));
    address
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
        let gateway = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let state = (requests.clone(), format!("ws://{}", gateway.local_addr().unwrap()));
        let app = Router::new().fallback(any(discord)).with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let discord = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        core.set_discord_api(&discord);

        let address = serve(core.clone()).await;
        let client = reqwest::Client::new();
        Self { core, address, discord, requests, gateway, client, _dir: dir }
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let url = format!("http://{}/api/v1{path}", self.address);
        let request = self.client.request(method, url).bearer_auth(TOKEN).json(&body);
        let response = request.send().await.unwrap();
        (response.status(), response.json().await.unwrap_or_default())
    }
    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call(Method::GET, path, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }
    async fn bind(&self, body: Value) -> (StatusCode, Value) {
        self.call(Method::PUT, "/integrations/discord/hub", body).await
    }
    async fn test_binding(&self) -> Value {
        let path = "/integrations/discord/hub/test";
        let (status, body) = self.call(Method::POST, path, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn automation(&self, extra: Value) -> (StatusCode, Value) {
        let mut body = json!({
            "name": "Report", "ai_profile_id": "claude", "trigger_type": "webhook", "prompt": "hi",
        });
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        self.call(Method::POST, "/automations", body).await
    }
    async fn create(&self, extra: Value) -> String {
        let (status, body) = self.automation(extra).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["id"].as_str().unwrap().to_owned()
    }
    /// Without a token, like another service.
    async fn hook(&self, id: &str) -> (StatusCode, Value) {
        let url = format!("http://{}/hooks/{id}", self.address);
        let response = self.client.post(url).send().await.unwrap();
        (response.status(), response.json().await.unwrap())
    }
    /// The latest run, once it has ended.
    async fn finished(&self, id: &str) -> Value {
        for _ in 0..200 {
            let runs = self.get(&format!("/automations/{id}/runs")).await;
            if runs[0].is_object() && runs[0]["status"] != "running" {
                return runs[0].clone();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the run did not end");
    }
    async fn sent(&self, count: usize) -> Vec<(String, String, Value)> {
        for _ in 0..200 {
            if self.requests.lock().unwrap().len() >= count {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let sent = std::mem::take(&mut *self.requests.lock().unwrap());
        assert_eq!(sent.len(), count, "{sent:?}");
        sent
    }
}

#[tokio::test]
async fn discord_webhooks_are_saved_masked_and_used() {
    let server = Server::start().await;
    assert_eq!(server.get("/integrations/discord").await, json!([]));
    let url = format!("{}/webhooks/1/good-webhook-token-wxyz", server.discord);

    for bad in [
        json!({"webhook_url": url}),
        json!({"mode": "webhook"}),
        json!({"mode": "webhook", "webhook_url": "https://example.com/api/webhooks/1/x"}),
        json!({"mode": "bot_token", "bot_token": BOT}),
        json!({"mode": "bot_token", "bot_token": BOT, "channel_id": "../1"}),
    ] {
        assert_eq!(server.bind(bad.clone()).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
    let (status, _) =
        server.call(Method::PUT, "/integrations/discord/nope", json!({"mode": "webhook"})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, saved) = server.bind(json!({"mode": "webhook", "webhook_url": url})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let masked = format!("{}/webhooks/1/...wxyz", server.discord);
    assert_eq!(saved["webhook_url"], masked);
    assert_eq!((&saved["has_webhook"], &saved["has_bot_token"]), (&json!(true), &json!(false)));
    assert_eq!(server.get("/integrations/discord").await, json!([saved]));

    // The masked value sent back by a form does not replace the real one.
    assert_eq!(server.bind(json!({"webhook_url": masked})).await.0, StatusCode::OK);
    let result = server.test_binding().await;
    assert_eq!(result["ok"], true, "{result}");
    let (what, auth, body) = server.sent(1).await.remove(0);
    assert_eq!(what, "POST /webhooks/1/good-webhook-token-wxyz");
    assert_eq!(auth, "");
    assert_eq!(body["username"], "Hub");
    assert_eq!(body["embeds"][0]["color"], 0x34d399);
    assert_eq!(body["allowed_mentions"], json!({"parse": []}));

    // Failures are results, and do not reveal the secret.
    for base in [server.discord.as_str(), "http://127.0.0.1:1"] {
        let url = format!("{base}/webhooks/1/wrong-webhook-token");
        assert_eq!(server.bind(json!({"webhook_url": url})).await.0, StatusCode::OK);
        let result = server.test_binding().await;
        assert_eq!(result["ok"], false);
        assert!(!result.to_string().contains("wrong-webhook-token"), "{result}");
    }

    // Secrets can be removed from a disabled binding only.
    assert_eq!(server.bind(json!({"webhook_url": ""})).await.0, StatusCode::BAD_REQUEST);
    let (_, saved) = server.bind(json!({"webhook_url": "", "enabled": false})).await;
    assert_eq!((&saved["has_webhook"], &saved["enabled"]), (&json!(false), &json!(false)));
}

#[tokio::test]
async fn discord_bots_are_verified_and_post_to_their_channel() {
    let server = Server::start().await;
    let binding = json!({"mode": "bot_token", "bot_token": BOT, "channel_id": "42"});
    let (status, saved) = server.bind(binding).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!((&saved["bot_token"], &saved["channel_id"]), (&json!("...abcd"), &json!("42")));
    assert!(!server.get("/integrations/discord").await.to_string().contains(BOT));

    let result = server.test_binding().await;
    assert_eq!(result, json!({"ok": true, "message": "test message sent as bot kame"}));
    let sent = server.sent(2).await;
    assert_eq!(sent[0].0, "GET /users/@me");
    assert_eq!(sent[1].0, "POST /channels/42/messages");
    assert_eq!(sent[1].1, format!("Bot {BOT}"));
    assert_eq!(sent[1].2["embeds"][0]["author"]["name"], "Hub");

    server.bind(json!({"bot_token": "revoked"})).await;
    let result = server.test_binding().await;
    assert_eq!(result["ok"], false);
    assert!(result["message"].as_str().unwrap().contains("401: Unauthorized"), "{result}");
}

#[tokio::test]
async fn automations_can_be_created_changed_and_deleted() {
    let server = Server::start().await;
    for bad in [
        json!({"name": " "}),
        json!({"prompt": ""}),
        json!({"trigger_type": "cron"}),
        json!({"trigger_type": "cron", "schedule": "whenever"}),
        json!({"trigger_type": "cron", "schedule": "0 0 31 2 *"}),
        json!({"trigger_type": "once", "schedule": "2020-01-01T00:00:00Z"}),
    ] {
        assert_eq!(server.automation(bad.clone()).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }
    for unknown in [json!({"node_id": "nope"}), json!({"ai_profile_id": "nope"})] {
        assert_eq!(server.automation(unknown).await.0, StatusCode::NOT_FOUND);
    }

    let cron = json!({"trigger_type": "cron", "schedule": "0 9 * * 1-5"});
    let (_, created) = server.automation(cron).await;
    assert_eq!((&created["node_id"], &created["enabled"]), (&json!("hub"), &json!(true)));
    assert!(created["next_run_at"].is_string());
    assert_eq!(server.get("/automations").await, json!([created]));

    let path = format!("/automations/{}", created["id"].as_str().unwrap());
    let change = async |body: Value| server.call(Method::PATCH, &path, body).await;
    let (_, renamed) = change(json!({"name": "Daily"})).await;
    assert_eq!(renamed["name"], "Daily");
    assert_eq!(renamed["next_run_at"], created["next_run_at"]);
    assert_eq!(change(json!({"schedule": "x"})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(change(json!({"enabled": false})).await.1["next_run_at"], Value::Null);
    assert!(change(json!({"enabled": true})).await.1["next_run_at"].is_string());
    let (_, hook) = change(json!({"trigger_type": "webhook"})).await;
    assert_eq!((&hook["schedule"], &hook["next_run_at"]), (&Value::Null, &Value::Null));

    let delete = async || server.call(Method::DELETE, &path, Value::Null).await.0;
    assert_eq!(delete().await, StatusCode::NO_CONTENT);
    assert_eq!(delete().await, StatusCode::NOT_FOUND);
    assert_eq!(server.get("/automations").await, json!([]));
}

#[tokio::test]
async fn hooks_run_their_automation_and_notify_discord() {
    let server = Server::start().await;
    let url = format!("{}/webhooks/1/good-webhook-token-wxyz", server.discord);
    server.bind(json!({"mode": "webhook", "webhook_url": url})).await;
    let ws = format!("ws://{}/ws/client?token={TOKEN}", server.address);
    let (mut ws, _) = tokio_tungstenite::connect_async(ws).await.unwrap();
    ws.next().await; // the node snapshot, after which no event is missed

    let id = server.create(json!({"notify_discord": true})).await;
    let (status, run) = server.hook(&id).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{run}");
    assert_eq!(run["status"], "running");
    let done = server.finished(&id).await;
    assert_eq!((&done["id"], &done["status"]), (&run["id"], &json!("completed")));
    assert_eq!(done["output_summary"], "echo:hi");
    assert!(done["finished_at"].is_string());
    assert!(server.get("/automations").await[0]["last_run_at"].is_string());
    assert_eq!(server.get("/sessions").await[0]["source"], "automation");

    let (_, _, body) = server.sent(1).await.remove(0);
    assert_eq!(body["embeds"][0]["title"], "Report (completed)");
    assert_eq!(body["embeds"][0]["description"], "echo:hi");

    let mut statuses = Vec::new();
    while statuses.len() < 2 {
        let frame = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap();
        let event = serde_json::from_str(frame.unwrap().unwrap().to_text().unwrap()).unwrap();
        if let ClientEvent::AutomationTriggered { automation_id, run_id, status } = event {
            assert_eq!((json!(automation_id), &json!(run_id)), (json!(id), &run["id"]));
            statuses.push(status);
        }
    }
    assert_eq!(statuses, ["running", "completed"]);

    // Only enabled automations of the right type can be triggered from outside.
    assert_eq!(server.hook("nope").await.0, StatusCode::NOT_FOUND);
    let cron = server.create(json!({"trigger_type": "cron", "schedule": "@daily"})).await;
    assert_eq!(server.hook(&cron).await.0, StatusCode::NOT_FOUND);
    let path = format!("/automations/{id}");
    server.call(Method::PATCH, &path, json!({"enabled": false})).await;
    assert_eq!(server.hook(&id).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn runs_report_failures_and_never_overlap() {
    let server = Server::start().await;
    let run = async |id: &str| {
        server.call(Method::POST, &format!("/automations/{id}/run"), Value::Null).await
    };
    let failing = server.create(json!({"prompt": "fail", "enabled": false})).await;
    assert_eq!(run(&failing).await.0, StatusCode::ACCEPTED);
    let failed = server.finished(&failing).await;
    assert_eq!(failed["status"], "failed");
    assert!(failed["output_summary"].as_str().unwrap().contains("backend exploded"));

    let slow = server.create(json!({"prompt": "slow"})).await;
    assert_eq!(run(&slow).await.0, StatusCode::ACCEPTED);
    assert_eq!(server.hook(&slow).await.0, StatusCode::CONFLICT);
    assert_eq!(server.finished(&slow).await["status"], "completed");
    assert_eq!(run(&slow).await.0, StatusCode::ACCEPTED);
    assert_eq!(run("nope").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_scheduler_runs_what_is_due() {
    let server = Server::start().await;
    let url = format!("{}/webhooks/1/good-webhook-token-wxyz", server.discord);
    server.bind(json!({"mode": "webhook", "webhook_url": url})).await;
    let ws = format!("ws://{}/ws/client?token={TOKEN}", server.address);
    let (mut ws, _) = tokio_tungstenite::connect_async(ws).await.unwrap();
    ws.next().await; // the node snapshot, after which no event is missed

    let soon = chrono::Utc::now() + chrono::Duration::milliseconds(300);
    let body = json!({
        "trigger_type": "once",
        "schedule": soon.to_rfc3339(),
        "notify_discord": true,
    });
    let id = server.create(body).await;
    let failing = server
        .create(json!({"trigger_type": "once", "schedule": soon.to_rfc3339(), "prompt": "fail"}))
        .await;
    let later = server.create(json!({"trigger_type": "cron", "schedule": "@every 1h"})).await;

    // Manually running a scheduled one-time automation does not delete it early.
    assert_eq!(server.call(Method::POST, &format!("/automations/{id}/run"), Value::Null).await.0, StatusCode::ACCEPTED);
    assert_eq!(server.finished(&id).await["status"], "completed");
    assert_eq!(server.sent(1).await.len(), 1);
    assert_eq!(server.get("/automations").await.as_array().unwrap().len(), 3);

    tokio::time::sleep(Duration::from_millis(400)).await;

    // A scheduler looks for due automations as soon as it starts.
    serve(server.core.clone()).await;
    // One-time automations are removed after running, even when they fail,
    // while still delivering their Discord notification first.
    for _ in 0..80 {
        let list = server.get("/automations").await;
        if list.as_array().unwrap().len() == 1 {
            assert_eq!(list[0]["id"], later);
            assert_eq!(server.get(&format!("/automations/{later}/runs")).await, json!([]));
            assert_eq!(server.call(Method::GET, &format!("/automations/{id}/runs"), Value::Null).await.0, StatusCode::NOT_FOUND);
            assert_eq!(server.call(Method::GET, &format!("/automations/{failing}/runs"), Value::Null).await.0, StatusCode::NOT_FOUND);
            assert_eq!(server.sent(1).await[0].2["embeds"][0]["title"], "Report (completed)");
            let mut updated = false;
            while let Ok(Some(Ok(frame))) =
                tokio::time::timeout(Duration::from_millis(50), ws.next()).await
            {
                if let Ok(ClientEvent::AutomationsUpdated {}) =
                    serde_json::from_str(frame.to_text().unwrap_or_default())
                {
                    updated = true;
                    break;
                }
            }
            assert!(updated);
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("one-time automations were not deleted: {}", server.get("/automations").await);
}

/// Discord's end of a bot's connection.
struct Gateway(tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>);

impl Gateway {
    /// Waits for the bot to log in. Returns how it did, too.
    async fn accept(server: &Server) -> (Self, Value) {
        let wait = Duration::from_secs(10);
        let (stream, _) =
            tokio::time::timeout(wait, server.gateway.accept()).await.unwrap().unwrap();
        let mut gateway = Self(tokio_tungstenite::accept_async(stream).await.unwrap());
        gateway.send(json!({"op": 10, "d": {"heartbeat_interval": 60_000}})).await;
        let login = loop {
            let payload = gateway.next().await.unwrap();
            if payload["op"] == 2 {
                break payload["d"].clone();
            }
        };
        let ready = json!({"user": {"id": "900", "username": "kame"}});
        gateway.send(json!({"op": 0, "t": "READY", "s": 1, "d": ready})).await;
        (gateway, login)
    }
    async fn send(&mut self, payload: Value) {
        let frame = tokio_tungstenite::tungstenite::Message::text(payload.to_string());
        self.0.send(frame).await.unwrap();
    }
    async fn message(&mut self, id: &str, channel: &str, content: &str, extra: Value) {
        let mut message = json!({
            "id": id, "type": 0, "channel_id": channel, "content": content,
            "author": {"id": "5", "username": "user"}, "mentions": [], "attachments": [],
        });
        message.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        self.send(json!({"op": 0, "t": "MESSAGE_CREATE", "s": 2, "d": message})).await;
    }
    /// `None` once the bot has left.
    async fn next(&mut self) -> Option<Value> {
        let frame = tokio::time::timeout(Duration::from_secs(5), self.0.next()).await.unwrap();
        serde_json::from_str(frame?.ok()?.to_text().ok()?).ok()
    }
}

#[tokio::test]
async fn discord_bots_are_online_and_answer() {
    let server = Server::start().await;
    let primary = json!({"ai_profile_id": "claude"});
    server.call(Method::PATCH, "/nodes/hub/primary-ai", primary).await;
    let binding = json!({"mode": "bot_token", "bot_token": BOT, "channel_id": "42"});
    assert_eq!(server.bind(binding).await.0, StatusCode::OK);
    let (mut gateway, login) = Gateway::accept(&server).await;
    assert_eq!(login["token"], BOT);
    assert_eq!(login["intents"], 37505);
    assert_eq!(login["presence"]["status"], "online");
    assert_eq!(login["presence"]["activities"][0], json!({"name": "kame-shell", "type": 0}));

    // Discord may ask for a heartbeat.
    gateway.send(json!({"op": 1, "d": null})).await;
    assert_eq!(gateway.next().await.unwrap(), json!({"op": 1, "d": 1}));

    gateway.message("1", "42", "from a bot", json!({"author": {"id": "6", "bot": true}})).await;
    gateway.message("2", "7", "not for the bot", json!({})).await;
    gateway.message("3", "42", "gd", json!({})).await;
    let sent = server.sent(2).await;
    assert_eq!(sent[0].0, "POST /channels/42/typing");
    assert_eq!(sent[1].0, "POST /channels/42/messages");
    assert_eq!(sent[1].1, format!("Bot {BOT}"));
    assert_eq!(sent[1].2["content"], "echo:gd");
    assert_eq!(sent[1].2["message_reference"]["message_id"], "3");
    assert_eq!(sent[1].2["allowed_mentions"], json!({"parse": [], "replied_user": true}));

    // Elsewhere, it answers when it is mentioned. Long replies come in parts.
    gateway.message("4", "7", "<@900> long", json!({})).await;
    let sent = server.sent(4).await;
    let lengths: Vec<_> =
        sent[1..].iter().map(|s| s.2["content"].as_str().unwrap().len()).collect();
    assert_eq!(lengths, [1950, 1950, 100]);
    assert!(sent[1].2["message_reference"].is_object() && sent[2].2["message_reference"].is_null());
    assert_eq!(sent[1].2["allowed_mentions"], json!({"parse": [], "replied_user": true}));
    assert_eq!(sent[2].2["allowed_mentions"], json!({"parse": []}));

    // A channel is one chat, and attached files are part of it.
    let files = json!({"attachments": [
        {"filename": "a.txt", "content_type": "text/plain; charset=utf-8", "size": 6,
         "url": format!("{}/cdn/a.txt", server.discord)},
        {"filename": "b.iso", "size": 99_000_000, "url": "http://127.0.0.1:1/"},
    ]});
    gateway.message("5", "42", "look", files).await;
    let content = server.sent(2).await[1].2["content"].as_str().unwrap().to_owned();
    assert!(content.starts_with("echo:look\n[The attached file b.iso is missing"), "{content}");
    assert!(content.contains("-a.txt (text/plain)]"), "{content}");
    let sessions = server.get("/sessions").await;
    assert_eq!(sessions.as_array().unwrap().len(), 2);
    assert_eq!(
        (&sessions[0]["source"], &sessions[0]["node_id"]),
        (&json!("discord"), &json!("hub"))
    );
    let path = format!("/sessions/{}/messages", sessions[0]["id"].as_str().unwrap());
    let messages = server.get(&path).await;
    assert_eq!(messages.as_array().unwrap().len(), 4);
    let file = messages[2]["attachments"][0]["path"].as_str().unwrap();
    assert_eq!(std::fs::read_to_string(file).unwrap(), "\"file\"");

    // Failures are told, and files cannot be fetched around the AI.
    for (question, told) in [("fail", "backend exploded"), ("/pull @hub x", "/pull cannot")] {
        gateway.message("6", "42", question, json!({})).await;
        let content = server.sent(2).await[1].2["content"].as_str().unwrap().to_owned();
        assert!(content.contains(told), "{content}");
    }

    // It comes back after a lost connection, and leaves when it is disabled.
    drop(gateway);
    let (mut gateway, _) = Gateway::accept(&server).await;
    server.bind(json!({"channel_id": "42"})).await;
    gateway.message("7", "42", "back", json!({})).await;
    assert_eq!(server.sent(2).await[1].2["content"], "echo:back");
    server.bind(json!({"enabled": false})).await;
    while gateway.next().await.is_some() {}
}

#[tokio::test]
async fn discord_bots_start_with_the_server() {
    let server = Server::start().await;
    let binding = json!({"mode": "bot_token", "bot_token": BOT, "channel_id": "42"});
    server.bind(json!({"mode": "bot_token", "bot_token": BOT, "enabled": false})).await;
    sqlx::query("UPDATE discord_bindings SET enabled = 1, channel_id = '42'")
        .execute(&db(&server).await)
        .await
        .unwrap();
    serve(server.core.clone()).await;
    let (mut gateway, _) = Gateway::accept(&server).await;
    // A change replaces the connection.
    let mut changed = binding.clone();
    changed["channel_id"] = json!("7");
    server.bind(changed).await;
    while gateway.next().await.is_some() {}
    Gateway::accept(&server).await;
}

async fn db(server: &Server) -> sqlx::SqlitePool {
    let path = server._dir.path().join("kame.db");
    sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display())).await.unwrap()
}

/// Stands in for the voice bridge: channel 66 is one it cannot join, and 55 one
/// that it is thrown out of.
const BRIDGE: &str = r#"
import { writeFileSync } from 'node:fs';
const { VOICE_CHANNEL_ID: channel, ...env } = process.env;
const say = (event) => console.log(JSON.stringify(event));
if (channel === '66') {
  say({ event: 'error', message: 'no permission' });
  process.exit(1);
}
const names = ['DISCORD_BOT_TOKEN', 'GUILD_ID', 'TEXT_CHANNEL_ID', 'NODE_ID', 'KAME_URL', 'KAME_TOKEN', 'SESSION_ID', 'LIVE_VOICE'];
writeFileSync('env.json', JSON.stringify(Object.fromEntries(names.map((n) => [n, env[n]]))));
say({ event: 'ready' });
if (channel === '55') {
  console.error('Error: thrown out\n    at somewhere');
  setTimeout(() => process.exit(1), 100);
}
process.stdin.on('end', () => { writeFileSync('left', channel); process.exit(0); }).resume();
"#;

#[tokio::test]
async fn discord_voice_channels_are_joined_and_left() {
    let server = Server::start().await;
    let bridge = server._dir.path().join("bridge");
    std::fs::create_dir(&bridge).unwrap();
    std::fs::write(bridge.join("index.mjs"), BRIDGE).unwrap();
    server.core.set_discord_voice_bridge(&bridge);
    let left = || {
        let channel = std::fs::read_to_string(bridge.join("left")).unwrap_or_default();
        let _ = std::fs::remove_file(bridge.join("left"));
        channel
    };
    let voice = "/integrations/discord/hub/voice";
    let status = || server.get("/integrations/discord/hub/voice/status");
    let join = |channel: &str| {
        let body = json!({"guild_id": "1", "channel_id": channel});
        server.call(Method::POST, "/integrations/discord/hub/voice/join", body)
    };
    let primary = json!({"ai_profile_id": "claude"});
    server.call(Method::PATCH, "/nodes/hub/primary-ai", primary).await;

    // What is missing is told.
    assert_eq!(status().await, json!({"connected": false, "bridge_installed": false}));
    let refused = async |channel: &str, code: StatusCode, reason: &str| {
        let (status, body) = join(channel).await;
        assert_eq!(status, code, "{body}");
        assert!(body["error"].as_str().unwrap().contains(reason), "{body}");
    };
    refused("../2", StatusCode::BAD_REQUEST, "channel_id").await;
    refused("2", StatusCode::BAD_REQUEST, "bot_token").await;
    let package = bridge.join("node_modules/@discordjs/voice");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("package.json"), "{}").unwrap();
    server.bind(json!({"mode": "bot_token", "bot_token": BOT, "channel_id": "42"})).await;
    let (mut gateway, _) = Gateway::accept(&server).await;

    // Another channel replaces the first one.
    let connected = |channel: &str| json!({"connected": true, "guild_id": "1", "channel_id": channel, "bridge_installed": true});
    assert_eq!(join("2").await, (StatusCode::OK, connected("2")));
    let env: Value =
        serde_json::from_slice(&std::fs::read(bridge.join("env.json")).unwrap()).unwrap();
    let session = server.get("/sessions").await[0]["id"].clone();
    assert_eq!(
        env,
        json!({"DISCORD_BOT_TOKEN": BOT, "GUILD_ID": "1", "TEXT_CHANNEL_ID": "42", "NODE_ID": "hub",
            "KAME_URL": format!("http://{}", server.address), "KAME_TOKEN": TOKEN,
            "SESSION_ID": session, "LIVE_VOICE": "0"})
    );
    assert_eq!(join("3").await.1, connected("3"));
    assert_eq!(left(), "2");
    let (_, body) = server.call(Method::POST, &format!("{voice}/leave"), Value::Null).await;
    assert_eq!(body, json!({"connected": false, "bridge_installed": true}));
    assert_eq!(left(), "3");

    // Failures are told, right away or later.
    refused("66", StatusCode::BAD_GATEWAY, "no permission").await;
    assert_eq!(status().await["error"], "no permission");
    assert_eq!(join("55").await.0, StatusCode::OK);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(status().await["error"], "Error: thrown out");

    // The same from Discord, by ID or to where the author is.
    let guild = json!({"guild_id": "1"});
    for (command, reply) in [
        ("!join 4", "Joined <#4>"),
        ("!join", "Joined <#77>"),
        ("!leave", "Left"),
        ("!leave", "not in a voice channel"),
    ] {
        gateway.message("1", "42", command, guild.clone()).await;
        let sent = server.sent(if command == "!join" { 3 } else { 2 }).await;
        let content = sent.last().unwrap().2["content"].as_str().unwrap().to_owned();
        assert!(content.contains(reply), "{content}");
    }
    assert_eq!(left(), "77");
    gateway.message("1", "42", "!join 4", json!({})).await;
    let content = server.sent(2).await[1].2["content"].as_str().unwrap().to_owned();
    assert!(content.contains("channel of their server"), "{content}");

    // A bot that is disabled does not stay in the channel.
    assert_eq!(join("5").await.0, StatusCode::OK);
    server.bind(json!({"enabled": false})).await;
    assert_eq!(status().await["connected"], false);
    for _ in 0..100 {
        if bridge.join("left").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(left(), "5");
}

#[tokio::test]
async fn discord_voice_messages_that_cannot_be_heard_are_told() {
    let server = Server::start().await;
    let primary = json!({"ai_profile_id": "claude"});
    server.call(Method::PATCH, "/nodes/hub/primary-ai", primary).await;
    server.bind(json!({"mode": "bot_token", "bot_token": BOT, "channel_id": "42"})).await;
    let (mut gateway, _) = Gateway::accept(&server).await;
    // What the stand-in serves is not audio, so it is never understood.
    let recording = json!({"filename": "voice-message.ogg", "content_type": "audio/ogg", "size": 6,
        "url": format!("{}/cdn/a.txt", server.discord)});
    let voice = json!({"flags": 1 << 13, "attachments": [recording]});
    gateway.message("1", "42", "", voice).await;
    let content = server.sent(2).await[1].2["content"].as_str().unwrap().to_owned();
    assert!(content.contains("voice message cannot be understood"), "{content}");
    // Any other audio file is still handed to the AI.
    gateway.message("2", "42", "listen", json!({"attachments": [recording]})).await;
    let content = server.sent(2).await[1].2["content"].as_str().unwrap().to_owned();
    assert!(content.starts_with("echo:listen"), "{content}");
    assert!(content.contains("voice-message.ogg"), "{content}");
}
