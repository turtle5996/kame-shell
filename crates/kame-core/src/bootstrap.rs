use crate::{discovery, ping, push, store::now, AppState, Store};
use anyhow::Result;
use chrono::{Duration, Utc};
use kame_ai::ProviderFactory;
use kame_node::Machine;
use kame_protocol::{ClientEvent, HEARTBEAT_TIMEOUT_SECS};

/// Registers this machine and returns its node id. The first machine to boot
/// on a fresh database becomes the Main Host.
pub async fn run(
    store: &Store,
    machine: &Machine,
    providers: &dyn ProviderFactory,
) -> Result<String> {
    let id = register(store, machine).await?;
    discovery::run(store, providers, &id).await?;
    // After the AIs of this machine were attached, as duplicates may be of those.
    store.merge_double_prefixed_profiles(&id).await?;
    Ok(id)
}

async fn register(store: &Store, machine: &Machine) -> Result<String> {
    let db = &store.db;
    // The id is remembered, so renaming the computer does not orphan its projects.
    let saved: Option<String> =
        sqlx::query_scalar("SELECT value FROM core_meta WHERE key = 'local_node_id'")
            .fetch_optional(db)
            .await?;
    if let Some(id) = saved {
        // Losing the desktop also withdraws Computer Use, so that it has to be
        // enabled again rather than coming back unnoticed.
        sqlx::query(
            "UPDATE nodes SET last_seen_at = ?1, has_gui = ?2,
                computer_use_enabled = computer_use_enabled AND ?2
             WHERE id = ?3",
        )
        .bind(now())
        .bind(machine.has_gui)
        .bind(&id)
        .execute(db)
        .await?;
        return Ok(id);
    }

    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO nodes (id, name, os, is_main_host, mode, accent_color, last_seen_at, has_gui)
         VALUES (?, ?, ?, 1, 'hub', '#34d399', ?, ?)",
    )
    .bind(&machine.id)
    .bind(&machine.name)
    .bind(machine.os.as_str())
    .bind(now())
    .bind(machine.has_gui)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO core_meta (key, value) VALUES ('local_node_id', ?)")
        .bind(&machine.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(machine.id.clone())
}

/// Marks nodes that went silent as offline and tells clients about it. Those
/// with an address are asked first, as they may not send heartbeats at all.
/// Offline ones are asked every time too, so one that is back shows up within
/// a tick plus the timeout of a probe, well below 15 seconds.
pub async fn expire_heartbeats(core: AppState) {
    let period = std::time::Duration::from_secs(3);
    let overslept = period + std::time::Duration::from_secs(5);
    // Not at once, so that nodes added or paired during startup are not probed twice.
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_tick = std::time::Instant::now();
    loop {
        tick.tick().await;
        let elapsed = last_tick.elapsed();
        last_tick = std::time::Instant::now();
        // A long pause means this machine was asleep; skip expiring until the next tick.
        if elapsed > overslept {
            continue;
        }
        let now = Utc::now();
        let refresh_cutoff = now - Duration::seconds(HEARTBEAT_TIMEOUT_SECS);
        ping::refresh_silent(&core, refresh_cutoff).await;
        // Give silent nodes extra grace so a single transient probe failure does not flap offline.
        let expire_cutoff = now - Duration::seconds(HEARTBEAT_TIMEOUT_SECS + 10);
        match core.store.expire_nodes(&core.local_node_id, expire_cutoff).await {
            Ok(nodes) => {
                push::nodes_offline(&core, &nodes).await;
                nodes.into_iter().for_each(|n| core.emit(ClientEvent::NodeStatus(n)));
            }
            Err(error) => tracing::warn!(%error, "heartbeat check failed"),
        }
    }
}
