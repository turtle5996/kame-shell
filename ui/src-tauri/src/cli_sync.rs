//! Keeps the user's terminal `kame` CLI in sync with the desktop app's bundled
//! `kame` sidecar so desktop updates update both together.

use std::{
    collections::HashSet,
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const CLI_NAME: &str = if cfg!(windows) { "kame.exe" } else { "kame" };

/// Syncs the bundled `kame` CLI in the background when the desktop app starts.
pub fn spawn() {
    std::thread::spawn(|| {
        if let Err(error) = sync_current() {
            eprintln!("kame CLI sync failed: {error}");
        }
    });
}

fn sync_current() -> io::Result<()> {
    let Ok(exe) = std::env::current_exe() else {
        return Ok(());
    };
    let Some(exe_dir) = exe.parent() else {
        return Ok(());
    };
    let bundled = exe_dir.join(CLI_NAME);
    if !bundled.is_file() {
        return Ok(());
    }
    let home = kame_node::paths::home_dir();
    let path_env = std::env::var_os("PATH");
    sync_from(&bundled, home.as_deref(), path_env.as_deref());
    Ok(())
}

fn sync_from(bundled: &Path, home: Option<&Path>, path_env: Option<&OsStr>) {
    for target in sync_targets(bundled, home, path_env) {
        if let Err(error) = sync_one(bundled, &target) {
            eprintln!("cannot update {}: {error}", target.display());
        }
    }
}

fn sync_targets(bundled: &Path, home: Option<&Path>, path_env: Option<&OsStr>) -> Vec<PathBuf> {
    let bundled_dir = bundled.parent();
    let canonical_bundled = fs::canonicalize(bundled).ok();
    let canonical_bundled_dir = bundled_dir.and_then(|dir| fs::canonicalize(dir).ok());

    let mut dirs = Vec::new();
    if let Some(home) = home {
        dirs.push(home.join(".kame/bin"));
        dirs.push(home.join(".cargo/bin"));
        dirs.push(home.join(".local/bin"));
    }
    if let Some(path_env) = path_env {
        dirs.extend(std::env::split_paths(path_env));
    }
    #[cfg(unix)]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }

    let mut seen_dirs = HashSet::new();
    let mut targets = Vec::new();
    for dir in dirs {
        if dir.as_os_str().is_empty() || is_build_target_dir(&dir) {
            continue;
        }
        if bundled_dir.is_some_and(|own| own == dir) {
            continue;
        }
        let key = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if canonical_bundled_dir.as_ref().is_some_and(|own| own == &key) {
            continue;
        }
        if !seen_dirs.insert(key) {
            continue;
        }
        let candidate = dir.join(CLI_NAME);
        let Ok(meta) = fs::symlink_metadata(&candidate) else {
            continue;
        };
        if meta.is_dir() {
            continue;
        }
        if meta.file_type().is_symlink()
            && canonical_bundled
                .as_ref()
                .is_some_and(|src| fs::canonicalize(&candidate).ok().as_ref() == Some(src))
        {
            continue;
        }
        targets.push(candidate);
    }

    if targets.is_empty() {
        if let Some(home) = home {
            targets.push(home.join(".kame/bin").join(CLI_NAME));
        }
    }
    targets
}

fn is_build_target_dir(dir: &Path) -> bool {
    let parts: Vec<&OsStr> = dir
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s),
            _ => None,
        })
        .collect();
    parts.windows(2).any(|w| {
        w[0] == "target" && (w[1] == "debug" || w[1] == "release")
    }) || parts.windows(3).any(|w| {
        w[0] == "target" && (w[2] == "debug" || w[2] == "release")
    })
}

fn sync_one(bundled: &Path, target: &Path) -> io::Result<()> {
    let _ = fs::remove_file(old_path(target));
    if up_to_date(bundled, target)? {
        return Ok(());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let staged = staged_path(target);
    if let Err(error) = replace(bundled, &staged, target) {
        let _ = fs::remove_file(&staged);
        return Err(error);
    }
    Ok(())
}

fn replace(bundled: &Path, staged: &Path, target: &Path) -> io::Result<()> {
    fs::copy(bundled, staged)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(staged, fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(windows)]
    {
        let aside = old_path(target);
        if fs::symlink_metadata(target).is_ok() {
            let _ = fs::remove_file(&aside);
            fs::rename(target, &aside)?;
        }
        if let Err(error) = fs::rename(staged, target) {
            let _ = fs::rename(&aside, target);
            return Err(error);
        }
        let _ = fs::remove_file(&aside);
    }
    #[cfg(not(windows))]
    fs::rename(staged, target)?;
    Ok(())
}

fn up_to_date(bundled: &Path, target: &Path) -> io::Result<bool> {
    let Ok(target_meta) = fs::symlink_metadata(target) else {
        return Ok(false);
    };
    // Replace symlinks pointing elsewhere with an actual copy so terminal PATH
    // doesn't depend on app bundle translocation or moving targets.
    if target_meta.file_type().is_symlink() || !target_meta.is_file() {
        return Ok(false);
    }
    let bundled_meta = fs::metadata(bundled)?;
    if bundled_meta.len() != target_meta.len() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if target_meta.permissions().mode() & 0o111 == 0 {
            return Ok(false);
        }
    }
    files_equal(bundled, target)
}

