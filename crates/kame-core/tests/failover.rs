//! A node that loses its Main Host, over real HTTP between two servers.

use async_trait::async_trait;
use futures::StreamExt;
use kame_ai::{AiProvider, ProviderFactory, ProviderSettings};
use kame_core::{AppState, Core};
use kame_node::{computer_use, Machine};
use kame_protocol::*;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::mpsc, task::JoinHandle};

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
        let text = format!("echo:{}", req.messages.last().unwrap().content);
        tx.send(StreamEvent::Delta { text }).await?;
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

struct Instance {
    core: AppState,
    token: String,
    address: String,
    task: JoinHandle<()>,
    _dir: tempfile::TempDir,
}

fn run(listener: TcpListener, core: AppState) -> JoinHandle<()> {
    tokio::spawn(async move { kame_core::serve(listener, core).await.unwrap() })
}

impl Instance {
    async fn start(id: &str, name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let token = format!("token-of-{name}");
        let machine = Machine { id: id.into(), name: name.into(), os: Os::Linux, has_gui: false };
        let desktop = computer_use::platform_driver();
        let core = Core::open_on(dir.path(), token.clone(), Box::new(Factory), &machine, desktop)
            .await
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        Self { task: run(listener, core.clone()), core, token, address, _dir: dir }
    }

    async fn stop(&mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }

    async fn restart(&mut self) {
        let listener = TcpListener::bind(&self.address).await.unwrap();
        self.task = run(listener, self.core.clone());
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let url = format!("http://{}/api/v1{path}", self.address);
        let request = reqwest::Client::new().request(method, url).bearer_auth(&self.token);
        let response = request.json(&body).send().await.unwrap();
        (response.status(), response.json().await.unwrap_or(Value::Null))
    }

