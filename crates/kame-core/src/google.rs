//! The user's Google account: calendar, mail and files for the AIs.
//!
//! The Main Host answers for all servers. The others pass on what they are asked,
//! and keep a copy of the account to answer by themselves while it is away. The
//! newest one wins whenever two servers talk.

mod data;

pub(crate) use data::UNREAD;

use crate::{
    bot_chat,
    discord::shorten,
    error::{AppError, Result, Silence},
    failover, periodic,
    settings::trimmed,
    store::{now, timestamp},
    AppState, Core, Store,
};
use axum::{
    body::{Body, Bytes},
    extract::{Path, Query, RawQuery, Request, State},
    http::{header, HeaderMap, Method, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, TimeDelta};
use kame_protocol::*;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::task::JoinSet;

const TIMEOUT: Duration = Duration::from_secs(20);
/// For large Drive/attachment downloads up to `MAX_MEDIA`.
const MEDIA_TIMEOUT: Duration = Duration::from_secs(120);
/// For what the Main Host is asked, which itself asks Google several times.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(60);
/// Short, as the user may be waiting for it.
const SYNC_TIMEOUT: Duration = Duration::from_secs(5);
const SYNC_INTERVAL: Duration = Duration::from_secs(60);
/// Marks a request from a follower, which has to be answered where it arrives.
const FORWARDED: &str = "x-kame-forwarded";
/// How long the user may take to give consent.
const CONSENT_TIME: Duration = Duration::from_secs(10 * 60);
/// More consents than anyone has open at a time.
const MAX_PENDING: usize = 16;
/// How long a follower believes what it knows about the account of the Main Host.
const KNOWN_FOR: Duration = Duration::from_secs(5 * 60);
/// Recheck quickly when disconnected so newly linked accounts reach followers promptly.
const UNKNOWN_FOR: Duration = Duration::from_secs(10);
/// How long the parsed calendar list is kept in memory.
const CALENDARS_TTL: Duration = Duration::from_secs(5 * 60);
const REPLY_CACHE_CAP: usize = 64;
const REPLY_TTL_SHORT: Duration = Duration::from_secs(60);
const REPLY_TTL_READ_MAIL: Duration = Duration::from_secs(5 * 60);
const REPLY_TTL_READ_FILE: Duration = Duration::from_secs(2 * 60);
pub(super) const MEDIA_CACHE_MAX_ITEM: usize = 4 * 1024 * 1024;
const MEDIA_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
const MEDIA_CACHE_TTL: Duration = Duration::from_secs(3 * 60);
const MAX_JSON: usize = 32 * 1024 * 1024;
const MAX_FORWARDED: usize = 1024 * 1024;
/// Of a file or an attachment, and of any answer of the Main Host.
pub(super) const MAX_MEDIA: usize = 100 * 1024 * 1024;
const UNKNOWN_TYPE: &str = "application/octet-stream";

const CALENDAR: &str = "https://www.googleapis.com/auth/calendar.events";
const CALENDAR_LIST: &str = "https://www.googleapis.com/auth/calendar.calendarlist.readonly";
const MAIL: &str = "https://www.googleapis.com/auth/gmail.readonly";
const MAIL_MODIFY: &str = "https://www.googleapis.com/auth/gmail.modify";
const MAIL_FULL: &str = "https://mail.google.com/";
const DRIVE: &str = "https://www.googleapis.com/auth/drive.readonly";
const DRIVE_FULL: &str = "https://www.googleapis.com/auth/drive";

#[derive(Clone, Copy)]
enum Service {
    Consent,
    Token,
    Revoke,
    UserInfo,
    Calendar,
    Mail,
    Drive,
}

impl Service {
    /// The real address, and the path below a stand-in.
    fn address(self) -> (&'static str, &'static str) {
        match self {
            Self::Consent => ("https://accounts.google.com/o/oauth2/v2/auth", "/auth"),
            Self::Token => ("https://oauth2.googleapis.com/token", "/token"),
            Self::Revoke => ("https://oauth2.googleapis.com/revoke", "/revoke"),
            Self::UserInfo => ("https://openidconnect.googleapis.com/v1/userinfo", "/userinfo"),
            Self::Calendar => ("https://www.googleapis.com/calendar/v3", "/calendar"),
            Self::Mail => ("https://gmail.googleapis.com/gmail/v1/users/me", "/mail"),
            Self::Drive => ("https://www.googleapis.com/drive/v3", "/drive"),
        }
    }
}

struct Pending {
    verifier: String,
    redirect_uri: String,
    since: Instant,
}

#[derive(Clone, Hash, PartialEq, Eq)]
pub(super) enum ReplyKey {
    Brief(u32),
    Events { from: Option<String>, to: Option<String>, query: Option<String> },
    Mail { query: Option<String>, limit: u32 },
    ReadMail(String),
    Drive {
        query: Option<String>,
        limit: u32,
        folder_id: Option<String>,
        page_token: Option<String>,
    },
    ReadFile(String),
}

impl ReplyKey {
    pub(super) fn from_request(request: &GoogleRequest) -> Option<(Self, Duration)> {
        match request {
            GoogleRequest::Brief { days } => {
                Some((Self::Brief(days.unwrap_or(1).clamp(1, 31)), REPLY_TTL_SHORT))
            }
            GoogleRequest::Events { from, to, query } => Some((
                Self::Events {
                    from: trimmed(from.as_deref()),
                    to: trimmed(to.as_deref()),
                    query: trimmed(query.as_deref()),
                },
                REPLY_TTL_SHORT,
            )),
            GoogleRequest::Mail { query, limit } => Some((
                Self::Mail {
                    query: trimmed(query.as_deref()),
                    limit: limit.unwrap_or(data::DEFAULT_LISTED).clamp(1, data::MAX_LISTED),
                },
                REPLY_TTL_SHORT,
            )),
            GoogleRequest::ReadMail { id } => Some((Self::ReadMail(id.clone()), REPLY_TTL_READ_MAIL)),
            GoogleRequest::Drive { query, limit, folder_id, page_token } => Some((
                Self::Drive {
                    query: trimmed(query.as_deref()),
                    limit: limit.unwrap_or(data::DEFAULT_LISTED).clamp(1, data::MAX_BROWSE),
                    folder_id: folder_id.clone(),
                    page_token: page_token.clone().filter(|t| !t.is_empty()),
                },
                REPLY_TTL_SHORT,
            )),
            GoogleRequest::ReadFile { id } => Some((Self::ReadFile(id.clone()), REPLY_TTL_READ_FILE)),
            GoogleRequest::CreateEvent(_)
            | GoogleRequest::UpdateEvent { .. }
            | GoogleRequest::DeleteEvent { .. }
            | GoogleRequest::ModifyMail { .. }
            | GoogleRequest::EmptyMailTrash
            | GoogleRequest::ModifyDrive { .. }
            | GoogleRequest::EmptyDriveTrash => None,
        }
    }
}

struct Cached<T> {
    value: T,
    inserted: Instant,
    ttl: Duration,
}

impl<T> Cached<T> {
    fn fresh(&self) -> bool {
        self.inserted.elapsed() < self.ttl
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
pub(super) enum MediaKey {
    Drive(String),
    MailAttachment { message: String, id: String },
}

#[derive(Default)]
struct MediaCache {
    entries: HashMap<MediaKey, Cached<(String, Vec<u8>)>>,
    bytes: usize,
}

pub(crate) struct GoogleAdapter {
    client: Client,
    api: OnceLock<String>,
    /// Consents that were asked for, by their `state`.
    pending: Mutex<HashMap<String, Pending>>,
    /// The access token and when to replace it. Held while getting a new one.
    access: tokio::sync::Mutex<Option<(String, Instant)>>,
    /// Whether the Main Host has an account, and since when this is known.
    there: Mutex<Option<(bool, Instant)>>,
    /// Cached `calendarList` response.
    calendars: Mutex<Option<(Vec<data::Calendar>, Instant)>>,
    /// Short-TTL cache for read-only `GoogleReply` responses.
    replies: Mutex<HashMap<ReplyKey, Cached<GoogleReply>>>,
    /// Bounded cache for small Drive files and Gmail attachments.
    media: Mutex<MediaCache>,
}

impl GoogleAdapter {
    pub fn new() -> reqwest::Result<Self> {
        Ok(Self {
            client: bot_chat::http_client(TIMEOUT)?,
            api: OnceLock::new(),
            pending: Mutex::default(),
            access: Default::default(),
            there: Mutex::default(),
            calendars: Mutex::default(),
            replies: Mutex::default(),
            media: Mutex::default(),
        })
    }

    fn cached_calendars(&self) -> Option<Vec<data::Calendar>> {
        let mut cache = self.calendars.lock().unwrap();
        if let Some((list, since)) = cache.as_ref() {
            if since.elapsed() < CALENDARS_TTL {
                return Some(list.clone());
            }
            *cache = None;
        }
        None
    }

    fn cache_calendars(&self, list: Vec<data::Calendar>) {
        *self.calendars.lock().unwrap() = Some((list, Instant::now()));
    }

    pub(super) fn get_reply(&self, key: &ReplyKey) -> Option<GoogleReply> {
        let mut cache = self.replies.lock().unwrap();
        if let Some(entry) = cache.get(key) {
            if entry.fresh() {
                return Some(entry.value.clone());
            }
            cache.remove(key);
        }
        None
    }

    pub(super) fn put_reply(&self, key: ReplyKey, value: GoogleReply, ttl: Duration) {
        let mut cache = self.replies.lock().unwrap();
        cache.retain(|_, entry| entry.fresh());
        if cache.len() >= REPLY_CACHE_CAP && !cache.contains_key(&key) {
            if let Some(oldest) =
                cache.iter().min_by_key(|(_, entry)| entry.inserted).map(|(k, _)| k.clone())
            {
                cache.remove(&oldest);
            }
        }
        cache.insert(key, Cached { value, inserted: Instant::now(), ttl });
    }

    pub(super) fn invalidate_events(&self) {
        self.replies
            .lock()
            .unwrap()
            .retain(|k, _| !matches!(k, ReplyKey::Events { .. } | ReplyKey::Brief(_)));
    }

    pub(super) fn invalidate_mail(&self) {
        self.replies
            .lock()
            .unwrap()
            .retain(|k, _| !matches!(k, ReplyKey::Mail { .. } | ReplyKey::ReadMail(_) | ReplyKey::Brief(_)));
    }

    pub(super) fn invalidate_drive(&self) {
        self.replies.lock().unwrap().retain(|k, _| {
            !matches!(k, ReplyKey::Drive { .. } | ReplyKey::ReadFile(_) | ReplyKey::Brief(_))
        });
    }

    pub(super) fn get_media(&self, key: &MediaKey) -> Option<(String, Vec<u8>)> {
        let mut cache = self.media.lock().unwrap();
        let cache = &mut *cache;
        cache.entries.retain(|_, entry| {
            let keep = entry.fresh();
            if !keep {
                cache.bytes = cache.bytes.saturating_sub(entry.value.1.len());
            }
            keep
        });
        cache.entries.get(key).map(|entry| entry.value.clone())
    }

    pub(super) fn put_media(&self, key: MediaKey, mime_type: String, bytes: Vec<u8>) {
        let size = bytes.len();
        if size > MEDIA_CACHE_MAX_ITEM {
            return;
        }
        let mut cache = self.media.lock().unwrap();
        let cache = &mut *cache;
        cache.entries.retain(|_, entry| {
            let keep = entry.fresh();
            if !keep {
                cache.bytes = cache.bytes.saturating_sub(entry.value.1.len());
            }
            keep
        });
        if let Some(old) = cache.entries.remove(&key) {
            cache.bytes = cache.bytes.saturating_sub(old.value.1.len());
        }
        while cache.bytes + size > MEDIA_CACHE_MAX_BYTES {
            let Some(oldest) = cache
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.inserted)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(removed) = cache.entries.remove(&oldest) {
                cache.bytes = cache.bytes.saturating_sub(removed.value.1.len());
            }
        }
        cache.bytes += size;
        cache.entries.insert(
            key,
            Cached { value: (mime_type, bytes), inserted: Instant::now(), ttl: MEDIA_CACHE_TTL },
        );
    }

    pub(super) fn prune_caches(&self) {
        {
            let mut calendars = self.calendars.lock().unwrap();
            if calendars.as_ref().is_some_and(|(_, since)| since.elapsed() >= CALENDARS_TTL) {
                *calendars = None;
            }
        }
        {
            let mut replies = self.replies.lock().unwrap();
            replies.retain(|_, entry| entry.fresh());
            if replies.is_empty() {
                replies.shrink_to_fit();
            }
        }
        {
            let mut media = self.media.lock().unwrap();
            let media = &mut *media;
            media.entries.retain(|_, entry| {
                let keep = entry.fresh();
                if !keep {
                    media.bytes = media.bytes.saturating_sub(entry.value.1.len());
                }
                keep
            });
            if media.entries.is_empty() {
                media.bytes = 0;
                media.entries.shrink_to_fit();
            }
        }
    }

    pub(super) fn clear_caches(&self) {
        *self.calendars.lock().unwrap() = None;
        self.replies.lock().unwrap().clear();
        let mut media = self.media.lock().unwrap();
        media.entries.clear();
        media.bytes = 0;
        drop(media);
        *self.there.lock().unwrap() = None;
    }

    pub fn set_api(&self, base_url: &str) {
        let _ = self.api.set(base_url.trim_end_matches('/').to_owned());
    }

    /// Each segment is escaped, as ids come from AIs.
    fn url(&self, service: Service, segments: &[&str]) -> Result<Url> {
        let (real, path) = service.address();
        let base = self.api.get().map_or_else(|| real.to_owned(), |api| format!("{api}{path}"));
        let mut url = Url::parse(&base).map_err(AppError::internal)?;
        if segments.iter().any(|s| matches!(*s, "" | "." | "..")) {
            return Err(AppError::bad_request("ID가 올바르지 않습니다."));
        }
        if let Ok(mut path) = url.path_segments_mut() {
            path.extend(segments);
        }
        Ok(url)
    }
}

// ---- the account ----

/// With its secrets, which only paired servers are sent. Not `Debug` for that reason.
#[derive(Serialize, Deserialize)]
struct Saved {
    client_id: String,
    client_secret: String,
    refresh_token: Option<String>,
    email: Option<String>,
    scopes: String,
    updated_at: String,
}

impl Saved {
    fn has(&self, scope: &str) -> bool {
        self.refresh_token.is_some() && self.scopes.split_whitespace().any(|s| s == scope)
    }

    /// Of two from the same moment all servers pick the same.
    fn is_newer_than(&self, other: &Self) -> bool {
        let version = |s: &Self| {
            let texts = [&s.updated_at, &s.client_id, &s.client_secret].map(String::clone);
            (texts, s.refresh_token.clone())
        };
        version(self) > version(other)
    }

    /// The same client without access to an account.
    fn without_access(self, updated_at: String) -> Self {
        Self { refresh_token: None, email: None, scopes: String::new(), updated_at, ..self }
    }

    fn public(self) -> GoogleAccount {
        GoogleAccount {
            connected: self.refresh_token.is_some(),
            has_client_secret: true,
            calendar: self.has(CALENDAR) && self.has(CALENDAR_LIST),
            mail: self.has(MAIL) || self.has(MAIL_MODIFY) || self.has(MAIL_FULL),
            mail_modify: self.has(MAIL_MODIFY) || self.has(MAIL_FULL),
            mail_delete: self.has(MAIL_FULL),
            drive: self.has(DRIVE) || self.has(DRIVE_FULL),
            drive_modify: self.has(DRIVE_FULL),
            client_id: Some(self.client_id),
            email: self.email,
        }
    }
}

async fn find(store: &Store) -> Result<Option<Saved>> {
    let saved = |r: SqliteRow| {
        Ok(Saved {
            client_id: r.try_get("client_id")?,
            client_secret: r.try_get("client_secret")?,
            refresh_token: r.try_get("refresh_token")?,
            email: r.try_get("email")?,
            scopes: r.try_get("scopes")?,
            updated_at: r.try_get("updated_at")?,
        })
    };
    let query = sqlx::query("SELECT * FROM google_account WHERE id = 'default'");
    Ok(query.try_map(saved).fetch_optional(&store.db).await?)
}

/// Replaces the account. Only to be called while `access` is locked.
async fn save(core: &Core, account: &Saved) -> Result<()> {
    sqlx::query(
        "INSERT OR REPLACE INTO google_account
            (id, client_id, client_secret, refresh_token, email, scopes, updated_at)
         VALUES ('default', ?, ?, ?, ?, ?, ?)",
    )
    .bind(&account.client_id)
    .bind(&account.client_secret)
    .bind(&account.refresh_token)
    .bind(&account.email)
    .bind(&account.scopes)
    .bind(&account.updated_at)
    .execute(&core.store.db)
    .await?;
    core.google.clear_caches();
    Ok(())
}

/// The moment right after `time`.
fn just_after(time: &str) -> String {
    let time = DateTime::parse_from_rfc3339(time);
    time.map(|t| timestamp(t.to_utc() + TimeDelta::milliseconds(1))).unwrap_or_default()
}

/// Now, but newer than `old` even if that came from a server whose clock is ahead.
pub(crate) fn now_after(old: &str) -> String {
    just_after(old).max(now())
}

async fn own_account(core: &Core) -> Result<GoogleAccount> {
    Ok(find(&core.store).await?.map(Saved::public).unwrap_or_default())
}

fn not_connected() -> AppError {
    AppError::conflict(
        "Google 계정이 연결되어 있지 않습니다. 설정 → 연동 & 자동화 → Google 연동에서 연결하세요.",
    )
}

// ---- sync ----

/// Keeps catching up until the returned set is dropped.
pub(crate) fn spawn_sync(core: AppState) -> JoinSet<()> {
    periodic::spawn(core, SYNC_INTERVAL, |core| async move {
        core.google.prune_caches();
        catch_up(&core).await;
    })
}

/// Exchanges the account with the Main Host, if there is one. When that fails, a
/// later attempt makes up for it.
pub(crate) async fn catch_up(core: &Core) {
    match sync(core).await {
        Ok(()) => {}
        // The heartbeat already tells of it.
        Err(error) if error.silence.is_some() => {
            tracing::debug!(%error, "cannot sync the Google account")
        }
        Err(error) => tracing::warn!(%error, "cannot sync the Google account"),
    }
}

async fn sync(core: &Core) -> Result<()> {
    let Some(host) = failover::followed(core).await? else { return Ok(()) };
    let ours = find(&core.store).await?;
    let request = host.request(Method::POST, "/integrations/google/sync").timeout(SYNC_TIMEOUT);
    let theirs = host.decode(host.send(request.json(&ours)).await?)?;
    merge(core, theirs).await?;
    Ok(())
}

/// Takes the account of a follower if it is newer, and answers with the newest.
async fn receive(
    State(core): State<AppState>,
    Json(theirs): Json<Option<Saved>>,
) -> Result<Json<Option<Saved>>> {
    Ok(Json(merge(&core, theirs).await?))
}

/// Keeps the newer account, and returns it.
async fn merge(core: &Core, theirs: Option<Saved>) -> Result<Option<Saved>> {
    let mut current = core.google.access.lock().await;
    let ours = find(&core.store).await?;
    let Some(mut theirs) = theirs else { return Ok(ours) };
    theirs.updated_at = failover::normalized(&theirs.updated_at)?;
    if ours.as_ref().is_some_and(|ours| !theirs.is_newer_than(ours)) {
        return Ok(ours);
    }
    *current = None;
    save(core, &theirs).await?;
    Ok(Some(theirs))
}

/// Whether to do here what the Main Host was asked for, as it is away. What must
/// not happen twice is only done if it cannot have done it already.
fn falls_back(error: &AppError, repeatable: bool) -> bool {
    match error.silence {
        Some(Silence::NotConnected) => true,
        Some(Silence::NoAnswer) => repeatable,
        None => false,
    }
}

/// Doing it again changes nothing, unlike adding an event or emptying a trash,
/// which could take what was put there in between.
fn is_repeatable(request: &GoogleRequest) -> bool {
    !matches!(
        request,
        GoogleRequest::CreateEvent(_)
            | GoogleRequest::EmptyMailTrash
            | GoogleRequest::EmptyDriveTrash
    )
}

/// Whether AIs should be told about it. A follower asks the Main Host now and then.
pub(crate) async fn is_connected(core: &Core) -> bool {
    let own = async || own_account(core).await.is_ok_and(|a| a.connected);
    let host = match failover::reachable(core).await {
        Ok(Some(host)) => host,
        Ok(None) => return own().await,
        Err(_) => return false,
    };
    let known = *core.google.there.lock().unwrap();
    if let Some((connected, since)) = known {
        let ttl = if connected { KNOWN_FOR } else { UNKNOWN_FOR };
        if since.elapsed() < ttl {
            return connected;
        }
    }
    let request = host.request(Method::GET, "/integrations/google").header(FORWARDED, "1");
    let reply = host.send(request.timeout(Duration::from_secs(2))).await;
    let connected = match reply {
        Ok(account) => {
            let connected = account["connected"] == true;
            if connected && !own().await {
                catch_up(core).await;
            }
            connected
        }
        Err(error) if falls_back(&error, true) => own().await,
        // What was known is still the best guess.
        Err(_) => known.is_some_and(|(connected, _)| connected),
    };
    *core.google.there.lock().unwrap() = Some((connected, Instant::now()));
    connected
}

// ---- consent ----

/// 244 random bits, as text that needs no escaping.
fn random() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

async fn start_consent(core: &Core) -> Result<GoogleConsent> {
    let saved = find(&core.store).await?;
    let saved = saved.ok_or_else(|| {
        AppError::bad_request("OAuth 클라이언트 ID와 보안 비밀번호를 먼저 저장하세요.")
    })?;
    // Google sends the browser to the machine it runs on. The server there
    // passes the code on if it is not the one that asked.
    let redirect_uri = format!("http://127.0.0.1:{}/google/callback", core.address().port());
    let (state, verifier) = (random(), random());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
    let scope = ["openid", "email", CALENDAR, CALENDAR_LIST, MAIL_FULL, DRIVE_FULL].join(" ");
    let mut url = core.google.url(Service::Consent, &[])?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", saved.client_id.as_str()),
        ("redirect_uri", &redirect_uri),
        ("response_type", "code"),
        ("scope", &scope),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("access_type", "offline"),
        // Without it, Google gives a refresh token only the first time.
        ("prompt", "consent"),
    ]);
    let mut pending = core.google.pending.lock().unwrap();
    pending.retain(|_, p| p.since.elapsed() < CONSENT_TIME);
    if pending.len() >= MAX_PENDING {
        pending.clear();
    }
    pending.insert(state, Pending { verifier, redirect_uri, since: Instant::now() });
    Ok(GoogleConsent { url: url.into() })
}

