//! End-to-end tests over real HTTP and WebSocket connections with a scripted AI.

use async_trait::async_trait;
use base64::Engine;
#[cfg(unix)]
use futures::SinkExt;
use futures::StreamExt;
use kame_ai::{AiProvider, ProviderFactory, ProviderSettings};
use kame_core::Core;
use kame_node::{ComputerUseDriver, Machine};
use kame_protocol::*;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::{
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, Barrier};
#[cfg(unix)]
use tokio_tungstenite::tungstenite::Message as Frame;

const TOKEN: &str = "test-token";

static MEETING: LazyLock<Barrier> = LazyLock::new(|| Barrier::new(2));

/// The last field is the environment for agent CLIs.
struct FakeAi(BackendType, Provider, Vec<(String, String)>);

#[async_trait]
impl AiProvider for FakeAi {
    fn backend_type(&self) -> BackendType {
        self.0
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
        if let Some(name) = prompt.strip_prefix("meet ") {
            // Ends only if another turn is running at the same time.
            MEETING.wait().await;
            tx.send(StreamEvent::Delta { text: format!("met {name}") }).await?;
            return Ok(self.usage(req.model));
        }
        if prompt == "where" {
            let text = format!("{} {:?}", req.working_dir.unwrap_or_default(), req.effort);
            tx.send(StreamEvent::Delta { text }).await?;
            return Ok(self.usage(req.model));
        }
        if prompt == "limited" {
            let buckets = vec![QuotaBucket {
                id: "claude-5h".into(),
                label: "Claude 5h".into(),
                window: "5h".into(),
                used_percent: 25.0,
                remaining_percent: 75.0,
                reset_at: Some("2999-01-01T00:00:00Z".into()),
            }];
            tx.send(StreamEvent::RateLimit { buckets }).await?;
        }
        if let Some(tool) = prompt.strip_prefix("use ") {
            let allowed =
                self.2.iter().any(|(k, v)| k == "ALLOWED" && v.split(' ').any(|t| t == tool));
            if !allowed {
                tx.send(StreamEvent::Denied { tools: vec![tool.into()] }).await?;
                anyhow::bail!("no permission to use {tool}");
            }
        }
        if prompt == "session" || prompt == "expired" {
            if prompt == "expired" && req.cli_session_id.is_some() {
                anyhow::bail!("No conversation found");
            }
            let resumed = req.cli_session_id.as_deref().unwrap_or("new");
            tx.send(StreamEvent::Delta { text: resumed.into() }).await?;
            let usage = self.usage(req.model);
            let cli_session_id = Some(format!("after {prompt}"));
            tx.send(StreamEvent::Done {
                usage: usage.clone(),
                cli_session_id,
                context_tokens: None,
            })
            .await?;
            return Ok(usage);
        }
        if prompt == "huge" {
            tx.send(StreamEvent::Delta { text: "big".into() }).await?;
            let usage = self.usage(req.model);
            let (cli_session_id, context_tokens) = (Some("huge".into()), Some(150_000));
            tx.send(StreamEvent::Done { usage: usage.clone(), cli_session_id, context_tokens })
                .await?;
            return Ok(usage);
        }
        if prompt.contains("session prompt ") {
            tx.send(StreamEvent::Delta { text: prompt.clone() }).await?;
            let usage = self.usage(req.model);
            let cli_session_id = Some("kept".into());
            tx.send(StreamEvent::Done {
                usage: usage.clone(),
                cli_session_id,
                context_tokens: None,
            })
            .await?;
            return Ok(usage);
        }
        if prompt == "in parts" {
            for text in ["one", " two"] {
                tx.send(StreamEvent::Delta { text: text.into() }).await?;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            return Ok(self.usage(req.model));
        }
        if prompt == "slow" {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        if let Some(path) = prompt.strip_prefix("forever ") {
            let _dropped = CreateOnDrop(path.into());
            tx.send(StreamEvent::Delta { text: "thinking".into() }).await?;
            std::future::pending::<()>().await;
        }
        if prompt == "history" {
            let lines = req.messages.iter().map(|m| format!("{}: {}", m.role, m.content));
            tx.send(StreamEvent::Delta { text: lines.collect::<Vec<_>>().join("\n") }).await?;
            return Ok(self.usage(req.model));
        }
        if prompt == "context" {
            let mut env: Vec<_> = self.2.iter().map(|(k, v)| format!("{k}={v}")).collect();
            env.extend(req.effort.map(|effort| format!("EFFORT={effort}")));
            let text = format!("{}\nENV {}", req.system.unwrap_or_default(), env.join(" "));
            tx.send(StreamEvent::Delta { text }).await?;
            return Ok(self.usage(req.model));
        }
        for text in [format!("echo:{prompt}"), format!(" #{}", req.messages.len())] {
            tx.send(StreamEvent::Delta { text }).await?;
        }
        Ok(self.usage(req.model))
    }
}

/// Shows that a provider's future was dropped, which is what kills a CLI.
struct CreateOnDrop(std::path::PathBuf);
impl Drop for CreateOnDrop {
    fn drop(&mut self) {
        std::fs::write(&self.0, "").unwrap();
    }
}

impl FakeAi {
    fn usage(&self, model: String) -> TokenUsageRecord {
        TokenUsageRecord {
            backend_type: self.0,
            provider: self.1,
            model,
            input_tokens: 10,
            output_tokens: 5,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost_usd: if self.0 == BackendType::Local { 0.0 } else { 0.25 },
        }
    }
}

/// The providers that are "installed" or have a key. Tests can add some later.
type Installed = Arc<Mutex<Vec<Provider>>>;

struct FakeFactory(Installed);

/// What tests find on their machine unless they say otherwise: one of each backend.
const USUAL: [Provider; 3] = [Provider::ClaudeCli, Provider::Openai, Provider::Ollama];

impl ProviderFactory for FakeFactory {
    fn create(
        &self,
        p: &AiProfile,
        saved: &ProviderSettings,
    ) -> anyhow::Result<Arc<dyn AiProvider>> {
        if let Some(key) = &saved.api_key {
            anyhow::bail!("saw key {key} at {:?}", saved.base_url);
        }
        let mut env = saved.child_env.clone();
        if let Some(dir) = &saved.attachments_dir {
            env.push(("ATTACHMENTS".into(), dir.display().to_string()));
        }
        if !saved.allowed_tools.is_empty() {
            env.push(("ALLOWED".into(), saved.allowed_tools.join(" ")));
        }
        Ok(Arc::new(FakeAi(p.backend_type, p.provider, env)))
    }
    fn environment_key(&self, provider: Provider, _: bool) -> Option<String> {
        let has_key = provider.backend_type() == BackendType::Api
            && self.0.lock().unwrap().contains(&provider);
        has_key.then(|| "fake-key".into())
    }
    fn detect_binary(&self, provider: Provider) -> Option<std::path::PathBuf> {
        let has_program = provider.backend_type() != BackendType::Api;
        (has_program && self.0.lock().unwrap().contains(&provider)).then(|| "/fake/bin".into())
    }
}

/// Stands in for the desktop, so tests never touch the real one.
struct FakeDesktop;
#[async_trait]
impl ComputerUseDriver for FakeDesktop {
    async fn list_windows(&self) -> kame_node::Result<Vec<WindowInfo>> {
        let (app, title) = ("Editor".into(), "main.rs".into());
        Ok(vec![WindowInfo { app, title, x: 0, y: 25, width: 800, height: 600 }])
    }
}

async fn open(data: &std::path::Path, has_gui: bool) -> kame_core::AppState {
    open_with(data, has_gui, &USUAL).await
}

async fn open_with(
    data: &std::path::Path,
    has_gui: bool,
    installed: &[Provider],
) -> kame_core::AppState {
    open_as("Hub", data, has_gui, installed).await
}

async fn open_as(
    name: &str,
    data: &std::path::Path,
    has_gui: bool,
    installed: &[Provider],
) -> kame_core::AppState {
    open_shared(name, data, has_gui, Arc::new(Mutex::new(installed.to_vec()))).await
}

async fn open_shared(
    name: &str,
    data: &std::path::Path,
    has_gui: bool,
    installed: Installed,
) -> kame_core::AppState {
    let id = name.to_lowercase();
    let machine = Machine { id, name: name.into(), os: Os::current(), has_gui };
    let ai = Box::new(FakeFactory(installed));
    let core = Core::open_on(data, TOKEN.into(), ai, &machine, Box::new(FakeDesktop)).await;
    let core = core.unwrap();
    // Not the logs of whoever runs the tests.
    core.set_cli_home(data);
    core
}

type Events =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn next_event(ws: &mut Events) -> ClientEvent {
    let frame = tokio::time::timeout(Duration::from_secs(5), ws.next()).await;
    let frame = frame.expect("event in time").unwrap().unwrap();
    serde_json::from_str(frame.to_text().unwrap()).unwrap()
}

fn activity(kind: &str, active: bool) -> ClientEvent {
    let (from_node_id, to_node_id) = ("hub".into(), "hub".into());
    ClientEvent::NodeActivity { from_node_id, to_node_id, kind: kind.into(), active }
}

/// The status and error of a `turn.state`.
fn turn_state(event: ClientEvent) -> (String, Option<String>) {
    match event {
        ClientEvent::TurnState { status, error, .. } => (status, error),
        other => panic!("unexpected {other:?}"),
    }
}

struct Server {
    address: String,
    client: reqwest::Client,
    dir: tempfile::TempDir,
}

impl Server {
    async fn start() -> Self {
        Self::start_on(true).await
    }

    async fn start_on(has_gui: bool) -> Self {
        Self::start_with(has_gui, &USUAL).await
    }

    async fn start_with(has_gui: bool, installed: &[Provider]) -> Self {
        Self::start_as("Hub", has_gui, installed).await
    }

    async fn start_as(name: &str, has_gui: bool, installed: &[Provider]) -> Self {
        Self::start_shared(name, has_gui, Arc::new(Mutex::new(installed.to_vec()))).await.0
    }

    async fn start_shared(
        name: &str,
        has_gui: bool,
        installed: Installed,
    ) -> (Self, kame_core::AppState) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let core = open_shared(name, &data, has_gui, installed).await;
        // The tests run in a checkout, which must not be pulled and built by them.
        let log = data.join("updates");
        core.set_update_command(&format!("echo updated >> '{}'; sleep 1; exit 3", log.display()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(kame_core::serve(listener, core.clone()));
        (Self { address, client: reqwest::Client::new(), dir }, core)
    }

    /// The event stream, past the initial snapshot of the only node.
    async fn events(&self) -> Events {
        let url = format!("ws://{}/ws/client?token={TOKEN}", self.address);
        let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        assert!(matches!(next_event(&mut ws).await, ClientEvent::NodeStatus(n) if n.is_main_host));
        ws
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let mut request = self
            .client
            .request(method, format!("http://{}/api/v1{path}", self.address))
            .bearer_auth(TOKEN);
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }
    async fn get(&self, path: &str) -> (StatusCode, Value) {
        self.call(Method::GET, path, Value::Null).await
    }
    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.call(Method::POST, path, body).await
    }

    async fn profile_ids(&self) -> Vec<String> {
        let (_, profiles) = self.get("/profiles").await;
        let ids = profiles.as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap().into());
        let mut ids: Vec<String> = ids.collect();
        ids.sort();
        ids
    }
    async fn node(&self, id: &str) -> Value {
        let (_, nodes) = self.get("/nodes").await;
        nodes.as_array().unwrap().iter().find(|n| n["id"] == id).unwrap().clone()
    }

    async fn project(&self) -> Value {
        let root = self.dir.path().join("app");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("hello.txt"), "hello").unwrap();
        let (status, project) =
            self.post("/projects", json!({"name": "app", "root_path": root})).await;
        assert_eq!(status, StatusCode::CREATED, "{project}");
        project
    }
}

