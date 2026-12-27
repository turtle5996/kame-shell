//! The task board: cards that people and AIs create, assign and move along.

use crate::{
    error::{AppError, Result},
    store::{new_id, non_empty, now, parsed, required},
    AppState, Store,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, patch},
    Json, Router,
};
use kame_protocol::*;
use sqlx::{sqlite::SqliteRow, Row};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tasks", get(list_tasks).post(create_task))
        .route("/tasks/{id}", patch(update_task).delete(delete_task))
}

// ---- storage ----

fn task(r: SqliteRow) -> sqlx::Result<TaskItem> {
    Ok(TaskItem {
        id: r.try_get("id")?,
        title: r.try_get("title")?,
        prompt: r.try_get("prompt")?,
        status: parsed(&r, "status")?,
        node_id: r.try_get("node_id")?,
        ai_profile_id: r.try_get("ai_profile_id")?,
        project_id: r.try_get("project_id")?,
        summary: r.try_get("summary")?,
        created_at: r.try_get("created_at")?,
        started_at: r.try_get("started_at")?,
        finished_at: r.try_get("finished_at")?,
    })
}

async fn find(store: &Store, id: &str) -> Result<TaskItem> {
    sqlx::query("SELECT * FROM tasks WHERE id = ?")
        .bind(id)
        .try_map(task)
        .fetch_optional(&store.db)
        .await?
        .ok_or_else(|| AppError::not_found("task", id))
}

/// Adds the task, or saves what can change about it later.
pub(crate) async fn save(store: &Store, task: &TaskItem) -> Result<()> {
    sqlx::query(
        "INSERT INTO tasks (id, title, prompt, status, node_id, ai_profile_id, backend_type,
            project_id, summary, created_at, started_at, finished_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT backend_type FROM ai_profiles WHERE id = ?6),
            ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT (id) DO UPDATE SET title = excluded.title, prompt = excluded.prompt,
            status = excluded.status, node_id = excluded.node_id,
            ai_profile_id = excluded.ai_profile_id, backend_type = excluded.backend_type,
            summary = excluded.summary, started_at = excluded.started_at,
            finished_at = excluded.finished_at",
    )
    .bind(&task.id)
    .bind(&task.title)
    .bind(&task.prompt)
    .bind(task.status.as_str())
    .bind(&task.node_id)
    .bind(&task.ai_profile_id)
    .bind(&task.project_id)
    .bind(&task.summary)
    .bind(&task.created_at)
    .bind(&task.started_at)
    .bind(&task.finished_at)
    .execute(&store.db)
    .await?;
    Ok(())
}

/// Ends the work on a card, whatever column it is in. `None` if it was deleted.
pub(crate) async fn finish(
    store: &Store,
    id: &str,
    status: TaskStatus,
    summary: Option<&str>,
) -> Result<Option<TaskItem>> {
    let query = sqlx::query(
        "UPDATE tasks SET status = ?, summary = ?, finished_at = ? WHERE id = ? RETURNING *",
    );
    let query = query.bind(status.as_str()).bind(summary).bind(now()).bind(id);
    Ok(query.try_map(task).fetch_optional(&store.db).await?)
}

async fn node_or_main(store: &Store, id: Option<String>) -> Result<String> {
    match non_empty(id) {
        Some(id) => Ok(store.node(&id).await?.id),
        None => store.main_host_id().await,
    }
}

async fn known_profile(store: &Store, id: Option<String>) -> Result<Option<String>> {
    match non_empty(id) {
        Some(id) => Ok(Some(store.profile(&id).await?.id)),
        None => Ok(None),
    }
}

/// Moves the task to a column, noting when its work began and ended.
fn set_status(task: &mut TaskItem, status: TaskStatus) {
    if task.status == status {
        return;
    }
    task.status = status;
    match status {
        TaskStatus::Todo => (task.started_at, task.finished_at) = (None, None),
        TaskStatus::Running => (task.started_at, task.finished_at) = (Some(now()), None),
        TaskStatus::Review => task.finished_at = None,
        TaskStatus::Done | TaskStatus::Failed => task.finished_at = Some(now()),
    }
}

/// Newest first.
pub(crate) async fn list(store: &Store) -> Result<Vec<TaskItem>> {
    let query = sqlx::query("SELECT * FROM tasks ORDER BY created_at DESC, rowid DESC");
    Ok(query.try_map(task).fetch_all(&store.db).await?)
}

// ---- handlers ----

async fn list_tasks(State(core): State<AppState>) -> Result<Json<Vec<TaskItem>>> {
    Ok(Json(list(&core.store).await?))
}

async fn create_task(
    State(core): State<AppState>,
    Json(new): Json<CreateTaskRequest>,
) -> Result<(StatusCode, Json<TaskItem>)> {
    required(&new.title, "title")?;
    let store = &core.store;
    let project_id = match non_empty(new.project_id) {
        Some(id) => Some(store.project(&id).await?.id),
        None => None,
    };
    let mut task = TaskItem {
        id: new_id(),
        title: new.title.trim().to_owned(),
        prompt: new.prompt.unwrap_or_default(),
        status: TaskStatus::Todo,
        node_id: node_or_main(store, new.node_id).await?,
        ai_profile_id: known_profile(store, new.ai_profile_id).await?,
        project_id,
        summary: None,
        created_at: now(),
        started_at: None,
        finished_at: None,
    };
    set_status(&mut task, new.status.unwrap_or(TaskStatus::Todo));
    save(store, &task).await?;
    core.emit(ClientEvent::TaskStatus(task.clone()));
    Ok((StatusCode::CREATED, Json(task)))
}

async fn update_task(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(change): Json<UpdateTaskRequest>,
) -> Result<Json<TaskItem>> {
    let store = &core.store;
    let mut task = find(store, &id).await?;
    if let Some(title) = change.title {
        required(&title, "title")?;
        task.title = title.trim().to_owned();
    }
    if let Some(prompt) = change.prompt {
        task.prompt = prompt;
    }
    if change.node_id.is_some() {
        task.node_id = node_or_main(store, change.node_id).await?;
    }
    if change.ai_profile_id.is_some() {
        task.ai_profile_id = known_profile(store, change.ai_profile_id).await?;
    }
    if change.summary.is_some() {
        task.summary = non_empty(change.summary);
    }
    if let Some(status) = change.status {
        set_status(&mut task, status);
    }
    save(store, &task).await?;
    core.emit(ClientEvent::TaskStatus(task.clone()));
    Ok(Json(task))
}

async fn delete_task(State(core): State<AppState>, Path(id): Path<String>) -> Result<StatusCode> {
    let query = sqlx::query("DELETE FROM tasks WHERE id = ?");
    if query.bind(&id).execute(&core.store.db).await?.rows_affected() == 0 {
        return Err(AppError::not_found("task", &id));
    }
    Ok(StatusCode::NO_CONTENT)
}
