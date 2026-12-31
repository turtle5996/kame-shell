//! Tools that agent CLIs were refused, and what the user decided about them. A
//! refusal ends up in the chat, where allowing the tool sends the prompt again.

use crate::{
    error::{AppError, Result},
    remote::{self, Remote},
    remote_exec::ACTION_TIMEOUT,
    store::{new_id, now},
    AppState, Core, Store,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use kame_protocol::*;
use reqwest::Method;
use sqlx::{sqlite::SqliteRow, Row};
use std::{
    collections::{hash_map::Entry, HashMap},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

const MAX_LISTED: i64 = 20;
/// The reply of the AI waits for this.
const MIRROR_TIMEOUT: Duration = Duration::from_secs(5);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/sessions/{id}/permissions", get(list_requests))
        .route("/permissions/pending", get(list_pending))
        .route("/permissions/{id}/decide", post(decide))
}

const GRANT_TTL: std::time::Duration = std::time::Duration::from_secs(24 * 3600);
const MAX_GRANTS: usize = 200;

/// Tools allowed for one prompt only, by session. They are kept until the prompt
/// was answered without a refusal, as it may need several tools. After a restart
/// the user is simply asked again.
#[derive(Default)]
pub(crate) struct Grants(Mutex<HashMap<String, Grant>>);

struct Grant {
    prompt: String,
    tools: Vec<String>,
    created: std::time::Instant,
}

impl Grants {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Grant>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, request: &PermissionRequest) {
        let now = std::time::Instant::now();
        let mut grants = self.lock();
        grants.retain(|_, g| now.duration_since(g.created) < GRANT_TTL);
        if !grants.contains_key(&request.session_id) && grants.len() >= MAX_GRANTS {
            if let Some(oldest_key) = grants
                .iter()
                .min_by_key(|(_, g)| g.created)
                .map(|(k, _)| k.clone())
            {
                grants.remove(&oldest_key);
            }
        }
        let grant = grants
            .entry(request.session_id.clone())
            .or_insert_with(|| Grant {
                prompt: request.prompt.clone(),
                tools: Vec::new(),
                created: now,
            });
        if grant.prompt != request.prompt {
            *grant = Grant { prompt: request.prompt.clone(), tools: Vec::new(), created: now };
        }
        grant.tools.push(request.tool_name.clone());
    }

    /// Another prompt than the one they were meant for ends them.
    fn tools(&self, session_id: &str, prompt: &str) -> Vec<String> {
        let now = std::time::Instant::now();
        match self.lock().entry(session_id.to_owned()) {
            Entry::Occupied(grant)
                if now.duration_since(grant.get().created) < GRANT_TTL
                    && grant.get().prompt.trim() == prompt.trim() =>
            {
                grant.get().tools.clone()
            }
            Entry::Occupied(grant) => {
                grant.remove();
                Vec::new()
            }
            Entry::Vacant(_) => Vec::new(),
        }
    }

    /// The prompt was answered.
    pub fn finish(&self, session_id: &str) {
        self.lock().remove(session_id);
    }
}

// ---- storage ----

fn request_row(r: SqliteRow) -> sqlx::Result<PermissionRequest> {
    Ok(PermissionRequest {
        id: r.try_get("id")?,
        session_id: r.try_get("session_id")?,
        node_id: r.try_get("node_id")?,
        ai_profile_id: r.try_get("ai_profile_id")?,
        tool_name: r.try_get("tool_name")?,
        prompt: r.try_get("prompt")?,
        status: r.try_get("status")?,
        created_at: r.try_get("created_at")?,
        decided_at: r.try_get("decided_at")?,
    })
}

async fn find(store: &Store, id: &str) -> Result<PermissionRequest> {
    sqlx::query("SELECT * FROM permission_requests WHERE id = ?")
        .bind(id)
        .try_map(request_row)
        .fetch_optional(&store.db)
        .await?
        .ok_or_else(|| {
            let message = format!("권한 요청을 찾을 수 없습니다: {id}");
            AppError::new(StatusCode::NOT_FOUND, message)
        })
}

