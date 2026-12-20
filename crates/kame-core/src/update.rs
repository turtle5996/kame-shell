//! Tells which build every server runs, and updates them.

use crate::{
    error::{AppError, Result},
    release, remote, AppState, Core,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use chrono::DateTime;
use futures::future::{join_all, BoxFuture};
use kame_protocol::*;
use reqwest::Method;
use std::{
    fs::File,
    path::{Path as FilePath, PathBuf},
    process::Stdio,
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tokio::{process::Command, time::timeout};

const GIT_SHA: &str = env!("KAME_GIT_SHA");
const BUILT_AT: &str = env!("KAME_BUILD_TIME");
const VERSION: &str = env!("CARGO_PKG_VERSION");
const UNKNOWN: &str = "unknown";

/// For the status of one server.
const STATUS_TIMEOUT: Duration = Duration::from_secs(3);
/// A release build takes a while on a small machine.
const UPDATE_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
/// How much of the output is shown when an update fails.
const MAX_REASON_CHARS: usize = 600;

const BUSY: &str = "현재 진행 중인 AI 작업이 있어 업데이트를 중단했습니다. 작업이 끝난 뒤 다시 시도하거나 강제 업데이트를 선택하세요.";
const UPDATING: &str = "이미 업데이트가 진행 중입니다.";
const NO_COMMAND: &str = "자동 업데이트 명령(KAME_UPDATE_CMD)이 설정되지 않았습니다.";
const STARTED: &str = "업데이트를 시작했습니다.";
const DONE: &str = "업데이트가 완료되었습니다. kame-core를 다시 시작하면 적용됩니다.";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/update/status", get(own_status))
        .route("/update/cluster", get(cluster_status))
        .route("/nodes/{id}/update", post(update_node))
}

#[derive(Default)]
pub(crate) struct Updates {
    progress: Mutex<Progress>,
    /// Used instead of `KAME_UPDATE_CMD`.
    command: OnceLock<String>,
    /// Of the desktop app that this server runs in.
    app: OnceLock<AppUpdater>,
}

/// How a desktop app that runs this server updates itself, as a whole.
pub struct AppUpdater {
    /// Installs the latest version, if there is one, and tells which it was.
    pub install: Box<dyn Fn() -> BoxFuture<'static, Result<Option<String>, String>> + Send + Sync>,
    /// Starts the installed version instead of this one.
    pub restart: Box<dyn Fn() + Send + Sync>,
}

#[derive(Default, Clone)]
struct Progress {
    updating: bool,
    last_message: Option<String>,
}

impl Updates {
    pub fn set_command(&self, command: &str) {
        let _ = self.command.set(command.to_owned());
    }

    pub fn set_app_updater(&self, updater: AppUpdater) {
        let _ = self.app.set(updater);
    }
}

// ---- status ----

#[derive(serde::Deserialize, Default)]
struct StatusQuery {
    #[serde(default)]
    refresh: bool,
}

async fn own_status(
    State(core): State<AppState>,
    Query(query): Query<StatusQuery>,
) -> Result<Json<NodeUpdateStatus>> {
    release::refresh(&core, query.refresh).await;
    Ok(Json(local_status(&core).await?))
}

/// The build to update to: as set by the user, or else the latest release
/// with its tag when known.
fn latest_target(core: &Core) -> Option<(String, Option<String>)> {
    let sha = std::env::var("KAME_LATEST_SHA").ok();
    let sha = sha.map(|sha| sha.trim().to_owned()).filter(|sha| !sha.is_empty());
    if let Some(sha) = sha {
        return Some((sha, None));
    }
    core.releases
        .latest()
        .filter(|r| !r.sha.is_empty())
        .map(|r| (r.sha, Some(r.tag)))
}

async fn local_status(core: &Core) -> Result<NodeUpdateStatus> {
    let node = core.store.node(&core.local_node_id).await?;
    let Progress { updating, last_message } = core.updates.progress.lock().unwrap().clone();
    let mut status = NodeUpdateStatus {
        node_id: node.id,
        node_name: node.name,
        version: VERSION.into(),
        git_sha: GIT_SHA.into(),
        built_at: BUILT_AT.into(),
        os: node.os.to_string(),
        arch: std::env::consts::ARCH.into(),
        online: true,
        busy_turns: core.busy.lock().unwrap().len(),
        running_workers: core.workers.running_count(),
        update_available: false,
        latest_sha: None,
        updating,
        last_message,
        release: core.releases.latest().map(|r| r.tag),
    };
    let latest = latest_target(core);
    let latest = latest.as_ref().map(|(sha, tag)| (sha.as_str(), tag.as_deref()));
    compare(&mut status, (GIT_SHA, BUILT_AT), latest);
    Ok(status)
}

/// Sets whether there is something newer than what the node runs: the `latest`
/// build if it is known, or else the one of the hub.
fn compare(
    node: &mut NodeUpdateStatus,
    (hub_sha, hub_built_at): (&str, &str),
    latest: Option<(&str, Option<&str>)>,
) {
    let target = match latest {
        // A node running a higher release version is not to be downgraded.
        Some((sha, Some(tag))) => is_not_older(tag, &node.version).then_some(sha),
        Some((sha, None)) => Some(sha),
        None if hub_sha == UNKNOWN => None,
        // A node that is ahead of the hub is not to be set back.
        None => is_newer(hub_built_at, &node.built_at).then_some(hub_sha),
    };
    let target = target.filter(|sha| node.online && !same_commit(sha, &node.git_sha));
    node.update_available = target.is_some();
    node.latest_sha = target.map(str::to_owned);
}

/// False when `target` is a lower `major.minor.patch` version than `node`.
fn is_not_older(target: &str, node: &str) -> bool {
    match (parse_version(target), parse_version(node)) {
        (Some(target), Some(node)) => target >= node,
        _ => true,
    }
}

fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let mut parts = value.trim().trim_start_matches(['v', 'V']).split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.split('-').next()?.parse().ok()?;
    Some((major, minor, patch))
}

