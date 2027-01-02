//! Workers: AIs that work on a prompt in the background, several at a time.
//! Each one is a chat of its own, with a card on the task board.

use crate::{
    chat,
    error::{AppError, Result},
    permissions, push,
    remote::Remote,
    settings,
    store::{effort_level, is_synced, new_id, non_empty, now, required},
    tasks, worktrees, AppState, Core, Store,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use futures::future::join_all;
use kame_node::{FinishedWork, ProjectRoot};
use kame_protocol::*;
use reqwest::Method;
use serde::de::DeserializeOwned;
use sqlx::{sqlite::SqliteRow, Row};
use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
    time::Duration,
};
use tokio::sync::{oneshot, watch};

const MAX_TITLE_CHARS: usize = 80;
/// Messages of its chat that the activity of a worker shows.
const MAX_ACTIVITY_MESSAGES: i64 = 200;
/// How much of a worker's answer the notice of its end repeats.
const MAX_NOTICE_BYTES: usize = 2000;
/// Marks a request already forwarded from another server, preventing recursion.
pub(crate) const FORWARDED: &str = "x-kame-forwarded";
/// Keeps an unreachable peer from stalling the worker list.
pub(crate) const REMOTE_TIMEOUT: Duration = Duration::from_secs(3);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/workers", get(list_workers).post(spawn_worker))
        .route("/workers/{id}", get(get_worker))
        .route("/workers/{id}/activity", get(get_activity))
        .route("/workers/{id}/cancel", post(cancel_worker))
}

#[derive(Default)]
pub(crate) struct Workers {
    running: Mutex<HashMap<String, Handle>>,
    /// Held while worktrees are changed, as git cannot make two at once.
    pub(crate) worktrees: tokio::sync::Mutex<()>,
}

impl Workers {
    pub fn running_count(&self) -> usize {
        self.running.lock().unwrap().len()
    }
}

/// What others can do about a running worker.
struct Handle {
    /// `None` once it was used.
    cancel: Option<oneshot::Sender<()>>,
    /// Closed when the worker has ended and its result is saved.
    done: watch::Receiver<()>,
}

/// How a worker ended.
enum Outcome {
    Done(String),
    Failed(String),
    Canceled,
}

// ---- storage ----

fn worker(r: SqliteRow) -> sqlx::Result<WorkerInfo> {
    Ok(WorkerInfo {
        id: r.try_get("id")?,
        title: r.try_get("title")?,
        status: r.try_get("status")?,
        node_id: r.try_get("node_id")?,
        ai_profile_id: r.try_get("ai_profile_id")?,
        project_id: r.try_get("project_id")?,
        worktree_path: r.try_get("worktree_path")?,
        session_id: r.try_get("session_id")?,
        notify_session_id: r.try_get("notify_session_id")?,
        output: r.try_get("output")?,
        error: r.try_get("error")?,
        started_at: r.try_get("started_at")?,
        finished_at: r.try_get("finished_at")?,
    })
}

pub(crate) async fn find(store: &Store, id: &str) -> Result<WorkerInfo> {
    sqlx::query("SELECT * FROM workers WHERE id = ?")
        .bind(id)
        .try_map(worker)
        .fetch_optional(&store.db)
        .await?
        .ok_or_else(|| AppError::not_found("worker", id))
}

async fn insert(store: &Store, new: &WorkerInfo) -> Result<()> {
    sqlx::query(
        "INSERT INTO workers (id, title, status, node_id, ai_profile_id, project_id,
            worktree_path, session_id, notify_session_id, started_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&new.id)
    .bind(&new.title)
    .bind(&new.status)
    .bind(&new.node_id)
    .bind(&new.ai_profile_id)
    .bind(&new.project_id)
    .bind(&new.worktree_path)
    .bind(&new.session_id)
    .bind(&new.notify_session_id)
    .bind(&new.started_at)
    .execute(&store.db)
    .await?;
    Ok(())
}

/// Workers cannot survive the process they ran in.
pub(crate) async fn fail_interrupted(store: &Store) -> Result<()> {
    let running = sqlx::query("SELECT * FROM workers WHERE status = 'running'");
    for worker in running.try_map(worker).fetch_all(&store.db).await? {
        let outcome = Outcome::Failed("interrupted, as kame-core was stopped".into());
        finish(store, &worker.id, outcome).await?;
    }
    Ok(())
}

/// Saves the result. Returns the worker's card, unless somebody deleted it.
async fn finish(store: &Store, id: &str, outcome: Outcome) -> Result<Option<TaskItem>> {
    let (status, task_status, output, error) = match outcome {
        Outcome::Done(output) => ("done", TaskStatus::Done, Some(output), None),
        Outcome::Failed(error) => ("failed", TaskStatus::Failed, None, Some(error)),
        // The board has no column for these.
        Outcome::Canceled => ("canceled", TaskStatus::Failed, None, Some("canceled".to_owned())),
    };
    sqlx::query(
        "UPDATE workers SET status = ?, output = ?, error = ?, finished_at = ? WHERE id = ?",
    )
    .bind(status)
    .bind(&output)
    .bind(&error)
    .bind(now())
    .bind(id)
    .execute(&store.db)
    .await?;
    tasks::finish(store, id, task_status, output.or(error).as_deref()).await
}

