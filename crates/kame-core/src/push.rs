//! Push notifications to the user's phones, over Firebase Cloud Messaging.
//!
//! Every server has a copy of the devices and of the service account, so that each
//! can tell of what it does itself while the others are away. To tell the user only
//! once, a server that answers a chat for another one leaves it to that one, and
//! what all servers notice is told by one of them, see [`speaks_for_all`].

use crate::{
    bot_chat::{http_client, root_cause},
    discord::shorten,
    error::{AppError, Result},
    failover, google, periodic,
    settings::trimmed,
    shared_memory, AppState, Core, Store,
};
use axum::{
    extract::State,
    routing::{get, post},
    Json, Router,
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use chrono::{DateTime, TimeDelta, Utc};
use futures::future::join_all;
use kame_protocol::*;
use reqwest::{Client, Method, StatusCode};
use ring::{rand::SystemRandom, signature};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{ErrorKind, Write},
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::task::JoinSet;

const TIMEOUT: Duration = Duration::from_secs(15);
/// For one server, when exchanging devices and the account.
const SYNC_TIMEOUT: Duration = Duration::from_secs(5);
/// How soon a server that was away catches up.
const SYNC_INTERVAL: Duration = Duration::from_secs(60);
const ACCOUNT_FILE: &str = "fcm-service-account.json";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const FCM_URL: &str = "https://fcm.googleapis.com";
const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
/// The channel that the Android app creates for its notifications.
const CHANNEL: &str = "kame_shell_alerts";
/// A message may have 4 KB in all.
const MAX_TITLE_CHARS: usize = 80;
const MAX_BODY_CHARS: usize = 240;
/// The conversations of `kame ask`, whose answers are for an AI.
const ASK_SOURCE: &str = "ask";

const GOOGLE_INTERVAL: Duration = Duration::from_secs(120);
/// How long before its start the user is reminded of an event.
const REMIND_MINUTES: i64 = 10;
/// How old mail may be to still be new.
const NEW_MAIL_MINUTES: i64 = 15;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/push/register", post(register).delete(unregister))
        .route("/push/status", get(get_status))
        .route("/push/config", post(put_config).delete(delete_config))
        .route("/push/test", post(send_test))
        .route("/push/sync", post(receive))
}

// ---- what is kept ----

/// The parts of a service account's key file that are needed. Not `Debug`, as it
/// has a secret.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct ServiceAccount {
    client_email: String,
    private_key: String,
    project_id: String,
}

impl ServiceAccount {
    fn parse(text: &str) -> Result<Self> {
        let json: Value = serde_json::from_str(text)
            .map_err(|_| AppError::bad_request("서비스 계정 JSON 형식이 올바르지 않습니다."))?;
        let field = |name: &str| {
            trimmed(json[name].as_str()).ok_or_else(|| {
                AppError::bad_request(format!(
                    "서비스 계정 JSON에 '{name}' 항목이 없습니다. Firebase 콘솔 → 프로젝트 설정 → \
                     서비스 계정에서 새 비공개 키를 만드세요."
                ))
            })
        };
        let account = Self {
            client_email: field("client_email")?,
            private_key: field("private_key")?,
            project_id: field("project_id")?,
        };
        account.check()?;
        Ok(account)
    }

    fn check(&self) -> Result<()> {
        let allowed = |c: char| c.is_ascii_alphanumeric() || "-:.".contains(c);
        // It becomes a part of a URL.
        if self.project_id.contains("..") || !self.project_id.chars().all(allowed) {
            return Err(AppError::bad_request("서비스 계정의 'project_id'가 올바르지 않습니다."));
        }
        self.key().map(drop)
    }

    fn key(&self) -> Result<signature::RsaKeyPair> {
        let invalid = || AppError::bad_request("서비스 계정의 'private_key'가 올바르지 않습니다.");
        let base64: String =
            self.private_key.lines().map(str::trim).filter(|l| !l.starts_with("-----")).collect();
        let der = STANDARD.decode(base64).map_err(|_| invalid())?;
        signature::RsaKeyPair::from_pkcs8(&der).map_err(|_| invalid())
    }

