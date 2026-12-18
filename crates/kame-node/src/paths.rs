//! Per-user data directory and API token, shared by core, CLI and desktop app.

use anyhow::{Context, Result};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

/// `KAME_DATA_DIR`, or the platform's data directory.
pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("KAME_DATA_DIR").filter(|d| !d.is_empty()) {
        return Ok(dir.into());
    }
    Ok(dirs::data_dir().context("no data directory for this user")?.join("kame-shell"))
}

/// The home directory of this user.
pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

/// Resolves links, without the `\\?\` notation of Windows that git does not accept.
pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    dunce::canonicalize(path)
}

/// Replaces a leading `~` by the home directory of this user.
pub fn expand_home(path: &str) -> String {
    match (path.strip_prefix("~/"), home_dir()) {
        (None, Some(home)) if path == "~" => home.display().to_string(),
        (Some(rest), Some(home)) => format!("{}/{rest}", home.display()),
        _ => path.to_owned(),
    }
}

/// `KAME_TOKEN`, or the token saved in `dir`.
pub fn read_token(dir: &Path) -> Option<String> {
    let saved = || fs::read_to_string(dir.join("token")).ok();
    std::env::var("KAME_TOKEN")
        .ok()
        .or_else(saved)
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
}

/// Like [`read_token`], generating and saving one on first use.
pub fn ensure_token(dir: &Path) -> Result<String> {
    if let Some(token) = read_token(dir) {
        return Ok(token);
    }
    fs::create_dir_all(dir)?;
    let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(dir.join("token"))?.write_all(token.as_bytes())?;
    Ok(token)
}