    async fn status(&self) -> FailoverStatus {
        let (status, body) = self.call(Method::GET, "/failover/status", Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_value(body).unwrap()
    }

    async fn wait_for(&self, state: &str) -> FailoverStatus {
        for _ in 0..100 {
            let status = self.status().await;
            if status.state == state {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("never became {state}: {:?}", self.status().await);
    }

    async fn configure(&self, body: Value) -> Value {
        let (status, body) = self.call(Method::PUT, "/failover/config", body).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn follow(&self, main: &Instance, interval: u64) {
        let config = self
            .configure(json!({
                "main_host_url": format!("http://{}", main.address),
                "main_host_token": main.token,
                "heartbeat_interval_secs": interval,
                "heartbeat_timeout_secs": 1,
            }))
            .await;
        assert_eq!(config["has_main_host_token"], true);
        assert!(!config.to_string().contains(&main.token), "{config}");
    }

    async fn resync_now(&self) -> (StatusCode, Value) {
        self.call(Method::POST, "/failover/resync-now", Value::Null).await
    }

    async fn mode(&self) -> NodeMode {
        self.core.store.node(&self.core.local_node_id).await.unwrap().mode
    }

    async fn new_session(&self) -> String {
        let new = CreateSession { ai_profile_id: "claude".into(), ..Default::default() };
        self.core.store.create_session(new).await.unwrap().id
    }

    async fn say(&self, session: &str, content: &str) {
        let path = format!("/sessions/{session}/messages");
        let (status, body) = self.call(Method::POST, &path, json!({"content": content})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}

/// Waits until clients are told about the mode.
async fn announced(instance: &Instance, mode: NodeMode) -> impl std::future::Future<Output = ()> {
    let url = format!("ws://{}/ws/client?token={}", instance.address, instance.token);
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    ws.next().await.unwrap().unwrap(); // the snapshot
    async move {
        let find = async {
            while let Some(Ok(frame)) = ws.next().await {
                let event = serde_json::from_str(frame.to_text().unwrap()).unwrap();
                if matches!(event, ClientEvent::NodeStatus(n) if n.id == "b" && n.mode == mode) {
                    return;
                }
            }
            panic!("the connection was closed");
        };
        tokio::time::timeout(Duration::from_secs(10), find).await.expect("event in time");
    }
}

#[tokio::test]
async fn node_works_alone_and_catches_up_with_its_main_host() {
    let mut a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    let status = b.status().await;
    assert_eq!((status.state.as_str(), status.unsynced_messages), ("hub", 0));
    assert_eq!(b.resync_now().await.0, StatusCode::BAD_REQUEST);

    b.follow(&a, 1).await;
    assert_eq!((b.wait_for("connected").await.state, b.mode().await), {
        ("connected".into(), NodeMode::Connected)
    });
    for _ in 0..50 {
        if b.status().await.last_contact_at.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(b.status().await.last_contact_at.is_some());

    // 1. The Main Host goes away.
    let told = announced(&b, NodeMode::Standalone).await;
    a.stop().await;
    b.wait_for("standalone").await;
    told.await;
    assert_eq!(b.mode().await, NodeMode::Standalone);

    // 2. Chats go on here, and wait to be synced. More than one batch of them.
    let session = b.new_session().await;
    b.say(&session, "alone").await;
    for n in 0..120 {
        let id = format!("bulk-{n}");
        b.core.store.add_message(&id, &session, Role::User, &id).await.unwrap();
    }
    assert_eq!(b.resync_now().await.0, StatusCode::BAD_GATEWAY);
    let status = b.status().await;
    assert_eq!((status.state.as_str(), status.unsynced_messages), ("standalone", 122));

    // 3. Slowed down, so that it is `resync-now` that does the work.
    b.configure(json!({"heartbeat_interval_secs": 3600})).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let told = announced(&b, NodeMode::Connected).await;
    a.restart().await;
    assert_eq!(b.resync_now().await, (StatusCode::OK, json!({"accepted": 122})));
    told.await;
    let status = b.status().await;
    assert_eq!((status.state.as_str(), status.unsynced_messages), ("connected", 0));

    // The conversation is complete and in order, and belongs to B.
    let original = b.core.store.messages(&session, 500).await.unwrap();
    assert_eq!(a.core.store.messages(&session, 500).await.unwrap(), original);
    assert_eq!(original[1].content, "echo:alone");
    let copy = a.core.store.session(&session).await.unwrap();
    assert_eq!((copy.node_id.as_str(), copy.ai_profile_id.as_str()), ("b", "b:claude"));
    assert_eq!(a.status().await.unsynced_messages, 0);

    // Sent again, nothing is new; a later message is added to the same session.
    assert_eq!(b.resync_now().await.1["accepted"], 0);
    let message = ResyncMessage { message: original[0].clone(), session: None };
    let batch = ResyncBatch {
        source_node_id: "b".into(),
        source_node: None,
        messages: vec![message.clone(), message],
        projects: vec![],
    };
    let again = a.call(Method::POST, "/failover/resync", json!(batch)).await;
    assert_eq!(again, (StatusCode::OK, json!({"accepted": 0})));
    b.core.store.add_message("later", &session, Role::User, "later").await.unwrap();
    assert_eq!(b.resync_now().await.1["accepted"], 1);
    assert_eq!(a.core.store.messages(&session, 500).await.unwrap().len(), 123);

    // Without a Main Host it is a hub again.
    b.configure(json!({"main_host_url": ""})).await;
    assert_eq!((b.status().await.state.as_str(), b.mode().await), ("hub", NodeMode::Hub));
}

#[tokio::test]
async fn heartbeat_recovers_by_itself() {
    let mut a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    a.stop().await;
    b.follow(&a, 1).await;
    b.wait_for("standalone").await;
    let session = b.new_session().await;
    b.say(&session, "hi").await;
    a.restart().await;
    b.wait_for("connected").await;
    assert_eq!(b.status().await.unsynced_messages, 0);
    assert_eq!(a.core.store.messages(&session, 10).await.unwrap().len(), 2);
}

#[tokio::test]
async fn projects_added_while_alone_reach_the_main_host_with_their_chats() {
    let mut a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap().to_owned();
    let before =
        CreateProject { name: "early".into(), root_path: root.clone(), ..Default::default() };
    b.core.store.create_project(before, "b").await.unwrap();
    b.follow(&a, 1).await;
    b.wait_for("connected").await;
    let on_b = |a: &Instance| {
        let core = a.core.clone();
        async move {
            let all = core.store.projects().await.unwrap();
            all.into_iter().filter(|p| p.node_id == "b").map(|p| p.name).collect::<Vec<_>>()
        }
    };
    eventually("the early project", async || on_b(&a).await == ["early"]).await;

    a.stop().await;
    b.wait_for("standalone").await;
    let inner = dir.path().join("late");
    std::fs::create_dir(&inner).unwrap();
    let late = CreateProject {
        name: "late".into(),
        root_path: inner.to_str().unwrap().into(),
        ..Default::default()
    };
    let project = b.core.store.create_project(late, "b").await.unwrap();
    let new = CreateSession {
        ai_profile_id: "claude".into(),
        project_id: Some(project.id),
        ..Default::default()
    };
    let session = b.core.store.create_session(new).await.unwrap().id;
    b.say(&session, "hi").await;
    a.restart().await;
    b.wait_for("connected").await;

    assert_eq!(on_b(&a).await, ["early", "late"]);
    let there = a.core.store.projects().await.unwrap();
    let late = there.iter().find(|p| p.name == "late").unwrap();
    let copy = a.core.store.session(&session).await.unwrap();
    assert_eq!(copy.project_id.as_deref(), Some(late.id.as_str()));
}

#[tokio::test]
async fn sessions_started_by_another_server_are_not_sent_back() {
    let a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    let new = CreateSession {
        ai_profile_id: "claude".into(),
        source: Some("remote".into()),
        ..Default::default()
    };
    let session = b.core.store.create_session(new).await.unwrap().id;
    b.say(&session, "hi").await;
    b.follow(&a, 1).await;
    assert_eq!(b.resync_now().await.1["accepted"], 0);
    assert_eq!(b.status().await.unsynced_messages, 0);
}

async fn profile_ids(instance: &Instance) -> Vec<String> {
    instance.core.store.profiles().await.unwrap().into_iter().map(|p| p.id).collect()
}

#[tokio::test]
async fn chats_with_ais_of_other_servers_do_not_duplicate_them() {
    let a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    let peer = Instance::start("peer", "Peer").await;
    a.pair(&b).await;
    a.pair(&peer).await;
    all_know_each_other(&[&a, &b, &peer]).await;
    eventually("A is followed", async || b.follows().await.is_some()).await;
    let before = profile_ids(&a).await;

    // Not sent, as the AI's own server has the chat.
    let new = CreateSession { ai_profile_id: "peer:claude".into(), ..Default::default() };
    let session = b.core.store.create_session(new).await.unwrap().id;
    b.say(&session, "hi").await;
    assert_eq!(b.status().await.unsynced_messages, 0);
    assert_eq!(b.resync_now().await, (StatusCode::OK, json!({"accepted": 0})));
    assert!(a.core.store.session(&session).await.is_err());

    // Earlier versions do send them.
    let message = b.core.store.messages(&session, 10).await.unwrap().remove(0);
    let profile = b.core.store.profile("peer:claude").await.unwrap();
    for (n, (sent, expected)) in [
        ("peer:claude", Some(("peer:claude", "peer"))),
        ("b:peer:claude", Some(("peer:claude", "peer"))),
        ("a:claude", Some(("claude", "a"))),
        ("a:gone", None),
        ("stranger:claude", None),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("sent-{n}");
        let batch = ResyncBatch {
            source_node_id: "b".into(),
            source_node: None,
            messages: vec![ResyncMessage {
                message: Message { id: id.clone(), session_id: id.clone(), ..message.clone() },
                session: Some(ResyncSession {
                    ai_profile: AiProfile { id: sent.into(), ..profile.clone() },
                    model: None,
                    source: "ui".into(),
                    project_root: None,
                    created_at: message.created_at.clone(),
                }),
            }],
            projects: vec![],
        };
        let reply = a.call(Method::POST, "/failover/resync", json!(batch)).await;
        let accepted = usize::from(expected.is_some());
        assert_eq!(reply, (StatusCode::OK, json!({"accepted": accepted})), "{sent}");
        let copy = a.core.store.session(&id).await.ok();
        let copy = copy.as_ref().map(|s| (s.ai_profile_id.as_str(), s.node_id.as_str()));
        assert_eq!(copy, expected, "{sent}");
    }
    assert_eq!(profile_ids(&a).await, before);
}

#[tokio::test]
async fn duplicates_made_by_earlier_versions_are_merged_on_startup() {
    let a = Instance::start("a", "A").await;
    let (b, peer) = (Instance::start("b", "B").await, Instance::start("peer", "Peer").await);
    a.pair(&b).await;
    a.pair(&peer).await;
    all_know_each_other(&[&a, &b, &peer]).await;

    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(a._dir.path().join("kame.db"));
    let db = sqlx::SqlitePool::connect_with(options).await.unwrap();
    let bogus = ["b:a:claude", "b:peer:claude", "b:peer:lost", "b:stranger:unused", "b:stranger:x"];
    for id in bogus {
        sqlx::query(
            "INSERT INTO ai_profiles (id, name, color, backend_type, provider, model,
                default_node_id) VALUES (?, 'Claude', '#f59e0b', 'cli', 'claude-cli', '', 'b')",
        )
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    }
    let mut sessions = Vec::new();
    for id in ["b:a:claude", "b:peer:claude", "b:peer:lost", "b:stranger:x"] {
        let new = CreateSession { ai_profile_id: id.into(), ..Default::default() };
        let session = a.core.store.create_session(new).await.unwrap().id;
        a.core.store.add_message(&format!("in {id}"), &session, Role::User, "hi").await.unwrap();
        sessions.push(session);
    }
    for sql in [
        "INSERT INTO tasks (id, title, prompt, node_id, ai_profile_id, created_at)
         VALUES ('t', 't', '', 'b', 'b:peer:claude', '')",
        "INSERT INTO automations (id, name, node_id, ai_profile_id, enabled, trigger_type, prompt,
            created_at) VALUES ('t', 't', 'b', 'b:peer:claude', 0, 'webhook', '', '')",
        "INSERT INTO projects (id, node_id, name, root_path, kind, created_at,
            default_ai_profile_id) VALUES ('t', 'b', 't', '/t', 'folder', '', 'b:peer:claude')",
        "UPDATE nodes SET primary_ai_profile_id = 'b:a:claude' WHERE id = 'a'",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }

    // Twice, as nothing may be left to do or go wrong the second time.
    for _ in 0..2 {
        let machine = Machine { id: "a".into(), name: "A".into(), os: Os::Linux, has_gui: false };
        let desktop = computer_use::platform_driver();
        let core = Core::open_on(a._dir.path(), "t".into(), Box::new(Factory), &machine, desktop)
            .await
            .unwrap();
        let mut left: Vec<_> = core.store.profiles().await.unwrap();
        left.retain(|p| p.id.matches(':').count() > 1);
        // Its chat would be lost otherwise.
        assert_eq!(left.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["b:stranger:x"]);
        for (session, expected) in sessions.iter().zip([
            ("claude", "a"),
            ("peer:claude", "peer"),
            ("peer:lost", "peer"),
            ("b:stranger:x", "b"),
        ]) {
            let found = core.store.session(session).await.unwrap();
            assert_eq!((found.ai_profile_id.as_str(), found.node_id.as_str()), expected);
            assert_eq!(core.store.messages(session, 10).await.unwrap().len(), 1);
        }
        for (column, table) in [
            ("ai_profile_id", "tasks"),
            ("ai_profile_id", "automations"),
            ("default_ai_profile_id", "projects"),
        ] {
            let sql = format!("SELECT {column} FROM {table} WHERE id = 't'");
            let id: String = sqlx::query_scalar(&sql).fetch_one(&db).await.unwrap();
            assert_eq!(id, "peer:claude", "{table}");
        }
        let main = core.store.node("a").await.unwrap().primary_ai_profile_id;
        assert_eq!(main.as_deref(), Some("claude"));
    }
}

#[tokio::test]
async fn duplicates_under_an_alias_of_this_machine_are_merged_on_startup() {
    let a = Instance::start("homeserver", "Server").await;
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(a._dir.path().join("kame.db"));
    let db = sqlx::SqlitePool::connect_with(options).await.unwrap();
    let run = async |sql: &str| {
        sqlx::query(sql).execute(&db).await.unwrap();
    };
    run("INSERT INTO nodes (id, name, os, mode, is_main_host, accent_color)
         VALUES ('my-macbook', 'MacBook', 'macos', 'connected', 0, '#fff')")
    .await;
    // `myserver` is what the MacBook calls this machine.
    let alias = "my-macbook:myserver:antigravity";
    for (id, node) in [
        ("antigravity", None),
        (alias, Some("my-macbook")),
        ("my-macbook:myserver:unused", Some("my-macbook")),
        ("my-macbook:myserver:lost", Some("my-macbook")),
    ] {
        sqlx::query(
            "INSERT INTO ai_profiles (id, name, color, backend_type, provider, model,
                default_node_id) VALUES (?, 'AI', '#f59e0b', 'cli', 'agy-cli', '', ?)",
        )
        .bind(id)
        .bind(node)
        .execute(&db)
        .await
        .unwrap();
    }
    let new = |id: &str| CreateSession { ai_profile_id: id.into(), ..Default::default() };
    let session = a.core.store.create_session(new(alias)).await.unwrap().id;
    a.core.store.add_message("m", &session, Role::User, "hi").await.unwrap();
    let lost = "my-macbook:myserver:lost";
    let kept = a.core.store.create_session(new(lost)).await.unwrap().id;
    for (id, node) in [("here", "homeserver"), ("there", "my-macbook")] {
        run(&format!(
            "INSERT INTO projects (id, node_id, name, root_path, kind, created_at,
                default_ai_profile_id) VALUES ('{id}', '{node}', 'p', '/p', 'folder', '', '{alias}')"
        ))
        .await;
    }
    for sql in [
        "UPDATE sessions SET project_id = 'there', remote_session_id = 'r'".to_owned(),
        format!(
            "INSERT INTO tasks (id, title, prompt, node_id, project_id, ai_profile_id, created_at)
             VALUES ('t', 't', '', 'my-macbook', 'there', '{alias}', '')"
        ),
        format!(
            "INSERT INTO automations (id, name, node_id, ai_profile_id, enabled, trigger_type,
                prompt, created_at)
             VALUES ('t', 't', 'my-macbook', '{alias}', 0, 'webhook', '', '')"
        ),
        format!(
            "INSERT INTO permission_requests (id, session_id, node_id, ai_profile_id, tool_name,
                prompt, status, created_at)
             VALUES ('t', '{session}', 'my-macbook', '{alias}', 'Bash', '', 'pending', '')"
        ),
        format!("UPDATE nodes SET primary_ai_profile_id = '{alias}'"),
    ] {
        run(&sql).await;
    }

    for _ in 0..2 {
        let (id, name) = ("homeserver".into(), "Server".into());
        let machine = Machine { id, name, os: Os::Linux, has_gui: false };
        let desktop = computer_use::platform_driver();
        let core = Core::open_on(a._dir.path(), "t".into(), Box::new(Factory), &machine, desktop)
            .await
            .unwrap();
        let mut left: Vec<_> =
            core.store.profiles().await.unwrap().into_iter().map(|p| p.id).collect();
        left.retain(|id| id.contains(':'));
        // It has a chat, and nothing here to merge it into.
        assert_eq!(left, [lost]);
        assert_eq!(core.store.session(&kept).await.unwrap().ai_profile_id, lost);

        let found = core.store.session(&session).await.unwrap();
        assert_eq!(
            (found.ai_profile_id.as_str(), found.node_id.as_str(), found.project_id.as_deref()),
            ("antigravity", "homeserver", Some("here"))
        );
        let sql = "SELECT remote_session_id FROM sessions WHERE id = ?";
        let remote: Option<String> =
            sqlx::query_scalar(sql).bind(&session).fetch_one(&db).await.unwrap();
        assert_eq!(remote, None);
        assert_eq!(core.store.messages(&session, 10).await.unwrap().len(), 1);
        for table in ["tasks", "automations", "permission_requests"] {
            let sql = format!("SELECT ai_profile_id, node_id FROM {table} WHERE id = 't'");
            let row: (String, String) = sqlx::query_as(&sql).fetch_one(&db).await.unwrap();
            assert_eq!(row, ("antigravity".into(), "homeserver".into()), "{table}");
        }
        for (column, table) in
            [("default_ai_profile_id", "projects"), ("primary_ai_profile_id", "nodes")]
        {
            let sql = format!("SELECT DISTINCT {column} FROM {table}");
            let ids: Vec<String> = sqlx::query_scalar(&sql).fetch_all(&db).await.unwrap();
            assert_eq!(ids, ["antigravity"], "{table}");
        }
    }
}

#[tokio::test]
async fn copies_of_other_servers_are_never_synced() {
    let (a, b) = (Instance::start("a", "A").await, Instance::start("b", "B").await);
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(b._dir.path().join("kame.db"));
    let db = sqlx::SqlitePool::connect_with(options).await.unwrap();
    // Even if they claim to run there.
    for (id, node) in [("x:claude", None), ("y:claude", Some("b")), ("x:y:claude", Some("b"))] {
        sqlx::query(
            "INSERT INTO ai_profiles (id, name, color, backend_type, provider, model,
                default_node_id) VALUES (?, 'AI', '#f59e0b', 'cli', 'claude-cli', '', ?)",
        )
        .bind(id)
        .bind(node)
        .execute(&db)
        .await
        .unwrap();
    }
    a.pair(&b).await;
    all_know_each_other(&[&a, &b]).await;
    let copied = profile_ids(&a).await;
    assert!(copied.iter().any(|id| id == "b:claude"), "{copied:?}");
    assert!(copied.iter().all(|id| id.matches(':').count() <= 1), "{copied:?}");
}

