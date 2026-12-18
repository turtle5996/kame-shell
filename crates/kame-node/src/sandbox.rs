use crate::{NodeError, Result};
use camino::{Utf8Component, Utf8Path, Utf8PathBuf};

/// A project directory. Every path it hands out is inside that directory,
/// both lexically and after following symlinks.
#[derive(Debug, Clone)]
pub struct ProjectRoot(Utf8PathBuf);

impl ProjectRoot {
    pub fn open(path: impl AsRef<Utf8Path>) -> Result<Self> {
        let path = path.as_ref();
        if !path.is_absolute() {
            return Err(NodeError::Invalid(format!("project path must be absolute: {path}")));
        }
        let root = canonicalize(path)?;
        if !root.is_dir() {
            return Err(NodeError::Invalid(format!("not a directory: {path}")));
        }
        if root.parent().is_none() {
            return Err(NodeError::Invalid("a filesystem root cannot be a project".into()));
        }
        Ok(Self(root))
    }

    pub fn path(&self) -> &Utf8Path {
        &self.0
    }

    /// Normalizes a client-supplied path to a `/`-separated relative one.
    /// Absolute paths, drive prefixes and any `..` are refused outright.
    pub fn relative(path: &str) -> Result<String> {
        let outside = || NodeError::OutsideProject(path.to_owned());
        // `\` separates on Windows only, but `..\` is never legitimate.
        let has_parent = path.split(['/', '\\']).any(|part| part == "..");
        // `:` opens alternate data streams and drive-relative paths on Windows.
        if has_parent || path.contains('\0') || (cfg!(windows) && path.contains(':')) {
            return Err(outside());
        }
        let mut parts = Vec::new();
        for component in Utf8Path::new(path).components() {
            match component {
                Utf8Component::Normal(part) => parts.push(part),
                Utf8Component::CurDir => {}
                _ => return Err(outside()),
            }
        }
        Ok(parts.join("/"))
    }

    /// The relative form of an absolute path that is inside this directory. The
    /// end of the path need not exist.
    pub fn strip(&self, absolute: &str) -> Option<String> {
        let path = Utf8Path::new(absolute);
        if !path.is_absolute() || absolute.split(['/', '\\']).any(|part| part == "..") {
            return None;
        }
        let existing = path.ancestors().find(|p| p.symlink_metadata().is_ok())?;
        let resolved = canonicalize(existing).ok()?.join(path.strip_prefix(existing).ok()?);
        Some(resolved.strip_prefix(&self.0).ok()?.to_string())
    }

    /// Resolves something that must already exist.
    pub(crate) fn existing(&self, path: &str) -> Result<Utf8PathBuf> {
        let resolved = canonicalize(&self.0.join(Self::relative(path)?))?;
        self.contain(resolved, path)
    }

    /// Resolves a file to create or replace. Parent directories may be missing.
    pub(crate) fn writable(&self, path: &str) -> Result<Utf8PathBuf> {
        let relative = Self::relative(path)?;
        if relative.is_empty() {
            return Err(NodeError::Invalid("a file path is required".into()));
        }
        let resolved = self.resolve(&self.0.join(&relative), path)?;
        self.refuse_git(&resolved)?;
        Ok(resolved)
    }

    /// Resolves a file, folder or link to create, move or delete, which is below
    /// the root. Links on the way are followed, but not one that is the entry itself.
    pub(crate) fn entry(&self, path: &str) -> Result<Utf8PathBuf> {
        let relative = Self::relative(path)?;
        let target = self.0.join(&relative);
        let (Some(parent), Some(name), false) =
            (target.parent(), target.file_name(), relative.is_empty())
        else {
            return Err(NodeError::Invalid(
                "프로젝트의 최상위 폴더는 대상으로 지정할 수 없습니다.".into(),
            ));
        };
        let parent = self.resolve(parent, path)?;
        let entry = parent.join(name);
        self.refuse_git(&entry)?;
        let existing = parent.ancestors().find(|p| p.exists());
        if existing.is_some_and(|p| !p.is_dir()) {
            return Err(NodeError::Invalid(format!("상위 경로가 폴더가 아닙니다: {path}")));
        }
        Ok(entry)
    }

    /// Follows the links in an absolute path, whose end need not exist.
    fn resolve(&self, target: &Utf8Path, path: &str) -> Result<Utf8PathBuf> {
        // Walk up to the deepest entry that exists. `symlink_metadata` also sees
        // dangling links, which `canonicalize` then rejects.
        let existing = target
            .ancestors()
            .find(|p| p.symlink_metadata().is_ok())
            .ok_or_else(|| NodeError::OutsideProject(path.to_owned()))?;
        let missing = target.strip_prefix(existing).expect("ancestor is a prefix");
        let resolved = self.contain(canonicalize(existing)?, path)?;
        Ok(if missing.as_str().is_empty() { resolved } else { resolved.join(missing) })
    }

