//! Follows an upstream Main Host: works alone while it is away, and sends it
//! what it missed once it is back.

use crate::{
    db,
    error::{AppError, Result},
    google, mesh, pair,
    remote::Remote,
    remote_exec::SESSION_SOURCE,
    store::{
        api_token, attachments_json, color, is_synced, message, new_id, node, node_address, now,
        timestamp, Store,
    },
    worktrees::same_path,
    AppState, Core,
};
use axum::{
    extract::State,
    http::StatusCode,
    routing::{get, post, put},
    Json, Router,
};
use chrono::DateTime;
use kame_node::slugify;
use kame_protocol::*;
use reqwest::Method;
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::{sync::Notify, task::JoinSet};

const BATCH_MESSAGES: i64 = 100;
/// Keeps a batch of long messages well below the server's body limit.
const BATCH_BYTES: usize = 1024 * 1024;
const BATCH_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const MAX_PING: Duration = Duration::from_secs(5);
/// How long to wait after a failure of our own database.
const RETRY: Duration = Duration::from_secs(5);
/// A pause this much longer than asked for means that the machine was asleep.
const OVERSLEPT: Duration = Duration::from_secs(5);
/// How many heartbeats in a row have to fail before a node works alone.
const MIN_FAILURES: u32 = 2;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/failover/status", get(get_status))
        .route("/failover/config", put(put_config))
        .route("/failover/resync", post(receive))
        .route("/failover/resync-now", post(resync_now))
        .route("/failover/deleted-projects", post(receive_deleted))
        .route("/failover/main-host", get(get_main_host))
        .route("/failover/servers", get(get_servers))
}

struct Contact {
    /// When the Main Host last answered.
    last: Option<String>,
    /// When the wait for an answer began.
    waiting_since: Instant,
    /// Heartbeats that failed since then.
    failures: u32,
}

impl Contact {
    /// Gives the Main Host the full timeout to answer, counted from now.
    fn restart(&mut self) {
        self.waiting_since = Instant::now();
        self.failures = 0;
    }
}

/// What is known about the Main Host since this server started.
pub(crate) struct Failover {
    contact: Mutex<Contact>,
    /// The connection to the Main Host, with the URL and token it is for.
    upstream: Mutex<Option<(String, Option<String>, Remote)>>,
    resyncing: AtomicBool,
    /// Held while sending, so that batches are not sent twice at once.
    sending: tokio::sync::Mutex<()>,
    /// Interrupts the monitor when the configuration was changed.
    changed: Notify,
    /// Ids of the projects of this machine that the Main Host has.
    shared_projects: Mutex<HashSet<String>>,
}

impl Default for Failover {
    fn default() -> Self {
        Self {
            contact: Mutex::new(Contact {
                last: None,
                waiting_since: Instant::now(),
                failures: 0,
            }),
            upstream: Mutex::default(),
            resyncing: AtomicBool::new(false),
            sending: tokio::sync::Mutex::default(),
            changed: Notify::new(),
            shared_projects: Mutex::default(),
        }
    }
}

/// The state is `resyncing` for as long as this is alive.
struct Resyncing<'a>(&'a AtomicBool);

impl<'a> Resyncing<'a> {
    fn begin(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::Relaxed);
        Self(flag)
    }
}

impl Drop for Resyncing<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// A configuration with its secret.
struct Saved {
    config: FailoverConfig,
    token: Option<String>,
}

// ---- routes ----

async fn get_status(State(core): State<AppState>) -> Result<Json<FailoverStatus>> {
    let config = core.store.failover_config().await?.config;
    let mode = core.store.node(&core.local_node_id).await?.mode;
    let state = match mode {
        _ if config.main_host_url.is_none() => "hub",
        _ if core.failover.resyncing.load(Ordering::Relaxed) => "resyncing",
        NodeMode::Standalone => "standalone",
        _ => "connected",
    };
    let unsynced_messages = match config.main_host_url {
        Some(_) => core.store.count_unsynced().await?,
        None => 0,
    };
    Ok(Json(FailoverStatus {
        state: state.into(),
        last_contact_at: core.failover.contact.lock().unwrap().last.clone(),
        unsynced_messages,
        main_host_url: config.main_host_url,
        heartbeat_timeout_secs: config.heartbeat_timeout_secs,
        auto_standalone: config.auto_standalone,
    }))
}

async fn put_config(
    State(core): State<AppState>,
    Json(change): Json<UpdateFailoverConfig>,
) -> Result<Json<FailoverConfig>> {
    Ok(Json(configure(&core, change).await?))
}

async fn configure(core: &Core, change: UpdateFailoverConfig) -> Result<FailoverConfig> {
    let before = core.store.failover_config().await?.config;
    let config = core.store.update_failover_config(change).await?;
    let moved = before.main_host_url != config.main_host_url;
    {
        let mut contact = core.failover.contact.lock().unwrap();
        contact.restart();
        if moved {
            contact.last = None;
        }
    }
    if moved || !config.auto_standalone {
        settle(core, &config).await?;
    }
    core.failover.changed.notify_one();
    Ok(config)
}

/// Makes a node the Main Host to fall back from. Nothing is followed when that
/// is this machine, or a server that we have no access to.
pub(crate) async fn follow(core: &Core, node_id: &str) -> Result<()> {
    let node = core.store.node(node_id).await?;
    let token = core.store.node_api_token(node_id).await?;
    let (url, token) = match (node.address, token) {
        (Some(address), Some(token)) if node.id != core.local_node_id => {
            (Some(server_url(&address)?), Some(token))
        }
        _ => (None, None),
    };
    let saved = core.store.failover_config().await?;
    mark_main_host(core, node_id).await?;
    // Starting over would forget when the Main Host last answered.
    if saved.config.main_host_url == url && saved.token == token {
        return Ok(());
    }
    let change = UpdateFailoverConfig {
        main_host_url: Some(url.unwrap_or_default()),
        main_host_token: Some(token.unwrap_or_default()),
        ..Default::default()
    };
    configure(core, change).await?;
    Ok(())
}

