//! Worktrees: branches of a project that are checked out in directories of their
//! own. They are made by the server of the node that has the project.

use crate::{
    chat,
    error::{AppError, Result},
    remote,
    remote_exec::{RemoteProject, ACTION_TIMEOUT},
    store::{non_empty, now},
    AppState, Core, Store,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{delete, get, post},
    Json, Router,
};
use kame_node::ProjectRoot;
use kame_protocol::*;
use reqwest::Method;
use serde::Deserialize;
use std::{future::Future, time::Duration};

/// Checking out a large repository takes a while.
const GIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Asking another server what it has must not hold up the list for long.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{id}/worktrees", get(list_worktrees).post(create_worktree))
        .route("/projects/{id}/branches", get(list_branches))
        .route("/projects/{id}/worktrees/{wt_id}", delete(delete_worktree))
        .route("/projects/{id}/worktrees/{wt_id}/merge", post(merge_worktree))
}

/// Selects one of a project's worktrees in the query of a request.
#[derive(Deserialize)]
pub(crate) struct WorktreeQuery {
    pub worktree_id: Option<String>,
}

fn not_found(id: &str) -> AppError {
    AppError::new(StatusCode::NOT_FOUND, format!("워크트리를 찾을 수 없습니다: {id}"))
}

pub(crate) fn same_path(a: &str, b: &str) -> bool {
    let trimmed = |path: &str| path.trim_end_matches(['/', '\\']).to_owned();
    trimmed(a) == trimmed(b)
}

/// The project's own checkout is listed as a worktree, too.
fn is_main(project: &Project, worktree: &Worktree) -> bool {
    same_path(&project.root_path, &worktree.path)
}

pub(crate) async fn find(store: &Store, project: &Project, id: &str) -> Result<Worktree> {
    match store.worktree(id).await {
        Ok(worktree) if worktree.project_id == project.id => Ok(worktree),
        Err(error) if error.status != StatusCode::NOT_FOUND => Err(error),
        _ => Err(not_found(id)),
    }
}

/// The worktree that a request is about. `None` is the project's own checkout.
pub(crate) async fn scope(
    store: &Store,
    project: &Project,
    worktree_id: Option<String>,
) -> Result<Option<Worktree>> {
    let Some(id) = non_empty(worktree_id) else { return Ok(None) };
    let worktree = find(store, project, &id).await?;
    Ok((!is_main(project, &worktree)).then_some(worktree))
}

/// The directory with the files of a project on this machine, or of its worktree.
pub(crate) fn open(project: &Project, worktree: Option<&Worktree>) -> Result<ProjectRoot> {
    Ok(ProjectRoot::open(worktree.map_or(&project.root_path, |w| &w.path))?)
}

/// Tells every client to fetch the worktrees of a project again.
pub(crate) fn announce(core: &Core, project_id: &str) {
    core.emit(ClientEvent::WorktreesUpdated { project_id: project_id.to_owned() });
}

/// Checks a project's git worktrees (including remote nodes) in the background and
/// announces any branch change right away instead of waiting for the watch tick.
pub(crate) fn refresh_soon(core: &AppState, project_id: &str) {
    let core = core.clone();
    let project_id = project_id.to_owned();
    tokio::spawn(async move {
        let Ok(project) = core.store.project(&project_id).await else { return };
        if project.kind != ProjectKind::Git {
            return;
        }
        match adopt(&core, &project).await {
            Ok(true) => announce(&core, &project.id),
            Ok(false) => {}
            Err(error) => tracing::debug!(%error, project = project.id, "cannot refresh worktrees"),
        }
    });
}

/// Changes the repository of a project, one at a time, and announces it. A client
/// that goes away must not leave it half changed.
async fn exclusively<T: Send + 'static>(
    core: &AppState,
    project_id: String,
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    let core = core.clone();
    let task = tokio::spawn(async move {
        let _changing = core.workers.worktrees.lock().await;
        let done = work.await?;
        announce(&core, &project_id);
        Ok(done)
    });
    task.await.map_err(AppError::internal)?
}

// ---- on this machine ----

async fn create_here(core: &Core, project: &Project, new: &CreateWorktree) -> Result<Worktree> {
    if project.kind != ProjectKind::Git {
        return Err(AppError::bad_request(
            "git 프로젝트가 아니어서 워크트리를 만들 수 없습니다. 일반 폴더 프로젝트입니다.",
        ));
    }
    let root = project.root_path.as_ref();
    let path = kame_node::create_worktree(root, &new.branch, new.base_branch.as_deref()).await?;
    let path = path.to_str().ok_or_else(|| AppError::internal("the path is not UTF-8"))?;
    core.store.register_worktree(&project.id, path, &new.branch).await
}

