//! Pages and pictures an AI made on this machine, shown inline in the chat.

use crate::{
    error::{AppError, Result},
    AppState,
};
use axum::{
    extract::Query,
    http::{header, StatusCode},
    response::IntoResponse,
    routing::get,
    Router,
};
use kame_node::NodeError;
use serde::Deserialize;
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tokio::{fs, io::AsyncReadExt};

/// The full path, as `<img>` and `<iframe>` may pass the token in its query.
pub(crate) const PATH: &str = "/api/v1/preview";
const MAX_BYTES: u64 = 10 * 1024 * 1024;

/// Relative to `/api/v1`.
pub(crate) fn routes() -> Router<AppState> {
    Router::new().route("/preview", get(preview))
}

#[derive(Deserialize)]
struct PreviewQuery {
    path: String,
    #[serde(default)]
    download: bool,
}

pub(crate) fn content_disposition(path: &Path) -> String {
    let raw = path.file_name().and_then(|n| n.to_str()).unwrap_or("download");
    let safe: String = raw
        .chars()
        .map(|c| if c.is_control() || c == '"' || c == '\\' || c == '/' { '_' } else { c })
        .collect();
    format!("attachment; filename=\"{safe}\"")
}

async fn preview(Query(query): Query<PreviewQuery>) -> Result<impl IntoResponse> {
    let (path, content_type) = resolve(&query.path).await?;
    let bytes = read(&path).await?;
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, header::HeaderValue::from_static(content_type));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
    // Scripts may run, but not as this server's origin, which has the API.
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        header::HeaderValue::from_static("sandbox allow-scripts"),
    );
    // The URL may contain the token.
    headers.insert(header::REFERRER_POLICY, header::HeaderValue::from_static("no-referrer"));
    if query.download {
        if let Ok(value) = header::HeaderValue::from_str(&content_disposition(&path)) {
            headers.insert(header::CONTENT_DISPOSITION, value);
        }
    }
    Ok((headers, bytes))
}

/// The real path, if it may be shown, and its type. Everything is checked after
/// links are followed, so that none can lead elsewhere or hide another type.
async fn resolve(given: &str) -> Result<(PathBuf, &'static str)> {
    let home = dirs::home_dir();
    let path = match (given.strip_prefix("~/"), &home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(given),
    };
    if !path.is_absolute() {
        return Err(AppError::bad_request("the path must be absolute or start with ~/"));
    }
    let path = fs::canonicalize(&path).await.map_err(|e| match e.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => AppError::not_found("file", given),
        ErrorKind::InvalidInput => AppError::bad_request("invalid path"),
        _ => NodeError::Io(e).into(),
    })?;

    let mut allowed = false;
    for root in home.into_iter().chain([std::env::temp_dir()]) {
        allowed |= fs::canonicalize(root).await.is_ok_and(|root| path.starts_with(root));
    }
    if !allowed {
        let message = "only files in the home and temporary directories can be previewed";
        return Err(AppError::new(StatusCode::FORBIDDEN, message));
    }
    let content_type = content_type(&path)
        .ok_or_else(|| AppError::bad_request("only HTML, SVG and images can be previewed"))?;
    Ok((path, content_type))
}

fn content_type(path: &Path) -> Option<&'static str> {
    Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    })
}

async fn read(path: &Path) -> Result<Vec<u8>> {
    // Checked before it is opened, as opening a pipe would wait for a writer.
    let metadata = fs::metadata(path).await.map_err(NodeError::Io)?;
    if !metadata.is_file() {
        return Err(AppError::bad_request("not a file"));
    }
    let mut bytes = Vec::new();
    if metadata.len() <= MAX_BYTES {
        let file = fs::File::open(path).await.map_err(NodeError::Io)?;
        // It may still be growing.
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes).await.map_err(NodeError::Io)?;
    }
    if metadata.len().max(bytes.len() as u64) > MAX_BYTES {
        return Err(AppError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("previews must not be larger than {} MB", MAX_BYTES / 1024 / 1024),
        ));
    }
    Ok(bytes)
}