/// The parameters in the address the browser was sent to.
fn parameters(url: &str) -> Result<HashMap<String, String>> {
    let query = url.trim().split_once('?').map_or("", |(_, query)| query);
    let query = query.split('#').next().unwrap_or_default();
    let parsed = Url::parse(&format!("http://localhost/?{query}"));
    let parsed = parsed.map_err(|_| AppError::bad_request("주소가 올바르지 않습니다."))?;
    Ok(parsed.query_pairs().into_owned().collect())
}

/// Whether this server asked for the consent that the browser returns from.
fn asked_here(core: &Core, url: &str) -> bool {
    let state = parameters(url).ok().and_then(|mut given| given.remove("state"));
    state.is_some_and(|state| core.google.pending.lock().unwrap().contains_key(&state))
}

/// Takes the address the browser was sent to, which has the code in it.
async fn finish_consent(core: &Core, url: &str) -> Result<GoogleAccount> {
    let given = parameters(url)?;
    let pending = given.get("state").and_then(|s| core.google.pending.lock().unwrap().remove(s));
    let pending = pending.filter(|p| p.since.elapsed() < CONSENT_TIME).ok_or_else(|| {
        AppError::bad_request("연결 요청이 만료되었거나 이미 사용되었습니다. 다시 연결하세요.")
    })?;
    let Some(code) = given.get("code") else {
        return Err(AppError::bad_request("Google에서 접근을 허용하지 않았습니다."));
    };
    let saved = find(&core.store).await?.ok_or_else(not_connected)?;
    let reply = token(
        core,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &saved.client_id),
            ("client_secret", &saved.client_secret),
            ("redirect_uri", &pending.redirect_uri),
            ("code_verifier", &pending.verifier),
        ],
    )
    .await
    .map_err(|e| e.error)?;
    let text = |name: &str| reply[name].as_str().map(str::to_owned);
    let (Some(access), Some(refresh)) = (text("access_token"), text("refresh_token")) else {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, "Google이 토큰을 보내지 않았습니다."));
    };
    let url = core.google.url(Service::UserInfo, &[])?;
    // Only shown to the user, so the connection does not depend on it.
    let email = match core.google.client.get(url).bearer_auth(&access).send().await {
        Ok(reply) => reply.json::<Value>().await.ok(),
        Err(_) => None,
    };
    let email = email.and_then(|e| e["email"].as_str().map(str::to_owned));

    let mut current = core.google.access.lock().await;
    let latest = find(&core.store).await?.filter(|latest| latest.client_id == saved.client_id);
    let latest = latest.ok_or_else(|| {
        AppError::conflict("그사이 클라이언트 ID가 바뀌었습니다. 다시 연결하세요.")
    })?;
    let account = Saved {
        refresh_token: Some(refresh),
        email,
        scopes: text("scope").unwrap_or_default(),
        updated_at: now_after(&latest.updated_at),
        ..latest
    };
    save(core, &account).await?;
    *current = Some((access, expiry(&reply)));
    Ok(account.public())
}