    /// What Google exchanges for an access token.
    fn assertion(&self, at: DateTime<Utc>) -> Result<String> {
        let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let claims = json!({
            "iss": self.client_email,
            "scope": SCOPE,
            "aud": TOKEN_URL,
            "iat": at.timestamp(),
            "exp": at.timestamp() + 3600,
        });
        let signed = format!("{}.{}", part(json!({"alg": "RS256", "typ": "JWT"})), part(claims));
        let key = self.key()?;
        let mut signature = vec![0; key.public().modulus_len()];
        key.sign(
            &signature::RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            signed.as_bytes(),
            &mut signature,
        )
        .map_err(AppError::internal)?;
        Ok(format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }
}

/// The contents of [`ACCOUNT_FILE`]. Without an account it was removed then, or
/// never there if `updated_at` is empty. The order is that of age; of two from the
/// same moment all servers pick the same.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Config {
    updated_at: String,
    service_account: Option<ServiceAccount>,
}

async fn config(store: &Store) -> Result<Config> {
    match tokio::fs::read(store.data_dir().join(ACCOUNT_FILE)).await {
        Ok(text) => Ok(serde_json::from_slice(&text).unwrap_or_else(|error| {
            tracing::warn!(%error, "ignored an unreadable {ACCOUNT_FILE}");
            Config::default()
        })),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Config::default()),
        Err(error) => Err(AppError::internal(error)),
    }
}

/// Only to be called while `access` is locked.
fn save_config(store: &Store, config: &Config) -> Result<()> {
    let text = serde_json::to_vec_pretty(config).map_err(AppError::internal)?;
    write_private(&store.data_dir().join(ACCOUNT_FILE), &text).map_err(AppError::internal)
}

/// Replaces a file as a whole, which only its owner may read.
fn write_private(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let new = path.with_extension("tmp");
    // One that was left behind would keep its permissions.
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&new)?;
    file.write_all(text)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(new, path)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Prefs {
    permissions: bool,
    reply_done: bool,
    worker_done: bool,
    node_offline: bool,
    /// Calendar, mail and automations.
    google: bool,
    /// The names of servers that may go offline unnoticed. Their ids would not do,
    /// as each server knows the others by its own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    muted_nodes: Vec<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            permissions: true,
            reply_done: true,
            worker_done: true,
            node_offline: true,
            google: true,
            muted_nodes: Vec::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, sqlx::FromRow)]
struct Device {
    device_id: String,
    token: String,
    platform: String,
    device_name: Option<String>,
    /// JSON of [`Prefs`].
    prefs: String,
    updated_at: String,
    deleted: bool,
}

impl Device {
    fn wants(&self, event: Event) -> bool {
        let prefs: Prefs = serde_json::from_str(&self.prefs).unwrap_or_default();
        match event {
            Event::Permission => prefs.permissions,
            Event::ReplyDone => prefs.reply_done,
            Event::WorkerDone => prefs.worker_done,
            Event::NodeOffline => prefs.node_offline,
            Event::Automation | Event::Calendar | Event::Mail => prefs.google,
            Event::Test => true,
        }
    }

    fn mutes(&self, node_name: &str) -> bool {
        let prefs: Prefs = serde_json::from_str(&self.prefs).unwrap_or_default();
        prefs.muted_nodes.iter().any(|muted| muted.to_lowercase() == node_name.to_lowercase())
    }
}

/// Those to send to. A token that two of them have is there once.
async fn active_devices(store: &Store) -> Result<Vec<Device>> {
    let mut devices: Vec<Device> =
        sqlx::query_as("SELECT * FROM push_devices WHERE deleted = 0 ORDER BY updated_at DESC")
            .fetch_all(&store.db)
            .await?;
    let mut seen = HashSet::new();
    devices.retain(|device| seen.insert(device.token.clone()));
    Ok(devices)
}

/// Forgets a device, unless it has another token by now.
async fn retire(store: &Store, device: &Device) -> Result<()> {
    sqlx::query(
        "UPDATE push_devices SET deleted = 1, token = '', device_name = NULL, updated_at = ?
         WHERE device_id = ? AND token = ?",
    )
    .bind(google::now_after(&device.updated_at))
    .bind(&device.device_id)
    .bind(&device.token)
    .execute(&store.db)
    .await?;
    Ok(())
}

// ---- routes ----

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Platform {
    Android,
    Ios,
}

#[derive(Deserialize)]
struct Register {
    token: String,
    platform: Platform,
    device_id: String,
    device_name: Option<String>,
    /// Unchanged if left out.
    prefs: Option<Prefs>,
}