/// Stores and announces a request, unless it is known already.
async fn add(core: &Core, new: PermissionRequest) -> Result<()> {
    let added = sqlx::query(
        "INSERT INTO permission_requests (id, session_id, node_id, ai_profile_id, tool_name,
            prompt, status, created_at)
         VALUES (?, ?, ?, ?, ?, ?, 'pending', ?) ON CONFLICT (id) DO NOTHING",
    )
    .bind(&new.id)
    .bind(&new.session_id)
    .bind(&new.node_id)
    .bind(&new.ai_profile_id)
    .bind(&new.tool_name)
    .bind(&new.prompt)
    .bind(&new.created_at)
    .execute(&core.store.db)
    .await?;
    if added.rows_affected() > 0 {
        core.emit(ClientEvent::PermissionRequested {
            id: new.id,
            session_id: new.session_id,
            node_id: new.node_id,
            ai_profile_id: new.ai_profile_id,
            tool_name: new.tool_name,
            prompt: new.prompt,
            created_at: new.created_at,
        });
    }
    Ok(())
}

// ---- for chats ----

/// What the user allowed the AI of a session to use while it answers `prompt`.
pub(crate) async fn allowed_tools(
    core: &Core,
    session: &Session,
    prompt: &str,
) -> Result<Vec<String>> {
    let always = "SELECT tool_name FROM permission_allowlist WHERE ai_profile_id = ? ORDER BY 1";
    let mut tools: Vec<String> =
        sqlx::query_scalar(always).bind(&session.ai_profile_id).fetch_all(&core.store.db).await?;
    tools.extend(core.grants.tools(&session.id, prompt));
    Ok(tools)
}

/// Asks the user about tools the AI was refused. Problems are only logged, as the
/// turn has a result of its own.
pub(crate) async fn request(core: &Core, session: &Session, prompt: &str, tools: Vec<String>) {
    // Some versions do not tell which tool it was, so there is nothing to allow.
    for tool_name in tools.into_iter().filter(|tool| kame_ai::is_tool_name(tool)) {
        let new = PermissionRequest {
            id: new_id(),
            session_id: session.id.clone(),
            node_id: session.node_id.clone(),
            ai_profile_id: session.ai_profile_id.clone(),
            tool_name,
            prompt: prompt.to_owned(),
            status: "pending".into(),
            created_at: now(),
            decided_at: None,
        };
        if let Err(error) = add(core, new).await {
            tracing::error!(%error, session_id = session.id, "cannot ask for a permission");
        }
    }
}

/// Copies the open requests of a session on another machine to the one here that it
/// belongs to. They keep their ids.
pub(crate) async fn mirror(core: &Core, remote: &Remote, session: &Session, remote_id: &str) {
    let path = format!("/sessions/{remote_id}/permissions");
    let request = remote.request(Method::GET, &path).timeout(MIRROR_TIMEOUT);
    let copy = async {
        let mut open: Vec<PermissionRequest> = remote.decode(remote.send(request).await?)?;
        open.retain(|r| r.status == "pending");
        for request in open.into_iter().rev() {
            let own = PermissionRequest {
                session_id: session.id.clone(),
                node_id: session.node_id.clone(),
                ai_profile_id: session.ai_profile_id.clone(),
                ..request
            };
            add(core, own).await?;
        }
        Ok::<_, AppError>(())
    };
    if let Err(error) = copy.await {
        // Older servers do not have any.
        tracing::debug!(%error, node = remote.node_id(), "cannot get permission requests");
    }
}

/// Like [`mirror`], for a request that was just announced on the other machine.
pub(crate) async fn adopt(core: &Core, session: &Session, request: PermissionRequest) {
    let own = PermissionRequest {
        session_id: session.id.clone(),
        node_id: session.node_id.clone(),
        ai_profile_id: session.ai_profile_id.clone(),
        ..request
    };
    if let Err(error) = add(core, own).await {
        tracing::warn!(%error, session_id = session.id, "cannot copy a permission request");
    }
}

