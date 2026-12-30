//! What was said and done in live voice calls, kept to look back on.

use crate::{
    discord::shorten,
    error::{AppError, Result},
    store::{new_id, now, timestamp},
    voice_live::gemini::strip_leaked_calls,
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
/// How many calls the servers pass on to each other.
const SHARED_CALLS: i64 = 3;
const PREVIEW_CHARS: i64 = 120;
const MAX_ACTIVITY_CHARS: usize = 400;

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
    let mut tx = db.begin().await?;
    let done =
        sqlx::query("DELETE FROM live_calls WHERE id = ?").bind(id).execute(&mut *tx).await?;
    if done.rows_affected() == 0 {
        return Err(AppError::not_found("live call", id));
    }
    sqlx::query("INSERT OR IGNORE INTO deleted_live_calls (id, deleted_at) VALUES (?, ?)")
        .bind(id)
        .bind(now())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// The latest calls for other servers, with what was said but not what tools did.
/// Calls still going on are left out, as each is only taken once.
pub(crate) async fn latest(db: &SqlitePool) -> Result<Vec<LiveCallDetail>> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM live_calls WHERE ended_at IS NOT NULL ORDER BY started_at DESC LIMIT ?",
    )
    .bind(SHARED_CALLS)
    .fetch_all(db)
    .await?;
    let mut calls = Vec::new();
    for id in ids {
        let mut call = detail(db, &id).await?;
        call.entries.retain(|e| e.kind == "transcript");
        calls.push(call);
    }
    Ok(calls)
}