async fn register(State(core): State<AppState>, Json(body): Json<Register>) -> Result<Json<Value>> {
    let required = |value: &str, name: &str| {
        trimmed(Some(value)).ok_or_else(|| AppError::bad_request(format!("{name} is required")))
    };
    let token = required(&body.token, "token")?;
    let device_id = required(&body.device_id, "device_id")?;
    let platform = match body.platform {
        Platform::Android => "android",
        Platform::Ios => "ios",
    };
    let same: Vec<Device> =
        sqlx::query_as("SELECT * FROM push_devices WHERE device_id = ? OR token = ?")
            .bind(&device_id)
            .bind(&token)
            .fetch_all(&core.store.db)
            .await?;
    let (own, others): (Vec<_>, Vec<_>) = same.into_iter().partition(|d| d.device_id == device_id);
    // An app that was installed anew has a new id, and may still have its token.
    for other in &others {
        retire(&core.store, other).await?;
    }
    let prefs = body.prefs.map(|prefs| json!(prefs).to_string());
    sqlx::query(
        "INSERT INTO push_devices (device_id, token, platform, device_name, prefs, updated_at)
         VALUES (?1, ?2, ?3, ?4, COALESCE(?5, '{}'), ?6)
         ON CONFLICT (device_id) DO UPDATE SET token = ?2, platform = ?3,
            device_name = COALESCE(?4, device_name), prefs = COALESCE(?5, prefs),
            updated_at = ?6, deleted = 0",
    )
    .bind(&device_id)
    .bind(&token)
    .bind(platform)
    .bind(trimmed(body.device_name.as_deref()))
    .bind(prefs)
    .bind(google::now_after(own.first().map_or("", |d| &d.updated_at)))
    .execute(&core.store.db)
    .await?;
    sync_soon(core);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Unregister {
    token: Option<String>,
    device_id: Option<String>,
}

async fn unregister(
    State(core): State<AppState>,
    Json(body): Json<Unregister>,
) -> Result<Json<Value>> {
    let (token, device_id) = (trimmed(body.token.as_deref()), trimmed(body.device_id.as_deref()));
    if token.is_none() && device_id.is_none() {
        return Err(AppError::bad_request("token or device_id is required"));
    }
    let gone: Vec<Device> = sqlx::query_as(
        "SELECT * FROM push_devices WHERE deleted = 0 AND (token = ? OR device_id = ?)",
    )
    .bind(token)
    .bind(device_id)
    .fetch_all(&core.store.db)
    .await?;
    for device in &gone {
        retire(&core.store, device).await?;
    }
    sync_soon(core);
    Ok(Json(json!({"ok": true})))
}

#[derive(Serialize)]
struct Status {
    configured: bool,
    project_id: Option<String>,
    device_count: usize,
}

async fn get_status(State(core): State<AppState>) -> Result<Json<Status>> {
    let project_id = config(&core.store).await?.service_account.map(|a| a.project_id);
    let device_count = active_devices(&core.store).await?.len();
    Ok(Json(Status { configured: project_id.is_some(), project_id, device_count }))
}

#[derive(Deserialize)]
struct SaveConfig {
    service_account_json: String,
}

async fn put_config(
    State(core): State<AppState>,
    Json(body): Json<SaveConfig>,
) -> Result<Json<Value>> {
    let account = ServiceAccount::parse(&body.service_account_json)?;
    let project_id = account.project_id.clone();
    replace_account(&core, Some(account)).await?;
    sync_soon(core);
    Ok(Json(json!({"configured": true, "project_id": project_id})))
}

async fn delete_config(State(core): State<AppState>) -> Result<Json<Value>> {
    replace_account(&core, None).await?;
    sync_soon(core);
    Ok(Json(json!({"configured": false})))
}

async fn replace_account(core: &Core, service_account: Option<ServiceAccount>) -> Result<()> {
    let mut access = core.push.access.lock().await;
    let old = config(&core.store).await?;
    if old.service_account == service_account {
        return Ok(());
    }
    let updated_at = google::now_after(&old.updated_at);
    save_config(&core.store, &Config { updated_at, service_account })?;
    *access = None;
    Ok(())
}

async fn send_test(State(core): State<AppState>) -> Result<Json<Report>> {
    let Some(account) = config(&core.store).await?.service_account else {
        return Err(AppError::bad_request("Firebase 서비스 계정이 설정되어 있지 않습니다."));
    };
    let alert = Alert {
        event: Event::Test,
        title: "KAME 테스트 알림".into(),
        body: "푸시 알림이 정상적으로 연결되었습니다.".into(),
        session_id: None,
        node_id: Some(core.local_node_id.clone()),
    };
    let devices = active_devices(&core.store).await?;
    Ok(Json(core.push.send(&core.store, &account, &devices, &alert).await))
}

// ---- sync ----

/// What servers tell each other, with the secret, which only paired ones get.
#[derive(Serialize, Deserialize)]
struct Shared {
    config: Config,
    devices: Vec<Device>,
}

impl Shared {
    async fn load(store: &Store) -> Result<Self> {
        let devices = sqlx::query_as("SELECT * FROM push_devices").fetch_all(&store.db).await?;
        Ok(Self { config: config(store).await?, devices })
    }
}

/// Takes what is newer, and answers with the newest.
async fn receive(State(core): State<AppState>, Json(theirs): Json<Shared>) -> Result<Json<Shared>> {
    if merge(&core, theirs).await? {
        // The sender may not know all servers. This ends once nobody learns anything.
        sync_soon(core.clone());
    }
    Ok(Json(Shared::load(&core.store).await?))
}

/// Returns whether any of it was newer than ours.
async fn merge(core: &Core, theirs: Shared) -> Result<bool> {
    let mut changed = false;
    let mut new = theirs.config;
    if !new.updated_at.is_empty() {
        new.updated_at = failover::normalized(&new.updated_at)?;
        if let Some(account) = &new.service_account {
            account.check()?;
        }
        let mut access = core.push.access.lock().await;
        if new > config(&core.store).await? {
            save_config(&core.store, &new)?;
            *access = None;
            changed = true;
        }
    }
    for device in theirs.devices {
        let merged = sqlx::query(
            "INSERT INTO push_devices
                (device_id, token, platform, device_name, prefs, updated_at, deleted)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (device_id) DO UPDATE SET token = excluded.token,
                platform = excluded.platform, device_name = excluded.device_name,
                prefs = excluded.prefs, updated_at = excluded.updated_at, deleted = excluded.deleted
             WHERE (excluded.updated_at, excluded.deleted, excluded.token, excluded.prefs)
                 > (push_devices.updated_at, push_devices.deleted, push_devices.token,
                    push_devices.prefs)",
        )
        .bind(&device.device_id)
        .bind(&device.token)
        .bind(&device.platform)
        .bind(&device.device_name)
        .bind(&device.prefs)
        .bind(failover::normalized(&device.updated_at)?)
        .bind(device.deleted)
        .execute(&core.store.db)
        .await?;
        changed |= merged.rows_affected() > 0;
    }
    Ok(changed)
}

/// Keeps catching up until the returned set is dropped.
pub(crate) fn spawn_sync(core: AppState) -> JoinSet<()> {
    periodic::spawn(core, SYNC_INTERVAL, |core| async move { sync_logged(&core).await })
}

fn sync_soon(core: AppState) {
    tokio::spawn(async move { sync_logged(&core).await });
}

async fn sync_logged(core: &Core) {
    if let Err(error) = sync(core).await {
        tracing::warn!(%error, "cannot sync the push settings");
    }
}

/// Exchanges everything with every server we have access to.
async fn sync(core: &Core) -> Result<()> {
    let peers = shared_memory::peers(core).await?;
    // If one of them knew more, those asked before it do not know that yet.
    for _ in 0..2 {
        let ours = Shared::load(&core.store).await?;
        let exchanges = peers.iter().map(async |(name, remote)| {
            let Ok(remote) = remote else { return false };
            let request = remote.request(Method::POST, "/push/sync").timeout(SYNC_TIMEOUT);
            let exchanged = async {
                let theirs = remote.decode(remote.send(request.json(&ours)).await?)?;
                merge(core, theirs).await
            };
            // Such as one that is off, or too old for this.
            exchanged.await.unwrap_or_else(|error| {
                tracing::debug!(%error, name, "cannot sync the push settings with a server");
                false
            })
        });
        if !join_all(exchanges).await.contains(&true) {
            break;
        }
    }
    Ok(())
}

// ---- sending ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Event {
    Permission,
    ReplyDone,
    WorkerDone,
    NodeOffline,
    Automation,
    Calendar,
    Mail,
    Test,
}

