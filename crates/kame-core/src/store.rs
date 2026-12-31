//! All SQL lives here. Rows are mapped by hand because the DTOs belong to
//! `kame-protocol`, which does not know about the database.

mod projects;
mod sessions;

use crate::{
    browse,
    error::{AppError, Result},
    pair::Pairing,
    persona, ping, wol,
    worktrees::{self, same_path},
};
use axum::http::StatusCode;
use chrono::{DateTime, SecondsFormat, Utc};
use kame_ai::{ProviderSettings, QuotaReading};
use kame_node::{paths::expand_home, slugify, NodeError, ProjectRoot};
use kame_protocol::*;
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection, SqlitePool};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    str::FromStr,
};

#[derive(Clone)]
pub struct Store {
    pub(crate) db: SqlitePool,
    data_dir: PathBuf,
}

pub(crate) fn timestamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(crate) fn now() -> String {
    timestamp(Utc::now())
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub(crate) fn parsed<T>(row: &SqliteRow, column: &str) -> sqlx::Result<T>
where
    T: FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    row.try_get::<&str, _>(column)?
        .parse()
        .map_err(|e: T::Err| sqlx::Error::ColumnDecode { index: column.into(), source: e.into() })
}

pub(crate) fn node(r: SqliteRow) -> sqlx::Result<Node> {
    Ok(Node {
        id: r.try_get("id")?,
        name: r.try_get("name")?,
        os: parsed(&r, "os")?,
        is_main_host: r.try_get("is_main_host")?,
        mode: parsed(&r, "mode")?,
        accent_color: r.try_get("accent_color")?,
        address: r.try_get("address")?,
        last_seen_at: r.try_get("last_seen_at")?,
        has_gui: r.try_get("has_gui")?,
        computer_use_enabled: r.try_get("computer_use_enabled")?,
        primary_ai_profile_id: r.try_get("primary_ai_profile_id")?,
        has_api_token: r.try_get::<Option<&str>, _>("api_token")?.is_some(),
        wol_enabled: r.try_get("wol_enabled")?,
        wol_mac: r.try_get("wol_mac")?,
        wol_broadcast: r.try_get("wol_broadcast")?,
        wol_relay_node_id: r.try_get("wol_relay_node_id")?,
    })
}

fn project(r: SqliteRow) -> sqlx::Result<Project> {
    Ok(Project {
        id: r.try_get("id")?,
        node_id: r.try_get("node_id")?,
        name: r.try_get("name")?,
        root_path: r.try_get("root_path")?,
        kind: parsed(&r, "kind")?,
        default_branch: r.try_get("default_branch")?,
        default_ai_profile_id: r.try_get("default_ai_profile_id")?,
        created_at: r.try_get("created_at")?,
        // Not stored: the server that has the files tells, see `worktrees::watch`.
        repo_id: None,
    })
}

fn worktree(r: SqliteRow) -> sqlx::Result<Worktree> {
    Ok(Worktree {
        id: r.try_get("id")?,
        project_id: r.try_get("project_id")?,
        branch: r.try_get("branch")?,
        path: r.try_get("path")?,
        status: r.try_get("status")?,
        created_at: r.try_get("created_at")?,
    })
}

fn profile(r: SqliteRow) -> sqlx::Result<AiProfile> {
    Ok(AiProfile {
        id: r.try_get("id")?,
        name: r.try_get("name")?,
        color: r.try_get("color")?,
        backend_type: parsed(&r, "backend_type")?,
        provider: parsed(&r, "provider")?,
        model: r.try_get("model")?,
        default_node_id: r.try_get("default_node_id")?,
        voice_id: r.try_get("voice_id")?,
        home_dir: r.try_get("home_dir")?,
        base_url: r.try_get("base_url")?,
        role_title: r.try_get("role_title")?,
    })
}

fn session(r: SqliteRow) -> sqlx::Result<Session> {
    Ok(Session {
        id: r.try_get("id")?,
        ai_profile_id: r.try_get("ai_profile_id")?,
        node_id: r.try_get("node_id")?,
        project_id: r.try_get("project_id")?,
        worktree_id: r.try_get("worktree_id")?,
        model: r.try_get("model")?,
        effort: r.try_get("effort")?,
        source: r.try_get("source")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
        // Only the running server knows.
        busy: false,
        busy_since: None,
    })
}