async fn merge_here(
    project: &Project,
    worktree: &Worktree,
    target: Option<&str>,
) -> Result<MergeWorktreeResult> {
    let root = project.root_path.as_ref();
    let mut merged = kame_node::merge_worktree_branch(root, &worktree.branch, target).await?;
    let left = match ProjectRoot::open(&worktree.path) {
        Ok(worktree) => worktree.count_changes().await.unwrap_or(0),
        Err(_) => 0,
    };
    if left > 0 {
        merged.message.push_str(&format!(
            " 워크트리에 커밋되지 않은 변경 사항 {left}개는 포함되지 않았습니다."
        ));
    }
    Ok(merged)
}

async fn delete_here(project: &Project, worktree: &Worktree, delete_branch: bool) -> Result<()> {
    // git only looks at what is checked out, not at which branch matters.
    let delete_branch = delete_branch && project.default_branch.as_ref() != Some(&worktree.branch);
    let (root, path) = (project.root_path.as_ref(), worktree.path.as_ref());
    Ok(kame_node::remove_worktree(root, path, Some(&worktree.branch), delete_branch).await?)
}

// ---- handlers ----

async fn list_worktrees(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<Worktree>>> {
    let project = core.store.project(&id).await?;
    if project.kind == ProjectKind::Git {
        match adopt(&core, &project).await {
            Ok(true) => announce(&core, &id),
            Ok(false) => {}
            // What is known here is still worth showing.
            Err(error) => {
                tracing::warn!(project = %id, error = %error.message, "cannot list git's worktrees")
            }
        }
    }
    Ok(Json(core.store.worktrees(&id).await?))
}

/// Brings the worktrees known here in line with git: takes in those that were made
/// elsewhere, such as by hand or by another tool, the branches that were checked
/// out since, and forgets those that were removed. Returns whether anything changed.
async fn adopt(core: &Core, project: &Project) -> Result<bool> {
    // Held while git is asked, so that a worktree removed meanwhile is not taken in again.
    let _changing = core.workers.worktrees.lock().await;
    // Those registered while git was asked are not in its answer yet.
    let asked_at = now();
    let (found, present): (Vec<(String, String)>, Vec<String>) =
        match RemoteProject::of(core, project).await? {
            // It does the same over there.
            Some(there) => {
                let none = None::<&()>;
                let listed: Vec<Worktree> =
                    there.call(Method::GET, "/worktrees", none, LIST_TIMEOUT).await?;
                let present = listed.iter().map(|w| w.path.clone()).collect();
                (listed.into_iter().map(|w| (w.path, w.branch)).collect(), present)
            }
            None => {
                let root: &std::path::Path = project.root_path.as_ref();
                let found = kame_node::list_worktrees(root)
                    .await?
                    .into_iter()
                    .filter_map(|w| Some((w.path.to_str()?.to_owned(), w.branch)))
                    .collect();
                let present = kame_node::worktree_paths(root)
                    .await?
                    .into_iter()
                    .filter_map(|path| path.to_str().map(str::to_owned))
                    .collect();
                (found, present)
            }
        };
    let known = core.store.worktrees(&project.id).await?;
    let mut changed = false;
    for (path, branch) in found {
        match known.iter().find(|w| same_place(&w.path, &path)) {
            Some(known) if known.branch == branch => {}
            Some(known) => {
                drop(core.store.register_worktree(&project.id, &known.path, &branch).await?);
                changed = true;
            }
            None => {
                drop(core.store.register_worktree(&project.id, &path, &branch).await?);
                changed = true;
            }
        }
    }
    let gone = known.iter().filter(|w| {
        !is_main(project, w)
            && w.created_at < asked_at
            && !present.iter().any(|path| same_place(&w.path, path))
    });
    for worktree in gone {
        // Its AI is still at work; it is looked at again later.
        if chat::any_busy(core, &core.store.worktree_session_ids(&worktree.id).await?) {
            continue;
        }
        core.store.delete_worktree(&worktree.id).await?;
        changed = true;
    }
    Ok(changed)
}

// ---- watching ----

/// How soon a branch that was checked out or removed outside of kame-shell shows.
const WATCH_INTERVAL: Duration = Duration::from_secs(3);
/// Projects on other servers cost a few requests each, so they are looked at less often.
const REMOTE_EVERY: u64 = 2;

/// Repository ids of git projects, by project id; see [`Project::repo_id`]. Not
/// stored, as the server that has the files tells it again after a restart.
#[derive(Default)]
pub(crate) struct RepoIds(std::sync::Mutex<std::collections::HashMap<String, String>>);

impl RepoIds {
    fn get(&self, project_id: &str) -> Option<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).get(project_id).cloned()
    }

    /// Returns whether it was new.
    pub(crate) fn set(&self, project_id: &str, repo_id: String) -> bool {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.insert(project_id.to_owned(), repo_id.clone()).as_ref() != Some(&repo_id)
    }

    /// Drops entries for projects that no longer exist.
    pub(crate) fn prune(&self, keep: &std::collections::HashSet<&str>) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).retain(|id, _| keep.contains(id.as_str()));
    }

    /// Fills in what is known.
    pub fn fill(&self, mut projects: Vec<Project>) -> Vec<Project> {
        for project in &mut projects {
            project.repo_id = project.repo_id.take().or_else(|| self.get(&project.id));
        }
        projects
    }
}