/// A build without a known time is taken for an old one.
fn is_newer(hub: &str, node: &str) -> bool {
    match (DateTime::parse_from_rfc3339(hub), DateTime::parse_from_rfc3339(node)) {
        (Ok(hub), Ok(node)) => hub > node,
        _ => true,
    }
}

/// Either may be abbreviated.
fn same_commit(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    a.starts_with(&b) || b.starts_with(&a)
}

async fn cluster_status(
    State(core): State<AppState>,
    Query(query): Query<StatusQuery>,
) -> Result<Json<ClusterUpdateStatus>> {
    if query.refresh {
        release::refresh(&core, true).await;
    }
    let latest = latest_target(&core);
    let latest = latest.as_ref().map(|(sha, tag)| (sha.as_str(), tag.as_deref()));
    let nodes = core.store.nodes().await?;
    let statuses = nodes.iter().map(async |node| {
        if node.id == core.local_node_id {
            if !query.refresh {
                release::refresh(&core, false).await;
            }
            return local_status(&core).await;
        }
        let mut status = remote_status(&core, node, query.refresh).await;
        // One that follows the releases knows best whether it is outdated.
        if status.release.is_none() {
            compare(&mut status, (GIT_SHA, BUILT_AT), latest);
        }
        Ok(status)
    });
    let nodes = join_all(statuses).await.into_iter().collect::<Result<_>>()?;
    let (hub_sha, hub_version) = (GIT_SHA.into(), VERSION.into());
    Ok(Json(ClusterUpdateStatus { hub_sha, hub_version, nodes }))
}

