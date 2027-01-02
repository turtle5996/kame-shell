//! Local YouTube Music search and audio streaming for live voice calls.
//!
//! Runs directly on whichever `kame-core` handles the `/ws/voice/live` session,
//! so music playback keeps working even when the hub/main server is offline.

mod player;
pub(crate) mod playlists;
pub(super) use player::{Command as PlaybackCommand, Player};

use crate::{
    discord_voice::find_node,
    error::{AppError, Result as CoreResult},
    tools, AppState,
};
use axum::{
    body::Body,
    extract::{Path, Query},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures::stream;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStderr, ChildStdout, Command},
    sync::OnceCell,
    task::JoinHandle,
    time::timeout,
};
use uuid::Uuid;

const MAX_TRACKS: usize = 24;
const TRACK_TTL: Duration = Duration::from_secs(30 * 60);
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(40);
const FIRST_CHUNK_TIMEOUT: Duration = Duration::from_secs(25);
const STREAM_CHUNK_SIZE: usize = 16 * 1024;
/// How many songs are kept downloaded, for the next one to start at once.
const MAX_PREPARED: usize = 2;
const MAX_PREPARED_SECS: u64 = 15 * 60;
const MAX_PREPARED_BYTES: usize = 24 * 1024 * 1024;
const PREPARE_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone)]
pub(crate) struct MusicTrack {
    pub id: String,
    pub title: String,
    pub channel: Option<String>,
    pub url: Option<String>,
    pub duration_secs: Option<u64>,
    /// What `yt-dlp` found out, with which it downloads the song.
    info: String,
    created_at: Instant,
}

static TRACKS: OnceLock<Mutex<HashMap<String, MusicTrack>>> = OnceLock::new();

fn registry() -> &'static Mutex<HashMap<String, MusicTrack>> {
    TRACKS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn routes() -> Router<AppState> {
    playlists::routes()
        .route("/voice/live/music/resolve", post(resolve_track))
        .route("/voice/live/music/next-recommended", post(next_recommended))
        .route("/voice/live/music/{id}/stream", get(stream_track))
}

#[derive(Deserialize)]
struct ResolveRequest {
    query: String,
    /// It is only to be played later, so download it meanwhile.
    #[serde(default)]
    prepare: bool,
}

#[derive(Deserialize)]
struct RecommendationRequest {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    exclude_urls: Vec<String>,
    /// As in [`ResolveRequest`].
    #[serde(default)]
    prepare: bool,
}

#[derive(Serialize)]
struct ResolvedMusicTrack {
    track_id: String,
    title: String,
    channel: Option<String>,
    duration_secs: Option<u64>,
    url: Option<String>,
}

impl From<MusicTrack> for ResolvedMusicTrack {
    fn from(track: MusicTrack) -> Self {
        Self {
            track_id: track.id,
            title: track.title,
            channel: track.channel,
            duration_secs: track.duration_secs,
            url: track.url,
        }
    }
}

async fn resolve_track(Json(body): Json<ResolveRequest>) -> CoreResult<Json<ResolvedMusicTrack>> {
    let track = resolve_and_register(&body.query).await?;
    if body.prepare {
        tokio::spawn(prepare(track.clone()));
    }
    Ok(Json(track.into()))
}

async fn next_recommended(
    Json(body): Json<RecommendationRequest>,
) -> CoreResult<Json<ResolvedMusicTrack>> {
    let track = recommend_next(
        body.url.as_deref(),
        body.title.as_deref(),
        body.channel.as_deref(),
        &body.exclude_urls,
    )
    .await?;
    if body.prepare {
        tokio::spawn(prepare(track.clone()));
    }
    Ok(Json(track.into()))
}

#[derive(Debug, Default, Deserialize)]
struct StreamQuery {
    format: Option<String>,
    /// Start offset in seconds for seeking within the track.
    #[serde(default)]
    start: Option<f64>,
}

fn clamp_start_secs(start: Option<f64>, duration_secs: Option<u64>) -> Option<f64> {
    let start = start.filter(|s| s.is_finite() && *s > 0.0)?;
    let clamped = match duration_secs {
        Some(duration) if duration > 0 => start.min((duration as f64 - 0.5).max(0.0)),
        _ => start,
    };
    (clamped > 0.0).then_some(clamped)
}

fn program(name: &str) -> CoreResult<PathBuf> {
    kame_voice::find_program(name)
        .ok_or_else(|| AppError::new(StatusCode::SERVICE_UNAVAILABLE, tools::missing(name)))
}

