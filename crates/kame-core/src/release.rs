//! Updates from the releases on GitHub: a server that runs a downloaded
//! `kame-core` replaces it with the one of the latest release, and starts again.

use crate::{AppState, Core};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::task::JoinSet;

/// Where the releases are. `KAME_UPDATE_REPO` names another `owner/name`.
const REPO: &str = "turtle5996/kame-shell";
/// How often the latest release is looked up.
const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// How old a lookup may be when the user asks.
const RECHECK: Duration = Duration::from_secs(5 * 60);
const RECHECK_TIMEOUT: Duration = Duration::from_secs(2);
const API_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MAX_DOWNLOAD: u64 = 300 * 1024 * 1024;
/// Lists the SHA-256 of every file of a release.
const SUMS: &str = "SHA256SUMS";
/// The binaries of a server, without `.exe`.
const BINARIES: [&str; 2] = ["kame-core", "kame"];
/// Set for the process that an update starts, which may have to wait for the
/// old one to let go of the port.
pub(crate) const RESTARTED: &str = "KAME_RESTARTED";

/// The latest release, as far as it is known.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Release {
    pub tag: String,
    /// Of the commit it was built from, as abbreviated as in `KAME_GIT_SHA`.
    pub sha: String,
}

#[derive(Default)]
pub(crate) struct Releases {
    latest: Mutex<Option<Release>>,
    /// When the latest release was last looked up.
    checked: Mutex<Option<Instant>>,
}

impl Releases {
    pub fn latest(&self) -> Option<Release> {
        self.latest.lock().unwrap().clone()
    }
}

/// This program as it was started. Linux follows the file when it is renamed,
/// as an update does, so it is asked once, when the server starts.
pub(crate) fn program() -> Option<&'static Path> {
    static PROGRAM: OnceLock<Option<PathBuf>> = OnceLock::new();
    PROGRAM.get_or_init(|| std::env::current_exe().ok().map(|p| in_place(&p))).as_deref()
}

/// Where a program belongs. Older versions started the new server from where
/// the update had put the old one aside.
fn in_place(program: &Path) -> PathBuf {
    let Some(name) = program.file_name().and_then(|n| n.to_str()) else {
        return program.to_owned();
    };
    let name = name.strip_suffix(" (deleted)").unwrap_or(name);
    program.with_file_name(name.strip_suffix(".old").unwrap_or(name))
}

/// The directory of this server's binaries, if it was installed from a release:
/// it runs as `kame-core` outside of a source checkout. The desktop app, which
/// contains a server, is updated as a whole instead.
pub(crate) fn installed_dir() -> Option<PathBuf> {
    let program = program()?;
    let name = program.file_stem()?.to_str()?;
    (name == "kame-core" && crate::update::checkout(program).is_none())
        .then(|| program.parent().map(Path::to_owned))
        .flatten()
}

/// Looks up the latest release now and then, and tidies up after an update.
/// Stops when it is dropped.
pub(crate) fn spawn_check(core: AppState) -> Option<JoinSet<()>> {
    let dir = installed_dir()?;
    for name in BINARIES {
        let _ = std::fs::remove_file(old(&dir.join(binary(name))));
    }
    let mut tasks = JoinSet::new();
    tasks.spawn(async move {
        loop {
            look_up(&core).await;
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    });
    Some(tasks)
}

/// Looks up the latest release unless that was done within `RECHECK`, or
/// immediately when `force` is true (the user explicitly clicked check).
pub(crate) async fn refresh(core: &Core, force: bool) {
    let checked = *core.releases.checked.lock().unwrap();
    if installed_dir().is_some() && (force || checked.is_none_or(|at| at.elapsed() > RECHECK)) {
        // The hub asks for the status with a short timeout.
        let _ = tokio::time::timeout(RECHECK_TIMEOUT, look_up(core)).await;
    }
}

async fn look_up(core: &Core) {
    *core.releases.checked.lock().unwrap() = Some(Instant::now());
    match latest().await {
        Ok(found) => {
            let release = Release { tag: found.tag_name.clone(), sha: found.sha() };
            *core.releases.latest.lock().unwrap() = Some(release);
        }
        Err(error) => tracing::warn!(%error, "cannot look up the latest release"),
    }
}

pub(crate) fn repo() -> String {
    std::env::var("KAME_UPDATE_REPO").ok().filter(|r| !r.trim().is_empty()).unwrap_or(REPO.into())
}

pub(crate) fn client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("kame-shell/", env!("CARGO_PKG_VERSION")))
        .timeout(timeout)
        .build()
        .map_err(|e| e.to_string())
}

#[derive(serde::Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    assets: Vec<Asset>,
}

#[derive(serde::Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

impl GithubRelease {
    /// The workflow writes `commit: <sha>` into the notes.
    fn sha(&self) -> String {
        let line = self.body.lines().find_map(|l| l.trim().strip_prefix("commit:"));
        line.map(|sha| sha.trim().chars().take(7).collect()).unwrap_or_default()
    }

    fn asset(&self, name: &str) -> Result<&Asset, String> {
        self.assets
            .iter()
            .find(|a| a.name == name)
            .ok_or_else(|| format!("릴리스 {}에 {name} 파일이 없습니다.", self.tag_name))
    }
}

async fn latest() -> Result<GithubRelease, String> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", repo());
    let response = client(API_TIMEOUT)?
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("GitHub에 연결할 수 없습니다: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("GitHub가 최신 릴리스를 알려 주지 않았습니다: {}", response.status()));
    }
    response.json().await.map_err(|e| format!("릴리스 정보를 읽을 수 없습니다: {e}"))
}

/// The archive with this machine's binaries.
fn archive_name() -> String {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let extension = if cfg!(windows) { "zip" } else { "tar.gz" };
    format!("kame-server-{os}-{arch}.{extension}")
}