// ---- choosing where and who ----

/// The AI of `node` that `wanted` means, or else its main one.
pub(crate) fn pick_ai<'a>(
    node: &Node,
    profiles: &'a [AiProfile],
    wanted: Option<&str>,
) -> Result<&'a AiProfile> {
    // Profiles without a node run on the Main Host.
    let own: Vec<_> = profiles
        .iter()
        .filter(|p| p.default_node_id.as_ref().map_or(node.is_main_host, |id| *id == node.id))
        .collect();
    let find = |test: &dyn Fn(&AiProfile) -> bool| own.iter().copied().find(|p| test(p));
    let found = match wanted {
        Some(wanted) => {
            let wanted = wanted.to_lowercase();
            let (full_id, cli) = (format!("{}:{wanted}", node.id), format!("{wanted}-cli"));
            find(&|p| p.id == wanted || p.id == full_id)
                .or_else(|| find(&|p| p.name.to_lowercase() == wanted))
                // A renamed `Claude` is still what people mean by `claude`.
                .or_else(|| find(&|p| [&wanted, &cli].iter().any(|w| *w == p.provider.as_str())))
        }
        None => find(&|p| Some(&p.id) == node.primary_ai_profile_id.as_ref())
            .or_else(|| own.first().copied()),
    };
    found.ok_or_else(|| {
        let ids: Vec<_> = own.iter().map(|p| p.id.as_str()).collect();
        let message = match wanted {
            _ if own.is_empty() => format!("no AI of `{}` is known", node.name),
            Some(wanted) => {
                format!("`{}` has no AI `{wanted}`; it has {}", node.name, ids.join(", "))
            }
            None => format!("`{}` has no main AI", node.name),
        };
        AppError::new(StatusCode::NOT_FOUND, message)
    })
}

fn title_of(title: Option<String>, prompt: &str) -> String {
    let title = title.unwrap_or_else(|| prompt.trim().lines().next().unwrap_or_default().into());
    title.trim().chars().take(MAX_TITLE_CHARS).collect()
}

/// Branches of worktrees that workers make, which are cleaned up after them.
const WORKER_BRANCH: &str = "kame-worker/";

/// The worktree called `name` of a project on this machine, made on first use.
async fn worktree(
    core: &Core,
    project: Option<&Project>,
    name: &str,
    base: Option<&str>,
) -> Result<Worktree> {
    let project = project
        .ok_or_else(|| AppError::bad_request("a worktree needs a project to make it from"))?;
    if project.node_id != core.local_node_id {
        return Err(AppError::bad_request(
            "worktrees can only be made for projects on this machine",
        ));
    }
    let root = ProjectRoot::open(&project.root_path)?;
    let _making = core.workers.worktrees.lock().await;
    let (path, branch) = root.add_worktree(name, base).await?;
    let made = core.store.register_worktree(&project.id, path.as_str(), &branch).await?;
    worktrees::announce(core, &project.id);
    Ok(made)
}

/// An existing workspace of the project, such as the one the caller works in.
async fn existing_worktree(core: &Core, project: Option<&Project>, id: &str) -> Result<Worktree> {
    let worktree = core.store.worktree(id).await?;
    if project.is_none_or(|p| p.id != worktree.project_id) {
        return Err(AppError::bad_request("the worktree belongs to another project"));
    }
    Ok(worktree)
}

/// Removes the worktree that a worker made once it has ended, so that only the
/// branch is left with what it committed. The branch goes too if it holds nothing
/// new. Kept while it has uncommitted changes or somebody else works in it.
///
/// With `merge` (the base branch and the commit message) the work is committed and
/// merged into the base first, if that is safe. Returns what to tell about it.
async fn clean_up(
    core: &Core,
    worker_id: &str,
    worktree: &Worktree,
    merge: Option<(&str, &str)>,
) -> Result<Option<String>> {
    if !worktree.branch.starts_with(WORKER_BRANCH) {
        return Ok(None);
    }
    let project = core.store.project(&worktree.project_id).await?;
    let _changing = core.workers.worktrees.lock().await;
    let others: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workers WHERE status = 'running' AND worktree_path = ? AND id != ?",
    )
    .bind(&worktree.path)
    .bind(worker_id)
    .fetch_one(&core.store.db)
    .await?;
    let sessions = core.store.worktree_session_ids(&worktree.id).await?;
    if others > 0 || chat::any_busy(core, &sessions) {
        return Ok(None);
    }
    let (root, path) = (project.root_path.as_ref(), worktree.path.as_ref());
    let branch = &worktree.branch;
    let mut note = format!(
        "(Its worktree was removed. What it committed is on branch `{branch}`, \
         unless that held nothing new.)"
    );
    if let Some((base, title)) = merge {
        match kame_node::merge_finished_worktree(root, path, branch, base, title).await {
            Ok(FinishedWork::Merged { target }) => {
                note = format!("(Its changes were merged into `{target}`; its worktree and branch `{branch}` were removed.)");
            }
            Ok(FinishedWork::Kept { reason }) => {
                note = format!("(Kept branch `{branch}` for a manual merge into `{base}`: {reason}.)");
            }
            Err(error) => {
                tracing::warn!(%error, worker_id, "cannot merge the work of a worker");
                note = format!("(Kept branch `{branch}` for a manual merge into `{base}`: {error}.)");
            }
        }
    }
    let changes = match ProjectRoot::open(&worktree.path) {
        Ok(checkout) => checkout.count_changes().await.unwrap_or(1),
        Err(_) => 0,
    };
    if changes > 0 {
        return Ok(None);
    }
    kame_node::remove_worktree(root, path, Some(branch), true).await?;
    core.store.delete_worktree(&worktree.id).await?;
    worktrees::announce(core, &project.id);
    Ok(Some(note))
}

