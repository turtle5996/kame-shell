use crate::{
    error::{AppError, Result},
    AppState,
};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Query, State},
    http::{header, StatusCode},
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io::ErrorKind, path::Path};
use tempfile::NamedTempFile;
use tokio::{fs, io::AsyncWriteExt, sync::Mutex};
use tokio_util::io::ReaderStream;

const MAX_BYTES: u64 = 250 * 1024 * 1024;
static PUBLISH: Mutex<()> = Mutex::const_new(());

#[derive(Debug, Serialize, Deserialize)]
struct AndroidUpdateInfo {
    version_name: String,
    version_code: u64,
    sha256: String,
    size_bytes: u64,
    notes: String,
    published_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Deserialize)]
struct Publish {
    version_name: String,
    version_code: u64,
    #[serde(default)]
    notes: String,
    sha256: Option<String>,
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/mobile/android/latest", get(latest))
        .route("/mobile/android/apk", get(download).put(upload).layer(DefaultBodyLimit::disable()))
}

fn read_error(error: std::io::Error) -> AppError {
    if error.kind() == ErrorKind::NotFound {
        AppError::not_found("mobile update", "android")
    } else {
        AppError::internal(error)
    }
}

async fn latest(State(core): State<AppState>) -> Result<Json<AndroidUpdateInfo>> {
    load(&core.store.data_dir().join("mobile-updates")).await.map(Json)
}

async fn load(dir: &Path) -> Result<AndroidUpdateInfo> {
    let _guard = PUBLISH.lock().await;
    fs::metadata(dir.join("android.apk")).await.map_err(read_error)?;
    let bytes = fs::read(dir.join("android.json")).await.map_err(read_error)?;
    serde_json::from_slice(&bytes).map_err(AppError::internal)
}

async fn download(State(core): State<AppState>) -> Result<impl IntoResponse> {
    let file = fs::File::open(core.store.data_dir().join("mobile-updates/android.apk"))
        .await
        .map_err(read_error)?;
    let size = file.metadata().await.map_err(AppError::internal)?.len();
    Ok((
        [
            (header::CONTENT_TYPE, "application/vnd.android.package-archive".to_owned()),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"android.apk\"".to_owned()),
        ],
        Body::from_stream(ReaderStream::new(file)),
    ))
}

async fn upload(
    State(core): State<AppState>,
    Query(query): Query<Publish>,
    body: Body,
) -> Result<Json<AndroidUpdateInfo>> {
    save(&core.store.data_dir().join("mobile-updates"), query, body, MAX_BYTES).await.map(Json)
}

async fn save(dir: &Path, query: Publish, body: Body, limit: u64) -> Result<AndroidUpdateInfo> {
    if query.version_name.trim().is_empty() || query.version_code == 0 {
        return Err(AppError::bad_request("invalid Android version"));
    }
    fs::create_dir_all(dir).await.map_err(AppError::internal)?;
    let (file, apk) = NamedTempFile::new_in(dir).map_err(AppError::internal)?.into_parts();
    let mut file = fs::File::from_std(file);
    let mut hash = Sha256::new();
    let mut size_bytes = 0;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| AppError::bad_request("invalid APK body"))?;
        size_bytes += chunk.len() as u64;
        if size_bytes > limit {
            return Err(AppError::new(StatusCode::PAYLOAD_TOO_LARGE, "APK too large"));
        }
        hash.update(&chunk);
        file.write_all(&chunk).await.map_err(AppError::internal)?;
    }
    file.flush().await.map_err(AppError::internal)?;
    drop(file);
    let sha256 = format!("{:x}", hash.finalize());
    if size_bytes == 0 || query.sha256.is_some_and(|s| !s.eq_ignore_ascii_case(&sha256)) {
        return Err(AppError::bad_request("empty APK or SHA-256 mismatch"));
    }
    let info = AndroidUpdateInfo {
        version_name: query.version_name,
        version_code: query.version_code,
        sha256,
        size_bytes,
        notes: query.notes,
        published_at: chrono::Utc::now(),
    };
    let mut json = NamedTempFile::new_in(dir).map_err(AppError::internal)?;
    serde_json::to_writer(&mut json, &info).map_err(AppError::internal)?;
    // Serialize the two replacements and prevent cancellation between them.
    let _guard = PUBLISH.lock().await;
    apk.persist(dir.join("android.apk")).map_err(AppError::internal)?;
    json.persist(dir.join("android.json")).map_err(AppError::internal)?;
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn version() -> Publish {
        Publish { version_name: "1.0".into(), version_code: 1, notes: "test".into(), sha256: None }
    }

    #[tokio::test]
    async fn publish_and_require_both_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        save(dir, version(), Body::from("abc"), 3).await.unwrap();
        let info = load(dir).await.unwrap();
        assert_eq!(info.size_bytes, 3);
        assert_eq!(info.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        for name in ["android.apk", "android.json"] {
            fs::remove_file(dir.join(name)).await.unwrap();
            assert_eq!(load(dir).await.unwrap_err().status, StatusCode::NOT_FOUND);
            fs::write(dir.join(name), "abc").await.unwrap();
        }
    }

    #[tokio::test]
    async fn rejected_upload_preserves_release() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        save(dir, version(), Body::from("old"), 3).await.unwrap();
        let bad = Publish { sha256: Some("bad".into()), ..version() };
        assert_eq!(
            save(dir, bad, Body::from("new"), 3).await.unwrap_err().status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            save(dir, version(), Body::from("large"), 3).await.unwrap_err().status,
            StatusCode::PAYLOAD_TOO_LARGE
        );
        assert_eq!(fs::read(dir.join("android.apk")).await.unwrap(), b"old");
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 2);
    }
}