pub(crate) fn message(r: SqliteRow) -> sqlx::Result<Message> {
    Ok(Message {
        id: r.try_get("id")?,
        session_id: r.try_get("session_id")?,
        role: parsed(&r, "role")?,
        content: r.try_get("content")?,
        input_modality: parsed(&r, "input_modality")?,
        attachments: r
            .try_get::<Option<&str>, _>("attachments_json")?
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default(),
        created_at: r.try_get("created_at")?,
    })
}

/// `NULL` when there are none.
pub(crate) fn attachments_json(attachments: &[Attachment]) -> Option<String> {
    (!attachments.is_empty()).then(|| serde_json::json!(attachments).to_string())
}

fn transfer(r: SqliteRow) -> sqlx::Result<FileTransfer> {
    Ok(FileTransfer {
        id: r.try_get("id")?,
        source_node_id: r.try_get("source_node_id")?,
        target_node_id: r.try_get("target_node_id")?,
        source_path: r.try_get("source_path")?,
        target_path: r.try_get("target_path")?,
        size_bytes: r.try_get::<Option<i64>, _>("size_bytes")?.map(|size| size as u64),
        sha256: r.try_get("sha256")?,
        status: parsed(&r, "status")?,
        triggered_by: r.try_get("triggered_by")?,
        created_at: r.try_get("created_at")?,
    })
}

fn totals(r: &SqliteRow) -> sqlx::Result<UsageTotals> {
    Ok(UsageTotals {
        requests: r.try_get("requests")?,
        input_tokens: r.try_get("input_tokens")?,
        output_tokens: r.try_get("output_tokens")?,
        cache_read_tokens: r.try_get("cache_read_tokens")?,
        cache_write_tokens: r.try_get("cache_write_tokens")?,
        estimated_cost_usd: r.try_get("estimated_cost_usd")?,
    })
}

pub(crate) fn non_empty(text: Option<String>) -> Option<String> {
    text.filter(|t| !t.trim().is_empty())
}

pub(crate) fn color(value: Option<String>, default: &str) -> Result<String> {
    let value = non_empty(value).unwrap_or_else(|| default.to_owned());
    let hex = value.strip_prefix('#').unwrap_or_default();
    if matches!(hex.len(), 3 | 6) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(value)
    } else {
        Err(AppError::bad_request(format!("color must be a HEX value like #38bdf8: {value}")))
    }
}

pub(crate) fn required(value: &str, field: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(AppError::bad_request(format!("{field} is required")));
    }
    Ok(())
}

/// `None` when empty, which clears a saved token.
pub(crate) fn api_token(value: &str) -> Result<Option<String>> {
    let token = value.trim();
    // Anything else could not be sent in an HTTP header.
    if !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(AppError::bad_request("api_token contains invalid characters"));
    }
    Ok(non_empty(Some(token.to_owned())))
}

/// `None` when empty, for a node that only sends heartbeats.
pub(crate) fn node_address(value: &str) -> Result<Option<String>> {
    let address = non_empty(Some(value.trim().to_owned()));
    if let Some(address) = &address {
        ping::base_url(address).map_err(AppError::bad_request)?;
    }
    Ok(address)
}

/// `None` when empty.
fn wol_mac(value: &str) -> Result<Option<String>> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    wol::normalize_mac(value).map(Some)
}

/// `None` when empty, which means the default.
fn wol_broadcast(value: &str) -> Result<Option<String>> {
    wol::parse_broadcast(Some(value))?;
    Ok(non_empty(Some(value.trim().to_owned())))
}

/// An empty level, which means the default, is kept.
pub(crate) fn effort_level(value: Option<String>) -> Result<Option<String>> {
    let level = value.map(|e| e.trim().to_owned());
    if level.as_deref().is_some_and(|e| !e.is_empty() && !EFFORT_LEVELS.contains(&e)) {
        let levels = EFFORT_LEVELS.join(", ");
        return Err(AppError::bad_request(format!("effort must be one of {levels}")));
    }
    Ok(level)
}