// ---- handlers ----

/// Remote peers whose workers may be shown or canceled from this server.
pub(crate) async fn reachable_peers(core: &Core) -> Result<Vec<Node>> {
    Ok(core
        .store
        .nodes()
        .await?
        .into_iter()
        .filter(|n| n.id != core.local_node_id && n.mode != NodeMode::Offline && n.address.is_some())
        .collect())
}

/// Maps a remote node's project ids to this server's ids for the same `(node_id, root_path)`.
pub(crate) fn project_map(local: &[Project], node_id: &str, remote: &[Project]) -> HashMap<String, String> {
    let by_path: HashMap<&str, &str> = local
        .iter()
        .filter(|p| p.node_id == node_id)
        .map(|p| (p.root_path.as_str(), p.id.as_str()))
        .collect();
    remote
        .iter()
        .filter_map(|p| by_path.get(p.root_path.as_str()).map(|id| (p.id.clone(), (*id).to_owned())))
        .collect()
}

/// Rewrites a worker reported by `node_id` so its node, project and AI profile match
/// this server. `own_id` is what the node calls itself.
pub(crate) fn map_remote_worker(
    mut worker: WorkerInfo,
    node_id: &str,
    own_id: Option<&str>,
    projects: &HashMap<String, String>,
) -> WorkerInfo {
    if own_id == Some(worker.node_id.as_str()) {
        worker.node_id = node_id.to_owned();
    }
    if let Some(id) = worker.project_id.as_deref().and_then(|id| projects.get(id)) {
        worker.project_id = Some(id.clone());
    }
    if !worker.ai_profile_id.contains(':') {
        worker.ai_profile_id = format!("{node_id}:{}", worker.ai_profile_id);
    }
    worker
}

async fn fetch_remote_workers(core: &Core, node: &Node, local_projects: &[Project]) -> Vec<WorkerInfo> {
    let Ok(remote) = Remote::open(core, node).await else { return Vec::new() };
    let get = |path: &str| {
        remote.send(remote.request(Method::GET, path).header(FORWARDED, "1").timeout(REMOTE_TIMEOUT))
    };
    let (workers, projects, own) =
        tokio::join!(get("/workers"), get("/projects"), get("/node"));
    let Ok(workers): Result<Vec<WorkerInfo>> = workers.and_then(|v| remote.decode(v)) else {
        return Vec::new();
    };
    let remote_projects: Vec<Project> =
        projects.and_then(|v| remote.decode(v)).unwrap_or_default();
    let projects = project_map(local_projects, &node.id, &remote_projects);
    let own: Option<Node> = own.and_then(|v| remote.decode(v)).ok();
    let own_id = own.as_ref().map(|n| n.id.as_str());
    workers.into_iter().map(|w| map_remote_worker(w, &node.id, own_id, &projects)).collect()
}

/// An answer of a peer about one of its workers.
trait AboutWorker: DeserializeOwned {
    fn worker(&mut self) -> &mut WorkerInfo;
}

impl AboutWorker for WorkerInfo {
    fn worker(&mut self) -> &mut WorkerInfo {
        self
    }
}

impl AboutWorker for WorkerActivity {
    fn worker(&mut self) -> &mut WorkerInfo {
        &mut self.worker
    }
}

