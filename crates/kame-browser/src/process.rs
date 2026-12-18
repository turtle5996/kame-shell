//! The browser process.

use crate::{discovery::PATH_VARIABLE, BrowserError, Result};
use std::{path::Path, process::Stdio, time::Duration};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};

/// The first start after an update can be slow.
const START_TIMEOUT: Duration = Duration::from_secs(30);
const EXIT_TIMEOUT: Duration = Duration::from_secs(3);

/// Killed when dropped.
pub(crate) struct Process {
    child: Child,
    #[cfg(unix)]
    watchdog: Option<Child>,
    profile: TempDir,
}

impl Process {
    /// Returns the address of the browser's DevTools WebSocket too.
    pub async fn start(program: &Path) -> Result<(Self, String)> {
        let profile = tempfile::Builder::new().prefix("kame-browser-").tempdir()?;
        let mut command = Command::new(program);
        command
            .args([
                "--headless=new",
                "--disable-gpu",
                "--no-first-run",
                "--no-default-browser-check",
                "--no-startup-window",
                "--remote-debugging-port=0",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-extensions",
                "--disable-sync",
                "--hide-scrollbars",
                "--mute-audio",
                // Keeps macOS and Linux from asking for the user's keychain.
                "--password-store=basic",
                "--use-mock-keychain",
            ])
            // The default is too small in containers.
            .args(cfg!(target_os = "linux").then_some("--disable-dev-shm-usage"))
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command
            .spawn()
            .map_err(|e| BrowserError::Launch(format!("cannot run {}: {e}", program.display())))?;
        #[cfg(unix)]
        let watchdog = child.id().and_then(|pid| watch(pid, profile.path()));

        let mut stderr = BufReader::new(child.stderr.take().expect("stderr is piped"));
        let mut output = Vec::new();
        let url = timeout(START_TIMEOUT, async {
            loop {
                let start = output.len();
                if stderr.read_until(b'\n', &mut output).await.unwrap_or(0) == 0 {
                    return None;
                }
                let line = String::from_utf8_lossy(&output[start..]);
                if let Some(url) = devtools_url(&line) {
                    return Some(url.to_owned());
                }
            }
        })
        .await;
        let Ok(Some(url)) = url else {
            let output = String::from_utf8_lossy(&output);
            let last: Vec<_> = output.lines().rev().take(5).collect();
            let last = last.into_iter().rev().collect::<Vec<_>>().join("\n");
            let what = if url.is_err() { "it did not start in time" } else { "it exited" };
            return Err(BrowserError::Launch(format!(
                "{what}; set {PATH_VARIABLE} to use another browser\n{last}"
            )));
        };
        // Nobody reads the rest, but a full pipe would block the browser.
        tokio::spawn(async move { tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await });
        let process = Self {
            child,
            #[cfg(unix)]
            watchdog,
            profile,
        };
        Ok((process, url))
    }

    /// Call after asking the browser to quit; it is killed if it does not.
    pub async fn finish(mut self) {
        if timeout(EXIT_TIMEOUT, self.child.wait()).await.is_err() {
            let _ = self.child.kill().await;
        }
        // Its helper processes may take a moment longer to let go of the files.
        for _ in 0..20 {
            match tokio::fs::remove_dir_all(self.profile.path()).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    sleep(Duration::from_millis(100)).await;
                }
                _ => break,
            }
        }
        #[cfg(unix)]
        if let Some(mut watchdog) = self.watchdog {
            let _ = watchdog.kill().await;
        }
    }
}

/// Stops the browser and removes its files even if this process is killed or
/// exits without doing so: its end of the pipe closes, and `read` returns.
#[cfg(unix)]
fn watch(pid: u32, profile: &Path) -> Option<Child> {
    Command::new("/bin/sh")
        .args(["-c", WATCHDOG, &pid.to_string()])
        .arg(profile)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

/// Ctrl-C reaches it too, but must not stop it.
#[cfg(unix)]
const WATCHDOG: &str = r#"trap '' INT HUP
read _; kill "$0"; sleep 1; kill -9 "$0"; sleep 1; rm -rf "$1""#;

fn devtools_url(line: &str) -> Option<&str> {
    let url = line.trim().strip_prefix("DevTools listening on ")?;
    url.starts_with("ws://").then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devtools_address() {
        let url = "ws://127.0.0.1:5/devtools/browser/a-b";
        assert_eq!(devtools_url(&format!("DevTools listening on {url}\r\n")), Some(url));
        assert_eq!(devtools_url("[1:ERROR] something"), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn explains_why_it_did_not_start() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("chrome");
        std::fs::write(&program, "#!/bin/sh\necho no display >&2\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = Process::start(&program).await.err().unwrap().to_string();
        assert!(error.contains("it exited") && error.contains("no display"), "{error}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_watchdog_outlives_us() {
        let mut browser = Command::new("sleep").arg("60").kill_on_drop(true).spawn().unwrap();
        let profile = tempfile::tempdir().unwrap();
        let mut watchdog = watch(browser.id().unwrap(), profile.path()).unwrap();
        assert!(timeout(Duration::from_millis(200), browser.wait()).await.is_err());
        // What the system does when this process dies.
        drop(watchdog.stdin.take());
        timeout(Duration::from_secs(5), browser.wait()).await.expect("stopped").unwrap();
        timeout(Duration::from_secs(5), watchdog.wait()).await.expect("done").unwrap();
        assert!(!profile.path().exists());
    }
}