impl Event {
    fn name(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::ReplyDone => "reply_done",
            Self::WorkerDone => "worker_done",
            Self::NodeOffline => "node_offline",
            Self::Automation => "automation",
            Self::Calendar => "calendar",
            Self::Mail => "mail",
            Self::Test => "test",
        }
    }
}

struct Alert {
    event: Event,
    title: String,
    body: String,
    session_id: Option<String>,
    node_id: Option<String>,
}

impl Alert {
    fn message(&self, token: &str) -> Value {
        // The values have to be texts.
        let mut data = json!({"event_type": self.event.name()});
        for (name, id) in [("session_id", &self.session_id), ("node_id", &self.node_id)] {
            if let Some(id) = id {
                data[name] = json!(id);
            }
        }
        json!({"message": {
            "token": token,
            "notification": {
                "title": one_line(&self.title, MAX_TITLE_CHARS),
                "body": one_line(&self.body, MAX_BODY_CHARS),
            },
            "data": data,
            "android": {"priority": "high", "notification": {"channel_id": CHANNEL}},
            "apns": {"payload": {"aps": {"sound": "default"}}},
        }})
    }
}

fn one_line(text: &str, max: usize) -> String {
    // No need to look through all of a long reply.
    let words: Vec<&str> = text.split_whitespace().take(max).collect();
    shorten(&words.join(" "), max)
}