/// Finds, looks into or cancels a worker on one of the connected peers.
async fn remote_worker_request<T: AboutWorker>(
    core: &Core,
    id: &str,
    method: Method,
    path: &str,
) -> Option<T> {
    let peers = reachable_peers(core).await.ok()?;
    let local_projects = core.store.projects().await.ok()?;
    for node in peers {
        let Ok(remote) = Remote::open(core, &node).await else { continue };
        let req = remote.request(method.clone(), path).header(FORWARDED, "1").timeout(REMOTE_TIMEOUT);
        let Ok(value) = remote.send(req).await else { continue };
        let Ok(mut answer): Result<T> = remote.decode(value) else { continue };
        if answer.worker().id != id {
            continue;
        }
        let remote_projects: Vec<Project> = remote
            .send(remote.request(Method::GET, "/projects").header(FORWARDED, "1").timeout(REMOTE_TIMEOUT))
            .await
            .and_then(|v| remote.decode(v))
            .unwrap_or_default();
        let projects = project_map(&local_projects, &node.id, &remote_projects);
        let own: Option<Node> = remote
            .send(remote.request(Method::GET, "/node").header(FORWARDED, "1").timeout(REMOTE_TIMEOUT))
            .await
            .and_then(|v| remote.decode(v))
            .ok();
        let own_id = own.as_ref().map(|n| n.id.as_str());
        let worker = answer.worker();
        *worker = map_remote_worker(worker.clone(), &node.id, own_id, &projects);
        return Some(answer);
    }
    None
}

/// Merges local workers with peer workers, keeping local rows on id conflicts, newest first.
fn merge_workers(local: Vec<WorkerInfo>, remote: Vec<WorkerInfo>) -> Vec<WorkerInfo> {
    let mut seen: HashSet<String> = local.iter().map(|w| w.id.clone()).collect();
    let mut all = local;
    for worker in remote {
        if seen.insert(worker.id.clone()) {
            all.push(worker);
        }
    }
    all.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    all
}

/// Those started by this server, newest first.
pub(crate) async fn list_local(store: &Store) -> Result<Vec<WorkerInfo>> {
    let query = sqlx::query("SELECT * FROM workers ORDER BY started_at DESC, rowid DESC");
    Ok(query.try_map(worker).fetch_all(&store.db).await?)
}

/// Newest first, including workers started directly on connected peers.
pub(crate) async fn list_all(core: &Core) -> Result<Vec<WorkerInfo>> {
    let local = list_local(&core.store).await?;
    let peers = reachable_peers(core).await.unwrap_or_default();
    if peers.is_empty() {
        return Ok(local);
    }
    let projects = core.store.projects().await.unwrap_or_default();
    let fetches = peers.iter().map(|node| fetch_remote_workers(core, node, &projects));
    let remote = join_all(fetches).await.into_iter().flatten().collect();
    Ok(merge_workers(local, remote))
}

/// The worker on this server, or else on a connected peer.
pub(crate) async fn find_any(core: &Core, id: &str) -> Result<WorkerInfo> {
    match find(&core.store, id).await {
        Err(err) if err.status == StatusCode::NOT_FOUND => {
            remote_worker_request(core, id, Method::GET, &format!("/workers/{id}")).await.ok_or(err)
        }
        found => found,
    }
}

/// Stops a worker of this server and returns it once it has stopped. One that
/// has ended stays as it is.
async fn cancel_local(core: &Core, id: &str) -> Result<WorkerInfo> {
    let handle = core.workers.running.lock().unwrap().get_mut(id).map(|handle| {
        if let Some(cancel) = handle.cancel.take() {
            // Fails if the worker is just about to end by itself.
            let _ = cancel.send(());
        }
        handle.done.clone()
    });
    if let Some(mut done) = handle {
        let _ = done.changed().await;
    }
    find(&core.store, id).await
}

/// Like [`cancel_local`], also for a worker on a connected peer.
pub(crate) async fn cancel_any(core: &Core, id: &str) -> Result<WorkerInfo> {
    match cancel_local(core, id).await {
        Err(err) if err.status == StatusCode::NOT_FOUND => {
            let path = format!("/workers/{id}/cancel");
            remote_worker_request(core, id, Method::POST, &path).await.ok_or(err)
        }
        canceled => canceled,
    }
}