/// `yt-dlp`, which needs a JavaScript runtime for some of YouTube's formats.
fn yt_dlp_base() -> CoreResult<Command> {
    let mut command = kame_voice::program_command(&program("yt-dlp")?);
    if let Some(node) = find_node() {
        command.arg("--js-runtimes").arg(format!("node:{}", node.display()));
    }
    Ok(command)
}

fn yt_dlp() -> CoreResult<Command> {
    let mut command = yt_dlp_base()?;
    command.args(["--no-playlist", "--no-warnings", "--quiet", "-f", "bestaudio/best"]);
    Ok(command)
}

fn is_youtube_url(query: &str) -> bool {
    let lower = query.trim().to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && (lower.contains("youtube.com/") || lower.contains("youtu.be/"))
}

fn is_youtube_playlist_url(query: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(query.trim()) else { return false };
    matches!(url.scheme(), "http" | "https")
        && matches!(
            url.host_str(),
            Some("youtube.com" | "www.youtube.com" | "music.youtube.com" | "m.youtube.com")
        )
        && url.path() == "/playlist"
        && url.query_pairs().any(|(key, value)| key == "list" && !value.trim().is_empty())
}

async fn resolve_playlist_tracks(url: &str) -> CoreResult<Vec<playlists::NewTrack>> {
    let mut cmd = yt_dlp_base()?;
    cmd.args([
        "--flat-playlist",
        "--playlist-end",
        "50",
        "--no-warnings",
        "--quiet",
        "-J",
        "--",
        url,
    ])
    .stdin(Stdio::null())
    .kill_on_drop(true);
    let output = timeout(RESOLVE_TIMEOUT, cmd.output())
        .await
        .map_err(|_| {
            AppError::new(StatusCode::GATEWAY_TIMEOUT, "재생목록 검색 시간이 초과되었습니다.")
        })?
        .map_err(|e| {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("yt-dlp 실행 실패: {e}"))
        })?;
    if !output.status.success() {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, "재생목록을 가져오지 못했습니다."));
    }
    let meta = serde_json::from_slice(&output.stdout).map_err(|e| {
        AppError::new(StatusCode::BAD_GATEWAY, format!("yt-dlp 응답을 읽지 못했습니다: {e}"))
    })?;
    parse_playlist_tracks(&meta)
}

fn parse_playlist_tracks(meta: &Value) -> CoreResult<Vec<playlists::NewTrack>> {
    let mut tracks = Vec::new();
    for entry in meta["entries"].as_array().into_iter().flatten() {
        let id = entry["id"].as_str().unwrap_or_default();
        let title = entry["title"].as_str().unwrap_or_default().trim();
        if !valid_video_id(id) || matches!(title, "" | "[Deleted video]" | "[Private video]") {
            continue;
        }
        let query = ["url", "webpage_url"]
            .into_iter()
            .filter_map(|key| entry[key].as_str())
            .find(|url| url.starts_with("https://") || url.starts_with("http://"))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={id}"));
        let channel = ["channel", "uploader"]
            .into_iter()
            .filter_map(|key| entry[key].as_str())
            .map(str::trim)
            .find(|name| !name.is_empty())
            .map(str::to_owned);
        tracks.push(playlists::NewTrack {
            query,
            title: Some(title.to_owned()),
            channel,
            duration_secs: entry["duration"].as_f64().filter(|d| *d > 0.0).map(|d| d as u64),
        });
    }
    if tracks.is_empty() {
        return Err(AppError::bad_request("재생목록에서 가져올 수 있는 곡을 찾지 못했습니다."));
    }
    Ok(tracks)
}

fn valid_video_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn extract_youtube_id(url: &str) -> Option<String> {
    let url = url.trim();
    let url = if url.contains("://") {
        reqwest::Url::parse(url)
    } else {
        reqwest::Url::parse(&format!("https://{url}"))
    }
    .ok()?;
    let mut path = url.path_segments()?;
    let id = match (url.host_str()?, path.next()?) {
        ("youtu.be", id) => id.to_owned(),
        ("youtube.com" | "www.youtube.com" | "music.youtube.com" | "m.youtube.com", "watch") => {
            url.query_pairs().find(|(key, _)| key == "v")?.1.into_owned()
        }
        ("youtube.com" | "www.youtube.com" | "m.youtube.com", "shorts") => path.next()?.to_owned(),
        _ => return None,
    };
    valid_video_id(&id).then_some(id)
}