fn files_equal(a: &Path, b: &Path) -> io::Result<bool> {
    let mut fa = File::open(a)?;
    let mut fb = File::open(b)?;
    let mut ba = [0u8; 32 * 1024];
    let mut bb = [0u8; 32 * 1024];
    loop {
        let na = fa.read(&mut ba)?;
        let nb = read_exact_or_eof(&mut fb, &mut bb[..na.max(1)])?;
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

fn read_exact_or_eof(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        let n = file.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

fn staged_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(format!(".new.{}", std::process::id()));
    name.into()
}

fn old_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(".old");
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("kame-cli-sync-test-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_executable(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn installs_into_kame_bin_when_no_cli_exists() {
        let dir = TestDir::new();
        let bundled = dir.path().join("app").join(CLI_NAME);
        let home = dir.path().join("home");
        fs::create_dir_all(&home).unwrap();
        make_executable(&bundled, b"new-cli-v2");

        sync_from(&bundled, Some(&home), Some(OsStr::new("")));

        let installed = home.join(".kame/bin").join(CLI_NAME);
        assert_eq!(fs::read(&installed).unwrap(), b"new-cli-v2");
    }

    #[test]
    fn updates_existing_cli_installs_and_skips_build_targets() {
        let dir = TestDir::new();
        let bundled = dir.path().join("app").join(CLI_NAME);
        let home = dir.path().join("home");
        make_executable(&bundled, b"new-cli-v2");

        let cargo_cli = home.join(".cargo/bin").join(CLI_NAME);
        let local_cli = home.join(".local/bin").join(CLI_NAME);
        let custom_dir = dir.path().join("custom/bin");
        let custom_cli = custom_dir.join(CLI_NAME);
        let build_dir = dir.path().join("repo/target/release");
        let build_cli = build_dir.join(CLI_NAME);

        make_executable(&cargo_cli, b"old-cli-v1");
        make_executable(&local_cli, b"new-cli-v2");
        make_executable(&custom_cli, b"old-custom");
        make_executable(&build_cli, b"dev-build");

        let path_env = std::env::join_paths([&custom_dir, &build_dir]).unwrap();
        sync_from(&bundled, Some(&home), Some(&path_env));

        assert_eq!(fs::read(&cargo_cli).unwrap(), b"new-cli-v2");
        assert_eq!(fs::read(&local_cli).unwrap(), b"new-cli-v2");
        assert_eq!(fs::read(&custom_cli).unwrap(), b"new-cli-v2");
        assert_eq!(fs::read(&build_cli).unwrap(), b"dev-build");
        assert!(!home.join(".kame/bin").join(CLI_NAME).exists());
    }

    #[cfg(unix)]
    #[test]
    fn keeps_symlink_to_bundled_and_replaces_stale_symlink() {
        use std::os::unix::fs::symlink;

        let dir = TestDir::new();
        let bundled = dir.path().join("app").join(CLI_NAME);
        let home = dir.path().join("home");
        make_executable(&bundled, b"new-cli-v2");

        let same_link = home.join(".kame/bin").join(CLI_NAME);
        fs::create_dir_all(same_link.parent().unwrap()).unwrap();
        symlink(&bundled, &same_link).unwrap();

        let other = dir.path().join("other-old");
        make_executable(&other, b"old-cli-v1");
        let stale_link = home.join(".cargo/bin").join(CLI_NAME);
        fs::create_dir_all(stale_link.parent().unwrap()).unwrap();
        symlink(&other, &stale_link).unwrap();

        sync_from(&bundled, Some(&home), None);

        assert!(fs::symlink_metadata(&same_link).unwrap().file_type().is_symlink());
        assert!(!fs::symlink_metadata(&stale_link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read(&stale_link).unwrap(), b"new-cli-v2");
    }
}