/// Every server starts out as its own Main Host; the one it follows is shown
/// as such instead, so that every app shows the same one.
async fn mark_main_host(core: &Core, node_id: &str) -> Result<()> {
    if core.store.mark_main_host(node_id).await? {
        core.emit(ClientEvent::MainHostChanged { node_id: node_id.to_owned() });
    }
    Ok(())
}

/// Marks the Main Host that was followed before this version marked it.
async fn mark_followed(core: &Core) -> Result<()> {
    let nodes = core.store.nodes().await?;
    match main_host(core, &nodes).await? {
        Some(id) => mark_main_host(core, &id).await,
        None => Ok(()),
    }
}

/// The Main Host of the cluster as far as this server knows. Every server is
/// marked as one in its own database until told otherwise, also while it
/// follows another, so the one it follows comes first.
pub(crate) async fn main_host(core: &Core, nodes: &[Node]) -> Result<Option<String>> {
    let saved = core.store.failover_config().await?;
    Ok(find_main_host(&saved, &core.local_node_id, nodes)?.map(|n| n.id.clone()))
}

fn find_main_host<'a>(
    saved: &Saved,
    local_node_id: &str,
    nodes: &'a [Node],
) -> Result<Option<&'a Node>> {
    let Some(url) = &saved.config.main_host_url else {
        return Ok(nodes.iter().find(|n| n.is_main_host));
    };
    let url = server_url(url)?;
    let at_url = |n: &&Node| {
        let address = n.address.as_deref().filter(|_| n.id != local_node_id);
        address.is_some_and(|a| server_url(a).is_ok_and(|a| a == url))
    };
    Ok(nodes.iter().find(at_url))
}

/// Where clients of this machine reach its Main Host. Not `Debug`, as it
/// carries a secret.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct RemoteMainHost {
    pub name: String,
    pub url: String,
    pub token: String,
}

/// The Main Host of the server whose data is in `data_dir`, if that is another
/// machine that we have access to. Only reads the database, which a server may
/// be using: its API never tells the tokens of other servers.
pub async fn remote_main_host(data_dir: &Path) -> anyhow::Result<Option<RemoteMainHost>> {
    let store = Store::new(db::open_read_only(&data_dir.join("kame.db")).await?, data_dir.into());
    let found = find_remote_main_host(&store).await;
    store.db.close().await;
    found.map_err(|error| anyhow::anyhow!(error.message))
}

async fn find_remote_main_host(store: &Store) -> Result<Option<RemoteMainHost>> {
    let local_node_id: String =
        sqlx::query_scalar("SELECT value FROM core_meta WHERE key = 'local_node_id'")
            .fetch_one(&store.db)
            .await?;
    let saved = store.failover_config().await?;
    let nodes = store.nodes().await?;
    let node = find_main_host(&saved, &local_node_id, &nodes)?;
    if node.is_some_and(|n| n.id == local_node_id) {
        return Ok(None);
    }
    let address = saved.config.main_host_url.as_deref().or(node.and_then(|n| n.address.as_deref()));
    let Some(address) = address.filter(|a| !a.trim().is_empty()) else { return Ok(None) };
    let url = server_url(address)?;
    let token = match (saved.token, node) {
        // Belongs to the address it was saved with.
        (Some(token), _) if saved.config.main_host_url.is_some() => Some(token),
        (_, Some(node)) => store.node_api_token(&node.id).await?,
        _ => None,
    };
    let name = node.map_or_else(|| url.clone(), |n| n.name.clone());
    Ok(token.filter(|t| !t.is_empty()).map(|token| RemoteMainHost { name, url, token }))
}

fn server_url(address: &str) -> Result<String> {
    crate::ping::base_url(address).map_err(AppError::bad_request)
}

async fn receive(
    State(core): State<AppState>,
    Json(batch): Json<ResyncBatch>,
) -> Result<Json<ResyncResult>> {
    let source = source_node(&core, &batch).await?;
    if add_projects(&core, &source, batch.projects).await? {
        core.emit(ClientEvent::ProjectsUpdated {});
    }
    let (accepted, new_profiles) =
        core.store.merge_messages(&core.local_node_id, &source, batch.messages).await?;
    let (source, changed) = core.store.heartbeat(&source.id).await?;
    if changed {
        core.emit(ClientEvent::NodeStatus(source.clone()));
    }
    if new_profiles {
        core.emit(ClientEvent::ProfilesUpdated { node_id: source.id.clone() });
    }
    let deleted_projects = core.store.deleted_projects(&source.id).await?;
    Ok(Json(ResyncResult { accepted, deleted_projects }))
}