/// Closes open requests on the core and its remote machine, emitting decided events.
async fn close_rows(core: &Core, open: Vec<PermissionRequest>) {
    for request in open {
        // The machine that ran the AI has a copy, which would stay open there.
        match remote::of(core, &request.node_id).await {
            Ok(Some(remote)) => {
                let path = format!("/permissions/{}/decide", request.id);
                let body = DecidePermission { decision: PermissionDecision::Deny };
                let answer: Result<DecidePermissionResponse> =
                    remote.execute(Method::POST, &path, &body, ACTION_TIMEOUT).await;
                if let Err(error) = answer.map(drop) {
                    tracing::debug!(%error, id = request.id, "cannot close a request there");
                }
            }
            Ok(None) => {}
            Err(error) => tracing::debug!(%error, id = request.id, "cannot reach its machine"),
        }
        core.emit(ClientEvent::PermissionDecided {
            id: request.id,
            session_id: request.session_id,
            tool_name: request.tool_name,
            decision: PermissionDecision::Deny,
        });
    }
}

/// Refuses what a session still asks for. For workers that have ended or turns
/// that succeeded with no refusals left.
pub(crate) async fn close(core: &Core, session_id: &str) -> Result<()> {
    let open: Vec<PermissionRequest> = sqlx::query(
        "UPDATE permission_requests SET status = ?, decided_at = ?
         WHERE session_id = ? AND status = 'pending' RETURNING *",
    )
    .bind(PermissionDecision::Deny.status())
    .bind(now())
    .bind(session_id)
    .try_map(request_row)
    .fetch_all(&core.store.db)
    .await?;
    close_rows(core, open).await;
    Ok(())
}

/// Closes open requests for earlier prompts when the user moves on to a new prompt.
/// Requests for the same prompt stay open in case the user is retrying after allowing one tool.
pub(crate) async fn close_stale(core: &Core, session_id: &str, prompt: &str) -> Result<()> {
    let open: Vec<PermissionRequest> = sqlx::query(
        "UPDATE permission_requests SET status = ?, decided_at = ?
         WHERE session_id = ? AND status = 'pending' AND TRIM(prompt) != TRIM(?) RETURNING *",
    )
    .bind(PermissionDecision::Deny.status())
    .bind(now())
    .bind(session_id)
    .bind(prompt)
    .try_map(request_row)
    .fetch_all(&core.store.db)
    .await?;
    close_rows(core, open).await;
    Ok(())
}

/// What a session still waits to be allowed, oldest first.
pub(crate) async fn pending(store: &Store, session_id: &str) -> Result<Vec<PermissionRequest>> {
    let query = sqlx::query(
        "SELECT * FROM permission_requests WHERE session_id = ? AND status = 'pending'
         ORDER BY created_at, rowid",
    );
    Ok(query.bind(session_id).try_map(request_row).fetch_all(&store.db).await?)
}

// ---- handlers ----