/// When to get a new access token: a minute before Google wants us to.
fn expiry(reply: &Value) -> Instant {
    let seconds = reply["expires_in"].as_u64().unwrap_or(0).min(24 * 3600);
    Instant::now() + Duration::from_secs(seconds.saturating_sub(60))
}

struct TokenError {
    /// Access was withdrawn or has expired; only the user can give it again.
    withdrawn: bool,
    error: AppError,
}

async fn token(core: &Core, form: &[(&str, &str)]) -> std::result::Result<Value, TokenError> {
    let failed = |error| TokenError { withdrawn: false, error };
    let url = core.google.url(Service::Token, &[]).map_err(failed)?;
    let reply = core.google.client.post(url).form(form).send().await;
    let reply = reply.map_err(|e| failed(unreachable(e)))?;
    let status = reply.status();
    let body: Value = reply.json().await.unwrap_or_default();
    if status.is_success() {
        return Ok(body);
    }
    let reason = body["error_description"].as_str().or(body["error"].as_str());
    let reason = shorten(reason.unwrap_or("이유 없음"), 300);
    Err(TokenError {
        withdrawn: body["error"] == "invalid_grant",
        error: AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("Google이 로그인을 거부했습니다({status}): {reason}"),
        ),
    })
}

fn unreachable(error: reqwest::Error) -> AppError {
    let error = error.without_url();
    let reason = if error.is_timeout() { "응답 시간 초과".into() } else { error.to_string() };
    AppError::new(StatusCode::BAD_GATEWAY, format!("Google에 연결할 수 없습니다: {reason}"))
}

