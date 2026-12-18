//! Changes to the files and folders of a project. Unlike reading and writing,
//! these act on a symlink itself and never on what it leads to.

use crate::{NodeError, ProjectRoot, Result};
use camino::{Utf8Path, Utf8PathBuf};
use std::{fs, io, path::Path};

impl ProjectRoot {
    /// Creates a folder with its parents; one that exists is fine. Like the
    /// others, returns the normalized relative path.
    pub async fn mkdir(&self, path: &str) -> Result<String> {
        self.blocking(path, |root, path| root.mkdir_sync(path)).await
    }

    /// Renames or moves a file or folder. Never replaces anything.
    pub async fn rename(&self, from: &str, to: &str) -> Result<String> {
        let to = to.to_owned();
        self.blocking(from, move |root, from| root.rename_sync(from, &to)).await
    }

    /// Copies a file or folder to a new name next to it. Symlinks, special files
    /// and `.git` in a folder are left out.
    pub async fn duplicate(&self, path: &str) -> Result<String> {
        self.blocking(path, |root, path| root.duplicate_sync(path)).await
    }

    /// Deletes a file, or a folder with everything in it.
    pub async fn delete(&self, path: &str) -> Result<()> {
        self.blocking(path, |root, path| root.delete_sync(path)).await
    }

    fn mkdir_sync(&self, path: &str) -> Result<String> {
        let target = self.entry(path)?;
        if target.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
            return Err(already_exists(path));
        }
        fs::create_dir_all(target).map_err(explain)?;
        Self::relative(path)
    }

    fn rename_sync(&self, from: &str, to: &str) -> Result<String> {
        let (source, metadata) = self.existing_entry(from)?;
        let target = self.entry(to)?;
        if let Ok(found) = target.symlink_metadata() {
            // Where case does not matter, `a` is also found as `A`, which is still
            // a name it can be given.
            let is_itself = source != target
                && !metadata.is_symlink()
                && !found.is_symlink()
                && target.canonicalize_utf8().is_ok_and(|t| t == source.as_path());
            if !is_itself {
                return Err(already_exists(to));
            }
        }
        if target != source && target.starts_with(&source) {
            return Err(NodeError::Invalid(format!("폴더를 자기 안으로 옮길 수 없습니다: {from}")));
        }
        fs::create_dir_all(parent(&target)).map_err(explain)?;
        fs::rename(source, target).map_err(explain)?;
        Self::relative(to)
    }

    fn duplicate_sync(&self, path: &str) -> Result<String> {
        let (source, metadata) = self.existing_entry(path)?;
        if !metadata.is_file() && !metadata.is_dir() {
            return Err(NodeError::Invalid(format!(
                "심볼릭 링크나 특수 파일은 복제할 수 없습니다: {path}"
            )));
        }
        let name = source.file_name().expect("an entry has a name");
        let (stem, extension) = match source.extension() {
            Some(extension) if metadata.is_file() => {
                (source.file_stem().unwrap_or(name), format!(".{extension}"))
            }
            _ => (name, String::new()),
        };
        for number in 1.. {
            let number = if number == 1 { String::new() } else { format!(" {number}") };
            let name = format!("{stem} copy{number}{extension}");
            let target = source.with_file_name(&name);
            // Creating it is what makes sure that the name is free.
            let created = if metadata.is_dir() {
                fs::create_dir(&target)
            } else {
                fs::File::create_new(&target).map(drop)
            };
            match created {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                created => created.map_err(explain)?,
            }
            let copied = if metadata.is_dir() {
                copy_into(source.as_std_path(), target.as_std_path())
            } else {
                fs::copy(&source, &target).map(drop)
            };
            copied.map_err(explain).inspect_err(|_| {
                // Half a copy is of no use.
                let _ = remove(&target, metadata.is_dir());
            })?;
            let relative = Self::relative(path)?;
            return Ok(Utf8Path::new(&relative).with_file_name(name).into_string());
        }
        unreachable!("there are enough numbers")
    }

    fn delete_sync(&self, path: &str) -> Result<()> {
        let (target, metadata) = self.existing_entry(path)?;
        Ok(remove(&target, metadata.is_dir())?)
    }

    /// An entry that exists, under the name it has on disk.
    fn existing_entry(&self, path: &str) -> Result<(Utf8PathBuf, fs::Metadata)> {
        let entry = self.entry(path)?;
        let metadata = entry.symlink_metadata().map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => NodeError::NotFound(path.to_owned()),
            _ => NodeError::Io(e),
        })?;
        let entry = if metadata.is_symlink() { entry } else { self.existing(path)? };
        Ok((entry, metadata))
    }
}

