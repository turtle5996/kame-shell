//! Shows files and folders of this machine in its file manager, and saves downloads.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::{
    path::{Path, PathBuf},
    process::Command,
};
use tauri::Manager;

/// Downloads a URL from the server into this computer's Downloads folder and returns the saved path.
#[tauri::command]
pub async fn save_download(
    app: tauri::AppHandle,
    url: String,
    filename: String,
) -> Result<String, String> {
    let response = reqwest::get(&url)
        .await
        .map_err(|e| format!("파일을 받지 못했습니다: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("다운로드 실패 ({})", response.status()));
    }
    let bytes = response.bytes().await.map_err(|e| format!("파일을 읽지 못했습니다: {e}"))?;
    save(&app, &bytes, &filename)
}

/// Like `save_download`, for data the page already has.
#[tauri::command(async)]
pub fn save_bytes(
    app: tauri::AppHandle,
    data_base64: String,
    filename: String,
) -> Result<String, String> {
    let bytes = STANDARD.decode(data_base64).map_err(|e| format!("파일을 읽지 못했습니다: {e}"))?;
    save(&app, &bytes, &filename)
}

fn save(app: &tauri::AppHandle, bytes: &[u8], filename: &str) -> Result<String, String> {
    let dir = app.path().download_dir().map_err(|e| format!("다운로드 폴더를 찾을 수 없습니다: {e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("다운로드 폴더를 만들 수 없습니다: {e}"))?;
    let dest = unique_path(&dir, &sanitize_filename(filename));
    std::fs::write(&dest, bytes).map_err(|e| format!("파일을 저장하지 못했습니다: {e}"))?;
    Ok(dest.to_string_lossy().into_owned())
}

fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "download".to_owned()
    } else {
        cleaned
    }
}

fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = p.extension().and_then(|e| e.to_str());
    for i in 1..1000 {
        let next = match ext {
            Some(ext) if !ext.is_empty() => format!("{stem} ({i}).{ext}"),
            _ => format!("{stem} ({i})"),
        };
        let path = dir.join(next);
        if !path.exists() {
            return path;
        }
    }
    candidate
}

/// Selects a file in the Finder (or the like) and opens a folder there.
#[tauri::command(async)]
pub fn reveal_in_finder(path: String) -> Result<(), String> {
    let target = checked(&path)?;
    let mut child =
        command(target).spawn().map_err(|e| format!("파일 관리자를 열 수 없습니다: {e}"))?;
    // Its exit code says nothing on Windows, and on Linux it may run for long.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Absolute, so that it is never taken for an option.
fn checked(path: &str) -> Result<&Path, String> {
    if path.trim().is_empty() {
        return Err("경로가 비어 있습니다.".into());
    }
    let target = Path::new(path);
    if !target.is_absolute() {
        return Err(format!("절대 경로가 아닙니다: {path}"));
    }
    if !target.exists() {
        return Err(format!("이 컴퓨터에서 찾을 수 없습니다: {path}"));
    }
    Ok(target)
}

#[cfg(target_os = "macos")]
fn command(target: &Path) -> Command {
    let mut open = Command::new("/usr/bin/open");
    // `open` would start a folder such as `Some.app` instead of showing it.
    // Only those with an extension can be such packages.
    if !target.is_dir() || target.extension().is_some() {
        open.arg("-R");
    }
    open.arg(target);
    open
}

#[cfg(target_os = "windows")]
fn command(target: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    // Explorer only knows backslashes, and wants the quotes after the comma.
    let path = target.display().to_string().replace('/', "\\");
    let mut explorer = Command::new("explorer.exe");
    if target.is_dir() {
        explorer.arg(path);
    } else {
        explorer.raw_arg(format!("/select,\"{path}\""));
    }
    explorer
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn command(target: &Path) -> Command {
    let folder = if target.is_dir() { target } else { target.parent().unwrap_or(target) };
    let mut open = Command::new("xdg-open");
    open.arg(folder);
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_exists_here_is_shown() {
        for bad in ["", "  ", "-R", "src", "/no/such/place/of/kame"] {
            assert!(checked(bad).is_err(), "{bad}");
        }
        assert!(checked(env!("CARGO_MANIFEST_DIR")).is_ok());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn files_and_packages_are_selected_and_folders_opened() {
        let revealed = |path: &str| command(Path::new(path)).get_args().any(|arg| arg == "-R");
        assert!(!revealed(env!("CARGO_MANIFEST_DIR")));
        assert!(revealed(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")));
        assert!(revealed("/System/Library/CoreServices/Finder.app"));
    }
}