/// A valid access token. `refused` is one that Google no longer takes.
async fn access(core: &Core, refused: Option<&str>) -> Result<String> {
    let mut current = core.google.access.lock().await;
    if let Some((token, until)) = &*current {
        if Some(token.as_str()) != refused && Instant::now() < *until {
            return Ok(token.clone());
        }
    }
    *current = None;
    let saved = find(&core.store).await?.ok_or_else(not_connected)?;
    let refresh = saved.refresh_token.clone().ok_or_else(not_connected)?;
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.as_str()),
        ("client_id", &saved.client_id),
        ("client_secret", &saved.client_secret),
    ];
    let reply = match token(core, &form).await {
        Ok(reply) => reply,
        Err(TokenError { withdrawn: true, .. }) => {
            // Only this access is known to be gone. Were it dated now, a server with an
            // old copy would also end a newer one that the others have.
            let updated_at = just_after(&saved.updated_at);
            save(core, &saved.without_access(updated_at)).await?;
            return Err(AppError::conflict(
                "Google 접근 권한이 만료되었거나 취소되었습니다. 설정 → Google 연동에서 다시 연결하세요.",
            ));
        }
        Err(TokenError { error, .. }) => return Err(error),
    };
    let token = reply["access_token"].as_str().unwrap_or_default().to_owned();
    if token.is_empty() {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, "Google이 토큰을 보내지 않았습니다."));
    }
    *current = Some((token.clone(), expiry(&reply)));
    Ok(token)
}