/// Keeps the worktrees and repository ids of every git project up to date, so that
/// what changes in git shows in every app at once.
pub(crate) fn spawn_watch(core: AppState) -> tokio::task::JoinSet<()> {
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn(async move {
        let mut ticks = tokio::time::interval(WATCH_INTERVAL);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        for round in 0u64.. {
            ticks.tick().await;
            if let Err(error) = watch_once(&core, round % REMOTE_EVERY == 0).await {
                tracing::debug!(%error, "cannot look at the worktrees");
            }
        }
    });
    tasks
}

async fn watch_once(core: &Core, with_remote: bool) -> Result<()> {
    let projects = core.store.projects().await?;
    let project_ids: std::collections::HashSet<&str> =
        projects.iter().map(|p| p.id.as_str()).collect();
    core.repo_ids.prune(&project_ids);
    let mut nodes = std::collections::HashMap::new();
    for node in core.store.nodes().await? {
        nodes.insert(node.id.clone(), node);
    }
    let watched = projects.into_iter().filter(|p| {
        let local = p.node_id == core.local_node_id;
        let reachable = nodes.get(&p.node_id).is_some_and(|n| n.mode != NodeMode::Offline);
        p.kind == ProjectKind::Git && (local || (with_remote && reachable))
    });
    let looks = watched.map(|project| async move {
        let mut renamed = false;
        let repo_id = match files_of(core, &project).await {
            Ok(Files::Here) if core.repo_ids.get(&project.id).is_none() => {
                kame_node::repo_id(project.root_path.as_ref()).await.map_err(AppError::from)
            }
            Ok(Files::Here) => Ok(None),
            Ok(Files::There(there)) => Ok(there.repo_id),
            // Looking would register it over there, which is up to the user.
            Ok(Files::Unknown) => return false,
            Err(error) => Err(error),
        };
        match repo_id {
            Ok(Some(id)) => renamed = core.repo_ids.set(&project.id, id),
            Ok(None) => {}
            Err(error) => {
                tracing::debug!(%error, project = project.id, "cannot look at the project");
                return false;
            }
        }
        match adopt(core, &project).await {
            Ok(true) => announce(core, &project.id),
            Ok(false) => {}
            Err(error) => tracing::debug!(%error, project = project.id, "cannot watch worktrees"),
        }
        renamed
    });
    if futures::future::join_all(looks).await.into_iter().any(|new| new) {
        core.emit(ClientEvent::ProjectsUpdated {});
    }
    Ok(())
}

/// Where the files of a project are.
enum Files {
    /// On this machine.
    Here,
    /// On another server, which calls the project this; older servers do not tell
    /// its `repo_id`.
    There(Project),
    /// That server does not know the project yet.
    Unknown,
}

async fn files_of(core: &Core, project: &Project) -> Result<Files> {
    let Some(remote) = remote::of(core, &project.node_id).await? else { return Ok(Files::Here) };
    let own_id = remote.own_id().await?;
    let known: Vec<Project> = remote.decode(remote.call(Method::GET, "/projects", None).await?)?;
    let found = known
        .into_iter()
        .find(|p| p.node_id == own_id && same_path(&p.root_path, &project.root_path));
    Ok(found.map_or(Files::Unknown, Files::There))
}

