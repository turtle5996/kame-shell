//! Local YouTube Music search and audio streaming for live voice calls.
//!
//! Runs directly on whichever `kame-core` handles the `/ws/voice/live` session,
//! so music playback keeps working even when the hub/main server is offline.

pub(crate) mod playlists;
mod player;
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
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStderr, ChildStdout, Command},
    task::JoinHandle,
    time::timeout,
};
use uuid::Uuid;

const MAX_TRACKS: usize = 24;
const TRACK_TTL: Duration = Duration::from_secs(30 * 60);
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(40);
const FIRST_CHUNK_TIMEOUT: Duration = Duration::from_secs(25);
const STREAM_CHUNK_SIZE: usize = 16 * 1024;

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
    playlists::routes().route("/voice/live/music/{id}/stream", get(stream_track))
}

#[derive(Debug, Default, Deserialize)]
struct StreamQuery {
    format: Option<String>,
}

fn program(name: &str) -> CoreResult<PathBuf> {
    kame_voice::find_program(name)
        .ok_or_else(|| AppError::new(StatusCode::SERVICE_UNAVAILABLE, tools::missing(name)))
}

/// `yt-dlp`, which needs a JavaScript runtime for some of YouTube's formats.
fn yt_dlp() -> CoreResult<Command> {
    let mut command = kame_voice::program_command(&program("yt-dlp")?);
    if let Some(node) = find_node() {
        command.arg("--js-runtimes").arg(format!("node:{}", node.display()));
    }
    command.args(["--no-playlist", "--no-warnings", "--quiet", "-f", "bestaudio/best"]);
    Ok(command)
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

    // Exercise the full live session without launching external programs in tests.
    #[cfg(test)]
    if let Some(info) = query.strip_prefix("fixture:") {
        return register(query, info.to_owned());
    }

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

    register(query, first_line)
}

fn register(query: &str, first_line: String) -> CoreResult<MusicTrack> {
    let meta: Value = serde_json::from_str(&first_line).map_err(|e| {
        AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("yt-dlp 응답을 읽지 못했습니다: {e}"),
        )
    })?;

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

    let url = meta["webpage_url"]
        .as_str()
        .filter(|url| !url.is_empty())
        .map(str::to_owned)
        .or_else(|| meta["id"].as_str().map(|id| format!("https://www.youtube.com/watch?v={id}")));

    let track = MusicTrack {
        url,
        id: Uuid::new_v4().to_string(),
        title,
        channel,
        duration_secs,
        info: first_line,
        created_at: Instant::now(),
    };

    let mut map = registry().lock().unwrap();
    prune_tracks(&mut map);
    map.insert(track.id.clone(), track.clone());
    Ok(track)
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
fn play(track: &MusicTrack, is_pcm: bool) -> CoreResult<PlayHandle> {
    let failed = |e: std::io::Error| {
        AppError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("음악 재생 실패: {e}"))
    };
    let mut download = yt_dlp()?;
    download.args(["--load-info-json", "-", "-o", "-"]);
    let mut convert = kame_voice::program_command(&program("ffmpeg")?);
    convert.args(["-loglevel", "error", "-i", "pipe:0", "-vn", "-ar", "48000", "-ac", "2"]);
    if is_pcm {
        convert.args(["-f", "s16le", "pipe:1"]);
    } else {
        convert.args(["-b:a", "128k", "-f", "mp3", "pipe:1"]);
    }
    for command in [&mut download, &mut convert] {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
    }
    let mut download = download.spawn().map_err(failed)?;
    let mut convert = convert.spawn().map_err(failed)?;
    let pipe = || failed(std::io::ErrorKind::BrokenPipe.into());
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
    let mut handle = play(&track, true).unwrap();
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
    .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "곡 정보를 찾을 수 없거나 만료되었습니다."))?;

    let is_pcm = query.format.as_deref().is_some_and(|f| f.eq_ignore_ascii_case("pcm"));
    let title = track.title.clone();
    let PlayHandle { mut stdout, mut convert, convert_err, download_err } = play(&track, is_pcm)?;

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
            tracing::warn!(title, download_stderr = dl_err, convert_stderr = cv_err, "music stream produced 0 bytes");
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
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(byte_stream),
    )
        .into_response())
}
