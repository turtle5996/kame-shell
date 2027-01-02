use crate::{
    error::{AppError, Result},
    release, AppState,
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
use std::{
    io::ErrorKind,
    path::Path,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use tokio::{fs, io::AsyncWriteExt, sync::Mutex};
use tokio_util::io::ReaderStream;

const MAX_BYTES: u64 = 250 * 1024 * 1024;
const GITHUB_APK_ASSET: &str = "kame-shell-android.apk";
const GITHUB_META_ASSET: &str = "android.json";
const GITHUB_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const GITHUB_API_TIMEOUT: Duration = Duration::from_secs(10);
const GITHUB_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

static PUBLISH: Mutex<()> = Mutex::const_new(());
static GITHUB_DOWNLOAD: Mutex<()> = Mutex::const_new(());
static GITHUB_CACHE: Mutex<Option<(Instant, Option<RemoteAndroidUpdate>)>> =
    Mutex::const_new(None);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct AndroidUpdateInfo {
    version_name: String,
    version_code: u64,
    sha256: String,
    size_bytes: u64,
    notes: String,
    published_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone)]
struct RemoteAndroidUpdate {
    info: AndroidUpdateInfo,
    apk_url: String,
}

#[derive(Deserialize)]
struct GithubRelease {
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct GithubAndroidMeta {
    version_name: String,
    version_code: u64,
    sha256: String,
    size_bytes: u64,
    #[serde(default)]
    notes: String,
    published_at: chrono::DateTime<chrono::Utc>,
    #[serde(default)]
    url: String,
}

#[derive(Deserialize)]
struct Publish {
    version_name: String,
    version_code: u64,
    #[serde(default)]
    notes: String,
    sha256: Option<String>,
}

enum SelectedUpdate {
    Local(AndroidUpdateInfo),
    Remote(RemoteAndroidUpdate),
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

fn pick_update(
    local: Option<AndroidUpdateInfo>,
    remote: Option<RemoteAndroidUpdate>,
) -> Option<SelectedUpdate> {
    match (local, remote) {
        (Some(l), Some(r)) if r.info.version_code > l.version_code => {
            Some(SelectedUpdate::Remote(r))
        }
        (Some(l), _) => Some(SelectedUpdate::Local(l)),
        (None, Some(r)) => Some(SelectedUpdate::Remote(r)),
        (None, None) => None,
    }
}

fn find_remote_assets(releases: &[GithubRelease]) -> Option<(String, String)> {
    for rel in releases {
        if rel.draft || rel.prerelease {
            continue;
        }
        let meta = rel.assets.iter().find(|a| a.name == GITHUB_META_ASSET);
        let apk = rel.assets.iter().find(|a| a.name == GITHUB_APK_ASSET);
        if let (Some(meta), Some(apk)) = (meta, apk) {
            return Some((meta.browser_download_url.clone(), apk.browser_download_url.clone()));
        }
    }
    None
}

async fn fetch_remote_latest() -> Option<RemoteAndroidUpdate> {
    {
        let cache = GITHUB_CACHE.lock().await;
        if let Some((fetched_at, value)) = cache.as_ref() {
            if fetched_at.elapsed() < GITHUB_CACHE_TTL {
                return value.clone();
            }
        }
    }

    let result = query_github_android().await;
    let value = match result {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(%error, "cannot look up GitHub Android update");
            let cache = GITHUB_CACHE.lock().await;
            return cache.as_ref().and_then(|(_, v)| v.clone());
        }
    };

    let mut cache = GITHUB_CACHE.lock().await;
    *cache = Some((Instant::now(), value.clone()));
    value
}

async fn query_github_android() -> std::result::Result<Option<RemoteAndroidUpdate>, String> {
    let url = format!("https://api.github.com/repos/{}/releases?per_page=10", release::repo());
    let client = release::client(GITHUB_API_TIMEOUT)?;
    let response = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("GitHub API request failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("GitHub API returned {}", response.status()));
    }
    let releases: Vec<GithubRelease> =
        response.json().await.map_err(|e| format!("invalid GitHub releases JSON: {e}"))?;
    let Some((meta_url, fallback_apk_url)) = find_remote_assets(&releases) else {
        return Ok(None);
    };
    let meta_res = client
        .get(&meta_url)
        .send()
        .await
        .map_err(|e| format!("failed to fetch {GITHUB_META_ASSET}: {e}"))?;
    if !meta_res.status().is_success() {
        return Err(format!("{GITHUB_META_ASSET} returned {}", meta_res.status()));
    }
    let meta: GithubAndroidMeta =
        meta_res.json().await.map_err(|e| format!("invalid {GITHUB_META_ASSET}: {e}"))?;
    if meta.version_name.trim().is_empty() || meta.version_code == 0 || meta.sha256.trim().is_empty()
    {
        return Err("invalid Android metadata in GitHub release".into());
    }
    let apk_url = if meta.url.trim().is_empty() { fallback_apk_url } else { meta.url };
    Ok(Some(RemoteAndroidUpdate {
        info: AndroidUpdateInfo {
            version_name: meta.version_name,
            version_code: meta.version_code,
            sha256: meta.sha256,
            size_bytes: meta.size_bytes,
            notes: meta.notes,
            published_at: meta.published_at,
        },
        apk_url,
    }))
}

async fn load_local_optional(dir: &Path) -> Result<Option<AndroidUpdateInfo>> {
    match load(dir).await {
        Ok(info) => Ok(Some(info)),
        Err(err) if err.status == StatusCode::NOT_FOUND => Ok(None),
        Err(err) => Err(err),
    }
}

async fn resolve_latest(dir: &Path) -> Result<SelectedUpdate> {
    let local = load_local_optional(dir).await?;
    let remote = fetch_remote_latest().await;
    pick_update(local, remote).ok_or_else(|| AppError::not_found("mobile update", "android"))
}

async fn latest(State(core): State<AppState>) -> Result<Json<AndroidUpdateInfo>> {
    let dir = core.store.data_dir().join("mobile-updates");
    match resolve_latest(&dir).await? {
        SelectedUpdate::Local(info) => Ok(Json(info)),
        SelectedUpdate::Remote(remote) => Ok(Json(remote.info)),
    }
}

async fn load(dir: &Path) -> Result<AndroidUpdateInfo> {
    let _guard = PUBLISH.lock().await;
    fs::metadata(dir.join("android.apk")).await.map_err(read_error)?;
    let bytes = fs::read(dir.join("android.json")).await.map_err(read_error)?;
    serde_json::from_slice(&bytes).map_err(AppError::internal)
}

async fn ensure_remote_apk_cached(dir: &Path, remote: &RemoteAndroidUpdate) -> Result<fs::File> {
    let _guard = GITHUB_DOWNLOAD.lock().await;
    let apk_path = dir.join("github-android.apk");
    let meta_path = dir.join("github-android.json");

    if let (Ok(_), Ok(bytes)) = (fs::metadata(&apk_path).await, fs::read(&meta_path).await) {
        if let Ok(cached) = serde_json::from_slice::<AndroidUpdateInfo>(&bytes) {
            if cached.sha256.eq_ignore_ascii_case(&remote.info.sha256)
                && cached.version_code == remote.info.version_code
            {
                return fs::File::open(&apk_path).await.map_err(read_error);
            }
        }
    }

    fs::create_dir_all(dir).await.map_err(AppError::internal)?;
    let client = release::client(GITHUB_DOWNLOAD_TIMEOUT).map_err(AppError::internal)?;
    let response = client
        .get(&remote.apk_url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| AppError::new(StatusCode::BAD_GATEWAY, format!("GitHub APK download failed: {e}")))?;

    let (file, tmp_apk) = NamedTempFile::new_in(dir).map_err(AppError::internal)?.into_parts();
    let mut file = fs::File::from_std(file);
    let mut hash = Sha256::new();
    let mut size_bytes = 0u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk
            .map_err(|e| AppError::new(StatusCode::BAD_GATEWAY, format!("GitHub APK download interrupted: {e}")))?;
        size_bytes += chunk.len() as u64;
        if size_bytes > MAX_BYTES {
            return Err(AppError::new(StatusCode::PAYLOAD_TOO_LARGE, "APK too large"));
        }
        hash.update(&chunk);
        file.write_all(&chunk).await.map_err(AppError::internal)?;
    }
    file.flush().await.map_err(AppError::internal)?;
    drop(file);

    let sha256 = format!("{:x}", hash.finalize());
    if size_bytes == 0 || !sha256.eq_ignore_ascii_case(&remote.info.sha256) {
        return Err(AppError::new(StatusCode::BAD_GATEWAY, "GitHub APK empty or SHA-256 mismatch"));
    }

    let mut tmp_meta = NamedTempFile::new_in(dir).map_err(AppError::internal)?;
    serde_json::to_writer(&mut tmp_meta, &remote.info).map_err(AppError::internal)?;
    tmp_apk.persist(&apk_path).map_err(AppError::internal)?;
    tmp_meta.persist(&meta_path).map_err(AppError::internal)?;

    fs::File::open(&apk_path).await.map_err(read_error)
}

async fn download(State(core): State<AppState>) -> Result<impl IntoResponse> {
    let dir = core.store.data_dir().join("mobile-updates");
    let file = match resolve_latest(&dir).await? {
        SelectedUpdate::Local(_) => fs::File::open(dir.join("android.apk")).await.map_err(read_error)?,
        SelectedUpdate::Remote(remote) => ensure_remote_apk_cached(&dir, &remote).await?,
    };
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

    fn info(version_code: u64) -> AndroidUpdateInfo {
        AndroidUpdateInfo {
            version_name: format!("1.0.{version_code}"),
            version_code,
            sha256: "abc".into(),
            size_bytes: 3,
            notes: String::new(),
            published_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn picks_higher_version_and_prefers_local_on_tie() {
        let remote = |code| RemoteAndroidUpdate { info: info(code), apk_url: "https://example/apk".into() };
        assert!(matches!(pick_update(Some(info(2)), Some(remote(3))), Some(SelectedUpdate::Remote(r)) if r.info.version_code == 3));
        assert!(matches!(pick_update(Some(info(3)), Some(remote(3))), Some(SelectedUpdate::Local(l)) if l.version_code == 3));
        assert!(matches!(pick_update(Some(info(4)), Some(remote(3))), Some(SelectedUpdate::Local(l)) if l.version_code == 4));
        assert!(matches!(pick_update(None, Some(remote(2))), Some(SelectedUpdate::Remote(r)) if r.info.version_code == 2));
        assert!(pick_update(None, None).is_none());
    }

    #[test]
    fn finds_latest_non_draft_release_with_android_assets() {
        let asset = |name: &str, url: &str| GithubAsset { name: name.into(), browser_download_url: url.into() };
        let releases = vec![
            GithubRelease {
                draft: true,
                prerelease: false,
                assets: vec![asset(GITHUB_META_ASSET, "draft-meta"), asset(GITHUB_APK_ASSET, "draft-apk")],
            },
            GithubRelease {
                draft: false,
                prerelease: false,
                assets: vec![asset("kame-server-linux-x86_64.tar.gz", "srv")],
            },
            GithubRelease {
                draft: false,
                prerelease: false,
                assets: vec![asset(GITHUB_META_ASSET, "rel-meta"), asset(GITHUB_APK_ASSET, "rel-apk")],
            },
        ];
        assert_eq!(find_remote_assets(&releases), Some(("rel-meta".into(), "rel-apk".into())));
    }
}