fn unseen_ids<'a>(meta: &'a Value, excluded: &HashSet<String>) -> Vec<&'a str> {
    meta["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["id"].as_str())
        .filter(|id| valid_video_id(id) && !excluded.contains(*id))
        .collect()
}

#[cfg(test)]
fn first_unseen<'a>(meta: &'a Value, excluded: &HashSet<String>) -> Option<&'a str> {
    unseen_ids(meta, excluded).into_iter().next()
}

const MAX_RECOMMENDATION_ATTEMPTS: usize = 5;

pub(crate) fn is_track_unavailable_error(err: &AppError) -> bool {
    if !matches!(err.status, StatusCode::NOT_FOUND | StatusCode::BAD_GATEWAY) {
        return false;
    }
    if err.status == StatusCode::NOT_FOUND {
        return true;
    }
    let msg = err.message.to_ascii_lowercase();
    [
        "video unavailable",
        "not available",
        "blocked it",
        "copyright",
        "private video",
        "members-only",
        "sign in to confirm your age",
        "age-restricted",
        "has been removed",
        "deleted video",
        "no longer available",
        "terminated",
    ]
    .iter()
    .any(|pattern| msg.contains(pattern))
        || err.message.contains("곡 검색 실패:")
        || err.message.contains("곡을 찾지 못했습니다")
        || err.message.contains("검색 결과가 없습니다")
}

async fn find_recommendation(target: &str, excluded: &HashSet<String>) -> Option<MusicTrack> {
    let mut cmd = yt_dlp_base().ok()?;
    cmd.arg("--flat-playlist");
    if !target.starts_with("ytsearch5:") {
        cmd.args(["--playlist-end", "15"]);
    }
    cmd.args(["--no-warnings", "--quiet", "-J", "--", target])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = timeout(RESOLVE_TIMEOUT, cmd.output()).await.ok()?.ok()?;
    if !output.status.success() {
        return None;
    }
    let meta = serde_json::from_slice(&output.stdout).ok()?;
    for id in unseen_ids(&meta, excluded).into_iter().take(MAX_RECOMMENDATION_ATTEMPTS) {
        match resolve_and_register(&format!("https://www.youtube.com/watch?v={id}")).await {
            Ok(track) => return Some(track),
            Err(err) if is_track_unavailable_error(&err) => {
                tracing::debug!(video_id = id, error = %err.message, "skipping unavailable recommendation");
                continue;
            }
            Err(_) => return None,
        }
    }
    None
}

pub(crate) async fn recommend_next(
    url: Option<&str>,
    title: Option<&str>,
    channel: Option<&str>,
    exclude_urls: &[String],
) -> CoreResult<MusicTrack> {
    let current = url.and_then(extract_youtube_id);
    let excluded: HashSet<_> = exclude_urls
        .iter()
        .filter_map(|s| extract_youtube_id(s))
        .chain(current.iter().cloned())
        .collect();

    #[cfg(test)]
    if let Some(info) =
        [url, title].into_iter().flatten().find_map(|s| s.strip_prefix("fixture_rec:"))
    {
        let track = register(parse_track(info, info.to_owned())?);
        if track
            .url
            .as_deref()
            .and_then(extract_youtube_id)
            .is_some_and(|id| excluded.contains(&id))
        {
            return Err(AppError::not_found("recommendation", info));
        }
        return Ok(track);
    }

    // Likely looked for already, while the current song was playing.
    let key = match &current {
        Some(id) => format!("next:{id}"),
        None => format!("next:{} {}", title.unwrap_or_default(), channel.unwrap_or_default()),
    };
    let find = || find_next(current.as_deref(), title, channel, &excluded);
    let track = remembered(key, find).await?;
    let heard = track.url.as_deref().and_then(extract_youtube_id);
    if heard.is_some_and(|id| excluded.contains(&id)) {
        return Ok(register(find().await?));
    }
    Ok(track)
}

async fn find_next(
    current: Option<&str>,
    title: Option<&str>,
    channel: Option<&str>,
    excluded: &HashSet<String>,
) -> CoreResult<MusicTrack> {
    let missing = || AppError::new(StatusCode::NOT_FOUND, "추천할 다음 곡을 찾지 못했습니다.");
    if let Some(id) = current {
        let mix = format!("https://www.youtube.com/watch?v={id}&list=RD{id}");
        if let Some(track) = find_recommendation(&mix, excluded).await {
            return Ok(track);
        }
    }
    let query = format!("{} {}", title.unwrap_or_default(), channel.unwrap_or_default());
    let query = query.trim();
    if query.is_empty() {
        return Err(missing());
    }
    find_recommendation(&format!("ytsearch5:{query}"), excluded).await.ok_or_else(missing)
}

