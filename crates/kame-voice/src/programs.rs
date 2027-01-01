//! Finding and running the programs that work offline.

use crate::{Result, VoiceError};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command};

static TOOLS_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Names the directory of the programs that the server brought along. Only the
/// first call has an effect, which the result tells.
pub fn set_tools_dir(dir: &Path) -> bool {
    TOOLS_DIR.set(dir.to_owned()).is_ok()
}

pub fn find(program: &str) -> Option<PathBuf> {
    which::which_in(program, Some(search_path()), std::env::temp_dir()).ok()
}

/// The server's own programs, `PATH`, and the usual install locations, which GUI
/// apps do not inherit.
pub fn search_path() -> OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = TOOLS_DIR.get().cloned().into_iter().collect();
    dirs.extend(std::env::split_paths(&current));
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".local/bin"));
    }
    if !cfg!(windows) {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    }
    std::env::join_paths(dirs).unwrap_or(current)
}

pub fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    // The Python ones look for `ffmpeg`, and would not write Korean in UTF-8.
    command.env("PATH", search_path()).env("PYTHONIOENCODING", "utf-8").kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
}

/// Runs the program to its end and returns what it printed.
pub async fn run(mut command: Command, input: &str, timeout: Duration) -> Result<String> {
    let program = Path::new(command.as_std().get_program());
    let name = program.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| VoiceError::NotAvailable(format!("cannot start {name}: {e}")))?;
    let mut stdin = child.stdin.take();
    let write = async {
        if let Some(mut stdin) = stdin.take() {
            // Fails if the program ended early, which its status explains.
            let _ = stdin.write_all(input.as_bytes()).await;
        }
    };
    let work = async { tokio::join!(write, child.wait_with_output()).1 };
    let output = tokio::time::timeout(timeout, work)
        .await
        .map_err(|_| VoiceError::Timeout(name.clone()))??;
    if !output.status.success() {
        let errors = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = errors.lines().filter(|l| !l.trim().is_empty()).collect();
        // The reason comes last.
        let reason = lines[lines.len().saturating_sub(3)..].join(" ");
        let reason: String = reason.chars().take(500).collect();
        return Err(VoiceError::Failed(format!("{name} failed ({}): {reason}", output.status)));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The files with this extension in directories below the home or an absolute path.
pub fn model_files(dirs: &[impl AsRef<Path>], extension: &str) -> Vec<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let mut files: Vec<PathBuf> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(home.join(dir)).ok())
        .flat_map(|entries| entries.flatten().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|e| e == extension) && path.is_file())
        .collect();
    files.sort();
    files
}

pub fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}
