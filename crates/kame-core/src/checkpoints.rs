//! Checkpoints: states of a project's files that the user can return to. They are
//! kept by the server of the node that has the files.

use crate::{
    error::{AppError, Result},
    remote_exec::{RemoteProject, ACTION_TIMEOUT},
    store::{new_id, non_empty, now},
    worktrees::{self, WorktreeQuery},
    AppState, Store,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use kame_node::ProjectRoot;
use kame_protocol::*;
use reqwest::Method;
use sqlx::{sqlite::SqliteRow, Row};

const DEFAULT_LABEL: &str = "Checkpoint";
const BACKUP_LABEL: &str = "복원 전 자동 백업";
const MAX_LABEL_CHARS: usize = 200;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{id}/checkpoints", get(list_checkpoints).post(create_checkpoint))
        .route("/projects/{id}/checkpoints/{cp_id}/diff", get(diff_checkpoint))
        .route("/projects/{id}/checkpoints/{cp_id}/restore", post(restore_checkpoint))
}

// ---- storage ----

fn checkpoint(r: SqliteRow) -> sqlx::Result<CheckpointInfo> {
    Ok(CheckpointInfo {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        label: r.try_get("label")?,
        git_ref: r.try_get("git_ref")?,
        head_sha: r.try_get("head_sha")?,
        changed_files: r.try_get("changed_files")?,
        created_at: r.try_get("created_at")?,
    })
}

fn not_found(id: &str) -> AppError {
    AppError::new(StatusCode::NOT_FOUND, format!("체크포인트를 찾을 수 없습니다: {id}"))
}

async fn find(
    store: &Store,
    project: &Project,
    worktree: Option<&Worktree>,
    id: &str,
) -> Result<CheckpointInfo> {
    sqlx::query("SELECT * FROM checkpoints WHERE id = ? AND project_id = ? AND worktree_id IS ?")
        .bind(id)
        .bind(&project.id)
        .bind(worktree.map(|w| &w.id))
        .try_map(checkpoint)
        .fetch_optional(&store.db)
        .await?
        .ok_or_else(|| not_found(id))
}

async fn save(store: &Store, new: &CheckpointInfo, worktree: Option<&Worktree>) -> Result<()> {
    sqlx::query(
        "INSERT INTO checkpoints (id, project_id, label, git_ref, head_sha, changed_files,
            created_at, worktree_id)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&new.id)
    .bind(&new.project_id)
    .bind(&new.label)
    .bind(&new.git_ref)
    .bind(&new.head_sha)
    .bind(new.changed_files)
    .bind(&new.created_at)
    .bind(worktree.map(|w| &w.id))
    .execute(&store.db)
    .await?;
    Ok(())
}

/// The repository with the files of a project on this machine, or of its worktree.
fn open(project: &Project, worktree: Option<&Worktree>) -> Result<ProjectRoot> {
    let root = worktrees::open(project, worktree)?;
    if !root.is_git() {
        let message = format!("git 저장소가 아닙니다: {}", root.path());
        return Err(AppError::bad_request(message));
    }
    Ok(root)
}

/// Checked because it becomes part of a URL.
fn checkpoint_id(id: &str) -> Result<()> {
    uuid::Uuid::parse_str(id).map(drop).map_err(|_| not_found(id))
}

async fn create(
    store: &Store,
    project: &Project,
    worktree: Option<&Worktree>,
    root: &ProjectRoot,
    label: String,
) -> Result<CheckpointInfo> {
    let id = new_id();
    let made = root.create_checkpoint(&id, &label).await?;
    let new = CheckpointInfo {
        id,
        project_id: project.id.clone(),
        label,
        git_ref: made.git_ref,
        head_sha: made.head_sha,
        changed_files: made.changed_files as i64,
        created_at: now(),
    };
    save(store, &new, worktree).await?;
    Ok(new)
}

async fn restore(
    store: &Store,
    project: &Project,
    worktree: Option<&Worktree>,
    checkpoint: CheckpointInfo,
) -> Result<RestoreCheckpointResponse> {
    let root = open(project, worktree)?;
    if let Some(path) = root.untracked_in_the_way(&checkpoint.git_ref).await? {
        return Err(AppError::conflict(format!(
            "git이 추적하지 않는 `{path}` 파일을 덮어쓰게 됩니다. 먼저 옮기거나 `git add` 하세요."
        )));
    }
    let backup = match root.count_changes().await? {
        0 => None,
        _ => Some(create(store, project, worktree, &root, BACKUP_LABEL.into()).await?.id),
    };
    root.restore_files(&checkpoint.git_ref).await?;
    Ok(RestoreCheckpointResponse {
        restored: true,
        checkpoint_id: checkpoint.id,
        backup_checkpoint_id: backup,
    })
}