/// The id for a new node. Machines can share a name, also with this one.
fn free_id(nodes: &[Node], slug: String) -> String {
    let free = |id: &String| !id.is_empty() && nodes.iter().all(|n| n.id != *id);
    let mut ids = std::iter::once(slug.clone())
        .chain((2..100).filter(|_| !slug.is_empty()).map(|n| format!("{slug}-{n}")));
    ids.find(free).unwrap_or_else(new_id)
}

/// Separates the node from the profile's own id there. Local ids are slugs,
/// which cannot contain it.
const SYNCED_SEPARATOR: char = ':';

/// The profile was copied from another machine.
pub(crate) fn is_synced(profile_id: &str) -> bool {
    profile_id.contains(SYNCED_SEPARATOR)
}

/// Matches the profiles copied from the node `?1`.
const SYNCED_FROM_NODE: &str = "substr(id, 1, length(?1) + 1) = ?1 || ':'";

/// Everything that [`Store::sync_remote`] may change about a node.
async fn synced_state(
    db: &mut SqliteConnection,
    id: &str,
) -> Result<(Vec<AiProfile>, Option<Node>)> {
    let profiles =
        sqlx::query(&format!("SELECT * FROM ai_profiles WHERE {SYNCED_FROM_NODE} ORDER BY id"))
            .bind(id)
            .try_map(profile)
            .fetch_all(&mut *db)
            .await?;
    let node = sqlx::query("SELECT * FROM nodes WHERE id = ?")
        .bind(id)
        .try_map(node)
        .fetch_optional(&mut *db)
        .await?;
    Ok((profiles, node))
}

impl Store {
    pub fn new(db: SqlitePool, data_dir: PathBuf) -> Self {
        Self { db, data_dir }
    }

    pub(crate) fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    // ---- nodes ----

    pub async fn nodes(&self) -> Result<Vec<Node>> {
        let query = sqlx::query("SELECT * FROM nodes ORDER BY is_main_host DESC, name");
        Ok(query.try_map(node).fetch_all(&self.db).await?)
    }

