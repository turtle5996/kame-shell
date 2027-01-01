//! Local YouTube Music search and audio streaming for live voice calls.
//!
//! Runs directly on whichever `kame-core` handles the `/ws/voice/live` session,
//! so music playback keeps working even when the hub/main server is offline.

use crate::{
    error::{AppError, Result as CoreResult},
    AppState,
};
use axum::{
    body::Body,
    extract::{Path, Query},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use futures::stream;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::PathBuf,
    process::Stdio,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};
use uuid::Uuid;

const MAX_TRACKS: usize = 24;
const TRACK_TTL: Duration = Duration::from_secs(30 * 60);
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(25);
const STREAM_CHUNK_SIZE: usize = 16 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct MusicTrack {
    pub id: String,
    pub title: String,
    pub channel: Option<String>,
    pub duration_secs: Option<u64>,
    pub source_url: String,
    created_at: Instant,
}

static TRACKS: OnceLock<Mutex<HashMap<String, MusicTrack>>> = OnceLock::new();

fn registry() -> &'static Mutex<HashMap<String, MusicTrack>> {
    TRACKS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new().route("/voice/live/music/{id}/stream", get(stream_track))
}

#[derive(Debug, Default, Deserialize)]
struct StreamQuery {
    format: Option<String>,
}

/// Finds an executable in `PATH` or common user install directories.
pub(crate) fn find_binary(name: &str) -> Option<PathBuf> {
    let exe_name =
        if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() };

    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(&exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let mut fallbacks: Vec<PathBuf> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        fallbacks.push(home.join(".local/bin").join(&exe_name));
    }
    fallbacks.push(PathBuf::from("/opt/homebrew/bin").join(&exe_name));
    fallbacks.push(PathBuf::from("/usr/local/bin").join(&exe_name));
    fallbacks.push(PathBuf::from("/usr/bin").join(&exe_name));
    fallbacks.push(PathBuf::from("/bin").join(&exe_name));

    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        fallbacks.push(local.join("Microsoft/WinGet/Links").join(&exe_name));
        fallbacks.push(local.join("Programs").join(name).join(&exe_name));
    }

    fallbacks.into_iter().find(|p| p.is_file())
}

fn is_youtube_url(query: &str) -> bool {
    let lower = query.trim().to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && (lower.contains("youtube.com/")
            || lower.contains("youtu.be/")
            || lower.contains("music.youtube.com/"))
}

fn prune_tracks(map: &mut HashMap<String, MusicTrack>) {
    let now = Instant::now();
    map.retain(|_, track| now.duration_since(track.created_at) < TRACK_TTL);
    if map.len() >= MAX_TRACKS {
        let mut entries: Vec<_> =
            map.iter().map(|(id, t)| (id.clone(), t.created_at)).collect();
        entries.sort_by_key(|(_, created)| *created);
        let remove_count = map.len() - MAX_TRACKS + 1;
        for (id, _) in entries.into_iter().take(remove_count) {
            map.remove(&id);
        }
    }
}

pub(crate) async fn resolve_and_register(query: &str) -> CoreResult<MusicTrack> {
    let query = query.trim();
    if query.is_empty() {
        return Err(AppError::bad_request("재생할 곡 이름이나 검색어를 입력하세요."));
    }

    let ytdlp = find_binary("yt-dlp").ok_or_else(|| {
        AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "이 기기에 yt-dlp가 설치되어 있지 않아 음악을 재생할 수 없습니다.",
        )
    })?;
    let _ffmpeg = find_binary("ffmpeg").ok_or_else(|| {
        AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "이 기기에 ffmpeg가 설치되어 있지 않아 음악을 재생할 수 없습니다.",
        )
    })?;

    let target =
        if is_youtube_url(query) { query.to_owned() } else { format!("ytsearch1:{query}") };

    let mut cmd = Command::new(ytdlp);
    cmd.args([
        "--no-playlist",
        "--no-warnings",
        "--quiet",
        "-f",
        "bestaudio/best",
        "-j",
        "--",
        &target,
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let output = timeout(RESOLVE_TIMEOUT, cmd.output())
        .await
        .map_err(|_| AppError::new(StatusCode::GATEWAY_TIMEOUT, "곡 검색 시간이 초과되었습니다."))?
        .map_err(|e| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("yt-dlp 실행 실패: {e}"),
            )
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

    let meta: Value = serde_json::from_str(&first_line).map_err(|e| {
        AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("yt-dlp 응답을 읽지 못했습니다: {e}"),
        )
    })?;

    let source_url = meta["url"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::new(StatusCode::BAD_GATEWAY, "오디오 스트림 주소를 찾지 못했습니다."))?
        .to_owned();

    let title = meta["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(query)
        .to_owned();
    let channel = meta["channel"]
        .as_str()
        .or_else(|| meta["uploader"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let duration_secs = meta["duration"].as_f64().filter(|d| *d > 0.0).map(|d| d as u64);

    let track = MusicTrack {
        id: Uuid::new_v4().to_string(),
        title,
        channel,
        duration_secs,
        source_url,
        created_at: Instant::now(),
    };

    let mut map = registry().lock().unwrap();
    prune_tracks(&mut map);
    map.insert(track.id.clone(), track.clone());
    Ok(track)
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
    .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "곡 정보를 찾을 수 없거나 만료되었습니다."))?;

    let ffmpeg = find_binary("ffmpeg").ok_or_else(|| {
        AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "이 기기에 ffmpeg가 설치되어 있지 않습니다.",
        )
    })?;

    let is_pcm = query.format.as_deref().is_some_and(|f| f.eq_ignore_ascii_case("pcm"));

    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-loglevel",
        "error",
        "-reconnect",
        "1",
        "-reconnect_streamed",
        "1",
        "-reconnect_delay_max",
        "5",
        "-i",
        &track.source_url,
        "-vn",
        "-ar",
        "48000",
        "-ac",
        "2",
    ]);
    if is_pcm {
        cmd.args(["-f", "s16le", "pipe:1"]);
    } else {
        cmd.args(["-b:a", "128k", "-f", "mp3", "pipe:1"]);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("ffmpeg 실행 실패: {e}"),
        )
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "ffmpeg 출력 스트림을 열지 못했습니다.")
    })?;

    let byte_stream = stream::try_unfold((stdout, child), |(mut stdout, child)| async move {
        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
        match stdout.read(&mut buf).await {
            Ok(0) => Ok(None),
            Ok(n) => {
                buf.truncate(n);
                Ok(Some((buf, (stdout, child))))
            }
            Err(err) => Err(err),
        }
    });

    let content_type = if is_pcm { "application/octet-stream" } else { "audio/mpeg" };
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(byte_stream),
    )
        .into_response())
}