// ---- handlers ----

async fn create_checkpoint(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<WorktreeQuery>,
    body: Option<Json<CreateCheckpoint>>,
) -> Result<(StatusCode, Json<CheckpointInfo>)> {
    let project = core.store.project(&id).await?;
    let worktree = worktrees::scope(&core.store, &project, q.worktree_id).await?;
    let label = body.and_then(|Json(body)| non_empty(body.label));
    let label = label.as_deref().unwrap_or(DEFAULT_LABEL).trim();
    let label: String = label.chars().take(MAX_LABEL_CHARS).collect();
    let made = match RemoteProject::of(&core, &project).await? {
        Some(there) => {
            let there = there.in_worktree(worktree.as_ref()).await?;
            let body = CreateCheckpoint { label: Some(label) };
            let made: CheckpointInfo =
                there.call(Method::POST, "/checkpoints", Some(&body), ACTION_TIMEOUT).await?;
            CheckpointInfo { project_id: project.id, ..made }
        }
        None => {
            let worktree = worktree.as_ref();
            let root = open(&project, worktree)?;
            create(&core.store, &project, worktree, &root, label).await?
        }
    };
    Ok((StatusCode::CREATED, Json(made)))
}

/// Newest first.
async fn list_checkpoints(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<WorktreeQuery>,
) -> Result<Json<Vec<CheckpointInfo>>> {
    let project = core.store.project(&id).await?;
    let worktree = worktrees::scope(&core.store, &project, q.worktree_id).await?;
    if let Some(there) = RemoteProject::of(&core, &project).await? {
        let there = there.in_worktree(worktree.as_ref()).await?;
        let mut list: Vec<CheckpointInfo> =
            there.call(Method::GET, "/checkpoints", None::<&()>, ACTION_TIMEOUT).await?;
        for checkpoint in &mut list {
            checkpoint.project_id.clone_from(&project.id);
        }
        return Ok(Json(list));
    }
    let query = sqlx::query(
        "SELECT * FROM checkpoints WHERE project_id = ? AND worktree_id IS ?
         ORDER BY created_at DESC, rowid DESC",
    );
    let query = query.bind(&project.id).bind(worktree.map(|w| w.id));
    Ok(Json(query.try_map(checkpoint).fetch_all(&core.store.db).await?))
}

async fn diff_checkpoint(
    State(core): State<AppState>,
    Path((id, cp_id)): Path<(String, String)>,
    Query(q): Query<WorktreeQuery>,
) -> Result<Json<CheckpointDiff>> {
    let project = core.store.project(&id).await?;
    let worktree = worktrees::scope(&core.store, &project, q.worktree_id).await?;
    checkpoint_id(&cp_id)?;
    if let Some(there) = RemoteProject::of(&core, &project).await? {
        let there = there.in_worktree(worktree.as_ref()).await?;
        let rest = format!("/checkpoints/{cp_id}/diff");
        return Ok(Json(there.call(Method::GET, &rest, None::<&()>, ACTION_TIMEOUT).await?));
    }
    let checkpoint = find(&core.store, &project, worktree.as_ref(), &cp_id).await?;
    let root = open(&project, worktree.as_ref())?;
    let GitDiff { diff, truncated, .. } = root.diff_since(&checkpoint.git_ref).await?;
    Ok(Json(CheckpointDiff { diff, truncated }))
}

async fn restore_checkpoint(
    State(core): State<AppState>,
    Path((id, cp_id)): Path<(String, String)>,
    Query(q): Query<WorktreeQuery>,
) -> Result<Json<RestoreCheckpointResponse>> {
    let project = core.store.project(&id).await?;
    let worktree = worktrees::scope(&core.store, &project, q.worktree_id).await?;
    checkpoint_id(&cp_id)?;
    if let Some(there) = RemoteProject::of(&core, &project).await? {
        let there = there.in_worktree(worktree.as_ref()).await?;
        let rest = format!("/checkpoints/{cp_id}/restore");
        return Ok(Json(there.call(Method::POST, &rest, None::<&()>, ACTION_TIMEOUT).await?));
    }
    let checkpoint = find(&core.store, &project, worktree.as_ref(), &cp_id).await?;
    // A client that goes away must not leave the files half restored.
    let task =
        tokio::spawn(
            async move { restore(&core.store, &project, worktree.as_ref(), checkpoint).await },
        );
    Ok(Json(task.await.map_err(AppError::internal)??))
}