async fn remote_status(core: &Core, node: &Node, refresh: bool) -> NodeUpdateStatus {
    let unknown = |online: bool, message: String| NodeUpdateStatus {
        node_id: node.id.clone(),
        node_name: node.name.clone(),
        version: UNKNOWN.into(),
        git_sha: UNKNOWN.into(),
        built_at: UNKNOWN.into(),
        os: node.os.to_string(),
        arch: UNKNOWN.into(),
        online,
        busy_turns: 0,
        running_workers: 0,
        update_available: false,
        latest_sha: None,
        updating: false,
        last_message: Some(message),
        release: None,
    };
    let asked = async {
        let remote = remote::of(core, &node.id)
            .await?
            .ok_or_else(|| AppError::not_found("node", &node.id))?;
        let path = if refresh { "/update/status?refresh=true" } else { "/update/status" };
        let request = remote.request(Method::GET, path).timeout(STATUS_TIMEOUT);
        let response =
            request.send().await.map_err(|_| remote.failed("응답이 없거나 연결할 수 없습니다."))?;
        match response.status() {
            StatusCode::OK => response.json().await.map_err(|_| remote.unrecognized()),
            // It runs, but is too old to have this.
            status @ StatusCode::NOT_FOUND => Ok(unknown(true, remote.refused(status).message)),
            status => Err(remote.refused(status)),
        }
    };
    match asked.await {
        // The remote knows itself by another id than we do.
        Ok(status) => {
            NodeUpdateStatus { node_id: node.id.clone(), node_name: node.name.clone(), ..status }
        }
        Err(error) => unknown(false, error.message),
    }
}

// ---- updating ----

async fn update_node(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TriggerUpdateRequest>,
) -> Result<(StatusCode, Json<TriggerUpdateResponse>)> {
    // Other servers know this one by an id of their own, so they say `local`.
    let response = if id == "local" || id == core.local_node_id {
        begin(&core, body.force).await?
    } else {
        let remote =
            remote::of(&core, &id).await?.ok_or_else(|| AppError::not_found("node", &id))?;
        let request = remote.request(Method::POST, "/nodes/local/update").json(&body);
        let response = remote.decode(remote.send(request).await?)?;
        TriggerUpdateResponse { node_id: id, ..response }
    };
    Ok((StatusCode::ACCEPTED, Json(response)))
}

/// What an update consists of.
enum Plan {
    /// A command of the user, for the shell.
    Shell(String),
    /// Builds the source this server comes from.
    Checkout(PathBuf),
    /// Puts the binaries of the latest release into this directory.
    Release(PathBuf),
    /// Has the desktop app that this server runs in update itself.
    App,
}

impl Plan {
    fn find(core: &Core) -> Option<Self> {
        let command = core.updates.command.get().cloned();
        let command = command.or_else(|| std::env::var("KAME_UPDATE_CMD").ok());
        if let Some(command) = command.filter(|command| !command.trim().is_empty()) {
            return Some(Self::Shell(command));
        }
        if core.updates.app.get().is_some() {
            return Some(Self::App);
        }
        if let Some(root) = release::program().and_then(checkout) {
            return Some(Self::Checkout(root));
        }
        if let Some(dir) = release::installed_dir() {
            return Some(Self::Release(dir));
        }
        std::env::current_dir().ok().as_deref().and_then(checkout).map(Self::Checkout)
    }

    /// Run one after the other. No shell, as older PowerShells have no `&&`.
    fn commands(&self) -> Vec<Command> {
        let command = |program: &str, args: &[&str]| {
            let mut command = Command::new(program);
            command.args(args);
            command
        };
        match self {
            Self::Shell(text) if cfg!(windows) => {
                vec![command("powershell", &["-NoProfile", "-Command", text])]
            }
            Self::Shell(text) => vec![command("sh", &["-c", text])],
            Self::Checkout(root) => {
                let mut pull = command("git", &["pull", "--ff-only"]);
                // There is nobody to answer.
                pull.env("GIT_TERMINAL_PROMPT", "0").current_dir(root);
                let build = ["build", "--release", "-p", "kame-core", "-p", "kame-cli"];
                let mut build = command("cargo", &build);
                build.current_dir(root);
                vec![pull, build]
            }
            Self::Release(_) | Self::App => Vec::new(),
        }
    }
}