#[derive(Default, Serialize)]
struct Report {
    sent: usize,
    failed: usize,
    errors: Vec<String>,
}

enum Failure {
    /// The app was removed from the device, or has another token.
    Unregistered,
    Other(String),
}

/// An access token for the account it is of.
struct Access {
    account: ServiceAccount,
    token: String,
    /// By the wall clock, as others stand still while the machine is asleep.
    until: DateTime<Utc>,
}

/// Suppresses repeated offline alerts for the same node while it flaps.
const NODE_OFFLINE_COOLDOWN: Duration = Duration::from_secs(300);

pub(crate) struct Push {
    client: Client,
    api: OnceLock<String>,
    /// Held while getting a new one, and while changing the account.
    access: tokio::sync::Mutex<Option<Access>>,
    /// Sessions that another server waits for, with how many requests do.
    relayed: Mutex<HashMap<String, usize>>,
    told: tokio::sync::Mutex<Told>,
    node_offline_at: Mutex<HashMap<String, std::time::Instant>>,
}

/// Another server tells the user about a session for as long as this is alive.
pub(crate) struct Relayed {
    push: Arc<Push>,
    session_id: String,
}

impl Drop for Relayed {
    fn drop(&mut self) {
        let mut relayed = self.push.relayed.lock().unwrap();
        if let Some(count) = relayed.get_mut(&self.session_id) {
            *count -= 1;
            if *count == 0 {
                relayed.remove(&self.session_id);
            }
        }
    }
}

impl Push {
    pub fn new() -> reqwest::Result<Self> {
        Ok(Self {
            client: http_client(TIMEOUT)?,
            api: OnceLock::new(),
            access: Default::default(),
            relayed: Mutex::default(),
            told: Default::default(),
            node_offline_at: Mutex::default(),
        })
    }

    fn allow_node_offline(&self, node_id: &str) -> bool {
        let now = std::time::Instant::now();
        let mut last = self.node_offline_at.lock().unwrap();
        if last.get(node_id).is_some_and(|at| now.duration_since(*at) < NODE_OFFLINE_COOLDOWN) {
            return false;
        }
        last.insert(node_id.to_owned(), now);
        true
    }

    pub fn set_api(&self, base_url: &str) {
        let _ = self.api.set(base_url.trim_end_matches('/').to_owned());
    }

    /// Leaves telling about a session to the server that asked for it. Once that is
    /// gone its request ends, and with it this.
    pub fn relay(self: &Arc<Self>, session_id: &str) -> Relayed {
        *self.relayed.lock().unwrap().entry(session_id.to_owned()).or_default() += 1;
        Relayed { push: self.clone(), session_id: session_id.to_owned() }
    }

    fn is_relayed(&self, session_id: &str) -> bool {
        self.relayed.lock().unwrap().contains_key(session_id)
    }

    /// Tells the devices that want to know, without anyone waiting for it.
    fn dispatch(self: &Arc<Self>, store: &Store, alert: Alert) {
        self.dispatch_to(store, alert, |_| true);
    }

    /// Like `dispatch`, but only to some of the devices.
    fn dispatch_to(
        self: &Arc<Self>,
        store: &Store,
        alert: Alert,
        chosen: impl Fn(&Device) -> bool + Send + Sync + 'static,
    ) {
        let (push, store) = (self.clone(), store.clone());
        tokio::spawn(async move {
            let sent = async {
                let Some(account) = config(&store).await?.service_account else { return Ok(()) };
                let mut devices = active_devices(&store).await?;
                devices.retain(|device| device.wants(alert.event) && chosen(device));
                if devices.is_empty() {
                    return Ok(());
                }
                let report = push.send(&store, &account, &devices, &alert).await;
                for error in report.errors {
                    tracing::warn!(error, event = alert.event.name(), "cannot send a push");
                }
                Ok::<_, AppError>(())
            };
            if let Err(error) = sent.await {
                tracing::warn!(%error, "cannot send pushes");
            }
        });
    }

