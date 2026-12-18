//! Worktrees: branches of a project that are checked out in directories of their
//! own. They are made by the server of the node that has the project.

use crate::{
    chat,
    error::{AppError, Result},
    remote_exec::{RemoteProject, ACTION_TIMEOUT},
    store::non_empty,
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
        // What is known here is still worth showing.
        if let Err(error) = adopt(&core, &project).await {
            tracing::warn!(project = %id, error = %error.message, "cannot list git's worktrees");
        }
    }
    Ok(Json(core.store.worktrees(&id).await?))
}

/// Takes in the worktrees that were made elsewhere, such as by hand or by another
/// tool, and the branches that were checked out since.
async fn adopt(core: &Core, project: &Project) -> Result<()> {
    let found: Vec<(String, String)> = match RemoteProject::of(core, project).await? {
        // It does the same over there.
        Some(there) => {
            let none = None::<&()>;
            let listed: Vec<Worktree> =
                there.call(Method::GET, "/worktrees", none, LIST_TIMEOUT).await?;
            listed.into_iter().map(|w| (w.path, w.branch)).collect()
        }
        None => kame_node::list_worktrees(project.root_path.as_ref())
            .await?
            .into_iter()
            .filter_map(|w| Some((w.path.to_str()?.to_owned(), w.branch)))
            .collect(),
    };
    let _changing = core.workers.worktrees.lock().await;
    let known = core.store.worktrees(&project.id).await?;
    for (path, branch) in found {
        match known.iter().find(|w| same_place(&w.path, &path)) {
            Some(known) if known.branch == branch => {}
            Some(known) => {
                drop(core.store.register_worktree(&project.id, &known.path, &branch).await?)
            }
            None => drop(core.store.register_worktree(&project.id, &path, &branch).await?),
        }
    }
    Ok(())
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
