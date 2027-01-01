//! Programs that this server needs and brings along: `yt-dlp` and `ffmpeg`, for
//! music and for converting audio. They are kept in `<data_dir>/tools`, so that
//! servers get them however they were installed, also by updating themselves.

use crate::release;
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::{
    env::consts::{ARCH, EXE_SUFFIX, OS},
    io::Read,
    path::Path,
    sync::Mutex,
    time::Duration,
};

/// YouTube changes often, so `yt-dlp` follows its latest release.
const YT_DLP: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const YT_DLP_SUMS: &str = "SHA2-256SUMS";
/// Never changes, so the checksums are below.
const FFMPEG: &str = "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1";

const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY_INTERVAL: Duration = Duration::from_secs(10 * 60);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Why the last attempt failed, if it did.
static FAILURE: Mutex<Option<String>> = Mutex::new(None);

/// Installs what is missing in the background, and keeps it up to date. Only the
/// first call has an effect.
pub(crate) fn start(data_dir: &Path) {
    let dir = data_dir.join("tools");
    if !kame_voice::set_tools_dir(&dir) {
        return;
    }
    tokio::spawn(async move {
        loop {
            // One does not wait for the other, nor fail with it.
            let (yt_dlp, ffmpeg) = tokio::join!(install_yt_dlp(&dir), install_ffmpeg(&dir));
            let failure = yt_dlp.and(ffmpeg).err();
            if let Some(error) = &failure {
                tracing::warn!(%error, "cannot install the audio programs");
            }
            let wait = if failure.is_some() { RETRY_INTERVAL } else { CHECK_INTERVAL };
            *FAILURE.lock().unwrap() = failure;
            tokio::time::sleep(wait).await;
        }
    });
}

/// What to tell the user when a program is not there.
pub(crate) fn missing(name: &str) -> String {
    match &*FAILURE.lock().unwrap() {
        Some(error) => format!("이 기기에 {name}을(를) 설치하지 못했습니다: {error}"),
        None => format!("이 기기에 {name}을(를) 설치하는 중입니다. 잠시 후 다시 시도하세요."),
    }
}

fn yt_dlp_asset(os: &str, arch: &str, musl: bool) -> Option<&'static str> {
    Some(match (os, arch) {
        ("linux", "x86_64") if musl => "yt-dlp_musllinux",
        ("linux", "aarch64") if musl => "yt-dlp_musllinux_aarch64",
        ("linux", "x86_64") => "yt-dlp_linux",
        ("linux", "aarch64") => "yt-dlp_linux_aarch64",
        ("macos", _) => "yt-dlp_macos",
        ("windows", "x86_64") => "yt-dlp.exe",
        _ => return None,
    })
}

/// The file and its checksum.
fn ffmpeg_asset(os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    Some(match (os, arch) {
        ("linux", "x86_64") => (
            "ffmpeg-linux-x64.gz",
            "bfe8a8fc511530457b528c48d77b5737527b504a3797a9bc4866aeca69c2dffa",
        ),
        ("linux", "aarch64") => (
            "ffmpeg-linux-arm64.gz",
            "754a678672298bc68156adff58aa7385a592c2b30b1d0ae8750c45c915c4bac0",
        ),
        ("macos", "x86_64") => (
            "ffmpeg-darwin-x64.gz",
            "929b375c1182d956c51f7ac25e0b2b0411fb01f6f407aa15c9758efeb4242106",
        ),
        ("macos", "aarch64") => (
            "ffmpeg-darwin-arm64.gz",
            "8923876afa8db5585022d7860ec7e589af192f441c56793971276d450ed3bbfa",
        ),
        ("windows", "x86_64") => (
            "ffmpeg-win32-x64.gz",
            "8883a3dffbd0a16cf4ef95206ea05283f78908dbfb118f73c83f4951dcc06d77",
        ),
        _ => return None,
    })
}

async fn install_yt_dlp(dir: &Path) -> Result<(), String> {
    // The program for most Linux systems does not run on Alpine.
    let musl = Path::new("/etc/alpine-release").exists();
    let asset = yt_dlp_asset(OS, ARCH, musl)
        .ok_or_else(|| format!("yt-dlp: {OS} {ARCH}은(는) 지원되지 않습니다."))?;
    let client = release::client(DOWNLOAD_TIMEOUT)?;
    let sums = release::download(&client, &format!("{YT_DLP}/{YT_DLP_SUMS}")).await?;
    let expected = release::expected_sum(&String::from_utf8_lossy(&sums), asset)
        .ok_or_else(|| format!("{YT_DLP_SUMS}에 {asset}의 체크섬이 없습니다."))?;
    let target = dir.join(format!("yt-dlp{EXE_SUFFIX}"));
    if tokio::fs::read(&target).await.is_ok_and(|installed| sum(&installed) == expected) {
        return Ok(());
    }
    let bytes = release::download(&client, &format!("{YT_DLP}/{asset}")).await?;
    check(asset, &bytes, &expected)?;
    put(&target, bytes).await?;
    tracing::info!(path = %target.display(), "installed yt-dlp");
    Ok(())
}