fn prune_tracks(map: &mut HashMap<String, MusicTrack>) {
    let now = Instant::now();
    map.retain(|_, track| now.duration_since(track.created_at) < TRACK_TTL);
    if map.len() >= MAX_TRACKS {
        let mut entries: Vec<_> = map.iter().map(|(id, t)| (id.clone(), t.created_at)).collect();
        entries.sort_by_key(|(_, created)| *created);
        let remove_count = map.len() - MAX_TRACKS + 1;
        for (id, _) in entries.into_iter().take(remove_count) {
            map.remove(&id);
        }
    }
}

type Lookup = Arc<OnceCell<MusicTrack>>;

/// Songs that were found lately, or are being looked for, by what was asked.
static LOOKUPS: LazyLock<Mutex<HashMap<String, (Instant, Lookup)>>> = LazyLock::new(Mutex::default);

/// Finds a song unless that was done lately. Who asks for one that is being looked
/// for waits for it, and failures are not kept. Each call gets an id of its own.
async fn remembered<F, Found>(key: String, find: F) -> CoreResult<MusicTrack>
where
    F: FnOnce() -> Found,
    Found: Future<Output = CoreResult<MusicTrack>>,
{
    let lookup = {
        let mut lookups = LOOKUPS.lock().unwrap();
        lookups.retain(|_, (at, _)| at.elapsed() < TRACK_TTL);
        if lookups.len() >= MAX_TRACKS && !lookups.contains_key(&key) {
            let oldest = lookups.iter().min_by_key(|(_, (at, _))| *at).map(|(key, _)| key.clone());
            oldest.and_then(|key| lookups.remove(&key));
        }
        lookups.entry(key).or_insert_with(|| (Instant::now(), Lookup::default())).1.clone()
    };
    Ok(register(lookup.get_or_try_init(find).await?.clone()))
}

/// Looks for the song that is probably next, and downloads it.
fn warm(find: impl Future<Output = CoreResult<MusicTrack>> + Send + 'static) {
    tokio::spawn(async move {
        match find.await {
            Ok(track) => prepare(track).await,
            Err(error) => tracing::debug!(%error, "cannot prepare the next song"),
        }
    });
}

/// Downloaded songs by their address, the oldest first.
static PREPARED: Mutex<VecDeque<(String, Arc<Vec<u8>>)>> = Mutex::new(VecDeque::new());

fn prepared(track: &MusicTrack) -> Option<Arc<Vec<u8>>> {
    let url = track.url.as_ref()?;
    let songs = PREPARED.lock().unwrap();
    songs.iter().find(|(of, _)| of == url).map(|(_, song)| song.clone())
}

/// Downloads a song that is not too long. Without that it only starts later.
async fn prepare(track: MusicTrack) {
    let Some(url) = track.url.clone() else { return };
    if track.duration_secs.is_none_or(|secs| secs > MAX_PREPARED_SECS) || prepared(&track).is_some()
    {
        return;
    }
    match timeout(PREPARE_TIMEOUT, download(&track)).await {
        Ok(Ok(song)) => {
            let mut songs = PREPARED.lock().unwrap();
            songs.retain(|(of, _)| *of != url);
            if songs.len() >= MAX_PREPARED {
                songs.pop_front();
            }
            songs.push_back((url, Arc::new(song)));
        }
        Ok(Err(error)) => tracing::debug!(%error, track.title, "cannot download the next song"),
        Err(_) => tracing::debug!(track.title, "downloading the next song took too long"),
    }
}