#[tokio::test]
async fn machines_with_the_same_id_are_told_apart() {
    let a = Instance::start("pc", "Home").await;
    let b = Instance::start("pc", "Office").await;
    b.follow(&a, 1).await;
    for _ in 0..2 {
        let session = b.new_session().await;
        b.say(&session, "hi").await;
        assert_eq!(b.resync_now().await.0, StatusCode::OK);
        assert_eq!(a.core.store.session(&session).await.unwrap().node_id, "pc-2");
    }
}

#[tokio::test]
async fn configuration_is_validated() {
    let b = Instance::start("b", "B").await;
    for bad in [
        json!({"main_host_url": "ssh://a"}),
        json!({"main_host_token": "two words"}),
        json!({"heartbeat_interval_secs": 0}),
        json!({"heartbeat_timeout_secs": 100000}),
    ] {
        let (status, body) = b.call(Method::PUT, "/failover/config", bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    assert_eq!(b.status().await.state, "hub");

    // Not watched, so it never changes to standalone.
    let off = json!({"main_host_url": "127.0.0.1:1", "auto_standalone": false,
        "heartbeat_interval_secs": 1, "heartbeat_timeout_secs": 1});
    b.configure(off).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(b.status().await.state, "connected");
}

impl Instance {
    async fn pair(&self, other: &Instance) {
        let node = other.core.store.node(&other.core.local_node_id).await.unwrap();
        let code = format!(
            "kame://pair?host={}&name={}&os=linux&token={}",
            other.address, node.name, other.token
        );
        let body = json!({"pairing_code": code});
        let (status, body) = self.call(Method::POST, "/nodes/pair", body).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    /// Whether the other is registered with its address and a copy of its AI,
    /// which takes its token.
    async fn knows(&self, other: &Instance) -> bool {
        let nodes = self.core.store.nodes().await.unwrap();
        let Some(node) = nodes.iter().find(|n| n.address.as_ref() == Some(&other.address)) else {
            return false;
        };
        let profiles = self.core.store.profiles().await.unwrap();
        node.has_api_token
            && node.mode != NodeMode::Offline
            && profiles.iter().any(|p| p.id == format!("{}:claude", node.id))
    }

    async fn follows(&self) -> Option<String> {
        self.status().await.main_host_url
    }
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

async fn all_know_each_other(servers: &[&Instance]) {
    for one in servers {
        for other in servers.iter().filter(|other| other.token != one.token) {
            let what = format!("{} knows {}", one.token, other.token);
            eventually(&what, async || one.knows(other).await).await;
        }
        assert_eq!(one.core.store.nodes().await.unwrap().len(), servers.len());
    }
}

#[tokio::test]
async fn paired_servers_learn_of_each_other_and_of_the_main_host() {
    let a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    let c = Instance::start("c", "C").await;
    a.pair(&b).await;
    a.pair(&c).await;
    all_know_each_other(&[&a, &b, &c]).await;

    let url = |of: &Instance| Some(format!("http://{}", of.address));
    for node in [&b, &c] {
        eventually("A is followed", async || node.follows().await == url(&a)).await;
        node.wait_for("connected").await;
        assert_eq!(node.resync_now().await.0, StatusCode::OK);
    }
    assert_eq!(a.status().await.state, "hub");

    // Nobody follows a server that follows them once the Main Host moves.
    let (status, body) = a.call(Method::POST, "/nodes/b/set-main", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for node in [&a, &c] {
        eventually("B is followed", async || node.follows().await == url(&b)).await;
    }
    eventually("B is the hub", async || b.status().await.state == "hub").await;

    // Sent by one that merely follows, the list still names the same Main Host.
    let (status, sent) = c.call(Method::POST, "/nodes/mesh-broadcast", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sent, json!({"total_peers": 2, "synced_nodes": ["a", "b"], "failed_nodes": []}));
    assert_eq!((a.follows().await, b.follows().await), (url(&b), None));
    all_know_each_other(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn every_server_shows_the_same_main_host_and_main_ais() {
    let a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    let c = Instance::start("c", "C").await;
    a.pair(&b).await;
    a.pair(&c).await;
    all_know_each_other(&[&a, &b, &c]).await;
    let main_hosts = async |of: &Instance| {
        let nodes = of.core.store.nodes().await.unwrap();
        nodes.into_iter().filter(|n| n.is_main_host).map(|n| n.id).collect::<Vec<_>>()
    };
    for one in [&a, &b, &c] {
        eventually("A is the Main Host", async || main_hosts(one).await == ["a"]).await;
    }
    let (status, body) = a.call(Method::POST, "/nodes/b/set-main", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for one in [&a, &b, &c] {
        eventually("B is the Main Host", async || main_hosts(one).await == ["b"]).await;
    }

    // An AI added on B becomes its main AI, chosen on A.
    let helper = CreateProfile {
        id: Some("helper".into()),
        name: "Helper".into(),
        color: None,
        provider: Provider::ClaudeCli,
        model: String::new(),
        default_node_id: None,
        voice_id: None,
        base_url: None,
    };
    b.core.store.create_profile(helper).await.unwrap();
    for one in [&a, &c] {
        let (status, body) = one.call(Method::POST, "/nodes/b/sync", Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let body = json!({"ai_profile_id": "b:helper"});
    let (status, body) = a.call(Method::PATCH, "/nodes/b/primary-ai", body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let main_ai =
        async |of: &Instance| of.core.store.node("b").await.unwrap().primary_ai_profile_id;
    eventually("B uses it", async || main_ai(&b).await.as_deref() == Some("helper")).await;
    eventually("C shows it", async || main_ai(&c).await.as_deref() == Some("b:helper")).await;
    assert_eq!(main_ai(&a).await.as_deref(), Some("b:helper"));
}

#[tokio::test]
async fn clients_are_led_to_a_main_host_on_another_machine() {
    let found = async |of: &Instance| {
        let host = kame_core::remote_main_host(of._dir.path()).await.unwrap();
        let host = host.map(|host| (host.name, host.url, host.token));
        // The apps ask the server, which has to tell the same.
        let (status, told) = of.call(Method::GET, "/failover/main-host", Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{told}");
        let told = told.as_object().map(|t| {
            let text = |key: &str| t[key].as_str().unwrap().to_owned();
            (text("name"), text("url"), text("token"))
        });
        assert_eq!(told, host);
        host
    };
    let a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    assert_eq!(found(&a).await, None);

    let access = |of: &Instance, name: &str| {
        Some((name.to_owned(), format!("http://{}", of.address), of.token.clone()))
    };
    a.pair(&b).await;
    all_know_each_other(&[&a, &b]).await;
    eventually("A is found", async || found(&b).await == access(&a, "A")).await;
    assert_eq!(found(&a).await, None);

    let (status, body) = a.call(Method::POST, "/nodes/b/set-main", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(found(&a).await, access(&b, "B"));
    eventually("B serves itself", async || found(&b).await.is_none()).await;

    // Without a token there is no way in.
    a.configure(json!({"main_host_url": "127.0.0.1:1", "main_host_token": ""})).await;
    assert_eq!(found(&a).await, None);
}

#[tokio::test]
async fn a_server_that_joins_by_pairing_a_member_is_known_to_all() {
    let a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    let c = Instance::start("c", "C").await;
    a.pair(&b).await;
    all_know_each_other(&[&a, &b]).await;
    c.pair(&a).await;
    all_know_each_other(&[&a, &b, &c]).await;
}

#[tokio::test]
async fn mesh_lists_are_merged() {
    let mut a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    let peer = |id: &str, address: &str, token: &str| {
        json!({"id": id, "name": id, "os": "linux", "address": address, "api_token": token,
            "is_main_host": false, "has_gui": false})
    };
    let sync = async |peers: Value| {
        let (status, body) =
            b.call(Method::POST, "/nodes/mesh-sync", json!({"peers": peers})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        (
            body["added"].as_u64().unwrap(),
            body["updated"].as_u64().unwrap(),
            body["skipped_self"].as_u64().unwrap(),
        )
    };
    let own =
        [peer("x", "10.0.0.1", &b.token), peer("b", "10.0.0.1", "t"), peer("x", &b.address, "t")];
    assert_eq!(sync(json!(own)).await, (0, 0, 3));
    let mut unknown_os = peer("y", "10.0.0.1", "t");
    unknown_os["os"] = json!("beos");
    let token = a.token.clone();
    assert_eq!(sync(json!([unknown_os, peer("a", &a.address, "old")])).await, (1, 0, 0));
    // The same address under another id is the same server.
    assert_eq!(sync(json!([peer("other", &a.address, &token)])).await, (0, 1, 0));
    eventually("A is known", async || b.knows(&a).await).await;
    // An address that works is not replaced by one that may not.
    assert_eq!(sync(json!([peer("a", "127.0.0.1:1", &token)])).await, (0, 1, 0));
    assert_eq!(b.core.store.node("a").await.unwrap().address.as_ref(), Some(&a.address));
    // Another server of the same name, as the token shows.
    assert_eq!(sync(json!([peer("a", "127.0.0.1:1", "t")])).await, (1, 0, 0));
    assert!(b.core.store.node("a-2").await.is_ok());

    a.stop().await;
    let (_, sent) = b.call(Method::POST, "/nodes/mesh-broadcast", Value::Null).await;
    assert_eq!((&sent["total_peers"], &sent["synced_nodes"]), (&json!(2), &json!([])));
    assert_eq!(sent["failed_nodes"].as_array().unwrap().len(), 2);
    let url = format!("http://{}/api/v1/nodes/mesh-sync", b.address);
    let request = reqwest::Client::new().post(url).json(&json!({"peers": []}));
    assert_eq!(request.send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn wake_on_lan_settings_reach_every_server() {
    let a = Instance::start("a", "A").await;
    let b = Instance::start("own-b", "B").await;
    a.pair(&b).await;
    eventually("A knows B", async || a.knows(&b).await).await;
    eventually("B knows A", async || b.knows(&a).await).await;
    let nodes = a.core.store.nodes().await.unwrap();
    let b_id = nodes.into_iter().find(|n| n.id != "a").unwrap().id;
    assert_ne!(b_id, "own-b");

    let settings = json!({"wol_enabled": true, "wol_mac": "AA:BB:CC:DD:EE:FF",
        "wol_broadcast": "10.0.0.255"});
    a.call(Method::PATCH, &format!("/nodes/{b_id}"), settings.clone()).await;
    let mut settings = settings;
    settings["wol_relay_node_id"] = json!(b_id);
    a.call(Method::PATCH, "/nodes/a", settings).await;
    // Also the server itself, and the relay by its id there.
    eventually("B knows the settings", async || {
        let own = b.core.store.node("own-b").await.unwrap();
        let other = b.core.store.node("a").await.unwrap();
        own.wol_enabled
            && own.wol_mac.as_deref() == Some("AA:BB:CC:DD:EE:FF")
            && own.wol_broadcast.as_deref() == Some("10.0.0.255")
            && other.wol_enabled
            && other.wol_relay_node_id.as_deref() == Some("own-b")
    })
    .await;

    // An older server does not know of them, which changes nothing.
    let peer = json!({"id": "a", "name": "A", "os": "linux", "address": a.address,
        "api_token": a.token, "is_main_host": true, "has_gui": false});
    b.call(Method::POST, "/nodes/mesh-sync", json!({"peers": [peer]})).await;
    assert!(b.core.store.node("a").await.unwrap().wol_enabled);

    a.call(Method::PATCH, &format!("/nodes/{b_id}"), json!({"wol_enabled": false})).await;
    eventually("B knows it is off", async || {
        !b.core.store.node("own-b").await.unwrap().wol_enabled
    })
    .await;
}

/// Waits until clients are told that the automations changed.
async fn automations_updated(instance: &Instance) -> impl std::future::Future<Output = ()> {
    let url = format!("ws://{}/ws/client?token={}", instance.address, instance.token);
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    ws.next().await.unwrap().unwrap(); // the snapshot
    async move {
        let find = async {
            while let Some(Ok(frame)) = ws.next().await {
                let event = serde_json::from_str(frame.to_text().unwrap()).unwrap();
                if matches!(event, ClientEvent::AutomationsUpdated {}) {
                    return;
                }
            }
            panic!("the connection was closed");
        };
        tokio::time::timeout(Duration::from_secs(10), find).await.expect("event in time");
    }
}

#[tokio::test]
async fn automations_of_a_follower_are_kept_by_its_main_host() {
    let mut a = Instance::start("a", "A").await;
    // A knows B by another id than B itself does.
    let b = Instance::start("own-b", "B").await;
    a.pair(&b).await;
    eventually("A knows B", async || a.knows(&b).await).await;
    b.follow(&a, 3600).await;
    let nodes = a.core.store.nodes().await.unwrap();
    let b_id = nodes.into_iter().find(|n| n.id != "a").unwrap().id;
    let b_claude = format!("{b_id}:claude");

    let list = async |of: &Instance| of.call(Method::GET, "/automations", Value::Null).await.1;
    let add = async |extra: Value| {
        let mut body = json!({"name": "Check", "prompt": "hi", "trigger_type": "cron", "schedule": "0 9 * * *"});
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        b.call(Method::POST, "/automations", body).await
    };

    // As `kame automation add` sends it.
    let (told, told_here) = (automations_updated(&a).await, automations_updated(&b).await);
    let (status, created) = add(json!({})).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!((&created["node_id"], &created["ai_profile_id"]), (&json!(b_id), &json!(b_claude)));
    told.await;
    told_here.await;
    assert_eq!(list(&a).await, json!([created]));
    assert_eq!(list(&b).await, json!([created]));
    // Asked by another server, B only tells its own, of which there are none.
    let request = reqwest::Client::new().get(format!("http://{}/api/v1/automations", b.address));
    let request = request.bearer_auth(&b.token).header("X-Kame-Forwarded", "1");
    let own: Value = request.send().await.unwrap().json().await.unwrap();
    assert_eq!(own, json!([]));

    // Given by the ids of B or of A, it is the same AI. Mistakes are told.
    for target in [
        json!({"ai_profile_id": "claude"}),
        json!({"node_id": "own-b", "ai_profile_id": "claude"}),
        json!({"node_id": b_id}),
        json!({"node_id": b_id, "ai_profile_id": b_claude}),
    ] {
        let (status, made) = add(target.clone()).await;
        assert_eq!(status, StatusCode::CREATED, "{target}: {made}");
        assert_eq!((&made["node_id"], &made["ai_profile_id"]), (&json!(b_id), &json!(b_claude)));
        let path = format!("/automations/{}", made["id"].as_str().unwrap());
        assert_eq!(b.call(Method::DELETE, &path, Value::Null).await.0, StatusCode::NO_CONTENT);
    }
    assert_eq!(add(json!({"schedule": "whenever"})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(add(json!({"node_id": "nope"})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(list(&a).await, json!([created]));

    // It can be changed and run from B, where the AI answers.
    let path = format!("/automations/{}", created["id"].as_str().unwrap());
    let change = json!({"name": "Daily", "node_id": "own-b", "ai_profile_id": "claude"});
    let (status, changed) = b.call(Method::PATCH, &path, change).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!((&changed["name"], &changed["node_id"]), (&json!("Daily"), &json!(b_id)));
    let (status, run) = b.call(Method::POST, &format!("{path}/run"), Value::Null).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{run}");
    let runs = format!("{path}/runs");
    eventually("the run ends", async || {
        let (_, runs) = b.call(Method::GET, &runs, Value::Null).await;
        runs[0]["status"] == "completed" && runs[0]["output_summary"] == "echo:hi"
    })
    .await;

    // Without the Main Host it is kept here, and still listed and deleted later.
    a.stop().await;
    let (status, alone) = add(json!({})).await;
    assert_eq!(status, StatusCode::CREATED, "{alone}");
    assert_eq!((&alone["node_id"], &alone["ai_profile_id"]), (&json!("own-b"), &json!("claude")));
    assert_eq!(list(&b).await, json!([alone]));
    assert_eq!(b.call(Method::DELETE, &path, Value::Null).await.0, StatusCode::BAD_GATEWAY);
    a.restart().await;
    assert_eq!(list(&b).await.as_array().unwrap().len(), 2);
    for (id, status) in [(&alone["id"], 204), (&created["id"], 204), (&created["id"], 404)] {
        let path = format!("/automations/{}", id.as_str().unwrap());
        assert_eq!(b.call(Method::DELETE, &path, Value::Null).await.0, status);
    }
    assert_eq!((list(&a).await, list(&b).await), (json!([]), json!([])));
}

#[tokio::test]
async fn servers_that_follow_each_other_do_not_forward_forever() {
    let a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    // Not paired, as that would settle who is the Main Host. A learns of B and
    // its AI from a message.
    b.follow(&a, 3600).await;
    b.say(&b.new_session().await, "hello").await;
    assert_eq!(b.resync_now().await.0, StatusCode::OK);
    a.follow(&b, 3600).await;
    let body = json!({"name": "Check", "prompt": "hi", "trigger_type": "webhook"});
    let (status, created) = b.call(Method::POST, "/automations", body).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["node_id"], "b");
    assert_eq!(created["ai_profile_id"], "b:claude");
    for one in [&a, &b] {
        let (_, list) = one.call(Method::GET, "/automations", Value::Null).await;
        assert_eq!(list, json!([created]));
    }
}

async fn projects_of(instance: &Instance, node: &str) -> Vec<Project> {
    let all = instance.core.store.projects().await.unwrap();
    all.into_iter().filter(|p| p.node_id == node).collect()
}

#[tokio::test]
async fn deleting_a_synced_project_of_a_node_keeps_it_from_coming_back() {
    let a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap().to_owned();
    let new = CreateProject { name: "p".into(), root_path: root.clone(), ..Default::default() };
    let local = b.core.store.create_project(new, "b").await.unwrap();
    let root = local.root_path.clone();
    a.pair(&b).await;
    b.wait_for("connected").await;
    eventually("the project on the hub", async || projects_of(&a, "b").await.len() == 1).await;
    let on_hub = projects_of(&a, "b").await.remove(0);

    let (status, body) =
        a.call(Method::DELETE, &format!("/projects/{}", on_hub.id), Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    // The node removes its stale copy.
    eventually("the copy on the node", async || projects_of(&b, "b").await.is_empty()).await;

    // A node that restarted sends its project again, as old as before.
    let batch = |created_at: &str| ResyncBatch {
        source_node_id: "b".into(),
        source_node: None,
        messages: vec![],
        projects: vec![ResyncProject {
            name: "p".into(),
            root_path: root.clone(),
            kind: local.kind,
            default_branch: None,
            created_at: created_at.into(),
        }],
    };
    for created_at in [local.created_at.as_str(), ""] {
        let (status, body) =
            a.call(Method::POST, "/failover/resync", json!(batch(created_at))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let result: ResyncResult = serde_json::from_value(body).unwrap();
        assert_eq!(result.deleted_projects, [root.clone()]);
        assert!(projects_of(&a, "b").await.is_empty());
    }
}

#[tokio::test]
async fn a_project_added_again_after_its_deletion_is_kept() {
    let a = Instance::start("a", "A").await;
    let b = Instance::start("b", "B").await;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap().to_owned();
    let new = CreateProject { name: "p".into(), root_path: root.clone(), ..Default::default() };
    let root = b.core.store.create_project(new.clone(), "b").await.unwrap().root_path;
    a.pair(&b).await;
    b.wait_for("connected").await;
    eventually("the project on the hub", async || projects_of(&a, "b").await.len() == 1).await;
    let on_hub = projects_of(&a, "b").await.remove(0);
    a.call(Method::DELETE, &format!("/projects/{}", on_hub.id), Value::Null).await;
    eventually("the copy on the node", async || projects_of(&b, "b").await.is_empty()).await;

    // Added on the node, after the deletion.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let new = CreateProject { node_id: Some("b".into()), ..new };
    b.core.store.create_project(new, "b").await.unwrap();
    let again = projects_of(&b, "b").await.remove(0);
    let batch = ResyncBatch {
        source_node_id: "b".into(),
        source_node: None,
        messages: vec![],
        projects: vec![ResyncProject {
            name: "p".into(),
            root_path: root.clone(),
            kind: again.kind,
            default_branch: None,
            created_at: again.created_at,
        }],
    };
    let (status, body) = a.call(Method::POST, "/failover/resync", json!(batch)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(projects_of(&a, "b").await.len(), 1);
    assert!(a.core.store.deleted_projects("b").await.unwrap().is_empty());

    // Deleted again, then added on the hub itself.
    let on_hub = projects_of(&a, "b").await.remove(0);
    a.call(Method::DELETE, &format!("/projects/{}", on_hub.id), Value::Null).await;
    assert_eq!(a.core.store.deleted_projects("b").await.unwrap().len(), 1);
    eventually("the copy on the node", async || projects_of(&b, "b").await.is_empty()).await;
    let body = json!({"name": "p", "root_path": root, "node_id": "b"});
    let (status, body) = a.call(Method::POST, "/projects", body).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(a.core.store.deleted_projects("b").await.unwrap().is_empty());
}

#[tokio::test]
async fn live_settings_and_calls_are_shared_but_not_keys() {
    let mut a = Instance::start("a", "main").await;
    let b = Instance::start("b", "laptop").await;
    let hub = json!({"live_backend": "gemini_live", "live_voice": "Kore", "live_idle_minutes": 7,
        "live_character_name": "카메", "live_character_persona": "유쾌하다",
        "live_character_appearance": "허브의 외형", "live_google_api_key": "hub-secret",
        "live_computer_use_ai": "hub-ai"});
    assert_eq!(a.call(Method::PUT, "/voice/settings", hub).await.0, StatusCode::OK);
    let defaults = a.call(Method::GET, "/voice/live-defaults", Value::Null).await.1.to_string();
    for private in ["hub-secret", "허브의 외형", "hub-ai"] {
        assert!(!defaults.contains(private), "{defaults}");
    }

    let status = b.call(Method::GET, "/voice/live/sync-status", Value::Null).await.1;
    assert_eq!((&status["follows_hub"], &status["cached"]), (&json!(false), &json!(false)));
    b.follow(&a, 1).await;

    let call = |id: &str, day: u32| {
        let at = format!("2026-12-{day:02}T00:00:00.000Z");
        let entry = |kind: &str, text: &str| {
            json!({"id": 1, "kind": kind, "role": "user", "tool_name": null, "text": text,
                "created_at": at})
        };
        json!({"call": {"id": id, "backend": "gemini_live", "model": "m", "started_at": at,
                "ended_at": at, "end_reason": null, "entry_count": 2, "preview": null},
            "entries": [entry("transcript", id), entry("tool", "private")]})
    };
    let calls = "/voice/live/calls/sync";
    let on_a = json!([call("a2", 2), call("a1", 1)]);
    assert_eq!(a.call(Method::POST, calls, on_a).await.0, StatusCode::OK);
    let on_b = json!([call("b4", 4), call("b3", 3)]);
    assert_eq!(b.call(Method::POST, calls, on_b).await.0, StatusCode::OK);

    for _ in 0..2 {
        let (code, status) = b.call(Method::POST, "/voice/live/sync", Value::Null).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(status["hub_reachable"], true, "{status}");
        assert!(status["synced_at"].is_string() && status["calls_synced_at"].is_string());
        assert_eq!(status["settings"]["live_character_name"], "카메");
    }
    let ids = async |of: &Instance| -> Vec<String> {
        let list = of.call(Method::GET, "/voice/live/calls", Value::Null).await.1;
        let list = list.as_array().unwrap().iter();
        // Each with its one transcript entry, however often it was synced.
        list.map(|c| format!("{}:{}", c["id"].as_str().unwrap(), c["entry_count"])).collect()
    };
    assert_eq!(ids(&a).await, ["b4:1", "b3:1", "a2:1", "a1:1"]);
    assert_eq!(ids(&b).await, ["b4:1", "b3:1", "a2:1"]);

    // What was deleted stays deleted.
    b.call(Method::DELETE, "/voice/live/calls/b4", Value::Null).await;
    b.call(Method::POST, "/voice/live/sync", Value::Null).await;
    assert_eq!(ids(&b).await, ["b3:1", "a2:1"]);

    a.stop().await;
    let status = b.call(Method::POST, "/voice/live/sync", Value::Null).await.1;
    assert_eq!((&status["hub_reachable"], &status["cached"]), (&json!(false), &json!(true)));
    assert!(status["error"].is_string());
    assert_eq!(status["settings"]["live_character_persona"], "유쾌하다");
}

#[tokio::test]
async fn live_sync_music_playlists_survive_offline_edits_and_deletions() {
    let mut hub = Instance::start("a", "main").await;
    let node = Instance::start("b", "laptop").await;
    node.follow(&hub, 1).await;
    let path = "/voice/live/playlists";
    let sync = async || {
        let (code, status) = node.call(Method::POST, "/voice/live/sync", Value::Null).await;
        assert_eq!(code, StatusCode::OK);
        assert!(status["calls_synced_at"].is_string(), "{status}");
    };
    let list = async |server: &Instance| server.call(Method::GET, path, Value::Null).await.1;

    let (_, created) = hub.call(Method::POST, path, json!({"name": "  드라이브  "})).await;
    assert_eq!(created["name"], "드라이브");
    assert_eq!(created["tracks"], json!([]));
    assert_eq!(created.as_object().unwrap().len(), 5);
    let route = format!("{path}/{}", created["id"].as_str().unwrap());
    let tracks = format!("{route}/tracks");
    let add = async |server: &Instance, title: &str| {
        let input =
            json!({"query": title, "title": title, "duration_secs": 42, "channel": "테스트"});
        let (code, track) = server.call(Method::POST, &tracks, input).await;
        assert_eq!(code, StatusCode::OK, "{track}");
        assert_eq!(track["title"], title);
        assert_eq!(track["query"], title);
        assert_eq!(track["playlist_id"], created["id"]);
        assert_eq!(track["duration_secs"], 42);
        assert_eq!(track["channel"], "테스트");
        assert!(track["created_at"].is_string());
        assert_eq!(track.as_object().unwrap().len(), 8);
        track
    };
    let first = add(&hub, "첫 곡").await;
    let second = add(&hub, "두 번째").await;
    assert_eq!(first["position"], 0);
    assert_eq!(second["position"], 1);
    sync().await;
    assert_eq!(list(&node).await[0]["tracks"], json!([first, second]));

    hub.stop().await;
    let item = format!("{tracks}/{}", first["id"].as_str().unwrap());
    assert_eq!(node.call(Method::DELETE, &item, Value::Null).await.0, StatusCode::NO_CONTENT);
    let third = add(&node, "세 번째").await;
    assert_eq!(list(&node).await[0]["tracks"], json!([second, third]));
    hub.restart().await;
    sync().await;
    sync().await;
    let stale = list(&hub).await;
    assert_eq!(stale, list(&node).await);
    assert_eq!(stale[0]["tracks"], json!([second, third]));

    assert_eq!(node.call(Method::DELETE, &route, Value::Null).await.0, StatusCode::NO_CONTENT);
    sync().await;
    assert_eq!(list(&hub).await, json!([]));
    let replay = json!({"calls": [], "playlists": stale});
    let (_, data) = hub.call(Method::POST, "/voice/live/calls/sync", replay).await;
    assert_eq!(data["deleted_music_playlists"][0]["id"], created["id"]);
    assert_eq!(data["playlists"], json!([]));
    sync().await;
    assert_eq!(list(&node).await, json!([]));
}
