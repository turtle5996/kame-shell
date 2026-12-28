//! All SQL lives here. Rows are mapped by hand because the DTOs belong to
//! `kame-protocol`, which does not know about the database.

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
    /// describes itself, when known.
    pub(crate) async fn sync_remote(
        &self,
        id: &str,
        profiles: Vec<AiProfile>,
        remote: Option<&Node>,
    ) -> Result<()> {
        let synced_id = |profile: &str| format!("{id}{SYNCED_SEPARATOR}{profile}");
        let mut tx = self.db.begin().await?;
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
        tx.commit().await?;
        Ok(())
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

    // ---- projects ----

    pub async fn projects(&self) -> Result<Vec<Project>> {
        let query = sqlx::query("SELECT * FROM projects ORDER BY name");
        Ok(query.try_map(project).fetch_all(&self.db).await?)
    }

    pub async fn project(&self, id: &str) -> Result<Project> {
        sqlx::query("SELECT * FROM projects WHERE id = ?")
            .bind(id)
            .try_map(project)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("project", id))
    }

    /// Without a `node_id` the project is assigned to the Main Host.
    pub async fn create_project(&self, new: CreateProject, local_node_id: &str) -> Result<Project> {
        required(&new.name, "name")?;
        required(&new.root_path, "root_path")?;
        let node_id = match non_empty(new.node_id) {
            Some(id) => self.node(&id).await?.id,
            None => self.main_host_id().await?,
        };
        let default_ai_profile_id = match non_empty(new.default_ai_profile_id) {
            Some(id) => Some(self.profile(&id).await?.id),
            None => None,
        };
        let (mut root_path, mut kind, mut branch) =
            (new.root_path, new.kind, non_empty(new.default_branch));
        // Paths on other machines cannot be checked from here.
        if node_id == local_node_id {
            root_path = expand_home(root_path.trim());
            if new.create_dir {
                browse::create_dir(&root_path).await?;
            }
            let root = ProjectRoot::open(&root_path)?;
            if new.init_git {
                browse::init_git(&root).await?;
            }
            root_path = root.path().to_string();
            let detected = if root.is_git() { ProjectKind::Git } else { ProjectKind::Folder };
            if *kind.get_or_insert(detected) == ProjectKind::Git && branch.is_none() {
                branch = root.current_branch().await;
            }
        }

        let mut tx = self.db.begin().await?;
        let created = sqlx::query(
            "INSERT INTO projects (id, node_id, name, root_path, kind, default_branch,
                default_ai_profile_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(new_id())
        .bind(node_id)
        .bind(new.name.trim())
        .bind(root_path)
        .bind(kind.unwrap_or(ProjectKind::Folder).as_str())
        .bind(branch)
        .bind(default_ai_profile_id)
        .bind(now())
        .try_map(project)
        .fetch_one(&mut *tx)
        .await?;
        // The main checkout counts as the project's first worktree.
        if let Some(branch) = &created.default_branch {
            sqlx::query(
                "INSERT INTO worktrees (id, project_id, branch, path, created_at)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(new_id())
            .bind(&created.id)
            .bind(branch)
            .bind(&created.root_path)
            .bind(&created.created_at)
            .execute(&mut *tx)
            .await?;
        }
        // Registering it again ends its deletion.
        let node_id = created.node_id.clone();
        for path in Self::deleted_paths_in(&mut *tx, &node_id).await? {
            if same_path(&path, &created.root_path) {
                sqlx::query("DELETE FROM deleted_projects WHERE node_id = ? AND root_path = ?")
                    .bind(&node_id)
                    .bind(path)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(created)
    }

    async fn deleted_paths_in(tx: &mut SqliteConnection, node_id: &str) -> Result<Vec<String>> {
        let query = sqlx::query_scalar("SELECT root_path FROM deleted_projects WHERE node_id = ?");
        Ok(query.bind(node_id).fetch_all(tx).await?)
    }

    /// Paths of the projects of a node that were deleted here.
    pub async fn deleted_projects(&self, node_id: &str) -> Result<Vec<String>> {
        let mut conn = self.db.acquire().await?;
        Self::deleted_paths_in(&mut conn, node_id).await
    }

    /// Remembers that a project of another node was deleted here.
    pub(crate) async fn record_deleted_project(
        &self,
        node_id: &str,
        root_path: &str,
    ) -> Result<()> {
        sqlx::query("INSERT OR REPLACE INTO deleted_projects VALUES (?, ?, ?)")
            .bind(node_id)
            .bind(root_path)
            .bind(now())
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// When a project of a node was deleted here, if it was and not registered since.
    pub(crate) async fn deleted_project_at(
        &self,
        node_id: &str,
        root_path: &str,
    ) -> Result<Option<(String, String)>> {
        let query =
            sqlx::query_as("SELECT root_path, deleted_at FROM deleted_projects WHERE node_id = ?");
        let all: Vec<(String, String)> = query.bind(node_id).fetch_all(&self.db).await?;
        Ok(all.into_iter().find(|(path, _)| same_path(path, root_path)))
    }

    pub(crate) async fn forget_deleted_project(
        &self,
        node_id: &str,
        root_path: &str,
    ) -> Result<()> {
        sqlx::query("DELETE FROM deleted_projects WHERE node_id = ? AND root_path = ?")
            .bind(node_id)
            .bind(root_path)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Corrects the path of a project on another machine. Keeps the old one if
    /// the project is registered twice.
    pub(crate) async fn set_project_root(&self, id: &str, root_path: &str) -> Result<()> {
        let mut tx = self.db.begin().await?;
        // Its own checkout is found among the worktrees by the same path.
        sqlx::query(
            "UPDATE worktrees SET path = ?1 WHERE project_id = ?2
                AND path = (SELECT root_path FROM projects WHERE id = ?2)
                AND NOT EXISTS (SELECT 1 FROM projects other JOIN projects this USING (node_id)
                    WHERE this.id = ?2 AND other.id <> ?2 AND other.root_path = ?1)",
        )
        .bind(root_path)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE OR IGNORE projects SET root_path = ? WHERE id = ?")
            .bind(root_path)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        Ok(tx.commit().await?)
    }

    /// Unregisters the project; files on disk are untouched.
    pub async fn delete_project(&self, id: &str) -> Result<()> {
        let result =
            sqlx::query("DELETE FROM projects WHERE id = ?").bind(id).execute(&self.db).await?;
        if result.rows_affected() == 0 {
            return Err(AppError::not_found("project", id));
        }
        Ok(())
    }

    pub async fn worktrees(&self, project_id: &str) -> Result<Vec<Worktree>> {
        self.project(project_id).await?;
        let query = sqlx::query("SELECT * FROM worktrees WHERE project_id = ? ORDER BY created_at");
        Ok(query.bind(project_id).try_map(worktree).fetch_all(&self.db).await?)
    }

    pub(crate) async fn worktree(&self, id: &str) -> Result<Worktree> {
        sqlx::query("SELECT * FROM worktrees WHERE id = ?")
            .bind(id)
            .try_map(worktree)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("worktree", id))
    }

    pub(crate) async fn worktree_session_ids(&self, id: &str) -> Result<Vec<String>> {
        let query = sqlx::query_scalar("SELECT id FROM sessions WHERE worktree_id = ?");
        Ok(query.bind(id).fetch_all(&self.db).await?)
    }

    /// Forgets a worktree with its checkpoints and sessions, which would go on in
    /// the project's own checkout otherwise.
    pub(crate) async fn delete_worktree(&self, id: &str) -> Result<()> {
        let mut tx = self.db.begin().await?;
        for query in
            ["DELETE FROM sessions WHERE worktree_id = ?", "DELETE FROM worktrees WHERE id = ?"]
        {
            sqlx::query(query).bind(id).execute(&mut *tx).await?;
        }
        Ok(tx.commit().await?)
    }

    /// Returns the entry of the worktree at `path`, adding it on first use.
    pub(crate) async fn register_worktree(
        &self,
        project_id: &str,
        path: &str,
        branch: &str,
    ) -> Result<Worktree> {
        if let Some(known) = self.worktrees(project_id).await?.into_iter().find(|w| w.path == path)
        {
            // Another branch can be there by now.
            let query = sqlx::query("UPDATE worktrees SET branch = ? WHERE id = ? RETURNING *");
            let query = query.bind(branch).bind(known.id).try_map(worktree);
            return Ok(query.fetch_one(&self.db).await?);
        }
        Ok(sqlx::query(
            "INSERT INTO worktrees (id, project_id, branch, path, created_at)
             VALUES (?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(new_id())
        .bind(project_id)
        .bind(branch)
        .bind(path)
        .bind(now())
        .try_map(worktree)
        .fetch_one(&self.db)
        .await?)
    }

    // ---- file transfers ----

    /// The most recent ones, newest first.
    pub async fn transfers(&self) -> Result<Vec<FileTransfer>> {
        let query = sqlx::query("SELECT * FROM file_transfers ORDER BY rowid DESC LIMIT 100");
        Ok(query.try_map(transfer).fetch_all(&self.db).await?)
    }

    /// Adds a transfer, or updates what becomes known about it later.
    pub(crate) async fn save_transfer(&self, t: &FileTransfer) -> Result<()> {
        sqlx::query(
            "INSERT INTO file_transfers (id, source_node_id, target_node_id, source_path,
                target_path, size_bytes, sha256, status, triggered_by, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET target_path = excluded.target_path,
                size_bytes = excluded.size_bytes, sha256 = excluded.sha256,
                status = excluded.status",
        )
        .bind(&t.id)
        .bind(&t.source_node_id)
        .bind(&t.target_node_id)
        .bind(&t.source_path)
        .bind(&t.target_path)
        .bind(t.size_bytes.map(|size| size as i64))
        .bind(&t.sha256)
        .bind(t.status.as_str())
        .bind(&t.triggered_by)
        .bind(&t.created_at)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Transfers do not survive the process that runs them.
    pub(crate) async fn fail_interrupted_transfers(&self) -> Result<()> {
        sqlx::query(
            "UPDATE file_transfers SET status = 'failed'
             WHERE status IN ('queued', 'transferring')",
        )
        .execute(&self.db)
        .await?;
        Ok(())
    }

    // ---- AI profiles ----

    pub async fn profiles(&self) -> Result<Vec<AiProfile>> {
        let query = sqlx::query("SELECT * FROM ai_profiles ORDER BY name");
        Ok(query.try_map(profile).fetch_all(&self.db).await?)
    }

    pub async fn profile(&self, id: &str) -> Result<AiProfile> {
        sqlx::query("SELECT * FROM ai_profiles WHERE id = ?")
            .bind(id)
            .try_map(profile)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("profile", id))
    }

    pub async fn create_profile(&self, new: CreateProfile) -> Result<AiProfile> {
        required(&new.name, "name")?;
        // The id becomes a directory name, hence always a slug.
        let id = match slugify(new.id.as_deref().unwrap_or(&new.name)) {
            id if id.is_empty() => new_id(),
            id => id,
        };
        let created = AiProfile {
            home_dir: Some(self.data_dir.join("profiles").join(&id).to_string_lossy().into_owned()),
            id,
            name: new.name,
            color: color(new.color, "#94a3b8")?,
            backend_type: new.provider.backend_type(),
            provider: new.provider,
            model: new.model,
            default_node_id: non_empty(new.default_node_id),
            voice_id: non_empty(new.voice_id),
            base_url: non_empty(new.base_url),
            role_title: None,
        };
        sqlx::query(
            "INSERT INTO ai_profiles (name, color, backend_type, provider, model,
                default_node_id, voice_id, base_url, home_dir, id)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&created.name)
        .bind(&created.color)
        .bind(created.backend_type.as_str())
        .bind(created.provider.as_str())
        .bind(&created.model)
        .bind(&created.default_node_id)
        .bind(&created.voice_id)
        .bind(&created.base_url)
        .bind(&created.home_dir)
        .bind(&created.id)
        .execute(&self.db)
        .await?;
        Ok(created)
    }

    /// Adds a profile unless its id is taken. Returns whether it was added.
    pub(crate) async fn attach_profile(&self, new: CreateProfile) -> Result<bool> {
        match self.create_profile(new).await {
            Ok(_) => Ok(true),
            Err(error) if error.status == StatusCode::CONFLICT => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Gives the profiles without a node to this machine, where they were made.
    /// Returns whether there were any.
    pub(crate) async fn adopt_profiles(&self, local_node_id: &str) -> Result<bool> {
        let result = sqlx::query(
            "UPDATE ai_profiles SET default_node_id = ?1
             WHERE default_node_id IS NULL AND instr(id, ?2) = 0",
        )
        .bind(local_node_id)
        .bind(SYNCED_SEPARATOR.to_string())
        .execute(&self.db)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Returns whether the profile was deleted, which it is only if nothing but
    /// a node's main AI setting refers to it.
    pub(crate) async fn delete_unused_profile(&self, id: &str) -> Result<bool> {
        let result = sqlx::query(
            "DELETE FROM ai_profiles WHERE id = ?1 AND messenger_bindings = '[]'
                AND NOT EXISTS (SELECT 1 FROM sessions WHERE ai_profile_id = ?1)
                AND NOT EXISTS (SELECT 1 FROM tasks WHERE ai_profile_id = ?1)
                AND NOT EXISTS (SELECT 1 FROM automations WHERE ai_profile_id = ?1)
                AND NOT EXISTS (SELECT 1 FROM projects WHERE default_ai_profile_id = ?1)",
        )
        .bind(id)
        .execute(&self.db)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// An empty string clears an optional field.
    pub async fn update_profile(&self, id: &str, change: UpdateProfile) -> Result<AiProfile> {
        let mut p = self.profile(id).await?;
        if let Some(name) = change.name {
            required(&name, "name")?;
            p.name = name;
        }
        if change.color.is_some() {
            p.color = color(change.color, &p.color)?;
        }
        if let Some(provider) = change.provider {
            p.provider = provider;
            p.backend_type = provider.backend_type();
        }
        if let Some(model) = change.model {
            p.model = model;
        }
        for (slot, value) in [
            (&mut p.default_node_id, change.default_node_id),
            (&mut p.voice_id, change.voice_id),
            (&mut p.base_url, change.base_url),
        ] {
            if value.is_some() {
                *slot = non_empty(value);
            }
        }
        sqlx::query(
            "UPDATE ai_profiles SET name = ?, color = ?, backend_type = ?, provider = ?, model = ?,
                default_node_id = ?, voice_id = ?, base_url = ? WHERE id = ?",
        )
        .bind(&p.name)
        .bind(&p.color)
        .bind(p.backend_type.as_str())
        .bind(p.provider.as_str())
        .bind(&p.model)
        .bind(&p.default_node_id)
        .bind(&p.voice_id)
        .bind(&p.base_url)
        .bind(&p.id)
        .execute(&self.db)
        .await?;
        Ok(p)
    }

    /// The profile's role title and description.
    pub(crate) async fn profile_role(&self, id: &str) -> Result<(Option<String>, Option<String>)> {
        sqlx::query_as("SELECT role_title, role_description FROM ai_profiles WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("profile", id))
    }

    /// `None` leaves a field unchanged; an empty string clears it.
    pub(crate) async fn set_profile_role(
        &self,
        id: &str,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE ai_profiles SET role_title = nullif(coalesce(?1, role_title), ''),
                role_description = nullif(coalesce(?2, role_description), '') WHERE id = ?3",
        )
        .bind(title)
        .bind(description)
        .bind(id)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// `None` when the profile follows the server's setting.
    pub(crate) async fn permission_mode(&self, id: &str) -> Result<Option<PermissionMode>> {
        let mode: Option<Option<String>> =
            sqlx::query_scalar("SELECT permission_mode FROM ai_profiles WHERE id = ?")
                .bind(id)
                .fetch_optional(&self.db)
                .await?;
        // Something unknown must not grant more than the server does.
        Ok(mode.flatten().map(|mode| PermissionMode::parse(&mode).unwrap_or_default()))
    }

    pub(crate) async fn set_permission_mode(
        &self,
        id: &str,
        mode: Option<PermissionMode>,
    ) -> Result<()> {
        sqlx::query("UPDATE ai_profiles SET permission_mode = ? WHERE id = ?")
            .bind(mode.map(PermissionMode::as_str))
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    // ---- provider settings ----

    /// Empty settings when nothing was saved for the provider.
    pub async fn provider_settings(&self, provider: Provider) -> Result<ProviderSettings> {
        let saved = sqlx::query("SELECT * FROM provider_configs WHERE provider = ?")
            .bind(provider.as_str())
            .try_map(|r: SqliteRow| {
                Ok(ProviderSettings {
                    api_key: r.try_get("api_key")?,
                    base_url: r.try_get("base_url")?,
                    cli_path: r.try_get("cli_path")?,
                    default_model: r.try_get("default_model")?,
                    ..Default::default()
                })
            })
            .fetch_optional(&self.db)
            .await?;
        Ok(saved.unwrap_or_default())
    }

    pub async fn save_provider_settings(
        &self,
        provider: Provider,
        settings: &ProviderSettings,
    ) -> Result<()> {
        sqlx::query(
            "INSERT OR REPLACE INTO provider_configs
                (provider, api_key, base_url, cli_path, default_model, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(provider.as_str())
        .bind(&settings.api_key)
        .bind(&settings.base_url)
        .bind(&settings.cli_path)
        .bind(&settings.default_model)
        .bind(now())
        .execute(&self.db)
        .await?;
        Ok(())
    }

    // ---- sessions and messages ----

    /// Most recent first, optionally limited to one project or profile.
    pub async fn sessions(
        &self,
        project: Option<&str>,
        profile: Option<&str>,
    ) -> Result<Vec<Session>> {
        Ok(sqlx::query(
            "SELECT * FROM sessions
             WHERE (?1 IS NULL OR project_id = ?1) AND (?2 IS NULL OR ai_profile_id = ?2)
             ORDER BY updated_at DESC LIMIT 200",
        )
        .bind(project)
        .bind(profile)
        .try_map(session)
        .fetch_all(&self.db)
        .await?)
    }

    pub async fn session(&self, id: &str) -> Result<Session> {
        sqlx::query("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .try_map(session)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("session", id))
    }

    pub async fn create_session(&self, new: CreateSession) -> Result<Session> {
        let profile = self.profile(&new.ai_profile_id).await?;
        let project = match non_empty(new.project_id) {
            Some(id) => Some(self.project(&id).await?),
            None => None,
        };
        let worktree_id = match (non_empty(new.worktree_id), &project) {
            (Some(id), Some(project)) => Some(worktrees::find(self, project, &id).await?.id),
            (Some(_), None) => {
                return Err(AppError::bad_request("워크트리를 사용하려면 프로젝트가 필요합니다."));
            }
            (None, _) => None,
        };
        let node_id = match (non_empty(new.node_id), &project, profile.default_node_id) {
            (Some(id), Some(p), _) if id != p.node_id => {
                return Err(AppError::bad_request("the project is on a different node"));
            }
            (Some(id), _, _) => self.node(&id).await?.id,
            (None, Some(p), _) => p.node_id.clone(),
            (None, None, Some(id)) => id,
            (None, None, None) => self.main_host_id().await?,
        };
        let at = now();
        Ok(sqlx::query(
            "INSERT INTO sessions (id, ai_profile_id, node_id, project_id, worktree_id, source,
                created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(new_id())
        .bind(profile.id)
        .bind(node_id)
        .bind(project.map(|p| p.id))
        .bind(worktree_id)
        .bind(non_empty(new.source).unwrap_or_else(|| "ui".into()))
        .bind(&at)
        .bind(&at)
        .try_map(session)
        .fetch_one(&self.db)
        .await?)
    }

    /// The chat that continues a thread of another service, started on first use.
    pub(crate) async fn thread_session(
        &self,
        source: &str,
        thread_id: &str,
        node_id: &str,
        ai_profile_id: &str,
    ) -> Result<Session> {
        self.thread_session_in_project(source, thread_id, node_id, ai_profile_id, None).await
    }

    /// Like `thread_session`, optionally attached to a project so its UI shows the thread there.
    pub(crate) async fn thread_session_in_project(
        &self,
        source: &str,
        thread_id: &str,
        node_id: &str,
        ai_profile_id: &str,
        project_id: Option<&str>,
    ) -> Result<Session> {
        let known = match project_id {
            Some(project_id) => sqlx::query(
                "SELECT * FROM sessions WHERE external_thread_id = ? AND source = ? AND node_id = ?
                    AND ai_profile_id = ? AND project_id = ? ORDER BY updated_at DESC LIMIT 1",
            )
            .bind(thread_id)
            .bind(source)
            .bind(node_id)
            .bind(ai_profile_id)
            .bind(project_id)
            .try_map(session)
            .fetch_optional(&self.db)
            .await?,
            None => sqlx::query(
                "SELECT * FROM sessions WHERE external_thread_id = ? AND source = ? AND node_id = ?
                    AND ai_profile_id = ? AND project_id IS NULL ORDER BY updated_at DESC LIMIT 1",
            )
            .bind(thread_id)
            .bind(source)
            .bind(node_id)
            .bind(ai_profile_id)
            .try_map(session)
            .fetch_optional(&self.db)
            .await?,
        };
        if let Some(known) = known {
            return Ok(known);
        }
        let new = CreateSession {
            ai_profile_id: ai_profile_id.to_owned(),
            node_id: Some(node_id.to_owned()),
            source: Some(source.to_owned()),
            project_id: project_id.map(str::to_owned),
            worktree_id: None,
        };
        let created = self.create_session(new).await?;
        sqlx::query("UPDATE sessions SET external_thread_id = ? WHERE id = ?")
            .bind(thread_id)
            .bind(&created.id)
            .execute(&self.db)
            .await?;
        Ok(created)
    }

    /// The outside thread that a session belongs to, if any.
    pub(crate) async fn thread_id(&self, session_id: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT external_thread_id FROM sessions WHERE id = ?")
            .bind(session_id)
            .fetch_optional(&self.db)
            .await?
            .flatten())
    }

    /// Sets or clears a session's model override.
    pub(crate) async fn set_session_model(&self, id: &str, model: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE sessions SET model = ? WHERE id = ?")
            .bind(model)
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Sets or clears a session's reasoning effort override.
    pub(crate) async fn set_session_effort(&self, id: &str, effort: Option<&str>) -> Result<()> {
        let effort = non_empty(effort_level(effort.map(str::to_owned))?);
        sqlx::query("UPDATE sessions SET effort = ? WHERE id = ?")
            .bind(effort)
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// The session on the node's own server that continues this one there.
    pub(crate) async fn remote_session_id(&self, id: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT remote_session_id FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&self.db)
            .await?)
    }

    /// Ignored if the session has moved to another node meanwhile.
    pub(crate) async fn set_remote_session_id(
        &self,
        session: &Session,
        remote_id: &str,
    ) -> Result<()> {
        sqlx::query("UPDATE sessions SET remote_session_id = ? WHERE id = ? AND node_id = ?")
            .bind(remote_id)
            .bind(&session.id)
            .bind(&session.node_id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// The session of the agent CLI that has the conversation of this one.
    pub(crate) async fn cli_session_id(&self, id: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT cli_session_id FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&self.db)
            .await?)
    }

    /// Ignored if the session was switched to another AI meanwhile.
    pub(crate) async fn set_cli_session_id(
        &self,
        session: &Session,
        cli_session_id: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE sessions SET cli_session_id = ? WHERE id = ? AND ai_profile_id = ?
                AND node_id = ?",
        )
        .bind(cli_session_id)
        .bind(&session.id)
        .bind(&session.ai_profile_id)
        .bind(&session.node_id)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Outside a project, the session moves to the node of a synced profile, and
    /// back when it is switched to one that is not.
    pub async fn switch_model(&self, id: &str, change: SwitchModel) -> Result<Session> {
        let new_effort = effort_level(change.effort)?;
        let current = self.session(id).await?;
        let mut node_id = current.node_id.clone();
        let (profile_id, inherited, inherited_effort) = match non_empty(change.ai_profile_id) {
            Some(new) if new != current.ai_profile_id => {
                let new = self.profile(&new).await?;
                let moves = is_synced(&new.id) || is_synced(&current.ai_profile_id);
                if moves && current.project_id.is_none() {
                    node_id = match new.default_node_id {
                        Some(id) => id,
                        None => self.main_host_id().await?,
                    };
                }
                (new.id, None, None)
            }
            _ => (current.ai_profile_id, current.model, current.effort),
        };
        let model = if change.model.is_some() { non_empty(change.model) } else { inherited };
        let effort = if new_effort.is_some() { non_empty(new_effort) } else { inherited_effort };
        Ok(sqlx::query(
            // Handed to another AI, it is the latest conversation of that one.
            "UPDATE sessions SET ai_profile_id = ?1, model = ?2, node_id = ?3, effort = ?5,
                updated_at = iif(ai_profile_id = ?1, updated_at, ?6),
                remote_session_id = iif(node_id = ?3, remote_session_id, NULL),
                cli_session_id =
                    iif(ai_profile_id = ?1 AND node_id = ?3, cli_session_id, NULL)
             WHERE id = ?4 RETURNING *",
        )
        .bind(profile_id)
        .bind(model)
        .bind(node_id)
        .bind(id)
        .bind(effort)
        .bind(now())
        .try_map(session)
        .fetch_one(&self.db)
        .await?)
    }

    /// The latest `limit` messages, oldest first.
    pub async fn messages(&self, session_id: &str, limit: i64) -> Result<Vec<Message>> {
        // rowid keeps insertion order even when timestamps collide.
        Ok(sqlx::query(
            "SELECT * FROM (SELECT rowid AS seq, * FROM messages WHERE session_id = ?
             ORDER BY rowid DESC LIMIT ?) ORDER BY seq",
        )
        .bind(session_id)
        .bind(limit)
        .try_map(message)
        .fetch_all(&self.db)
        .await?)
    }

    /// The latest `limit` messages, oldest first, after the summary of those that
    /// were compacted, which may be older.
    pub(crate) async fn history(&self, session_id: &str, limit: i64) -> Result<Vec<Message>> {
        let mut messages = self.messages(session_id, limit).await?;
        if messages.iter().any(|m| m.role == Role::System) {
            return Ok(messages);
        }
        let summary = sqlx::query(
            "SELECT * FROM messages WHERE session_id = ? AND role = 'system'
             ORDER BY rowid DESC LIMIT 1",
        )
        .bind(session_id)
        .try_map(message)
        .fetch_optional(&self.db)
        .await?;
        messages.splice(..0, summary);
        Ok(messages)
    }

    pub async fn add_message(
        &self,
        id: &str,
        session_id: &str,
        role: Role,
        content: &str,
    ) -> Result<Message> {
        self.add_message_with(id, session_id, role, content, &[]).await
    }

    pub(crate) async fn add_message_with(
        &self,
        id: &str,
        session_id: &str,
        role: Role,
        content: &str,
        attachments: &[Attachment],
    ) -> Result<Message> {
        let at = now();
        let mut tx = self.db.begin().await?;
        let saved = sqlx::query(
            "INSERT INTO messages (id, session_id, role, content, attachments_json, created_at)
             VALUES (?, ?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(id)
        .bind(session_id)
        .bind(role.as_str())
        .bind(content)
        .bind(attachments_json(attachments))
        .bind(&at)
        .try_map(message)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE sessions SET updated_at = ? WHERE id = ?")
            .bind(&at)
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(saved)
    }

    pub(crate) async fn delete_message(&self, id: &str) -> Result<()> {
        sqlx::query("DELETE FROM messages WHERE id = ?").bind(id).execute(&self.db).await?;
        Ok(())
    }

    pub async fn delete_session(&self, id: &str) -> Result<()> {
        let deleted =
            sqlx::query("DELETE FROM sessions WHERE id = ?").bind(id).execute(&self.db).await?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::not_found("session", id));
        }
        Ok(())
    }

    pub async fn delete_session_message(&self, session_id: &str, id: &str) -> Result<()> {
        let deleted = sqlx::query("DELETE FROM messages WHERE session_id = ? AND id = ?")
            .bind(session_id)
            .bind(id)
            .execute(&self.db)
            .await?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::not_found("message", id));
        }
        Ok(())
    }

    // ---- usage ----

    pub async fn record_usage(&self, session: &Session, usage: &TokenUsageRecord) -> Result<()> {
        sqlx::query(
            "INSERT INTO token_usage (id, ai_profile_id, node_id, session_id, backend_type, provider,
                model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                estimated_cost_usd, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(&session.ai_profile_id)
        .bind(&session.node_id)
        .bind(&session.id)
        .bind(usage.backend_type.as_str())
        .bind(usage.provider.as_str())
        .bind(&usage.model)
        .bind(usage.input_tokens)
        .bind(usage.output_tokens)
        .bind(usage.cache_read_tokens)
        .bind(usage.cache_write_tokens)
        .bind(usage.estimated_cost_usd)
        .bind(now())
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// What each provider has cost on a node since `from`, by the provider's name.
    pub async fn costs_since(
        &self,
        node_id: &str,
        from: DateTime<Utc>,
    ) -> Result<HashMap<String, f64>> {
        let costs: Vec<(String, f64)> = sqlx::query_as(
            "SELECT provider, SUM(estimated_cost_usd) FROM token_usage
             WHERE node_id = ? AND created_at >= ? GROUP BY provider",
        )
        .bind(node_id)
        .bind(timestamp(from))
        .fetch_all(&self.db)
        .await?;
        Ok(costs.into_iter().collect())
    }

    /// Keeps what a provider told about its limits, unless something newer is known.
    pub async fn save_quotas(&self, provider: Provider, readings: &[QuotaReading]) -> Result<()> {
        for QuotaReading { bucket, seen_at } in readings {
            sqlx::query(
                r#"INSERT INTO quota_snapshots
                       (provider, bucket_id, label, "window", remaining_percent, reset_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?)
                   ON CONFLICT (provider, bucket_id) DO UPDATE SET
                       label = excluded.label, "window" = excluded."window",
                       remaining_percent = excluded.remaining_percent,
                       reset_at = excluded.reset_at, updated_at = excluded.updated_at
                   WHERE excluded.updated_at >= quota_snapshots.updated_at"#,
            )
            .bind(provider.as_str())
            .bind(&bucket.id)
            .bind(&bucket.label)
            .bind(&bucket.window)
            .bind(bucket.remaining_percent)
            .bind(&bucket.reset_at)
            .bind(timestamp(*seen_at))
            .execute(&self.db)
            .await?;
        }
        Ok(())
    }

    /// The last known limits of a provider, including those that were reset since.
    pub async fn quotas(&self, provider: Provider) -> Result<Vec<QuotaReading>> {
        let rows = sqlx::query("SELECT * FROM quota_snapshots WHERE provider = ?")
            .bind(provider.as_str())
            .try_map(|r: SqliteRow| {
                let remaining_percent: f64 = r.try_get("remaining_percent")?;
                let bucket = QuotaBucket {
                    id: r.try_get("bucket_id")?,
                    label: r.try_get("label")?,
                    window: r.try_get("window")?,
                    used_percent: 100.0 - remaining_percent,
                    remaining_percent,
                    reset_at: r.try_get("reset_at")?,
                };
                Ok(QuotaReading { bucket, seen_at: parsed(&r, "updated_at")? })
            })
            .fetch_all(&self.db)
            .await?;
        Ok(rows)
    }

    pub async fn delete_quota(&self, provider: Provider, reading: &QuotaReading) -> Result<()> {
        // Not if it was replaced in the meantime.
        sqlx::query(
            "DELETE FROM quota_snapshots WHERE provider = ? AND bucket_id = ? AND updated_at = ?",
        )
        .bind(provider.as_str())
        .bind(&reading.bucket.id)
        .bind(timestamp(reading.seen_at))
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Totals for `from <= created_at < to`, also split by `group_by`. Days
    /// are those of a zone that is `offset` minutes ahead of UTC.
    pub async fn usage_summary(
        &self,
        from: Option<DateTime<Utc>>,
        to: Option<DateTime<Utc>>,
        group_by: &str,
        offset: i32,
    ) -> Result<UsageSummary> {
        let day = format!("date(created_at, '{offset:+} minutes')");
        // Only these literals and a number ever reach the SQL text.
        let key = match group_by {
            "model" => "model",
            "profile" => "ai_profile_id",
            "backend" => "backend_type",
            "day" => day.as_str(),
            _ => {
                return Err(AppError::bad_request(
                    "group_by must be model, profile, backend or day",
                ))
            }
        };
        let sql = format!(
            "SELECT {key} AS key, COUNT(*) AS requests,
                SUM(input_tokens) AS input_tokens, SUM(output_tokens) AS output_tokens,
                SUM(cache_read_tokens) AS cache_read_tokens,
                SUM(cache_write_tokens) AS cache_write_tokens,
                SUM(estimated_cost_usd) AS estimated_cost_usd
             FROM token_usage
             WHERE (?1 IS NULL OR created_at >= ?1) AND (?2 IS NULL OR created_at < ?2)
             GROUP BY 1 ORDER BY 1"
        );
        let groups = sqlx::query(&sql)
            .bind(from.map(timestamp))
            .bind(to.map(timestamp))
            .try_map(|r: SqliteRow| Ok(UsageGroup { key: r.try_get("key")?, totals: totals(&r)? }))
            .fetch_all(&self.db)
            .await?;
        let totals = groups.iter().fold(UsageTotals::default(), |sum, g| UsageTotals {
            requests: sum.requests + g.totals.requests,
            input_tokens: sum.input_tokens + g.totals.input_tokens,
            output_tokens: sum.output_tokens + g.totals.output_tokens,
            cache_read_tokens: sum.cache_read_tokens + g.totals.cache_read_tokens,
            cache_write_tokens: sum.cache_write_tokens + g.totals.cache_write_tokens,
            estimated_cost_usd: sum.estimated_cost_usd + g.totals.estimated_cost_usd,
        });
        Ok(UsageSummary { group_by: group_by.to_owned(), totals, groups })
    }
}
