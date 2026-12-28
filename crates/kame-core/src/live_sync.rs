//! Keeps the live call settings of the Main Host and the latest calls on every
//! server, so that a call can also be made while the Main Host is away.

use crate::{
    error::{AppError, Result},
    failover,
    remote::Remote,
    store::now,
    voice::LiveDefaults,
    voice_live_log, AppState, Core, Store,
};
use axum::{
    extract::State,
    routing::{get, post},
    Json, Router,
};
use kame_protocol::*;
use reqwest::Method;
use std::{sync::Mutex, time::Duration};
use tokio::{task::JoinSet, time::MissedTickBehavior};

/// Short, as the user waits for it when a call starts.
const TIMEOUT: Duration = Duration::from_secs(3);
const INTERVAL: Duration = Duration::from_secs(60);

/// How the latest attempts went since this server started.
#[derive(Default)]
pub(crate) struct LiveSync(Mutex<Attempts>);

#[derive(Default)]
struct Attempts {
    settings: Option<std::result::Result<(), String>>,
    /// When the calls were exchanged.
    calls: Option<std::result::Result<String, String>>,
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/voice/live/sync-status", get(get_status))
        .route("/voice/live/sync", post(sync_now))
        .route("/voice/live/calls/sync", post(receive_calls))
}

async fn get_status(State(core): State<AppState>) -> Result<Json<LiveSyncStatus>> {
    Ok(Json(status(&core).await?))
}

async fn sync_now(State(core): State<AppState>) -> Result<Json<LiveSyncStatus>> {
    sync(&core).await?;
    Ok(Json(status(&core).await?))
}

/// Takes the calls of another server, and answers with the latest ones known here.
async fn receive_calls(
    State(core): State<AppState>,
    Json(theirs): Json<Vec<LiveCallDetail>>,
) -> Result<Json<Vec<LiveCallDetail>>> {
    voice_live_log::merge(&core.store.db, theirs).await?;
    Ok(Json(voice_live_log::latest(&core.store.db).await?))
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
                tracing::warn!(%error, "cannot sync the live calls");
            }
        }
    });
    tasks
}

/// Fails only for reasons of this server; those of the Main Host are in the status.
async fn sync(core: &Core) -> Result<()> {
    let Some(hub) = failover::followed(core).await? else { return Ok(()) };
    if fetch_settings(core, &hub).await.is_err() {
        return Ok(());
    }
    let exchanged = exchange_calls(core, &hub).await.map(|()| now()).map_err(|e| e.message);
    core.live_sync.0.lock().unwrap().calls = Some(exchanged);
    Ok(())
}

async fn exchange_calls(core: &Core, hub: &Remote) -> Result<()> {
    let ours = voice_live_log::latest(&core.store.db).await?;
    let request = hub.request(Method::POST, "/voice/live/calls/sync").timeout(TIMEOUT);
    let theirs = hub.decode(hub.send(request.json(&ours)).await?)?;
    voice_live_log::merge(&core.store.db, theirs).await
}

/// Asks the Main Host for its settings and keeps them.
async fn fetch_settings(core: &Core, hub: &Remote) -> Result<SharedLiveSettings> {
    let fetched = async {
        let request = hub.request(Method::GET, "/voice/live-defaults").timeout(TIMEOUT);
        let LiveDefaults { settings } = hub.decode(hub.send(request).await?)?;
        core.store.cache_live_settings(&settings).await?;
        Ok(settings)
    }
    .await;
    let outcome = fetched.as_ref().map(|_| ()).map_err(|e: &AppError| e.message.clone());
    core.live_sync.0.lock().unwrap().settings = Some(outcome);
    fetched
}

/// The settings of the Main Host this server follows, or the last known ones
/// while it is away.
pub(crate) async fn shared_settings(core: &Core) -> Result<Option<SharedLiveSettings>> {
    let Some(hub) = failover::followed(core).await? else { return Ok(None) };
    match fetch_settings(core, &hub).await {
        Ok(settings) => Ok(Some(settings)),
        Err(error) => {
            tracing::warn!(%error, "cannot get the live voice settings of the Main Host");
            Ok(core.store.cached_live_settings().await?.map(|(settings, _)| settings))
        }
    }
}

async fn status(core: &Core) -> Result<LiveSyncStatus> {
    if failover::followed(core).await?.is_none() {
        return Ok(LiveSyncStatus::default());
    }
    let (settings, synced_at) = core.store.cached_live_settings().await?.unzip();
    let attempts = core.live_sync.0.lock().unwrap();
    let calls = attempts.calls.as_ref();
    Ok(LiveSyncStatus {
        follows_hub: true,
        hub_reachable: attempts.settings.as_ref().map(|outcome| outcome.is_ok()),
        error: attempts.settings.as_ref().and_then(|outcome| outcome.clone().err()),
        cached: settings.is_some(),
        synced_at,
        settings,
        calls_synced_at: calls.and_then(|outcome| outcome.clone().ok()),
        calls_error: calls.and_then(|outcome| outcome.clone().err()),
    })
}

impl Store {
    async fn cache_live_settings(&self, settings: &SharedLiveSettings) -> Result<()> {
        sqlx::query(
            "INSERT INTO live_sync_cache (settings, synced_at) VALUES (?, ?)
             ON CONFLICT (id) DO UPDATE
                SET settings = excluded.settings, synced_at = excluded.synced_at",
        )
        .bind(serde_json::json!(settings).to_string())
        .bind(now())
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// With the time they were taken.
    async fn cached_live_settings(&self) -> Result<Option<(SharedLiveSettings, String)>> {
        let found: Option<(String, String)> =
            sqlx::query_as("SELECT settings, synced_at FROM live_sync_cache")
                .fetch_optional(&self.db)
                .await?;
        // What another version wrote and this one cannot read is fetched again.
        Ok(found.and_then(|(settings, at)| Some((serde_json::from_str(&settings).ok()?, at))))
    }
}