    async fn send(
        &self,
        store: &Store,
        account: &ServiceAccount,
        devices: &[Device],
        alert: &Alert,
    ) -> Report {
        let access = match self.access_token(account).await {
            Ok(access) => access,
            Err(error) => {
                return Report { sent: 0, failed: devices.len(), errors: vec![error.message] }
            }
        };
        let sends = devices.iter().map(|d| self.send_to(account, &access, alert.message(&d.token)));
        let mut report = Report::default();
        for (device, outcome) in devices.iter().zip(join_all(sends).await) {
            let name = device.device_name.as_ref().unwrap_or(&device.device_id);
            let error = match outcome {
                Ok(()) => {
                    report.sent += 1;
                    continue;
                }
                Err(Failure::Unregistered) => {
                    // The other servers learn of it with the next sync.
                    if let Err(error) = retire(store, device).await {
                        tracing::warn!(%error, "cannot forget a device");
                    }
                    "등록이 만료되어 기기를 제거했습니다.".to_owned()
                }
                Err(Failure::Other(error)) => error,
            };
            report.failed += 1;
            report.errors.push(format!("{name}: {error}"));
        }
        report
    }

    async fn send_to(
        &self,
        account: &ServiceAccount,
        access: &str,
        message: Value,
    ) -> std::result::Result<(), Failure> {
        let base = self.api.get().map_or(FCM_URL, String::as_str);
        let url = format!("{base}/v1/projects/{}/messages:send", account.project_id);
        let request = self.client.post(url).bearer_auth(access).json(&message);
        let response = request.send().await.map_err(|e| Failure::Other(root_cause(e)))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let reply: Value = response.json().await.unwrap_or_default();
        let error = &reply["error"];
        let unregistered = error["details"]
            .as_array()
            .is_some_and(|all| all.iter().any(|d| d["errorCode"] == "UNREGISTERED"));
        if unregistered || status == StatusCode::NOT_FOUND {
            return Err(Failure::Unregistered);
        }
        if status == StatusCode::UNAUTHORIZED {
            // The next one tries with a new token.
            self.access.lock().await.take_if(|kept| kept.token == access);
        }
        let reason = error["message"].as_str().unwrap_or("알 수 없는 오류");
        Err(Failure::Other(format!("FCM 오류({status}): {reason}")))
    }

    async fn access_token(&self, account: &ServiceAccount) -> Result<String> {
        let mut access = self.access.lock().await;
        let now = Utc::now();
        if let Some(kept) = access.as_ref().filter(|a| a.account == *account && now < a.until) {
            return Ok(kept.token.clone());
        }
        let failed = |why: String| {
            AppError::new(StatusCode::BAD_GATEWAY, format!("Google 인증에 실패했습니다: {why}"))
        };
        let url = self.api.get().map_or_else(|| TOKEN_URL.to_owned(), |api| format!("{api}/token"));
        let form = [
            ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
            ("assertion", &account.assertion(now)?),
        ];
        let response =
            self.client.post(url).form(&form).send().await.map_err(|e| failed(root_cause(e)))?;
        let status = response.status();
        let reply: Value = response.json().await.unwrap_or_default();
        let Some(token) = reply["access_token"].as_str().filter(|_| status.is_success()) else {
            let why = reply["error_description"].as_str().or(reply["error"].as_str());
            return Err(failed(why.map_or_else(|| status.to_string(), str::to_owned)));
        };
        // A little early, so that it does not expire on its way.
        let seconds = reply["expires_in"].as_i64().unwrap_or(3600).clamp(0, 3600) - 60;
        *access = Some(Access {
            account: account.clone(),
            token: token.to_owned(),
            until: now + TimeDelta::seconds(seconds),
        });
        Ok(token.to_owned())
    }
}

// ---- what is told ----

async fn ai_name(core: &Core, profile_id: &str) -> String {
    core.store.profile(profile_id).await.map_or_else(|_| "AI".into(), |profile| profile.name)
}