/// The checkout of kame-shell around a path. Others are none of our business.
pub(crate) fn checkout(path: &FilePath) -> Option<PathBuf> {
    let is_ours = |dir: &&FilePath| {
        [".git", "Cargo.toml", "crates/kame-core/Cargo.toml"].iter().all(|f| dir.join(f).exists())
    };
    path.ancestors().find(is_ours).map(FilePath::to_owned)
}

/// Starts an update of this machine, which goes on in the background.
async fn begin(core: &AppState, force: bool) -> Result<TriggerUpdateResponse> {
    let plan = {
        let mut progress = core.updates.progress.lock().unwrap();
        let working = !core.busy.lock().unwrap().is_empty() || core.workers.running_count() > 0;
        if working && !force {
            return Err(AppError::conflict(BUSY));
        }
        if progress.updating {
            return Err(AppError::conflict(UPDATING));
        }
        let plan = Plan::find(core)
            .ok_or_else(|| AppError::new(StatusCode::NOT_IMPLEMENTED, NO_COMMAND))?;
        *progress = Progress { updating: true, last_message: Some(STARTED.into()) };
        plan
    };
    let state = core.clone();
    tokio::spawn(async move {
        announce(&state).await;
        let log = state.store.data_dir().join("update.log");
        let result = match &plan {
            Plan::Release(dir) => {
                let work = state.store.data_dir().join("update");
                release::install(dir, &work).await.map(|installed| Some(installed.tag))
            }
            Plan::App => match state.updates.app.get() {
                Some(app) => match (app.install)().await {
                    Ok(None) => Err("새 앱 버전이 없습니다.".to_owned()),
                    result => result,
                },
                None => Err(NO_COMMAND.to_owned()),
            },
            _ => run(plan, &log).await.map(|()| None),
        };
        let message = match result {
            Ok(Some(installed)) => {
                let message = format!("{installed} 설치를 마쳤습니다. 다시 시작합니다.");
                *state.updates.progress.lock().unwrap() =
                    Progress { updating: true, last_message: Some(message) };
                announce(&state).await;
                // Lets the announcement reach the clients.
                tokio::time::sleep(Duration::from_secs(1)).await;
                if let Some(app) = state.updates.app.get() {
                    (app.restart)();
                }
                let error = release::restart().err();
                format!(
                    "업데이트를 설치했지만 다시 시작하지 못했습니다: {error:?}. \
                     kame-core를 직접 다시 시작하세요."
                )
            }
            Ok(None) => DONE.to_owned(),
            Err(reason) => {
                tracing::warn!(reason, "update failed");
                format!("업데이트에 실패했습니다: {reason}")
            }
        };
        *state.updates.progress.lock().unwrap() =
            Progress { updating: false, last_message: Some(message) };
        announce(&state).await;
    });
    Ok(TriggerUpdateResponse {
        accepted: true,
        node_id: core.local_node_id.clone(),
        message: STARTED.into(),
    })
}

async fn announce(core: &Core) {
    match local_status(core).await {
        Ok(status) => core.emit(ClientEvent::UpdateStatus(status)),
        Err(error) => tracing::error!(%error, "cannot announce the state of an update"),
    }
}

/// Runs the commands, or tells why one failed. Their output goes to a file, as the
/// command may restart this server and has to outlive it then.
async fn run(plan: Plan, log: &FilePath) -> Result<(), String> {
    let text = |error: std::io::Error| error.to_string();
    let output = File::create(log).map_err(text)?;
    for mut command in plan.commands() {
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let program = command.as_std().get_program().to_string_lossy().into_owned();
        let mut child = command
            .stdin(Stdio::null())
            .stdout(output.try_clone().map_err(text)?)
            .stderr(output.try_clone().map_err(text)?)
            .spawn()
            .map_err(|error| format!("{program}: {error}"))?;
        let Ok(status) = timeout(UPDATE_TIMEOUT, child.wait()).await else {
            let _ = child.kill().await;
            return Err(format!("{program}: 시간 초과"));
        };
        let status = status.map_err(text)?;
        if !status.success() {
            let output = std::fs::read(log).unwrap_or_default();
            return Err(format!("{program}: {status}\n{}", end_of(&output)).trim().to_owned());
        }
    }
    Ok(())
}

