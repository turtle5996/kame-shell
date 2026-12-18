//! Choosing and creating project directories. These tests have their own
//! process, because they replace the home directory.
#![cfg(unix)]

use kame_ai::{AiProvider, ProviderFactory, ProviderSettings};
use kame_core::Core;
use kame_node::{computer_use, Machine};
use kame_protocol::*;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

const TOKEN: &str = "test-token";

/// A home directory shared by all tests; each uses names of its own.
static HOME: LazyLock<PathBuf> = LazyLock::new(|| {
    let home = tempfile::tempdir().unwrap().keep().canonicalize().unwrap();
    std::env::set_var("HOME", &home);
    home
});

struct NoAi;
impl ProviderFactory for NoAi {
    fn create(&self, _: &AiProfile, _: &ProviderSettings) -> anyhow::Result<Arc<dyn AiProvider>> {
        anyhow::bail!("no AI")
    }
    fn detect_binary(&self, _: Provider) -> Option<PathBuf> {
        None
    }
}

struct Server {
    address: String,
    _data: tempfile::TempDir,
}

impl Server {
    async fn start(id: &str) -> Self {
        LazyLock::force(&HOME);
        let data = tempfile::tempdir().unwrap();
        let machine = Machine { id: id.into(), name: id.into(), os: Os::current(), has_gui: false };
        let driver = computer_use::platform_driver();
        let core = Core::open_on(data.path(), TOKEN.into(), Box::new(NoAi), &machine, driver);
        let core = core.await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(kame_core::serve(listener, core));
        Self { address, _data: data }
    }

    /// `hub`, and `nas` that is registered there as `myserver`.
    async fn pair() -> (Self, Self) {
        let (hub, nas) = (Self::start("hub").await, Self::start("nas").await);
        let node = json!({"id": "myserver", "name": "MyServer", "os": "linux",
            "address": nas.address, "api_token": TOKEN});
        let (status, node) = hub.post("/nodes", node).await;
        assert_eq!(status, StatusCode::CREATED, "{node}");
        (hub, nas)
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let url = format!("http://{}/api/v1{path}", self.address);
        let mut request = reqwest::Client::new().request(method, url).bearer_auth(TOKEN);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        (response.status(), response.json().await.unwrap_or(Value::Null))
    }
    async fn get(&self, path: &str) -> (StatusCode, Value) {
        self.call(Method::GET, path, None).await
    }
    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.call(Method::POST, path, Some(body)).await
    }
}

fn mkdir(path: impl AsRef<Path>) {
    fs::create_dir_all(HOME.join(path)).unwrap();
}

#[tokio::test]
async fn directories_are_browsed_here_and_on_remote_nodes() {
    let (hub, _nas) = Server::pair().await;
    for dir in ["Beta & 한글", "alpha/.git", ".hidden", "node_modules", "target"] {
        mkdir(Path::new("browsed").join(dir));
    }
    fs::write(HOME.join("browsed/file.txt"), "").unwrap();
    let root = HOME.join("browsed");
    let expected = json!({
        "current_path": root,
        "parent_path": *HOME,
        "entries": [
            {"name": "alpha", "path": root.join("alpha"), "is_git": true},
            {"name": "Beta & 한글", "path": root.join("Beta & 한글"), "is_git": false},
        ],
    });
    let query = format!("browse?path={}", root.display());
    for path in
        [format!("/{query}"), format!("/nodes/hub/{query}"), "/browse?path=~/browsed".into()]
    {
        assert_eq!(hub.get(&path).await, (StatusCode::OK, expected.clone()), "{path}");
    }
    assert_eq!(hub.get(&format!("/nodes/myserver/{query}")).await, (StatusCode::OK, expected));

    for node in ["hub", "myserver"] {
        let browse = |path: &str| format!("/nodes/{node}/browse{path}");
        let (_, home) = hub.get(&browse("")).await;
        assert_eq!(home["current_path"], json!(*HOME));
        assert_eq!(hub.get(&browse("?path=/")).await.1["parent_path"], Value::Null);
        let encoded = browse("?path=~/browsed/Beta%20%26%20%ED%95%9C%EA%B8%80");
        assert_eq!(hub.get(&encoded).await.1["entries"], json!([]));
        assert_eq!(hub.get(&browse("?path=~/nope")).await.0, StatusCode::NOT_FOUND);
        assert_eq!(hub.get(&browse("?path=relative")).await.0, StatusCode::BAD_REQUEST);
        let file = browse("?path=~/browsed/file.txt");
        assert_eq!(hub.get(&file).await.0, StatusCode::BAD_REQUEST);
    }
    assert_eq!(hub.get("/nodes/nope/browse").await.0, StatusCode::NOT_FOUND);

    for i in 0..205 {
        mkdir(format!("crowded/{i:03}"));
    }
    let (_, crowded) = hub.get("/browse?path=~/crowded").await;
    assert_eq!(crowded["entries"].as_array().unwrap().len(), 200);
}