async fn download(track: &MusicTrack) -> std::io::Result<Vec<u8>> {
    use std::io::Error;
    let mut command = yt_dlp().map_err(|e| Error::other(e.message))?;
    command
        .args(["--load-info-json", "-", "-o", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn()?;
    let pipe = || Error::from(std::io::ErrorKind::BrokenPipe);
    let mut info = child.stdin.take().ok_or_else(pipe)?;
    let output = child.stdout.take().ok_or_else(pipe)?;
    info.write_all(track.info.as_bytes()).await?;
    drop(info);
    let mut song = Vec::new();
    output.take(MAX_PREPARED_BYTES as u64 + 1).read_to_end(&mut song).await?;
    if song.len() > MAX_PREPARED_BYTES {
        return Err(Error::other("the song is too large"));
    }
    let status = child.wait().await?;
    if song.is_empty() || !status.success() {
        return Err(Error::other(format!("yt-dlp: {status}")));
    }
    Ok(song)
}

pub(crate) async fn resolve_and_register(query: &str) -> CoreResult<MusicTrack> {
    let query = query.trim();
    if query.is_empty() {
        return Err(AppError::bad_request("재생할 곡 이름이나 검색어를 입력하세요."));
    }

    // Exercise the full live session without launching external programs in tests.
    #[cfg(test)]
    if query == "fixture_unavailable" {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            "곡 검색 실패: ERROR: [youtube] xyz: Video unavailable. It was blocked",
        ));
    }
    #[cfg(test)]
    if let Some(info) = query.strip_prefix("fixture:") {
        return Ok(register(parse_track(query, info.to_owned())?));
    }

    remembered(query.to_owned(), || look_up(query)).await
}

async fn look_up(query: &str) -> CoreResult<MusicTrack> {
    let mut cmd = yt_dlp()?;
    // Needed for playing, so rather fail now.
    program("ffmpeg")?;

    let target =
        if is_youtube_url(query) { query.to_owned() } else { format!("ytsearch1:{query}") };

    cmd.args(["-j", "--", &target]).stdin(Stdio::null()).kill_on_drop(true);

    let output = timeout(RESOLVE_TIMEOUT, cmd.output())
        .await
        .map_err(|_| AppError::new(StatusCode::GATEWAY_TIMEOUT, "곡 검색 시간이 초과되었습니다."))?
        .map_err(|e| {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("yt-dlp 실행 실패: {e}"))
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr.trim();
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            if msg.is_empty() {
                "곡을 찾지 못했습니다.".to_owned()
            } else {
                format!("곡 검색 실패: {msg}")
            },
        ));
    }

    let first_line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "검색 결과가 없습니다."))?
        .to_owned();

    parse_track(query, first_line)
}