/// Only where there is none, as that of the system is as good.
async fn install_ffmpeg(dir: &Path) -> Result<(), String> {
    if kame_voice::find_program("ffmpeg").is_some() {
        return Ok(());
    }
    download_ffmpeg(dir).await
}

async fn download_ffmpeg(dir: &Path) -> Result<(), String> {
    let (asset, expected) = ffmpeg_asset(OS, ARCH)
        .ok_or_else(|| format!("ffmpeg: {OS} {ARCH}은(는) 지원되지 않습니다."))?;
    let client = release::client(DOWNLOAD_TIMEOUT)?;
    let packed = release::download(&client, &format!("{FFMPEG}/{asset}")).await?;
    check(asset, &packed, expected)?;
    let mut bytes = Vec::new();
    GzDecoder::new(&packed[..]).read_to_end(&mut bytes).map_err(|e| format!("{asset}: {e}"))?;
    let target = dir.join(format!("ffmpeg{EXE_SUFFIX}"));
    put(&target, bytes).await?;
    tracing::info!(path = %target.display(), "installed ffmpeg");
    Ok(())
}

fn sum(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn check(name: &str, bytes: &[u8], expected: &str) -> Result<(), String> {
    if sum(bytes) == expected {
        return Ok(());
    }
    Err(format!("{name}의 체크섬이 맞지 않습니다. 받은 파일이 손상되었습니다."))
}

/// Puts a program in place, where the earlier one may be running.
async fn put(target: &Path, bytes: Vec<u8>) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", target.display());
    let downloaded = target.with_extension("download");
    tokio::fs::create_dir_all(target.parent().unwrap_or(target)).await.map_err(failed)?;
    tokio::fs::write(&downloaded, bytes).await.map_err(failed)?;
    let replaced = release::replace(&downloaded, target).map_err(failed);
    let _ = tokio::fs::remove_file(&downloaded).await;
    replaced
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_released_server_has_its_programs() {
        for (os, arch) in [
            ("linux", "x86_64"),
            ("linux", "aarch64"),
            ("macos", "x86_64"),
            ("macos", "aarch64"),
            ("windows", "x86_64"),
        ] {
            assert!(yt_dlp_asset(os, arch, false).is_some(), "{os} {arch}");
            assert_eq!(ffmpeg_asset(os, arch).unwrap().1.len(), 64, "{os} {arch}");
        }
        assert_eq!(yt_dlp_asset("linux", "x86_64", true), Some("yt-dlp_musllinux"));
        assert_eq!(yt_dlp_asset("freebsd", "x86_64", false), None);
    }

    #[tokio::test]
    async fn programs_are_checked_and_put_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("tools").join("yt-dlp");
        for content in ["1", "2"] {
            put(&target, content.into()).await.unwrap();
            assert_eq!(std::fs::read_to_string(&target).unwrap(), content);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
        }
        assert!(!target.with_extension("download").exists());
        assert!(check("x", b"2", &sum(b"2")).is_ok() && check("x", b"2", &sum(b"1")).is_err());
    }

    /// Downloads the real programs and plays a song with them:
    /// `cargo test -p kame-core --lib tools -- --ignored`
    #[tokio::test]
    #[ignore = "needs the internet"]
    async fn a_song_is_played_with_the_installed_programs() {
        let dir = tempfile::tempdir().unwrap();
        assert!(kame_voice::set_tools_dir(dir.path()));
        install_yt_dlp(dir.path()).await.unwrap();
        download_ffmpeg(dir.path()).await.unwrap();
        let ffmpeg = kame_voice::find_program("ffmpeg").unwrap();
        assert!(ffmpeg.starts_with(dir.path()), "{}", ffmpeg.display());
        let (song, bytes) = crate::voice_live::music::play_for_test("아이유 밤편지").await;
        // 48 kHz, 16 bits, stereo.
        let seconds = bytes as u64 / (48_000 * 2 * 2);
        println!("{}: {seconds} s", song.title);
        assert!(seconds.abs_diff(song.duration_secs.unwrap()) <= 3, "{seconds} s");
    }
}
