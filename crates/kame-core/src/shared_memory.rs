//! One memory for every AI on every server. Each server has a copy, so that it
//! also works alone; the newest one wins whenever two servers talk.

use crate::{
    error::{AppError, Result},
    failover, ping,
    remote::{self, Remote},
    store::{now, timestamp},
    AppState, Core, Store,
};
use axum::{
    extract::State,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, TimeDelta};
use futures::future::join_all;
use kame_protocol::*;
use reqwest::Method;
use std::time::Duration;
use tokio::{task::JoinSet, time::MissedTickBehavior};

/// All of it is sent with every turn, so this also limits what that costs.
const MAX_BYTES: usize = 8 * 1024;
/// For one server, as the user may be waiting.
const TIMEOUT: Duration = Duration::from_secs(5);
/// How soon a server that was away catches up.
const INTERVAL: Duration = Duration::from_secs(60);

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/shared-memory", get(get_memory).put(put_memory))
        .route("/shared-memory/sync", post(receive))
}

/// Asks the other servers first, so that nobody edits an outdated text.
async fn get_memory(State(core): State<AppState>) -> Result<Json<SharedMemoryStatus>> {
    Ok(Json(sync(&core).await?))
}

async fn put_memory(
    State(core): State<AppState>,
    Json(body): Json<UpdateSharedMemoryRequest>,
) -> Result<Json<SharedMemoryStatus>> {
    check_size(&body.content)?;
    core.store.edit_shared_memory(&body.content).await?;
    Ok(Json(sync(&core).await?))
}

/// Takes the memory of another server if it is newer, and answers with the newest.
async fn receive(
    State(core): State<AppState>,
    Json(theirs): Json<SharedMemory>,
) -> Result<Json<SharedMemory>> {
    if accept(&core, theirs).await? {
        // The sender may not know all servers. This ends once nobody learns anything.
        let core = core.clone();
        tokio::spawn(async move {
            if let Err(error) = sync(&core).await {
                tracing::warn!(%error, "cannot pass on the shared memory");
            }
        });
    }
    Ok(Json(core.store.shared_memory().await?))
}

fn check_size(content: &str) -> Result<()> {
    if content.len() <= MAX_BYTES {
        return Ok(());
    }
    Err(AppError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        format!("공통 메모리는 {} KB까지 저장할 수 있습니다.", MAX_BYTES / 1024),
    ))
}

/// Returns whether it was newer than ours.
async fn accept(core: &Core, mut theirs: SharedMemory) -> Result<bool> {
    if theirs.updated_at.is_empty() {
        return Ok(false);
    }
    check_size(&theirs.content)?;
    // In the form the database compares.
    theirs.updated_at = DateTime::parse_from_rfc3339(&theirs.updated_at)
        .map(|time| timestamp(time.to_utc()))
        .map_err(|_| AppError::bad_request("updated_at is not an RFC 3339 time"))?;
    core.store.merge_shared_memory(&theirs).await
}

/// Keeps catching up until the returned set is dropped.
pub(crate) fn spawn_sync(core: AppState) -> JoinSet<()> {
    let mut tasks = JoinSet::new();
    tasks.spawn(async move {
        let mut ticks = tokio::time::interval(INTERVAL);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            if let Err(error) = sync(&core).await {
                tracing::warn!(%error, "cannot sync the shared memory");
            }
        }
    });
    tasks
}

/// Exchanges the memory with every server we have access to.
async fn sync(core: &Core) -> Result<SharedMemoryStatus> {
    let peers = peers(core).await?;
    let before = core.store.shared_memory().await?;
    let mut errors = exchange_all(core, &peers, &before).await;
    // One of them had a newer one, which those asked before it do not have yet.
    let memory = core.store.shared_memory().await?;
    if memory != before {
        errors = exchange_all(core, &peers, &memory).await;
    }
    let servers = peers
        .into_iter()
        .zip(errors)
        .map(|((name, _), error)| SharedMemoryServer { name, error })
        .collect();
    let memory = core.store.shared_memory().await?;
    Ok(SharedMemoryStatus { memory, max_bytes: MAX_BYTES, servers })
}

type Peer = (String, Result<Remote>);

async fn exchange_all(core: &Core, peers: &[Peer], ours: &SharedMemory) -> Vec<Option<String>> {
    let exchanges = peers.iter().map(async |(_, remote)| match remote {
        Ok(remote) => exchange(core, remote, ours).await.err().map(|e| e.message),
        Err(error) => Some(error.message.clone()),
    });
    join_all(exchanges).await
}