/// The same directory, also when it was named in another way, such as through
/// a link or with `/` instead of `\` on Windows.
fn same_place(a: &str, b: &str) -> bool {
    use std::fs::canonicalize;
    same_path(a, b) || matches!((canonicalize(a), canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// The local branches, so that one can be checked out in a worktree.
async fn list_branches(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<String>>> {
    let project = core.store.project(&id).await?;
    if project.kind != ProjectKind::Git {
        return Ok(Json(Vec::new()));
    }
    Ok(Json(match RemoteProject::of(&core, &project).await? {
        Some(there) => there.call(Method::GET, "/branches", None::<&()>, LIST_TIMEOUT).await?,
        None => kame_node::list_branches(project.root_path.as_ref()).await?,
    }))
}

async fn create_worktree(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateWorktree>,
) -> Result<(StatusCode, Json<Worktree>)> {
    let project = core.store.project(&id).await?;
    let new = CreateWorktree {
        branch: kame_node::validate_branch_name(&body.branch)?,
        base_branch: non_empty(body.base_branch),
    };
    let state = core.clone();
    let made = match RemoteProject::of(&core, &project).await? {
        // Whether it is a repository is only known for sure over there.
        Some(there) => {
            exclusively(&core, id, async move {
                let made: Worktree =
                    there.call(Method::POST, "/worktrees", Some(&new), GIT_TIMEOUT).await?;
                state.store.register_worktree(&project.id, &made.path, &made.branch).await
            })
            .await?
        }
        None => {
            exclusively(&core, id, async move { create_here(&state, &project, &new).await }).await?
        }
    };
    Ok((StatusCode::CREATED, Json(made)))
}

async fn merge_worktree(
    State(core): State<AppState>,
    Path((id, wt_id)): Path<(String, String)>,
    body: Option<Json<MergeWorktree>>,
) -> Result<Json<MergeWorktreeResult>> {
    let project = core.store.project(&id).await?;
    let worktree = find(&core.store, &project, &wt_id).await?;
    if is_main(&project, &worktree) {
        return Err(AppError::bad_request("프로젝트의 기본 폴더는 병합할 워크트리가 아닙니다."));
    }
    let target_branch = body.and_then(|Json(body)| non_empty(body.target_branch));
    let target_branch = target_branch.or_else(|| project.default_branch.clone());
    if let Some(there) = RemoteProject::of(&core, &project).await? {
        let there = there.in_worktree(Some(&worktree)).await?;
        let rest = format!("/worktrees/{}/merge", there.worktree_id.as_deref().unwrap_or_default());
        let body = MergeWorktree { target_branch };
        let merged = there.call(Method::POST, &rest, Some(&body), GIT_TIMEOUT).await?;
        announce(&core, &id);
        return Ok(Json(merged));
    }
    let merge = async move { merge_here(&project, &worktree, target_branch.as_deref()).await };
    Ok(Json(exclusively(&core, id, merge).await?))
}

#[derive(Deserialize)]
struct DeleteQuery {
    delete_branch: Option<String>,
}

async fn delete_worktree(
    State(core): State<AppState>,
    Path((id, wt_id)): Path<(String, String)>,
    Query(q): Query<DeleteQuery>,
) -> Result<StatusCode> {
    let project = core.store.project(&id).await?;
    let worktree = find(&core.store, &project, &wt_id).await?;
    if is_main(&project, &worktree) {
        return Err(AppError::bad_request("프로젝트의 기본 폴더는 워크트리로 삭제할 수 없습니다."));
    }
    let delete_branch = matches!(q.delete_branch.as_deref(), Some("1" | "true"));
    let there = RemoteProject::of(&core, &project).await?;
    let state = core.clone();
    exclusively(&core, id, async move {
        if chat::any_busy(&state, &state.store.worktree_session_ids(&worktree.id).await?) {
            return Err(AppError::conflict(
                "이 워크트리에서 AI가 작업 중입니다. 끝나거나 중단한 뒤 삭제하세요.",
            ));
        }
        match there {
            // One that is gone there only has to be forgotten here.
            Some(there) => {
                if let Some(id) = there.find_worktree(&worktree.path).await? {
                    let rest = format!("/worktrees/{id}?delete_branch={}", u8::from(delete_branch));
                    there.delete(&rest, ACTION_TIMEOUT).await?;
                }
            }
            None => delete_here(&project, &worktree, delete_branch).await?,
        }
        state.store.delete_worktree(&worktree.id).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