fn parse_track(query: &str, first_line: String) -> CoreResult<MusicTrack> {
    let meta: Value = serde_json::from_str(&first_line).map_err(|e| {
        AppError::new(StatusCode::BAD_GATEWAY, format!("yt-dlp 응답을 읽지 못했습니다: {e}"))
    })?;

    let title =
        meta["title"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(query).to_owned();
    let channel = meta["channel"]
        .as_str()
        .or_else(|| meta["uploader"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let duration_secs = meta["duration"].as_f64().filter(|d| *d > 0.0).map(|d| d as u64);

    let url =
        meta["webpage_url"].as_str().filter(|url| !url.is_empty()).map(str::to_owned).or_else(
            || meta["id"].as_str().map(|id| format!("https://www.youtube.com/watch?v={id}")),
        );

    Ok(MusicTrack {
        url,
        id: Uuid::new_v4().to_string(),
        title,
        channel,
        duration_secs,
        info: first_line,
        created_at: Instant::now(),
    })
}

/// Makes a song available for streaming, under a new id.
fn register(found: MusicTrack) -> MusicTrack {
    let track = MusicTrack { id: Uuid::new_v4().to_string(), created_at: Instant::now(), ..found };
    let mut map = registry().lock().unwrap();
    prune_tracks(&mut map);
    map.insert(track.id.clone(), track.clone());
    track
}

const MAX_STDERR_BYTES: usize = 4096;

async fn read_stderr(stderr: Option<ChildStderr>) -> String {
    let Some(stderr) = stderr else {
        return String::new();
    };
    let mut buf = Vec::with_capacity(MAX_STDERR_BYTES);
    let _ = stderr.take(MAX_STDERR_BYTES as u64).read_to_end(&mut buf).await;
    String::from_utf8_lossy(&buf).trim().to_owned()
}

struct PlayHandle {
    stdout: ChildStdout,
    convert: Child,
    convert_err: JoinHandle<String>,
    download_err: JoinHandle<String>,
}

/// Starts converting a song. YouTube refuses `ffmpeg` itself (403), and static
/// builds of it crash when looking up a host, so `yt-dlp` downloads the song.
/// Everything ends when the returned process is dropped.
fn play(track: &MusicTrack, is_pcm: bool, start_secs: Option<f64>) -> CoreResult<PlayHandle> {
    let failed = |e: std::io::Error| {
        AppError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("음악 재생 실패: {e}"))
    };
    let song = prepared(track);
    let mut convert = kame_voice::program_command(&program("ffmpeg")?);
    convert.args(["-loglevel", "error", "-i", "pipe:0"]);
    if let Some(start) = start_secs {
        convert.arg("-ss").arg(format!("{start:.3}"));
    }
    convert.args(["-vn", "-ar", "48000", "-ac", "2"]);
    if is_pcm {
        convert.args(["-f", "s16le", "pipe:1"]);
    } else {
        convert.args(["-b:a", "128k", "-f", "mp3", "pipe:1"]);
    }
    let piped = |command: &mut Command| {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(failed)
    };
    let pipe = || failed(std::io::ErrorKind::BrokenPipe.into());
    if let Some(song) = song {
        let mut convert = piped(&mut convert)?;
        let convert_err = tokio::spawn(read_stderr(convert.stderr.take()));
        let mut input = convert.stdin.take().ok_or_else(pipe)?;
        let stdout = convert.stdout.take().ok_or_else(pipe)?;
        let download_err = tokio::spawn(async move {
            // Fails when nobody listens any more.
            let _ = input.write_all(&song).await;
            String::new()
        });
        return Ok(PlayHandle { stdout, convert, convert_err, download_err });
    }
    let mut download = yt_dlp()?;
    download.args(["--load-info-json", "-", "-o", "-"]);
    let mut download = piped(&mut download)?;
    let mut convert = piped(&mut convert)?;
    let mut info = download.stdin.take().ok_or_else(pipe)?;
    let mut song = download.stdout.take().ok_or_else(pipe)?;
    let download_err_reader = tokio::spawn(read_stderr(download.stderr.take()));
    let convert_err = tokio::spawn(read_stderr(convert.stderr.take()));
    let mut input = convert.stdin.take().ok_or_else(pipe)?;
    let output = convert.stdout.take().ok_or_else(pipe)?;
    let (json, title) = (track.info.clone(), track.title.clone());
    let download_err = tokio::spawn(async move {
        if let Err(err) = info.write_all(json.as_bytes()).await {
            tracing::warn!(%err, title, "failed to write track metadata to yt-dlp stdin");
        }
        drop(info);
        let copy_result = tokio::io::copy(&mut song, &mut input).await;
        if let Err(err) = &copy_result {
            if err.kind() != std::io::ErrorKind::BrokenPipe {
                tracing::warn!(%err, title, "failed to pipe yt-dlp output into ffmpeg");
            }
            let _ = download.kill().await;
        }
        drop(input);
        let status = download.wait().await;
        let stderr = download_err_reader.await.unwrap_or_default();
        match status {
            Ok(status) if !status.success() => {
                if copy_result.is_ok() {
                    tracing::warn!(%status, title, stderr, "yt-dlp could not download the song");
                } else {
                    tracing::debug!(%status, title, stderr, "yt-dlp exited after stream pipe closed");
                }
            }
            Err(err) => {
                tracing::warn!(%err, title, "failed waiting for yt-dlp process");
            }
            _ => {}
        }
        stderr
    });
    Ok(PlayHandle { stdout: output, convert, convert_err, download_err })
}

/// Finds a song and plays all of it. Returns how many bytes of PCM it has.
#[cfg(test)]
pub(crate) async fn play_for_test(query: &str) -> (MusicTrack, usize) {
    let track = resolve_and_register(query).await.unwrap();
    let mut handle = play(&track, true, None).unwrap();
    let mut pcm = Vec::new();
    handle.stdout.read_to_end(&mut pcm).await.unwrap();
    (track, pcm.len())
}

fn summarize_stream_failure(download_stderr: &str, convert_stderr: &str) -> String {
    let detail = if !download_stderr.is_empty() {
        download_stderr
    } else if !convert_stderr.is_empty() {
        convert_stderr
    } else {
        "음원 데이터를 받지 못했습니다."
    };
    format!("음원 스트림 시작 실패: {detail}")
}

async fn stream_track(
    Path(id): Path<String>,
    Query(query): Query<StreamQuery>,
) -> CoreResult<Response> {
    let track = {
        let mut map = registry().lock().unwrap();
        prune_tracks(&mut map);
        map.get(&id).cloned()
    }
    .ok_or_else(|| {
        AppError::new(StatusCode::NOT_FOUND, "곡 정보를 찾을 수 없거나 만료되었습니다.")
    })?;

    let is_pcm = query.format.as_deref().is_some_and(|f| f.eq_ignore_ascii_case("pcm"));
    let start_secs = clamp_start_secs(query.start, track.duration_secs);
    let title = track.title.clone();
    let PlayHandle { mut stdout, mut convert, convert_err, download_err } =
        play(&track, is_pcm, start_secs)?;

    // Wait for the first audio chunk before sending HTTP 200 so extraction or
    // decoding failures come back as a real error response instead of silence.
    let mut first = vec![0u8; STREAM_CHUNK_SIZE];
    let first_len = match timeout(FIRST_CHUNK_TIMEOUT, stdout.read(&mut first)).await {
        Ok(Ok(n)) if n > 0 => {
            first.truncate(n);
            n
        }
        Ok(Ok(_)) => {
            let _ = convert.wait().await;
            let dl_err = download_err.await.unwrap_or_default();
            let cv_err = convert_err.await.unwrap_or_default();
            let message = summarize_stream_failure(&dl_err, &cv_err);
            tracing::warn!(
                title,
                download_stderr = dl_err,
                convert_stderr = cv_err,
                "music stream produced 0 bytes"
            );
            return Err(AppError::new(StatusCode::BAD_GATEWAY, message));
        }
        Ok(Err(err)) => {
            let _ = convert.kill().await;
            let dl_err = download_err.await.unwrap_or_default();
            let cv_err = convert_err.await.unwrap_or_default();
            tracing::warn!(%err, title, download_stderr = dl_err, convert_stderr = cv_err, "error reading first music chunk");
            return Err(AppError::new(
                StatusCode::BAD_GATEWAY,
                format!("음원 스트림 읽기 실패: {err}"),
            ));
        }
        Err(_) => {
            let _ = convert.kill().await;
            tracing::warn!(title, "timed out waiting for first music chunk");
            return Err(AppError::new(
                StatusCode::GATEWAY_TIMEOUT,
                "음원 스트림 시작 시간이 초과되었습니다.",
            ));
        }
    };

    let byte_stream = stream::try_unfold(
        (Some(first), stdout, convert, Some(convert_err), first_len, title),
        |(first_chunk, mut stdout, mut child, convert_err, mut sent, title)| async move {
            if let Some(chunk) = first_chunk {
                return Ok(Some((chunk, (None, stdout, child, convert_err, sent, title))));
            }
            let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
            match stdout.read(&mut buf).await {
                Ok(0) => {
                    let status = child.wait().await;
                    let stderr = match convert_err {
                        Some(handle) => handle.await.unwrap_or_default(),
                        None => String::new(),
                    };
                    match status {
                        Ok(s) if !s.success() => {
                            tracing::warn!(status = %s, title, sent, stderr, "ffmpeg failed while streaming music");
                        }
                        Err(err) => {
                            tracing::warn!(%err, title, sent, stderr, "failed waiting for ffmpeg process");
                        }
                        Ok(_) if sent == 0 => {
                            tracing::warn!(title, stderr, "music stream ended with 0 bytes");
                        }
                        _ => {}
                    }
                    Ok(None)
                }
                Ok(n) => {
                    sent += n;
                    buf.truncate(n);
                    Ok(Some((buf, (None, stdout, child, convert_err, sent, title))))
                }
                Err(err) => {
                    tracing::warn!(%err, title, sent, "error reading music stream from ffmpeg");
                    Err(err)
                }
            }
        },
    );

    let content_type = if is_pcm { "application/octet-stream" } else { "audio/mpeg" };
    Ok((
        [(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, "no-store")],
        Body::from_stream(byte_stream),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn youtube_playlist_urls_require_playlist_path_and_list() {
        for url in [
            "https://youtube.com/playlist?list=RDEMn1m2FbvqqVbIocufd18IRg&playnext=1&si=ccJvq1jtu7FpT22R",
            "https://www.youtube.com/playlist?list=PLabc",
            "https://music.youtube.com/playlist?si=x&list=PLabc",
            "http://m.youtube.com/playlist?list=PLabc",
        ] {
            assert!(is_youtube_playlist_url(url), "{url}");
        }
        for url in [
            "https://youtube.com/watch?v=abc&list=PLabc",
            "https://youtube.com/watch?v=abc",
            "https://youtube.com/playlist?list=",
            "https://youtube.com/playlist?si=x",
            "https://fake.youtube.com/playlist?list=PLabc",
            "ftp://youtube.com/playlist?list=PLabc",
        ] {
            assert!(!is_youtube_playlist_url(url), "{url}");
        }
    }

    #[test]
    fn playlist_entries_preserve_available_tracks_in_order() {
        let tracks = parse_playlist_tracks(&json!({"entries": [
            {"id":"a-b", "title":" First ", "channel":"A", "duration":42.5},
            null,
            {"id":"bad/id", "title":"Invalid"},
            {"id":"b", "title":" "},
            {"id":"c", "title":"[Deleted video]"},
            {"id":"d", "title":"[Private video]"},
            {"id":"e", "title":"Last", "uploader":"B", "url":"https://youtu.be/e"}
        ]}))
        .unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].query, "https://www.youtube.com/watch?v=a-b");
        assert_eq!(tracks[0].title.as_deref(), Some("First"));
        assert_eq!(tracks[0].channel.as_deref(), Some("A"));
        assert_eq!(tracks[0].duration_secs, Some(42));
        assert_eq!(tracks[1].query, "https://youtu.be/e");
        assert_eq!(tracks[1].channel.as_deref(), Some("B"));
        assert_eq!(tracks[1].duration_secs, None);
        assert!(parse_playlist_tracks(&json!({"entries": [{"id":"x"}]})).is_err());
    }

    #[test]
    fn youtube_ids_come_from_every_url_format() {
        for url in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com/watch?list=RDx&v=dQw4w9WgXcQ&t=3",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ&si=abc",
            "https://youtu.be/dQw4w9WgXcQ?t=10",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ?feature=share",
            "youtube.com/watch?v=dQw4w9WgXcQ",
        ] {
            assert_eq!(extract_youtube_id(url).as_deref(), Some("dQw4w9WgXcQ"), "{url}");
        }
        for url in [
            "",
            "아이유 좋은 날",
            "https://youtu.be/",
            "https://www.youtube.com/watch?v=",
            "https://www.youtube.com/playlist?list=RDx",
            "https://example.org/watch?v=dQw4w9WgXcQ",
        ] {
            assert_eq!(extract_youtube_id(url), None, "{url}");
        }
    }

    #[tokio::test]
    async fn a_song_is_looked_for_once_but_failures_are_not_kept() {
        let find = || async { parse_track("q", json!({"title": "A"}).to_string()) };
        let (a, b) = tokio::join!(
            remembered("once".into(), find),
            remembered("once".into(), || async { unreachable!() }),
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!((a.title.as_str(), b.title.as_str()), ("A", "A"));
        // Players tell songs apart by their ids, also if one is played again.
        assert_ne!(a.id, b.id);
        assert!(registry().lock().unwrap().contains_key(&b.id));

        let fail = || async { Err(AppError::bad_request("x")) };
        assert!(remembered("fails".into(), fail).await.is_err());
        assert!(remembered("fails".into(), find).await.is_ok());
    }

    /// `cargo test -p kame-core --lib -- --ignored a_prepared_song`
    #[tokio::test]
    #[ignore = "needs yt-dlp, ffmpeg and YouTube"]
    async fn a_prepared_song_starts_at_once() {
        let query = "https://www.youtube.com/watch?v=V6WWJNpIJN4";
        let at = Instant::now();
        prepare(resolve_and_register(query).await.unwrap()).await;
        eprintln!("prepared after {:?}", at.elapsed());
        let at = Instant::now();
        let track = resolve_and_register(query).await.unwrap();
        assert!(prepared(&track).is_some());
        let mut handle = play(&track, false, None).unwrap();
        let mut first = vec![0; STREAM_CHUNK_SIZE];
        assert!(handle.stdout.read(&mut first).await.unwrap() > 0);
        eprintln!("started after {:?}", at.elapsed());
        assert!(at.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn clamp_start_secs_bounds_seek_offset() {
        assert_eq!(clamp_start_secs(None, Some(120)), None);
        assert_eq!(clamp_start_secs(Some(0.0), Some(120)), None);
        assert_eq!(clamp_start_secs(Some(-5.0), Some(120)), None);
        assert_eq!(clamp_start_secs(Some(f64::NAN), Some(120)), None);
        assert_eq!(clamp_start_secs(Some(42.5), Some(120)), Some(42.5));
        assert_eq!(clamp_start_secs(Some(150.0), Some(120)), Some(119.5));
        assert_eq!(clamp_start_secs(Some(30.0), None), Some(30.0));
    }

    #[test]
    fn recommendations_skip_excluded_entries() {
        let meta = json!({"entries": [{"id":"one"}, {"id":null}, {"id":"two"}]});
        let excluded = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect();
        assert_eq!(first_unseen(&meta, &excluded(&["one"])), Some("two"));
        assert_eq!(first_unseen(&meta, &excluded(&["one", "two"])), None);
        assert_eq!(first_unseen(&json!({}), &excluded(&[])), None);
    }
}
