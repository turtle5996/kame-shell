//! Push notifications, over real HTTP between servers and a stand-in for Google.

use async_trait::async_trait;
use axum::{
    extract::{Request, State},
    http::StatusCode as Status,
    routing::any,
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use kame_ai::{AiProvider, ProviderFactory, ProviderSettings};
use kame_core::{AppState, Core};
use kame_node::{computer_use, Machine};
use kame_protocol::*;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, sync::mpsc, task::JoinHandle};

/// Made for these tests only.
const KEY: &str = include_str!("fixtures/push_test_key.b64");

struct Echo(Provider);

#[async_trait]
impl AiProvider for Echo {
    fn backend_type(&self) -> BackendType {
        self.0.backend_type()
    }
    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> anyhow::Result<TokenUsageRecord> {
        let prompt = &req.messages.last().unwrap().content;
        if prompt.contains("slow") {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        tx.send(StreamEvent::Delta { text: format!("echo:{prompt}") }).await?;
        Ok(TokenUsageRecord {
            backend_type: self.backend_type(),
            provider: self.0,
            model: req.model,
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost_usd: 0.0,
        })
    }
}

struct Factory;
impl ProviderFactory for Factory {
    fn create(&self, p: &AiProfile, _: &ProviderSettings) -> anyhow::Result<Arc<dyn AiProvider>> {
        Ok(Arc::new(Echo(p.provider)))
    }
    fn detect_binary(&self, provider: Provider) -> Option<std::path::PathBuf> {
        (provider == Provider::ClaudeCli).then(|| "/fake/bin".into())
    }
}

/// Google's servers, for all servers of a test.
#[derive(Default)]
struct Google {
    url: String,
    /// The forms sent for access to Firebase.
    assertions: Mutex<Vec<String>>,
    messages: Mutex<Vec<Value>>,
    mail_queries: Mutex<Vec<String>>,
}

impl Google {
    async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let google = Arc::new(Self { url, ..Default::default() });
        let app = Router::new().fallback(any(answer)).with_state(google.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        google
    }

    /// The titles of what was sent since the last time, once that has settled.
    async fn sent(&self) -> Vec<String> {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let sent = std::mem::take(&mut *self.messages.lock().unwrap());
        let title = |m: &Value| m["notification"]["title"].as_str().unwrap().to_owned();
        sent.iter().map(title).collect()
    }
}

async fn answer(State(google): State<Arc<Google>>, request: Request) -> (Status, Json<Value>) {
    let path = request.uri().path().to_owned();
    let query = request.uri().query().unwrap_or_default().to_owned();
    let auth = request.headers().get("authorization").map(|v| v.to_str().unwrap().to_owned());
    let body = axum::body::to_bytes(request.into_body(), 1 << 20).await.unwrap();
    let soon = || (chrono::Utc::now() + chrono::TimeDelta::minutes(5)).to_rfc3339();
    let reply = match path.as_str() {
        "/token" => {
            let form = String::from_utf8(body.to_vec()).unwrap();
            google.assertions.lock().unwrap().push(form);
            json!({"access_token": "fcm-access", "expires_in": 3600})
        }
        "/v1/projects/my-project/messages:send" => {
            assert_eq!(auth.as_deref(), Some("Bearer fcm-access"));
            let body: Value = serde_json::from_slice(&body).unwrap();
            let message = body["message"].clone();
            let error = |status: Status, details: Value| {
                let error = json!({"message": "refused", "details": details});
                (status, Json(json!({"error": error})))
            };
            match message["token"].as_str().unwrap() {
                "gone" => {
                    return error(Status::BAD_REQUEST, json!([{"errorCode": "UNREGISTERED"}]))
                }
                "lost" => return error(Status::NOT_FOUND, Value::Null),
                "broken" => return error(Status::INTERNAL_SERVER_ERROR, Value::Null),
                _ => {}
            }
            google.messages.lock().unwrap().push(message);
            json!({"name": "projects/my-project/messages/1"})
        }
        "/google/token" => json!({"access_token": "access", "expires_in": 3600}),
        "/google/calendar/users/me/calendarList" => json!({"items": [
            {"id": "me", "summary": "나", "primary": true, "accessRole": "owner", "selected": true},
        ]}),
        "/google/calendar/calendars/me/events" => json!({"items": [
            {"id": "e1", "summary": "회의", "location": "3층",
             "start": {"dateTime": soon()}, "end": {"dateTime": soon()}},
            {"id": "e2", "summary": "휴가", "start": {"date": "2026-01-01"}, "end": {"date": "2099-01-01"}},
        ]}),
        "/google/mail/messages" => {
            google.mail_queries.lock().unwrap().push(query);
            json!({"messages": [{"id": "m1"}]})
        }
        "/google/mail/messages/m1" => json!({"id": "m1", "labelIds": ["UNREAD", "INBOX"],
            "payload": {"headers": [{"name": "From", "value": "Kim <kim@example.com>"},
                                    {"name": "Subject", "value": "안녕"}]}}),
        _ => return (Status::NOT_FOUND, Json(json!({"error": {"message": path}}))),
    };
    (Status::OK, Json(reply))
}

struct Instance {
    core: AppState,
    token: String,
    address: String,
    task: JoinHandle<()>,
    dir: tempfile::TempDir,
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Instance {
    async fn start(id: &str, google: &Google) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let token = format!("token-of-{id}");
        let machine =
            Machine { id: id.into(), name: id.to_uppercase(), os: Os::Linux, has_gui: false };
        let desktop = computer_use::platform_driver();
        let core = Core::open_on(dir.path(), token.clone(), Box::new(Factory), &machine, desktop)
            .await
            .unwrap();
        core.set_push_api(&google.url);
        core.set_google_api(&format!("{}/google", google.url));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let served = core.clone();
        let task = tokio::spawn(async move { kame_core::serve(listener, served).await.unwrap() });
        Self { core, token, address, task, dir }
    }