/// Newest first.
async fn list_requests(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<PermissionRequest>>> {
    core.store.session(&id).await?;
    let query = sqlx::query(
        "SELECT * FROM permission_requests WHERE session_id = ?
         ORDER BY created_at DESC, rowid DESC LIMIT ?",
    );
    let list = query.bind(&id).bind(MAX_LISTED).try_map(request_row);
    Ok(Json(list.fetch_all(&core.store.db).await?))
}

/// An open request, with the workspace whose AI waits for it.
#[derive(serde::Serialize)]
struct PendingRequest {
    #[serde(flatten)]
    request: PermissionRequest,
    project_id: Option<String>,
    worktree_id: Option<String>,
}

/// Every open request, so that apps can tell which workspaces wait for the user.
async fn list_pending(State(core): State<AppState>) -> Result<Json<Vec<PendingRequest>>> {
    let query = sqlx::query(
        "SELECT r.*, s.project_id AS project_id, s.worktree_id AS worktree_id
         FROM permission_requests r JOIN sessions s ON s.id = r.session_id
         WHERE r.status = 'pending' ORDER BY r.created_at, r.rowid",
    );
    let list = query
        .try_map(|row: SqliteRow| {
            Ok(PendingRequest {
                project_id: row.try_get("project_id")?,
                worktree_id: row.try_get("worktree_id")?,
                request: request_row(row)?,
            })
        })
        .fetch_all(&core.store.db)
        .await?;
    Ok(Json(list))
}

/// Takes over what was decided on the other machine itself, as the request would
/// stay open here forever otherwise.
async fn adopt_decision(core: &Core, remote: &Remote, request: &PermissionRequest) -> Result<()> {
    let remote_id = core.store.remote_session_id(&request.session_id).await?;
    let Some(remote_id) = remote_id else { return Ok(()) };
    let path = format!("/sessions/{remote_id}/permissions");
    let call = remote.request(Method::GET, &path).timeout(MIRROR_TIMEOUT);
    let known: Vec<PermissionRequest> = remote.decode(remote.send(call).await?)?;
    let all =
        [PermissionDecision::Allow, PermissionDecision::AlwaysAllow, PermissionDecision::Deny];
    let decided = known.into_iter().find(|r| r.id == request.id).and_then(|there| {
        let decision = all.into_iter().find(|d| d.status() == there.status)?;
        Some((decision, there.decided_at.unwrap_or_else(now)))
    });
    let Some((decision, decided_at)) = decided else { return Ok(()) };
    let updated = sqlx::query(
        "UPDATE permission_requests SET status = ?, decided_at = ?
         WHERE id = ? AND status = 'pending'",
    )
    .bind(decision.status())
    .bind(decided_at)
    .bind(&request.id)
    .execute(&core.store.db)
    .await?;
    if updated.rows_affected() > 0 {
        core.emit(ClientEvent::PermissionDecided {
            id: request.id.clone(),
            session_id: request.session_id.clone(),
            tool_name: request.tool_name.clone(),
            decision,
        });
    }
    Ok(())
}

async fn decide(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DecidePermission>,
) -> Result<Json<DecidePermissionResponse>> {
    let decision = body.decision;
    let decided = || AppError::conflict("이미 처리된 권한 요청입니다.");
    let request = find(&core.store, &id).await?;
    if request.status != "pending" {
        return Err(decided());
    }
    // The machine that runs the AI is the one that has to know.
    let remote = remote::of(&core, &request.node_id).await?;
    if let Some(remote) = &remote {
        let path = format!("/permissions/{}/decide", request.id);
        let answer: Result<DecidePermissionResponse> =
            remote.execute(Method::POST, &path, &body, ACTION_TIMEOUT).await;
        if let Err(error) = answer {
            if error.status == StatusCode::CONFLICT {
                if let Err(error) = adopt_decision(&core, remote, &request).await {
                    tracing::warn!(%error, id = request.id, "cannot get a decision");
                } else if decision == PermissionDecision::Deny {
                    let current = find(&core.store, &id).await?;
                    if current.status != "pending" {
                        return Ok(Json(DecidePermissionResponse {
                            id: current.id,
                            status: current.status,
                            tool_name: current.tool_name,
                            retry_prompt: None,
                        }));
                    }
                }
            }
            if decision != PermissionDecision::Deny {
                return Err(error);
            }
            // Dismissing/denying must still clear stale rows on the hub when the
            // remote copy is already gone, already decided, or unreachable.
            tracing::warn!(%error, id = request.id, "cannot deny permission on remote; closing locally");
        }
    }

    let mut tx = core.store.db.begin().await?;
    let updated = sqlx::query(
        "UPDATE permission_requests SET status = ?, decided_at = ?
         WHERE id = ? AND status = 'pending'",
    )
    .bind(decision.status())
    .bind(now())
    .bind(&id)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(decided());
    }
    if decision == PermissionDecision::AlwaysAllow {
        sqlx::query(
            "INSERT INTO permission_allowlist (ai_profile_id, tool_name, created_at)
             VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(&request.ai_profile_id)
        .bind(&request.tool_name)
        .bind(now())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    if decision == PermissionDecision::Allow && remote.is_none() {
        core.grants.add(&request);
    }

    core.emit(ClientEvent::PermissionDecided {
        id: request.id.clone(),
        session_id: request.session_id,
        tool_name: request.tool_name.clone(),
        decision,
    });
    Ok(Json(DecidePermissionResponse {
        id: request.id,
        status: decision.status().into(),
        tool_name: request.tool_name,
        retry_prompt: (decision != PermissionDecision::Deny).then_some(request.prompt),
    }))
}