#[tokio::test]
async fn projects_are_discovered_here_and_on_remote_nodes() {
    let (hub, _nas) = Server::pair().await;
    for dir in [
        "pj/found-folder/too/deep/.git",
        "pj/found-repo/.git",
        "pj/found-repo/nested/.git",
        "dev/group/found-grouped/.git",
        "dev/found-not-a-repo",
        "dev/node_modules/found-dependency/.git",
        "Library/found-library/.git",
        "Downloads/found-download/.git",
        "Documents/found-document/.git",
        "Desktop/.git",
        "repos/found-in-repos/.git",
        "pj/found-group/Documents/.git",
        "found-in-home/.git",
    ] {
        mkdir(dir);
    }
    // A worktree.
    mkdir("code/found-worktree");
    fs::write(HOME.join("code/found-worktree/.git"), "gitdir: /x").unwrap();

    let project = |name: &str, path: &str, is_git: bool| json!({"name": name, "path": HOME.join(path), "is_git": is_git});
    let expected = [
        project("found-folder", "pj/found-folder", false),
        project("found-group", "pj/found-group", false),
        project("found-grouped", "dev/group/found-grouped", true),
        project("found-in-home", "found-in-home", true),
        project("found-in-repos", "repos/found-in-repos", true),
        project("found-repo", "pj/found-repo", true),
        project("found-worktree", "code/found-worktree", true),
    ];
    for path in ["", "/nodes/hub", "/nodes/myserver"] {
        let (status, mut found) = hub.get(&format!("{path}/discover-projects")).await;
        assert_eq!(status, StatusCode::OK, "{found}");
        // Other tests make projects, too.
        let found = found.as_array_mut().unwrap();
        found.retain(|p| p["name"].as_str().unwrap().starts_with("found-"));
        assert_eq!(*found, expected, "{path}");
    }
    // Personal folders are left out above, but not when they are opened.
    let downloads = HOME.join("Downloads");
    let (status, found) = hub.get(&format!("/browse?path={}", downloads.display())).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["entries"][0]["name"], "found-download");
}

#[tokio::test]
async fn project_directories_are_created() {
    let hub = Server::start("hub").await;
    let root = HOME.join("made/deep/app");
    let body = |path: &Path| json!({"name": "app", "root_path": path, "create_dir": true, "init_git": true});
    let (status, project) = hub.post("/projects", body(&root)).await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    assert_eq!((&project["root_path"], &project["kind"]), (&json!(root), &json!("git")));
    assert!(root.join(".git/HEAD").is_file());
    assert!(project["default_branch"].is_string());

    // Only what was asked for, and existing repositories are left alone.
    let plain = json!({"name": "plain", "root_path": "~/made/plain", "create_dir": true});
    assert_eq!(hub.post("/projects", plain).await.1["kind"], "folder");
    assert!(!HOME.join("made/plain/.git").exists());
    mkdir("made/worktree");
    fs::write(HOME.join("made/worktree/.git"), "gitdir: /x").unwrap();
    assert_eq!(hub.post("/projects", body(&HOME.join("made/worktree"))).await.0, 201);
    let missing = json!({"name": "x", "root_path": "~/made/missing", "init_git": true});
    assert_eq!(hub.post("/projects", missing).await.0, StatusCode::NOT_FOUND);

    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), HOME.join("made/link")).unwrap();
    for path in [
        elsewhere.path().join("new"),
        HOME.join("made/link/new"),
        HOME.join("made/../../new"),
        "/kame-shell-test/new".into(),
    ] {
        let (status, error) = hub.post("/projects", body(&path)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
        assert!(!path.exists());
    }
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    assert_eq!(hub.post("/projects", body(Path::new("new"))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(hub.post("/projects", body(&HOME)).await.0, StatusCode::BAD_REQUEST);
    assert!(!HOME.join(".git").exists());
}

#[tokio::test]
async fn project_directories_are_created_on_remote_nodes() {
    let (hub, nas) = Server::pair().await;
    let body = json!({"name": "app", "root_path": "~/remote/app", "node_id": "myserver",
        "create_dir": true, "init_git": true});
    // Nothing is created for a request that cannot succeed.
    let mut wrong = body.clone();
    wrong["default_ai_profile_id"] = json!("nope");
    assert_eq!(hub.post("/projects", wrong).await.0, StatusCode::NOT_FOUND);
    assert!(!HOME.join("remote/app").exists());

    let (status, project) = hub.post("/projects", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    assert_eq!(project["node_id"], "myserver");
    assert_eq!(project["root_path"], json!(HOME.join("remote/app")));
    assert_eq!(project["kind"], "git");
    assert!(HOME.join("remote/app/.git/HEAD").is_file());

    // Both know it once, and files can be listed.
    let (_, there) = nas.get("/projects").await;
    assert_eq!(there.as_array().unwrap().len(), 1);
    assert_eq!(
        (&there[0]["node_id"], &there[0]["root_path"]),
        (&json!("nas"), &project["root_path"])
    );
    let id = project["id"].as_str().unwrap();
    let tree = hub.get(&format!("/nodes/myserver/files/tree?project_id={id}")).await;
    assert_eq!(tree.0, StatusCode::OK, "{}", tree.1);
    assert_eq!(nas.get("/projects").await.1.as_array().unwrap().len(), 1);

    // It can be added again after it was removed here only.
    assert_eq!(hub.post("/projects", body.clone()).await.0, StatusCode::CONFLICT);
    hub.call(Method::DELETE, &format!("/projects/{id}"), None).await;
    let (status, again) = hub.post("/projects", body).await;
    assert_eq!((status, &again["root_path"]), (StatusCode::CREATED, &project["root_path"]));

    let outside = json!({"name": "x", "root_path": "/kame-shell-test/x", "node_id": "myserver",
        "create_dir": true});
    assert_eq!(hub.post("/projects", outside).await.0, StatusCode::FORBIDDEN);
}
