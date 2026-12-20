//! What was said and done in live voice calls, kept to look back on.

use crate::{
    error::{AppError, Result},
    store::{new_id, now},
    AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing, Json, Router,
};
use kame_protocol::*;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

const LISTED_CALLS: i64 = 50;
const PREVIEW_CHARS: i64 = 120;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/voice/live/calls", routing::get(list_calls))
        .route("/voice/live/calls/{id}", routing::get(get_call).delete(delete_call))
}

async fn list_calls(State(core): State<AppState>) -> Result<Json<Vec<LiveCallSummary>>> {
    Ok(Json(list(&core.store.db, LISTED_CALLS).await?))
}

async fn get_call(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<LiveCallDetail>> {
    Ok(Json(detail(&core.store.db, &id).await?))
}

async fn delete_call(State(core): State<AppState>, Path(id): Path<String>) -> Result<StatusCode> {
    delete(&core.store.db, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The log of one call. Writing it never ends the call: failures are only logged.
pub(crate) struct CallLog {
    db: SqlitePool,
    id: Option<String>,
    /// Why the call ended, when it was not by an error.
    pub(crate) end_reason: Option<String>,
}

impl CallLog {
    pub(crate) fn new(db: &SqlitePool) -> Self {
        Self { db: db.clone(), id: None, end_reason: None }
    }

    pub(crate) async fn start(&mut self, backend: &str, model: &str) {
        match start(&self.db, backend, model).await {
            Ok(id) => self.id = Some(id),
            Err(error) => tracing::warn!(%error, "live call log not started"),
        }
    }

    pub(crate) async fn add(&self, kind: &str, role: Option<&str>, tool: Option<&str>, text: &str) {
        let Some(id) = &self.id else { return };
        if let Err(error) = add(&self.db, id, kind, role, tool, text).await {
            tracing::warn!(%error, "live call entry not logged");
        }
    }

    pub(crate) async fn end(&self, error: Option<&String>) {
        let Some(id) = &self.id else { return };
        let reason = error.or(self.end_reason.as_ref());
        if let Err(error) = end(&self.db, id, reason.map(String::as_str)).await {
            tracing::warn!(%error, "live call end not logged");
        }
    }
}

pub(crate) async fn start(db: &SqlitePool, backend: &str, model: &str) -> Result<String> {
    let id = new_id();
    sqlx::query("INSERT INTO live_calls (id, backend, model, started_at) VALUES (?, ?, ?, ?)")
        .bind(&id)
        .bind(backend)
        .bind(model)
        .bind(now())
        .execute(db)
        .await?;
    Ok(id)
}

/// `kind` is `transcript` (with a role) or `tool` (with a tool name, and the role
/// `call` for what was asked or `result` for what came back).
pub(crate) async fn add(
    db: &SqlitePool,
    call_id: &str,
    kind: &str,
    role: Option<&str>,
    tool_name: Option<&str>,
    text: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO live_call_entries (call_id, kind, role, tool_name, text, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(call_id)
    .bind(kind)
    .bind(role)
    .bind(tool_name)
    .bind(text)
    .bind(now())
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn end(db: &SqlitePool, id: &str, reason: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE live_calls SET ended_at = ?, end_reason = ? WHERE id = ?")
        .bind(now())
        .bind(reason)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

const SUMMARY: &str = "SELECT c.*,
    (SELECT COUNT(*) FROM live_call_entries e WHERE e.call_id = c.id) AS entry_count,
    (SELECT substr(e.text, 1, ?) FROM live_call_entries e
     WHERE e.call_id = c.id AND e.kind = 'transcript' ORDER BY e.id LIMIT 1) AS preview
    FROM live_calls c";

fn summary(r: &SqliteRow) -> sqlx::Result<LiveCallSummary> {
    Ok(LiveCallSummary {
        id: r.try_get("id")?,
        backend: r.try_get("backend")?,
        model: r.try_get("model")?,
        started_at: r.try_get("started_at")?,
        ended_at: r.try_get("ended_at")?,
        end_reason: r.try_get("end_reason")?,
        entry_count: r.try_get("entry_count")?,
        preview: r.try_get("preview")?,
    })
}

/// The newest first.
pub(crate) async fn list(db: &SqlitePool, limit: i64) -> Result<Vec<LiveCallSummary>> {
    let rows = sqlx::query(&format!("{SUMMARY} ORDER BY c.started_at DESC LIMIT ?"))
        .bind(PREVIEW_CHARS)
        .bind(limit)
        .fetch_all(db)
        .await?;
    Ok(rows.iter().map(summary).collect::<sqlx::Result<_>>()?)
}

pub(crate) async fn detail(db: &SqlitePool, id: &str) -> Result<LiveCallDetail> {
    let row = sqlx::query(&format!("{SUMMARY} WHERE c.id = ?"))
        .bind(PREVIEW_CHARS)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("live call", id))?;
    let entries = sqlx::query(
        "SELECT id, kind, role, tool_name, text, created_at FROM live_call_entries
         WHERE call_id = ? ORDER BY id",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    let entries = entries
        .iter()
        .map(|r| {
            Ok(LiveCallEntry {
                id: r.try_get("id")?,
                kind: r.try_get("kind")?,
                role: r.try_get("role")?,
                tool_name: r.try_get("tool_name")?,
                text: r.try_get("text")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<sqlx::Result<_>>()?;
    Ok(LiveCallDetail { call: summary(&row)?, entries })
}

pub(crate) async fn delete(db: &SqlitePool, id: &str) -> Result<()> {
    let done = sqlx::query("DELETE FROM live_calls WHERE id = ?").bind(id).execute(db).await?;
    if done.rows_affected() == 0 {
        return Err(AppError::not_found("live call", id));
    }
    Ok(())
}