    pub async fn node(&self, id: &str) -> Result<Node> {
        sqlx::query("SELECT * FROM nodes WHERE id = ?")
            .bind(id)
            .try_map(node)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("node", id))
    }

    /// The node that work goes to by default. Only this machine can be in
    /// standalone mode, in which it takes the place of the Main Host.
    pub async fn main_host_id(&self) -> Result<String> {
        Ok(sqlx::query_scalar(
            "SELECT id FROM nodes WHERE is_main_host = 1 OR mode = 'standalone'
             ORDER BY mode = 'standalone' DESC LIMIT 1",
        )
        .fetch_one(&self.db)
        .await?)
    }

    /// Registers another machine. It stays offline until its first heartbeat.
    pub async fn create_node(&self, new: CreateNodeRequest) -> Result<Node> {
        required(&new.name, "name")?;
        let name = new.name.trim();
        let id = match non_empty(new.id) {
            Some(id) if slugify(&id) != id => {
                return Err(AppError::bad_request(
                    "id must be lowercase letters, digits and dashes",
                ));
            }
            Some(id) => id,
            // Names without any ASCII letter or digit have no slug.
            None => Some(slugify(name)).filter(|id| !id.is_empty()).unwrap_or_else(new_id),
        };
        Ok(sqlx::query(
            "INSERT INTO nodes (id, name, os, mode, accent_color, address, has_gui, api_token)
             VALUES (?, ?, ?, 'offline', ?, ?, ?, ?) RETURNING *",
        )
        .bind(id)
        .bind(name)
        .bind(new.os.as_str())
        .bind(color(new.accent_color, "#38bdf8")?)
        .bind(node_address(&new.address)?)
        .bind(new.has_gui.unwrap_or(new.os != Os::Linux))
        .bind(api_token(new.api_token.as_deref().unwrap_or_default())?)
        .try_map(node)
        .fetch_one(&self.db)
        .await?)
    }

    /// Fields left out are unchanged; empty ones that are optional are cleared.
    pub async fn update_node(&self, id: &str, change: UpdateNodeRequest) -> Result<Node> {
        let current = self.node(id).await?;
        if let Some(name) = &change.name {
            required(name, "name")?;
        }
        let name = change.name.as_deref().map(str::trim);
        let accent_color =
            change.accent_color.map(|c| color(Some(c), &current.accent_color)).transpose()?;
        let address = change.address.as_deref().map(node_address).transpose()?;
        let token = change.api_token.as_deref().map(api_token).transpose()?;
        let mac = change.wol_mac.as_deref().map(wol_mac).transpose()?;
        let broadcast = change.wol_broadcast.as_deref().map(wol_broadcast).transpose()?;
        let relay = change.wol_relay_node_id.map(|id| non_empty(Some(id.trim().to_owned())));
        if let Some(Some(relay)) = &relay {
            if relay == id {
                return Err(AppError::bad_request("a server cannot wake itself"));
            }
            // One that another server told of may be unknown here, and stays.
            if current.wol_relay_node_id.as_ref() != Some(relay) {
                self.node(relay).await?;
            }
        }
        sqlx::query(
            "UPDATE nodes SET
                name = coalesce(?1, name),
                accent_color = coalesce(?2, accent_color),
                has_gui = coalesce(?3, has_gui),
                computer_use_enabled = computer_use_enabled AND coalesce(?3, has_gui),
                address = iif(?4, ?5, address),
                api_token = iif(?6, ?7, api_token),
                wol_enabled = coalesce(?8, wol_enabled),
                wol_mac = iif(?9, ?10, wol_mac),
                wol_broadcast = iif(?11, ?12, wol_broadcast),
                wol_relay_node_id = iif(?13, ?14, wol_relay_node_id)
             WHERE id = ?15 RETURNING *",
        )
        .bind(name)
        .bind(accent_color)
        .bind(change.has_gui)
        .bind(address.is_some())
        .bind(address.flatten())
        .bind(token.is_some())
        .bind(token.flatten())
        .bind(change.wol_enabled)
        .bind(mac.is_some())
        .bind(mac.flatten())
        .bind(broadcast.is_some())
        .bind(broadcast.flatten())
        .bind(relay.is_some())
        .bind(relay.flatten())
        .bind(id)
        .try_map(node)
        .fetch_optional(&self.db)
        .await?
        .ok_or_else(|| AppError::not_found("node", id))
    }

    /// Saves the server behind a pairing code. It is the node with its address,
    /// or else the one with its name unless that has proven to be another server.
    pub(crate) async fn pair_node(&self, new: &Pairing, local_node_id: &str) -> Result<Node> {
        let token = api_token(&new.token)?;
        let name = new.name.trim();
        let slug = slugify(name);
        let nodes = self.nodes().await?;
        let others: Vec<&Node> = nodes.iter().filter(|n| n.id != local_node_id).collect();
        let known = self.known_server(&others, &new.host, &slug, name, token.as_deref()).await?;
        let Some(known) = known else {
            let request = CreateNodeRequest {
                id: Some(free_id(&nodes, slug)),
                name: name.to_owned(),
                os: new.os,
                address: new.host.clone(),
                accent_color: None,
                has_gui: None,
                api_token: token,
            };
            return self.create_node(request).await;
        };
        Ok(sqlx::query(
            "UPDATE nodes SET name = ?, os = ?, address = ?, api_token = ? WHERE id = ? RETURNING *",
        )
        .bind(name)
        .bind(new.os.as_str())
        .bind(&new.host)
        .bind(token)
        .bind(&known.id)
        .try_map(node)
        .fetch_one(&self.db)
        .await?)
    }

    /// The node with this address, or else the one with this id or name unless
    /// its token shows that it is another server.
    async fn known_server<'a>(
        &self,
        others: &[&'a Node],
        address: &str,
        id: &str,
        name: &str,
        token: Option<&str>,
    ) -> Result<Option<&'a Node>> {
        let url = ping::base_url(address).map_err(AppError::bad_request)?;
        let same_address = |n: &&&Node| {
            n.address.as_deref().is_some_and(|a| ping::base_url(a).as_ref() == Ok(&url))
        };
        if let Some(known) = others.iter().find(same_address) {
            return Ok(Some(known));
        }
        for node in others {
            let named = node.id == id || node.name.to_lowercase() == name.to_lowercase();
            if named {
                let saved = self.node_api_token(&node.id).await?;
                if saved.is_none() || saved.as_deref() == token {
                    return Ok(Some(node));
                }
            }
        }
        Ok(None)
    }

    /// Saves a server another one told us about. Returns whether it is new.
    pub(crate) async fn upsert_peer(
        &self,
        peer: &MeshPeer,
        local_node_id: &str,
    ) -> Result<(Node, bool)> {
        required(&peer.name, "name")?;
        required(&peer.address, "address")?;
        required(&peer.api_token, "api_token")?;
        let os: Os = peer.os.parse().map_err(|_| AppError::bad_request("unknown os"))?;
        let token = api_token(&peer.api_token)?;
        let (name, address) = (peer.name.trim(), peer.address.trim());
        let slug = slugify(&peer.id);
        let nodes = self.nodes().await?;
        let others: Vec<&Node> = nodes.iter().filter(|n| n.id != local_node_id).collect();
        let known = self.known_server(&others, address, &slug, name, token.as_deref()).await?;
        let Some(known) = known else {
            let added = sqlx::query(
                "INSERT INTO nodes (id, name, os, mode, is_main_host, accent_color, address,
                    has_gui, api_token)
                 VALUES (?, ?, ?, 'connected', 0, '#38bdf8', ?, ?, ?) RETURNING *",
            )
            .bind(free_id(&nodes, slug))
            .bind(name)
            .bind(os.as_str())
            .bind(address)
            .bind(peer.has_gui)
            .bind(token)
            .try_map(node)
            .fetch_one(&self.db)
            .await?;
            return Ok((added, true));
        };
        // The sender may reach the server by a route that does not exist from
        // here, so an address that works is kept.
        let updated = sqlx::query(
            "UPDATE nodes SET name = ?1, os = ?2, has_gui = ?3,
                computer_use_enabled = computer_use_enabled AND ?3,
                address = iif(api_token IS ?5 AND address IS NOT NULL AND mode <> 'offline',
                    address, ?4),
                api_token = ?5
             WHERE id = ?6 RETURNING *",
        )
        .bind(name)
        .bind(os.as_str())
        .bind(peer.has_gui)
        .bind(address)
        .bind(token)
        .bind(&known.id)
        .try_map(node)
        .fetch_one(&self.db)
        .await?;
        Ok((updated, false))
    }

    /// Takes over the Wake-on-LAN settings that another server has for node `id`,
    /// with `relay` being the id here. Returns the node if that changed it.
    pub(crate) async fn adopt_wol(
        &self,
        id: &str,
        peer: &MeshPeer,
        relay: Option<&str>,
    ) -> Result<Option<Node>> {
        // Servers that know nothing must not make the others forget.
        let Some(mac) = wol_mac(peer.wol_mac.as_deref().unwrap_or_default())? else {
            return Ok(None);
        };
        let broadcast = wol_broadcast(peer.wol_broadcast.as_deref().unwrap_or_default())?;
        Ok(sqlx::query(
            "UPDATE nodes SET wol_enabled = ?1, wol_mac = ?2, wol_broadcast = ?3,
                wol_relay_node_id = ?4
             WHERE id = ?5 AND (wol_enabled, wol_mac, wol_broadcast, wol_relay_node_id)
                IS NOT (?1, ?2, ?3, ?4)
             RETURNING *",
        )
        .bind(peer.wol_enabled)
        .bind(mac)
        .bind(broadcast)
        .bind(relay)
        .bind(id)
        .try_map(node)
        .fetch_optional(&self.db)
        .await?)
    }

    pub(crate) async fn node_api_token(&self, id: &str) -> Result<Option<String>> {
        sqlx::query_scalar("SELECT api_token FROM nodes WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("node", id))
    }

    /// Replaces the copies of a node's profiles. `remote` is the node as it
    /// describes itself, when known. Returns whether anything is different now.
    pub(crate) async fn sync_remote(
        &self,
        id: &str,
        profiles: Vec<AiProfile>,
        remote: Option<&Node>,
    ) -> Result<bool> {
        let synced_id = |profile: &str| format!("{id}{SYNCED_SEPARATOR}{profile}");
        // A transaction that reads first could not write after someone else did.
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let before = synced_state(&mut tx, id).await?;
        for p in &profiles {
            // `home_dir` is a path on the other machine, so it is left out.
            sqlx::query(
                "INSERT INTO ai_profiles (id, name, color, backend_type, provider, model,
                    default_node_id, voice_id, base_url, role_title)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name, color = excluded.color,
                    backend_type = excluded.backend_type, provider = excluded.provider,
                    model = excluded.model, default_node_id = excluded.default_node_id,
                    voice_id = excluded.voice_id, base_url = excluded.base_url,
                    role_title = coalesce(excluded.role_title, role_title)",
            )
            .bind(synced_id(&p.id))
            .bind(&p.name)
            .bind(color(Some(p.color.clone()), "").unwrap_or_else(|_| "#94a3b8".into()))
            .bind(p.provider.backend_type().as_str())
            .bind(p.provider.as_str())
            .bind(&p.model)
            .bind(id)
            .bind(&p.voice_id)
            .bind(&p.base_url)
            .bind(p.role_title.as_deref().and_then(persona::clean_title))
            .execute(&mut *tx)
            .await?;
        }
        // Those with a history stay, as the history refers to them.
        let kept: Vec<String> = profiles.iter().map(|p| synced_id(&p.id)).collect();
        sqlx::query(&format!(
            "DELETE FROM ai_profiles WHERE {SYNCED_FROM_NODE}
                AND id NOT IN (SELECT value FROM json_each(?2))
                AND id NOT IN (SELECT ai_profile_id FROM sessions)
                AND id NOT IN (SELECT ai_profile_id FROM tasks WHERE ai_profile_id IS NOT NULL)
                AND id NOT IN (SELECT ai_profile_id FROM automations)"
        ))
        .bind(id)
        .bind(serde_json::json!(kept).to_string())
        .execute(&mut *tx)
        .await?;
        if let Some(remote) = remote {
            let main = remote.primary_ai_profile_id.as_deref().map(synced_id);
            sqlx::query(
                "UPDATE nodes SET has_gui = ?1, computer_use_enabled = computer_use_enabled AND ?1,
                    primary_ai_profile_id = ?2 WHERE id = ?3",
            )
            .bind(remote.has_gui)
            .bind(main.filter(|main| kept.contains(main)))
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        let changed = synced_state(&mut tx, id).await? != before;
        tx.commit().await?;
        Ok(changed)
    }

    /// Forgets another machine and the profiles copied from it. Its projects
    /// and sessions are never dropped with it.
    pub async fn delete_node(&self, id: &str) -> Result<()> {
        if self.node(id).await?.is_main_host {
            return Err(AppError::bad_request("the Main Host cannot be deleted"));
        }
        let in_use = |error: sqlx::Error| match error.as_database_error() {
            Some(e) if e.is_foreign_key_violation() => {
                AppError::conflict("the node still has projects, sessions, automations or tasks")
            }
            _ => error.into(),
        };
        let mut tx = self.db.begin().await?;
        // Otherwise they would turn into profiles of the Main Host.
        sqlx::query(&format!("DELETE FROM ai_profiles WHERE {SYNCED_FROM_NODE}"))
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(in_use)?;
        // Checked again here, as it may have become the Main Host just now.
        let deleted = sqlx::query("DELETE FROM nodes WHERE id = ? AND is_main_host = 0")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(in_use)?;
        if deleted.rows_affected() > 0 {
            tx.commit().await?;
        }
        Ok(())
    }

    pub(crate) async fn mark_offline(&self, id: &str) -> Result<Node> {
        sqlx::query("UPDATE nodes SET mode = 'offline' WHERE id = ? RETURNING *")
            .bind(id)
            .try_map(node)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("node", id))
    }

    /// Records a sign of life. Returns the node and whether it just came online.
    pub async fn heartbeat(&self, id: &str) -> Result<(Node, bool)> {
        let before = self.node(id).await?;
        let after = sqlx::query(
            "UPDATE nodes SET last_seen_at = ?,
                mode = CASE WHEN is_main_host = 1 THEN 'hub' ELSE 'connected' END
             WHERE id = ? RETURNING *",
        )
        .bind(now())
        .bind(id)
        .try_map(node)
        .fetch_optional(&self.db)
        .await?
        .ok_or_else(|| AppError::not_found("node", id))?;
        let changed = before.mode != after.mode;
        Ok((after, changed))
    }

    /// Other nodes with an address that are offline or have not been heard from
    /// since `cutoff`.
    pub(crate) async fn silent_nodes(
        &self,
        local_node_id: &str,
        cutoff: DateTime<Utc>,
    ) -> Result<Vec<Node>> {
        Ok(sqlx::query(
            "SELECT * FROM nodes
             WHERE id <> ? AND address IS NOT NULL AND address <> ''
                AND (mode = 'offline' OR last_seen_at IS NULL OR last_seen_at < ?)",
        )
        .bind(local_node_id)
        .bind(timestamp(cutoff))
        .try_map(node)
        .fetch_all(&self.db)
        .await?)
    }

    pub(crate) async fn expire_nodes(
        &self,
        local_node_id: &str,
        cutoff: DateTime<Utc>,
    ) -> Result<Vec<Node>> {
        Ok(sqlx::query(
            "UPDATE nodes SET mode = 'offline'
             WHERE mode <> 'offline' AND id <> ? AND (last_seen_at IS NULL OR last_seen_at < ?)
             RETURNING *",
        )
        .bind(local_node_id)
        .bind(timestamp(cutoff))
        .try_map(node)
        .fetch_all(&self.db)
        .await?)
    }

    /// New projects go to the Main Host, so it has to be reachable.
    pub async fn set_main_host(&self, id: &str) -> Result<Node> {
        if self.node(id).await?.mode == NodeMode::Offline {
            return Err(AppError::conflict("an offline node cannot become the Main Host"));
        }
        let mut tx = self.db.begin().await?;
        sqlx::query("UPDATE nodes SET is_main_host = 0, mode = 'connected' WHERE is_main_host = 1")
            .execute(&mut *tx)
            .await?;
        let main =
            sqlx::query("UPDATE nodes SET is_main_host = 1, mode = 'hub' WHERE id = ? RETURNING *")
                .bind(id)
                .try_map(node)
                .fetch_one(&mut *tx)
                .await?;
        tx.commit().await?;
        Ok(main)
    }

    /// Marks the Main Host that this server follows, leaving the modes alone.
    /// Returns whether that changed anything.
    pub(crate) async fn mark_main_host(&self, id: &str) -> Result<bool> {
        let mut tx = self.db.begin().await?;
        let marked: Option<bool> =
            sqlx::query_scalar("SELECT is_main_host FROM nodes WHERE id = ?")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        if marked != Some(false) {
            return Ok(false);
        }
        // Two steps, as only one may be marked at any time.
        sqlx::query("UPDATE nodes SET is_main_host = 0 WHERE is_main_host = 1")
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE nodes SET is_main_host = 1 WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Grants or withdraws the user's consent to Computer Use on a node.
    pub async fn set_computer_use(&self, id: &str, enabled: bool) -> Result<Node> {
        if !self.node(id).await?.has_gui {
            return Err(NodeError::NoGui(id.to_owned()).into());
        }
        Ok(sqlx::query(
            "UPDATE nodes SET computer_use_enabled = ? AND has_gui WHERE id = ? RETURNING *",
        )
        .bind(enabled)
        .bind(id)
        .try_map(node)
        .fetch_one(&self.db)
        .await?)
    }

    /// Makes a profile the node's main AI.
    pub async fn set_primary_ai(&self, id: &str, profile_id: &str) -> Result<Node> {
        let profile = self.profile(profile_id).await?;
        sqlx::query("UPDATE nodes SET primary_ai_profile_id = ? WHERE id = ? RETURNING *")
            .bind(profile.id)
            .bind(id)
            .try_map(node)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("node", id))
    }

    /// Returns whether the node had no main AI until now. Gemini does not count,
    /// as clients no longer show it.
    pub(crate) async fn set_missing_primary_ai(&self, id: &str, profile_id: &str) -> Result<bool> {
        let result = sqlx::query(
            "UPDATE nodes SET primary_ai_profile_id = ?
             WHERE id = ? AND (primary_ai_profile_id IS NULL OR primary_ai_profile_id IN
                (SELECT id FROM ai_profiles WHERE provider IN ('google', 'gemini-cli')))",
        )
        .bind(profile_id)
        .bind(id)
        .execute(&self.db)
        .await?;
        Ok(result.rows_affected() > 0)
    }

}