#[tokio::test]
async fn first_boot_registers_the_main_host_and_projects_default_to_it() {
    let server = Server::start().await;
    let (_, nodes) = server.get("/nodes").await;
    assert_eq!(nodes.as_array().unwrap().len(), 1);
    assert_eq!(nodes[0]["is_main_host"], true);
    assert_eq!(nodes[0]["mode"], "hub");

    assert_eq!(server.project().await["node_id"], nodes[0]["id"]);

    // An explicit node still wins over the default.
    let node = json!({"id": "gpu-box", "name": "GPU", "os": "linux"});
    assert_eq!(server.post("/nodes", node).await.0, StatusCode::CREATED);
    let remote = json!({"name": "r", "root_path": "/srv/r", "node_id": "gpu-box"});
    let (_, remote) = server.post("/projects", remote).await;
    assert_eq!(remote["node_id"], "gpu-box");
    let unknown = json!({"name": "x", "root_path": "/x", "node_id": "nope"});
    assert_eq!(server.post("/projects", unknown).await.0, StatusCode::NOT_FOUND);

    // Without an address there is nobody to ask; they are never read from this machine.
    let path = format!("/nodes/gpu-box/files/tree?project_id={}", remote["id"].as_str().unwrap());
    assert_eq!(server.get(&path).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn reboot_keeps_the_same_main_host() {
    let dir = tempfile::tempdir().unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let core = Core::open(
            dir.path(),
            TOKEN.into(),
            Box::new(FakeFactory(Arc::new(Mutex::new(USUAL.to_vec())))),
        )
        .await
        .unwrap();
        assert_eq!(core.store.nodes().await.unwrap().len(), 1);
        assert_eq!(core.store.profiles().await.unwrap().len(), 3);
        ids.push(core.store.main_host_id().await.unwrap());
    }
    assert_eq!(ids[0], ids[1]);
}

#[tokio::test]
async fn requests_need_the_token() {
    let server = Server::start().await;
    let url = |path: &str| format!("http://{}{path}", server.address);
    let status = |r: reqwest::Response| r.status();
    let client = &server.client;
    let health = client.get(url("/api/v1/health")).send().await.unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    for path in ["/api/v1/nodes", "/api/v1/nodes?token=test-token", "/ws/client", "/ws/browser"] {
        let response = client.get(url(path)).send().await.unwrap();
        assert_eq!(status(response), StatusCode::UNAUTHORIZED, "{path}");
    }
    let wrong = client.get(url("/api/v1/nodes")).bearer_auth("test-tokem").send().await.unwrap();
    assert_eq!(status(wrong), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn files_are_confined_to_the_project() {
    let server = Server::start().await;
    let project = server.project().await;
    std::fs::write(server.dir.path().join("secret"), "s").unwrap();
    let url = |op: &str, path: &str| {
        let (node, id) = (project["node_id"].as_str().unwrap(), project["id"].as_str().unwrap());
        format!("/nodes/{node}/{op}?project_id={id}&path={path}")
    };

    let (_, tree) = server.get(&url("files/tree", "")).await;
    assert_eq!(tree["entries"][0]["path"], "hello.txt");
    let (_, file) = server.get(&url("files/content", "hello.txt")).await;
    assert_eq!(file["content"], "hello");
    let new = url("files/content", "new/a.txt");
    let (status, _) = server.call(Method::PUT, &new, json!({"content": "x"})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(server.get(&new).await.1["content"], "x");

    for path in ["../secret", "..%2Fsecret", "new/../../secret", "%2Fetc%2Fpasswd", "..%5Csecret"] {
        assert_eq!(
            server.get(&url("files/content", path)).await.0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
        let target = url("files/content", path);
        let put = server.call(Method::PUT, &target, json!({"content": "x"})).await;
        assert_eq!(put.0, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(server.get(&url("files/tree", path)).await.0, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(server.get(&url("git/diff", path)).await.0, StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(std::fs::read_to_string(server.dir.path().join("secret")).unwrap(), "s");
}

#[tokio::test]
async fn chat_streams_events_and_records_usage() {
    let server = Server::start().await;
    let mut ws = server.events().await;
    let mut next = async || next_event(&mut ws).await;

    let project = server.project().await;
    assert_eq!(next().await, ClientEvent::ProjectsUpdated {});
    let body = json!({"ai_profile_id": "claude", "project_id": project["id"]});
    let (_, session) = server.post("/sessions", body).await;
    let messages = format!("/sessions/{}/messages", session["id"].as_str().unwrap());
    let (status, reply) = server.post(&messages, json!({"content": "hi"})).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["assistant_message"]["content"], "echo:hi #1");

    assert_eq!(turn_state(next().await).0, "running");
    assert_eq!(next().await, activity("chat", true));
    let mut streamed = String::new();
    loop {
        match next().await {
            ClientEvent::MessageDelta { text, .. } => streamed.push_str(&text),
            ClientEvent::MessageDone(m) => break assert_eq!(m.content, streamed),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(
        matches!(next().await, ClientEvent::UsageRecorded { usage, .. } if usage.input_tokens == 10)
    );
    assert_eq!(next().await, activity("chat", false));
    assert_eq!(turn_state(next().await), ("done".into(), None));

    // The second turn sees the first one as history.
    let (_, reply) = server.post(&messages, json!({"content": "again"})).await;
    assert_eq!(reply["assistant_message"]["content"], "echo:again #3");

    let (status, error) = server.post(&messages, json!({"content": "fail"})).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(error["error"], "backend exploded");
    // A failed turn ends its activity too.
    while !matches!(next().await, ClientEvent::MessageFailed { .. }) {}
    assert_eq!(next().await, activity("chat", false));

    // Local models are counted but free.
    let (_, local) = server.post("/sessions", json!({"ai_profile_id": "local"})).await;
    let path = format!("/sessions/{}/messages", local["id"].as_str().unwrap());
    server.post(&path, json!({"content": "hi"})).await;

    let (_, usage) = server.get("/usage/summary?group_by=backend").await;
    assert_eq!(usage["totals"]["requests"], 3);
    assert_eq!(usage["totals"]["estimated_cost_usd"], 0.5);
    assert_eq!(usage["groups"][1]["key"], "local");
    assert_eq!(usage["groups"][1]["estimated_cost_usd"], 0.0);
    let today = chrono::Utc::now().date_naive();
    let (_, usage) = server.get(&format!("/usage/summary?from={today}&to={today}")).await;
    assert_eq!(usage["totals"]["requests"], 3);
    let (_, usage) = server.get("/usage/summary?to=2020-01-01").await;
    assert_eq!(usage["totals"]["requests"], 0);
    assert_eq!(server.get("/usage/summary?group_by=1;drop").await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn one_reply_at_a_time_per_session() {
    let server = Server::start().await;
    let (_, session) = server.post("/sessions", json!({"ai_profile_id": "local"})).await;
    let path = format!("/sessions/{}/messages", session["id"].as_str().unwrap());
    let (first, second) = tokio::join!(server.post(&path, json!({"content": "slow"})), async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        server.post(&path, json!({"content": "hi"})).await
    });
    assert_eq!(first.0, StatusCode::OK);
    assert_eq!(second.0, StatusCode::CONFLICT);
    assert_eq!(server.post(&path, json!({"content": "hi"})).await.0, StatusCode::OK);
}

#[tokio::test]
async fn sessions_can_switch_model_and_profile() {
    let server = Server::start().await;
    let (_, session) = server.post("/sessions", json!({"ai_profile_id": "local"})).await;
    let id = session["id"].as_str().unwrap();
    let (model, messages) = (format!("/sessions/{id}/model"), format!("/sessions/{id}/messages"));
    let used = async || {
        let (_, reply) = server.post(&messages, json!({"content": "hi"})).await;
        (reply["usage"]["backend_type"].clone(), reply["usage"]["model"].clone())
    };
    let switch = async |body| server.call(Method::PATCH, &model, body).await;

    assert_eq!(used().await, (json!("local"), json!("qwen3")));
    switch(json!({"model": "gemma3"})).await;
    assert_eq!(used().await, (json!("local"), json!("gemma3")));
    // A new profile brings its own model instead of inheriting the override.
    let (_, switched) = switch(json!({"ai_profile_id": "openai"})).await;
    assert_eq!(switched["model"], Value::Null);
    assert_eq!(used().await, (json!("api"), json!("gpt-5")));
    assert_eq!(server.get(&messages).await.1.as_array().unwrap().len(), 6);
    assert_eq!(switch(json!({"ai_profile_id": "nope"})).await.0, StatusCode::NOT_FOUND);

    // The effort is independent of the model, and belongs to the profile it was set for.
    let (_, high) = switch(json!({"effort": "high", "model": "m"})).await;
    assert_eq!((&high["effort"], &high["model"]), (&json!("high"), &json!("m")));
    assert_eq!(switch(json!({"model": "n"})).await.1["effort"], "high");
    assert_eq!(switch(json!({"effort": "--x"})).await.0, StatusCode::BAD_REQUEST);
    let (_, context) = server.post(&messages, json!({"content": "context"})).await;
    let context = context["assistant_message"]["content"].as_str().unwrap().to_owned();
    assert!(context.contains("EFFORT=high"), "{context}");
    assert_eq!(switch(json!({"effort": ""})).await.1["effort"], Value::Null);
    switch(json!({"effort": "low"})).await;
    // Older conversations of that AI come after the one handed to it.
    server.post("/sessions", json!({"ai_profile_id": "local"})).await;
    // Times are in milliseconds.
    tokio::time::sleep(Duration::from_millis(5)).await;
    let (_, switched) = switch(json!({"ai_profile_id": "local"})).await;
    assert_eq!(switched["effort"], Value::Null);
    let (_, latest) = server.get("/sessions?ai_profile_id=local").await;
    assert_eq!(latest[0]["id"], id);
}

#[tokio::test]
async fn heartbeats_drive_node_status() {
    let server = Server::start().await;
    let (_, node) = server.post("/nodes", json!({"id": "nas", "name": "NAS", "os": "linux"})).await;
    assert_eq!(node["mode"], "offline");
    assert_eq!(server.post("/nodes/nas/set-main", Value::Null).await.0, StatusCode::CONFLICT);
    let (_, node) = server.post("/nodes/nas/heartbeat", Value::Null).await;
    assert_eq!(node["mode"], "connected");
    let (_, node) = server.post("/nodes/nas/set-main", Value::Null).await;
    assert_eq!(node["is_main_host"], true);
    let (_, nodes) = server.get("/nodes").await;
    assert_eq!(nodes.as_array().unwrap().iter().filter(|n| n["is_main_host"] == true).count(), 1);
}

#[tokio::test]
async fn nodes_can_be_added_and_deleted() {
    let server = Server::start().await;
    let mut ws = server.events().await;
    let body = json!({"name": "My Server", "os": "linux", "address": "http://100.64.0.1:7878"});
    let (status, node) = server.post("/nodes", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{node}");
    assert_eq!((&node["id"], &node["mode"]), (&json!("my-server"), &json!("offline")));
    assert_eq!((&node["accent_color"], &node["has_gui"]), (&json!("#38bdf8"), &json!(false)));
    assert_eq!(node["address"], "http://100.64.0.1:7878");
    assert!(matches!(next_event(&mut ws).await, ClientEvent::NodeStatus(n) if n.id == "my-server"));
    assert_eq!(server.post("/nodes", body).await.0, StatusCode::CONFLICT);

    let body =
        json!({"name": "GamePc", "os": "windows", "address": "gamepc", "accent_color": "#f00"});
    let (_, node) = server.post("/nodes", body).await;
    assert_eq!((&node["has_gui"], &node["accent_color"]), (&json!(true), &json!("#f00")));
    // A name without a slug still gets an id.
    let body = json!({"name": "서버", "os": "macos", "address": "x:1", "has_gui": false});
    let (status, node) = server.post("/nodes", body).await;
    assert_eq!((status, &node["has_gui"]), (StatusCode::CREATED, &json!(false)));
    assert!(!node["id"].as_str().unwrap().is_empty());
    for bad in [
        json!({"name": " ", "os": "linux", "address": "nas"}),
        json!({"name": "a", "os": "linux", "address": "ssh://nas"}),
        json!({"name": "a", "os": "linux", "address": "nas", "id": "Not A Slug"}),
        json!({"name": "a", "os": "linux", "address": "nas", "accent_color": "red"}),
    ] {
        assert_eq!(server.post("/nodes", bad.clone()).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }

    let delete =
        async |id: &str| server.call(Method::DELETE, &format!("/nodes/{id}"), Value::Null).await.0;
    let mut ws = events_after_snapshot(&server, 4).await;
    assert_eq!(delete("my-server").await, StatusCode::NO_CONTENT);
    let deleted = ClientEvent::NodeDeleted { node_id: "my-server".into() };
    assert_eq!(next_event(&mut ws).await, deleted);
    assert_eq!(delete("my-server").await, StatusCode::NOT_FOUND);
    assert_eq!(delete("hub").await, StatusCode::BAD_REQUEST);

    // Projects are not dropped along with their node.
    let body = json!({"name": "p", "root_path": "/srv/p", "node_id": "gamepc", "kind": "folder"});
    assert_eq!(server.post("/projects", body).await.0, StatusCode::CREATED);
    assert_eq!(delete("gamepc").await, StatusCode::CONFLICT);

    // Neither another Main Host nor the machine running the server can go.
    server.post("/nodes/gamepc/heartbeat", Value::Null).await;
    assert_eq!(server.post("/nodes/gamepc/set-main", Value::Null).await.0, StatusCode::OK);
    assert_eq!(delete("gamepc").await, StatusCode::BAD_REQUEST);
    assert_eq!(delete("hub").await, StatusCode::BAD_REQUEST);
    assert_eq!(server.get("/nodes").await.1.as_array().unwrap().len(), 3);
}

async fn events_after_snapshot(server: &Server, nodes: usize) -> Events {
    let mut ws = server.events().await;
    for _ in 1..nodes {
        next_event(&mut ws).await;
    }
    ws
}

#[tokio::test]
async fn nodes_can_be_pinged() {
    use axum::{http::StatusCode as Code, routing::get, Router};
    let mock = async |app: Router| {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move { axum::serve(listener, app).await });
        address
    };
    let server = Server::start().await;
    let mut ws = server.events().await;
    let mut ping = async |id: &str, address: String| {
        let body = json!({"id": id, "name": id, "os": "linux", "address": address});
        assert_eq!(server.post("/nodes", body).await.0, StatusCode::CREATED);
        next_event(&mut ws).await;
        let (status, result) = server.post(&format!("/nodes/{id}/ping"), Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert!(result["latency_ms"].is_u64() && result["message"].is_string(), "{result}");
        let ClientEvent::NodeStatus(node) = next_event(&mut ws).await else { panic!() };
        assert_eq!((node.id.as_str(), &json!(node.mode)), (id, &result["status"]));
        assert_eq!(node.last_seen_at.is_some(), result["ok"] == true);
        (result["ok"].clone(), result["status"].clone())
    };
    let connected = (json!(true), json!("connected"));
    let offline = (json!(false), json!("offline"));

    // A real kame-core with another token answers 401.
    let other = Server::start().await;
    assert_eq!(ping("core", format!("http://{}", other.address)).await, connected);
    let ok = mock(Router::new().route("/api/v1/nodes", get(|| async { "[]" }))).await;
    assert_eq!(ping("bare", ok).await, connected);
    let health = mock(Router::new().route("/health", get(|| async { "ok" }))).await;
    assert_eq!(ping("health", health).await, connected);
    let broken = mock(Router::new().fallback(|| async { Code::INTERNAL_SERVER_ERROR })).await;
    assert_eq!(ping("broken", broken).await, offline);
    assert_eq!(ping("closed", "127.0.0.1:1".into()).await, offline);
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    assert_eq!(ping("silent", silent.local_addr().unwrap().to_string()).await, offline);

    assert_eq!(server.post("/nodes/nope/ping", Value::Null).await.0, StatusCode::NOT_FOUND);
    assert_eq!(server.post("/nodes/hub/ping", Value::Null).await.1["status"], "hub");
}

#[tokio::test]
async fn wake_on_lan_settings_are_saved_and_validated() {
    let server = Server::start().await;
    let body = json!({"name": "pc", "os": "windows", "address": ""});
    let (_, node) = server.post("/nodes", body).await;
    assert_eq!((&node["wol_enabled"], &node["wol_mac"]), (&json!(false), &Value::Null));
    let change = async |body: Value| server.call(Method::PATCH, "/nodes/pc", body).await;
    let refused = async || server.post("/nodes/pc/wake", Value::Null).await.0;

    assert_eq!(
        change(json!({"wol_mac": "aa-bb-cc-dd-ee-ff"})).await.1["wol_mac"],
        "AA:BB:CC:DD:EE:FF"
    );
    assert_eq!(refused().await, StatusCode::BAD_REQUEST); // still off
    let (_, node) = change(json!({"wol_enabled": true, "wol_relay_node_id": "hub"})).await;
    assert_eq!(
        (&node["wol_mac"], &node["wol_relay_node_id"]),
        (&json!("AA:BB:CC:DD:EE:FF"), &json!("hub"))
    );
    for bad in [
        json!({"wol_mac": "AA:BB"}),
        json!({"wol_broadcast": "nas"}),
        json!({"wol_relay_node_id": "pc"}),
    ] {
        assert_eq!(change(bad).await.0, StatusCode::BAD_REQUEST);
    }
    let unknown = json!({"wol_relay_node_id": "nope"});
    assert_eq!(change(unknown).await.0, StatusCode::NOT_FOUND);

    let cleared = json!({"wol_mac": "", "wol_broadcast": "", "wol_relay_node_id": ""});
    let (_, node) = change(cleared).await;
    assert_eq!(node["wol_enabled"], true);
    assert!(node["wol_mac"].is_null() && node["wol_relay_node_id"].is_null(), "{node}");
    assert_eq!(refused().await, StatusCode::BAD_REQUEST); // no MAC address
    assert_eq!(server.post("/nodes/nope/wake", Value::Null).await.0, StatusCode::NOT_FOUND);
    assert_eq!(server.post("/wol/send", json!({"mac": "nope"})).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn servers_are_woken_by_the_relay_or_by_all() {
    let (a, _b) = paired().await;
    let lan = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let packet = async || {
        let mut buffer = [0; 200];
        let received = tokio::time::timeout(Duration::from_secs(5), lan.recv(&mut buffer)).await;
        assert_eq!(received.expect("a packet in time").unwrap(), 102);
    };
    a.post("/nodes", json!({"name": "pc", "os": "windows", "address": "127.0.0.1:1"})).await;
    let settings = json!({
        "wol_enabled": true,
        "wol_mac": "AA:BB:CC:DD:EE:FF",
        "wol_broadcast": lan.local_addr().unwrap().to_string(),
    });
    a.call(Method::PATCH, "/nodes/pc", settings).await;

    let (status, result) = a.post("/nodes/pc/wake", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], true);
    assert_eq!(
        (&result["sent_from"], &result["failed"]),
        (&json!(["hub", "myserver"]), &json!([]))
    );
    packet().await;
    packet().await;

    for relay in ["hub", "myserver"] {
        a.call(Method::PATCH, "/nodes/pc", json!({"wol_relay_node_id": relay})).await;
        let (_, result) = a.post("/nodes/pc/wake", Value::Null).await;
        assert_eq!(result["sent_from"], json!([relay]), "{result}");
        packet().await;
    }

    // A relay that cannot be reached is a result, not an error.
    a.post(
        "/nodes",
        json!({"name": "gone", "os": "linux", "address": "127.0.0.1:1", "api_token": "t"}),
    )
    .await;
    a.call(Method::PATCH, "/nodes/pc", json!({"wol_relay_node_id": "gone"})).await;
    let (status, result) = a.post("/nodes/pc/wake", Value::Null).await;
    assert_eq!((status, &result["ok"]), (StatusCode::OK, &json!(false)));
    assert_eq!(result["failed"], json!(["gone"]));
}

#[tokio::test]
async fn profiles_can_be_created_and_changed() {
    let server = Server::start().await;
    let body = json!({"name": "My Opus", "provider": "anthropic", "model": "claude-opus-5-5"});
    let (status, profile) = server.post("/profiles", body).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!((&profile["id"], &profile["backend_type"]), (&json!("my-opus"), &json!("api")));
    let change = json!({"provider": "ollama", "model": "qwen3"});
    let (_, profile) = server.call(Method::PATCH, "/profiles/my-opus", change).await;
    assert_eq!((&profile["backend_type"], &profile["name"]), (&json!("local"), &json!("My Opus")));
    let bad = json!({"color": "red;background:url(x)"});
    assert_eq!(
        server.call(Method::PATCH, "/profiles/my-opus", bad).await.0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn projects_remember_their_default_agent() {
    let server = Server::start().await;
    let root = |name: &str| {
        let root = server.dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        root
    };
    // Without a node the project still goes to the Main Host.
    let body = json!({"name": "a", "root_path": root("a"), "default_ai_profile_id": "openai"});
    let (status, project) = server.post("/projects", body).await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    assert_eq!(project["node_id"], "hub");
    assert_eq!(project["default_ai_profile_id"], "openai");
    let (_, projects) = server.get("/projects").await;
    assert_eq!(projects[0]["default_ai_profile_id"], "openai");

    let body = json!({"name": "b", "root_path": root("b"), "default_ai_profile_id": ""});
    assert_eq!(server.post("/projects", body).await.1["default_ai_profile_id"], Value::Null);
    let body = json!({"name": "c", "root_path": root("c"), "default_ai_profile_id": "nope"});
    assert_eq!(server.post("/projects", body).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn computer_use_is_refused_on_headless_nodes() {
    let server = Server::start_on(false).await;
    let path = "/nodes/hub/computer-use";
    assert_eq!(server.get("/nodes").await.1[0]["has_gui"], false);
    let enable = server.call(Method::PATCH, path, json!({"computer_use_enabled": true})).await;
    assert_eq!(enable.0, StatusCode::BAD_REQUEST);
    let (status, _) = server.post(path, json!({"type": "list_windows"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn computer_use_is_opt_in_and_announced() {
    let server = Server::start().await;
    let mut ws = server.events().await;
    let path = "/nodes/hub/computer-use";
    let windows = json!({"type": "list_windows"});
    let (_, nodes) = server.get("/nodes").await;
    assert_eq!(
        (&nodes[0]["has_gui"], &nodes[0]["computer_use_enabled"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(server.post(path, windows.clone()).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        server
            .post("/nodes/hub/computer-use/lease", json!({"task_id":"disabled","ttl_ms":3000}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    let set = async |enabled: bool| {
        server.call(Method::PATCH, path, json!({"computer_use_enabled": enabled})).await
    };
    assert_eq!(set(true).await.1["computer_use_enabled"], true);
    // The refused attempt above caused no activity.
    let event = next_event(&mut ws).await;
    assert!(matches!(event, ClientEvent::NodeStatus(n) if n.computer_use_enabled));

    let (status, result) = server.post(path, windows.clone()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        (&result["type"], &result["windows"][0]["app"]),
        (&json!("windows"), &json!("Editor"))
    );
    assert_eq!(next_event(&mut ws).await, activity("computer_use", true));
    assert_eq!(next_event(&mut ws).await, activity("computer_use", false));

    // Unverified v1 clicks never publish a pointer.
    let (status, _) = server.post(path, json!({"type": "click", "x": 1, "y": 1})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(next_event(&mut ws).await, activity("computer_use", true));
    assert_eq!(next_event(&mut ws).await, activity("computer_use", false));

    assert_eq!(set(false).await.1["computer_use_enabled"], false);
    assert_eq!(server.post(path, windows.clone()).await.0, StatusCode::FORBIDDEN);

    // Other machines must be connected so consent propagates to their own server.
    let remote = json!({"id": "mini", "name": "Mini", "os": "macos", "has_gui": true});
    server.post("/nodes", remote).await;
    let path = "/nodes/mini/computer-use";
    let (status, _) = server.call(Method::PATCH, path, json!({"computer_use_enabled": true})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(server.post(path, windows.clone()).await.0, StatusCode::BAD_REQUEST);
    let unknown = server.post("/nodes/nope/computer-use", windows).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn losing_the_desktop_withdraws_computer_use() {
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path(), true).await;
    assert!(core.store.set_computer_use("hub", true).await.unwrap().computer_use_enabled);
    // It survives a normal restart, but not one without a desktop.
    for (has_gui, enabled) in [(true, true), (false, false), (true, false)] {
        let node = open(dir.path(), has_gui).await.store.node("hub").await.unwrap();
        assert_eq!((node.has_gui, node.computer_use_enabled), (has_gui, enabled));
    }
}

#[tokio::test]
async fn bootstrap_adds_missing_profiles_and_keeps_edited_ones() {
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path(), true).await;
    let color = |id: &'static str| {
        let store = core.store.clone();
        async move { store.profile(id).await.unwrap() }
    };
    for (id, hex, provider) in [
        ("claude", "#f59e0b", Provider::ClaudeCli),
        ("openai", "#10b981", Provider::Openai),
        ("local", "#a855f7", Provider::Ollama),
    ] {
        let profile = color(id).await;
        assert_eq!((profile.color.as_str(), profile.provider), (hex, provider));
    }
    let node = core.store.node("hub").await.unwrap();
    assert_eq!(node.primary_ai_profile_id.as_deref(), Some("claude"));

    let change = UpdateProfile { name: Some("Mine".into()), ..Default::default() };
    core.store.update_profile("openai", change).await.unwrap();
    core.store.set_primary_ai("hub", "local").await.unwrap();
    let core = open(dir.path(), true).await;
    assert_eq!(core.store.profile("openai").await.unwrap().name, "Mine");
    let node = core.store.node("hub").await.unwrap();
    assert_eq!(node.primary_ai_profile_id.as_deref(), Some("local"));
}

#[tokio::test]
async fn primary_ai_can_be_changed_and_is_announced() {
    let server = Server::start().await;
    let mut ws = server.events().await;
    let set = async |node: &str, profile: &str| {
        let path = format!("/nodes/{node}/primary-ai");
        server.call(Method::PATCH, &path, json!({"ai_profile_id": profile})).await
    };
    assert_eq!(set("hub", "nope").await.0, StatusCode::NOT_FOUND);
    assert_eq!(set("nope", "openai").await.0, StatusCode::NOT_FOUND);
    let (status, node) = set("hub", "openai").await;
    assert_eq!((status, &node["primary_ai_profile_id"]), (StatusCode::OK, &json!("openai")));
    // The refused attempts were not announced.
    let event = next_event(&mut ws).await;
    assert!(matches!(event, ClientEvent::NodeStatus(n)
        if n.primary_ai_profile_id.as_deref() == Some("openai")));
    assert_eq!(server.get("/nodes").await.1[0]["primary_ai_profile_id"], "openai");
}

#[tokio::test]
async fn provider_settings_are_saved_masked_and_used() {
    const KEY: &str = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz-a1b2";
    let server = Server::start().await;
    let put = async |provider: &str, body: Value| {
        server.call(Method::PUT, &format!("/settings/providers/{provider}"), body).await
    };
    let (_, all) = server.get("/settings/providers").await;
    let names: Vec<_> = all.as_array().unwrap().iter().map(|p| &p["provider"]).collect();
    assert_eq!(
        json!(names),
        json!([
            "anthropic",
            "google",
            "openai",
            "claude-cli",
            "gemini-cli",
            "codex-cli",
            "agy-cli",
            "opencode-cli",
            "ollama"
        ])
    );
    assert_eq!((&all[0]["configured"], &all[0]["api_key_masked"]), (&json!(false), &Value::Null));

    let body = json!({"api_key": KEY, "base_url": "https://proxy.example/", "default_model": "m"});
    let (status, saved) = put("anthropic", body).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["api_key_masked"], "sk-ant-...a1b2");
    assert_eq!((&saved["configured"], &saved["has_api_key"]), (&json!(true), &json!(true)));
    let (_, all) = server.get("/settings/providers").await;
    assert_eq!(all[0], saved);
    assert!(!all.to_string().contains("abcdefgh"));

    // Omitted or blank keys keep the saved one; blank fields are cleared.
    let (_, kept) = put("anthropic", json!({"api_key": " ", "default_model": ""})).await;
    assert_eq!((&kept["has_api_key"], &kept["default_model"]), (&json!(true), &Value::Null));
    assert_eq!(kept["base_url"], "https://proxy.example/");

    // Chats run with the saved settings.
    let profile = json!({"name": "Api", "provider": "anthropic", "model": "x"});
    server.post("/profiles", profile).await;
    let (_, session) = server.post("/sessions", json!({"ai_profile_id": "api"})).await;
    let path = format!("/sessions/{}/messages", session["id"].as_str().unwrap());
    let (_, error) = server.post(&path, json!({"content": "hi"})).await;
    let error = error["error"].as_str().unwrap();
    assert!(error.contains(KEY) && error.contains("https://proxy.example/"), "{error}");

    let (_, cleared) = put("anthropic", json!({"clear_api_key": true})).await;
    assert_eq!((&cleared["has_api_key"], &cleared["configured"]), (&json!(false), &json!(false)));

    for (provider, body, status) in [
        ("vllm", json!({}), StatusCode::NOT_FOUND),
        ("nope", json!({}), StatusCode::NOT_FOUND),
        ("openai", json!({"base_url": "ftp://x"}), StatusCode::BAD_REQUEST),
        ("openai", json!({"api_key": "a\nb"}), StatusCode::BAD_REQUEST),
        ("openai", json!({"cli_path": "/bin/sh"}), StatusCode::BAD_REQUEST),
        ("codex-cli", json!({"base_url": "http://x"}), StatusCode::BAD_REQUEST),
        ("agy-cli", json!({"api_key": "k"}), StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(put(provider, body.clone()).await.0, status, "{provider} {body}");
    }
}

#[tokio::test]
async fn saved_default_model_fills_in_for_the_profile() {
    let server = Server::start().await;
    let path = "/settings/providers/claude-cli";
    server.call(Method::PUT, path, json!({"default_model": "claude-haiku-5-5"})).await;
    let (_, session) = server.post("/sessions", json!({"ai_profile_id": "claude"})).await;
    let path = format!("/sessions/{}/messages", session["id"].as_str().unwrap());
    let (_, reply) = server.post(&path, json!({"content": "hi"})).await;
    assert_eq!(reply["usage"]["model"], "claude-haiku-5-5");
}

#[tokio::test]
async fn provider_connections_can_be_tested() {
    let server = Server::start().await;
    let test = async |provider: &str, config: Value| {
        let path = format!("/settings/providers/{provider}");
        let (status, body) = server.call(Method::PUT, &path, config).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, result) = server.post(&format!("{path}/test"), Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        result
    };

    let tags = || async { axum::Json(json!({"models": [{"name": "qwen3"}, {"name": "gemma3"}]})) };
    let app = axum::Router::new().route("/api/tags", axum::routing::get(tags));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let result = test("ollama", json!({"base_url": url})).await;
    assert_eq!((&result["ok"], &result["models"]), (&json!(true), &json!(["qwen3", "gemma3"])));
    assert!(result["message"].as_str().unwrap().contains("2 models"));

    let result = test("ollama", json!({"base_url": "http://127.0.0.1:1"})).await;
    assert_eq!(result["ok"], false);
    let result = test("anthropic", json!({})).await;
    assert!(result["message"].as_str().unwrap().contains("ANTHROPIC_API_KEY"), "{result}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let cli = server.dir.path().join("codex");
        let script = |body: &str| {
            std::fs::write(&cli, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        script("[ \"$1\" = --version ] && echo codex-cli 1.2.3");
        let result = test("codex-cli", json!({"cli_path": cli})).await;
        assert_eq!((&result["ok"], &result["version"]), (&json!(true), &json!("codex-cli 1.2.3")));
        script("exec sleep 30");
        let result = test("codex-cli", json!({})).await;
        assert_eq!(result["ok"], false);
        assert!(result["message"].as_str().unwrap().contains("5 seconds"), "{result}");
    }
    let result = test("codex-cli", json!({"cli_path": "/nope/codex"})).await;
    assert!(result["message"].as_str().unwrap().contains("/nope/codex"), "{result}");
}

#[tokio::test]
async fn only_detected_ais_are_attached() {
    let server =
        Server::start_with(true, &[Provider::AgyCli, Provider::ClaudeCli, Provider::Ollama]).await;
    assert_eq!(server.profile_ids().await, ["antigravity", "claude", "local"]);
    assert_eq!(server.node("hub").await["primary_ai_profile_id"], "claude");
    let (_, profiles) = server.get("/profiles").await;
    let agy = &profiles[0];
    assert_eq!((&agy["name"], &agy["color"]), (&json!("Antigravity"), &json!("#60a5fa")));
    assert_eq!((&agy["provider"], &agy["backend_type"]), (&json!("agy-cli"), &json!("cli")));

    // Without Claude the next best one becomes the main AI.
    let server = Server::start_with(true, &[Provider::OpencodeCli, Provider::AgyCli]).await;
    assert_eq!(server.profile_ids().await, ["antigravity", "opencode"]);
    assert_eq!(server.node("hub").await["primary_ai_profile_id"], "antigravity");

    // A key saved in the settings attaches its provider, and only once.
    let mut ws = server.events().await;
    let path = "/nodes/hub/settings/providers/openai";
    let body = json!({"api_key": "sk-test", "default_model": "gpt-x"});
    let (status, saved) = server.call(Method::PUT, path, body).await;
    assert_eq!((status, &saved["configured"]), (StatusCode::OK, &json!(true)));
    let updated = ClientEvent::ProfilesUpdated { node_id: "hub".into() };
    assert_eq!(next_event(&mut ws).await, updated);
    let (status, found) = server.post("/nodes/hub/discover", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["detected"], json!(["openai", "agy-cli", "opencode-cli"]));
    assert_eq!(found["profiles"].as_array().unwrap().len(), 3);
    assert_eq!(server.profile_ids().await, ["antigravity", "openai", "opencode"]);

    let (_, all) = server.get("/nodes/hub/settings/providers").await;
    assert_eq!(all, server.get("/settings/providers").await.1);
    let (status, result) =
        server.post("/nodes/hub/settings/providers/ollama/test", Value::Null).await;
    assert_eq!((status, &result["provider"]), (StatusCode::OK, &json!("ollama")));
    assert_eq!(server.post("/nodes/nope/discover", Value::Null).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn detection_replaces_unused_presets_but_not_the_users_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path(), true).await.store.clone();
    let ids = async |store: &kame_core::Store| {
        let profiles = store.profiles().await.unwrap();
        let mut ids: Vec<_> = profiles.into_iter().map(|p| (p.id, p.provider)).collect();
        ids.sort_by(|a, b| a.0.cmp(&b.0));
        ids
    };
    assert_eq!(ids(&store).await.len(), 3);
    // One was edited and one has a conversation.
    let change = UpdateProfile { model: Some("gemma3".into()), ..Default::default() };
    store.update_profile("local", change).await.unwrap();
    let session = CreateSession { ai_profile_id: "openai".into(), ..Default::default() };
    store.create_session(session).await.unwrap();

    let installed = [Provider::AgyCli, Provider::CodexCli, Provider::GeminiCli];
    for _ in 0..2 {
        let store = open_with(dir.path(), true, &installed).await.store.clone();
        let expected = [
            ("antigravity", Provider::AgyCli),
            ("codex", Provider::CodexCli),
            ("local", Provider::Ollama),
            ("openai", Provider::Openai),
        ];
        assert_eq!(ids(&store).await, expected.map(|(id, p)| (id.to_owned(), p)));
        let node = store.node("hub").await.unwrap();
        assert_eq!(node.primary_ai_profile_id.as_deref(), Some("antigravity"));
    }
}

#[tokio::test]
async fn gemini_is_not_attached_and_unused_leftovers_are_removed() {
    let installed = [Provider::AgyCli, Provider::GeminiCli];
    let dir = tempfile::tempdir().unwrap();
    let store = open_with(dir.path(), true, &installed).await.store.clone();
    let add = async |id: &str, name: &str, provider, model: &str| {
        let profile = CreateProfile {
            id: Some(id.into()),
            name: name.into(),
            color: Some("#38bdf8".into()),
            provider,
            model: model.into(),
            default_node_id: None,
            voice_id: None,
            base_url: None,
        };
        store.create_profile(profile).await.unwrap();
    };
    let restart = async |installed: &[Provider]| {
        let store = open_with(dir.path(), true, installed).await.store.clone();
        let mut ids: Vec<_> = store.profiles().await.unwrap().into_iter().map(|p| p.id).collect();
        ids.sort();
        ids
    };
    // As attached by earlier versions; the second one is the main AI.
    add("gemini", "Gemini", Provider::GeminiCli, "").await;
    add("gemini-api", "Gemini API", Provider::Google, "gemini-flash-latest").await;
    store.set_primary_ai("hub", "gemini-api").await.unwrap();
    assert_eq!(restart(&installed).await, ["antigravity"]);
    let node = store.node("hub").await.unwrap();
    assert_eq!(node.primary_ai_profile_id.as_deref(), Some("antigravity"));

    // One that was used and one that was edited stay.
    add("gemini", "Gemini", Provider::GeminiCli, "").await;
    add("gemini-api", "My Gemini", Provider::Google, "gemini-flash-latest").await;
    let session = CreateSession { ai_profile_id: "gemini".into(), ..Default::default() };
    store.create_session(session).await.unwrap();
    // It is not shown any more, so it does not remain the main AI either.
    store.set_primary_ai("hub", "gemini").await.unwrap();
    assert_eq!(restart(&installed).await, ["antigravity", "gemini", "gemini-api"]);
    let node = store.node("hub").await.unwrap();
    assert_eq!(node.primary_ai_profile_id.as_deref(), Some("antigravity"));

    // Nothing is made up when only Gemini is installed.
    let server = Server::start_with(true, &[Provider::GeminiCli]).await;
    assert_eq!(server.profile_ids().await, [] as [&str; 0]);
}

#[tokio::test]
async fn nothing_is_attached_without_a_usable_ai() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_with(dir.path(), true, &[]).await.store.clone();
    assert!(store.profiles().await.unwrap().is_empty());

    // As attached by earlier versions everywhere.
    let add = async |id: &str, name: &str, color: &str, provider, model: &str| {
        let profile = CreateProfile {
            id: Some(id.into()),
            name: name.into(),
            color: Some(color.into()),
            provider,
            model: model.into(),
            default_node_id: None,
            voice_id: None,
            base_url: None,
        };
        store.create_profile(profile).await.unwrap();
    };
    let restart = async |installed: &[Provider]| {
        let store = open_with(dir.path(), true, installed).await.store.clone();
        let mut ids: Vec<_> = store.profiles().await.unwrap().into_iter().map(|p| p.id).collect();
        ids.sort();
        ids
    };
    add("claude", "Claude", "#f59e0b", Provider::ClaudeCli, "").await;
    add("codex", "Codex", "#10b981", Provider::Openai, "gpt-5").await;
    add("local", "Local LLM", "#a855f7", Provider::Ollama, "qwen3").await;
    store.set_primary_ai("hub", "claude").await.unwrap();
    assert!(restart(&[]).await.is_empty());
    assert_eq!(store.node("hub").await.unwrap().primary_ai_profile_id, None);

    // With a key, OpenAI goes by its own name.
    add("codex", "Codex", "#10b981", Provider::Openai, "gpt-5").await;
    assert_eq!(restart(&[Provider::Openai]).await, ["openai"]);

    // One with a conversation stays.
    add("claude", "Claude", "#f59e0b", Provider::ClaudeCli, "").await;
    let session = CreateSession { ai_profile_id: "claude".into(), ..Default::default() };
    store.create_session(session).await.unwrap();
    assert_eq!(restart(&[]).await, ["claude"]);
}

#[tokio::test]
async fn ais_that_cannot_run_are_refused() {
    let server = Server::start_with(true, &[]).await;
    for (provider, label) in [
        ("claude-cli", "'Claude' CLI가"),
        ("agy-cli", "'Antigravity' CLI가"),
        ("codex-cli", "'Codex' CLI가"),
        ("opencode-cli", "'OpenCode' CLI가"),
        ("gemini-cli", "'Gemini' CLI가"),
        ("anthropic", "'Anthropic' API 키가"),
        ("openai", "'OpenAI' API 키가"),
        ("google", "'Google' API 키가"),
    ] {
        let id = format!("my-{provider}");
        let profile = json!({"id": id, "name": id, "provider": provider, "model": "m"});
        assert_eq!(server.post("/profiles", profile).await.0, StatusCode::CREATED);
        let refused = |(status, error): (StatusCode, Value)| {
            assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
            let error = error["error"].as_str().unwrap();
            assert!(error.starts_with(label) && error.ends_with("실행할 수 없습니다."), "{error}");
        };
        let worker = json!({"ai_profile_id": id, "prompt": "hi"});
        refused(server.post("/workers", worker).await);
        // Nothing was left behind by the worker.
        assert!(!server.get("/sessions").await.1.to_string().contains("worker"));

        let (_, session) = server.post("/sessions", json!({"ai_profile_id": id})).await;
        let messages = format!("/sessions/{}/messages", session["id"].as_str().unwrap());
        refused(server.post(&messages, json!({"content": "hi"})).await);
        assert_eq!(server.get(&messages).await.1, json!([]));
    }
    assert_eq!(server.get("/workers").await.1, json!([]));
    assert_eq!(server.get("/quotas").await.1["providers"], json!([]));

    // A server that is merely compatible with OpenAI may need no key.
    let profile = json!({"id": "lm", "name": "LM", "provider": "openai", "model": "m",
        "base_url": "http://127.0.0.1:1234/v1"});
    server.post("/profiles", profile).await;
    let (_, session) = server.post("/sessions", json!({"ai_profile_id": "lm"})).await;
    let messages = format!("/sessions/{}/messages", session["id"].as_str().unwrap());
    assert_eq!(server.post(&messages, json!({"content": "hi"})).await.0, StatusCode::OK);
}

/// The nodes that were announced until it stayed quiet: those whose status was
/// sent, and those whose profiles changed.
async fn announced(ws: &mut Events) -> (Vec<String>, Vec<String>) {
    let (mut statuses, mut profiles) = (Vec::new(), Vec::new());
    while let Ok(Some(frame)) = tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
        match serde_json::from_str(frame.unwrap().to_text().unwrap()).unwrap() {
            ClientEvent::NodeStatus(node) => statuses.push(node.id),
            ClientEvent::ProfilesUpdated { node_id } => profiles.push(node_id),
            _ => {}
        }
    }
    (statuses, profiles)
}

#[tokio::test]
async fn newly_installed_ais_are_attached_by_themselves() {
    let installed: Installed = Arc::new(Mutex::new(vec![Provider::ClaudeCli]));
    let (server, core) = Server::start_shared("Hub", true, installed.clone()).await;
    let mut ws = server.events().await;
    let once = (vec!["hub".to_owned()], vec!["hub".to_owned()]);

    // Looking at the settings is enough, also when several clients do at once.
    installed.lock().unwrap().push(Provider::CodexCli);
    let path = "/settings/providers";
    let (all, _, _) = tokio::join!(server.get(path), server.get(path), server.get(path));
    let codex = all.1.as_array().unwrap().iter().find(|p| p["provider"] == "codex-cli").unwrap();
    assert_eq!((all.0, &codex["configured"]), (StatusCode::OK, &json!(true)));
    assert_eq!(server.profile_ids().await, ["claude", "codex"]);
    assert_eq!(announced(&mut ws).await, once);

    // So is waiting.
    installed.lock().unwrap().push(Provider::AgyCli);
    core.watch_ais_once().await;
    assert_eq!(server.profile_ids().await, ["antigravity", "claude", "codex"]);
    assert_eq!(announced(&mut ws).await, once);

    server.get(path).await;
    core.watch_ais_once().await;
    assert_eq!(announced(&mut ws).await, (vec![], vec![]));
}

#[tokio::test]
async fn temporarily_missing_cli_is_only_pruned_after_two_consecutive_misses() {
    let installed: Installed =
        Arc::new(Mutex::new(vec![Provider::ClaudeCli, Provider::CodexCli, Provider::AgyCli]));
    let (server, core) = Server::start_shared("Hub", true, installed.clone()).await;
    let mut ws = server.events().await;
    let once = (vec!["hub".to_owned()], vec!["hub".to_owned()]);
    assert_eq!(server.profile_ids().await, ["antigravity", "claude", "codex"]);
    assert_eq!(server.node("hub").await["primary_ai_profile_id"], "claude");

    // First miss during a brief CLI update keeps the profile and main AI intact.
    installed.lock().unwrap().retain(|p| *p != Provider::ClaudeCli);
    core.watch_ais_once().await;
    assert_eq!(server.profile_ids().await, ["antigravity", "claude", "codex"]);
    assert_eq!(server.node("hub").await["primary_ai_profile_id"], "claude");
    assert_eq!(announced(&mut ws).await, (vec![], vec![]));

    // Opening provider settings repeatedly does not advance the miss count either.
    let path = "/settings/providers";
    let (a, b) = tokio::join!(server.get(path), server.get(path));
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
    assert_eq!(server.profile_ids().await, ["antigravity", "claude", "codex"]);
    assert_eq!(announced(&mut ws).await, (vec![], vec![]));

    // Once the CLI comes back, the miss state resets.
    installed.lock().unwrap().push(Provider::ClaudeCli);
    core.watch_ais_once().await;
    assert_eq!(server.profile_ids().await, ["antigravity", "claude", "codex"]);
    assert_eq!(announced(&mut ws).await, (vec![], vec![]));

    // Missing again requires two consecutive watch checks before pruning.
    installed.lock().unwrap().retain(|p| *p != Provider::ClaudeCli);
    core.watch_ais_once().await;
    assert_eq!(server.profile_ids().await, ["antigravity", "claude", "codex"]);
    assert_eq!(server.node("hub").await["primary_ai_profile_id"], "claude");

    core.watch_ais_once().await;
    assert_eq!(server.profile_ids().await, ["antigravity", "codex"]);
    assert_eq!(server.node("hub").await["primary_ai_profile_id"], "antigravity");
    assert_eq!(announced(&mut ws).await, once);

    // Explicit manual discovery still prunes immediately.
    installed.lock().unwrap().retain(|p| *p != Provider::CodexCli);
    assert_eq!(server.post("/discover", Value::Null).await.0, StatusCode::OK);
    assert_eq!(server.profile_ids().await, ["antigravity"]);
    assert_eq!(announced(&mut ws).await, once);
}

#[tokio::test]
async fn newly_installed_ais_of_remote_nodes_are_synced_by_themselves() {
    let installed: Installed = Arc::new(Mutex::new(vec![Provider::ClaudeCli]));
    let (remote, remote_core) = Server::start_shared("Nas", false, installed.clone()).await;
    let usual = Arc::new(Mutex::new(vec![Provider::ClaudeCli]));
    let (server, core) = Server::start_shared("Hub", true, usual).await;
    let body = json!({"id": "nas", "name": "NAS", "os": "linux", "address": remote.address,
        "api_token": TOKEN});
    server.post("/nodes", body).await;
    assert_eq!(server.post("/nodes/nas/sync", Value::Null).await.1["ok"], true);
    assert_eq!(server.profile_ids().await, ["claude", "nas:claude"]);
    let mut ws = events_after_snapshot(&server, 2).await;
    let once = (vec!["nas".to_owned()], vec!["nas".to_owned()]);

    let path = "/nodes/nas/settings/providers";
    installed.lock().unwrap().push(Provider::CodexCli);
    assert_eq!(server.get(path).await.0, StatusCode::OK);
    assert_eq!(server.profile_ids().await, ["claude", "nas:claude", "nas:codex"]);
    assert_eq!(announced(&mut ws).await, once);

    // The remote finds it on its own, and this server hears of it in its next round.
    installed.lock().unwrap().push(Provider::AgyCli);
    remote_core.watch_ais_once().await;
    core.watch_ais_once().await;
    let ids = ["claude", "nas:antigravity", "nas:claude", "nas:codex"];
    assert_eq!(server.profile_ids().await, ids);
    assert_eq!(announced(&mut ws).await, once);

    // Another main AI counts as a change too.
    remote_core.store.set_primary_ai("nas", "codex").await.unwrap();
    core.watch_ais_once().await;
    assert_eq!(server.node("nas").await["primary_ai_profile_id"], "nas:codex");
    assert_eq!(announced(&mut ws).await, once);

    server.get(path).await;
    core.watch_ais_once().await;
    assert_eq!(announced(&mut ws).await, (vec![], vec![]));

    // One that is gone is skipped without holding up the rest.
    server.call(Method::PATCH, "/nodes/nas", json!({"address": "127.0.0.1:1"})).await;
    core.watch_ais_once().await;
    assert_eq!(server.profile_ids().await, ids);
}

#[tokio::test]
async fn models_are_listed_for_local_and_remote_nodes() {
    let remote = Server::start_as("Nas", false, &[]).await;
    let server = Server::start_with(true, &[]).await;
    let body = json!({"id": "nas", "name": "NAS", "os": "linux", "address": remote.address,
        "api_token": TOKEN});
    server.post("/nodes", body).await;

    let tags = || async { axum::Json(json!({"models": [{"name": "qwen3"}, {"name": "qwen3"}]})) };
    let app = axum::Router::new().route("/api/tags", axum::routing::get(tags));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let set = async |server: &Server, url: &str| {
        let path = "/settings/providers/ollama";
        server.call(Method::PUT, path, json!({"base_url": url})).await
    };
    // Only the remote machine can reach its Ollama.
    set(&remote, &url).await;
    set(&server, "http://127.0.0.1:1").await;
    let live = (StatusCode::OK, json!({"models": ["qwen3"], "source": "live"}));
    assert_eq!(server.get("/nodes/nas/providers/ollama/models").await, live);
    assert_eq!(remote.get("/providers/ollama/models").await, live);
    let (status, local) = server.get("/nodes/hub/providers/ollama/models").await;
    assert_eq!((status, &local["source"]), (StatusCode::OK, &json!("catalog")));

    let (_, codex) = server.get("/providers/codex-cli/models").await;
    assert!(codex["models"][0].is_string());
    if codex["source"] == "catalog" {
        assert_eq!(codex["models"][0], "gpt-6.3-astra");
    } else {
        assert_eq!(codex["source"], "live");
    }
    for path in ["/nodes/hub/providers/nope/models", "/nodes/nope/providers/ollama/models"] {
        assert_eq!(server.get(path).await.0, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn remote_profiles_are_synced() {
    let remote = Server::start_with(true, &[Provider::AgyCli, Provider::CodexCli]).await;
    let server = Server::start_with(false, &[Provider::ClaudeCli]).await;
    let body = json!({"id": "nas", "name": "NAS", "os": "linux", "address": remote.address,
        "api_token": TOKEN});
    let (status, node) = server.post("/nodes", body).await;
    assert_eq!((status, &node["has_api_token"]), (StatusCode::CREATED, &json!(true)));
    assert!(!node.to_string().contains(TOKEN) && node["has_gui"] == false, "{node}");

    let mut ws = events_after_snapshot(&server, 2).await;
    let (_, ping) = server.post("/nodes/nas/ping", Value::Null).await;
    assert_eq!((&ping["ok"], &ping["synced_profiles"]), (&json!(true), &json!(2)), "{ping}");
    let ClientEvent::NodeStatus(node) = next_event(&mut ws).await else { panic!() };
    assert_eq!(node.primary_ai_profile_id.as_deref(), Some("nas:antigravity"));
    assert!(node.has_gui && node.has_api_token && node.mode == NodeMode::Connected);
    let updated = ClientEvent::ProfilesUpdated { node_id: "nas".into() };
    assert_eq!(next_event(&mut ws).await, updated);
    assert_eq!(server.profile_ids().await, ["claude", "nas:antigravity", "nas:codex"]);
    let (_, profiles) = server.get("/profiles").await;
    let agy = profiles.as_array().unwrap().iter().find(|p| p["id"] == "nas:antigravity").unwrap();
    assert_eq!((&agy["default_node_id"], &agy["home_dir"]), (&json!("nas"), &Value::Null));

    // Two servers that know each other do not copy profiles back and forth.
    let body = json!({"id": "mac", "name": "Mac", "os": "macos", "address": server.address,
        "api_token": TOKEN});
    remote.post("/nodes", body).await;
    assert_eq!(remote.post("/nodes/mac/sync", Value::Null).await.1["synced_profiles"], 1);
    assert_eq!(remote.profile_ids().await, ["antigravity", "codex", "mac:claude"]);

    // Changes on the remote arrive; what is gone there goes here, unless it is in use.
    let edit = json!({"name": "My Codex"});
    remote.call(Method::PATCH, "/profiles/codex", edit).await;
    let custom = json!({"name": "Temp", "provider": "ollama", "default_node_id": "hub"});
    remote.post("/profiles", custom).await;
    let (_, sync) = server.post("/nodes/nas/sync", Value::Null).await;
    assert_eq!((&sync["ok"], &sync["synced_profiles"]), (&json!(true), &json!(3)), "{sync}");
    let moved = json!({"default_node_id": "mac"});
    remote.call(Method::PATCH, "/profiles/temp", moved).await;
    server.post("/nodes/nas/sync", Value::Null).await;
    assert_eq!(server.profile_ids().await, ["claude", "nas:antigravity", "nas:codex"]);
    assert!(server.get("/profiles").await.1.to_string().contains("My Codex"));

    // A restart of this server leaves the copies alone.
    let data = server.dir.path().join("data");
    open_with(&data, false, &[Provider::ClaudeCli]).await;
    assert_eq!(server.profile_ids().await.len(), 3);

    let deleted = server.call(Method::DELETE, "/nodes/nas", Value::Null).await;
    assert_eq!(deleted.0, StatusCode::NO_CONTENT);
    assert_eq!(server.profile_ids().await, ["claude"]);
}

#[tokio::test]
async fn changing_the_main_host_moves_no_ai() {
    let remote = Server::start_as("Nas", false, &[Provider::ClaudeCli]).await;
    let server = Server::start_with(true, &[Provider::ClaudeCli, Provider::AgyCli]).await;
    let body = json!({"id": "nas", "name": "NAS", "os": "linux", "address": remote.address,
        "api_token": TOKEN});
    server.post("/nodes", body).await;
    assert_eq!(server.post("/nodes/nas/ping", Value::Null).await.1["ok"], true);

    let homes = async || {
        let (_, profiles) = server.get("/profiles").await;
        let mut homes: Vec<_> = (profiles.as_array().unwrap().iter())
            .map(|p| (p["id"].as_str().unwrap().to_owned(), p["default_node_id"].clone()))
            .collect();
        homes.sort_by(|a, b| a.0.cmp(&b.0));
        homes
    };
    let expected = [("antigravity", "hub"), ("claude", "hub"), ("nas:claude", "nas")]
        .map(|(id, node)| (id.to_owned(), json!(node)));
    assert_eq!(homes().await, expected);

    // As left behind by earlier versions.
    let file = server.dir.path().join("data").join("kame.db");
    let db = sqlx::SqlitePool::connect(&format!("sqlite:{}", file.display())).await.unwrap();
    let forget = "UPDATE ai_profiles SET default_node_id = NULL WHERE default_node_id = 'hub'";
    assert_eq!(sqlx::query(forget).execute(&db).await.unwrap().rows_affected(), 2);

    let (status, main) = server.post("/nodes/nas/set-main", Value::Null).await;
    assert_eq!((status, &main["is_main_host"]), (StatusCode::OK, &json!(true)));
    for _ in 0..2 {
        assert_eq!(server.post("/discover", Value::Null).await.0, StatusCode::OK);
        assert_eq!(homes().await, expected);
        assert_eq!(server.post("/nodes/nas/sync", Value::Null).await.1["synced_profiles"], 1);
        assert_eq!(homes().await, expected);
    }
    assert_eq!(server.node("hub").await["primary_ai_profile_id"], "claude");
    assert_eq!(server.node("nas").await["primary_ai_profile_id"], "nas:claude");

    // One made by hand belongs to this machine as well, also once its node is cleared.
    let body = json!({"name": "Mine", "provider": "ollama"});
    assert_eq!(server.post("/profiles", body).await.1["default_node_id"], "hub");
    let clear = json!({"default_node_id": ""});
    let (_, mine) = server.call(Method::PATCH, "/profiles/mine", clear).await;
    assert_eq!(mine["default_node_id"], "hub");
}

#[tokio::test]
async fn provider_settings_of_remote_nodes_are_proxied() {
    const KEY: &str = "AIzaSyAbcdefghijklmnopqrstuvwxyz";
    let remote = Server::start_with(false, &[Provider::AgyCli]).await;
    let server = Server::start_with(true, &[Provider::ClaudeCli]).await;
    let body = json!({"id": "nas", "name": "NAS", "os": "linux", "address": remote.address});
    server.post("/nodes", body).await;
    let providers = "/nodes/nas/settings/providers";
    let patch = async |body: Value| server.call(Method::PATCH, "/nodes/nas", body).await;

    // Neither a missing nor a wrong token gets through, but the server is alive.
    for (token, hint) in [("", "토큰이 없습니다"), ("wrong", "토큰을 거부했습니다")]
    {
        let (status, node) = patch(json!({"api_token": token})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(node["has_api_token"], !token.is_empty());
        let (status, error) = server.get(providers).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(error["error"].as_str().unwrap().contains(hint), "{error}");
        let (_, sync) = server.post("/nodes/nas/sync", Value::Null).await;
        assert_eq!((&sync["ok"], &sync["status"]), (&json!(false), &json!("connected")));
        assert_eq!(server.post("/nodes/nas/ping", Value::Null).await.1["ok"], true);
    }
    assert_eq!(patch(json!({"api_token": "a b"})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(patch(json!({"name": " "})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(patch(json!({"address": "ssh://x"})).await.0, StatusCode::BAD_REQUEST);
    patch(json!({"api_token": TOKEN})).await;
    let (_, node) = patch(json!({"name": "My NAS", "accent_color": "#fff"})).await;
    assert_eq!((&node["name"], &node["has_api_token"]), (&json!("My NAS"), &json!(true)));
    assert_eq!(node["address"], json!(remote.address));

    let (status, all) = server.get(providers).await;
    assert_eq!((status, &all), (StatusCode::OK, &remote.get("/settings/providers").await.1));
    let (status, found) = server.post("/nodes/nas/discover", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["detected"], json!(["agy-cli"]));
    assert_eq!(found["profiles"][0]["id"], "nas:antigravity");

    // The key is saved there and not here, and its AI shows up at once.
    let put = async |provider: &str, body: Value| {
        server.call(Method::PUT, &format!("{providers}/{provider}"), body).await
    };
    let (status, saved) = put("anthropic", json!({"api_key": KEY})).await;
    assert_eq!((status, &saved["api_key_masked"]), (StatusCode::OK, &json!("AIza...wxyz")));
    assert_eq!(remote.get("/settings/providers").await.1[0]["has_api_key"], true);
    assert_eq!(server.get("/settings/providers").await.1[0]["has_api_key"], false);
    assert_eq!(server.profile_ids().await, ["claude", "nas:antigravity", "nas:claude-api"]);

    let (status, error) = put("ollama", json!({"api_key": "k"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(error["error"].as_str().unwrap().contains("does not use api_key"), "{error}");
    assert_eq!(put("..%2F..%2Fnodes", json!({})).await.0, StatusCode::NOT_FOUND);
    put("ollama", json!({"base_url": "http://127.0.0.1:1"})).await;
    let (status, test) = server.post(&format!("{providers}/ollama/test"), Value::Null).await;
    assert_eq!((status, &test["ok"]), (StatusCode::OK, &json!(false)));

    patch(json!({"address": "127.0.0.1:1"})).await;
    let (status, error) = server.get(providers).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(error["error"].as_str().unwrap().contains("연결할 수 없습니다"), "{error}");
    patch(json!({"address": ""})).await;
    assert_eq!(server.get(providers).await.0, StatusCode::BAD_REQUEST);
}

/// Server A with server B ("MyServer") paired into it.
async fn paired() -> (Server, Server) {
    let a = Server::start_with(false, &[Provider::ClaudeCli]).await;
    let b = Server::start_as("MyServer", true, &[Provider::AgyCli, Provider::CodexCli]).await;
    let (status, node) = a.post("/nodes/pair", json!({"pairing_code": b.code().await})).await;
    assert_eq!(status, StatusCode::CREATED, "{node}");
    assert_eq!((&node["id"], &node["mode"]), (&json!("myserver"), &json!("connected")));
    (a, b)
}

impl Server {
    /// The pairing code, with the address the tests really listen on.
    async fn code(&self) -> String {
        let (status, info) = self.get("/pair").await;
        assert_eq!(status, StatusCode::OK, "{info}");
        let host = info["host"].as_str().unwrap();
        let port = self.address.rsplit(':').next().unwrap();
        assert!(host.ends_with(&format!(":{port}")), "{host}");
        assert_eq!(info["loopback_only"], true);
        info["pairing_code"].as_str().unwrap().replace(host, &self.address)
    }

    async fn session(&self, body: Value) -> String {
        let (status, session) = self.post("/sessions", body).await;
        assert_eq!(status, StatusCode::CREATED, "{session}");
        session["id"].as_str().unwrap().to_owned()
    }

    async fn say(&self, session: &str, content: &str) -> (StatusCode, Value) {
        self.post(&format!("/sessions/{session}/messages"), json!({"content": content})).await
    }
}

#[tokio::test]
async fn servers_are_paired_with_a_code() {
    let (a, b) = paired().await;
    let (_, info) = b.get("/pair").await;
    assert_eq!((&info["name"], &info["os"]), (&json!("MyServer"), &json!(Os::current())));
    let code = info["pairing_code"].as_str().unwrap();
    assert!(code.starts_with("kame://pair?host=") && code.contains("&name=MyServer&os="), "{code}");
    assert!(code.ends_with(&format!("&token={TOKEN}")), "{code}");

    let node = a.node("myserver").await;
    assert_eq!((&node["address"], &node["has_api_token"]), (&json!(b.address), &json!(true)));
    assert_eq!(node["primary_ai_profile_id"], "myserver:antigravity");
    assert_eq!(a.profile_ids().await, ["claude", "myserver:antigravity", "myserver:codex"]);

    // Pairing again updates the node, also one that was renamed here.
    a.call(Method::PATCH, "/nodes/myserver", json!({"name": "Other", "api_token": "old"})).await;
    let body = json!({"pairing_code": b.code().await});
    let (status, node) = a.post("/nodes/pair", body).await;
    assert_eq!((status, &node["id"]), (StatusCode::CREATED, &json!("myserver")));
    assert_eq!((&node["name"], &node["mode"]), (&json!("MyServer"), &json!("connected")));
    assert_eq!(a.get("/nodes").await.1.as_array().unwrap().len(), 2);

    // A different server of the same name, as the token shows, is a new node.
    let code = "kame://pair?host=127.0.0.1:1&name=MyServer&os=linux&token=other";
    let (status, node) = a.post("/nodes/pair", json!({"pairing_code": code})).await;
    assert_eq!((status, &node["id"]), (StatusCode::CREATED, &json!("myserver-2")));
    assert_eq!(node["mode"], "offline");
    assert_eq!(a.node("myserver").await["address"], json!(b.address));

    for bad in [a.code().await, "nonsense".into(), code.replace("os=linux", "os=beos")] {
        let (status, error) = a.post("/nodes/pair", json!({"pairing_code": bad})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    }
}

#[tokio::test]
async fn chats_run_on_the_server_of_their_ai() {
    let (a, b) = paired().await;
    let mut ws = events_after_snapshot(&a, 2).await;
    let id = a.session(json!({"ai_profile_id": "myserver:codex"})).await;
    let (status, reply) = a.say(&id, "hi").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["assistant_message"]["content"], "echo:hi #1");
    assert_eq!(reply["assistant_message"]["session_id"], json!(id));
    assert_eq!(reply["usage"]["provider"], "codex-cli");

    let pulse = |active| ClientEvent::NodeActivity {
        from_node_id: "hub".into(),
        to_node_id: "myserver".into(),
        kind: "chat".into(),
        active,
    };
    // Only the turn here is announced, not the one of B.
    assert_eq!(turn_state(next_event(&mut ws).await).0, "running");
    assert_eq!(next_event(&mut ws).await, pulse(true));
    // As many deltas as arrived before the whole reply did.
    let done = loop {
        match next_event(&mut ws).await {
            ClientEvent::MessageDelta { session_id, .. } => assert_eq!(session_id, id),
            other => break other,
        }
    };
    assert!(matches!(done, ClientEvent::MessageDone(m)
        if m.session_id == id && m.content == "echo:hi #1"));
    assert!(matches!(next_event(&mut ws).await, ClientEvent::UsageRecorded { session_id, .. }
        if session_id == id));
    assert_eq!(next_event(&mut ws).await, pulse(false));
    assert_eq!(turn_state(next_event(&mut ws).await), ("done".into(), None));

    // It ran on B, in one session that goes on and follows the chosen model.
    let model = json!({"model": "gpt-x", "effort": "max"});
    a.call(Method::PATCH, &format!("/sessions/{id}/model"), model).await;
    let (_, reply) = a.say(&id, "more").await;
    assert_eq!(reply["assistant_message"]["content"], "echo:more #3");
    assert_eq!(reply["usage"]["model"], "gpt-x");
    let (_, sessions) = b.get("/sessions").await;
    assert_eq!(sessions.as_array().unwrap().len(), 1);
    assert_eq!(
        (&sessions[0]["ai_profile_id"], &sessions[0]["node_id"]),
        (&json!("codex"), &json!("myserver"))
    );
    assert_eq!(sessions[0]["effort"], "max");
    let path = format!("/sessions/{id}/messages");
    assert_eq!(a.get(&path).await.1.as_array().unwrap().len(), 4);
    for server in [&a, &b] {
        assert_eq!(server.get("/usage/summary").await.1["totals"]["requests"], 2);
    }

    // Clearing the model and switching the AI reach B too.
    let change = json!({"ai_profile_id": "myserver:antigravity"});
    a.call(Method::PATCH, &format!("/sessions/{id}/model"), change).await;
    let (_, reply) = a.say(&id, "again").await;
    assert_eq!(
        (&reply["usage"]["provider"], &reply["usage"]["model"]),
        (&json!("agy-cli"), &json!(""))
    );
    assert_eq!(reply["assistant_message"]["content"], "echo:again #5");

    // Switched to an AI of this machine, the conversation goes on here.
    let path = format!("/sessions/{id}/model");
    let (_, moved) = a.call(Method::PATCH, &path, json!({"ai_profile_id": "claude"})).await;
    assert_eq!(moved["node_id"], "hub");
    assert_eq!(a.say(&id, "here").await.1["usage"]["provider"], "claude-cli");
    assert_eq!(b.get("/usage/summary").await.1["totals"]["requests"], 3);
}

#[tokio::test]
async fn remote_replies_are_streamed_while_they_are_written() {
    let (a, b) = paired().await;
    let id = a.session(json!({"ai_profile_id": "myserver:codex"})).await;
    let mut ws = events_after_snapshot(&a, 2).await;
    // Another chat on that server at the same time stays out of it.
    let other = b.session(json!({"ai_profile_id": "antigravity"})).await;
    let (said, _, ()) = tokio::join!(a.say(&id, "in parts"), b.say(&other, "in parts"), async {
        let mut deltas = Vec::new();
        let done = loop {
            match next_event(&mut ws).await {
                ClientEvent::MessageDelta { session_id, message_id, text } => {
                    assert_eq!(session_id, id);
                    deltas.push((message_id, text));
                }
                ClientEvent::MessageDone(message) => break message,
                _ => {}
            }
        };
        assert_eq!(deltas, [(done.id.clone(), "one".into()), (done.id, " two".to_owned())]);
        assert_eq!(done.content, "one two");
    });
    assert_eq!(said.0, StatusCode::OK, "{}", said.1);

    // One that never ends shows up as well.
    let prompt = format!("forever {}", b.dir.path().join("dropped").display());
    let (said, ()) = tokio::join!(a.say(&id, &prompt), async {
        wait_for(&mut ws, |e| matches!(e, ClientEvent::MessageDelta { .. })).await;
        a.post(&format!("/sessions/{id}/cancel"), Value::Null).await;
    });
    assert_eq!(said.0.as_u16(), 499, "{}", said.1);
}

/// Forwards connections to a server, except for those to its events.
async fn without_events(server: String) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let server = server.clone();
            tokio::spawn(async move {
                let mut start = [0; 7];
                client.peek(&mut start).await.unwrap();
                if &start == b"GET /ws" {
                    return;
                }
                let mut upstream = tokio::net::TcpStream::connect(server).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            });
        }
    });
    address
}

#[tokio::test]
async fn remote_chats_work_without_live_events() {
    let (a, b) = paired().await;
    let address = without_events(b.address.clone()).await;
    a.call(Method::PATCH, "/nodes/myserver", json!({"address": address})).await;
    let id = a.session(json!({"ai_profile_id": "myserver:codex"})).await;
    let (status, reply) = a.say(&id, "hi").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["assistant_message"]["content"], "echo:hi #1");
}

#[tokio::test]
async fn claude_goes_on_with_its_own_session() {
    let server = Server::start().await;
    let id = server.session(json!({"ai_profile_id": "claude"})).await;
    let model = format!("/sessions/{id}/model");
    let say = async |prompt: &str| {
        let (status, reply) = server.say(&id, prompt).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        reply["assistant_message"]["content"].as_str().unwrap().to_owned()
    };
    assert_eq!(say("session").await, "new");
    assert_eq!(say("session").await, "after session");
    // A lost session is replaced without the user noticing.
    assert_eq!(say("expired").await, "new");
    assert_eq!(say("session").await, "after expired");
    // Failures that have nothing to do with it are still reported.
    assert_eq!(server.say(&id, "fail").await.0, StatusCode::BAD_GATEWAY);
    assert_eq!(say("session").await, "new");

    // Another model can go on with it. Naming the same AI again changes nothing, as
    // other servers do with every message.
    server.call(Method::PATCH, &model, json!({"ai_profile_id": "claude", "model": "m"})).await;
    assert_eq!(say("session").await, "after session");
    for ai in ["openai", "claude"] {
        server.call(Method::PATCH, &model, json!({"ai_profile_id": ai})).await;
    }
    assert_eq!(say("session").await, "new");

    let (_, done) = server.post(&format!("/sessions/{id}/compact"), Value::Null).await;
    assert_eq!(done["compacted"], true, "{done}");
    assert_eq!(say("session").await, "new");

    // The summary is not lost when many messages follow it.
    for n in 0..20 {
        say(&n.to_string()).await;
    }
    let history = say("history").await;
    assert!(history.starts_with("user: [이전 대화 요약]"), "{history}");
    assert!(history.ends_with("assistant: echo:19 #31\nuser: history"), "{history}");
}

#[tokio::test]
async fn failed_remote_chats_are_reported() {
    let (a, b) = paired().await;
    let id = a.session(json!({"ai_profile_id": "myserver:codex"})).await;
    let mut ws = events_after_snapshot(&a, 2).await;
    let (status, error) = a.say(&id, "fail").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(error["error"].as_str().unwrap().contains("backend exploded"), "{error}");
    let is_active = |e| matches!(e, ClientEvent::NodeActivity { active, .. } if active);
    assert_eq!(turn_state(next_event(&mut ws).await).0, "running");
    assert!(is_active(next_event(&mut ws).await));
    assert!(matches!(next_event(&mut ws).await, ClientEvent::MessageFailed { .. }));
    assert!(matches!(next_event(&mut ws).await, ClientEvent::NodeActivity { active: false, .. }));
    assert_eq!(a.say(&id, "hi").await.0, StatusCode::OK);

    // A remote that forgot the session gets a new one.
    let db = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        b.dir.path().join("data/kame.db").display()
    ))
    .await
    .unwrap();
    for table in ["messages", "sessions"] {
        sqlx::query(&format!("DELETE FROM {table}")).execute(&db).await.unwrap();
    }
    assert_eq!(a.say(&id, "hi").await.1["assistant_message"]["content"], "echo:hi #1");

    // The AI of one node cannot be used on another.
    let elsewhere = json!({"id": "nas", "name": "NAS", "os": "linux", "address": b.address, "api_token": TOKEN});
    a.post("/nodes", elsewhere).await;
    let mixed = a.session(json!({"ai_profile_id": "myserver:codex", "node_id": "nas"})).await;
    assert_eq!(a.say(&mixed, "hi").await.0, StatusCode::BAD_REQUEST);

    for (change, expected) in [
        (json!({"api_token": "wrong"}), StatusCode::UNAUTHORIZED),
        (json!({"api_token": ""}), StatusCode::UNAUTHORIZED),
        (json!({"address": ""}), StatusCode::BAD_REQUEST),
    ] {
        a.call(Method::PATCH, "/nodes/myserver", change).await;
        assert_eq!(a.say(&id, "hi").await.0, expected);
    }
}

#[tokio::test]
async fn legacy_desktop_requires_a_bound_approval_and_never_replays_uncertain_input() {
    use axum::{
        routing::{get, post},
        Json, Router,
    };
    let (hub, node) = paired().await;
    let base = "/nodes/myserver/computer-use";
    let enabled = hub.call(Method::PATCH, base, json!({"computer_use_enabled":true})).await;
    assert_eq!(enabled.0, StatusCode::OK);
    let identity = node.get("/node").await.1;
    let path = format!("/api/v1/nodes/{}/computer-use", identity["id"].as_str().unwrap());
    let (tx, mut rx) = mpsc::unbounded_channel();
    // Pause the legacy identity lookup after the v2 probe returns 404.
    let pause = Arc::new(Mutex::new(0usize));
    let countdown = pause.clone();
    let barrier = Arc::new(Barrier::new(2));
    let lookup = barrier.clone();
    let app = Router::new()
        .route(
            "/api/v1/node",
            get(move || {
                let identity = identity.clone();
                let lookup = lookup.clone();
                let block = {
                    let mut remaining = countdown.lock().unwrap();
                    let last = *remaining == 1;
                    *remaining = remaining.saturating_sub(1);
                    last
                };
                async move {
                    if block {
                        lookup.wait().await;
                        lookup.wait().await;
                    }
                    Json(identity)
                }
            }),
        )
        .route(
            &path,
            post(move |Json(action): Json<Value>| async move {
                tx.send(action).unwrap();
                StatusCode::BAD_GATEWAY
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move { axum::serve(listener, app).await });
    assert_eq!(
        hub.call(Method::PATCH, "/nodes/myserver", json!({"address":address})).await.0,
        StatusCode::OK
    );
    let act = format!("{base}/act");
    let mut request = json!({"task_id":"one","epoch":1,"seq":1,
        "action":{"type":"click","x":1,"y":2},"target_label":"삭제"});
    assert_eq!(hub.post(&act, request.clone()).await.1["status"], "lease_conflict");
    let lease = format!("{base}/lease");
    assert_eq!(hub.post(&lease, json!({"task_id":"one","ttl_ms":30000})).await.1["granted"], true);
    assert_eq!(hub.post(&lease, json!({"task_id":"two","ttl_ms":30000})).await.1["granted"], false);
    let (_, challenge) = hub.post(&act, request.clone()).await;
    assert_eq!(challenge["status"], "needs_approval", "{challenge}");
    assert!(challenge["approval_id"].is_string());
    request["approval_id"] = challenge["approval_id"].clone();
    for (key, value) in [
        ("task_id", json!("two")),
        ("epoch", json!(2)),
        ("target_label", json!("제거")),
        ("action", json!({"type":"click","x":3,"y":4})),
    ] {
        let mut changed = request.clone();
        changed[key] = value;
        let (status, body) = hub.post(&act, changed).await;
        match key {
            "task_id" => assert_eq!(body["status"], "lease_conflict"),
            "epoch" => assert_eq!(body["status"], "rejected_stale"),
            _ => assert_eq!(status, StatusCode::CONFLICT),
        }
    }
    assert!(rx.try_recv().is_err());
    assert_eq!(hub.post(&act, request.clone()).await.0, StatusCode::BAD_GATEWAY);
    assert_eq!(rx.try_recv().unwrap(), request["action"]);
    assert_eq!(hub.post(&act, request.clone()).await.0, StatusCode::BAD_GATEWAY);
    request["target_label"] = json!("Next");
    assert_eq!(hub.post(&act, request).await.0, StatusCode::CONFLICT);
    *pause.lock().unwrap() = 2;
    let next = hub.post(
        &act,
        json!({"task_id":"one","epoch":1,"seq":2,
        "action":{"type":"type_text","text":"hello"}}),
    );
    let cancel = async {
        barrier.wait().await;
        let response =
            hub.post(&format!("{base}/fence"), json!({"task_id":"one","reason":"abort"})).await;
        assert_eq!(response.0, StatusCode::OK);
        barrier.wait().await;
    };
    let ((_, reply), ()) =
        tokio::time::timeout(Duration::from_secs(10), async { tokio::join!(next, cancel) })
            .await
            .unwrap();
    assert_eq!(reply["status"], "rejected_stale", "{reply}");
    assert_eq!(hub.post(&lease, json!({"task_id":"one","ttl_ms":30000})).await.1["granted"], false);
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn remote_files_and_desktops_are_proxied() {
    let (a, b) = paired().await;
    let root = b.dir.path().join("app");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("안녕 & hi.txt"), "hello").unwrap();
    // Registered only on A; B learns of it on first use, and only once.
    let body = json!({"name": "app", "root_path": root, "node_id": "myserver"});
    let (_, project) = a.post("/projects", body).await;
    let id = project["id"].as_str().unwrap();
    let files = |op: &str, path: &str| format!("/nodes/myserver/{op}?project_id={id}&path={path}");
    for _ in 0..2 {
        let (status, tree) = a.get(&files("files/tree", "")).await;
        assert_eq!(status, StatusCode::OK, "{tree}");
        assert_eq!(tree["entries"][0]["name"], "안녕 & hi.txt");
    }
    let (_, projects) = b.get("/projects").await;
    assert_eq!(projects.as_array().unwrap().len(), 1);

    let path = files("files/content", "%EC%95%88%EB%85%95%20%26%20hi.txt");
    assert_eq!(a.get(&path).await.1["content"], "hello");
    let (status, saved) = a.call(Method::PUT, &path, json!({"content": "changed"})).await;
    assert_eq!((status, &saved["size"]), (StatusCode::OK, &json!(7)));
    assert_eq!(std::fs::read_to_string(root.join("안녕 & hi.txt")).unwrap(), "changed");

    // B's answers keep their status.
    let outside = a.get(&files("files/content", "../data/token")).await;
    assert_eq!(outside.0, StatusCode::FORBIDDEN, "{}", outside.1);
    assert_eq!(a.get(&files("files/content", "nope")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        a.get(&files("git/diff", "")).await.0,
        b.get(&format!(
            "/nodes/myserver/git/diff?project_id={}",
            projects[0]["id"].as_str().unwrap()
        ))
        .await
        .0
    );

    // B's own project ids work as well, but not those of other nodes.
    let own =
        format!("/nodes/myserver/files/tree?project_id={}", projects[0]["id"].as_str().unwrap());
    assert_eq!(a.get(&own).await.0, StatusCode::OK);
    let local = a.project().await;
    let wrong = format!("/nodes/myserver/files/tree?project_id={}", local["id"].as_str().unwrap());
    assert_eq!(a.get(&wrong).await.0, StatusCode::BAD_REQUEST);

    // Chats in the project run in it.
    let chat = a.session(json!({"ai_profile_id": "myserver:codex", "project_id": id})).await;
    assert_eq!(a.say(&chat, "hi").await.0, StatusCode::OK);
    assert_eq!(b.get("/sessions").await.1[0]["project_id"], projects[0]["id"]);

    // Toggling Computer Use on the hub propagates consent to the remote machine.
    let desktop = "/nodes/myserver/computer-use";
    let windows = json!({"type": "list_windows"});
    assert_eq!(a.post(desktop, windows.clone()).await.0, StatusCode::FORBIDDEN);
    let (status, updated) =
        a.call(Method::PATCH, desktop, json!({"computer_use_enabled": true})).await;
    assert_eq!((status, &updated["computer_use_enabled"]), (StatusCode::OK, &json!(true)));
    assert_eq!(b.get("/node").await.1["computer_use_enabled"], json!(true));
    let (status, result) = a.post(desktop, windows.clone()).await;
    assert_eq!((status, &result["windows"][0]["app"]), (StatusCode::OK, &json!("Editor")));
    let click = json!({"type": "click", "x": 1, "y": 1});
    assert_eq!(a.post(desktop, click).await.0, StatusCode::FORBIDDEN);

    // Turning it off on the hub also revokes it on the remote machine.
    let (status, updated) =
        a.call(Method::PATCH, desktop, json!({"computer_use_enabled": false})).await;
    assert_eq!((status, &updated["computer_use_enabled"]), (StatusCode::OK, &json!(false)));
    assert_eq!(b.get("/node").await.1["computer_use_enabled"], json!(false));
    assert_eq!(a.post(desktop, windows).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn persona_is_saved_and_validated() {
    let server = Server::start().await;
    let path = "/profiles/claude/persona";
    let (status, empty) = server.get(path).await;
    assert_eq!(status, StatusCode::OK);
    let expected = json!({"ai_profile_id": "claude", "role_title": "", "role_description": "",
        "soul_md": "", "memory_md": "", "server_memory": true, "permission_mode": null});
    assert_eq!(empty, expected);

    let mut ws = server.events().await;
    let body = json!({"role_title": " Infra\nlead ", "role_description": "Keeps servers up.",
        "soul_md": "Be brief.", "memory_md": "- likes 거북이"});
    let (status, saved) = server.call(Method::PUT, path, body).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["role_title"], "Infra lead");
    assert_eq!(server.get(path).await.1, saved);
    assert!(matches!(next_event(&mut ws).await, ClientEvent::ProfilesUpdated { .. }));
    let dir = server.dir.path().join("data/profiles/claude");
    assert_eq!(std::fs::read_to_string(dir.join("SOUL.md")).unwrap(), "Be brief.");
    // The main AI writes the memory of the server.
    let server_memory = server.dir.path().join("data/server/MEMORY.md");
    assert_eq!(std::fs::read_to_string(server_memory).unwrap(), "- likes 거북이");
    assert!(!dir.join("MEMORY.md").exists());

    // Fields left out stay, empty ones are cleared.
    let (_, changed) = server.call(Method::PUT, path, json!({"soul_md": ""})).await;
    assert_eq!((&changed["soul_md"], &changed["memory_md"]), (&json!(""), &saved["memory_md"]));
    assert_eq!(changed["role_title"], "Infra lead");
    // Editing the profile itself does not lose the role.
    let edit = json!({"name": "Claudia"});
    let (_, profile) = server.call(Method::PATCH, "/profiles/claude", edit).await;
    assert_eq!(profile["role_title"], "Infra lead");
    server.call(Method::PUT, path, json!({"role_title": ""})).await;
    let (_, profiles) = server.get("/profiles").await;
    let claude = profiles.as_array().unwrap().iter().find(|p| p["id"] == "claude").unwrap();
    assert_eq!(claude["role_title"], Value::Null);

    // Approving everything takes the exact words, and is taken back with an empty string.
    let set = async |mode: &str| {
        server.call(Method::PUT, path, json!({"permission_mode": mode, "soul_md": ""})).await
    };
    assert_eq!(set("auto_approve").await.1["permission_mode"], "auto_approve");
    assert_eq!(set("yes").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(server.get(path).await.1["permission_mode"], "auto_approve");
    assert_eq!(set("").await.1["permission_mode"], Value::Null);

    // A refused change is refused as a whole.
    let big = json!({"soul_md": "new", "memory_md": "x".repeat(8 * 1024 + 1)});
    assert_eq!(server.call(Method::PUT, path, big).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    let big = json!({"soul_md": "x".repeat(128 * 1024 + 1)});
    assert_eq!(server.call(Method::PUT, path, big).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    let long = json!({"soul_md": "new", "role_title": "x".repeat(121)});
    assert_eq!(server.call(Method::PUT, path, long).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(server.get(path).await.1["soul_md"], "");

    assert_eq!(server.get("/profiles/nobody/persona").await.0, StatusCode::NOT_FOUND);
    for id in ["..%2F..%2Fescape", "%2E%2E", "..%5Cescape", "hub:..%2Fescape", "%2Ftmp%2Fescape"] {
        let path = format!("/profiles/{id}/persona");
        for (method, body) in [(Method::GET, Value::Null), (Method::PUT, json!({"soul_md": "x"}))] {
            let (status, _) = server.call(method, &path, body).await;
            assert!(status.is_client_error(), "{id}: {status}");
        }
    }
    assert!(!server.dir.path().join("escape").exists());
    assert_eq!(std::fs::read_dir(server.dir.path().join("data/profiles")).unwrap().count(), 1);
}

#[tokio::test]
async fn chats_know_the_cluster_and_their_persona() {
    let server = Server::start().await;
    let node = json!({"name": "myserver", "os": "linux"});
    assert_eq!(server.post("/nodes", node).await.0, StatusCode::CREATED);
    let persona = json!({"role_title": "Infra lead", "role_description": "Keeps servers up.",
        "soul_md": "Be brief.", "memory_md": "- likes turtles"});
    server.call(Method::PUT, "/profiles/claude/persona", persona).await;
    let context = async |profile: &str| {
        let (_, session) = server.post("/sessions", json!({"ai_profile_id": profile})).await;
        let path = format!("/sessions/{}/messages", session["id"].as_str().unwrap());
        let (status, reply) = server.post(&path, json!({"content": "context"})).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        reply["assistant_message"]["content"].as_str().unwrap().to_owned()
    };

    let claude = context("claude").await;
    let memory = server.dir.path().join("data/server/MEMORY.md").canonicalize().unwrap();
    let mut from = 0;
    for part in [
        "kame-shell agent: Claude (Infra lead) on Hub.\n",
        "Nodes: Hub(hub), myserver(offline)\n",
        "Runtime: kame-shell (NOT Orca; do not call orca CLI). Live status",
        "Parallel workers: `kame worker spawn \
         --ai <name> \"<prompt>\"`, `kame worker list`, `kame worker wait <id>`.\n",
        "Workers notify this chat when done. Chain background shell commands with \
         `&& kame notify \"<summary>\"` (or `|| kame notify ...`).\n",
        "run `kame ask <node> \"<msg>\"`",
        "New project/branch (shows in UI; reuse the same --name for the same git repo on another \
         node): `kame project add <path> --name <name> --git`, \
         `kame worktree create <project_id> <branch>`.\n",
        "Schedules/reminders: ALWAYS `kame automation add --name \"<title>\" \
         --cron \"<5-field cron>\"|--once <RFC3339> --prompt \"<task>\" [--discord]`, \
         NEVER crontab/built-in tools.\n",
        "Inline visuals (HTML/SVG/PNG): `::kame-visual{file=\"/abs/path.html\" \
         title=\"...\"}` or `![alt](file:///abs/path.svg)`.\n",
        memory.to_str().unwrap(),
        "Keeps servers up.",
        "Be brief.",
        "- likes turtles",
        &format!("KAME_URL=http://{}", server.address),
        &format!("KAME_TOKEN={TOKEN}"),
        "KAME_SESSION_ID=",
    ] {
        from += claude[from..].find(part).unwrap_or_else(|| panic!("{part} not in {claude}"));
    }

    // Computer Use costs nothing until it is enabled, and is withdrawn with it.
    assert!(!claude.contains("Computer Use") && !claude.contains("kame computer"), "{claude}");
    let path = "/nodes/hub/computer-use";
    server.call(Method::PATCH, path, json!({"computer_use_enabled": true})).await;
    let line = "Computer Use enabled: run `kame computer <observe|invoke|set-value|screenshot|windows|click|type|hotkey>` \
                (read saved screenshot PNG to inspect screen).\n";
    let without_session = |text: &str| text.split(" KAME_SESSION_ID=").next().unwrap().to_owned();
    let with_computer = context("claude").await.replacen(line, "", 1);
    assert_eq!(without_session(&with_computer), without_session(&claude));
    assert!(context("claude").await.contains(line));
    assert!(!context("local").await.contains("kame computer"));
    server.call(Method::PATCH, path, json!({"computer_use_enabled": false})).await;
    assert_eq!(without_session(&context("claude").await), without_session(&claude));

    // Without a shell there is nothing to run and no token to hand out.
    let local = context("local").await;
    assert!(local.contains("myserver") && !local.contains("kame ask"), "{local}");
    assert!(!local.contains("KAME_") && !local.contains('#'), "{local}");

    // A memory the AI let grow costs a limited number of tokens, and is to be tidied.
    assert!(!claude.contains("over the limit"), "{claude}");
    std::fs::write(&memory, format!("first {} last", "x".repeat(20_000))).unwrap();
    let claude = context("claude").await;
    assert!(claude.contains("first x") && claude.contains("x last"), "{claude}");
    assert!(claude.contains("It is over the limit: tidy it now."), "{claude}");
    assert!(claude.len() < 9900, "{}", claude.len());
}

#[tokio::test]
async fn chats_start_a_memory_that_costs_nothing_while_it_is_empty() {
    let server = Server::start().await;
    let id = server.session(json!({"ai_profile_id": "claude"})).await;
    let context = async || {
        let (_, reply) = server.say(&id, "context").await;
        reply["assistant_message"]["content"].as_str().unwrap().to_owned()
    };
    assert!(!context().await.contains('#'));
    let memory = server.dir.path().join("data/server/MEMORY.md");
    let template = std::fs::read_to_string(&memory).unwrap();
    assert_eq!(template, "# 개인 취향\n\n# 프로젝트\n\n# 노드 정보\n");
    std::fs::write(&memory, template.replace("프로젝트\n", "프로젝트\n- kame\n")).unwrap();
    let context = context().await;
    assert!(context.contains("# MEMORY.md\n# 프로젝트\n- kame\n"), "{context}");
    assert!(!context.contains("노드 정보"), "{context}");
}

#[tokio::test]
async fn the_memory_of_the_main_ai_stays_with_the_server() {
    let server = Server::start().await;
    // What the main AI remembered before the server had a memory is kept.
    let own = server.dir.path().join("data/profiles/claude");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("MEMORY.md"), "- no GPU here").unwrap();
    let persona = async |id: &str| server.get(&format!("/profiles/{id}/persona")).await.1;
    assert_eq!(persona("claude").await["memory_md"], "- no GPU here");
    let planet = json!({"memory_md": "- reviews only"});
    server.call(Method::PUT, "/profiles/openai/persona", planet).await;
    assert_eq!(persona("openai").await["server_memory"], false);
    let context = async |profile: &str| {
        let id = server.session(json!({"ai_profile_id": profile})).await;
        let (_, reply) = server.say(&id, "context").await;
        reply["assistant_message"]["content"].as_str().unwrap().to_owned()
    };
    assert!(context("claude").await.contains("- no GPU here"));
    let path = "/nodes/hub/primary-ai";
    server.call(Method::PATCH, path, json!({"ai_profile_id": "openai"})).await;

    // The new main AI takes over the memory of the server, and keeps its own
    // for when it is no longer the main AI.
    let main = persona("openai").await;
    assert_eq!(
        (&main["memory_md"], &main["server_memory"]),
        (&json!("- no GPU here"), &json!(true))
    );
    let openai = context("openai").await;
    assert!(openai.contains("- no GPU here") && !openai.contains("reviews only"), "{openai}");
    assert_eq!(persona("claude").await["server_memory"], false);
    server.call(Method::PUT, "/profiles/openai/persona", json!({"memory_md": "- GPU added"})).await;
    server.call(Method::PATCH, path, json!({"ai_profile_id": "claude"})).await;
    assert_eq!(persona("claude").await["memory_md"], "- GPU added");
    assert_eq!(persona("openai").await["memory_md"], "- reviews only");
}

#[tokio::test]
async fn shared_memory_reaches_every_ai_on_every_server() {
    let (a, b) = paired().await;
    let (status, empty) = a.get("/shared-memory").await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!((&empty["content"], &empty["updated_at"]), (&json!(""), &json!("")));

    let memory = json!({"content": "- 항상 한국어로 답하기"});
    let (status, saved) = a.call(Method::PUT, "/shared-memory", memory).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["servers"], json!([{"name": "MyServer", "error": null}]));
    let (_, there) = b.get("/shared-memory").await;
    assert_eq!(
        (&there["content"], &there["updated_at"]),
        (&saved["content"], &saved["updated_at"])
    );

    let context = async |id: &str| {
        let (status, reply) = a.say(id, "context").await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        reply["assistant_message"]["content"].as_str().unwrap().to_owned()
    };
    for ai in ["claude", "myserver:codex", "myserver:antigravity"] {
        let id = a.session(json!({"ai_profile_id": ai})).await;
        let context = context(&id).await;
        let expected = "# Shared memory (from the user, for all AIs)\n- 항상 한국어로 답하기\n";
        assert!(context.contains(expected), "{ai}: {context}");
    }

    // An older one changes nothing, and the sender learns of the newer one.
    let old = json!({"content": "old", "updated_at": "2020-01-01T00:00:00Z"});
    let (_, newest) = b.post("/shared-memory/sync", old).await;
    assert_eq!(newest["content"], saved["content"]);
    // What the user writes wins even over a server whose clock is ahead.
    let ahead = json!({"content": "ahead", "updated_at": "2999-01-01T00:00:00+00:00"});
    assert_eq!(a.post("/shared-memory/sync", ahead).await.1["content"], "ahead");
    let (_, saved) = a.call(Method::PUT, "/shared-memory", json!({"content": "mine"})).await;
    assert_eq!((&saved["content"], &saved["updated_at"]), {
        (&json!("mine"), &json!("2999-01-01T00:00:00.001Z"))
    });
    assert_eq!(b.get("/shared-memory").await.1["content"], "mine");

    for (body, expected) in [
        (json!({"content": "x".repeat(8 * 1024 + 1)}), StatusCode::PAYLOAD_TOO_LARGE),
        (json!({}), StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        assert_eq!(a.call(Method::PUT, "/shared-memory", body).await.0, expected);
    }
    let invalid = json!({"content": "x", "updated_at": "soon"});
    assert_eq!(a.post("/shared-memory/sync", invalid).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(a.get("/shared-memory").await.1["content"], "mine");
}

#[tokio::test]
async fn sessions_of_claude_are_told_once_when_the_shared_memory_changes() {
    let server = Server::start().await;
    let id = server.session(json!({"ai_profile_id": "claude"})).await;
    let save = async |content: &str| {
        let body = json!({"content": content});
        assert_eq!(server.call(Method::PUT, "/shared-memory", body).await.0, StatusCode::OK);
    };
    // Echoes the prompt, and keeps the session of the CLI.
    let say = async |prompt: &str| {
        let (status, reply) = server.say(&id, &format!("session prompt {prompt}")).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert_eq!(reply["user_message"]["content"], format!("session prompt {prompt}"));
        reply["assistant_message"]["content"].as_str().unwrap().to_owned()
    };
    save("first").await;
    // Has it from the system prompt.
    assert_eq!(say("a").await, "session prompt a");
    assert_eq!(say("b").await, "session prompt b");
    save("second").await;
    let told = say("c").await;
    assert!(told.contains("<shared-memory-update>") && told.contains("\nsecond\n"), "{told}");
    assert!(told.ends_with("\n\nsession prompt c"), "{told}");
    assert_eq!(say("d").await, "session prompt d");
    save("").await;
    assert!(say("e").await.contains("disregard the earlier shared memory"));
    assert_eq!(say("f").await, "session prompt f");
}

#[tokio::test]
async fn remote_chats_get_the_context_of_their_own_server() {
    let (a, b) = paired().await;
    let persona = json!({"soul_md": "Soul of B."});
    let (status, _) = b.call(Method::PUT, "/profiles/codex/persona", persona).await;
    assert_eq!(status, StatusCode::OK);
    let id = a.session(json!({"ai_profile_id": "myserver:codex"})).await;
    let (status, reply) = a.say(&id, "context").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let context = reply["assistant_message"]["content"].as_str().unwrap();
    for part in [" on MyServer.", "Soul of B.", &format!("KAME_URL=http://{}", b.address)] {
        assert!(context.contains(part), "{part} not in {context}");
    }
    assert!(!context.contains(&a.address), "{context}");

    // Edited from here, it is changed over there, where the AI runs.
    let path = "/profiles/myserver:codex/persona";
    let (status, shown) = a.get(path).await;
    assert_eq!((status, &shown["soul_md"]), (StatusCode::OK, &json!("Soul of B.")), "{shown}");
    assert_eq!(shown["ai_profile_id"], "myserver:codex");
    let edit = json!({"role_title": "Reviewer", "memory_md": "- from A"});
    let (status, saved) = a.call(Method::PUT, path, edit).await;
    assert_eq!((status, &saved["ai_profile_id"]), (StatusCode::OK, &json!("myserver:codex")));
    let (_, over_there) = b.get("/profiles/codex/persona").await;
    assert_eq!(
        (&over_there["memory_md"], &over_there["role_title"]),
        (&json!("- from A"), &json!("Reviewer"))
    );
    let (_, profiles) = a.get("/profiles").await;
    let codex = profiles.as_array().unwrap().iter().find(|p| p["id"] == "myserver:codex").unwrap();
    assert_eq!(codex["role_title"], "Reviewer");
    let too_big = json!({"memory_md": "x".repeat(8 * 1024 + 1)});
    assert_eq!(a.call(Method::PUT, path, too_big).await.0, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn browser_without_a_page() {
    let server = Server::start().await;
    let (status, state) = server.get("/browser/state").await;
    assert_eq!((status, &state["active"]), (StatusCode::OK, &json!(false)));
    let (status, entries) = server.get("/browser/console").await;
    assert_eq!((status, entries), (StatusCode::OK, json!([])));
    for (operation, body) in [
        ("screenshot", json!({})),
        ("click", json!({"selector": "a"})),
        ("click-at", json!({"x": 1, "y": 2})),
        ("scroll", json!({"x": 1, "y": 2, "delta_y": 3})),
        ("key", json!({"key": "Enter"})),
        ("type", json!({"selector": "a", "text": "b"})),
        ("eval", json!({"js": "1"})),
    ] {
        let (status, error) = server.post(&format!("/browser/{operation}"), body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{operation}: {error}");
        assert!(error["error"].as_str().unwrap().contains("kame browser open"), "{error}");
    }
    for body in [json!({"url": "chrome://gpu"}), json!({"url": "a.b", "width": 1})] {
        assert_eq!(server.post("/browser/open", body).await.0, StatusCode::BAD_REQUEST);
    }

    for (operation, body) in
        [("click-at", json!({"x": 1, "y": 2, "button": "no"})), ("key", json!({}))]
    {
        let (status, _) = server.post(&format!("/browser/{operation}"), body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{operation}");
    }

    let mut events = server.events().await;
    assert_eq!(server.post("/browser/close", json!(null)).await.0, StatusCode::OK);
    let ClientEvent::BrowserUpdated(state) = next_event(&mut events).await else { panic!() };
    assert_eq!((state.active, state.last_action), (false, Some(BrowserAction::Close)));

    let url = format!("ws://{}/ws/browser?token=wrong", server.address);
    assert!(tokio_tungstenite::connect_async(url).await.is_err());
    let mut frames = server.browser_frames().await;
    assert_eq!(next_frame(&mut frames).await, Frame::text(r#"{"type":"closed"}"#));
}

impl Server {
    async fn browser_frames(&self) -> Events {
        let url = format!("ws://{}/ws/browser?token={TOKEN}", self.address);
        tokio_tungstenite::connect_async(url).await.unwrap().0
    }
}

async fn next_frame(ws: &mut Events) -> Frame {
    let frame = tokio::time::timeout(Duration::from_secs(5), ws.next()).await;
    frame.expect("frame in time").unwrap().unwrap()
}

#[tokio::test]
async fn browser_of_a_node() {
    let (a, b) = paired().await;
    let here = a.get("/node").await.1["id"].as_str().unwrap().to_owned();
    for node in [here.as_str(), "myserver"] {
        let path = |action: &str| format!("/nodes/{node}/browser/{action}");
        let (status, state) = a.get(&path("state")).await;
        assert_eq!((status, &state["active"]), (StatusCode::OK, &json!(false)), "{node}");
        assert_eq!(a.get(&path("console")).await, (StatusCode::OK, json!([])));
        for (action, body) in [("click-at", json!({"x": 1, "y": 2})), ("screenshot", json!(null))] {
            let (status, error) = a.post(&path(action), body).await;
            assert_eq!(status, StatusCode::CONFLICT, "{node} {action}: {error}");
            assert!(error["error"].as_str().unwrap().contains("kame browser open"), "{error}");
        }
        assert_eq!(a.post(&path("key"), json!({})).await.0, StatusCode::BAD_REQUEST, "{node}");
        // Only what the app does.
        assert_eq!(a.post(&path("eval"), json!({"js": "1"})).await.0, StatusCode::NOT_FOUND);

        let url = format!("ws://{}/ws/nodes/{node}/browser?token={TOKEN}", a.address);
        let mut frames = tokio_tungstenite::connect_async(url).await.unwrap().0;
        assert_eq!(next_frame(&mut frames).await, Frame::text(r#"{"type":"closed"}"#));
    }
    assert_eq!(a.get("/nodes/nowhere/browser/state").await.0, StatusCode::NOT_FOUND);
    let url = format!("ws://{}/ws/nodes/myserver/browser?token=wrong", a.address);
    assert!(tokio_tungstenite::connect_async(url).await.is_err());

    // It is the other server's browser that is closed.
    let mut events = b.events().await;
    assert_eq!(a.post("/nodes/myserver/browser/close", json!(null)).await.0, StatusCode::OK);
    loop {
        if let ClientEvent::BrowserUpdated(state) = next_event(&mut events).await {
            assert_eq!(state.last_action, Some(BrowserAction::Close));
            break;
        }
    }
}

/// With a real browser, so only where one is installed.
#[tokio::test]
async fn browser_of_another_node_shows_its_page() {
    if let Err(error) = kame_browser::find_browser() {
        eprintln!("skipped: {error}");
        return;
    }
    let (a, b) = paired().await;
    let url = format!("ws://{}/ws/nodes/myserver/browser?token={TOKEN}", a.address);
    let mut frames = tokio_tungstenite::connect_async(url).await.unwrap().0;
    assert!(next_frame(&mut frames).await.is_text());
    let page = json!({"url": "data:text/html,<title>hi</title><p>there", "width": 400});
    let (status, state) = a.post("/nodes/myserver/browser/open", page).await;
    assert_eq!((status, &state["title"]), (StatusCode::OK, &json!("hi")), "{state}");
    assert_eq!(b.get("/browser/state").await.1, state);
    assert_eq!(a.get("/browser/state").await.1["active"], false);
    loop {
        if let Frame::Binary(jpeg) = next_frame(&mut frames).await {
            assert!(jpeg.starts_with(b"\xff\xd8"));
            break;
        }
    }
    a.post("/nodes/myserver/browser/close", json!({})).await;
    assert_eq!(b.get("/browser/state").await.1["active"], false);
}

/// With a real browser, so only where one is installed.
#[tokio::test]
async fn browser_shows_a_page() {
    if let Err(error) = kame_browser::find_browser() {
        eprintln!("skipped: {error}");
        return;
    }
    let server = Server::start().await;
    let mut events = server.events().await;
    let mut action = async || match next_event(&mut events).await {
        ClientEvent::BrowserUpdated(state) => state.last_action.unwrap(),
        other => panic!("{other:?}"),
    };
    let mut frames = server.browser_frames().await;
    assert!(next_frame(&mut frames).await.is_text());
    let url = "data:text/html,<title>hi</title><input><button onclick='console.log(1)'>b</button>";
    let (status, state) = server.post("/browser/open", json!({"url": url, "width": 400})).await;
    assert_eq!((status, &state["title"]), (StatusCode::OK, &json!("hi")), "{state}");
    assert_eq!(action().await, BrowserAction::Open);
    assert_eq!(server.get("/browser/state").await.1, state);

    let body = json!({"selector": "input", "text": "거북이"});
    assert_eq!(server.post("/browser/type", body).await.0, StatusCode::OK);
    assert_eq!(action().await, BrowserAction::Type);
    let js = json!({"js": "document.querySelector('input').value"});
    assert_eq!(server.post("/browser/eval", js).await.1, json!({"result": "거북이"}));
    let (status, error) = server.post("/browser/eval", json!({"js": "throw 1"})).await;
    assert_eq!((status, error), (StatusCode::UNPROCESSABLE_ENTITY, json!({"error": "1"})));
    server.post("/browser/click", json!({"selector": "button"})).await;
    assert_eq!(action().await, BrowserAction::Click);
    assert_eq!(server.get("/browser/console").await.1[0]["text"], "1");

    for (operation, body, expected) in [
        ("click-at", json!({"x": 20, "y": 20}), BrowserAction::Click),
        ("key", json!({"text": "!"}), BrowserAction::Key),
        ("scroll", json!({"x": 20, "y": 20, "delta_y": 10}), BrowserAction::Scroll),
    ] {
        let (status, state) = server.post(&format!("/browser/{operation}"), body).await;
        assert_eq!((status, &state["title"]), (StatusCode::OK, &json!("hi")), "{state}");
        assert_eq!(action().await, expected);
    }

    let (status, image) = server.post("/browser/screenshot", json!({})).await;
    assert_eq!((status, &image["width"]), (StatusCode::OK, &json!(400)));
    assert!(image["data_base64"].as_str().unwrap().starts_with("iVBORw0KGgo"));
    assert_eq!(action().await, BrowserAction::Screenshot);
    let Frame::Binary(jpeg) = next_frame(&mut frames).await else { panic!() };
    assert!(jpeg.starts_with(b"\xff\xd8"));
    server.post("/browser/close", json!({})).await;
    assert_eq!(action().await, BrowserAction::Close);
    // Frames painted before it closed may come first.
    while next_frame(&mut frames).await.is_binary() {}
}

#[tokio::test]
async fn files_are_sent_between_servers() {
    let (a, b) = paired().await;
    let project = a.project().await;
    // Binary, and longer than one chunk as well as than the limit of other requests.
    let data: Vec<u8> = (0..5 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(a.dir.path().join("app/데이터 1.bin"), &data).unwrap();
    let inbox = |s: &Server| s.dir.path().join("data/inbox").canonicalize().unwrap();

    let mut ws = events_after_snapshot(&a, 2).await;
    let send = |path: &str, to: Value| {
        json!({"target_node_id": "myserver", "source_path": path, "target_path": to,
               "project_id": project["id"], "triggered_by": "cli"})
    };
    let (status, done) = a.post("/transfers", send("데이터 1.bin", Value::Null)).await;
    assert_eq!(status, StatusCode::CREATED, "{done}");
    let saved = inbox(&b).join("데이터 1.bin");
    assert!(std::fs::read(&saved).unwrap() == data);
    assert_eq!(std::fs::read_dir(inbox(&b)).unwrap().count(), 1);
    assert_eq!((&done["status"], &done["target_path"]), (&json!("completed"), &json!(saved)));
    assert_eq!((&done["source_node_id"], &done["size_bytes"]), (&json!("hub"), &json!(data.len())));
    assert_eq!(done["sha256"].as_str().unwrap().len(), 64);
    let mut sent = Vec::new();
    let event = loop {
        match next_event(&mut ws).await {
            ClientEvent::TransferProgress { bytes_sent, total_bytes, .. } => {
                assert_eq!(total_bytes, data.len() as u64);
                sent.push(bytes_sent);
            }
            event => break event,
        }
    };
    assert_eq!(sent, (0..=5).map(|mb| mb * 1024 * 1024).collect::<Vec<_>>());
    assert!(matches!(event, ClientEvent::TransferDone(t) if json!(t) == done));

    // Into a subdirectory, and an empty file.
    let (_, done) = a.post("/transfers", send("hello.txt", json!("sub/"))).await;
    assert_eq!(done["target_path"], json!(inbox(&b).join("sub/hello.txt")), "{done}");
    std::fs::write(a.dir.path().join("app/empty"), "").unwrap();
    let (status, done) = a.post("/transfers", send("empty", json!("sub/new"))).await;
    assert_eq!((status, &done["size_bytes"]), (StatusCode::CREATED, &json!(0)), "{done}");

    // And back, from B's inbox into the project here.
    let pull = json!({"source_node_id": "myserver", "target_node_id": "hub",
        "source_path": "데이터 1.bin", "target_path": "copy.bin", "project_id": project["id"]});
    let (status, done) = a.post("/transfers", pull).await;
    assert_eq!(status, StatusCode::CREATED, "{done}");
    assert!(std::fs::read(a.dir.path().join("app/copy.bin")).unwrap() == data);

    let (_, history) = a.get("/transfers").await;
    assert_eq!(history.as_array().unwrap().len(), 4);
    assert_eq!(history[0], done);
}

#[tokio::test]
async fn transfers_stay_inside_projects_and_the_inbox() {
    let (a, b) = paired().await;
    let project = a.project().await;
    let send = |path: &str, to: &str| {
        json!({"target_node_id": "myserver", "source_path": path, "target_path": to,
               "project_id": project["id"]})
    };
    for to in ["../token", "sub/../../token", "..\\token", "/etc/kame-test", "/", "~/kame-test"] {
        let (status, error) = a.post("/transfers", send("hello.txt", to)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{to}: {error}");
    }
    let token = a.dir.path().join("data/kame.db");
    for path in ["../data/kame.db", "/etc/hosts", token.to_str().unwrap()] {
        let (status, error) = a.post("/transfers", send(path, "x")).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {error}");
        let path = path.replace('/', "%2F");
        let direct = b.get(&format!("/transfers/content?path={path}")).await;
        assert_eq!(direct.0, StatusCode::FORBIDDEN, "{path}");
    }
    let missing = a.post("/transfers", send("nope", "x")).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    let failed = a.get("/transfers").await.1;
    assert_eq!(
        (&failed[0]["source_path"], &failed[0]["status"]),
        (&json!("nope"), &json!("failed"))
    );

    // The receiving end does not rely on the checks of the sender.
    let sha = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    let receive = |name: &str, to: &str, sha: &str| {
        let url = format!("http://{}/api/v1/transfers/receive", b.address);
        let query = [("filename", name), ("target_path", to), ("sha256", sha)];
        a.client.post(url).bearer_auth(TOKEN).query(&query).body("hello").send()
    };
    for (name, to, sha, expected) in [
        ("a", "../evil", sha, StatusCode::FORBIDDEN),
        ("a", "/tmp/evil", sha, StatusCode::FORBIDDEN),
        ("a", ".git/config", sha, StatusCode::FORBIDDEN),
        ("../evil", "", sha, StatusCode::BAD_REQUEST),
        ("..", "", sha, StatusCode::BAD_REQUEST),
        ("a", "", "00", StatusCode::BAD_REQUEST),
        ("a", "", sha, StatusCode::OK),
    ] {
        let status = receive(name, to, sha).await.unwrap().status();
        assert_eq!(status, expected, "{name} {to}");
    }
    assert!(!b.dir.path().join("data/evil").exists());
    let inbox = std::fs::read_dir(b.dir.path().join("data/inbox")).unwrap();
    let names: Vec<_> = inbox.map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["a"]);

    let mut wrong = send("hello.txt", "x");
    wrong["triggered_by"] = json!("magic");
    assert_eq!(a.post("/transfers", wrong).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn slash_commands_transfer_files_without_the_ai() {
    let (a, b) = paired().await;
    let project = a.project().await;
    let id = a.session(json!({"ai_profile_id": "claude", "project_id": project["id"]})).await;
    let mut ws = events_after_snapshot(&a, 2).await;

    let (status, reply) = a.say(&id, "/send @MyServer hello.txt").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let saved = b.dir.path().join("data/inbox/hello.txt").canonicalize().unwrap();
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "hello");
    let text = reply["assistant_message"]["content"].as_str().unwrap();
    for part in ["hello.txt", "5 B", "Hub → MyServer", "2cf24dba5fb0", saved.to_str().unwrap()] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert_eq!(reply["user_message"]["content"], "/send @MyServer hello.txt");
    assert_eq!(
        (&reply["usage"]["input_tokens"], &reply["usage"]["output_tokens"]),
        (&json!(0), &json!(0))
    );
    while !matches!(next_event(&mut ws).await, ClientEvent::MessageDone(m) if m.content == text) {}

    let (_, reply) = a.say(&id, "/pull @myserver hello.txt /to got/back.txt").await;
    let text = reply["assistant_message"]["content"].as_str().unwrap();
    assert!(text.contains("MyServer → Hub"), "{text}");
    assert_eq!(std::fs::read_to_string(a.dir.path().join("app/got/back.txt")).unwrap(), "hello");

    // In a chat with B itself, this machine is the other end.
    let remote = a.session(json!({"ai_profile_id": "myserver:codex"})).await;
    let (_, reply) = a.say(&remote, "/pull @myserver hello.txt").await;
    let text = reply["assistant_message"]["content"].as_str().unwrap();
    assert!(text.contains("MyServer → Hub"), "{text}");

    // Mistakes are explained in the chat.
    for (bad, expected) in [
        ("/send", "사용법"),
        ("/send @nowhere hello.txt", "@nowhere"),
        ("/send @myserver", "사용법"),
        ("/send @myserver nope.txt", "nope.txt"),
        ("/send @myserver hello.txt /to ../evil", "../evil"),
    ] {
        let (status, reply) = a.say(&id, bad).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        let text = reply["assistant_message"]["content"].as_str().unwrap();
        assert!(text.starts_with('❌') && text.contains(expected), "{bad}: {text}");
    }

    for server in [&a, &b] {
        assert_eq!(server.get("/usage/summary").await.1["totals"]["requests"], 0);
    }
    assert!(b.get("/sessions").await.1.as_array().unwrap().is_empty());
    assert_eq!(a.get("/transfers").await.1[0]["triggered_by"], "chat_command");
    // Anything else still goes to the AI.
    let (_, reply) = a.say(&id, "/sender").await;
    assert!(reply["assistant_message"]["content"].as_str().unwrap().starts_with("echo:/sender"));
}

impl Server {
    async fn attach(&self, name: &str, mime_type: &str, bytes: &[u8]) -> (StatusCode, Value) {
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        let body = json!({"name": name, "mime_type": mime_type, "data_base64": data});
        self.post("/attachments", body).await
    }

    async fn download(&self, id: &str) -> reqwest::Response {
        let url = format!("http://{}/api/v1/attachments/{id}", self.address);
        self.client.get(url).bearer_auth(TOKEN).send().await.unwrap()
    }

    fn attachments_dir(&self) -> std::path::PathBuf {
        self.dir.path().join("data/attachments").canonicalize().unwrap()
    }
}

#[tokio::test]
async fn attachments_are_stored_and_served() {
    let server = Server::start().await;
    let (status, saved) = server.attach("../../my photo.png", "image/png", b"\x89PNG").await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!((&saved["name"], &saved["size_bytes"]), (&json!("my_photo.png"), &json!(4)));
    let id = saved["id"].as_str().unwrap();
    let path = server.attachments_dir().join(format!("{id}-my_photo.png"));
    assert_eq!(saved["path"], json!(path));
    assert_eq!(std::fs::read(&path).unwrap(), b"\x89PNG");

    let response = server.download(id).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "image/png");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert_eq!(response.bytes().await.unwrap().as_ref(), b"\x89PNG");

    std::fs::write(server.dir.path().join("data/secret.json"), "{}").unwrap();
    for bad in ["..%2Fsecret", "..%2Fkame.db", "%2Fetc%2Fpasswd", "*", "", &id[..8], "x"] {
        assert_eq!(server.download(bad).await.status(), StatusCode::NOT_FOUND, "{bad}");
    }
    let unknown = "00000000-0000-4000-8000-000000000000";
    assert_eq!(server.download(unknown).await.status(), StatusCode::NOT_FOUND);
    let url = format!("http://{}/api/v1/attachments/{id}", server.address);
    assert_eq!(server.client.get(url).send().await.unwrap().status(), StatusCode::UNAUTHORIZED);

    const LIMIT: usize = 100 * 1024 * 1024;
    assert_eq!(server.attach("a", "", &vec![1; LIMIT]).await.0, StatusCode::CREATED);
    let too_large = server.attach("a", "", &vec![1; LIMIT + 1]).await;
    assert_eq!(too_large.0, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(server.attach("a", "", b"").await.0, StatusCode::BAD_REQUEST);
    let body = json!({"name": "a", "mime_type": "", "data_base64": "?"});
    assert_eq!(server.post("/attachments", body).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn attached_files_are_shown_to_the_ai() {
    let server = Server::start_with(false, &[Provider::ClaudeCli]).await;
    let (_, file) = server.attach("a.png", "image/png", b"x").await;
    let id = server.session(json!({"ai_profile_id": "claude"})).await;
    let path = format!("/sessions/{id}/messages");

    // Where the file is, is the server's to say.
    let mut forged = file.clone();
    forged["path"] = json!("/etc/passwd");
    let (status, reply) = server.post(&path, json!({"content": "", "attachments": [forged]})).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let line = format!("[Attached file: {} (image/png)]", file["path"].as_str().unwrap());
    assert_eq!(reply["assistant_message"]["content"], format!("echo:{line} #1"));
    assert_eq!(reply["user_message"]["attachments"], json!([file]));
    let (_, reply) = server.post(&path, json!({"content": "see", "attachments": [file]})).await;
    assert_eq!(reply["assistant_message"]["content"], format!("echo:see\n\n{line} #3"));

    let (_, messages) = server.get(&path).await;
    assert_eq!(messages[0]["attachments"], json!([file]));
    assert_eq!(messages[1]["attachments"], json!([]));

    // The agent may read the directory, also when it is asked again later.
    let (_, reply) = server.say(&id, "context").await;
    let allowed = format!("ATTACHMENTS={}", server.attachments_dir().display());
    let context = reply["assistant_message"]["content"].as_str().unwrap();
    assert!(context.contains(&allowed), "{context}");

    let unknown = json!({"content": "hi", "attachments": [{
        "id": "../x", "name": "x", "mime_type": "a/b", "size_bytes": 1, "path": "/etc/passwd",
    }]});
    assert_eq!(server.post(&path, unknown).await.0, StatusCode::NOT_FOUND);
    assert_eq!(server.say(&id, " ").await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn attachments_follow_the_chat_to_another_server() {
    let (a, b) = paired().await;
    let (_, file) = a.attach("a.txt", "text/plain", b"over there").await;
    let id = a.session(json!({"ai_profile_id": "myserver:codex"})).await;
    let path = format!("/sessions/{id}/messages");
    let (status, reply) = a.post(&path, json!({"content": "see", "attachments": [file]})).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["user_message"]["attachments"], json!([file]));

    let (_, sessions) = b.get("/sessions").await;
    let there = format!("/sessions/{}/messages", sessions[0]["id"].as_str().unwrap());
    let (_, messages) = b.get(&there).await;
    let copy = &messages[0]["attachments"][0];
    let copied_to = copy["path"].as_str().unwrap();
    assert!(std::path::Path::new(copied_to).starts_with(b.attachments_dir()), "{copy}");
    assert_eq!(std::fs::read(copied_to).unwrap(), b"over there");
    let expected = format!("echo:see\n\n[Attached file: {copied_to} (text/plain)] #1");
    assert_eq!(reply["assistant_message"]["content"], expected);
}

/// Events until the one wanted, which is returned.
async fn wait_for(ws: &mut Events, wanted: impl Fn(&ClientEvent) -> bool) -> ClientEvent {
    loop {
        let event = next_event(ws).await;
        if wanted(&event) {
            return event;
        }
    }
}

#[tokio::test]
async fn replies_can_be_canceled() {
    let server = Server::start().await;
    let mut ws = server.events().await;
    let id = server.session(json!({"ai_profile_id": "claude"})).await;
    let cancel = format!("/sessions/{id}/cancel");
    let idle = (StatusCode::OK, json!({"canceled": false}));
    assert_eq!(server.post(&cancel, Value::Null).await, idle);
    let unknown = server.post("/sessions/nope/cancel", Value::Null).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);

    let dropped = server.dir.path().join("dropped");
    let prompt = format!("forever {}", dropped.display());
    let (said, ()) = tokio::join!(server.say(&id, &prompt), async {
        let started = wait_for(&mut ws, |e| matches!(e, ClientEvent::MessageDelta { .. })).await;
        let ClientEvent::MessageDelta { message_id: started, .. } = started else { panic!() };
        let canceled = server.post(&cancel, Value::Null).await;
        assert_eq!(canceled, (StatusCode::OK, json!({"canceled": true})));
        assert!(dropped.exists());
        // The session is free as soon as the cancellation is confirmed.
        assert_eq!(server.say(&id, "next").await.0, StatusCode::OK);
        let failed = ClientEvent::MessageFailed {
            session_id: id.clone(),
            message_id: started,
            error: "사용자가 응답을 중단했습니다.".into(),
        };
        assert_eq!(next_event(&mut ws).await, failed);
        assert_eq!(next_event(&mut ws).await, activity("chat", false));
    });
    assert_eq!(said.0.as_u16(), 499, "{}", said.1);
    assert_eq!(server.post(&cancel, Value::Null).await, idle);
    let (_, usage) = server.get("/usage/summary").await;
    assert_eq!(usage["totals"]["requests"], 1);
}

#[tokio::test]
async fn canceling_reaches_the_server_of_the_ai() {
    let (a, b) = paired().await;
    let mut ws = events_after_snapshot(&b, 1).await;
    let id = a.session(json!({"ai_profile_id": "myserver:codex"})).await;
    let dropped = b.dir.path().join("dropped");
    let prompt = format!("forever {}", dropped.display());
    let (said, ()) = tokio::join!(a.say(&id, &prompt), async {
        wait_for(&mut ws, |e| matches!(e, ClientEvent::MessageDelta { .. })).await;
        let (_, reply) = a.post(&format!("/sessions/{id}/cancel"), Value::Null).await;
        assert_eq!(reply["canceled"], true);
        assert!(dropped.exists());
    });
    assert_eq!(said.0.as_u16(), 499, "{}", said.1);
    assert_eq!(a.say(&id, "next").await.0, StatusCode::OK);
}

#[tokio::test]
async fn conversations_are_compacted_once_the_context_is_large() {
    let server = Server::start().await;
    let id = server.session(json!({"ai_profile_id": "claude"})).await;
    let messages = format!("/sessions/{id}/messages");
    for prompt in ["first", "second", "third"] {
        server.say(&id, prompt).await;
    }
    assert_eq!(server.get(&messages).await.1.as_array().unwrap().len(), 6);
    let (status, reply) = server.say(&id, "huge").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let after = server.get(&messages).await.1;
    let after = after.as_array().unwrap();
    assert_eq!(after.len(), 5, "{after:?}");
    assert_eq!(after[0]["role"], "system");
    assert_eq!(after[4]["content"], "big");
    // The CLI's session, which holds the whole context, is not resumed.
    let (_, reply) = server.say(&id, "session").await;
    assert_eq!(reply["assistant_message"]["content"], "new");
}

#[tokio::test]
async fn long_conversations_can_be_compacted() {
    let server = Server::start().await;
    let id = server.session(json!({"ai_profile_id": "claude"})).await;
    let other = server.session(json!({"ai_profile_id": "claude"})).await;
    let (compact, messages) =
        (format!("/sessions/{id}/compact"), format!("/sessions/{id}/messages"));
    server.say(&other, "elsewhere").await;
    server.say(&id, "first").await;
    server.say(&id, "second").await;
    let (status, short) = server.post(&compact, Value::Null).await;
    assert_eq!((status, &short["compacted"]), (StatusCode::OK, &json!(false)));
    assert_eq!(short["message"], "압축할 이전 대화가 충분하지 않습니다.");

    for prompt in ["third", "fourth"] {
        server.say(&id, prompt).await;
    }
    let before = server.get(&messages).await.1;
    let (status, done) = server.post(&compact, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!((&done["compacted"], &done["removed_messages"]), (&json!(true), &json!(4)));
    let summary = done["summary"].as_str().unwrap();
    assert!(summary.starts_with("[이전 대화 요약]"), "{summary}");
    assert!(
        summary.contains("- 사용자: first\n- AI: echo:first #1\n- 사용자: second"),
        "{summary}"
    );

    let after = server.get(&messages).await.1;
    let (before, after) = (before.as_array().unwrap(), after.as_array().unwrap());
    assert_eq!((&after[0]["role"], &after[0]["content"]), (&json!("system"), &done["summary"]));
    assert_eq!(after[1..], before[4..]);
    let untouched = server.get(&format!("/sessions/{other}/messages")).await.1;
    assert_eq!(untouched.as_array().unwrap().len(), 2);

    // The AI gets the summary as part of the dialogue, as some APIs allow nothing else.
    let (_, reply) = server.say(&id, "history").await;
    let history = reply["assistant_message"]["content"].as_str().unwrap();
    assert!(history.starts_with(&format!("user: {summary}\nuser: third")), "{history}");

    // The command does the same without asking the AI.
    let usage = server.get("/usage/summary").await.1;
    let (status, reply) = server.say(&id, " /compact ").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let text = reply["assistant_message"]["content"].as_str().unwrap();
    assert!(text.contains("3개"), "{text}");
    assert_eq!(server.get("/usage/summary").await.1, usage);
    let after = server.get(&messages).await.1;
    assert_eq!(after.as_array().unwrap().len(), 7);
    let summary = after[0]["content"].as_str().unwrap();
    assert!(summary.contains("- 사용자: first\n") && summary.contains("- 사용자: third\n"));
    assert_eq!(summary.matches("[이전 대화 요약]").count(), 1);

    // Not while a reply is being written.
    let (_, busy) = tokio::join!(server.say(&id, "slow"), async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        server.post(&compact, Value::Null).await
    });
    assert_eq!(busy.0, StatusCode::CONFLICT);
    let unknown = server.post("/sessions/nope/compact", Value::Null).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn compacting_reaches_the_server_of_the_ai() {
    let (a, b) = paired().await;
    let id = a.session(json!({"ai_profile_id": "myserver:codex"})).await;
    for prompt in ["1", "2", "3", "4"] {
        a.say(&id, prompt).await;
    }
    let (_, done) = a.post(&format!("/sessions/{id}/compact"), Value::Null).await;
    assert_eq!(done["removed_messages"], 4, "{done}");
    let there = b.get("/sessions").await.1[0]["id"].as_str().unwrap().to_owned();
    for (server, id) in [(&a, &id), (&b, &there)] {
        let messages = server.get(&format!("/sessions/{id}/messages")).await.1;
        assert_eq!(messages.as_array().unwrap().len(), 5);
        assert_eq!(messages[0]["content"], done["summary"]);
    }
}

#[tokio::test]
async fn tasks_can_be_created_moved_and_deleted() {
    let server = Server::start().await;
    let mut ws = server.events().await;
    let mut announced = async || match next_event(&mut ws).await {
        ClientEvent::TaskStatus(task) => json!(task),
        ClientEvent::ProjectsUpdated {} => json!("projects"),
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(server.get("/tasks").await, (StatusCode::OK, json!([])));

    let (status, first) = server.post("/tasks", json!({"title": " Fix the bug "})).await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    assert_eq!((&first["title"], &first["prompt"]), (&json!("Fix the bug"), &json!("")));
    assert_eq!((&first["status"], &first["node_id"]), (&json!("todo"), &json!("hub")));
    for field in ["ai_profile_id", "project_id", "summary", "started_at", "finished_at"] {
        assert_eq!(first[field], Value::Null, "{field}");
    }
    assert_eq!(announced().await, first);

    let project = server.project().await;
    assert_eq!(announced().await, "projects");
    let body = json!({"title": "b", "prompt": "do b", "status": "running", "node_id": "hub",
        "ai_profile_id": "claude", "project_id": project["id"]});
    let (_, second) = server.post("/tasks", body).await;
    assert_eq!(second["project_id"], project["id"]);
    assert!(second["started_at"].is_string() && second["finished_at"].is_null());
    assert_eq!(announced().await, second);
    assert_eq!(server.get("/tasks").await.1, json!([second, first]));

    let path = format!("/tasks/{}", first["id"].as_str().unwrap());
    let update = async |body| server.call(Method::PATCH, &path, body).await;
    let (status, task) = update(json!({"status": "running", "ai_profile_id": "claude"})).await;
    assert_eq!((status, &task["ai_profile_id"]), (StatusCode::OK, &json!("claude")));
    let started = task["started_at"].clone();
    assert!(started.is_string());
    assert_eq!(announced().await, task);
    let (_, task) = update(json!({"status": "done", "summary": "fixed"})).await;
    assert_eq!((&task["summary"], &task["started_at"]), (&json!("fixed"), &started));
    assert!(task["finished_at"].is_string());
    assert_eq!(announced().await, task);
    let (_, task) = update(json!({"status": "todo", "ai_profile_id": "", "summary": ""})).await;
    for field in ["ai_profile_id", "summary", "started_at", "finished_at"] {
        assert_eq!(task[field], Value::Null, "{field}");
    }

    assert_eq!(update(json!({"title": " "})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(update(json!({"status": "paused"})).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    for bad in ["node_id", "ai_profile_id"] {
        assert_eq!(update(json!({bad: "nope"})).await.0, StatusCode::NOT_FOUND, "{bad}");
    }
    let unknown = json!({"title": "x", "project_id": "nope"});
    assert_eq!(server.post("/tasks", unknown).await.0, StatusCode::NOT_FOUND);

    let delete = async || server.call(Method::DELETE, &path, Value::Null).await.0;
    assert_eq!(delete().await, StatusCode::NO_CONTENT);
    assert_eq!(delete().await, StatusCode::NOT_FOUND);
    assert_eq!(update(json!({"status": "done"})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(server.get("/tasks").await.1, json!([second]));
}

impl Server {
    async fn spawn_worker(&self, body: Value) -> Value {
        let (status, worker) = self.post("/workers", body).await;
        assert_eq!(status, StatusCode::CREATED, "{worker}");
        assert_eq!((&worker["status"], &worker["output"]), (&json!("running"), &Value::Null));
        worker
    }

    async fn worker(&self, worker: &Value) -> Value {
        self.get(&format!("/workers/{}", worker["id"].as_str().unwrap())).await.1
    }

    async fn ended(&self, worker: &Value) -> Value {
        let ended = async {
            loop {
                let now = self.worker(worker).await;
                if now["status"] != "running" {
                    return now;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), ended).await.expect("the worker ends")
    }
}

#[tokio::test]
async fn workers_run_in_parallel_and_record_their_output() {
    let server = Server::start().await;
    let mut ws = server.events().await;
    // Neither can finish before both are running.
    let one = server.spawn_worker(json!({"prompt": "meet one", "ai_profile_id": "CLAUDE"})).await;
    assert_eq!(server.worker(&one).await["status"], "running");
    let two = server.spawn_worker(json!({"prompt": "meet two", "title": "Second"})).await;
    for (worker, title, output) in [(&one, "meet one", "met one"), (&two, "Second", "met two")] {
        assert_eq!((&worker["title"], &worker["node_id"]), (&json!(title), &json!("hub")));
        let ended = server.ended(worker).await;
        assert_eq!((&ended["status"], &ended["output"]), (&json!("done"), &json!(output)));
        assert!(ended["finished_at"].is_string() && ended["error"].is_null(), "{ended}");
        let (_, tasks) = server.get("/tasks").await;
        let task = tasks.as_array().unwrap().iter().find(|t| t["id"] == worker["id"]).unwrap();
        assert_eq!((&task["status"], &task["summary"]), (&json!("done"), &json!(output)));
    }
    assert_eq!(one["ai_profile_id"], "claude");
    let (_, list) = server.get("/workers").await;
    assert_eq!((&list[0]["id"], &list[1]["id"]), (&two["id"], &one["id"]));

    // Clients heard of everything: each worker starts and ends, and so does its work.
    let (mut running, mut done, mut begun, mut over) = (0, 0, 0, 0);
    while (running, done, begun, over) != (2, 2, 2, 2) {
        match next_event(&mut ws).await {
            ClientEvent::TaskStatus(t) if t.status == TaskStatus::Running => running += 1,
            ClientEvent::TaskStatus(t) if t.status == TaskStatus::Done => done += 1,
            ClientEvent::NodeActivity { active: true, .. } => begun += 1,
            ClientEvent::NodeActivity { active: false, .. } => over += 1,
            _ => {}
        }
    }

    let failed = server.spawn_worker(json!({"prompt": "fail"})).await;
    let failed = server.ended(&failed).await;
    assert_eq!((&failed["status"], &failed["output"]), (&json!("failed"), &Value::Null));
    assert!(failed["error"].as_str().unwrap().contains("exploded"), "{failed}");

    let count = server.get("/workers").await.1.as_array().unwrap().len();
    for (bad, status) in [
        (json!({"prompt": " "}), StatusCode::BAD_REQUEST),
        (json!({"prompt": "x", "effort": "huge"}), StatusCode::BAD_REQUEST),
        (json!({"prompt": "x", "worktree_name": "a"}), StatusCode::BAD_REQUEST),
        (json!({"prompt": "x", "ai_profile_id": "nobody"}), StatusCode::NOT_FOUND),
        (json!({"prompt": "x", "node_id": "nope"}), StatusCode::NOT_FOUND),
    ] {
        assert_eq!(server.post("/workers", bad.clone()).await.0, status, "{bad}");
    }
    assert_eq!(server.get("/workers").await.1.as_array().unwrap().len(), count);
    assert_eq!(server.get("/workers/nope").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn ended_workers_ask_for_nothing() {
    // The AI runs here, or on the other machine, which has a copy of the request.
    let (a, b) = paired().await;
    for node in ["hub", "myserver"] {
        let worker = a.spawn_worker(json!({"prompt": "use Bash", "node_id": node})).await;
        assert_eq!(a.ended(&worker).await["status"], "failed", "{node}");
        for server in [&a, &b] {
            let (_, pending) = server.get("/permissions/pending").await;
            assert_eq!(pending, json!([]), "{node}");
        }
    }
}

#[tokio::test]
async fn worker_updates_are_announced() {
    let server = Server::start().await;
    let mut ws = server.events().await;
    let forever = format!("forever {}", server.dir.path().join("dropped").display());
    for (prompt, status) in [("hi", "done"), ("fail", "failed"), (&forever, "canceled")] {
        let worker = server.spawn_worker(json!({"prompt": prompt})).await;
        if status == "canceled" {
            let cancel = format!("/workers/{}/cancel", worker["id"].as_str().unwrap());
            server.post(&cancel, Value::Null).await;
        }
        let mut seen = Vec::new();
        while seen.len() < 2 {
            if let ClientEvent::WorkerUpdated(w) = next_event(&mut ws).await {
                seen.push(serde_json::to_value(w).unwrap());
            }
        }
        assert_eq!(seen[0], worker);
        assert_eq!(seen[1]["status"], status);
        assert_eq!(seen[1], server.worker(&worker).await);
    }
}

#[tokio::test]
async fn workers_can_be_canceled() {
    let server = Server::start().await;
    let mut ws = server.events().await;
    let dropped = server.dir.path().join("dropped");
    let prompt = format!("forever {}", dropped.display());
    let worker = server.spawn_worker(json!({"prompt": prompt})).await;
    wait_for(&mut ws, |e| matches!(e, ClientEvent::MessageDelta { .. })).await;
    let cancel = format!("/workers/{}/cancel", worker["id"].as_str().unwrap());
    let (status, canceled) = server.post(&cancel, Value::Null).await;
    assert_eq!((status, &canceled["status"]), (StatusCode::OK, &json!("canceled")));
    assert!(dropped.exists() && canceled["finished_at"].is_string());
    assert_eq!(server.post(&cancel, Value::Null).await, (StatusCode::OK, canceled));
    assert_eq!(server.get("/tasks").await.1[0]["status"], "failed");
    let unknown = server.post("/workers/nope/cancel", Value::Null).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);

    // Also before it has really begun. A deleted card does not come back.
    let worker = server.spawn_worker(json!({"prompt": prompt})).await;
    let id = worker["id"].as_str().unwrap();
    server.call(Method::DELETE, &format!("/tasks/{id}"), Value::Null).await;
    let (_, canceled) = server.post(&format!("/workers/{id}/cancel"), Value::Null).await;
    assert_eq!(canceled["status"], "canceled");
    assert_eq!(server.get("/tasks").await.1.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn workers_do_not_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let core = open(dir.path(), false).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(kame_core::serve(listener, core));
    let before = Server { address, client: reqwest::Client::new(), dir };
    let prompt = format!("forever {}", before.dir.path().join("dropped").display());
    let worker = before.spawn_worker(json!({"prompt": prompt})).await;

    let core = open(before.dir.path(), false).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(kame_core::serve(listener, core));
    let after = Server { address, client: reqwest::Client::new(), dir: before.dir };
    let worker = after.worker(&worker).await;
    assert_eq!(worker["status"], "failed");
    assert!(worker["error"].as_str().unwrap().contains("interrupted"), "{worker}");
    assert_eq!(after.get("/tasks").await.1[0]["status"], "failed");
}

#[tokio::test]
async fn workers_get_worktrees_of_their_own() {
    let server = Server::start().await;
    let project = server.project().await;
    let root = project["root_path"].as_str().unwrap();
    let spawn = async |name: &str| {
        let body = json!({"prompt": "where", "project_id": project["id"], "worktree_name": name,
            "effort": "high"});
        server.post("/workers", body).await
    };
    let (status, error) = spawn("a").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    for args in [
        &["init", "-q"][..],
        &["add", "."],
        &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"],
    ] {
        let git = std::process::Command::new("git").args(args).current_dir(root).status();
        assert!(git.unwrap().success());
    }

    let (a, b, again) = tokio::join!(spawn("Task A"), spawn("b"), spawn("task-a"));
    for ((status, worker), name) in [(a, "task-a"), (b, "b"), (again, "task-a")] {
        assert_eq!(status, StatusCode::CREATED, "{worker}");
        let path = std::path::Path::new(root).join(".kame-worktrees").join(name);
        assert_eq!(worker["worktree_path"], json!(path));
        assert!(path.join("hello.txt").exists());
        let expected = format!("{} Some(\"high\")", path.display());
        let output = server.ended(&worker).await["output"].as_str().unwrap().to_owned();
        assert!(output.starts_with(&expected), "{output}");
    }
    // Nothing was committed, so neither worktrees nor branches are left.
    let path = format!("/projects/{}/worktrees", project["id"].as_str().unwrap());
    for _ in 0..50 {
        if server.get(&path).await.1.as_array().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(server.get(&path).await.1, json!([]));
    assert!(!std::path::Path::new(root).join(".kame-worktrees/b").exists());
    let branches = std::process::Command::new("git").args(["branch"]).current_dir(root).output();
    assert!(!String::from_utf8_lossy(&branches.unwrap().stdout).contains("kame-worker/"));
}

#[tokio::test]
async fn workers_run_on_other_servers() {
    let (a, b) = paired().await;
    for body in [
        json!({"prompt": "hi", "node_id": "myserver", "ai_profile_id": "Codex"}),
        json!({"prompt": "hi", "ai_profile_id": "myserver:codex"}),
    ] {
        let worker = a.spawn_worker(body).await;
        assert_eq!(worker["ai_profile_id"], "myserver:codex");
        assert_eq!(worker["node_id"], "myserver");
        assert_eq!(a.ended(&worker).await["output"], "echo:hi #1");
    }
    assert_eq!(b.get("/usage/summary").await.1["totals"]["requests"], 2);

    let mut ws = events_after_snapshot(&b, 1).await;
    let dropped = b.dir.path().join("dropped");
    let prompt = format!("forever {}", dropped.display());
    let worker = a.spawn_worker(json!({"prompt": prompt, "node_id": "myserver"})).await;
    wait_for(&mut ws, |e| matches!(e, ClientEvent::MessageDelta { .. })).await;
    let path = format!("/workers/{}/cancel", worker["id"].as_str().unwrap());
    assert_eq!(a.post(&path, Value::Null).await.1["status"], "canceled");
    assert!(dropped.exists());
}

impl Server {
    /// As an `<img>` or `<iframe>` asks for it.
    async fn preview(&self, path: &std::path::Path, token: &str) -> reqwest::Response {
        let mut url = reqwest::Url::parse(&format!("http://{}/api/v1/preview", self.address));
        let url = url.as_mut().unwrap();
        url.query_pairs_mut()
            .append_pair("path", path.to_str().unwrap())
            .append_pair("token", token);
        self.client.get(url.clone()).send().await.unwrap()
    }
}

#[tokio::test]
async fn previews_are_served_with_the_token_in_the_query() {
    let server = Server::start().await;
    for (name, content_type) in [
        ("my page.html", "text/html; charset=utf-8"),
        ("a.HTM", "text/html; charset=utf-8"),
        ("a.svg", "image/svg+xml"),
        ("a.png", "image/png"),
        ("a.jpg", "image/jpeg"),
        ("a.jpeg", "image/jpeg"),
        ("a.webp", "image/webp"),
        ("a.gif", "image/gif"),
    ] {
        let path = server.dir.path().join(name);
        std::fs::write(&path, name).unwrap();
        let response = server.preview(&path, TOKEN).await;
        assert_eq!(response.status(), StatusCode::OK, "{name}");
        let headers = response.headers();
        assert_eq!(headers["content-type"], content_type);
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(headers["content-security-policy"], "sandbox allow-scripts");
        assert_eq!(headers["referrer-policy"], "no-referrer");
        assert_eq!(response.text().await.unwrap(), name);
    }
    let path = server.dir.path().join("a.svg");
    for wrong in ["", "test-tokem"] {
        assert_eq!(server.preview(&path, wrong).await.status(), StatusCode::UNAUTHORIZED);
    }
    let (status, _) = server.get(&format!("/preview?path={}", path.display())).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn previews_are_limited_to_safe_files() {
    let server = Server::start().await;
    let dir = server.dir.path();
    for name in ["a.txt", ".env", "token", "a.db", "a.rs", "a.html.txt", ".html"] {
        std::fs::write(dir.join(name), "secret").unwrap();
        let response = server.preview(&dir.join(name), TOKEN).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
    }
    std::fs::create_dir(dir.join("dir.html")).unwrap();
    for (path, status) in [
        (dir.join("dir.html"), StatusCode::BAD_REQUEST),
        ("a.html".into(), StatusCode::BAD_REQUEST),
        (dir.join("missing.html"), StatusCode::NOT_FOUND),
        // Expanded, as it would be refused as a relative path otherwise.
        ("~/kame-no-such-file.html".into(), StatusCode::NOT_FOUND),
    ] {
        assert_eq!(server.preview(&path, TOKEN).await.status(), status, "{}", path.display());
    }

    let large = dir.join("large.png");
    let file = std::fs::File::create(&large).unwrap();
    file.set_len(10 * 1024 * 1024 + 1).unwrap();
    assert_eq!(server.preview(&large, TOKEN).await.status(), StatusCode::OK);
}

#[cfg(unix)]
#[tokio::test]
async fn previews_do_not_leave_the_home_and_temporary_directories() {
    let server = Server::start().await;
    let dir = server.dir.path();
    std::os::unix::fs::symlink("/etc/passwd", dir.join("outside.html")).unwrap();
    std::fs::write(dir.join(".env"), "secret").unwrap();
    std::os::unix::fs::symlink(dir.join(".env"), dir.join("hidden.png")).unwrap();
    let up = dir.join("../".repeat(20)).join("etc/passwd");
    for path in ["/etc/passwd".into(), dir.join("outside.html"), up] {
        let status = server.preview(&path, TOKEN).await.status();
        assert_eq!(status, StatusCode::FORBIDDEN, "{}", path.display());
    }
    let hidden = server.preview(&dir.join("hidden.png"), TOKEN).await;
    assert_eq!(hidden.status(), StatusCode::BAD_REQUEST);
}

#[cfg(unix)]
#[tokio::test]
async fn quotas_are_cached_and_proxied() {
    use std::os::unix::fs::PermissionsExt;
    let (a, b) = paired().await;
    let (cli, runs) = (b.dir.path().join("agy"), b.dir.path().join("runs"));
    let script = |body: &str| {
        let text = format!("#!/bin/sh\necho \"$*\" >> '{}'\n{body}\n", runs.display());
        std::fs::write(&cli, text).unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let count = || std::fs::read_to_string(&runs).unwrap_or_default().lines().count();
    script(
        r#"echo '{"status":"SUCCESS","command":{"data":{"groups":[{"name":"Gemini Models","buckets":[
{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.5,"reset_time":"2026-12-20T03:31:49Z"},
{"id":"gemini-5h","window":"5h","remaining_fraction":0.75,"reset_time":"2026-12-16T09:09:36Z"}]}]}}}'"#,
    );
    let (status, saved) =
        b.call(Method::PUT, "/settings/providers/agy-cli", json!({"cli_path": cli})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    // Opened by several clients at once, the CLI still runs only once.
    let path = "/nodes/myserver/quotas";
    let ((status, quotas), _) = tokio::join!(a.get(path), a.get(path));
    assert_eq!(status, StatusCode::OK, "{quotas}");
    assert_eq!(quotas["node_id"], "myserver");
    let named = |quotas: &Value, provider: &str| {
        let all = quotas["providers"].as_array().unwrap();
        all.iter().find(|p| p["provider"] == provider).unwrap_or(&Value::Null).clone()
    };
    assert_eq!(
        named(&quotas, "agy-cli"),
        json!({"provider": "agy-cli", "name": "Antigravity", "plan": null, "status": "live",
            "error": null, "today_cost_usd": 0.0, "reset_at": "2026-12-16T09:09:36Z", "buckets": [
            {"id": "gemini-5h", "label": "Gemini 5h", "window": "5h", "used_percent": 25.0,
                "remaining_percent": 75.0, "reset_at": "2026-12-16T09:09:36Z"},
            {"id": "gemini-weekly", "label": "Gemini 주간", "window": "weekly",
                "used_percent": 50.0, "remaining_percent": 50.0,
                "reset_at": "2026-12-20T03:31:49Z"}]})
    );
    assert_eq!(named(&quotas, "codex-cli")["status"], "estimated");
    assert_eq!(b.get("/quotas").await.1, quotas);
    assert_eq!(std::fs::read_to_string(&runs).unwrap(), "usage --json\n");

    // Failures are told, and only a refresh asks again.
    script("echo 'not signed in' >&2; exit 1");
    assert_eq!(named(&a.get(path).await.1, "agy-cli")["status"], "live");
    let failed = named(&a.get(&format!("{path}?refresh=1")).await.1, "agy-cli");
    assert_eq!((&failed["status"], &failed["buckets"]), (&json!("unavailable"), &json!([])));
    assert!(failed["error"].as_str().unwrap().contains("not signed in"), "{failed}");
    b.get("/quotas").await;
    assert_eq!(count(), 2);

    // Claude tells its limits along with a reply. Chats elsewhere cost nothing here.
    let claude = named(&a.get("/nodes/hub/quotas").await.1, "claude-cli");
    assert_eq!((&claude["status"], &claude["today_cost_usd"]), (&json!("estimated"), &json!(0.0)));
    for (profile, content) in [("claude", "limited"), ("myserver:codex", "hi")] {
        let id = a.session(json!({"ai_profile_id": profile})).await;
        assert_eq!(a.say(&id, content).await.0, StatusCode::OK);
    }
    let (_, hub) = a.get("/quotas").await;
    let claude = named(&hub, "claude-cli");
    assert_eq!((&claude["status"], &claude["today_cost_usd"]), (&json!("live"), &json!(0.25)));
    assert_eq!(claude["buckets"][0]["remaining_percent"], 75.0);
    assert_eq!(claude["reset_at"], "2999-01-01T00:00:00Z");
    assert_eq!(hub["providers"].as_array().unwrap().len(), 1, "{hub}");
    assert_eq!(named(&a.get(path).await.1, "codex-cli")["today_cost_usd"], 0.25);

    // Claude can also be asked. What it told stays when it fails later.
    let (cli, runs) = (a.dir.path().join("claude"), a.dir.path().join("runs"));
    let script = |body: &str| {
        let text = format!("#!/bin/sh\necho \"$*\" >> '{}'\n{body}\n", runs.display());
        std::fs::write(&cli, text).unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let count = || std::fs::read_to_string(&runs).unwrap_or_default().lines().count();
    script(
        r#"printf '%s' '{"is_error":false,"num_turns":0,"total_cost_usd":0,"result":"Current session: 32% used · resets Jan 2, 2999 at 9:20am (UTC)\nCurrent week (all models): 41% used · resets Jan 5, 2999 at 1pm (UTC)"}'"#,
    );
    let (status, saved) =
        a.call(Method::PUT, "/settings/providers/claude-cli", json!({"cli_path": cli})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let left = |hub: &Value| {
        let claude = named(hub, "claude-cli");
        let buckets = claude["buckets"].as_array().unwrap().iter();
        buckets.map(|b| b["remaining_percent"].as_f64().unwrap()).collect::<Vec<_>>()
    };
    let hub = a.get("/quotas").await.1;
    assert_eq!(left(&hub), [68.0, 59.0]);
    assert_eq!(named(&hub, "claude-cli")["reset_at"], "2999-01-02T09:20:00Z");
    script("echo 'not signed in' >&2; exit 1");
    a.get("/quotas").await;
    assert_eq!(count(), 1);
    let hub = a.get("/quotas?refresh=1").await.1;
    assert_eq!((left(&hub), count()), (vec![68.0, 59.0], 2));

    // Codex was used in a terminal.
    let sessions = b.dir.path().join("data/.codex/sessions/2026/01/01");
    std::fs::create_dir_all(&sessions).unwrap();
    let line = json!({"timestamp": "2026-01-01T00:00:00Z", "type": "event_msg", "payload": {
        "type": "token_count", "rate_limits": {
            "primary": {"used_percent": 30.0, "window_minutes": 300, "resets_at": 1_000_000_000},
            "secondary": {"used_percent": 40.0, "window_minutes": 10080,
                "resets_at": 32_000_000_000i64}}}});
    std::fs::write(sessions.join("rollout.jsonl"), format!("{line}\n")).unwrap();
    let codex = named(&a.get(path).await.1, "codex-cli");
    assert_eq!(codex["status"], "live");
    assert_eq!(codex["buckets"].as_array().unwrap().len(), 1, "{codex}");
    assert_eq!(codex["buckets"][0]["id"], "codex-weekly");
    assert_eq!(codex["buckets"][0]["remaining_percent"], 60.0);

    // Codex can also be asked live via `app-server`, and what it told stays when it fails later.
    let (codex_cli, codex_runs) = (b.dir.path().join("codex"), b.dir.path().join("codex-runs"));
    let codex_script = |body: &str| {
        let text = format!("#!/bin/sh\necho \"$*\" >> '{}'\n{body}\n", codex_runs.display());
        std::fs::write(&codex_cli, text).unwrap();
        std::fs::set_permissions(&codex_cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let codex_count = || std::fs::read_to_string(&codex_runs).unwrap_or_default().lines().count();
    codex_script(
        r#"while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '%s\n' '{"id":1,"result":{"userAgent":"codex"}}'
      printf '%s\n' '{"method":"skills/changed","params":{}}'
      ;;
    *'"method":"account/rateLimits/read"'*)
      printf '%s\n' '{"id":2,"result":{"rateLimits":{"limitId":"codex","primary":{"usedPercent":12,"windowDurationMins":300,"resetsAt":32000000000},"secondary":{"usedPercent":5,"windowDurationMins":10080,"resetsAt":32000500000}}}}'
      ;;
  esac
done"#,
    );
    let (status, saved) =
        b.call(Method::PUT, "/settings/providers/codex-cli", json!({"cli_path": codex_cli})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let codex = named(&a.get(path).await.1, "codex-cli");
    assert_eq!(codex["status"], "live");
    let codex_left: Vec<_> = codex["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["id"].as_str().unwrap(), b["remaining_percent"].as_f64().unwrap()))
        .collect();
    assert_eq!(codex_left, [("codex-5h", 88.0), ("codex-weekly", 95.0)]);
    codex_script(
        r#"while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*) printf '%s\n' '{"id":1,"result":{}}' ;;
    *'"method":"account/rateLimits/read"'*) printf '%s\n' '{"id":2,"error":{"code":-32600,"message":"auth required"}}' ;;
  esac
done"#,
    );
    a.get(path).await;
    assert_eq!(codex_count(), 1);
    let codex = named(&a.get(&format!("{path}?refresh=1")).await.1, "codex-cli");
    let codex_left: Vec<_> = codex["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["id"].as_str().unwrap(), b["remaining_percent"].as_f64().unwrap()))
        .collect();
    assert_eq!((codex_left, codex_count()), (vec![("codex-5h", 88.0), ("codex-weekly", 95.0)], 2));

    assert_eq!(a.get("/nodes/nope/quotas").await.0, StatusCode::NOT_FOUND);
}

fn git(root: &std::path::Path, args: &[&str]) -> String {
    let identity = ["-c", "user.name=t", "-c", "user.email=t@t"];
    let mut git = std::process::Command::new("git");
    let output = git.args(identity).args(args).current_dir(root).output().unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

impl Server {
    /// The URL of its checkpoints. `a.txt` contains `one`.
    async fn repository(&self, root: &std::path::Path, node: &str) -> String {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        git(root, &["init", "-q"]);
        git(root, &["add", "."]);
        git(root, &["commit", "-qm", "x"]);
        let body = json!({"name": "repo", "root_path": root, "node_id": node, "kind": "git"});
        let (status, project) = self.post("/projects", body).await;
        assert_eq!(status, StatusCode::CREATED, "{project}");
        format!("/projects/{}/checkpoints", project["id"].as_str().unwrap())
    }
}

#[tokio::test]
async fn checkpoints_bring_files_back() {
    let server = Server::start().await;
    let root = server.dir.path().join("repo");
    let url = server.repository(&root, "hub").await;
    let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();
    let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
    let head = git(&root, &["rev-parse", "HEAD"]);

    let (status, clean) = server.post(&url, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED, "{clean}");
    assert_eq!((&clean["label"], &clean["changed_files"]), (&json!("Checkpoint"), &json!(0)));
    assert_eq!((&clean["git_ref"], &clean["head_sha"]), (&json!(head), &json!(head)));

    write("a.txt", "two\n");
    write("notes", "mine");
    let (_, two) = server.post(&url, json!({"label": " Two "})).await;
    assert_eq!((&two["label"], &two["changed_files"]), (&json!("Two"), &json!(2)));
    assert_ne!(two["git_ref"], json!(head));
    let path = |cp: &Value, rest: &str| format!("{url}/{}/{rest}", cp["id"].as_str().unwrap());
    let kept = format!("refs/kame-checkpoints/{}", two["id"].as_str().unwrap());
    assert_eq!(json!(git(&root, &["rev-parse", &kept])), two["git_ref"]);
    assert_eq!(read("a.txt").unwrap(), "two\n");
    assert_eq!(git(&root, &["stash", "list"]), "");

    // The AI goes on, and even commits.
    write("a.txt", "three\n");
    write("b.txt", "new\n");
    git(&root, &["add", "a.txt", "b.txt"]);
    git(&root, &["commit", "-qm", "y"]);
    write("b.txt", "newer\n");
    let (status, diff) = server.get(&path(&two, "diff")).await;
    let diff = diff["diff"].as_str().unwrap();
    assert_eq!(status, StatusCode::OK);
    assert!(diff.contains("-two\n+three") && diff.contains("+newer"), "{diff}");

    let (status, restored) = server.post(&path(&two, "restore"), Value::Null).await;
    assert_eq!((status, &restored["restored"]), (StatusCode::OK, &json!(true)), "{restored}");
    assert_eq!(restored["checkpoint_id"], two["id"]);
    assert_eq!((read("a.txt").unwrap().as_str(), read("b.txt")), ("two\n", None));
    assert_eq!(read("notes").unwrap(), "mine");
    assert_eq!(server.get(&path(&two, "diff")).await.1["diff"], "");

    // Nothing was lost, as there is a backup.
    let (_, list) = server.get(&url).await;
    let labels: Vec<_> = list.as_array().unwrap().iter().map(|c| &c["label"]).collect();
    assert_eq!(labels, ["복원 전 자동 백업", "Two", "Checkpoint"]);
    assert_eq!(list[0]["id"], restored["backup_checkpoint_id"]);
    // Not even files that no checkpoint contains.
    write("b.txt", "untracked");
    let (status, error) = server.post(&path(&list[0], "restore"), Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(error["error"].as_str().unwrap().contains("`b.txt`"), "{error}");
    assert_eq!(
        (read("a.txt").unwrap().as_str(), read("b.txt").unwrap().as_str()),
        ("two\n", "untracked")
    );
    std::fs::remove_file(root.join("b.txt")).unwrap();
    server.post(&path(&list[0], "restore"), Value::Null).await;
    assert_eq!(
        (read("a.txt").unwrap().as_str(), read("b.txt").unwrap().as_str()),
        ("three\n", "newer\n")
    );

    // Without changes there is nothing to back up.
    std::fs::remove_file(root.join("notes")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "z"]);
    let (_, restored) = server.post(&path(&clean, "restore"), Value::Null).await;
    assert_eq!(restored["backup_checkpoint_id"], Value::Null);
    assert_eq!((read("a.txt").unwrap().as_str(), read("b.txt")), ("one\n", None));

    for id in ["nope", "..", "6f1c0f0e-0000-4000-8000-000000000000"] {
        let path = format!("{url}/{}/diff", id.replace("..", "..%2F.."));
        assert_eq!(server.get(&path).await.0, StatusCode::NOT_FOUND, "{id}");
    }
    let folder = server.project().await;
    let path = format!("/projects/{}/checkpoints", folder["id"].as_str().unwrap());
    assert_eq!(server.post(&path, json!({})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(server.post("/projects/nope/checkpoints", json!({})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(server.get("/projects/nope/checkpoints").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn checkpoints_of_remote_projects_are_proxied() {
    let (a, b) = paired().await;
    let root = b.dir.path().canonicalize().unwrap().join("repo");
    let url = a.repository(&root, "myserver").await;
    std::fs::write(root.join("a.txt"), "two\n").unwrap();
    let (status, made) = a.post(&url, json!({"label": "Two"})).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert!(url.contains(made["project_id"].as_str().unwrap()));
    assert_eq!(a.get(&url).await.1, json!([made]));

    std::fs::write(root.join("a.txt"), "three\n").unwrap();
    let path = format!("{url}/{}", made["id"].as_str().unwrap());
    let (_, diff) = a.get(&format!("{path}/diff")).await;
    assert!(diff["diff"].as_str().unwrap().contains("-two\n+three"), "{diff}");
    let (status, restored) = a.post(&format!("{path}/restore"), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{restored}");
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "two\n");
    let (_, list) = a.get(&url).await;
    assert_eq!(list[0]["id"], restored["backup_checkpoint_id"]);
    assert_eq!(list.as_array().unwrap().len(), 2);
}

impl Server {
    /// Makes a worktree by the URL of its project.
    async fn worktree(&self, project: &str, branch: &str) -> Value {
        let (status, made) =
            self.post(&format!("{project}/worktrees"), json!({"branch": branch})).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made
    }
}

/// The whole life of a worktree as `server` sees it, whose files are in `root`.
async fn worktree_lifecycle(server: &Server, root: &std::path::Path, node: &str, ai: &str) {
    let project = server.repository(root, node).await;
    let project = project.strip_suffix("/checkpoints").unwrap();
    let project_id = project.strip_prefix("/projects/").unwrap();
    git(root, &["branch", "-M", "trunk"]);
    let list = format!("{project}/worktrees");

    let made = server.worktree(project, "feat/login").await;
    let path = root.join(".kame-worktrees").join("feat-login");
    assert_eq!((&made["branch"], &made["path"]), (&json!("feat/login"), &json!(path)));
    assert_eq!((&made["project_id"], &made["status"]), (&json!(project_id), &json!("active")));
    assert!(server.get(&list).await.1.as_array().unwrap().contains(&made));
    assert_eq!(git(root, &["status", "--porcelain"]), "");
    for (body, expected) in [
        (json!({"branch": "a b"}), StatusCode::BAD_REQUEST),
        (json!({"branch": "x", "base_branch": "nope"}), StatusCode::BAD_REQUEST),
        (json!({"branch": "feat/login"}), StatusCode::CONFLICT),
    ] {
        let (status, error) = server.post(&list, body).await;
        assert_eq!(status, expected, "{error}");
    }
    let id = made["id"].as_str().unwrap();

    // Files and diffs, by either kind of URL, and only of the worktree.
    let query = format!("worktree_id={id}&path=a.txt");
    let by_node = |op: &str| format!("/nodes/{node}/{op}?project_id={project_id}&{query}");
    for (url, text) in [
        (format!("{project}/files/content?{query}"), "two\n"),
        (by_node("files/content"), "three\n"),
    ] {
        let (status, saved) = server.call(Method::PUT, &url, json!({"content": text})).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(server.get(&url).await.1["content"], text);
        assert_eq!(std::fs::read_to_string(path.join("a.txt")).unwrap(), text);
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "one\n");
    }
    for url in [format!("{project}/git/diff?{query}"), by_node("git/diff")] {
        let (_, diff) = server.get(&url).await;
        assert!(diff["diff"].as_str().unwrap().contains("-one\n+three"), "{diff}");
    }
    assert_eq!(server.get(&format!("{project}/git/diff")).await.1["diff"], "");
    let (_, tree) = server.get(&format!("{project}/files?worktree_id={id}")).await;
    assert_eq!(tree["entries"].as_array().unwrap().len(), 1, "{tree}");
    let (_, tree) = server.get(&by_node("files/tree").replace("&path=a.txt", "")).await;
    assert_eq!(tree["entries"].as_array().unwrap().len(), 1, "{tree}");
    for op in ["files", "git/diff", "checkpoints"] {
        let url = format!("{project}/{op}?worktree_id=nope");
        assert_eq!(server.get(&url).await.0, StatusCode::NOT_FOUND, "{op}");
    }

    // Checkpoints.
    let checkpoints = format!("{project}/checkpoints");
    let (status, kept) = server.post(&format!("{checkpoints}?worktree_id={id}"), Value::Null).await;
    assert_eq!((status, &kept["changed_files"]), (StatusCode::CREATED, &json!(1)), "{kept}");
    assert_eq!(server.get(&format!("{checkpoints}?worktree_id={id}")).await.1, json!([kept]));
    assert_eq!(server.get(&checkpoints).await.1, json!([]));
    std::fs::write(path.join("a.txt"), "four\n").unwrap();
    let cp = |op: &str| format!("{checkpoints}/{}/{op}", kept["id"].as_str().unwrap());
    let (_, diff) = server.get(&format!("{}?worktree_id={id}", cp("diff"))).await;
    assert!(diff["diff"].as_str().unwrap().contains("-three\n+four"), "{diff}");
    assert_eq!(server.get(&cp("diff")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(server.post(&cp("restore"), Value::Null).await.0, StatusCode::NOT_FOUND);
    let restore = format!("{}?worktree_id={id}", cp("restore"));
    assert_eq!(server.post(&restore, Value::Null).await.0, StatusCode::OK);
    assert_eq!(std::fs::read_to_string(path.join("a.txt")).unwrap(), "three\n");
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "one\n");

    // Chats work in it and know the branch.
    let body = json!({"ai_profile_id": ai, "project_id": project_id, "worktree_id": id});
    let chat = server.session(body).await;
    let (_, sessions) = server.get(&format!("/sessions?project_id={project_id}")).await;
    assert_eq!((&sessions[0]["id"], &sessions[0]["worktree_id"]), (&json!(chat), &json!(id)));
    let answer = async |prompt: &str| {
        let (status, reply) = server.say(&chat, prompt).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        reply["assistant_message"]["content"].as_str().unwrap().to_owned()
    };
    assert_eq!(answer("where").await, format!("{} None", path.display()));
    let line = format!("Workspace: {} (git worktree, branch: feat/login)", path.display());
    let context = answer("context").await;
    assert!(context.contains(&line), "{context}");
    let body = json!({"ai_profile_id": ai, "project_id": project_id});
    let in_root = server.session(body).await;
    let (_, reply) = server.say(&in_root, "where").await;
    assert_eq!(reply["assistant_message"]["content"], format!("{} None", root.display()));
    for (body, expected) in [
        (json!({"ai_profile_id": ai, "worktree_id": id}), StatusCode::BAD_REQUEST),
        (
            json!({"ai_profile_id": ai, "project_id": project_id, "worktree_id": "nope"}),
            StatusCode::NOT_FOUND,
        ),
    ] {
        assert_eq!(server.post("/sessions", body).await.0, expected);
    }

    // Merging.
    let merge = format!("{list}/{id}/merge");
    let into = json!({"target_branch": "trunk"});
    git(&path, &["commit", "-qam", "three"]);
    std::fs::write(path.join("later"), "x").unwrap();
    std::fs::write(root.join("dirty"), "x").unwrap();
    let (status, error) = server.post(&merge, into.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert!(error["error"].as_str().unwrap().contains("커밋되지 않은"), "{error}");
    std::fs::remove_file(root.join("dirty")).unwrap();
    let (status, merged) = server.post(&merge, into.clone()).await;
    assert_eq!((status, &merged["merged"]), (StatusCode::OK, &json!(true)), "{merged}");
    assert_eq!(
        (&merged["branch"], &merged["target_branch"]),
        (&json!("feat/login"), &json!("trunk"))
    );
    assert!(merged["message"].as_str().unwrap().contains("1개는 포함되지"), "{merged}");
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "three\n");
    assert_eq!(git(root, &["log", "-1", "--format=%s"]), "Merge branch 'feat/login'");

    std::fs::write(path.join("a.txt"), "theirs\n").unwrap();
    git(&path, &["commit", "-qam", "theirs"]);
    std::fs::write(root.join("a.txt"), "ours\n").unwrap();
    git(root, &["commit", "-qam", "ours"]);
    let (status, error) = server.post(&merge, into).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    let message = error["error"].as_str().unwrap();
    assert!(message.contains("충돌") && message.contains("a.txt"), "{message}");
    assert_eq!(git(root, &["status", "--porcelain"]), "");
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "ours\n");

    // Deleting, which ends the chats in it only.
    let url = format!("{list}/{id}?delete_branch=1");
    let dropped = root.parent().unwrap().join("dropped");
    let mut ws = events_after_snapshot(server, server.nodes().await).await;
    let forever = format!("forever {}", dropped.display());
    let (_, ()) = tokio::join!(server.say(&chat, &forever), async {
        // Replies on other machines only arrive when they are done.
        wait_for(&mut ws, |e| matches!(e, ClientEvent::NodeActivity { active: true, .. })).await;
        assert_eq!(server.call(Method::DELETE, &url, Value::Null).await.0, StatusCode::CONFLICT);
        server.post(&format!("/sessions/{chat}/cancel"), Value::Null).await;
    });
    let (status, error) = server.call(Method::DELETE, &url, Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{error}");
    assert!(!path.exists());
    let (_, left) = server.get(&list).await;
    assert!(left.as_array().unwrap().iter().all(|w| w["id"] != id), "{left}");
    let (_, sessions) = server.get(&format!("/sessions?project_id={project_id}")).await;
    let sessions: Vec<_> = sessions.as_array().unwrap().iter().map(|s| &s["id"]).collect();
    assert_eq!(sessions, [&json!(in_root)]);
    assert_eq!(server.call(Method::DELETE, &url, Value::Null).await.0, StatusCode::NOT_FOUND);
    // Not merged, so kept after all.
    git(root, &["rev-parse", "--verify", "refs/heads/feat/login"]);
}

impl Server {
    async fn nodes(&self) -> usize {
        self.get("/nodes").await.1.as_array().unwrap().len()
    }
}

#[tokio::test]
async fn worktrees_are_made_used_merged_and_deleted() {
    let server = Server::start().await;
    let root = server.dir.path().canonicalize().unwrap().join("repo");
    worktree_lifecycle(&server, &root, "hub", "claude").await;

    // The project's own checkout is one of them, but cannot go.
    let (_, projects) = server.get("/projects").await;
    let project = format!("/projects/{}", projects[0]["id"].as_str().unwrap());
    let list = format!("{project}/worktrees");
    let (_, main) = server.get(&list).await;
    assert_eq!((main.as_array().unwrap().len(), &main[0]["path"]), (1, &json!(root)));
    let main = format!("{list}/{}", main[0]["id"].as_str().unwrap());
    let (status, error) = server.call(Method::DELETE, &main, Value::Null).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(server.post(&format!("{main}/merge"), json!({})).await.0, StatusCode::BAD_REQUEST);
    assert!(root.join("a.txt").exists());

    // Nor do worktrees belong to other projects, or to folders.
    let made = server.worktree(&project, "b").await;
    let folder = server.project().await;
    let folder = format!("/projects/{}", folder["id"].as_str().unwrap());
    let id = made["id"].as_str().unwrap();
    for op in ["files", "checkpoints"] {
        let url = format!("{folder}/{op}?worktree_id={id}");
        assert_eq!(server.get(&url).await.0, StatusCode::NOT_FOUND);
    }
    let url = format!("{folder}/worktrees/{id}");
    assert_eq!(server.call(Method::DELETE, &url, Value::Null).await.0, StatusCode::NOT_FOUND);
    let body = json!({"branch": "x"});
    let (status, error) = server.post(&format!("{folder}/worktrees"), body.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(error["error"].as_str().unwrap().contains("git 프로젝트가 아니"), "{error}");
    let unknown = server.post("/projects/nope/worktrees", body).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn worktrees_of_remote_projects_are_proxied() {
    let (a, b) = paired().await;
    let root = b.dir.path().canonicalize().unwrap().join("repo");
    worktree_lifecycle(&a, &root, "myserver", "myserver:codex").await;
    // Only the project's own checkout is left there.
    let (_, projects) = b.get("/projects").await;
    assert_eq!(projects.as_array().unwrap().len(), 1);
    let list = format!("/projects/{}/worktrees", projects[0]["id"].as_str().unwrap());
    assert_eq!(b.get(&list).await.1.as_array().unwrap().len(), 1);
    assert_eq!(b.get("/sessions").await.1.as_array().unwrap().len(), 1);

    // One that the other server deleted never turns into the project's checkout.
    let (_, project) = a.get("/projects").await;
    let project = format!("/projects/{}", project[0]["id"].as_str().unwrap());
    let made = a.worktree(&project, "gone").await;
    let (_, there) = b.get(&list).await;
    let there = there.as_array().unwrap().iter().find(|w| w["branch"] == "gone").unwrap();
    let url = format!("{list}/{}", there["id"].as_str().unwrap());
    assert_eq!(b.call(Method::DELETE, &url, Value::Null).await.0, StatusCode::NO_CONTENT);
    let id = made["id"].as_str().unwrap();
    let file = format!("{project}/files/content?worktree_id={id}&path=a.txt");
    let (status, error) = a.call(Method::PUT, &file, json!({"content": "x"})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    let url = format!("{project}/worktrees/{id}");
    assert_eq!(a.call(Method::DELETE, &url, Value::Null).await.0, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn repositories_are_copied_to_servers_without_them() {
    let (a, b) = paired().await;
    let here = a.dir.path().canonicalize().unwrap().join("repo");
    let url = a.repository(&here, "hub").await;
    let source = url.strip_suffix("/checkpoints").unwrap();
    git(&here, &["branch", "start"]);
    let parent = b.dir.path().canonicalize().unwrap().join("copies");
    std::fs::create_dir(&parent).unwrap();
    let body = json!({"node_id": "myserver", "parent": parent});
    let (status, copy) = a.post(&format!("{source}/copy"), body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{copy}");
    assert_eq!((&copy["node_id"], &copy["kind"]), (&json!("myserver"), &json!("git")));
    let there = std::path::PathBuf::from(copy["root_path"].as_str().unwrap());
    assert_eq!(there.parent().unwrap(), parent);
    let head = git(&here, &["rev-parse", "HEAD"]);
    assert_eq!(git(&there, &["rev-parse", "HEAD"]), head);
    // Asking again, such as after a failure, gives the same one.
    assert_eq!(a.post(&format!("{source}/copy"), body).await.1["id"], copy["id"]);
    assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 1);

    let project = format!("/projects/{}", copy["id"].as_str().unwrap());
    let body = json!({"branch": "feat/x", "base_branch": "start"});
    let (status, made) = a.post(&format!("{project}/worktrees"), body).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert!(std::path::Path::new(made["path"].as_str().unwrap()).starts_with(&there));

    // And from the other server to this one.
    let far = b.dir.path().canonicalize().unwrap().join("far");
    let url = a.repository(&far, "myserver").await;
    git(
        &far,
        &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--amend", "-m", "far"],
    );
    let source = url.strip_suffix("/checkpoints").unwrap();
    let parent = a.dir.path().canonicalize().unwrap().join("copies");
    std::fs::create_dir(&parent).unwrap();
    let body = json!({"node_id": "hub", "parent": parent});
    let (status, copy) = a.post(&format!("{source}/copy"), body).await;
    assert_eq!(status, StatusCode::CREATED, "{copy}");
    let there = std::path::PathBuf::from(copy["root_path"].as_str().unwrap());
    assert_eq!(there.parent().unwrap(), parent);
    assert_eq!(git(&there, &["rev-parse", "HEAD"]), git(&far, &["rev-parse", "HEAD"]));

    let folder = a.project().await;
    let url = format!("/projects/{}/copy", folder["id"].as_str().unwrap());
    let refused = a.post(&url, json!({"node_id": "myserver"})).await;
    assert_eq!(refused.0, StatusCode::BAD_REQUEST);
}

/// Worktrees and branches that were made without kame, as `server` sees them.
async fn worktrees_made_elsewhere(server: &Server, root: &std::path::Path, node: &str) {
    let project = server.repository(root, node).await;
    let project = project.strip_suffix("/checkpoints").unwrap();
    let base = git(root, &["branch", "--show-current"]);
    let elsewhere = root.parent().unwrap().join("by-hand");
    git(root, &["worktree", "add", "-q", "-b", "feat/hand", elsewhere.to_str().unwrap()]);
    git(root, &["branch", "loose"]);

    let list = format!("{project}/worktrees");
    let branches = async || {
        let (_, listed) = server.get(&list).await;
        let mut listed: Vec<_> = listed
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["branch"].as_str().unwrap().to_owned())
            .collect();
        listed.sort();
        listed
    };
    assert_eq!(branches().await, ["feat/hand", base.as_str()]);
    // Listed once, however often it is asked for.
    assert_eq!(branches().await, ["feat/hand", base.as_str()]);
    let (status, all) = server.get(&format!("{project}/branches")).await;
    assert_eq!(status, StatusCode::OK, "{all}");
    let mut expected = vec![base.as_str(), "feat/hand", "loose"];
    expected.sort_unstable();
    assert_eq!(all, json!(expected));
    // A branch without a checkout gets one, as it is.
    let made = server.worktree(project, "loose").await;
    assert_eq!(made["branch"], "loose");
    assert_eq!(branches().await, ["feat/hand", "loose", base.as_str()]);
    // A branch that is checked out elsewhere since is followed.
    git(&elsewhere, &["switch", "-q", "-c", "feat/renamed"]);
    assert_eq!(branches().await, ["feat/renamed", "loose", base.as_str()]);
}

#[tokio::test]
async fn worktrees_made_elsewhere_are_listed() {
    let server = Server::start().await;
    let root = server.dir.path().join("repo");
    worktrees_made_elsewhere(&server, &root, "hub").await;
}

#[tokio::test]
async fn worktrees_made_elsewhere_are_listed_for_remote_projects() {
    let (a, b) = paired().await;
    let root = b.dir.path().canonicalize().unwrap().join("repo");
    worktrees_made_elsewhere(&a, &root, "myserver").await;
}

/// Changes files on `node` as `server` sees it, in a repository made at `root`.
async fn file_changes(server: &Server, root: &std::path::Path, node: &str) {
    let project = server.repository(root, node).await;
    let project = project.strip_suffix("/checkpoints").unwrap();
    let project_id = project.strip_prefix("/projects/").unwrap();
    let worktree = server.worktree(project, "side").await;
    let side = std::path::PathBuf::from(worktree["path"].as_str().unwrap());
    std::fs::write(root.parent().unwrap().join("secret"), "s").unwrap();

    for (scope, dir, other) in [(Value::Null, root, &*side), (worktree["id"].clone(), &side, root)]
    {
        let post = async |op: &str, mut body: Value| {
            body["project_id"] = json!(project_id);
            if !scope.is_null() {
                body["worktree_id"] = scope.clone();
            }
            server.post(&format!("/nodes/{node}/files/{op}"), body).await
        };
        let delete = async |path: &str| {
            let mut url = format!("/nodes/{node}/files?project_id={project_id}&path={path}");
            if let Some(id) = scope.as_str() {
                url.push_str(&format!("&worktree_id={id}"));
            }
            server.call(Method::DELETE, &url, Value::Null).await
        };
        let (ok, created) = (StatusCode::OK, StatusCode::CREATED);

        let made = post("mkdir", json!({"path": "./문서/deep"})).await;
        assert_eq!(made, (created, json!({"path": "문서/deep"})));
        assert!(dir.join("문서/deep").is_dir() && !other.join("문서").exists());
        std::fs::write(dir.join("문서/deep/b & c.txt"), "b").unwrap();

        let copy = post("duplicate", json!({"path": "문서/deep/b & c.txt"})).await;
        assert_eq!(copy, (created, json!({"path": "문서/deep/b & c copy.txt"})));
        let copy = post("duplicate", json!({"path": "문서"})).await;
        assert_eq!(copy, (created, json!({"path": "문서 copy"})));
        let copy = post("duplicate", json!({"path": "문서"})).await;
        assert_eq!(copy, (created, json!({"path": "문서 copy 2"})));
        let text = std::fs::read_to_string(dir.join("문서 copy 2/deep/b & c copy.txt")).unwrap();
        assert_eq!(text, "b");

        let moved = post("rename", json!({"from": "문서 copy", "to": "new/docs"})).await;
        assert_eq!(moved, (ok, json!({"path": "new/docs"})));
        assert!(dir.join("new/docs/deep").is_dir() && !dir.join("문서 copy").exists());
        let (status, error) = post("rename", json!({"from": "문서", "to": "a.txt"})).await;
        assert_eq!(status, StatusCode::CONFLICT, "{error}");
        assert!(error["error"].as_str().unwrap().contains("이미 있습니다"), "{error}");
        let missing = post("rename", json!({"from": "nope", "to": "x"})).await;
        assert_eq!(missing.0, StatusCode::NOT_FOUND, "{}", missing.1);

        for (path, expected, reason) in [
            ("", StatusCode::BAD_REQUEST, "최상위 폴더"),
            (".", StatusCode::BAD_REQUEST, "최상위 폴더"),
            (".git", StatusCode::FORBIDDEN, ".git은 변경하거나 삭제할 수 없습니다"),
            (".git/config", StatusCode::FORBIDDEN, ".git은 변경하거나 삭제할 수 없습니다"),
            ("../secret", StatusCode::FORBIDDEN, "프로젝트 폴더 밖"),
            ("new/../../secret", StatusCode::FORBIDDEN, "프로젝트 폴더 밖"),
            ("/etc/passwd", StatusCode::FORBIDDEN, "프로젝트 폴더 밖"),
        ] {
            for (status, error) in [
                post("mkdir", json!({"path": path})).await,
                post("rename", json!({"from": path, "to": "x"})).await,
                post("rename", json!({"from": "a.txt", "to": path})).await,
                post("duplicate", json!({"path": path})).await,
                delete(path).await,
            ] {
                assert_eq!(status, expected, "{path:?}: {error}");
                assert!(error["error"].as_str().unwrap().contains(reason), "{path:?}: {error}");
            }
        }
        assert!(dir.join(".git").exists());

        let file = delete("new/docs/deep/b%20%26%20c.txt").await;
        assert_eq!(file, (StatusCode::NO_CONTENT, Value::Null));
        assert!(!dir.join("new/docs/deep/b & c.txt").exists());
        assert!(dir.join("new/docs/deep/b & c copy.txt").exists());
        for path in ["new", "문서", "문서 copy 2", "a.txt"] {
            assert_eq!(delete(path).await.0, StatusCode::NO_CONTENT, "{path}");
            assert!(!dir.join(path).exists(), "{path}");
        }
        assert_eq!(delete("a.txt").await.0, StatusCode::NOT_FOUND);
        // Only in the one that was asked for.
        assert_eq!(other.join("a.txt").exists(), scope.is_null());
    }

    // An unknown worktree never turns into the project's own checkout.
    let body = json!({"project_id": project_id, "worktree_id": "nope", "path": "x"});
    for op in ["mkdir", "duplicate"] {
        let (status, _) = server.post(&format!("/nodes/{node}/files/{op}"), body.clone()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{op}");
    }
    let body = json!({"project_id": project_id, "worktree_id": "nope", "from": "x", "to": "y"});
    let (status, _) = server.post(&format!("/nodes/{node}/files/rename"), body).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let url = format!("/nodes/{node}/files?project_id={project_id}&worktree_id=nope&path=x");
    assert_eq!(server.call(Method::DELETE, &url, Value::Null).await.0, StatusCode::NOT_FOUND);
    assert!(!root.join("x").exists());
    assert_eq!(std::fs::read_to_string(root.parent().unwrap().join("secret")).unwrap(), "s");
}

#[tokio::test]
async fn files_are_made_renamed_duplicated_and_deleted() {
    let server = Server::start().await;
    let root = server.dir.path().canonicalize().unwrap().join("repo");
    file_changes(&server, &root, "hub").await;
}

#[tokio::test]
async fn file_changes_on_remote_nodes_are_proxied() {
    let (a, b) = paired().await;
    let root = b.dir.path().canonicalize().unwrap().join("repo");
    file_changes(&a, &root, "myserver").await;
}

async fn requested(ws: &mut Events) -> Value {
    loop {
        let event = next_event(ws).await;
        if matches!(event, ClientEvent::PermissionRequested { .. }) {
            return serde_json::to_value(event).unwrap()["data"].take();
        }
    }
}

#[tokio::test]
async fn refused_tools_can_be_allowed() {
    // The AI runs here, or on another machine.
    let (a, b) = paired().await;
    for (ai, node) in [("claude", "hub"), ("myserver:codex", "myserver")] {
        let id = a.session(json!({"ai_profile_id": ai})).await;
        let mut ws = events_after_snapshot(&a, 2).await;
        let ask = async |ws: &mut Events, prompt: &str| {
            assert_eq!(a.say(&id, prompt).await.0, StatusCode::BAD_GATEWAY, "{prompt}");
            requested(ws).await
        };
        let decide = async |request: &Value, decision: &str| {
            let path = format!("/permissions/{}/decide", request["id"].as_str().unwrap());
            a.post(&path, json!({"decision": decision})).await
        };
        let request = ask(&mut ws, "use Bash").await;
        assert_eq!(request["session_id"], json!(id));
        assert_eq!((&request["ai_profile_id"], &request["node_id"]), (&json!(ai), &json!(node)));
        assert_eq!(
            (&request["tool_name"], &request["prompt"]),
            (&json!("Bash"), &json!("use Bash"))
        );
        let list = format!("/sessions/{id}/permissions");
        let (_, listed) = a.get(&list).await;
        assert_eq!((&listed[0]["id"], &listed[0]["status"]), (&request["id"], &json!("pending")));

        let (status, answer) = decide(&request, "allow").await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(
            answer,
            json!({"id": request["id"], "status": "allowed", "tool_name": "Bash",
            "retry_prompt": "use Bash"})
        );
        loop {
            let event = next_event(&mut ws).await;
            if let ClientEvent::PermissionDecided { id, decision, .. } = event {
                assert_eq!(
                    (json!(id), decision),
                    (request["id"].clone(), PermissionDecision::Allow)
                );
                break;
            }
        }
        assert_eq!(decide(&request, "deny").await.0, StatusCode::CONFLICT);
        // Allowed once means once.
        assert_eq!(a.say(&id, "use Bash").await.0, StatusCode::OK);
        let request = ask(&mut ws, "use Bash").await;
        let (_, answer) = decide(&request, "deny").await;
        assert_eq!((&answer["status"], &answer["retry_prompt"]), (&json!("denied"), &Value::Null));
        // It does not count for another prompt either.
        let request = ask(&mut ws, "use Bash").await;
        decide(&request, "allow").await;
        a.say(&id, "hi").await;
        let request = ask(&mut ws, "use Bash").await;

        assert_eq!(decide(&request, "always_allow").await.1["status"], "always_allowed");
        for _ in 0..2 {
            assert_eq!(a.say(&id, "use Bash").await.0, StatusCode::OK);
        }
        ask(&mut ws, "use Write").await;
        let (_, listed) = a.get(&list).await;
        let listed: Vec<_> = listed.as_array().unwrap().iter().map(|r| &r["status"]).collect();
        assert_eq!(listed, ["pending", "always_allowed", "allowed", "denied", "allowed"]);
    }
    let other = b.session(json!({"ai_profile_id": "antigravity"})).await;
    assert_eq!(b.say(&other, "use Bash").await.0, StatusCode::BAD_GATEWAY, "another AI");
    let unknown = a.post("/permissions/nope/decide", json!({"decision": "allow"})).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    assert_eq!(a.get("/sessions/nope/permissions").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn decisions_made_on_the_other_machine_are_taken_over() {
    let (a, b) = paired().await;
    let id = a.session(json!({"ai_profile_id": "myserver:codex"})).await;
    let mut ws = events_after_snapshot(&a, 2).await;
    assert_eq!(a.say(&id, "use Bash").await.0, StatusCode::BAD_GATEWAY);
    let request = requested(&mut ws).await;
    let path = format!("/permissions/{}/decide", request["id"].as_str().unwrap());
    assert_eq!(b.post(&path, json!({"decision": "deny"})).await.0, StatusCode::OK);

    let (status, error) = a.post(&path, json!({"decision": "allow"})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["error"], "이미 처리된 권한 요청입니다.");
    let (_, listed) = a.get(&format!("/sessions/{id}/permissions")).await;
    assert_eq!(listed[0]["status"], "denied");
}

#[tokio::test]
async fn quotas_leave_out_gemini() {
    let installed = [Provider::CodexCli, Provider::GeminiCli];
    let server = Server::start_with(true, &installed).await;
    // Also when it has a key.
    let (status, _) =
        server.call(Method::PUT, "/settings/providers/google", json!({"api_key": "k"})).await;
    assert_eq!(status, StatusCode::OK);
    let providers = |quotas: &Value| {
        let all = quotas["providers"].as_array().unwrap().iter();
        all.map(|p| p["provider"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    for path in ["/quotas", "/nodes/hub/quotas"] {
        let (status, quotas) = server.get(path).await;
        assert_eq!((status, providers(&quotas)), (StatusCode::OK, vec!["codex-cli".to_owned()]));
    }

    // A server of an earlier version still tells about it.
    let quota = |provider: &str| {
        json!({"provider": provider, "name": provider, "plan": null, "buckets": [],
            "reset_at": null, "today_cost_usd": 0.0, "status": "estimated", "error": null})
    };
    let old = json!({"node_id": "x", "fetched_at": "2026-01-01T00:00:00Z",
        "providers": [quota("gemini-cli"), quota("agy-cli"), quota("google")]});
    let app = axum::Router::new()
        .route("/api/v1/quotas", axum::routing::get(move || async move { axum::Json(old) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let node = json!({"id": "nas", "name": "NAS", "os": "linux", "address": address,
        "api_token": TOKEN});
    assert_eq!(server.post("/nodes", node).await.0, StatusCode::CREATED);
    let (status, quotas) = server.get("/nodes/nas/quotas").await;
    assert_eq!((status, providers(&quotas)), (StatusCode::OK, vec!["agy-cli".to_owned()]));
}

#[tokio::test]
async fn usage_is_grouped_by_the_days_of_the_user() {
    let server = Server::start().await;
    let id = server.session(json!({"ai_profile_id": "claude"})).await;
    let file = server.dir.path().join("data/kame.db");
    let db = sqlx::SqlitePool::connect(&format!("sqlite:{}", file.display())).await.unwrap();
    // In Korea, the second one is on the next day.
    for at in ["2026-03-01T14:59:59.999Z", "2026-03-01T15:00:00.000Z"] {
        server.say(&id, "hi").await;
        let sql = "UPDATE token_usage SET created_at = ? WHERE created_at > '2026-03-02'";
        assert_eq!(sqlx::query(sql).bind(at).execute(&db).await.unwrap().rows_affected(), 1);
    }
    let days = async |query: &str| {
        let (status, usage) = server.get(&format!("/usage/summary?group_by=day{query}")).await;
        assert_eq!(status, StatusCode::OK, "{usage}");
        let groups = usage["groups"].as_array().unwrap().iter();
        groups
            .map(|g| format!("{} {}", g["key"].as_str().unwrap(), g["requests"]))
            .collect::<Vec<_>>()
    };
    assert_eq!(days("").await, ["2026-03-01 2"]);
    assert_eq!(days("&tz_offset_minutes=540").await, ["2026-03-01 1", "2026-03-02 1"]);
    assert_eq!(days("&tz_offset_minutes=-900").await, ["2026-03-01 2"]);
    // A day as the period is the user's too.
    let today = "&from=2026-03-02&to=2026-03-02";
    assert!(days(today).await.is_empty());
    assert_eq!(days(&format!("{today}&tz_offset_minutes=540")).await, ["2026-03-02 1"]);
    let (_, usage) = server.get("/usage?group_by=day&tz_offset_minutes=540").await;
    assert_eq!(
        (&usage["totals"]["requests"], &usage["groups"][1]["key"]),
        (&json!(2), &json!("2026-03-02"))
    );
}

#[tokio::test]
async fn changed_lists_are_announced() {
    let server = Server::start().await;
    let mut ws = server.events().await;
    let root = server.dir.path().join("repo");
    let checkpoints = server.repository(&root, "hub").await;
    assert_eq!(next_event(&mut ws).await, ClientEvent::ProjectsUpdated {});
    let project = checkpoints.strip_suffix("/checkpoints").unwrap();
    let project_id = project.strip_prefix("/projects/").unwrap().to_owned();
    let worktrees = ClientEvent::WorktreesUpdated { project_id };

    let made = server.worktree(project, "feat").await;
    assert_eq!(next_event(&mut ws).await, worktrees);
    let url = format!("{project}/worktrees/{}", made["id"].as_str().unwrap());
    let (status, merged) = server.post(&format!("{url}/merge"), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{merged}");
    assert_eq!(next_event(&mut ws).await, worktrees);
    let delete = async |path: &str| server.call(Method::DELETE, path, Value::Null).await.0;
    assert_eq!(delete(&url).await, StatusCode::NO_CONTENT);
    assert_eq!(next_event(&mut ws).await, worktrees);

    let body = json!({
        "name": "Report", "ai_profile_id": "claude", "trigger_type": "webhook", "prompt": "hi",
    });
    let (_, automation) = server.post("/automations", body).await;
    assert_eq!(next_event(&mut ws).await, ClientEvent::AutomationsUpdated {});
    let path = format!("/automations/{}", automation["id"].as_str().unwrap());
    let (status, _) = server.call(Method::PATCH, &path, json!({"name": "Daily"})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next_event(&mut ws).await, ClientEvent::AutomationsUpdated {});
    assert_eq!(delete(&path).await, StatusCode::NO_CONTENT);
    assert_eq!(next_event(&mut ws).await, ClientEvent::AutomationsUpdated {});

    // What fails changes nothing, so only the deletion that works is announced.
    assert_eq!(delete("/projects/nope").await, StatusCode::NOT_FOUND);
    assert_eq!(delete(&url).await, StatusCode::NOT_FOUND);
    assert_eq!(delete(project).await, StatusCode::NO_CONTENT);
    assert_eq!(next_event(&mut ws).await, ClientEvent::ProjectsUpdated {});
}

/// A terminal, with everything it printed so far.
#[cfg(unix)]
struct Terminal {
    ws: Events,
    printed: String,
}

#[cfg(unix)]
impl Terminal {
    async fn open(server: &Server, node: &str, query: &str) -> Self {
        let url = format!("ws://{}/ws/nodes/{node}/terminal?token={TOKEN}&{query}", server.address);
        let (ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        Self { ws, printed: String::new() }
    }

    /// The next message that is not output, or `None` at the end.
    async fn next(&mut self, until: &str) -> Option<Value> {
        while until.is_empty() || !self.printed.contains(until) {
            let frame = tokio::time::timeout(Duration::from_secs(20), self.ws.next()).await;
            let frame = frame.unwrap_or_else(|_| panic!("no {until:?} in {:?}", self.printed));
            let Some(Ok(frame)) = frame else { return None };
            if !frame.is_text() {
                continue;
            }
            let message: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            if message["type"] != "output" {
                return Some(message);
            }
            self.printed.push_str(message["data"].as_str().unwrap());
        }
        None
    }

    async fn shows(&mut self, text: &str) {
        assert_eq!(self.next(text).await, None);
        assert!(self.printed.contains(text), "no {text:?} in {:?}", self.printed);
    }

    async fn send(&mut self, message: Value) {
        self.ws.send(Frame::text(message.to_string())).await.unwrap();
    }

    async fn enter(&mut self, line: &str) {
        self.send(json!({"type": "input", "data": format!("{line}\n")})).await;
    }
}

/// Uses a shell in `root`, which is on the node.
#[cfg(unix)]
async fn use_terminal(server: &Server, node: &str, query: &str, root: &std::path::Path) {
    let mut terminal = Terminal::open(server, node, query).await;
    let ready = terminal.next("").await.unwrap();
    assert_eq!((&ready["type"], &ready["node_id"]), (&json!("ready"), &json!(node)), "{ready}");
    assert_eq!(ready["cwd"], json!(root));
    assert!(ready["shell"].as_str().unwrap().starts_with('/'), "{ready}");

    // The line itself is echoed too, so the results are put together by the shell.
    terminal.enter("echo hello-\"kame\"-pty").await;
    terminal.shows("hello-kame-pty").await;
    terminal.enter("echo at:\"$(pwd -P)\" \"$TERM\"").await;
    terminal.shows(&format!("at:{} xterm-256color", root.display())).await;
    terminal.enter("echo first:$(stty size)").await;
    terminal.shows("first:30 100").await;
    terminal.send(json!({"type": "resize", "cols": 120, "rows": 36})).await;
    terminal.enter("echo second:$(stty size)").await;
    terminal.shows("second:36 120").await;
    terminal.send(json!({"type": "resize", "cols": 9999, "rows": 1})).await;
    terminal.send(json!({"type": "unheard of"})).await;
    terminal.ws.send(Frame::binary(&b"echo third:$(stty size)\n"[..])).await.unwrap();
    terminal.shows("third:5 400").await;

    terminal.enter("exit 3").await;
    assert_eq!(terminal.next("").await, Some(json!({"type": "exit", "code": 3})));
    assert_eq!(terminal.next("").await, None);
}

#[cfg(unix)]
impl Server {
    /// Registers a directory on a node as a project.
    async fn folder(&self, root: &std::path::Path, node: &str) -> String {
        std::fs::create_dir_all(root).unwrap();
        let body = json!({"name": "p", "root_path": root, "node_id": node});
        let (status, project) = self.post("/projects", body).await;
        assert_eq!(status, StatusCode::CREATED, "{project}");
        project["id"].as_str().unwrap().to_owned()
    }
}

#[cfg(unix)]
#[tokio::test]
async fn terminals_run_a_shell() {
    let server = Server::start().await;
    let root = server.dir.path().canonicalize().unwrap().join("my dir & 한글");
    let project = server.folder(&root, "hub").await;
    use_terminal(&server, "hub", &format!("project_id={project}&cols=100&rows=30"), &root).await;

    let mut aliased = Terminal::open(&server, "local", "cwd=/nowhere/at/all").await;
    let ready = aliased.next("").await.unwrap();
    assert_eq!((&ready["node_id"], &ready["cwd"]), (&json!("hub"), &json!(dirs::home_dir())));

    for (node, query) in [("nope", String::new()), ("hub", "project_id=nope".into())] {
        let error = Terminal::open(&server, node, &query).await.next("").await.unwrap();
        assert_eq!(error["type"], "error", "{error}");
    }
    std::fs::remove_dir(&root).unwrap();
    let query = format!("project_id={project}");
    let error = Terminal::open(&server, "hub", &query).await.next("").await.unwrap();
    assert_eq!(error["type"], "error", "{error}");

    let url = format!("ws://{}/ws/nodes/hub/terminal?token=wrong", server.address);
    assert!(tokio_tungstenite::connect_async(url).await.is_err());
}

#[cfg(unix)]
fn runs(pid: &str) -> bool {
    std::process::Command::new("ps").args(["-p", pid]).output().unwrap().status.success()
}

/// Leaves a terminal while its shell runs a program, and waits for the shell to end.
#[cfg(unix)]
async fn leave_terminal(server: &Server, node: &str, politely: bool) {
    let mut terminal = Terminal::open(server, node, "").await;
    assert_eq!(terminal.next("").await.unwrap()["type"], "ready");
    terminal.enter("echo pid:$$:; sleep 1000").await;
    terminal.shows("pid:").await;
    let pid = loop {
        let mut pids = terminal.printed.split("pid:").filter_map(|rest| rest.split_once(':'));
        let pid = pids.find(|(pid, _)| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()));
        if let Some((pid, _)) = pid {
            break pid.to_owned();
        }
        terminal.printed.clear();
        terminal.shows("pid:").await;
    };
    assert!(runs(&pid));
    if politely {
        terminal.ws.close(None).await.unwrap();
    }
    drop(terminal);
    for _ in 0..100 {
        if !runs(&pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the shell {pid} is still there");
}

#[cfg(unix)]
#[tokio::test]
async fn shells_end_with_their_terminal() {
    let (a, _b) = paired().await;
    for node in ["hub", "myserver"] {
        leave_terminal(&a, node, true).await;
        leave_terminal(&a, node, false).await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn terminals_of_other_servers_are_proxied() {
    // Here it is called `other`, while it calls itself `myserver`.
    let a = Server::start().await;
    let b = Server::start_as("MyServer", true, &[Provider::CodexCli]).await;
    let node = json!({
        "id": "other", "name": "Other", "os": Os::current(), "address": b.address, "api_token": TOKEN,
    });
    assert_eq!(a.post("/nodes", node).await.0, StatusCode::CREATED);
    let root = b.dir.path().canonicalize().unwrap().join("my dir & 한글");
    let project = a.folder(&root, "other").await;
    use_terminal(&a, "other", &format!("project_id={project}&cols=100&rows=30"), &root).await;

    let query = format!("project_id={project}");
    let error = Terminal::open(&a, "hub", &query).await.next("").await.unwrap();
    assert_eq!(error["type"], "error", "{error}");

    for change in [json!({"api_token": "wrong"}), json!({"address": "127.0.0.1:1"})] {
        a.call(Method::PATCH, "/nodes/other", change).await;
        let error = Terminal::open(&a, "other", "").await.next("").await.unwrap();
        assert_eq!(error["type"], "error", "{error}");
        assert!(!error.to_string().contains("token="), "{error}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn worktrees_have_terminals_of_their_own() {
    let server = Server::start().await;
    let root = server.dir.path().canonicalize().unwrap().join("repo");
    let checkpoints = server.repository(&root, "hub").await;
    let project = checkpoints.strip_suffix("/checkpoints").unwrap();
    let made = server.worktree(project, "feat").await;
    let query = format!(
        "project_id={}&worktree_id={}",
        project.strip_prefix("/projects/").unwrap(),
        made["id"].as_str().unwrap()
    );
    let ready = Terminal::open(&server, "hub", &query).await.next("").await.unwrap();
    assert_eq!((&ready["type"], &ready["cwd"]), (&json!("ready"), &made["path"]));
}

#[tokio::test]
async fn busy_sessions_are_told_apart() {
    let server = Server::start().await;
    let project = server.project().await;
    let mut ws = server.events().await;
    let id = server.session(json!({"ai_profile_id": "claude", "project_id": project["id"]})).await;
    let idle = server.session(json!({"ai_profile_id": "claude"})).await;
    let path = format!("/sessions/{id}");
    let is_turn = |e: &ClientEvent| matches!(e, ClientEvent::TurnState { .. });

    let (said, ()) = tokio::join!(server.say(&id, "slow"), async {
        let running = wait_for(&mut ws, is_turn).await;
        let ClientEvent::TurnState { session_id, project_id, status, started_at, .. } = running
        else {
            panic!()
        };
        assert_eq!((session_id.as_str(), status.as_str()), (id.as_str(), "running"));
        assert_eq!(project_id.as_deref(), project["id"].as_str());
        let (status, session) = server.get(&path).await;
        assert_eq!(status, StatusCode::OK, "{session}");
        assert_eq!((&session["busy"], &session["busy_since"]), (&json!(true), &json!(started_at)));
        chrono::DateTime::parse_from_rfc3339(&started_at.unwrap()).unwrap();
        let (_, sessions) = server.get("/sessions").await;
        for session in sessions.as_array().unwrap() {
            assert_eq!(session["busy"], json!(session["id"] != json!(idle)), "{session}");
        }
        // The session is free once the end is announced.
        assert_eq!(turn_state(wait_for(&mut ws, is_turn).await), ("done".into(), None));
        let (_, session) = server.get(&path).await;
        assert_eq!((&session["busy"], session.get("busy_since")), (&json!(false), None));
    });
    assert_eq!(said.0, StatusCode::OK, "{}", said.1);

    server.say(&id, "fail").await;
    assert_eq!(turn_state(wait_for(&mut ws, is_turn).await).0, "running");
    let failed = ("error".to_owned(), Some("backend exploded".to_owned()));
    assert_eq!(turn_state(wait_for(&mut ws, is_turn).await), failed);

    let prompt = format!("forever {}", server.dir.path().join("dropped").display());
    tokio::join!(server.say(&id, &prompt), async {
        wait_for(&mut ws, |e| matches!(e, ClientEvent::MessageDelta { .. })).await;
        server.post(&format!("{path}/cancel"), Value::Null).await;
    });
    let canceled = ("error".to_owned(), Some("사용자가 응답을 중단했습니다.".to_owned()));
    assert_eq!(turn_state(wait_for(&mut ws, is_turn).await), canceled);

    // Sessions are busy with commands, too.
    assert_eq!(server.say(&id, "/compact").await.0, StatusCode::OK);
    assert_eq!(turn_state(wait_for(&mut ws, is_turn).await).0, "running");
    assert_eq!(turn_state(wait_for(&mut ws, is_turn).await), ("done".into(), None));
    assert_eq!(server.get("/sessions/nope").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn outdated_servers_are_found() {
    use axum::{routing::get, Json, Router};
    let (a, _b) = paired().await;
    let (status, own) = a.get("/update/status").await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert_eq!((&own["node_id"], &own["online"]), (&json!("hub"), &json!(true)));
    assert_eq!((&own["busy_turns"], &own["running_workers"]), (&json!(0), &json!(0)));
    assert_eq!(own["arch"], std::env::consts::ARCH);
    chrono::DateTime::parse_from_rfc3339(own["built_at"].as_str().unwrap()).unwrap();

    let serve = async |app: Router| {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
        address
    };
    let mut old = own.clone();
    old["node_id"] = json!("main");
    old["git_sha"] = json!("0000000");
    old["built_at"] = json!("2020-01-01T00:00:00Z");
    let old = serve(Router::new().route("/api/v1/update/status", get(async || Json(old)))).await;
    let ancient = serve(Router::new()).await;
    let hanging = Router::new()
        .route("/api/v1/update/status", get(async || std::future::pending::<()>().await));
    let hanging = serve(hanging).await;
    for (id, address) in [("old", old), ("ancient", ancient), ("hanging", hanging)] {
        let node =
            json!({"id": id, "name": id, "os": "linux", "address": address, "api_token": TOKEN});
        assert_eq!(a.post("/nodes", node).await.0, StatusCode::CREATED);
    }

    let asked = std::time::Instant::now();
    let (status, cluster) = a.get("/update/cluster").await;
    assert!(asked.elapsed() < Duration::from_secs(5));
    assert_eq!(status, StatusCode::OK, "{cluster}");
    assert_eq!(cluster["hub_sha"], own["git_sha"]);
    let nodes = cluster["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 5);
    for (id, online, outdated) in [
        ("hub", true, false),
        ("myserver", true, false),
        ("old", true, true),
        ("ancient", true, true),
        ("hanging", false, false),
    ] {
        let node = nodes.iter().find(|n| n["node_id"] == id).unwrap();
        assert_eq!(node["online"], online, "{node}");
        // A build outside of git cannot tell.
        let outdated = outdated && own["git_sha"] != "unknown";
        assert_eq!(node["update_available"], outdated, "{node}");
        assert_eq!(node["latest_sha"], if outdated { own["git_sha"].clone() } else { json!(null) });
    }
}

#[cfg(unix)]
#[tokio::test]
async fn updates_wait_for_the_ais() {
    let (a, b) = paired().await;
    let log = b.dir.path().join("data/updates");
    let update =
        async |force: bool| a.post("/nodes/myserver/update", json!({"force": force})).await;
    let mut ws = events_after_snapshot(&b, 1).await;
    let id = b.session(json!({"ai_profile_id": "codex"})).await;
    let prompt = format!("forever {}", b.dir.path().join("dropped").display());
    let is_update = |e: &ClientEvent| matches!(e, ClientEvent::UpdateStatus(_));
    tokio::join!(b.say(&id, &prompt), async {
        wait_for(&mut ws, |e| matches!(e, ClientEvent::MessageDelta { .. })).await;
        assert_eq!(b.get("/update/status").await.1["busy_turns"], 1);
        for (server, path) in [(&a, "/nodes/myserver/update"), (&b, "/nodes/myserver/update")] {
            let (status, refused) = server.post(path, json!({})).await;
            assert_eq!(status, StatusCode::CONFLICT, "{refused}");
            assert_eq!(refused["error"], "현재 진행 중인 AI 작업이 있어 업데이트를 중단했습니다. 작업이 끝난 뒤 다시 시도하거나 강제 업데이트를 선택하세요.");
        }
        assert!(!log.exists());

        let (status, started) = update(true).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{started}");
        assert_eq!((&started["accepted"], &started["node_id"]), (&json!(true), &json!("myserver")));
        let (status, refused) = update(true).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(refused["error"], "이미 업데이트가 진행 중입니다.");
        b.post(&format!("/sessions/{id}/cancel"), Value::Null).await;
    });

    let ClientEvent::UpdateStatus(status) = wait_for(&mut ws, is_update).await else { panic!() };
    assert!(status.updating);
    let ClientEvent::UpdateStatus(status) = wait_for(&mut ws, is_update).await else { panic!() };
    assert!(!status.updating);
    // The command of the tests ends with an error.
    assert!(status.last_message.unwrap().contains("실패"));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "updated\n");
    assert_eq!(update(false).await.0, StatusCode::ACCEPTED);
    assert_eq!(a.post("/nodes/nope/update", json!({})).await.0, StatusCode::NOT_FOUND);
}

/// The contents of a session's messages, oldest first.
async fn contents(server: &Server, session: &str) -> Vec<String> {
    let (status, messages) = server.get(&format!("/sessions/{session}/messages")).await;
    assert_eq!(status, StatusCode::OK, "{messages}");
    let messages = messages.as_array().unwrap().iter();
    messages.map(|m| m["content"].as_str().unwrap().to_owned()).collect()
}

#[tokio::test]
async fn notices_are_added_to_chats() {
    let server = Server::start().await;
    let project = server.project().await;
    let id = server.session(json!({"ai_profile_id": "claude", "project_id": project["id"]})).await;
    server.say(&id, "session").await;
    let (_, resumed) = server.say(&id, "session").await;
    assert_eq!(resumed["assistant_message"]["content"], "after session");

    let mut ws = server.events().await;
    let path = format!("/sessions/{id}/notify");
    let (status, saved) = server.post(&path, json!({"content": "build passed"})).await;
    assert_eq!((status, &saved["role"]), (StatusCode::OK, &json!("assistant")), "{saved}");
    let ClientEvent::MessageDone(message) = next_event(&mut ws).await else { panic!() };
    assert_eq!((message.session_id.as_str(), message.content.as_str()), (&*id, "build passed"));
    let ClientEvent::TurnState { session_id, project_id, status, started_at, error, .. } =
        next_event(&mut ws).await
    else {
        panic!()
    };
    assert_eq!((session_id.as_str(), status.as_str()), (id.as_str(), "done"));
    assert_eq!(project_id.as_deref(), project["id"].as_str());
    assert_eq!((started_at, error), (None, None));
    assert_eq!(contents(&server, &id).await.last().unwrap(), "build passed");
    // The CLI's own session lacks the notice, so it is not resumed.
    let (_, fresh) = server.say(&id, "session").await;
    assert_eq!(fresh["assistant_message"]["content"], "new");

    let empty = server.post(&path, json!({"content": " "})).await;
    assert_eq!(empty.0, StatusCode::BAD_REQUEST);
    let unknown = server.post("/sessions/nope/notify", json!({"content": "x"})).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn notices_reach_the_mirrored_chat() {
    let (a, b) = paired().await;
    // The spoke needs an address at which this test's hub really listens.
    let code = a.code().await;
    let (status, node) = b.post("/nodes/pair", json!({"pairing_code": code})).await;
    assert_eq!(status, StatusCode::CREATED, "{node}");
    let body = json!({"ai_profile_id": "myserver:codex", "node_id": "myserver"});
    let id = a.session(body).await;
    assert_eq!(a.say(&id, "hi").await.0, StatusCode::OK);
    let remote = b.get("/sessions").await.1[0]["id"].as_str().unwrap().to_owned();
    assert_ne!(remote, id);

    // From the spoke to the hub, and by the spoke's id on the hub.
    for (server, content) in [(&b, "from the spoke"), (&a, "from the hub")] {
        let path = format!("/sessions/{remote}/notify");
        let (status, saved) = server.post(&path, json!({"content": content})).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        for (server, session) in [(&a, &id), (&b, &remote)] {
            let all = contents(server, session).await;
            assert_eq!(all.iter().filter(|c| *c == content).count(), 1, "{all:?}");
        }
    }
}

#[tokio::test]
async fn workers_tell_idle_chats_how_they_ended() {
    let server = Server::start().await;
    let idle = server.session(json!({"ai_profile_id": "claude"})).await;
    for (prompt, notice) in [
        ("hi", "워커 작업 완료: hi\n\necho:hi #1"),
        ("fail", "워커 작업 실패: fail\n\nbackend exploded"),
    ] {
        server.spawn_worker(json!({"prompt": prompt, "notify_session_id": idle})).await;
        let told = async {
            while !contents(&server, &idle).await.iter().any(|c| c == notice) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), told).await.expect(notice);
    }

    let busy = server.session(json!({"ai_profile_id": "claude"})).await;
    let mut ws = server.events().await;
    let prompt = format!("forever {}", server.dir.path().join("dropped").display());
    tokio::join!(server.say(&busy, &prompt), async {
        wait_for(&mut ws, |e| matches!(e, ClientEvent::MessageDelta { .. })).await;
        server.spawn_worker(json!({"prompt": "hi", "notify_session_id": busy})).await;
        wait_for(&mut ws, |e| matches!(e, ClientEvent::WorkerUpdated(w) if w.status == "done"))
            .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        server.post(&format!("/sessions/{busy}/cancel"), Value::Null).await;
    });
    assert_eq!(contents(&server, &busy).await, [prompt.as_str()]);
}

// ---- the Live Box ----

const LIVE_FILES: &str = "/voice/live/files";

impl Server {
    async fn put_in_box(&self, name: &str, mime_type: &str, bytes: &[u8]) -> (StatusCode, Value) {
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        let body = json!({"name": name, "mime_type": mime_type, "data_base64": data});
        self.post(LIVE_FILES, body).await
    }

    fn write_note(&self, name: &str, text: &str) -> String {
        let dir = self.dir.path().join("data/voice_notes");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
        format!("{LIVE_FILES}/note:{name}")
    }

    /// What was sent to the AI in a chat, once it is there.
    async fn asked_in(&self, session: &Value) -> Value {
        let path = format!("/sessions/{}/messages", session.as_str().unwrap());
        for _ in 0..500 {
            let (_, messages) = self.get(&path).await;
            // With the answer, so that the chat is free again.
            if messages.as_array().is_some_and(|m| m.len() > 1) {
                return messages[0].clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("nothing was sent");
    }
}

#[tokio::test]
async fn live_files_are_stored_edited_and_deleted() {
    let server = Server::start().await;
    assert_eq!(server.get(LIVE_FILES).await, (StatusCode::OK, json!([])));
    let note = server
        .write_note("20261231-090000-abcdef12.md", "# 메모\n\n- 대상 프로젝트: app\n\n본문\n");
    tokio::time::sleep(Duration::from_millis(20)).await;
    let (status, file) = server.put_in_box("../../내 문서.md", "", "# 제목\n내용".as_bytes()).await;
    assert_eq!(status, StatusCode::CREATED, "{file}");
    assert_eq!((&file["name"], &file["kind"]), (&json!("내_문서.md"), &json!("note")));
    assert_eq!((&file["source"], &file["title"]), (&json!("user"), &json!("제목")));
    assert_eq!((&file["preview"], &file["size_bytes"]), (&json!("내용"), &json!(15)));
    let id = file["id"].as_str().unwrap();
    let path = format!("{LIVE_FILES}/{id}");

    let (_, listed) = server.get(LIVE_FILES).await;
    assert_eq!(listed.as_array().unwrap().len(), 2);
    assert_eq!(listed[0], file);
    assert_eq!((&listed[1]["title"], &listed[1]["project"]), (&json!("메모"), &json!("app")));

    // An edited file is the newest one.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let edit = json!({"content": "# 새 메모\n\n고침\n"});
    let (status, edited) = server.call(Method::PUT, &note, edit).await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(edited["text"], "# 새 메모\n\n고침\n");
    assert_eq!(
        (&edited["item"]["title"], &edited["item"]["preview"]),
        (&json!("새 메모"), &json!("고침"))
    );
    assert_eq!(server.get(&note).await.1, edited);
    assert_eq!(server.get(LIVE_FILES).await.1[0]["name"], "20261231-090000-abcdef12.md");
    let too_long = json!({"content": "x".repeat(512 * 1024 + 1)});
    let refused = server.call(Method::PUT, &path, too_long).await;
    assert_eq!(refused.0, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(server.get(&path).await.1["text"], "# 제목\n내용");

    let (_, image) = server.put_in_box("a.png", "image/png", b"\x89PNG").await;
    assert_eq!(image["kind"], "file");
    let image = format!("{LIVE_FILES}/{}", image["id"].as_str().unwrap());
    assert_eq!(server.get(&image).await.1["text"], Value::Null);
    let refused = server.call(Method::PUT, &image, json!({"content": "x"})).await;
    assert_eq!(refused.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    for path in [&note, &path, &image] {
        assert_eq!(server.call(Method::DELETE, path, Value::Null).await.0, StatusCode::NO_CONTENT);
        assert_eq!(server.get(path).await.0, StatusCode::NOT_FOUND);
        assert_eq!(server.call(Method::DELETE, path, Value::Null).await.0, StatusCode::NOT_FOUND);
    }
    for dir in ["voice_notes", "voice_files"] {
        let dir = server.dir.path().join("data").join(dir);
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn live_files_have_limits() {
    let server = Server::start().await;
    const LIMIT: usize = 100 * 1024 * 1024;
    assert_eq!(server.put_in_box("a", "", &vec![0; LIMIT]).await.0, StatusCode::CREATED);
    let too_large = server.put_in_box("a", "", &vec![0; LIMIT + 1]).await;
    assert_eq!(too_large.0, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(server.put_in_box("a", "", b"").await.0, StatusCode::BAD_REQUEST);
    let body = json!({"name": "a", "mime_type": "", "data_base64": "?"});
    assert_eq!(server.post(LIVE_FILES, body).await.0, StatusCode::BAD_REQUEST);

    server.write_note("a.md", "x");
    std::fs::write(server.dir.path().join("data/secret.md"), "x").unwrap();
    for bad in
        ["note:..%2Fsecret.md", "note:%2Fetc%2Fpasswd", "note:..%5Csecret.md", "note:a%00.md"]
    {
        for (method, end) in [(Method::GET, ""), (Method::DELETE, ""), (Method::GET, "/download")] {
            let (status, _) =
                server.call(method, &format!("{LIVE_FILES}/{bad}{end}"), Value::Null).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}{end}");
        }
    }
    for bad in ["..%2Fsecret", "*", "x"] {
        let (status, _) = server.get(&format!("{LIVE_FILES}/{bad}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{bad}");
    }
    assert!(server.dir.path().join("data/secret.md").exists());

    for n in 0..210 {
        server.write_note(&format!("{n}.md"), "x");
    }
    assert_eq!(server.get(LIVE_FILES).await.1.as_array().unwrap().len(), 200);
}

#[tokio::test]
async fn live_files_are_downloaded_with_a_token_in_the_url() {
    let server = Server::start().await;
    let (_, file) = server.put_in_box("page.html", "text/html", b"<p>hi</p>").await;
    let path = format!("{LIVE_FILES}/{}", file["id"].as_str().unwrap());
    let url = |path: &str| format!("http://{}/api/v1{path}", server.address);
    let get = |url: String| server.client.get(url).send();

    let shown = get(url(&format!("{path}/download?token={TOKEN}"))).await.unwrap();
    assert_eq!(shown.status(), StatusCode::OK);
    assert_eq!(shown.headers()["content-type"], "text/html; charset=utf-8");
    assert_eq!(shown.headers()["x-content-type-options"], "nosniff");
    assert_eq!(shown.headers()["content-security-policy"], "sandbox");
    assert_eq!(shown.headers()["content-disposition"], "inline; filename=\"page.html\"");
    assert_eq!(shown.bytes().await.unwrap().as_ref(), b"<p>hi</p>");
    let saved = get(url(&format!("{path}/download?download=1&token={TOKEN}"))).await.unwrap();
    assert_eq!(saved.headers()["content-disposition"], "attachment; filename=\"page.html\"");

    server.write_note("a.md", "x");
    let note = get(url(&format!("{LIVE_FILES}/note%3Aa.md/download?token={TOKEN}"))).await.unwrap();
    assert_eq!(note.status(), StatusCode::OK);

    for refused in [
        format!("{path}/download"),
        format!("{path}/download?token=wrong"),
        format!("{path}?token={TOKEN}"),
        format!("{LIVE_FILES}?token={TOKEN}"),
    ] {
        assert_eq!(
            get(url(&refused)).await.unwrap().status(),
            StatusCode::UNAUTHORIZED,
            "{refused}"
        );
    }
}

#[tokio::test]
async fn live_files_are_dispatched_to_a_chat() {
    let server = Server::start().await;
    let project = server.project().await;
    let note = server.write_note("a.md", "# 메모\n\n버튼을 고쳐\n");
    let body = json!({"project_id": project["id"], "instruction": "테스트도 돌려"});
    let (status, sent) = server.post(&format!("{note}/dispatch"), body).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!((&sent["mode"], &sent["worker_id"]), (&json!("chat"), &Value::Null));
    assert!(sent["message"].as_str().unwrap().contains("app 프로젝트"), "{sent}");
    let asked = server.asked_in(&sent["session_id"]).await;
    let text = asked["content"].as_str().unwrap();
    for part in ["테스트도 돌려", "voice_notes/a.md", "버튼을 고쳐"] {
        assert!(text.contains(part), "{text}");
    }
    let (_, sessions) = server.get("/sessions").await;
    assert_eq!(sessions[0]["project_id"], project["id"]);

    // Without a target it goes to this server's own AI, as an attachment.
    let (_, image) = server.put_in_box("a.png", "image/png", b"\x89PNG").await;
    let image = format!("{LIVE_FILES}/{}/dispatch", image["id"].as_str().unwrap());
    let (status, sent) = server.post(&image, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let asked = server.asked_in(&sent["session_id"]).await;
    assert_eq!(asked["attachments"][0]["name"], "a.png", "{asked}");

    for (body, status) in [
        (json!({"mode": "pigeon"}), StatusCode::BAD_REQUEST),
        (json!({"project_id": "nowhere"}), StatusCode::NOT_FOUND),
        (json!({"node_id": "nowhere"}), StatusCode::NOT_FOUND),
    ] {
        assert_eq!(server.post(&image, body.clone()).await.0, status, "{body}");
    }
    let gone = format!("{LIVE_FILES}/note:gone.md/dispatch");
    assert_eq!(server.post(&gone, json!({})).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_dispatch_does_not_wait_for_the_answer_but_tells_of_a_busy_chat() {
    let server = Server::start().await;
    let note = server.write_note("a.md", "hi");
    let path = format!("{note}/dispatch");
    let (_, sent) = server.post(&path, json!({})).await;
    server.asked_in(&sent["session_id"]).await;
    // The chat may be told of its end a moment after the answer is stored.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let session = sent["session_id"].as_str().unwrap().to_owned();
    let messages = format!("/sessions/{session}/messages");
    let dropped = server.dir.path().join("dropped");
    let forever = json!({"content": format!("forever {}", dropped.display())});
    let request = server
        .client
        .post(format!("http://{}/api/v1{messages}", server.address))
        .bearer_auth(TOKEN)
        .json(&forever);
    tokio::spawn(request.send());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(server.post(&path, json!({})).await.0, StatusCode::CONFLICT);
    server.post(&format!("/sessions/{session}/cancel"), Value::Null).await;
}

#[tokio::test]
async fn live_files_are_dispatched_to_a_worker() {
    let server = Server::start().await;
    let project = server.project().await;
    let (_, image) = server.put_in_box("a.png", "image/png", b"\x89PNG").await;
    let path = format!("{LIVE_FILES}/{}/dispatch", image["id"].as_str().unwrap());
    let body = json!({"mode": "worker", "project_id": project["id"]});
    let (status, sent) = server.post(&path, body).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(sent["mode"], "worker");
    let (_, workers) = server.get("/workers").await;
    assert_eq!(workers[0]["id"], sent["worker_id"]);
    assert_eq!(workers[0]["project_id"], project["id"]);
    let asked = server.asked_in(&sent["session_id"]).await;
    let text = asked["content"].as_str().unwrap();
    let copy = text.lines().find_map(|line| line.strip_prefix("파일 경로: ")).unwrap();
    assert_eq!(std::fs::read(copy).unwrap(), b"\x89PNG");
}

#[tokio::test]
async fn live_files_follow_a_worker_to_another_server() {
    let (a, b) = paired().await;
    let (_, nodes) = a.get("/nodes").await;
    let other = nodes.as_array().unwrap().iter().find(|n| n["is_main_host"] == false).unwrap();
    let (_, image) = a.put_in_box("a.png", "image/png", b"\x89PNG").await;
    let path = format!("{LIVE_FILES}/{}/dispatch", image["id"].as_str().unwrap());
    let (status, sent) = a.post(&path, json!({"mode": "worker", "node_id": other["id"]})).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let asked = a.asked_in(&sent["session_id"]).await;
    let text = asked["content"].as_str().unwrap();
    let copy = text.lines().find_map(|line| line.strip_prefix("파일 경로: ")).unwrap();
    assert!(std::path::Path::new(copy).starts_with(b.attachments_dir()), "{copy}");
}