/// The Main Host deleted projects of this node: removes the copies here.
async fn receive_deleted(
    State(core): State<AppState>,
    Json(body): Json<DeletedProjects>,
) -> Result<StatusCode> {
    remove_local_projects(&core, &body.root_paths).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_local_projects(core: &Core, root_paths: &[String]) -> Result<()> {
    if root_paths.is_empty() {
        return Ok(());
    }
    let mut removed = false;
    for p in core.store.projects().await? {
        if p.node_id == core.local_node_id && root_paths.iter().any(|r| same_path(r, &p.root_path))
        {
            core.store.delete_project(&p.id).await?;
            removed = true;
        }
    }
    if removed {
        core.emit(ClientEvent::ProjectsUpdated {});
    }
    Ok(())
}

/// Tells the node, if it is there, to drop its copy of a project that was
/// deleted here. One that is away learns of it by its next resync.
pub(crate) async fn notify_deleted(core: &Core, node_id: &str, root_path: &str) {
    let result = async {
        let Some(remote) = crate::remote::of(core, node_id).await? else { return Ok(()) };
        let body = DeletedProjects { root_paths: vec![root_path.to_owned()] };
        let request = remote.request(Method::POST, "/failover/deleted-projects").json(&body);
        remote.send(request).await.map(drop)
    };
    if let Err::<(), AppError>(error) = result.await {
        tracing::debug!(node = node_id, error = %error.message, "cannot tell a node of a deleted project");
    }
}

/// Registers the projects of `source` that are not known here. Returns whether
/// there were any.
async fn add_projects(core: &Core, source: &Node, projects: Vec<ResyncProject>) -> Result<bool> {
    if projects.is_empty() {
        return Ok(false);
    }
    let known = core.store.projects().await?;
    let mut added = false;
    for p in projects {
        if known.iter().any(|k| k.node_id == source.id && same_path(&k.root_path, &p.root_path)) {
            continue;
        }
        // Deleted here: only a project made since then may come back.
        if let Some((path, deleted_at)) =
            core.store.deleted_project_at(&source.id, &p.root_path).await?
        {
            if p.created_at.is_empty() || !is_later(&p.created_at, &deleted_at) {
                continue;
            }
            core.store.forget_deleted_project(&source.id, &path).await?;
        }
        let new = CreateProject {
            name: p.name,
            root_path: p.root_path,
            node_id: Some(source.id.clone()),
            kind: Some(p.kind),
            default_branch: p.default_branch,
            ..Default::default()
        };
        match core.store.create_project(new, &core.local_node_id).await {
            Ok(project) => {
                tracing::info!(project = %project.name, node = %source.id, "added a project of a node");
                added = true;
            }
            // Such as one that is there under another spelling of its path.
            Err(error) => {
                tracing::warn!(node = %source.id, error = %error.message, "cannot add a project of a node")
            }
        }
    }
    Ok(added)
}

fn is_later(a: &str, b: &str) -> bool {
    match (DateTime::parse_from_rfc3339(a), DateTime::parse_from_rfc3339(b)) {
        (Ok(a), Ok(b)) => a > b,
        _ => a > b,
    }
}

/// How the apps of this machine reach its Main Host, which they would rather
/// not look up in a database that this server has open: Windows may not let
/// them. Only for those that may use this server anyway.
async fn get_main_host(State(core): State<AppState>) -> Result<Json<Option<RemoteMainHost>>> {
    Ok(Json(find_remote_main_host(&core.store).await?))
}

#[derive(serde::Serialize)]
struct Servers {
    servers: Vec<Server>,
}

/// One that an app can turn to. Without its token, which the app has to have.
#[derive(serde::Serialize)]
struct Server {
    node_id: String,
    name: String,
    url: String,
    is_hub: bool,
    online: bool,
}

/// This server and all others that we have access to, for apps that look for
/// another one when theirs goes away.
async fn get_servers(State(core): State<AppState>) -> Result<Json<Servers>> {
    let nodes = core.store.nodes().await?;
    let hub = main_host(&core, &nodes).await?;
    let bound = core.address();
    // Only apps of this machine can ask then, and use loopback addresses as well.
    // Another machine would find itself there.
    let local = bound.ip().is_loopback();
    let own = if local { bound } else { pair::own_address(bound) };
    let own = server_url(&own.to_string())?;
    let mut servers = Vec::new();
    for node in nodes {
        let is_self = node.id == core.local_node_id;
        let url = if is_self {
            own.clone()
        } else {
            let address = node.address.as_deref().filter(|a| local || !mesh::is_loopback(a));
            let Some(Ok(url)) = address.filter(|_| node.has_api_token).map(server_url) else {
                continue;
            };
            url
        };
        servers.push(Server {
            url,
            is_hub: hub.as_ref() == Some(&node.id),
            online: is_self || node.mode != NodeMode::Offline,
            node_id: node.id,
            name: node.name,
        });
    }
    // In the order to try them.
    servers.sort_by_key(|s| (!s.is_hub, !s.online));
    Ok(Json(Servers { servers }))
}

async fn resync_now(State(core): State<AppState>) -> Result<Json<ResyncResult>> {
    let saved = core.store.failover_config().await?;
    let Some(upstream) = upstream(&core, &saved)? else {
        return Err(AppError::bad_request("Main Host가 설정되어 있지 않습니다."));
    };
    ping(&core, &upstream, MAX_PING).await?;
    let accepted = resync(&core, &upstream).await?;
    google::catch_up(&core).await;
    set_mode(&core, NodeMode::Connected).await?;
    Ok(Json(ResyncResult { accepted, deleted_projects: Vec::new() }))
}

// ---- the node's side ----

/// Watches the Main Host until the returned set is dropped.
pub(crate) fn spawn_failover_monitor(core: AppState) -> JoinSet<()> {
    let mut tasks = JoinSet::new();
    tasks.spawn(monitor(core));
    tasks
}

async fn monitor(core: AppState) {
    let changed = &core.failover.changed;
    core.failover.contact.lock().unwrap().restart();
    if let Err(error) = mark_followed(&core).await {
        tracing::warn!(%error, "cannot mark the Main Host");
    }
    let mut last_problem = None;
    loop {
        // Interrupting a resync is safe, as unconfirmed messages are sent again.
        let beat = tokio::select! {
            beat = beat(&core) => beat,
            () = changed.notified() => continue,
        };
        let (wait, problem) = match beat {
            Ok((wait, problem)) => (wait, problem),
            Err(error) => (Some(RETRY), Some(error)),
        };
        // The same problem is not logged again on every beat.
        let problem = problem.map(|e| e.message);
        if problem != last_problem {
            match &problem {
                Some(error) => tracing::warn!(%error, "Main Host heartbeat failed"),
                None => tracing::info!("Main Host heartbeat is fine"),
            }
            last_problem = problem;
        }
        let paused = (Instant::now(), SystemTime::now());
        tokio::select! {
            () = tokio::time::sleep(wait.unwrap_or_default()), if wait.is_some() => {
                // Only the wall clock goes on during sleep on every platform.
                let slept = paused.0.elapsed().max(paused.1.elapsed().unwrap_or_default());
                after_pause(&core, wait.unwrap_or_default(), slept);
            }
            () = changed.notified() => {}
        }
    }
}

/// After the machine was asleep the network needs a moment, so that the Main
/// Host gets the full timeout again.
fn after_pause(core: &Core, wait: Duration, slept: Duration) {
    if slept > wait + OVERSLEPT {
        tracing::info!(?slept, "woke up, waiting for the Main Host anew");
        core.failover.contact.lock().unwrap().restart();
    }
}

/// One heartbeat. Returns the time until the next one, if there is one, and
/// what is wrong with the Main Host.
async fn beat(core: &Core) -> Result<(Option<Duration>, Option<AppError>)> {
    let saved = core.store.failover_config().await?;
    let config = &saved.config;
    let upstream = match upstream(core, &saved)? {
        Some(upstream) if config.auto_standalone => upstream,
        _ => {
            settle(core, config).await?;
            return Ok((None, None));
        }
    };
    let timeout = Duration::from_secs(config.heartbeat_timeout_secs);
    let was_away = {
        let contact = core.failover.contact.lock().unwrap();
        contact.last.is_none() || contact.failures > 0
    };
    let problem = match ping(core, &upstream, timeout.min(MAX_PING)).await {
        // Also sends what was written while connected. If that fails, a node
        // that works alone goes on doing so.
        Ok(()) => match resync(core, &upstream).await {
            Ok(_) => {
                // Before anything is asked of the Main Host again.
                if was_away || is_standalone(core).await? {
                    google::catch_up(core).await;
                }
                set_mode(core, NodeMode::Connected).await?;
                None
            }
            Err(error) => Some(error),
        },
        Err(error) => {
            let lost = {
                let mut contact = core.failover.contact.lock().unwrap();
                contact.failures = contact.failures.saturating_add(1);
                contact.waiting_since.elapsed() >= timeout && contact.failures >= MIN_FAILURES
            };
            if lost {
                set_mode(core, NodeMode::Standalone).await?;
            }
            Some(error)
        }
    };
    Ok((Some(Duration::from_secs(config.heartbeat_interval_secs)), problem))
}

/// Kept while the address and the token stay the same, so that connections are reused.
fn upstream(core: &Core, saved: &Saved) -> Result<Option<Remote>> {
    let Some(url) = &saved.config.main_host_url else { return Ok(None) };
    let mut kept = core.failover.upstream.lock().unwrap();
    if let Some((_, _, remote)) = kept.as_ref().filter(|(u, t, _)| u == url && *t == saved.token) {
        return Ok(Some(remote.clone()));
    }
    let remote = Remote::connect(String::new(), "Main Host".into(), url, saved.token.clone())?;
    *kept = Some((url.clone(), saved.token.clone(), remote.clone()));
    Ok(Some(remote))
}

/// The Main Host this server follows, if it is another one that we have access to.
pub(crate) async fn followed(core: &Core) -> Result<Option<Remote>> {
    let saved = core.store.failover_config().await?;
    if saved.token.as_deref().is_none_or(str::is_empty) {
        return Ok(None);
    }
    upstream(core, &saved)
}

/// Like [`followed`], but none while this node works alone.
pub(crate) async fn reachable(core: &Core) -> Result<Option<Remote>> {
    match followed(core).await? {
        Some(host) if !is_standalone(core).await? => Ok(Some(host)),
        _ => Ok(None),
    }
}

async fn is_standalone(core: &Core) -> Result<bool> {
    Ok(core.store.node(&core.local_node_id).await?.mode == NodeMode::Standalone)
}

/// Succeeds only if the Main Host accepts our token, as nothing works otherwise.
async fn ping(core: &Core, upstream: &Remote, timeout: Duration) -> Result<()> {
    let reply = upstream.send(upstream.request(Method::GET, "/node").timeout(timeout)).await?;
    if !reply["id"].is_string() {
        return Err(upstream.unrecognized());
    }
    let mut contact = core.failover.contact.lock().unwrap();
    contact.last = Some(now());
    contact.restart();
    Ok(())
}

/// Sends every message the Main Host does not have. Returns how many it took.
async fn resync(core: &Core, upstream: &Remote) -> Result<usize> {
    let _sending = core.failover.sending.lock().await;
    let mut accepted = 0;
    let mut resyncing = None;
    // With the first batch, so that its messages find their projects there.
    let mut projects = unshared_projects(core).await?;
    loop {
        let messages = core.store.unsynced_batch().await?;
        if messages.is_empty() && projects.is_empty() {
            return Ok(accepted);
        }
        resyncing.get_or_insert_with(|| Resyncing::begin(&core.failover.resyncing));
        let ids: Vec<String> = messages.iter().map(|m| m.message.id.clone()).collect();
        let sent: Vec<String> = projects.iter().map(|p| p.id.clone()).collect();
        let batch = ResyncBatch {
            source_node_id: core.local_node_id.clone(),
            source_node: Some(core.store.node(&core.local_node_id).await?),
            messages,
            projects: std::mem::take(&mut projects).into_iter().map(resync_project).collect(),
        };
        let request = upstream.request(Method::POST, "/failover/resync").timeout(BATCH_TIMEOUT);
        let reply = upstream.send(request.json(&batch)).await?;
        let result: ResyncResult =
            serde_json::from_value(reply).map_err(|_| upstream.unrecognized())?;
        core.store.mark_synced(&ids).await?;
        remove_local_projects(core, &result.deleted_projects).await?;
        core.failover.shared_projects.lock().unwrap().extend(sent);
        accepted += result.accepted;
    }
}

/// Projects of this machine that were not sent since this server started.
async fn unshared_projects(core: &Core) -> Result<Vec<Project>> {
    let all = core.store.projects().await?;
    let shared = core.failover.shared_projects.lock().unwrap();
    Ok(all
        .into_iter()
        .filter(|p| p.node_id == core.local_node_id && !shared.contains(&p.id))
        .collect())
}

fn resync_project(project: Project) -> ResyncProject {
    ResyncProject {
        name: project.name,
        root_path: project.root_path,
        kind: project.kind,
        default_branch: project.default_branch,
        created_at: project.created_at,
    }
}

/// The mode of a node that does not (yet) have a reason to work alone.
async fn settle(core: &Core, config: &FailoverConfig) -> Result<()> {
    let local = core.store.node(&core.local_node_id).await?;
    let is_hub = config.main_host_url.is_none() && local.is_main_host;
    set_mode(core, if is_hub { NodeMode::Hub } else { NodeMode::Connected }).await
}

async fn set_mode(core: &Core, mode: NodeMode) -> Result<()> {
    if let Some(node) = core.store.change_mode(&core.local_node_id, mode).await? {
        tracing::info!(%mode, "this node changed its mode");
        core.emit(ClientEvent::NodeStatus(node));
    }
    Ok(())
}

// ---- the Main Host's side ----

/// The node a batch came from. Its id for itself can differ from the one here,
/// or even be ours, so an unknown one is found by name and else registered.
async fn source_node(core: &Core, batch: &ResyncBatch) -> Result<Node> {
    let nodes = core.store.nodes().await?;
    let others = || nodes.iter().filter(|n| n.id != core.local_node_id);
    if let Some(known) = others().find(|n| n.id == batch.source_node_id) {
        return Ok(known.clone());
    }
    let Some(described) = &batch.source_node else {
        return Err(AppError::not_found("node", &batch.source_node_id));
    };
    let name = described.name.trim();
    if let Some(known) = others().find(|n| n.name.to_lowercase() == name.to_lowercase()) {
        return Ok(known.clone());
    }
    let slug = slugify(&batch.source_node_id);
    let free = |id: &String| !id.is_empty() && nodes.iter().all(|n| n.id != *id);
    let mut ids = std::iter::once(slug.clone())
        .chain((2..100).filter(|_| !slug.is_empty()).map(|n| format!("{slug}-{n}")));
    let new = CreateNodeRequest {
        id: Some(ids.find(free).unwrap_or_else(new_id)),
        name: name.to_owned(),
        os: described.os,
        // Where it can be reached from here is only known once it is paired.
        address: String::new(),
        accent_color: None,
        has_gui: Some(described.has_gui),
        api_token: None,
    };
    core.store.create_node(new).await
}

/// In the form the database sorts by.
pub(crate) fn normalized(time: &str) -> Result<String> {
    DateTime::parse_from_rfc3339(time)
        .map(|time| timestamp(time.to_utc()))
        .map_err(|_| AppError::bad_request(format!("not an RFC 3339 time: {time}")))
}

// ---- database ----

/// Sessions another server started here are left out: that server already has
/// its own copy of each of their messages, under different ids. So does the
/// server of an AI that was copied from another one.
const UNSYNCED: &str = "FROM messages m JOIN sessions s ON s.id = m.session_id
    WHERE m.synced_at IS NULL AND s.source <> ?1 AND instr(s.ai_profile_id, ':') = 0";

/// The profile here that another server's copy `node:profile` stands for, and
/// the node it runs on.
async fn copied_profile(
    db: &mut SqliteConnection,
    local_node_id: &str,
    id: &str,
) -> Result<Option<(String, String)>> {
    let id = single_prefixed(id);
    let own = id.split_once(':').filter(|(owner, _)| *owner == local_node_id);
    let id = own.map_or(id, |(_, profile)| profile);
    let found: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT id, default_node_id FROM ai_profiles WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await?;
    Ok(found.map(|(id, node)| (id, node.unwrap_or_else(|| local_node_id.to_owned()))))
}

/// The AI of this machine that `a:b:c` stands for when no node `b` is known here,
/// as `b` then is what `a` calls this machine, or an old name of it.
async fn own_profile(
    db: &mut SqliteConnection,
    local_node_id: &str,
    id: &str,
) -> Result<Option<(String, String)>> {
    let (alias, profile) = single_prefixed(id).split_once(':').unwrap_or_default();
    let found: Option<String> = sqlx::query_scalar(
        "SELECT id FROM ai_profiles WHERE id = ?1 AND coalesce(default_node_id, ?2) = ?2
            AND NOT EXISTS (SELECT 1 FROM nodes WHERE id = ?3)",
    )
    .bind(profile)
    .bind(local_node_id)
    .bind(alias)
    .fetch_optional(db)
    .await?;
    Ok(found.map(|id| (id, local_node_id.to_owned())))
}

/// `a:b:c` was made by copying `b:c` as if it were an AI of `a`.
fn single_prefixed(id: &str) -> &str {
    id.rmatch_indices(':').nth(1).map_or(id, |(at, _)| &id[at + 1..])
}

impl Store {
    async fn failover_config(&self) -> Result<Saved> {
        Ok(sqlx::query("SELECT * FROM failover_config WHERE id = 'default'")
            .try_map(|r: SqliteRow| {
                let token: Option<String> = r.try_get("main_host_token")?;
                let config = FailoverConfig {
                    main_host_url: r.try_get("main_host_url")?,
                    has_main_host_token: token.is_some(),
                    heartbeat_interval_secs: r.try_get("heartbeat_interval_secs")?,
                    heartbeat_timeout_secs: r.try_get("heartbeat_timeout_secs")?,
                    auto_standalone: r.try_get("auto_standalone")?,
                    updated_at: r.try_get("updated_at")?,
                };
                Ok(Saved { config, token })
            })
            .fetch_one(&self.db)
            .await?)
    }

    async fn update_failover_config(&self, change: UpdateFailoverConfig) -> Result<FailoverConfig> {
        let url = change.main_host_url.as_deref().map(node_address).transpose()?;
        let token = change.main_host_token.as_deref().map(api_token).transpose()?;
        let seconds = |value: Option<u64>, field: &str| match value {
            Some(value) if !(1..=3600).contains(&value) => {
                Err(AppError::bad_request(format!("{field} 값은 1에서 3600 사이여야 합니다.")))
            }
            value => Ok(value.map(|v| v as i64)),
        };
        sqlx::query(
            "UPDATE failover_config SET
                main_host_url = iif(?1, ?2, main_host_url),
                main_host_token = iif(?3, ?4, main_host_token),
                heartbeat_interval_secs = coalesce(?5, heartbeat_interval_secs),
                heartbeat_timeout_secs = coalesce(?6, heartbeat_timeout_secs),
                auto_standalone = coalesce(?7, auto_standalone),
                updated_at = ?8
             WHERE id = 'default'",
        )
        .bind(url.is_some())
        .bind(url.flatten())
        .bind(token.is_some())
        .bind(token.flatten())
        .bind(seconds(change.heartbeat_interval_secs, "heartbeat_interval_secs")?)
        .bind(seconds(change.heartbeat_timeout_secs, "heartbeat_timeout_secs")?)
        .bind(change.auto_standalone)
        .bind(now())
        .execute(&self.db)
        .await?;
        Ok(self.failover_config().await?.config)
    }

    /// Returns the node if it was in another mode before.
    async fn change_mode(&self, id: &str, mode: NodeMode) -> Result<Option<Node>> {
        Ok(sqlx::query("UPDATE nodes SET mode = ?1 WHERE id = ?2 AND mode <> ?1 RETURNING *")
            .bind(mode.as_str())
            .bind(id)
            .try_map(node)
            .fetch_optional(&self.db)
            .await?)
    }

    async fn count_unsynced(&self) -> Result<i64> {
        Ok(sqlx::query_scalar(&format!("SELECT COUNT(*) {UNSYNCED}"))
            .bind(SESSION_SOURCE)
            .fetch_one(&self.db)
            .await?)
    }

    /// The oldest messages that are not synced, with what they belong to.
    async fn unsynced_batch(&self) -> Result<Vec<ResyncMessage>> {
        let pending = sqlx::query(&format!("SELECT m.* {UNSYNCED} ORDER BY m.rowid LIMIT ?2"))
            .bind(SESSION_SOURCE)
            .bind(BATCH_MESSAGES)
            .try_map(message)
            .fetch_all(&self.db)
            .await?;
        let mut sessions: HashMap<String, ResyncSession> = HashMap::new();
        let mut batch = Vec::new();
        let mut bytes = 0;
        for message in pending {
            bytes += message.content.len();
            if bytes > BATCH_BYTES && !batch.is_empty() {
                break;
            }
            let session = match sessions.get(&message.session_id) {
                Some(known) => known.clone(),
                None => {
                    let found = self.resync_session(&message.session_id).await?;
                    sessions.insert(message.session_id.clone(), found.clone());
                    found
                }
            };
            batch.push(ResyncMessage { message, session: Some(session) });
        }
        Ok(batch)
    }

    async fn resync_session(&self, id: &str) -> Result<ResyncSession> {
        let session = self.session(id).await?;
        let mut ai_profile = self.profile(&session.ai_profile_id).await?;
        // A path on this machine means nothing to the other one.
        ai_profile.home_dir = None;
        let project_root = match &session.project_id {
            Some(id) => Some(self.project(id).await?.root_path),
            None => None,
        };
        Ok(ResyncSession {
            ai_profile,
            model: session.model,
            source: session.source,
            project_root,
            created_at: session.created_at,
        })
    }

    async fn mark_synced(&self, ids: &[String]) -> Result<()> {
        sqlx::query(
            "UPDATE messages SET synced_at = ? WHERE id IN (SELECT value FROM json_each(?))",
        )
        .bind(now())
        .bind(serde_json::json!(ids).to_string())
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Replaces profiles like `a:b:c`, which earlier versions made when `a` sent
    /// a chat with an AI of `b`, by the ones they stand for.
    pub(crate) async fn merge_double_prefixed_profiles(&self, local_node_id: &str) -> Result<()> {
        let mut tx = self.db.begin().await?;
        let bogus: Vec<String> =
            sqlx::query_scalar("SELECT id FROM ai_profiles WHERE id LIKE '%:%:%' ORDER BY id")
                .fetch_all(&mut *tx)
                .await?;
        for old in bogus {
            let mut target = own_profile(&mut tx, local_node_id, &old).await?;
            if target.is_none() {
                target = copied_profile(&mut tx, local_node_id, &old).await?;
            }
            if target.is_none() {
                // Its history needs a profile, so it gets the id it should have had.
                let (owner, profile) = single_prefixed(&old).split_once(':').unwrap_or_default();
                let id = if owner == local_node_id {
                    profile.to_owned()
                } else {
                    format!("{owner}:{profile}")
                };
                sqlx::query(
                    "INSERT INTO ai_profiles (id, name, color, backend_type, provider, model,
                        default_node_id, voice_id, base_url, role_title)
                     SELECT ?1, name, color, backend_type, provider, model, ?2, voice_id,
                        base_url, role_title
                     FROM ai_profiles WHERE id = ?3 AND EXISTS (SELECT 1 FROM nodes WHERE id = ?2)
                        AND (EXISTS (SELECT 1 FROM sessions WHERE ai_profile_id = ?3)
                            OR EXISTS (SELECT 1 FROM tasks WHERE ai_profile_id = ?3)
                            OR EXISTS (SELECT 1 FROM automations WHERE ai_profile_id = ?3))",
                )
                .bind(id)
                .bind(owner)
                .bind(&old)
                .execute(&mut *tx)
                .await?;
                target = copied_profile(&mut tx, local_node_id, &old).await?;
            }
            if let Some((new, node_id)) = &target {
                // An AI only runs on its own node, so what uses it moves there.
                // Projects belong to a node, so it has to be one of that.
                for (table, more) in [
                    (
                        "sessions",
                        ", remote_session_id = iif(node_id = ?3, remote_session_id, NULL)",
                    ),
                    ("tasks", ""),
                ] {
                    sqlx::query(&format!(
                        "UPDATE {table} SET ai_profile_id = ?2, node_id = ?3,
                            project_id = iif(node_id = ?3, project_id, (SELECT there.id
                                FROM projects here JOIN projects there USING (root_path)
                                WHERE here.id = {table}.project_id AND there.node_id = ?3)),
                            worktree_id = iif(node_id = ?3, worktree_id, NULL){more}
                         WHERE ai_profile_id = ?1"
                    ))
                    .bind(&old)
                    .bind(new)
                    .bind(node_id)
                    .execute(&mut *tx)
                    .await?;
                }
                for table in ["automations", "permission_requests"] {
                    sqlx::query(&format!(
                        "UPDATE {table} SET ai_profile_id = ?2, node_id = ?3
                         WHERE ai_profile_id = ?1"
                    ))
                    .bind(&old)
                    .bind(new)
                    .bind(node_id)
                    .execute(&mut *tx)
                    .await?;
                }
                for (table, column) in [
                    ("projects", "default_ai_profile_id"),
                    ("nodes", "primary_ai_profile_id"),
                    ("workers", "ai_profile_id"),
                    ("token_usage", "ai_profile_id"),
                ] {
                    sqlx::query(&format!("UPDATE {table} SET {column} = ?2 WHERE {column} = ?1"))
                        .bind(&old)
                        .bind(new)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            // Only one of an unknown node can still be in use.
            let deleted = sqlx::query(
                "DELETE FROM ai_profiles WHERE id = ?1
                    AND NOT EXISTS (SELECT 1 FROM sessions WHERE ai_profile_id = ?1)
                    AND NOT EXISTS (SELECT 1 FROM tasks WHERE ai_profile_id = ?1)
                    AND NOT EXISTS (SELECT 1 FROM automations WHERE ai_profile_id = ?1)",
            )
            .bind(&old)
            .execute(&mut *tx)
            .await?;
            if deleted.rows_affected() == 0 {
                tracing::warn!(profile = %old, "kept a duplicate AI, as its node is unknown");
                continue;
            }
            // What was allowed to the duplicate is not passed on to the real AI.
            sqlx::query("DELETE FROM permission_allowlist WHERE ai_profile_id = ?")
                .bind(&old)
                .execute(&mut *tx)
                .await?;
            tracing::info!(profile = %old, "removed a duplicate AI");
        }
        tx.commit().await?;
        Ok(())
    }

    /// Adds the messages that are not here yet, all or none. Returns how many,
    /// and whether they brought new AI profiles. Messages with an AI of a third
    /// server that is not known here are left out.
    async fn merge_messages(
        &self,
        local_node_id: &str,
        source: &Node,
        messages: Vec<ResyncMessage>,
    ) -> Result<(usize, bool)> {
        let (mut accepted, mut new_profiles) = (0, false);
        let mut tx = self.db.begin().await?;
        for ResyncMessage { message: m, session } in messages {
            let created_at = normalized(&m.created_at)?;
            if let Some(s) = session {
                let p = s.ai_profile;
                let target = if is_synced(&p.id) {
                    copied_profile(&mut tx, local_node_id, &p.id).await?
                } else {
                    // The id a sync of the node's profiles gives it, too.
                    let profile_id = format!("{}:{}", source.id, p.id);
                    let added = sqlx::query(
                        "INSERT INTO ai_profiles (id, name, color, backend_type, provider, model,
                            default_node_id, voice_id, base_url, role_title)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT (id) DO NOTHING",
                    )
                    .bind(&profile_id)
                    .bind(&p.name)
                    .bind(color(Some(p.color), "").unwrap_or_else(|_| "#94a3b8".into()))
                    .bind(p.provider.backend_type().as_str())
                    .bind(p.provider.as_str())
                    .bind(&p.model)
                    .bind(&source.id)
                    .bind(&p.voice_id)
                    .bind(&p.base_url)
                    .bind(p.role_title.as_deref().and_then(crate::persona::clean_title))
                    .execute(&mut *tx)
                    .await?;
                    new_profiles |= added.rows_affected() > 0;
                    Some((profile_id, source.id.clone()))
                };
                let Some((profile_id, node_id)) = target else {
                    tracing::debug!(profile = %p.id, "skipped a message of an unknown AI");
                    continue;
                };
                sqlx::query(
                    "INSERT INTO sessions (id, ai_profile_id, node_id, project_id, model, source,
                        created_at, updated_at)
                     VALUES (?1, ?2, ?3,
                        (SELECT id FROM projects WHERE node_id = ?3 AND root_path = ?4),
                        ?5, ?6, ?7, ?7)
                     ON CONFLICT (id) DO NOTHING",
                )
                .bind(&m.session_id)
                .bind(&profile_id)
                .bind(&node_id)
                .bind(s.project_root)
                .bind(s.model)
                .bind(s.source)
                .bind(normalized(&s.created_at)?)
                .execute(&mut *tx)
                .await?;
            }
            // Marked as synced, so that two servers never send it back and forth.
            let added = sqlx::query(
                "INSERT INTO messages (id, session_id, role, content, input_modality,
                    attachments_json, synced_at, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT (id) DO NOTHING",
            )
            .bind(&m.id)
            .bind(&m.session_id)
            .bind(m.role.as_str())
            .bind(&m.content)
            .bind(m.input_modality.as_str())
            .bind(attachments_json(&m.attachments))
            .bind(now())
            .bind(&created_at)
            .execute(&mut *tx)
            .await?;
            if added.rows_affected() > 0 {
                accepted += 1;
                // An agent CLI does not have the message in its own session.
                sqlx::query(
                    "UPDATE sessions SET updated_at = max(updated_at, ?), cli_session_id = NULL
                     WHERE id = ?",
                )
                .bind(&created_at)
                .bind(&m.session_id)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok((accepted, new_profiles))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kame_ai::AiConfig;

    /// A node whose Main Host does not answer, and never did within the timeout.
    async fn abandoned(dir: &Path) -> AppState {
        let ai = AiConfig { secrets: Default::default(), pricing: Default::default() };
        let core = Core::open(dir, "t".into(), Box::new(ai)).await.unwrap();
        let change = UpdateFailoverConfig {
            main_host_url: Some("http://127.0.0.1:1".into()),
            main_host_token: Some("secret".into()),
            heartbeat_timeout_secs: Some(1),
            ..Default::default()
        };
        configure(&core, change).await.unwrap();
        wait_out(&core);
        core
    }

    fn wait_out(core: &Core) {
        let past = Instant::now().checked_sub(Duration::from_secs(2)).unwrap();
        core.failover.contact.lock().unwrap().waiting_since = past;
    }

    async fn mode_after_beat(core: &Core) -> NodeMode {
        assert!(beat(core).await.unwrap().1.is_some());
        core.store.node(&core.local_node_id).await.unwrap().mode
    }

    #[tokio::test]
    async fn one_failed_heartbeat_is_not_enough_to_work_alone() {
        let dir = tempfile::tempdir().unwrap();
        let core = abandoned(dir.path()).await;
        assert_eq!(mode_after_beat(&core).await, NodeMode::Connected);
        assert_eq!(mode_after_beat(&core).await, NodeMode::Standalone);
    }

    #[tokio::test]
    async fn waking_up_starts_the_wait_anew() {
        let dir = tempfile::tempdir().unwrap();
        let core = abandoned(dir.path()).await;
        let wait = Duration::from_secs(3);
        assert_eq!(mode_after_beat(&core).await, NodeMode::Connected);
        after_pause(&core, wait, wait + OVERSLEPT);
        assert_eq!(core.failover.contact.lock().unwrap().failures, 1);
        after_pause(&core, wait, Duration::from_secs(3600));
        // Neither the time nor the failures from before count any more.
        assert!(core.failover.contact.lock().unwrap().waiting_since.elapsed() < wait);
        wait_out(&core);
        assert_eq!(mode_after_beat(&core).await, NodeMode::Connected);
        assert_eq!(mode_after_beat(&core).await, NodeMode::Standalone);
    }

    #[tokio::test]
    async fn the_upstream_is_kept_until_its_address_or_token_changes() {
        let dir = tempfile::tempdir().unwrap();
        let core = abandoned(dir.path()).await;
        let mut saved = core.store.failover_config().await.unwrap();
        let marker = Remote::connect("kept".into(), String::new(), "http://127.0.0.1:1", None);
        upstream(&core, &saved).unwrap().unwrap();
        core.failover.upstream.lock().unwrap().as_mut().unwrap().2 = marker.unwrap();
        assert_eq!(upstream(&core, &saved).unwrap().unwrap().node_id(), "kept");
        saved.token = Some("other".into());
        assert_eq!(upstream(&core, &saved).unwrap().unwrap().node_id(), "");
    }
}