/// Newest first. When not forwarded, also gathers workers started directly on connected peers.
async fn list_workers(
    State(core): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<WorkerInfo>>> {
    if headers.contains_key(FORWARDED) {
        return Ok(Json(list_local(&core.store).await?));
    }
    Ok(Json(list_all(&core).await?))
}

async fn get_worker(
    State(core): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<WorkerInfo>> {
    if headers.contains_key(FORWARDED) {
        return Ok(Json(find(&core.store, &id).await?));
    }
    Ok(Json(find_any(&core, &id).await?))
}

/// What a worker of this server has done so far.
async fn local_activity(core: &Core, id: &str) -> Result<WorkerActivity> {
    // Read first: once it has ended, all of its messages are saved.
    let worker = find(&core.store, id).await?;
    let Some(session_id) = worker.session_id.clone() else {
        return Ok(WorkerActivity {
            worker,
            messages: Vec::new(),
            partial: None,
            permissions: Vec::new(),
        });
    };
    let messages = core.store.messages(&session_id, MAX_ACTIVITY_MESSAGES).await?;
    let partial = (worker.status == "running")
        .then(|| chat::active_partial(core, &session_id))
        .flatten()
        .filter(|text| !text.is_empty());
    let permissions = permissions::pending(&core.store, &session_id).await?;
    Ok(WorkerActivity { worker, messages, partial, permissions })
}

/// Also for a worker on a connected peer.
async fn get_activity(
    State(core): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<WorkerActivity>> {
    let activity = match local_activity(&core, &id).await {
        Err(err) if err.status == StatusCode::NOT_FOUND && !headers.contains_key(FORWARDED) => {
            let path = format!("/workers/{id}/activity");
            remote_worker_request(&core, &id, Method::GET, &path).await.ok_or(err)?
        }
        found => found?,
    };
    Ok(Json(activity))
}

async fn spawn_worker(
    State(core): State<AppState>,
    Json(new): Json<SpawnWorkerRequest>,
) -> Result<(StatusCode, Json<WorkerInfo>)> {
    Ok((StatusCode::CREATED, Json(spawn(&core, new).await?)))
}

/// Starts a worker and leaves it to itself.
pub(crate) async fn spawn(core: &AppState, new: SpawnWorkerRequest) -> Result<WorkerInfo> {
    required(&new.prompt, "prompt")?;
    let effort = effort_level(new.effort)?;
    let store = &core.store;
    let project = match non_empty(new.project_id) {
        Some(id) => Some(store.project(&id).await?),
        None => None,
    };
    let profiles = store.profiles().await?;
    let wanted = non_empty(new.ai_profile_id).map(|ai| ai.trim().to_owned());
    // The full id of another machine's AI says where it runs.
    let synced = wanted.as_ref().filter(|id| is_synced(id)).and_then(|id| {
        profiles.iter().find(|p| p.id.eq_ignore_ascii_case(id))?.default_node_id.clone()
    });
    let node_id = non_empty(new.node_id).or(synced).or(project.as_ref().map(|p| p.node_id.clone()));
    let node_id = match node_id {
        Some(id) => id,
        None => store.main_host_id().await?,
    };
    let node = store.node(&node_id).await?;
    let worktree_name = non_empty(new.worktree_name);
    let worktree_id = non_empty(new.worktree_id);
    if (worktree_name.is_some() || worktree_id.is_some())
        && project.as_ref().is_some_and(|p| p.node_id != node.id)
    {
        return Err(AppError::bad_request("the project is on a different node"));
    }
    let profile = pick_ai(&node, &profiles, wanted.as_deref())?;
    if node.id == core.local_node_id {
        settings::ensure_provider_ready(core, profile).await?;
    }
    let base = non_empty(new.base_branch);
    let (worktree, own) = match (worktree_name, worktree_id) {
        (Some(name), _) => {
            (Some(worktree(core, project.as_ref(), &name, base.as_deref()).await?), true)
        }
        (None, Some(id)) => (Some(existing_worktree(core, project.as_ref(), &id).await?), false),
        (None, None) => (None, false),
    };
    // What its work is merged into: where the project is now, unless told otherwise.
    let base = match (&worktree, own, base) {
        (Some(_), true, Some(base)) => Some(base),
        (Some(_), true, None) => match project.as_ref().map(|p| ProjectRoot::open(&p.root_path)) {
            Some(Ok(root)) => root.current_branch().await,
            _ => None,
        },
        _ => None,
    };
    let made = worktree.clone().filter(|_| own).map(|w| (w, base));

    let same_node_project = project.as_ref().filter(|p| p.node_id == node.id);
    let session = CreateSession {
        ai_profile_id: profile.id.clone(),
        // Only attach the project to the worker's own session when it runs on the
        // project's node, so chat does not try to cd into another machine's path.
        project_id: same_node_project.map(|p| p.id.clone()),
        worktree_id: worktree.as_ref().map(|w| w.id.clone()),
        node_id: Some(node.id.clone()),
        source: Some("worker".into()),
    };
    let session = store.create_session(session).await?;
    let model = non_empty(new.model);
    if model.is_some() || effort.is_some() {
        let change = SwitchModel { ai_profile_id: None, model, effort };
        store.switch_model(&session.id, change).await?;
    }

    let at = now();
    let worker = WorkerInfo {
        id: new_id(),
        title: title_of(non_empty(new.title), &new.prompt),
        status: "running".into(),
        node_id: node.id,
        ai_profile_id: profile.id.clone(),
        project_id: project.as_ref().map(|p| p.id.clone()),
        worktree_path: worktree.map(|w| w.path),
        session_id: Some(session.id.clone()),
        notify_session_id: non_empty(new.notify_session_id),
        output: None,
        error: None,
        started_at: at.clone(),
        finished_at: None,
    };
    let task = TaskItem {
        id: worker.id.clone(),
        title: worker.title.clone(),
        prompt: new.prompt.clone(),
        status: TaskStatus::Running,
        node_id: worker.node_id.clone(),
        ai_profile_id: Some(worker.ai_profile_id.clone()),
        project_id: worker.project_id.clone(),
        summary: None,
        created_at: at.clone(),
        started_at: Some(at),
        finished_at: None,
    };
    tasks::save(store, &task).await?;
    insert(store, &worker).await?;
    // Announced first, as it may end at once.
    core.emit(ClientEvent::TaskStatus(task));
    core.emit(ClientEvent::WorkerUpdated(worker.clone()));
    let notify = worker.notify_session_id.clone();
    start(core, &worker.id, session.id, new.prompt, worker.title.clone(), made, notify);
    Ok(worker)
}

/// Leaves the worker to itself, with a handle to cancel it. The worktree it made
/// for itself is removed when it ends.
fn start(
    core: &AppState,
    id: &str,
    session_id: String,
    prompt: String,
    title: String,
    made: Option<(Worktree, Option<String>)>,
    notify_session_id: Option<String>,
) {
    let (cancel, canceled) = oneshot::channel();
    let (finished, done) = watch::channel(());
    let handle = Handle { cancel: Some(cancel), done };
    core.workers.running.lock().unwrap().insert(id.to_owned(), handle);
    let (core, id) = (core.clone(), id.to_owned());
    tokio::spawn(async move {
        let outcome = work(&core, session_id.clone(), prompt, canceled).await;
        if let Err(error) = permissions::close(&core, &session_id).await {
            tracing::warn!(%error, id, "cannot close the permission requests of a worker");
        }
        let succeeded = matches!(outcome, Outcome::Done(_));
        match finish(&core.store, &id, outcome).await {
            Ok(Some(task)) => core.emit(ClientEvent::TaskStatus(task)),
            Ok(None) => {}
            Err(error) => tracing::error!(%error, id, "cannot record the end of a worker"),
        }
        // Once it has ended, so that of two in one worktree the last one cleans up.
        if let Some((worktree, base)) = made {
            let merge = base.as_deref().filter(|_| succeeded).map(|base| (base, title.as_str()));
            match clean_up(&core, &id, &worktree, merge).await {
                Ok(Some(note)) => {
                    let note = format!("\n\n{note}");
                    let query = "UPDATE workers SET output = output || ? WHERE id = ? AND output IS NOT NULL";
                    if let Err(error) =
                        sqlx::query(query).bind(note).bind(&id).execute(&core.store.db).await
                    {
                        tracing::warn!(%error, id, "cannot note the removal of a worktree");
                    }
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, id, "cannot remove the worktree of a worker"),
            }
        }
        match find(&core.store, &id).await {
            Ok(worker) => {
                push::worker_ended(&core, &worker);
                core.emit(ClientEvent::WorkerUpdated(worker));
            }
            Err(error) => tracing::error!(%error, id, "cannot announce the end of a worker"),
        }
        core.workers.running.lock().unwrap().remove(&id);
        drop(finished);
        // Last, as a peer may be slow to answer.
        if let Some(session_id) = notify_session_id {
            notify_parent(&core, &id, &session_id).await;
        }
    });
}

/// Tells the chat that started a worker how it ended. A busy one is left alone, as
/// its AI is likely waiting for the worker.
async fn notify_parent(core: &Core, id: &str, session_id: &str) {
    if chat::busy_info(core, session_id).is_some() {
        return;
    }
    let notified = match find(&core.store, id).await {
        Ok(worker) => {
            chat::notify_session(core, session_id, &completion_notice(&worker), false).await
        }
        Err(error) => Err(error),
    };
    if let Err(error) = notified {
        tracing::warn!(%error, id, session_id, "cannot tell a chat that its worker has ended");
    }
}

fn completion_notice(worker: &WorkerInfo) -> String {
    let status = match worker.status.as_str() {
        "done" => "완료",
        "canceled" => "취소",
        _ => "실패",
    };
    let mut notice = format!("워커 작업 {status}: {}", worker.title);
    let detail = match worker.status.as_str() {
        "canceled" => None,
        _ => worker.output.as_deref().or(worker.error.as_deref()),
    };
    if let Some(detail) = detail.map(str::trim).filter(|d| !d.is_empty()) {
        notice.push_str("\n\n");
        notice.push_str(&kame_ai::truncate_middle(detail.to_owned(), MAX_NOTICE_BYTES));
    }
    notice
}

/// The chat announces the activity of its node, and reaches other machines.
async fn work(
    core: &AppState,
    session_id: String,
    prompt: String,
    canceled: oneshot::Receiver<()>,
) -> Outcome {
    let reply = tokio::select! {
        biased;
        Ok(()) = canceled => None,
        reply = chat::send(core.clone(), session_id.clone(), prompt, Vec::new()) => Some(reply),
    };
    match reply {
        Some(Ok(reply)) => Outcome::Done(reply.assistant_message.content),
        // Somebody stopped the reply in the worker's chat.
        Some(Err(error)) if error.status == chat::canceled().status => Outcome::Canceled,
        Some(Err(error)) => Outcome::Failed(error.message),
        None => {
            // A turn that has begun goes on without us, so it is stopped as well.
            if let Err(error) = chat::cancel(core, &session_id).await {
                tracing::warn!(%error, session_id, "cannot stop the chat of a worker");
            }
            Outcome::Canceled
        }
    }
}

/// Returns the worker once it has stopped. One that has ended stays as it is.
async fn cancel_worker(
    State(core): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<WorkerInfo>> {
    if headers.contains_key(FORWARDED) {
        return Ok(Json(cancel_local(&core, &id).await?));
    }
    Ok(Json(cancel_any(&core, &id).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ais_are_found_by_id_name_or_provider() {
        let node: Node = serde_json::from_value(json!({
            "id": "nas", "name": "NAS", "os": "linux", "is_main_host": false,
            "mode": "connected", "accent_color": "#fff", "address": null, "last_seen_at": null,
            "primary_ai_profile_id": "nas:antigravity",
        }))
        .unwrap();
        let profile = |id: &str, name: &str, provider: &str, node: Option<&str>| -> AiProfile {
            serde_json::from_value(json!({
                "id": id, "name": name, "color": "#fff", "backend_type": "cli",
                "provider": provider, "model": "", "default_node_id": node,
            }))
            .unwrap()
        };
        let profiles = [
            profile("claude", "Claude", "claude-cli", None),
            profile("nas:reviewer", "Strict One", "claude-cli", Some("nas")),
            profile("nas:antigravity", "Antigravity", "agy-cli", Some("nas")),
        ];
        let pick = |ai| pick_ai(&node, &profiles, ai).map(|p| p.id.as_str());
        assert_eq!(pick(None).unwrap(), "nas:antigravity");
        for ai in ["Reviewer", "NAS:reviewer", "strict one", "Claude", "claude-cli"] {
            assert_eq!(pick(Some(ai)).unwrap(), "nas:reviewer", "{ai}");
        }
        let error = pick(Some("gemini")).unwrap_err();
        assert!(error.message.contains("nas:reviewer, nas:antigravity"), "{error}");
        assert!(pick_ai(&node, &profiles[..1], None).is_err());
    }

    #[test]
    fn titles_default_to_the_first_line() {
        assert_eq!(title_of(None, "\n Fix it \nnow"), "Fix it");
        assert_eq!(title_of(Some(" T ".into()), "x"), "T");
        assert_eq!(title_of(None, &"가".repeat(200)).chars().count(), MAX_TITLE_CHARS);
    }

    #[test]
    fn remote_workers_map_project_and_ai_profile() {
        let project = |id: &str, node: &str, path: &str| -> Project {
            serde_json::from_value(json!({
                "id": id,
                "name": "kame-shell",
                "node_id": node,
                "root_path": path,
                "kind": "git",
                "default_branch": "main",
                "created_at": "2026-01-01T00:00:00Z",
            }))
            .unwrap()
        };
        let local = [
            project("hub-proj", "mac", "/Users/turtle/pj/kame-shell"),
            project("other-proj", "nas", "/Users/turtle/pj/kame-shell"),
        ];
        let remote = [project("spoke-proj", "local-mac", "/Users/turtle/pj/kame-shell")];
        let map = project_map(&local, "mac", &remote);
        assert_eq!(map.get("spoke-proj").map(String::as_str), Some("hub-proj"));

        let worker = |id: &str, ai: &str, proj: Option<&str>, at: &str| WorkerInfo {
            id: id.into(),
            title: "t".into(),
            status: "running".into(),
            node_id: "mac".into(),
            ai_profile_id: ai.into(),
            project_id: proj.map(Into::into),
            worktree_path: None,
            session_id: None,
            notify_session_id: None,
            output: None,
            error: None,
            started_at: at.into(),
            finished_at: None,
        };
        let mapped = map_remote_worker(
            worker("w1", "claude", Some("spoke-proj"), "2026-01-01T00:00:02Z"),
            "mac",
            Some("local-mac"),
            &map,
        );
        assert_eq!(mapped.project_id.as_deref(), Some("hub-proj"));
        assert_eq!(mapped.ai_profile_id, "mac:claude");

        let already_prefixed = map_remote_worker(
            worker("w2", "mac:antigravity", Some("unknown"), "2026-01-01T00:00:03Z"),
            "mac",
            None,
            &map,
        );
        assert_eq!(already_prefixed.ai_profile_id, "mac:antigravity");
        assert_eq!(already_prefixed.project_id.as_deref(), Some("unknown"));

        let local_w = worker("w1", "local-claude", Some("hub-proj"), "2026-01-01T00:00:01Z");
        let merged = merge_workers(vec![local_w], vec![mapped, already_prefixed]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "w2");
        assert_eq!(merged[1].id, "w1");
        assert_eq!(merged[1].ai_profile_id, "local-claude");
    }

    /// Writes a little, then goes on forever if it is told to `wait`.
    struct Writer(AiProfile);

    #[async_trait::async_trait]
    impl kame_ai::AiProvider for Writer {
        fn backend_type(&self) -> BackendType {
            self.0.backend_type
        }
        async fn stream_chat(
            &self,
            request: ChatRequest,
            tx: tokio::sync::mpsc::Sender<StreamEvent>,
        ) -> anyhow::Result<TokenUsageRecord> {
            for text in ["절반", "쯤"] {
                tx.send(StreamEvent::Delta { text: text.into() }).await?;
            }
            if request.messages.last().is_some_and(|m| m.content == "wait") {
                std::future::pending::<()>().await;
            }
            Ok(TokenUsageRecord {
                backend_type: self.0.backend_type,
                provider: self.0.provider,
                model: request.model,
                input_tokens: 1,
                output_tokens: 1,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                estimated_cost_usd: 0.0,
            })
        }
    }

    struct Writers;
    impl kame_ai::ProviderFactory for Writers {
        fn create(
            &self,
            profile: &AiProfile,
            _: &kame_ai::ProviderSettings,
        ) -> anyhow::Result<std::sync::Arc<dyn kame_ai::AiProvider>> {
            Ok(std::sync::Arc::new(Writer(profile.clone())))
        }
        fn detect_binary(&self, _: Provider) -> Option<std::path::PathBuf> {
            Some("/fake/bin".into())
        }
    }

    async fn activity(core: &AppState, id: &str, forwarded: bool) -> Result<WorkerActivity> {
        let mut headers = HeaderMap::new();
        if forwarded {
            headers.insert(FORWARDED, "1".parse().unwrap());
        }
        Ok(get_activity(State(core.clone()), headers, Path(id.to_owned())).await?.0)
    }

    async fn activity_when(
        core: &AppState,
        id: &str,
        ready: impl Fn(&WorkerActivity) -> bool,
    ) -> WorkerActivity {
        let wait = async {
            loop {
                let now = activity(core, id, false).await.unwrap();
                if ready(&now) {
                    return now;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait).await.expect("the worker gets there")
    }

    fn roles(activity: &WorkerActivity) -> Vec<(Role, &str)> {
        activity.messages.iter().map(|m| (m.role, m.content.as_str())).collect()
    }

    #[tokio::test]
    async fn the_activity_of_a_worker_shows_its_chat_here_and_from_peers() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::open(dir.path(), "there".into(), Box::new(Writers)).await.unwrap();
        let new = |prompt: &str| SpawnWorkerRequest { prompt: prompt.into(), ..Default::default() };

        let done = spawn(&core, new("write")).await.unwrap();
        let ended = activity_when(&core, &done.id, |a| a.worker.status == "done").await;
        assert_eq!(roles(&ended), [(Role::User, "write"), (Role::Assistant, "절반쯤")]);
        assert_eq!((ended.partial, ended.worker.session_id), (None, done.session_id.clone()));

        let running = spawn(&core, new("wait")).await.unwrap();
        let session_id = running.session_id.clone().unwrap();
        let written = |a: &WorkerActivity| a.partial.as_deref() == Some("절반쯤");
        let now = activity_when(&core, &running.id, written).await;
        assert_eq!(now.worker, running);
        assert_eq!(roles(&now), [(Role::User, "wait")]);
        assert!(now.permissions.is_empty());
        let session = core.store.session(&session_id).await.unwrap();
        permissions::request(&core, &session, "wait", vec!["Bash".into()]).await;

        // Another server asks the one that runs it.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let app = crate::router(core.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let hub_dir = tempfile::tempdir().unwrap();
        let hub = Core::open(hub_dir.path(), "here".into(), Box::new(Writers)).await.unwrap();
        let node = CreateNodeRequest {
            id: Some("pc".into()),
            name: "pc".into(),
            os: Os::Linux,
            address,
            accent_color: None,
            has_gui: None,
            api_token: Some("there".into()),
        };
        hub.store.create_node(node).await.unwrap();
        hub.store.heartbeat("pc").await.unwrap();
        let seen = activity(&hub, &running.id, false).await.unwrap();
        assert_eq!(seen.worker.node_id, "pc");
        assert_eq!(seen.worker.ai_profile_id, format!("pc:{}", running.ai_profile_id));
        assert_eq!(seen.partial.as_deref(), Some("절반쯤"));
        assert_eq!(roles(&seen), [(Role::User, "wait")]);
        let tools: Vec<_> = seen.permissions.iter().map(|p| p.tool_name.as_str()).collect();
        assert_eq!(tools, ["Bash"]);
        for (id, forwarded) in [(running.id.as_str(), true), ("nope", false)] {
            let error = activity(&hub, id, forwarded).await.unwrap_err();
            assert_eq!(error.status, StatusCode::NOT_FOUND, "{id}");
        }

        cancel_local(&core, &running.id).await.unwrap();
        let over = activity(&core, &running.id, false).await.unwrap();
        assert_eq!((over.worker.status.as_str(), over.partial), ("canceled", None));
        assert!(over.permissions.is_empty());

        // Those from before the chat was recorded only have their result.
        let forget = sqlx::query("UPDATE workers SET session_id = NULL WHERE id = ?");
        forget.bind(&done.id).execute(&core.store.db).await.unwrap();
        let old = activity(&core, &done.id, false).await.unwrap();
        assert!(old.messages.is_empty());
        assert_eq!(old.worker.output.as_deref(), Some("절반쯤"));
    }
}