    async fn stop(&mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        let url = format!("http://{}/api/v1{path}", self.address);
        reqwest::Client::new().request(method, url).bearer_auth(&self.token)
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let response = self.request(method, path).json(&body).send().await.unwrap();
        (response.status(), response.json().await.unwrap_or(Value::Null))
    }

    async fn ok(&self, method: Method, path: &str, body: Value) -> Value {
        let (status, reply) = self.call(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {reply}");
        reply
    }

    async fn register(&self, device: &str, token: &str, prefs: Value) {
        let body = json!({"token": token, "platform": "android", "device_id": device,
            "device_name": format!("{device} 폰"), "prefs": prefs});
        assert_eq!(self.ok(Method::POST, "/push/register", body).await, json!({"ok": true}));
    }

    async fn configure(&self) {
        let body = json!({"service_account_json": account().to_string()});
        let saved = self.ok(Method::POST, "/push/config", body).await;
        assert_eq!(saved, json!({"configured": true, "project_id": "my-project"}));
    }

    async fn status(&self) -> Value {
        self.ok(Method::GET, "/push/status", Value::Null).await
    }

    async fn devices(&self) -> Value {
        self.status().await["device_count"].clone()
    }

    async fn pair(&self, other: &Instance) {
        let node = other.core.store.node(&other.core.local_node_id).await.unwrap();
        let code = format!(
            "kame://pair?host={}&name={}&os=linux&token={}",
            other.address, node.name, other.token
        );
        self.ok(Method::POST, "/nodes/pair", json!({"pairing_code": code})).await;
    }

    async fn new_session(&self, ai: &str) -> String {
        let new = CreateSession { ai_profile_id: ai.into(), ..Default::default() };
        self.core.store.create_session(new).await.unwrap().id
    }

    async fn say(&self, session: &str, content: &str) {
        let path = format!("/sessions/{session}/messages");
        self.ok(Method::POST, &path, json!({"content": content})).await;
    }

    /// The id here of a server that was paired.
    async fn id_of(&self, other: &Instance) -> String {
        let nodes = self.core.store.nodes().await.unwrap();
        let node = nodes.into_iter().find(|n| n.address.as_ref() == Some(&other.address));
        node.expect("a known server").id
    }
}

fn account() -> Value {
    json!({
        "type": "service_account",
        "project_id": "my-project",
        "client_email": "push@my-project.iam.gserviceaccount.com",
        "private_key": format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", KEY.trim()),
    })
}

async fn eventually(what: &str, check: impl AsyncFn() -> bool) {
    for _ in 0..100 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never happened: {what}");
}

#[tokio::test]
async fn devices_are_registered_once() {
    let google = Google::start().await;
    let a = Instance::start("a", &google).await;
    assert_eq!(
        a.status().await,
        json!({"configured": false, "project_id": null, "device_count": 0})
    );

    a.register("phone", "t1", Value::Null).await;
    a.register("phone", "t2", Value::Null).await;
    a.register("tablet", "t3", Value::Null).await;
    assert_eq!(a.devices().await, 2);
    // The app was installed anew, and kept its token.
    a.register("phone-2", "t2", Value::Null).await;
    assert_eq!(a.devices().await, 2);

    for (body, status) in [
        (json!({"token": " ", "platform": "ios", "device_id": "x"}), StatusCode::BAD_REQUEST),
        (json!({"token": "t", "platform": "ios", "device_id": ""}), StatusCode::BAD_REQUEST),
        (
            json!({"token": "t", "platform": "web", "device_id": "x"}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        assert_eq!(a.call(Method::POST, "/push/register", body).await.0, status);
    }

    let remove = async |body: Value| a.call(Method::DELETE, "/push/register", body).await;
    assert_eq!(remove(json!({})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(remove(json!({"token": "t2"})).await, (StatusCode::OK, json!({"ok": true})));
    assert_eq!(a.devices().await, 1);
    remove(json!({"device_id": "tablet"})).await;
    assert_eq!(a.devices().await, 0);
    a.register("tablet", "t3", Value::Null).await;
    assert_eq!(a.devices().await, 1);

    let url = format!("http://{}/api/v1/push/status", a.address);
    assert_eq!(reqwest::get(url).await.unwrap().status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_service_account_is_checked_and_kept_private() {
    let google = Google::start().await;
    let a = Instance::start("a", &google).await;
    for field in ["client_email", "private_key", "project_id"] {
        let mut account = account();
        account.as_object_mut().unwrap().remove(field);
        let body = json!({"service_account_json": account.to_string()});
        let (status, error) = a.call(Method::POST, "/push/config", body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error["error"].as_str().unwrap().contains(field), "{error}");
    }
    assert_eq!(a.call(Method::POST, "/push/test", Value::Null).await.0, StatusCode::BAD_REQUEST);

    a.configure().await;
    let status = a.status().await;
    assert_eq!(status, json!({"configured": true, "project_id": "my-project", "device_count": 0}));
    let file = a.dir.path().join("fcm-service-account.json");
    assert!(file.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }

    let removed = a.ok(Method::DELETE, "/push/config", Value::Null).await;
    assert_eq!(removed, json!({"configured": false}));
    assert_eq!(a.status().await["configured"], false);
    assert!(!std::fs::read_to_string(&file).unwrap().contains("PRIVATE"));
}

#[tokio::test]
async fn pushes_are_signed_and_dead_tokens_removed() {
    let google = Google::start().await;
    let a = Instance::start("a", &google).await;
    a.configure().await;
    for token in ["good", "gone", "lost", "broken"] {
        a.register(token, token, Value::Null).await;
    }
    let report = a.ok(Method::POST, "/push/test", Value::Null).await;
    assert_eq!((&report["sent"], &report["failed"]), (&json!(1), &json!(3)), "{report}");
    assert_eq!(report["errors"].as_array().unwrap().len(), 3);
    // One that failed for another reason is tried again.
    assert_eq!(a.devices().await, 2);

    let message = google.messages.lock().unwrap()[0].clone();
    assert_eq!(message["token"], "good");
    assert_eq!(message["data"], json!({"event_type": "test", "node_id": "a"}));
    assert_eq!(message["android"]["priority"], "high");
    assert_eq!(message["android"]["notification"]["channel_id"], "kame_shell_alerts");

    // The access is kept for the next time.
    a.ok(Method::POST, "/push/test", Value::Null).await;
    let assertions = google.assertions.lock().unwrap().clone();
    assert_eq!(assertions.len(), 1);
    let form = reqwest::Url::parse(&format!("http://x/?{}", assertions[0])).unwrap();
    let field = |name: &str| form.query_pairs().find(|(k, _)| k == name).unwrap().1.into_owned();
    assert_eq!(field("grant_type"), "urn:ietf:params:oauth:grant-type:jwt-bearer");
    let jwt = field("assertion");
    let (signed, signature) = jwt.rsplit_once('.').unwrap();
    let decode = |text: &str| URL_SAFE_NO_PAD.decode(text).unwrap();
    let claims: Value = serde_json::from_slice(&decode(signed.split_once('.').unwrap().1)).unwrap();
    assert_eq!(claims["iss"], "push@my-project.iam.gserviceaccount.com");
    assert_eq!(claims["aud"], "https://oauth2.googleapis.com/token");
    assert_eq!(claims["scope"], "https://www.googleapis.com/auth/firebase.messaging");
    let der = base64::engine::general_purpose::STANDARD.decode(KEY.trim()).unwrap();
    let key = ring::signature::RsaKeyPair::from_pkcs8(&der).unwrap();
    let public = ring::signature::UnparsedPublicKey::new(
        &ring::signature::RSA_PKCS1_2048_8192_SHA256,
        key.public().as_ref(),
    );
    public.verify(signed.as_bytes(), &decode(signature)).unwrap();
}

#[tokio::test]
async fn events_reach_the_devices_that_want_them() {
    let google = Google::start().await;
    let a = Instance::start("a", &google).await;
    let session = a.new_session("claude").await;
    a.say(&session, "nobody listens").await;
    a.configure().await;
    a.register("phone", "phone", Value::Null).await;
    a.register("quiet", "quiet", json!({"reply_done": false, "worker_done": false})).await;
    assert!(google.sent().await.is_empty());

    a.say(&session, "hi").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let message = google.messages.lock().unwrap()[0].clone();
    assert_eq!(message["token"], "phone");
    assert_eq!(message["notification"]["body"], "echo:hi");
    let data = json!({"event_type": "reply_done", "session_id": session, "node_id": "a"});
    assert_eq!(message["data"], data);
    assert_eq!(google.sent().await.len(), 1);

    let notice = format!("/sessions/{session}/notify");
    a.ok(Method::POST, &notice, json!({"content": "빌드 완료"})).await;
    assert_eq!(google.sent().await.len(), 1);

    // The chats of workers and automations do not count as well.
    // Nor does a worker of an AI, which reports to the chat instead.
    let worker = json!({"prompt": "work", "title": "AI의 일", "notify_session_id": session});
    a.ok(Method::POST, "/workers", worker).await;
    assert!(google.sent().await.is_empty());
    let worker = json!({"prompt": "work", "title": "일"});
    a.ok(Method::POST, "/workers", worker).await;
    assert_eq!(google.sent().await, ["워커 작업 완료: 일"]);
    let automation = json!({"name": "아침", "prompt": "brief", "node_id": "a",
        "ai_profile_id": "claude", "trigger_type": "webhook"});
    let automation = a.ok(Method::POST, "/automations", automation).await;
    let id = automation["automation"]["id"].as_str().or(automation["id"].as_str()).unwrap();
    a.ok(Method::POST, &format!("/automations/{id}/run"), Value::Null).await;
    assert_eq!(google.sent().await, ["자동화 완료: 아침"; 2]);
}

#[tokio::test]
async fn servers_share_everything_but_only_one_tells_the_user() {
    let google = Google::start().await;
    let mut a = Instance::start("a", &google).await;
    let b = Instance::start("b", &google).await;
    a.configure().await;
    a.register("phone", "phone", Value::Null).await;
    a.pair(&b).await;
    a.ok(Method::POST, "/nodes/a/set-main", Value::Null).await;
    eventually("b knows a", async || {
        b.core.store.nodes().await.unwrap().iter().any(|n| n.id != "b" && n.has_api_token)
    })
    .await;

    // Registering tells the others at once.
    a.register("tablet", "tablet", json!({"reply_done": false, "node_offline": false})).await;
    eventually("b has it all", async || {
        b.status().await
            == json!({"configured": true, "project_id": "my-project", "device_count": 2})
    })
    .await;
    b.ok(Method::DELETE, "/push/register", json!({"device_id": "tablet"})).await;
    eventually("a forgets the tablet", async || a.devices().await == 1).await;

    // An AI of B answers a chat of A: only A tells, with its own ids.
    let there = a.id_of(&b).await;
    let ai = format!("{there}:claude");
    eventually("a knows the AI of b", async || {
        a.core.store.profiles().await.unwrap().iter().any(|p| p.id == ai)
    })
    .await;
    let session = a.new_session(&ai).await;
    a.say(&session, "hi").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(google.messages.lock().unwrap()[0]["data"]["session_id"], *session);
    assert_eq!(google.sent().await.len(), 1);

    // If the server that asked goes away meanwhile, B tells instead.
    let session = b.new_session("claude").await;
    let path = format!("/sessions/{session}/messages");
    let ask = |content: &str| {
        let request = b.request(Method::POST, &path).header("x-kame-forwarded", "1");
        request.json(&json!({"content": content}))
    };
    assert!(ask("slow").send().await.unwrap().status().is_success());
    assert!(google.sent().await.is_empty());
    assert!(ask("slow").timeout(Duration::from_millis(300)).send().await.is_err());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(google.sent().await.len(), 1);

    // The Main Host is gone, so that B tells of it.
    let main = b.id_of(&a).await;
    a.stop().await;
    b.ok(Method::POST, &format!("/nodes/{main}/ping"), Value::Null).await;
    assert_eq!(google.sent().await, ["서버 연결 끊김"]);
}

#[tokio::test]
async fn only_the_main_host_tells_of_other_servers() {
    let google = Google::start().await;
    let a = Instance::start("a", &google).await;
    let b = Instance::start("b", &google).await;
    let mut c = Instance::start("c", &google).await;
    a.pair(&b).await;
    a.pair(&c).await;
    a.ok(Method::POST, "/nodes/a/set-main", Value::Null).await;
    // Later than that, as what is there already only follows with the next sync.
    a.configure().await;
    a.register("phone", "phone", Value::Null).await;
    eventually("b knows c and has the phone", async || {
        let nodes = b.core.store.nodes().await.unwrap();
        nodes.len() == 3
            && nodes.iter().all(|n| n.mode != NodeMode::Offline)
            && b.status().await["configured"] == true
            && b.devices().await == 1
            && b.ok(Method::GET, "/failover/status", Value::Null).await["main_host_url"].is_string()
    })
    .await;
    let muted = json!({"muted_nodes": ["C"]});
    a.register("tablet", "tablet", muted).await;
    eventually("b has the tablet", async || b.devices().await == 2).await;
    c.stop().await;
    for server in [&b, &a] {
        assert!(google.sent().await.is_empty());
        let path = format!("/nodes/{}/ping", server.id_of(&c).await);
        server.ok(Method::POST, &path, Value::Null).await;
    }
    assert_eq!(google.sent().await, ["서버 연결 끊김"]);
}

#[tokio::test]
async fn the_newest_settings_win() {
    let google = Google::start().await;
    let a = Instance::start("a", &google).await;
    a.configure().await;
    a.register("phone", "phone", Value::Null).await;
    let sync = async |body: Value| a.ok(Method::POST, "/push/sync", body).await;
    let known = sync(json!({"config": {"updated_at": "", "service_account": null}, "devices": []}));
    let known = known.await;
    assert_eq!(known["config"]["service_account"]["project_id"], "my-project");

    let removal = |at: &str| {
        let mut device = known["devices"][0].clone();
        device["deleted"] = json!(true);
        device["token"] = json!("");
        device["updated_at"] = json!(at);
        json!({"config": {"updated_at": at, "service_account": null}, "devices": [device]})
    };
    sync(removal("2020-01-01T00:00:00Z")).await;
    assert_eq!(
        (a.status().await["configured"].clone(), a.devices().await),
        (json!(true), json!(1))
    );
    sync(removal("2999-01-01T00:00:00Z")).await;
    assert_eq!(
        (a.status().await["configured"].clone(), a.devices().await),
        (json!(false), json!(0))
    );
    // Despite the clock of the other server, what the user does now counts.
    a.configure().await;
    a.register("phone", "phone", Value::Null).await;
    sync(removal("2999-01-01T00:00:00Z")).await;
    assert_eq!(
        (a.status().await["configured"].clone(), a.devices().await),
        (json!(true), json!(1))
    );
}

#[tokio::test]
async fn news_from_google_are_told_once() {
    let google = Google::start().await;
    let a = Instance::start("a", &google).await;
    a.configure().await;
    let scopes = "https://www.googleapis.com/auth/calendar.events \
                  https://www.googleapis.com/auth/calendar.calendarlist.readonly \
                  https://www.googleapis.com/auth/gmail.readonly";
    let account = json!({"client_id": "id", "client_secret": "secret", "refresh_token": "refresh",
        "email": null, "scopes": scopes, "updated_at": "2026-01-01T00:00:00Z"});
    a.ok(Method::POST, "/integrations/google/sync", account).await;
    a.register("phone", "phone", json!({"google": false})).await;
    a.core.tell_of_google_once().await.unwrap();
    assert!(google.sent().await.is_empty());

    a.register("phone", "phone", json!({"google": true})).await;
    a.core.tell_of_google_once().await.unwrap();
    let mut sent = google.sent().await;
    sent.sort();
    assert_eq!(sent, ["곧 시작: 회의", "새 메일: Kim <kim@example.com>"]);
    assert!(google.mail_queries.lock().unwrap()[0].contains("after"));
    a.core.tell_of_google_once().await.unwrap();
    // The event of the stand-in always starts anew.
    assert!(!google.sent().await.iter().any(|title| title.starts_with("새 메일")));
}

#[tokio::test]
async fn apps_learn_of_all_servers() {
    let google = Google::start().await;
    let mut a = Instance::start("a", &google).await;
    let b = Instance::start("b", &google).await;
    let servers = async |of: &Instance| {
        let reply = of.ok(Method::GET, "/failover/servers", Value::Null).await;
        assert!(!reply.to_string().contains("token-of"), "{reply}");
        reply["servers"].as_array().unwrap().clone()
    };
    let alone = servers(&a).await;
    assert_eq!(alone.len(), 1);
    assert_eq!(alone[0]["node_id"], "a");
    assert_eq!(alone[0]["url"], format!("http://{}", a.address));
    assert_eq!((&alone[0]["is_hub"], &alone[0]["online"]), (&json!(true), &json!(true)));

    a.pair(&b).await;
    a.ok(Method::POST, "/nodes/a/set-main", Value::Null).await;
    // Not a server that we have access to.
    a.core
        .store
        .create_node(
            serde_json::from_value(
                json!({"name": "Printer", "os": "linux", "address": "10.0.0.9:7878"}),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    eventually("b follows a", async || {
        servers(&b).await.iter().any(|s| s["name"] == "A" && s["is_hub"] == true)
    })
    .await;
    let known = servers(&b).await;
    let names: Vec<_> = known.iter().map(|s| (&s["name"], &s["is_hub"], &s["online"])).collect();
    assert_eq!(
        names,
        [(&json!("A"), &json!(true), &json!(true)), (&json!("B"), &json!(false), &json!(true))]
    );
    assert_eq!(known[0]["url"], format!("http://{}", a.address));
    assert!(servers(&a).await.iter().all(|s| s["name"] != "Printer"));

    let main = b.id_of(&a).await;
    a.stop().await;
    b.ok(Method::POST, &format!("/nodes/{main}/ping"), Value::Null).await;
    assert_eq!(servers(&b).await[0]["online"], false);
}