/// Adds the calls of another server that are neither known nor deleted here.
pub(crate) async fn merge(db: &SqlitePool, calls: Vec<LiveCallDetail>) -> Result<()> {
    let mut tx = db.begin().await?;
    for LiveCallDetail { call, entries } in calls.into_iter().take(SHARED_CALLS as usize) {
        let added = sqlx::query(
            "INSERT OR IGNORE INTO live_calls (id, backend, model, started_at, ended_at, end_reason)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6
             WHERE ?5 IS NOT NULL AND NOT EXISTS (SELECT 1 FROM deleted_live_calls WHERE id = ?1)",
        )
        .bind(&call.id)
        .bind(&call.backend)
        .bind(&call.model)
        .bind(&call.started_at)
        .bind(&call.ended_at)
        .bind(&call.end_reason)
        .execute(&mut *tx)
        .await?;
        if added.rows_affected() == 0 {
            continue;
        }
        for entry in entries.iter().filter(|e| e.kind == "transcript") {
            sqlx::query(
                "INSERT INTO live_call_entries (call_id, kind, role, text, created_at)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(&call.id)
            .bind(&entry.kind)
            .bind(&entry.role)
            .bind(&entry.text)
            .bind(&entry.created_at)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Recent transcript lines from the latest `max_calls` calls, ordered oldest to newest,
/// keeping the most recent lines within `max_bytes`.
pub(crate) async fn recent_transcript(
    db: &SqlitePool,
    max_calls: i64,
    max_bytes: usize,
) -> Result<String> {
    if max_calls <= 0 || max_bytes == 0 {
        return Ok(String::new());
    }
    let call_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM live_calls
         WHERE EXISTS (SELECT 1 FROM live_call_entries e WHERE e.call_id = live_calls.id AND e.kind = 'transcript')
         ORDER BY started_at DESC
         LIMIT ?",
    )
    .bind(max_calls)
    .fetch_all(db)
    .await?;

    let mut lines = Vec::new();
    for call_id in call_ids.into_iter().rev() {
        let rows = sqlx::query(
            "SELECT role, text FROM live_call_entries
             WHERE call_id = ? AND kind = 'transcript'
             ORDER BY id ASC",
        )
        .bind(&call_id)
        .fetch_all(db)
        .await?;
        if rows.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push("---".to_owned());
        }
        for row in rows {
            let role: Option<String> = row.try_get("role")?;
            let text = said(role.as_deref(), row.try_get("text")?);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            let speaker = match role.as_deref() {
                Some("user") => "사용자",
                Some("assistant") => "비서",
                _ => "기타",
            };
            lines.push(format!("{speaker}: {}", text.replace('\n', " ")));
        }
    }

    if lines.is_empty() {
        return Ok(String::new());
    }

    let mut kept = Vec::new();
    let mut used = 0usize;
    let mut truncated = false;
    for line in lines.into_iter().rev() {
        let extra = if kept.is_empty() { line.len() } else { line.len() + 1 };
        if used + extra > max_bytes {
            if kept.is_empty() {
                let mut start = line.len().saturating_sub(max_bytes);
                while start < line.len() && !line.is_char_boundary(start) {
                    start += 1;
                }
                kept.push(line[start..].to_owned());
            }
            truncated = true;
            break;
        }
        used += extra;
        kept.push(line);
    }
    kept.reverse();
    let body = kept.join("\n");
    if truncated {
        Ok(format!("(이전 내용 생략)\n{body}"))
    } else {
        Ok(body)
    }
}

/// Old answers may have tool calls written out, which the model would imitate.
fn said(role: Option<&str>, text: String) -> String {
    match role {
        Some("assistant") => strip_leaked_calls(&text),
        _ => text,
    }
}

/// What came of a task given in a voice call.
pub(crate) struct ToolActivity {
    pub(crate) tool_name: String,
    pub(crate) text: String,
    pub(crate) created_at: String,
}

/// The latest `limit` results of tools that did something, from the last `hours`,
/// ordered oldest to newest. Tools that only look things up are left out.
pub(crate) async fn recent_tool_activity(
    db: &SqlitePool,
    hours: i64,
    limit: i64,
) -> Result<Vec<ToolActivity>> {
    let since = timestamp(chrono::Utc::now() - chrono::Duration::hours(hours));
    let rows = sqlx::query(
        "SELECT tool_name, text, created_at FROM live_call_entries
         WHERE kind = 'tool' AND role = 'result' AND created_at >= ?
           AND tool_name IN ('kame_spawn_worker', 'kame_cancel_worker', 'kame_ask_node',
                             'kame_computer_task', 'kame_quick_action', 'kame_create_project')
         ORDER BY id DESC
         LIMIT ?",
    )
    .bind(since)
    .bind(limit)
    .fetch_all(db)
    .await?;
    rows.iter()
        .rev()
        .map(|r| {
            let text: String = r.try_get("text")?;
            // On one line, so that no output looks like a section of the prompt.
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            Ok(ToolActivity {
                tool_name: r.try_get("tool_name")?,
                text: shorten(&text, MAX_ACTIVITY_CHARS),
                created_at: r.try_get("created_at")?,
            })
        })
        .collect()
}

/// One line for each.
pub(crate) fn format_tool_activity(activity: &[ToolActivity]) -> String {
    let lines: Vec<_> = activity
        .iter()
        .map(|a| {
            let when = a.created_at.get(..16).unwrap_or(&a.created_at).replace('T', " ");
            format!("- [{when} UTC] {}: {}", a.tool_name, a.text)
        })
        .collect();
    lines.join("\n")
}

fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Searches transcript entries across past calls, newest first, within `max_bytes`.
pub(crate) async fn search_transcript(
    db: &SqlitePool,
    query: &str,
    max_results: i64,
    max_bytes: usize,
) -> Result<String> {
    let query = query.trim();
    if query.is_empty() || max_results <= 0 || max_bytes == 0 {
        return Ok(String::new());
    }
    let pattern = format!("%{}%", escape_like(query));
    let rows = sqlx::query(
        "SELECT role, text, created_at FROM live_call_entries
         WHERE kind = 'transcript' AND text LIKE ? ESCAPE '\\'
         ORDER BY created_at DESC, id DESC
         LIMIT ?",
    )
    .bind(pattern)
    .bind(max_results)
    .fetch_all(db)
    .await?;

    let mut lines = Vec::new();
    let mut used = 0usize;
    for row in rows {
        let role: Option<String> = row.try_get("role")?;
        let text = said(role.as_deref(), row.try_get("text")?);
        let created_at: String = row.try_get("created_at")?;
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let speaker = match role.as_deref() {
            Some("user") => "사용자",
            Some("assistant") => "비서",
            _ => "기타",
        };
        let when = created_at.get(..16).unwrap_or(&created_at).replace('T', " ");
        let line = format!("[{when}] {speaker}: {}", text.replace('\n', " "));
        let extra = if lines.is_empty() { line.len() } else { line.len() + 1 };
        if used + extra > max_bytes {
            if lines.is_empty() {
                let mut end = max_bytes.min(line.len());
                while end > 0 && !line.is_char_boundary(end) {
                    end -= 1;
                }
                lines.push(line[..end].to_owned());
            }
            break;
        }
        used += extra;
        lines.push(line);
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn recent_activity_is_what_voice_tasks_did() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::open(&dir.path().join("kame.db")).await.unwrap();
        assert!(recent_tool_activity(&db, 24, 10).await.unwrap().is_empty());

        let id = start(&db, "gemini_live", "m").await.unwrap();
        let result = Some("result");
        add(&db, &id, "tool", result, Some("kame_ask_node"), "too old").await.unwrap();
        let old = timestamp(chrono::Utc::now() - chrono::Duration::hours(25));
        sqlx::query("UPDATE live_call_entries SET created_at = ?")
            .bind(old)
            .execute(&db)
            .await
            .unwrap();
        add(&db, &id, "transcript", Some("user"), None, "said").await.unwrap();
        add(&db, &id, "tool", Some("call"), Some("kame_ask_node"), "asked").await.unwrap();
        add(&db, &id, "tool", result, Some("kame_worker_status"), "looked up").await.unwrap();
        add(&db, &id, "tool", result, Some("kame_ask_node"), "first").await.unwrap();
        add(&db, &id, "tool", result, Some("kame_quick_action"), "second\n\n# x").await.unwrap();
        add(&db, &id, "tool", result, Some("kame_spawn_worker"), &"가".repeat(500)).await.unwrap();

        let all = recent_tool_activity(&db, 24, 10).await.unwrap();
        let texts: Vec<_> = all.iter().map(|a| a.text.as_str()).collect();
        let long = format!("{}…", "가".repeat(MAX_ACTIVITY_CHARS - 1));
        assert_eq!(texts, ["first", "second # x", &long]);

        // The limit keeps the latest ones.
        let latest = recent_tool_activity(&db, 24, 2).await.unwrap();
        assert_eq!(latest[0].text, "second # x");
        assert_eq!(latest.len(), 2);
    }

    #[test]
    fn activity_is_shown_on_one_line_each() {
        let entry = |tool: &str, text: &str| ToolActivity {
            tool_name: tool.into(),
            text: text.into(),
            created_at: "2026-12-28T09:05:01.123Z".into(),
        };
        let shown =
            format_tool_activity(&[entry("kame_ask_node", "a"), entry("kame_spawn_worker", "b")]);
        assert_eq!(
            shown,
            "- [2026-12-28 09:05 UTC] kame_ask_node: a\n\
             - [2026-12-28 09:05 UTC] kame_spawn_worker: b"
        );
    }
}