// ---- requests to Google ----

struct Call<'a> {
    method: Method,
    service: Service,
    path: &'a [&'a str],
    query: &'a [(&'a str, &'a str)],
    body: Option<&'a Value>,
}

impl<'a> Call<'a> {
    fn get(service: Service, path: &'a [&'a str], query: &'a [(&'a str, &'a str)]) -> Self {
        Self { method: Method::GET, service, path, query, body: None }
    }

    /// The JSON it is answered with; null when there is none.
    async fn json(self, core: &Core) -> Result<Value> {
        let (bytes, whole) = self.bytes(core, MAX_JSON).await?;
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        let parsed = if whole { serde_json::from_slice(&bytes).ok() } else { None };
        parsed.ok_or_else(|| {
            AppError::new(StatusCode::BAD_GATEWAY, "Google의 응답을 읽을 수 없습니다.")
        })
    }

    /// Up to `limit` bytes of the answer, and whether that is all of it.
    async fn bytes(self, core: &Core, limit: usize) -> Result<(Vec<u8>, bool)> {
        let url = core.google.url(self.service, self.path)?;
        let send = async |token: &str| {
            let request = core.google.client.request(self.method.clone(), url.clone());
            let mut request = request.query(self.query).bearer_auth(token).timeout(MEDIA_TIMEOUT);
            if let Some(body) = self.body {
                request = request.json(body);
            }
            request.send().await.map_err(unreachable)
        };
        let token = access(core, None).await?;
        let mut reply = send(&token).await?;
        if reply.status() == StatusCode::UNAUTHORIZED {
            reply = send(&access(core, Some(&token)).await?).await?;
        }
        let status = reply.status();
        if !status.is_success() {
            return Err(refusal(status, &reply.json().await.unwrap_or_default()));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = reply.chunk().await.map_err(unreachable)? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > limit {
                bytes.truncate(limit);
                return Ok((bytes, false));
            }
        }
        Ok((bytes, true))
    }
}