/// The end of a command's output, where the reason usually is.
fn end_of(output: &[u8]) -> String {
    let text = String::from_utf8_lossy(output);
    let text = text.trim();
    let skipped = text.chars().count().saturating_sub(MAX_REASON_CHARS);
    text.chars().skip(skipped).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(git_sha: &str, built_at: &str) -> NodeUpdateStatus {
        NodeUpdateStatus {
            node_id: "nas".into(),
            node_name: "NAS".into(),
            version: VERSION.into(),
            git_sha: git_sha.into(),
            built_at: built_at.into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            online: true,
            busy_turns: 0,
            running_workers: 0,
            update_available: false,
            latest_sha: None,
            updating: false,
            last_message: None,
            release: None,
        }
    }

    #[test]
    fn outdated_builds_are_found() {
        let hub = ("bbbbbbb", "2026-02-01T00:00:00Z");
        let (old, new) = ("2026-01-01T00:00:00Z", "2026-03-01T00:00:00Z");
        let target = |mut node: NodeUpdateStatus, hub, latest| {
            compare(&mut node, hub, latest);
            assert_eq!(node.update_available, node.latest_sha.is_some());
            node.latest_sha
        };
        let hub_sha = Some("bbbbbbb".to_owned());
        assert_eq!(target(node("aaaaaaa", old), hub, None), hub_sha);
        assert_eq!(target(node("bbbbbbb", old), hub, None), None);
        assert_eq!(target(node("ccccccc", new), hub, None), None);
        assert_eq!(target(node(UNKNOWN, UNKNOWN), hub, None), hub_sha);
        assert_eq!(target(node("aaaaaaa", old), (UNKNOWN, hub.1), None), None);
        let offline = NodeUpdateStatus { online: false, ..node("aaaaaaa", old) };
        assert_eq!(target(offline, hub, None), None);
        // A known latest build counts more than the hub's, also in full length.
        let latest = Some(("ccccccc0123", None));
        assert_eq!(target(node("bbbbbbb", old), hub, latest).as_deref(), Some("ccccccc0123"));
        assert_eq!(target(node("ccccccc", new), hub, latest), None);
        // A node already on a newer release version is not offered a downgrade.
        let ahead = NodeUpdateStatus { version: "0.2.23".into(), ..node("10bc6fb", new) };
        assert_eq!(target(ahead, hub, Some(("940033e", Some("v0.2.22")))), None);
        let behind = NodeUpdateStatus { version: "0.2.22".into(), ..node("940033e", old) };
        assert_eq!(
            target(behind, hub, Some(("10bc6fb", Some("v0.2.23")))).as_deref(),
            Some("10bc6fb"),
        );
        let unknown = NodeUpdateStatus { version: UNKNOWN.into(), ..node("940033e", old) };
        assert_eq!(
            target(unknown, hub, Some(("10bc6fb", Some("v0.2.23")))).as_deref(),
            Some("10bc6fb"),
        );
    }

    #[test]
    fn only_our_own_checkout_is_updated() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("target/release/kame-core");
        for file in [".git", "Cargo.toml"] {
            std::fs::write(dir.path().join(file), "").unwrap();
        }
        assert_eq!(checkout(&program), None);
        std::fs::create_dir_all(dir.path().join("crates/kame-core")).unwrap();
        std::fs::write(dir.path().join("crates/kame-core/Cargo.toml"), "").unwrap();
        assert_eq!(checkout(&program).as_deref(), Some(dir.path()));
    }
}