fn parent(entry: &Utf8Path) -> &Utf8Path {
    entry.parent().expect("an entry of a project has a parent")
}

fn already_exists(path: &str) -> NodeError {
    NodeError::Conflict(format!("같은 이름의 파일이나 폴더가 이미 있습니다: {path}"))
}

fn explain(error: io::Error) -> NodeError {
    match error.kind() {
        io::ErrorKind::InvalidFilename => {
            NodeError::Invalid("이름이 너무 길거나 사용할 수 없는 문자가 있습니다.".into())
        }
        _ => NodeError::Io(error),
    }
}

fn remove(path: &Utf8Path, is_dir: bool) -> io::Result<()> {
    if is_dir {
        return fs::remove_dir_all(path);
    }
    match fs::remove_file(path) {
        // Windows treats a link to a folder as a folder; this only removes the link.
        Err(_) if cfg!(windows) && path.is_symlink() => fs::remove_dir(path),
        removed => removed,
    }
}

/// Copies what is in a folder. Without following links, this cannot go in circles.
fn copy_into(from: &Path, to: &Path) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        // A copied `.git` file would make two folders share one worktree.
        if entry.file_name().eq_ignore_ascii_case(".git") {
            continue;
        }
        let (kind, target) = (entry.file_type()?, to.join(entry.file_name()));
        if kind.is_dir() {
            fs::create_dir(&target)?;
            copy_into(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    // Last, as a read-only folder could not be filled.
    fs::set_permissions(to, fs::metadata(from)?.permissions())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, ProjectRoot) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("app/.git/hooks")).unwrap();
        fs::create_dir_all(dir.path().join("app/src/deep")).unwrap();
        fs::write(dir.path().join("app/src/deep/a.txt"), "a").unwrap();
        fs::write(dir.path().join("app/foo.txt"), "foo").unwrap();
        fs::write(dir.path().join("secret"), "s").unwrap();
        let root =
            ProjectRoot::open(Utf8Path::from_path(&dir.path().join("app")).unwrap()).unwrap();
        (dir, root)
    }

    #[tokio::test]
    async fn makes_folders() {
        let (_dir, root) = project();
        assert_eq!(root.mkdir("./new//deep/").await.unwrap(), "new/deep");
        assert!(root.path().join("new/deep").is_dir());
        assert_eq!(root.mkdir("new").await.unwrap(), "new");
        assert!(matches!(root.mkdir("foo.txt").await, Err(NodeError::Conflict(_))));
        assert!(matches!(root.mkdir("foo.txt/x").await, Err(NodeError::Invalid(_))));
        assert!(matches!(root.mkdir(&"x".repeat(300)).await, Err(NodeError::Invalid(_))));
    }

    #[tokio::test]
    async fn renames_without_replacing() {
        let (_dir, root) = project();
        assert_eq!(root.rename("foo.txt", "new/bar.txt").await.unwrap(), "new/bar.txt");
        assert_eq!(fs::read_to_string(root.path().join("new/bar.txt")).unwrap(), "foo");
        assert!(matches!(root.rename("foo.txt", "x").await, Err(NodeError::NotFound(_))));
        for to in ["src", "new/bar.txt"] {
            let taken = root.rename("new/bar.txt", to).await;
            assert!(matches!(taken, Err(NodeError::Conflict(_))), "{to}");
        }
        assert!(matches!(root.rename("src", "src/x/y").await, Err(NodeError::Invalid(_))));
        assert!(!root.path().join("src/x").exists());

        // Only the case changes, which some filesystems ignore.
        assert_eq!(root.rename("src", "Src").await.unwrap(), "Src");
        let tree = root.tree("").await.unwrap();
        let names: Vec<_> = tree.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["new", "Src"]);
    }

    #[tokio::test]
    async fn duplicates_under_free_names() {
        let (_dir, root) = project();
        assert_eq!(root.duplicate("foo.txt").await.unwrap(), "foo copy.txt");
        assert_eq!(root.duplicate("foo.txt").await.unwrap(), "foo copy 2.txt");
        assert_eq!(root.duplicate("foo.txt").await.unwrap(), "foo copy 3.txt");
        assert_eq!(fs::read_to_string(root.path().join("foo copy 3.txt")).unwrap(), "foo");
        root.write("src/.env", "x".into()).await.unwrap();
        assert_eq!(root.duplicate("src/.env").await.unwrap(), "src/.env copy");

        fs::write(root.path().join("src/.git"), "gitdir: elsewhere").unwrap();
        assert_eq!(root.duplicate("src").await.unwrap(), "src copy");
        assert_eq!(root.duplicate("src").await.unwrap(), "src copy 2");
        let copy = root.path().join("src copy 2");
        assert_eq!(fs::read_to_string(copy.join("deep/a.txt")).unwrap(), "a");
        assert!(!copy.join(".git").exists());
        // A dot in the name of a folder does not begin an extension.
        root.mkdir("v1.0").await.unwrap();
        assert_eq!(root.duplicate("v1.0").await.unwrap(), "v1.0 copy");
        assert!(matches!(root.duplicate("nope").await, Err(NodeError::NotFound(_))));
    }

    #[tokio::test]
    async fn deletes_files_and_folders() {
        let (_dir, root) = project();
        root.delete("foo.txt").await.unwrap();
        root.delete("src").await.unwrap();
        assert!(root.tree("").await.unwrap().entries.is_empty());
        assert!(matches!(root.delete("foo.txt").await, Err(NodeError::NotFound(_))));
    }

    /// The outcome of every operation on a path, as either argument.
    async fn all(root: &ProjectRoot, path: &str) -> [Option<NodeError>; 5] {
        [
            root.mkdir(path).await.err(),
            root.rename(path, "moved").await.err(),
            root.rename("foo.txt", path).await.err(),
            root.duplicate(path).await.err(),
            root.delete(path).await.err(),
        ]
    }

    #[tokio::test]
    async fn the_root_git_and_the_outside_are_off_limits() {
        let (dir, root) = project();
        for path in ["", ".", "./", "./."] {
            for error in all(&root, path).await {
                assert!(matches!(error, Some(NodeError::Invalid(_))), "{path:?}: {error:?}");
            }
        }
        for path in ["..", "../secret", "src/../../secret", "src/..", "/etc", "..\\secret"] {
            for error in all(&root, path).await {
                assert!(matches!(error, Some(NodeError::OutsideProject(_))), "{path}: {error:?}");
            }
        }
        for path in [".git", "./.git/", ".GIT", ".git/hooks", "src/.git"] {
            for error in all(&root, path).await {
                assert!(matches!(error, Some(NodeError::GitInternals)), "{path}: {error:?}");
            }
        }
        assert!(root.path().join(".git/hooks").is_dir());
        assert!(root.path().join("foo.txt").is_file());
        assert!(dir.path().join("secret").is_file());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn links_are_not_followed() {
        use std::os::unix::fs::symlink;
        let (dir, root) = project();
        let at = |path: &str| root.path().join(path);
        fs::create_dir(dir.path().join("outside")).unwrap();
        fs::write(dir.path().join("outside/key"), "k").unwrap();
        symlink(dir.path().join("outside"), at("src/out")).unwrap();
        symlink(at("src"), at("src/loop")).unwrap();
        symlink(at(".git"), at("sneaky")).unwrap();

        for error in all(&root, "src/out/key").await {
            assert!(matches!(error, Some(NodeError::OutsideProject(_))), "{error:?}");
        }
        for error in all(&root, "sneaky/hooks").await {
            assert!(matches!(error, Some(NodeError::GitInternals)), "{error:?}");
        }
        assert!(matches!(root.duplicate("src/loop").await, Err(NodeError::Invalid(_))));
        assert_eq!(root.duplicate("src").await.unwrap(), "src copy");
        assert!(at("src copy/deep/a.txt").is_file());
        for link in ["src copy/out", "src copy/loop"] {
            assert!(at(link).symlink_metadata().is_err(), "{link}");
        }

        // The link goes, and what it leads to stays.
        root.rename("src/out", "out").await.unwrap();
        root.delete("out").await.unwrap();
        root.delete("src/loop").await.unwrap();
        root.delete("sneaky").await.unwrap();
        assert!(dir.path().join("outside/key").is_file());
        assert!(at("src/deep/a.txt").is_file() && at(".git/hooks").is_dir());
        assert!(at("out").symlink_metadata().is_err());
    }
}