async fn exchange(core: &Core, remote: &Remote, ours: &SharedMemory) -> Result<()> {
    let request = remote.request(Method::POST, "/shared-memory/sync").timeout(TIMEOUT);
    let theirs = remote.decode(remote.send(request.json(ours)).await?)?;
    accept(core, theirs).await?;
    Ok(())
}

/// The registered servers, and the Main Host if it is not one of them.
async fn peers(core: &Core) -> Result<Vec<Peer>> {
    let mut peers = Vec::new();
    let mut known = Vec::new();
    for node in core.store.nodes().await? {
        if node.id == core.local_node_id {
            continue;
        }
        // Waiting for one that is off would hold up every look at the memory; it
        // catches up by itself once it is back.
        if node.mode == NodeMode::Offline {
            continue;
        }
        known.extend(node.address.as_deref().and_then(|a| ping::base_url(a).ok()));
        let remote = match remote::of(core, &node.id).await {
            Ok(Some(remote)) => Ok(remote),
            Ok(None) => continue,
            Err(error) => Err(error),
        };
        peers.push((node.name, remote));
    }
    if let Some(main_host) = failover::followed(core).await? {
        if !known.iter().any(|base| base == main_host.base()) {
            peers.push(("Main Host".into(), Ok(main_host)));
        }
    }
    Ok(peers)
}

/// Tells an agent CLI that goes on with its own session what has changed, as it
/// is not given the system prompt again.
pub(crate) fn update_notice(memory: &SharedMemory) -> String {
    let content = match memory.content.trim() {
        "" => "(empty: disregard the earlier shared memory)",
        content => content,
    };
    format!(
        "<shared-memory-update>\nThe user changed the shared memory. This replaces the earlier \
         one:\n{content}\n</shared-memory-update>\n\n"
    )
}

impl Store {
    pub(crate) async fn shared_memory(&self) -> Result<SharedMemory> {
        let found: Option<(String, String)> =
            sqlx::query_as("SELECT content, updated_at FROM shared_memory")
                .fetch_optional(&self.db)
                .await?;
        Ok(found.map_or_else(SharedMemory::default, |(content, updated_at)| SharedMemory {
            content,
            updated_at,
        }))
    }

    /// Saves what the user wrote. It is newer than what was there, even if that
    /// came from a server whose clock is ahead.
    async fn edit_shared_memory(&self, content: &str) -> Result<()> {
        loop {
            let old = self.shared_memory().await?;
            if old.content == content {
                return Ok(());
            }
            let after_old = DateTime::parse_from_rfc3339(&old.updated_at)
                .map(|time| timestamp(time.to_utc() + TimeDelta::milliseconds(1)));
            let updated_at = after_old.unwrap_or_default().max(now());
            let new = SharedMemory { content: content.to_owned(), updated_at };
            // Not taken if another one arrived in between.
            if self.merge_shared_memory(&new).await? {
                return Ok(());
            }
        }
    }

    /// Keeps the newer one. Of two from the same moment all servers pick the same.
    async fn merge_shared_memory(&self, memory: &SharedMemory) -> Result<bool> {
        let done = sqlx::query(
            "INSERT INTO shared_memory (content, updated_at) VALUES (?, ?)
             ON CONFLICT (id) DO UPDATE
                SET content = excluded.content, updated_at = excluded.updated_at
                WHERE (excluded.updated_at, excluded.content)
                    > (shared_memory.updated_at, shared_memory.content)",
        )
        .bind(&memory.content)
        .bind(&memory.updated_at)
        .execute(&self.db)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// The version that the session of the agent CLI knows; empty for none.
    pub(crate) async fn told_shared_memory(&self, session_id: &str) -> Result<String> {
        let told: Option<String> =
            sqlx::query_scalar("SELECT cli_shared_memory_at FROM sessions WHERE id = ?")
                .bind(session_id)
                .fetch_one(&self.db)
                .await?;
        Ok(told.unwrap_or_default())
    }

    pub(crate) async fn set_told_shared_memory(&self, session_id: &str, at: &str) -> Result<()> {
        sqlx::query("UPDATE sessions SET cli_shared_memory_at = ? WHERE id = ?")
            .bind(at)
            .bind(session_id)
            .execute(&self.db)
            .await?;
        Ok(())
    }
}