pub(crate) async fn permission_requested(core: &Core, request: &PermissionRequest) {
    if core.push.is_relayed(&request.session_id) {
        return;
    }
    let alert = Alert {
        event: Event::Permission,
        title: format!("{} 승인 요청", ai_name(core, &request.ai_profile_id).await),
        body: format!("{} 사용을 허락할까요? · {}", request.tool_name, request.prompt),
        session_id: Some(request.session_id.clone()),
        node_id: Some(request.node_id.clone()),
    };
    core.push.dispatch(&core.store, alert);
}

/// For a reply that a user asked for, or a notice from outside. Workers and
/// automations tell of their end themselves.
pub(crate) async fn reply_done(core: &Core, message: &Message) {
    if core.push.is_relayed(&message.session_id) {
        return;
    }
    // A notice may have gone to a session that only another server has.
    let session = core.store.session(&message.session_id).await.ok();
    if session.as_ref().is_some_and(|s| s.source == ASK_SOURCE) {
        return;
    }
    let name = match &session {
        Some(session) => ai_name(core, &session.ai_profile_id).await,
        None => "AI".into(),
    };
    let alert = Alert {
        event: Event::ReplyDone,
        title: format!("{name} 답변 완료"),
        body: message.content.clone(),
        session_id: Some(message.session_id.clone()),
        node_id: session.map(|s| s.node_id),
    };
    core.push.dispatch(&core.store, alert);
}

/// For a worker that the user started. Those of an AI report to its chat.
pub(crate) fn worker_ended(core: &Core, worker: &WorkerInfo) {
    if worker.notify_session_id.is_some() {
        return;
    }
    let (ended, detail) = match worker.status.as_str() {
        "done" => ("완료", &worker.output),
        "failed" => ("실패", &worker.error),
        // The user canceled it, and knows.
        _ => return,
    };
    let alert = Alert {
        event: Event::WorkerDone,
        title: format!("워커 작업 {ended}: {}", worker.title),
        body: detail.clone().unwrap_or_default(),
        session_id: worker.session_id.clone(),
        node_id: Some(worker.node_id.clone()),
    };
    core.push.dispatch(&core.store, alert);
}

pub(crate) fn automation_ended(core: &Core, automation: &Automation, ok: bool, summary: &str) {
    let ended = if ok { "완료" } else { "실패" };
    let alert = Alert {
        event: Event::Automation,
        title: format!("자동화 {ended}: {}", automation.name),
        body: summary.to_owned(),
        session_id: None,
        node_id: Some(automation.node_id.clone()),
    };
    core.push.dispatch(&core.store, alert);
}

pub(crate) async fn nodes_offline(core: &Core, nodes: &[Node]) {
    if nodes.is_empty() {
        return;
    }
    match speaks_for_all(core).await {
        Ok(true) => {}
        Ok(false) => return,
        Err(error) => return tracing::warn!(%error, "cannot tell which server sends pushes"),
    }
    for node in nodes {
        if !core.push.allow_node_offline(&node.id) {
            continue;
        }
        let alert = Alert {
            event: Event::NodeOffline,
            title: "서버 연결 끊김".into(),
            body: format!("'{}' 서버가 응답하지 않습니다.", node.name),
            session_id: None,
            node_id: Some(node.id.clone()),
        };
        let name = node.name.clone();
        core.push.dispatch_to(&core.store, alert, move |device| !device.mutes(&name));
    }
}

