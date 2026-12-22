//! Local character storage (images and Live2D models) under the app data dir,
//! served to the webview through the `kamechar` URI scheme.

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{http, AppHandle, Manager};

const CORE_FILE: &str = "live2dcubismcore.min.js";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterEntry {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub entry: String,
    pub size_bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterLibrary {
    pub items: Vec<CharacterEntry>,
    pub has_cubism_core: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Index {
    #[serde(default)]
    items: Vec<CharacterEntry>,
}

fn root(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("characters");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn load_index(root: &Path) -> Index {
    fs::read(root.join("index.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_index(root: &Path, index: &Index) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(index).map_err(|e| e.to_string())?;
    fs::write(root.join("index.json"), json).map_err(|e| e.to_string())
}

fn new_id() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("c{nanos:x}{:x}", N.fetch_add(1, Ordering::Relaxed))
}

/// Ids become directory names, so only a conservative alphabet is allowed.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn check_id(id: &str) -> Result<(), String> {
    valid_id(id).then_some(()).ok_or_else(|| "invalid id".to_string())
}

/// A relative path with no traversal, absolute prefix, backslash or NUL.
fn safe_rel(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\\', '\0', ':'])
        && path.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

fn check_rel(path: &str) -> Result<(), String> {
    safe_rel(path).then_some(()).ok_or_else(|| "invalid path".to_string())
}

fn decode_b64(data: &str) -> Result<Vec<u8>, String> {
    STANDARD.decode(data.trim()).map_err(|e| format!("invalid base64: {e}"))
}

fn dir_size(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

fn mime(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "json" => "application/json",
        "js" => "application/javascript",
        "wasm" => "application/wasm",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "jpg" | "jpeg" => "image/jpeg",
        _ => "application/octet-stream",
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Maps a request path to a file under `root`; Err carries the HTTP status.
fn resolve(root: &Path, uri_path: &str) -> Result<PathBuf, u16> {
    let decoded = percent_decode(uri_path).ok_or(400u16)?;
    let rel = decoded.strip_prefix('/').ok_or(400u16)?;
    let target = if rel == format!("core/{CORE_FILE}") {
        root.join(CORE_FILE)
    } else {
        let rest = rel.strip_prefix("models/").ok_or(404u16)?;
        let (id, file) = rest.split_once('/').ok_or(400u16)?;
        if !valid_id(id) || !safe_rel(file) {
            return Err(400);
        }
        root.join(id).join(file)
    };
    let root = root.canonicalize().map_err(|_| 404u16)?;
    let real = target.canonicalize().map_err(|_| 404u16)?;
    if real.starts_with(&root) && real.is_file() {
        Ok(real)
    } else {
        Err(403)
    }
}

pub fn handle_scheme(
    app: &AppHandle,
    req: &http::Request<Vec<u8>>,
) -> http::Response<Vec<u8>> {
    let build = |status: u16, ctype: &str, body: Vec<u8>| {
        http::Response::builder()
            .status(status)
            .header("Content-Type", ctype)
            .header("Access-Control-Allow-Origin", "*")
            .header("Access-Control-Allow-Methods", "GET, OPTIONS")
            .body(body)
            .unwrap()
    };
    if req.method() == http::Method::OPTIONS {
        return build(204, "text/plain", Vec::new());
    }
    let Ok(root) = root(app) else {
        return build(500, "text/plain", Vec::new());
    };
    match resolve(&root, req.uri().path()) {
        Ok(path) => match fs::read(&path) {
            Ok(bytes) => build(200, mime(&path.to_string_lossy()), bytes),
            Err(_) => build(404, "text/plain", Vec::new()),
        },
        Err(status) => build(status, "text/plain", Vec::new()),
    }
}

#[tauri::command]
pub fn characters_list(app: AppHandle) -> Result<CharacterLibrary, String> {
    let root = root(&app)?;
    Ok(CharacterLibrary {
        items: load_index(&root).items,
        has_cubism_core: root.join(CORE_FILE).is_file(),
    })
}

#[tauri::command]
pub fn characters_import_image(
    app: AppHandle,
    name: String,
    ext: String,
    data_base64: String,
) -> Result<CharacterEntry, String> {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    if !["png", "gif", "webp"].contains(&ext.as_str()) {
        return Err("unsupported image type".into());
    }
    let bytes = decode_b64(&data_base64)?;
    let root = root(&app)?;
    let id = new_id();
    let entry_name = format!("avatar.{ext}");
    let dir = root.join(&id);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    fs::write(dir.join(&entry_name), &bytes).map_err(|e| e.to_string())?;
    let entry = CharacterEntry {
        id,
        name,
        kind: "image".into(),
        entry: entry_name,
        size_bytes: bytes.len() as u64,
    };
    let mut index = load_index(&root);
    index.items.push(entry.clone());
    save_index(&root, &index)?;
    Ok(entry)
}

#[tauri::command]
pub fn characters_create_live2d(
    app: AppHandle,
    name: String,
    entry: String,
) -> Result<CharacterEntry, String> {
    check_rel(&entry)?;
    if !entry.ends_with(".model3.json") {
        return Err("entry must end with .model3.json".into());
    }
    let root = root(&app)?;
    let id = new_id();
    fs::create_dir_all(root.join(&id)).map_err(|e| e.to_string())?;
    let item = CharacterEntry { id, name, kind: "live2d".into(), entry, size_bytes: 0 };
    let mut index = load_index(&root);
    index.items.push(item.clone());
    save_index(&root, &index)?;
    Ok(item)
}

#[tauri::command]
pub fn characters_write_file(
    app: AppHandle,
    id: String,
    rel_path: String,
    data_base64: String,
) -> Result<(), String> {
    check_id(&id)?;
    check_rel(&rel_path)?;
    let bytes = decode_b64(&data_base64)?;
    let file = root(&app)?.join(&id).join(&rel_path);
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(file, bytes).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn characters_finalize_live2d(app: AppHandle, id: String) -> Result<CharacterEntry, String> {
    check_id(&id)?;
    let root = root(&app)?;
    let mut index = load_index(&root);
    let item = index
        .items
        .iter_mut()
        .find(|i| i.id == id)
        .ok_or_else(|| "character not found".to_string())?;
    let dir = root.join(&id);
    if !dir.join(&item.entry).is_file() {
        return Err("entry file missing".into());
    }
    item.size_bytes = dir_size(&dir);
    let updated = item.clone();
    save_index(&root, &index)?;
    Ok(updated)
}

#[tauri::command]
pub fn characters_delete(app: AppHandle, id: String) -> Result<(), String> {
    check_id(&id)?;
    let root = root(&app)?;
    let dir = root.join(&id);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    let mut index = load_index(&root);
    index.items.retain(|i| i.id != id);
    save_index(&root, &index)
}

#[tauri::command]
pub fn characters_set_cubism_core(app: AppHandle, data_base64: String) -> Result<(), String> {
    let bytes = decode_b64(&data_base64)?;
    if bytes.is_empty() {
        return Err("empty file".into());
    }
    fs::write(root(&app)?.join(CORE_FILE), bytes).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn characters_remove_cubism_core(app: AppHandle) -> Result<(), String> {
    let file = root(&app)?.join(CORE_FILE);
    if file.exists() {
        fs::remove_file(file).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_paths() {
        assert!(safe_rel("a/b.model3.json"));
        for bad in ["", "/a", "../a", "a/../b", "a\\b", "a//b", "./a", "a/."] {
            assert!(!safe_rel(bad), "{bad}");
        }
    }

    #[test]
    fn ids() {
        assert!(valid_id("abc-1_Z"));
        assert!(!valid_id(""));
        assert!(!valid_id("a/b"));
        assert!(!valid_id(".."));
        assert!(valid_id(&new_id()));
    }

    #[test]
    fn mimes() {
        assert_eq!(mime("a.model3.json"), "application/json");
        assert_eq!(mime("x.JS"), "application/javascript");
        assert_eq!(mime("a.wasm"), "application/wasm");
        assert_eq!(mime("a.PNG"), "image/png");
        assert_eq!(mime("a.jpeg"), "image/jpeg");
        assert_eq!(mime("a.moc3"), "application/octet-stream");
    }

    #[test]
    fn base64() {
        assert_eq!(decode_b64("aGk=").unwrap(), b"hi");
        assert!(decode_b64("!!").is_err());
    }

    #[test]
    fn resolve_rejects_traversal() {
        let root = std::env::temp_dir().join(format!("kamechar-{}", new_id()));
        fs::create_dir_all(root.join("abc")).unwrap();
        fs::write(root.join("abc/a b.png"), b"x").unwrap();
        assert!(resolve(&root, "/models/abc/a%20b.png").is_ok());
        assert_eq!(resolve(&root, "/models/abc/%2e%2e/x"), Err(400));
        assert_eq!(resolve(&root, "/models/abc/missing.png"), Err(404));
        assert_eq!(resolve(&root, "/models/abc/a%5Cb"), Err(400));
        fs::remove_dir_all(&root).ok();
    }
}
