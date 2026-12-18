//! Shows files and folders of this machine in its file manager.

use std::{path::Path, process::Command};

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