/// Whether this server tells of what every server notices: the Main Host, or while
/// that is away one of the others. Each knows the rest by other ids, but by the
/// same tokens, so those decide.
async fn speaks_for_all(core: &Core) -> Result<bool> {
    let nodes = core.store.nodes().await?;
    let is_online = |n: &Node| n.id == core.local_node_id || n.mode != NodeMode::Offline;
    let main_host = failover::main_host(core, &nodes).await?;
    match nodes.iter().find(|n| Some(&n.id) == main_host.as_ref()) {
        Some(main_host) if is_online(main_host) => return Ok(main_host.id == core.local_node_id),
        // It is followed without being registered here.
        None if failover::reachable(core).await?.is_some() => return Ok(false),
        _ => {}
    }
    for node in nodes.iter().filter(|n| n.id != core.local_node_id && is_online(n)) {
        let token = core.store.node_api_token(&node.id).await?;
        if token.is_some_and(|token| token < core.token) {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---- calendar and mail ----

/// What the user was told of already.
#[derive(Default)]
struct Told {
    /// Since when this server looks, so that older mail is not taken for new.
    since: Option<DateTime<Utc>>,
    ids: HashSet<String>,
}

/// Looks for new mail and events that are about to start, until the returned set
/// is dropped.
pub(crate) fn spawn_google_alerts(core: AppState) -> JoinSet<()> {
    periodic::spawn(core, GOOGLE_INTERVAL, |core| async move {
        if let Err(error) = tell_of_google(&core).await {
            tracing::debug!(%error, "cannot look for news from Google");
        }
    })
}

pub(crate) async fn tell_of_google(core: &Core) -> Result<()> {
    let told = &mut *core.push.told.lock().await;
    let wanted = config(&core.store).await?.service_account.is_some()
        && active_devices(&core.store).await?.iter().any(|d| d.wants(Event::Mail))
        && speaks_for_all(core).await?
        && google::is_connected(core).await;
    if !wanted {
        *told = Told::default();
        return Ok(());
    }
    let now = Utc::now();
    let since = (*told.since.get_or_insert(now)).max(now - TimeDelta::minutes(NEW_MAIL_MINUTES));
    let soon = now + TimeDelta::minutes(REMIND_MINUTES);
    let (mails, events) = tokio::join!(
        google::ask(
            core,
            GoogleRequest::Mail {
                query: Some(format!("{} after:{}", google::UNREAD, since.timestamp())),
                limit: None,
            },
        ),
        google::ask(
            core,
            GoogleRequest::Events {
                from: Some(now.to_rfc3339()),
                to: Some(soon.to_rfc3339()),
                query: None,
            },
        ),
    );
    // One of the two may not have been consented to.
    let mut news = Vec::new();
    for mail in mails.map(|reply| reply.mails).unwrap_or_default() {
        news.push((mail.id, Event::Mail, format!("새 메일: {}", mail.from), mail.subject));
    }
    for event in events.map(|reply| reply.events).unwrap_or_default() {
        let Ok(start) = DateTime::parse_from_rfc3339(&event.start) else { continue };
        if event.all_day || start <= now || start > soon {
            continue;
        }
        let place = event.location.map(|place| format!(" · {place}")).unwrap_or_default();
        let body = format!("{} 시작{place}", start.format("%H:%M"));
        // One that was moved is told of again.
        let id = format!("{}@{}", event.id, event.start);
        news.push((id, Event::Calendar, format!("곧 시작: {}", event.title), body));
    }
    for (id, event, title, body) in news {
        if told.ids.insert(id) {
            let alert = Alert { event, title, body, session_id: None, node_id: None };
            core.push.dispatch(&core.store, alert);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::now;

    #[test]
    fn prefs_default_to_everything() {
        let device = |prefs: &str| Device {
            device_id: "d".into(),
            token: "t".into(),
            platform: "ios".into(),
            device_name: None,
            prefs: prefs.into(),
            updated_at: now(),
            deleted: false,
        };
        assert!(device("{}").wants(Event::ReplyDone));
        let quiet = device(r#"{"reply_done": false, "google": false}"#);
        assert!(!quiet.wants(Event::ReplyDone) && !quiet.wants(Event::Automation));
        assert!(quiet.wants(Event::Permission) && quiet.wants(Event::Test));
        let muted = device(r#"{"muted_nodes": ["MacBook"]}"#);
        assert!(muted.wants(Event::NodeOffline));
        assert!(muted.mutes("macbook") && !muted.mutes("nas") && !quiet.mutes("macbook"));
    }

    #[test]
    fn long_texts_are_shortened_to_one_line() {
        assert_eq!(one_line("a\n\n b\t c", 80), "a b c");
        assert_eq!(one_line(&"가 ".repeat(500), 10).chars().count(), 10);
    }

    #[test]
    fn a_service_account_needs_all_fields() {
        for (json, missing) in [
            (r#"{"project_id": "p", "private_key": "k"}"#, "client_email"),
            (r#"{"project_id": "p", "client_email": "e"}"#, "private_key"),
            (r#"{"client_email": "e", "private_key": "k", "project_id": " "}"#, "project_id"),
        ] {
            let error = ServiceAccount::parse(json).err().unwrap();
            assert!(error.message.contains(missing), "{error}");
        }
        for json in [
            "no json",
            r#"{"client_email": "e", "private_key": "k", "project_id": "p"}"#,
            r#"{"client_email": "e", "private_key": "k", "project_id": "../p"}"#,
        ] {
            assert!(ServiceAccount::parse(json).is_err(), "{json}");
        }
    }
}