    /// Hooks and config in .git execute code, so they are not editable files.
    fn refuse_git(&self, resolved: &Utf8Path) -> Result<()> {
        let inside = resolved.strip_prefix(&self.0).expect("contained in root");
        if inside.components().any(|c| c.as_str().eq_ignore_ascii_case(".git")) {
            return Err(NodeError::GitInternals);
        }
        Ok(())
    }

    fn contain(&self, resolved: Utf8PathBuf, requested: &str) -> Result<Utf8PathBuf> {
        // Component-wise, so `/work/app-secrets` is not inside `/work/app`.
        if resolved.starts_with(&self.0) {
            Ok(resolved)
        } else {
            Err(NodeError::OutsideProject(requested.to_owned()))
        }
    }
}

fn canonicalize(path: &Utf8Path) -> Result<Utf8PathBuf> {
    // `dunce` avoids `\\?\` paths on Windows, which git does not accept.
    let resolved = dunce::canonicalize(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => NodeError::NotFound(path.to_string()),
        _ => NodeError::Io(e),
    })?;
    Utf8PathBuf::from_path_buf(resolved)
        .map_err(|p| NodeError::Invalid(format!("path is not UTF-8: {}", p.display())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn setup() -> (tempfile::TempDir, ProjectRoot) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("app/src")).unwrap();
        fs::create_dir_all(dir.path().join("app/.git/hooks")).unwrap();
        fs::create_dir_all(dir.path().join("app-secrets")).unwrap();
        fs::write(dir.path().join("app/src/main.rs"), "fn main() {}").unwrap();
        fs::write(dir.path().join("app-secrets/key"), "secret").unwrap();
        let root =
            ProjectRoot::open(Utf8Path::from_path(&dir.path().join("app")).unwrap()).unwrap();
        (dir, root)
    }

    #[test]
    fn rejects_traversal_and_absolute_paths() {
        let (_dir, root) = setup();
        for path in [
            "..",
            "../app-secrets/key",
            "src/../../app-secrets/key",
            "src/../src/main.rs",
            "..\\app-secrets\\key",
            "/etc/passwd",
            "//etc/passwd",
            "src/\0",
        ] {
            assert!(matches!(root.existing(path), Err(NodeError::OutsideProject(_))), "{path:?}");
            assert!(matches!(root.writable(path), Err(NodeError::OutsideProject(_))), "{path:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn rejects_windows_prefixes() {
        for path in ["C:\\Windows", "C:secret", "\\\\server\\share", "a.txt:stream"] {
            assert!(ProjectRoot::relative(path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn accepts_paths_inside() {
        let (_dir, root) = setup();
        assert_eq!(root.existing("").unwrap(), root.path());
        assert!(root.existing("./src/main.rs").unwrap().ends_with("src/main.rs"));
        assert!(root.writable("new/deep/file.txt").unwrap().starts_with(root.path()));
        // Not traversal, just an odd name.
        assert_eq!(ProjectRoot::relative("a..b/c").unwrap(), "a..b/c");
    }

    #[test]
    fn strips_absolute_paths_inside() {
        let (dir, root) = setup();
        let strip = |path: &str| root.strip(dir.path().join(path).to_str().unwrap());
        assert_eq!(strip("app").as_deref(), Some(""));
        assert_eq!(strip("app/src/main.rs").as_deref(), Some("src/main.rs"));
        assert_eq!(strip("app/new/file").as_deref(), Some("new/file"));
        for path in ["app-secrets/key", "app/../app-secrets/key", "app/src/../../x", "nope"] {
            assert_eq!(strip(path), None, "{path}");
        }
        assert_eq!(root.strip("src/main.rs"), None);
    }

    #[test]
    fn git_internals_are_read_only() {
        let (_dir, root) = setup();
        for path in [".git/hooks/pre-commit", ".GIT/config", "sub/.git/config"] {
            assert!(matches!(root.writable(path), Err(NodeError::GitInternals)), "{path}");
        }
        assert!(root.writable(".gitignore").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_escape() {
        use std::os::unix::fs::symlink;
        let (dir, root) = setup();
        symlink(dir.path().join("app-secrets"), root.path().join("link")).unwrap();
        symlink(dir.path().join("not-yet"), root.path().join("dangling")).unwrap();
        symlink(root.path().join("src"), root.path().join("inner")).unwrap();
        symlink(root.path().join(".git"), root.path().join("sneaky")).unwrap();

        assert!(matches!(root.existing("link/key"), Err(NodeError::OutsideProject(_))));
        assert!(matches!(root.writable("link/new"), Err(NodeError::OutsideProject(_))));
        assert!(root.writable("dangling").is_err());
        assert!(matches!(root.writable("sneaky/config"), Err(NodeError::GitInternals)));
        assert!(root.existing("inner/main.rs").is_ok());
    }

    #[test]
    fn root_must_be_an_absolute_directory() {
        let (_dir, root) = setup();
        assert!(ProjectRoot::open("relative").is_err());
        assert!(ProjectRoot::open(root.path().join("src/main.rs")).is_err());
        assert!(ProjectRoot::open(root.path().join("missing")).is_err());
    }
}