fn refusal(status: StatusCode, body: &Value) -> AppError {
    let error = &body["error"];
    let reason = shorten(error["message"].as_str().unwrap_or("이유 없음"), 400);
    match status {
        StatusCode::NOT_FOUND | StatusCode::GONE => {
            AppError::new(StatusCode::NOT_FOUND, "Google에서 해당 항목을 찾을 수 없습니다.")
        }
        StatusCode::FORBIDDEN if reason.contains("insufficient authentication scopes") => {
            AppError::new(StatusCode::FORBIDDEN, no_consent("이 기능"))
        }
        // It may say which API has to be enabled, and where.
        StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN => {
            AppError::bad_request(format!("Google이 요청을 거부했습니다({status}): {reason}"))
        }
        // Not 401: to the app, that would mean that our own token is wrong.
        _ => AppError::new(StatusCode::BAD_GATEWAY, format!("Google 오류({status}): {reason}")),
    }
}

fn no_consent(what: &str) -> String {
    format!(
        "{what}에 대한 Google 접근이 허용되지 않았습니다. 설정 → Google 연동에서 다시 연결하면서 \
         권한을 모두 선택하세요."
    )
}

// ---- routes ----

pub fn routes(core: AppState) -> Router<AppState> {
    Router::new()
        .route("/integrations/google", get(get_account).put(update_account).delete(disconnect))
        .route("/integrations/google/connect", post(connect))
        .route("/integrations/google/callback", post(callback))
        .route("/google", post(answer))
        .route("/google/drive/{id}/media", get(drive_media))
        .route("/google/mail/{id}/attachments/{attachment_id}", get(mail_attachment))
        .route_layer(middleware::from_fn_with_state(core, forward))
        // After the layer, as it is for the server it is sent to.
        .route("/integrations/google/sync", post(receive))
}