fn binary(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn old(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".old");
    name.into()
}

/// Downloads the latest release and puts its binaries in place of those in
/// `dir`. Takes effect when the server starts again. Returns the release.
pub(crate) async fn install(dir: &Path, work: &Path) -> Result<Release, String> {
    let release = latest().await?;
    let name = archive_name();
    let archive = release.asset(&name)?;
    let sums = release.asset(SUMS)?;
    let _ = tokio::fs::remove_dir_all(work).await;
    tokio::fs::create_dir_all(work).await.map_err(|e| e.to_string())?;

    let client = client(DOWNLOAD_TIMEOUT)?;
    let sums =
        String::from_utf8_lossy(&download(&client, &sums.browser_download_url).await?).into_owned();
    let bytes = download(&client, &archive.browser_download_url).await?;
    let expected = expected_sum(&sums, &name)
        .ok_or_else(|| format!("{SUMS}에 {name}의 체크섬이 없습니다."))?;
    let actual = format!("{:x}", Sha256::digest(&bytes));
    if actual != expected {
        return Err(format!("{name}의 체크섬이 맞지 않습니다. 받은 파일이 손상되었습니다."));
    }
    let path = work.join(&name);
    tokio::fs::write(&path, &bytes).await.map_err(|e| e.to_string())?;
    // `tar` also unpacks zip files on Windows 10 and later.
    let unpacked = tokio::process::Command::new("tar")
        .arg("-xf")
        .arg(&path)
        .arg("-C")
        .arg(work)
        .output()
        .await
        .map_err(|e| format!("tar: {e}"))?;
    if !unpacked.status.success() {
        return Err(format!(
            "압축을 풀 수 없습니다: {}",
            String::from_utf8_lossy(&unpacked.stderr)
        ));
    }
    for name in BINARIES.map(binary) {
        let new = work.join(&name);
        if new.exists() {
            replace(&new, &dir.join(&name)).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    let _ = tokio::fs::remove_dir_all(work).await;
    let sha = release.sha();
    Ok(Release { tag: release.tag_name, sha })
}

pub(crate) async fn download(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("받을 수 없습니다: {e}"))?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| format!("받다가 끊겼습니다: {e}"))?
    {
        if (bytes.len() + chunk.len()) as u64 > MAX_DOWNLOAD {
            return Err("파일이 너무 큽니다.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// The checksum of `name` in the output of `sha256sum`.
pub(crate) fn expected_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (sum, file) = line.trim().split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name).then(|| sum.to_ascii_lowercase())
    })
}

/// Puts `new` at `target`, which may be running: it is moved aside first, which
/// Windows allows for a running program, unlike overwriting it.
pub(crate) fn replace(new: &Path, target: &Path) -> std::io::Result<()> {
    // Copied next to it first, as a rename cannot cross file systems.
    let mut staged = target.as_os_str().to_owned();
    staged.push(".new");
    let staged = PathBuf::from(staged);
    std::fs::copy(new, &staged)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    let aside = old(target);
    if target.exists() {
        let _ = std::fs::remove_file(&aside);
        std::fs::rename(target, &aside)?;
    }
    if let Err(error) = std::fs::rename(&staged, target) {
        // Leaves the old one working.
        let _ = std::fs::rename(&aside, target);
        return Err(error);
    }
    Ok(())
}

/// Starts the server again with the program that is now in place of this one,
/// with the same arguments and environment.
pub(crate) fn restart() -> std::io::Result<()> {
    let program = program().ok_or_else(|| std::io::Error::other("the program is unknown"))?;
    let mut command = std::process::Command::new(program);
    command.args(std::env::args_os().skip(1)).env(RESTARTED, "1");
    #[cfg(unix)]
    {
        // The same process, so that a service manager keeps following it.
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        std::process::exit(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_are_found_by_file() {
        let sums = "ab12  kame-server-linux-x86_64.tar.gz\nCD34 *kame-server-windows-x86_64.zip\n";
        assert_eq!(expected_sum(sums, "kame-server-linux-x86_64.tar.gz").as_deref(), Some("ab12"));
        assert_eq!(expected_sum(sums, "kame-server-windows-x86_64.zip").as_deref(), Some("cd34"));
        assert_eq!(expected_sum(sums, "kame-server-macos-aarch64.tar.gz"), None);
    }

    #[test]
    fn the_commit_is_read_from_the_notes() {
        let release = |body: &str| GithubRelease {
            tag_name: "v1".into(),
            body: body.into(),
            assets: Vec::new(),
        };
        assert_eq!(release("Built.\n\ncommit: 0123456789abcdef\n").sha(), "0123456");
        assert_eq!(release("no commit").sha(), "");
    }

    #[test]
    fn programs_are_found_in_place() {
        for (path, expected) in [
            ("/bin/kame-core", "/bin/kame-core"),
            ("/bin/kame-core.old", "/bin/kame-core"),
            ("/bin/kame-core.old (deleted)", "/bin/kame-core"),
            ("/bin/kame-core (deleted)", "/bin/kame-core"),
        ] {
            assert_eq!(in_place(Path::new(path)), Path::new(expected), "{path}");
        }
    }

    #[test]
    fn binaries_are_replaced_and_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let (new, target) = (dir.path().join("new"), dir.path().join("kame-core"));
        std::fs::write(&new, "2").unwrap();
        std::fs::write(&target, "1").unwrap();
        replace(&new, &target).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "2");
        assert_eq!(std::fs::read_to_string(old(&target)).unwrap(), "1");
        // Again, with the earlier one still aside.
        std::fs::write(&new, "3").unwrap();
        replace(&new, &target).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "3");
        assert_eq!(std::fs::read_to_string(old(&target)).unwrap(), "2");
    }
}