/// Google sends the browser here, which has no API token. The `state` that only
/// we and Google know takes its place.
pub fn public_routes() -> Router<AppState> {
    Router::new().route("/google/callback", get(browser_callback))
}

/// Has the Main Host answer instead, if this server follows one that is there.
async fn forward(State(core): State<AppState>, request: Request, next: Next) -> Result<Response> {
    if request.headers().contains_key(FORWARDED) {
        return Ok(next.run(request).await);
    }
    let Some(host) = failover::reachable(&core).await? else {
        return Ok(next.run(request).await);
    };
    let (parts, body) = request.into_parts();
    let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
    let body = axum::body::to_bytes(body, MAX_FORWARDED).await;
    let body: Bytes = body.map_err(|_| AppError::bad_request("the request is too large"))?;
    let request = host.request(parts.method.clone(), path).header(FORWARDED, "1");
    let request = request.header(header::CONTENT_TYPE, "application/json").body(body.clone());
    let is_media = parts.uri.path().ends_with("/media")
        || parts.uri.path().contains("/attachments/");
    let timeout = if is_media { MEDIA_TIMEOUT } else { FORWARD_TIMEOUT };
    let (headers, bytes) = match host.fetch(request.timeout(timeout), MAX_MEDIA).await {
        Ok(answer) => answer,
        Err(error) => {
            // What is not such a request can be repeated as well.
            let repeatable = serde_json::from_slice(&body).map_or(true, |r| is_repeatable(&r));
            if !falls_back(&error, repeatable) {
                return Err(error);
            }
            tracing::debug!(%error, "answering for the Main Host");
            return Ok(next.run(Request::from_parts(parts, Body::from(body))).await);
        }
    };
    let changes_account = match parts.uri.path() {
        "/integrations/google" => parts.method != Method::GET,
        path => path == "/integrations/google/callback",
    };
    if changes_account {
        catch_up(&core).await;
    }
    let kind = headers.get(header::CONTENT_TYPE).and_then(|kind| kind.to_str().ok());
    let kind = kind.unwrap_or_default();
    if kind.starts_with("application/json") {
        let reply: Value = serde_json::from_slice(&bytes).map_err(|_| host.unrecognized())?;
        if let Some(connected) = reply["connected"].as_bool() {
            *core.google.there.lock().unwrap() = Some((connected, Instant::now()));
        }
        return Ok(Json(reply).into_response());
    }
    // Anything else, such as a page, comes from something in front of it.
    if kind != UNKNOWN_TYPE && safe_image(kind).is_none() {
        return Err(host.unrecognized());
    }
    let mut response = bytes.into_response();
    for name in [header::CONTENT_TYPE, header::X_CONTENT_TYPE_OPTIONS, header::CACHE_CONTROL] {
        if let Some(value) = headers.get(&name) {
            response.headers_mut().insert(name, value.clone());
        }
    }
    Ok(response)
}

/// The type of an image that cannot run scripts, unlike SVG.
fn safe_image(mime_type: &str) -> Option<&'static str> {
    let given = mime_type.split(';').next().unwrap_or_default().trim();
    ["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp", "image/avif"]
        .into_iter()
        .find(|safe| given.eq_ignore_ascii_case(safe))
}

/// Others wrote it, so a browser may show it as an image or not at all.
fn media(mime_type: &str, bytes: Vec<u8>) -> Response {
    let cache_control = if bytes.len() <= MEDIA_CACHE_MAX_ITEM {
        "private, max-age=300"
    } else {
        "no-store"
    };
    let headers = [
        (header::CONTENT_TYPE, safe_image(mime_type).unwrap_or(UNKNOWN_TYPE)),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, cache_control),
    ];
    (headers, bytes).into_response()
}

async fn drive_media(State(core): State<AppState>, Path(id): Path<String>) -> Result<Response> {
    let (mime_type, bytes) = data::drive_media(&core, &id).await?;
    Ok(media(&mime_type, bytes))
}

#[derive(Deserialize)]
struct MediaQuery {
    mime: Option<String>,
}

async fn mail_attachment(
    State(core): State<AppState>,
    Path((id, attachment_id)): Path<(String, String)>,
    Query(query): Query<MediaQuery>,
) -> Result<Response> {
    let bytes = data::mail_attachment(&core, &id, &attachment_id).await?;
    Ok(media(query.mime.as_deref().unwrap_or_default(), bytes))
}

/// Does what an AI or the user asks for, on whichever server has the account.
pub(crate) async fn ask(core: &Core, request: GoogleRequest) -> Result<GoogleReply> {
    let Some(host) = failover::reachable(core).await? else {
        return data::answer(core, request).await;
    };
    let call = host.request(Method::POST, "/google").header(FORWARDED, "1").json(&request);
    match host.send(call.timeout(FORWARD_TIMEOUT)).await {
        Ok(reply) => host.decode(reply),
        Err(error) if falls_back(&error, is_repeatable(&request)) => {
            data::answer(core, request).await
        }
        Err(error) => Err(error),
    }
}

async fn answer(
    State(core): State<AppState>,
    Json(request): Json<GoogleRequest>,
) -> Result<Json<GoogleReply>> {
    Ok(Json(data::answer(&core, request).await?))
}

async fn get_account(State(core): State<AppState>) -> Result<Json<GoogleAccount>> {
    Ok(Json(own_account(&core).await?))
}

async fn update_account(
    State(core): State<AppState>,
    Json(change): Json<UpdateGoogleAccount>,
) -> Result<Json<GoogleAccount>> {
    let mut current = core.google.access.lock().await;
    let old = find(&core.store).await?;
    let given = trimmed(change.client_id.as_deref());
    let id = given.or_else(|| old.as_ref().map(|o| o.client_id.clone()));
    let id = id.ok_or_else(|| AppError::bad_request("클라이언트 ID를 입력하세요."))?;
    if !id.ends_with(".apps.googleusercontent.com") || id.contains(char::is_whitespace) {
        return Err(AppError::bad_request(
            "클라이언트 ID는 `.apps.googleusercontent.com`으로 끝나야 합니다.",
        ));
    }
    let updated_at = old.as_ref().map_or_else(now, |o| now_after(&o.updated_at));
    // A secret belongs to one client, and so does the access that was given.
    let same = old.filter(|o| o.client_id == id);
    let secret = trimmed(change.client_secret.as_deref());
    let secret = secret.or_else(|| same.as_ref().map(|o| o.client_secret.clone()));
    let secret =
        secret.ok_or_else(|| AppError::bad_request("클라이언트 보안 비밀번호를 입력하세요."))?;
    let account = match same {
        Some(same) => Saved { client_secret: secret, updated_at, ..same },
        None => {
            *current = None;
            Saved {
                client_id: id,
                client_secret: secret,
                refresh_token: None,
                email: None,
                scopes: String::new(),
                updated_at,
            }
        }
    };
    save(&core, &account).await?;
    Ok(Json(account.public()))
}

/// Keeps the client, so that connecting again takes one click. Also tells Google,
/// so that the token is of no use to anyone.
async fn disconnect(State(core): State<AppState>) -> Result<Json<GoogleAccount>> {
    let mut current = core.google.access.lock().await;
    *current = None;
    let mut token = None;
    if let Some(mut saved) = find(&core.store).await? {
        token = saved.refresh_token.take();
        let updated_at = now_after(&saved.updated_at);
        save(&core, &saved.without_access(updated_at)).await?;
    }
    drop(current);
    if let Some(token) = token {
        let url = core.google.url(Service::Revoke, &[])?;
        if let Err(error) = core.google.client.post(url).form(&[("token", token)]).send().await {
            tracing::warn!(error = %error.without_url(), "cannot revoke the access to Google");
        }
    }
    Ok(Json(own_account(&core).await?))
}

async fn connect(State(core): State<AppState>) -> Result<Json<GoogleConsent>> {
    Ok(Json(start_consent(&core).await?))
}

async fn callback(
    State(core): State<AppState>,
    Json(body): Json<GoogleCallback>,
) -> Result<Json<GoogleAccount>> {
    Ok(Json(finish_consent(&core, &body.url).await?))
}

async fn browser_callback(
    State(core): State<AppState>,
    RawQuery(query): RawQuery,
) -> (HeaderMap, Html<String>) {
    let url = format!("http://127.0.0.1/google/callback?{}", query.unwrap_or_default());
    let result = async {
        let Some(host) = failover::reachable(&core).await? else {
            return finish_consent(&core, &url).await.map(drop);
        };
        // The Main Host may have come back since the user was sent to Google.
        if asked_here(&core, &url) {
            finish_consent(&core, &url).await?;
            catch_up(&core).await;
            return Ok(());
        }
        let request = host.request(Method::POST, "/integrations/google/callback");
        let request = request.header(FORWARDED, "1").timeout(FORWARD_TIMEOUT);
        match host.send(request.json(&GoogleCallback { url: url.clone() })).await {
            Ok(_) => {
                catch_up(&core).await;
                *core.google.there.lock().unwrap() = Some((true, Instant::now()));
                Ok(())
            }
            Err(error) if falls_back(&error, true) => finish_consent(&core, &url).await.map(drop),
            Err(error) => Err(error),
        }
    };
    let (title, text) = match result.await {
        Ok(()) => ("Google 계정을 연결했습니다", "이 창을 닫고 kame-shell로 돌아가세요.".to_owned()),
        Err(error) => ("연결하지 못했습니다", error.message),
    };
    let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    // The address has a code in it, though one that was used up.
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    headers.insert(header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'".parse().unwrap());
    let page = format!(
        "<!doctype html><html lang=ko><meta charset=utf-8><title>kame-shell</title>\
         <body style=\"margin:20vh auto;max-width:26rem;padding:0 1rem;text-align:center;\
         font-family:system-ui;background:#0b1013;color:#dbe7ea\"><h2>{title}</h2><p>{text}</p>"
    );
    (headers, Html(page))
}
