use crate::{NodeError, ProjectRoot, Result};
use kame_protocol::{FileContent, FileEntry, FileTree};
use std::{fs, io::Read};

/// Upper bound for files opened in the viewer.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

impl ProjectRoot {
    /// Lists one directory level; clients expand deeper levels on demand.
    pub async fn tree(&self, path: &str) -> Result<FileTree> {
        self.blocking(path, |root, path| root.tree_sync(path)).await
    }

    pub async fn read(&self, path: &str) -> Result<FileContent> {
        self.blocking(path, |root, path| root.read_sync(path)).await
    }

    pub async fn write(&self, path: &str, content: String) -> Result<FileContent> {
        self.blocking(path, move |root, path| root.write_sync(path, content)).await
    }

    pub(crate) async fn blocking<T: Send + 'static>(
        &self,
        path: &str,
        work: impl FnOnce(&ProjectRoot, &str) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (root, path) = (self.clone(), path.to_owned());
        tokio::task::spawn_blocking(move || work(&root, &path))
            .await
            .map_err(|e| NodeError::Io(std::io::Error::other(e)))?
    }

    fn tree_sync(&self, path: &str) -> Result<FileTree> {
        let dir = self.existing(path)?;
        if !dir.is_dir() {
            return Err(NodeError::Invalid(format!("not a directory: {path}")));
        }
        let base = Self::relative(path)?;
        let mut entries = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            // Non-UTF-8 names cannot be addressed through the API.
            let Ok(name) = entry.file_name().into_string() else { continue };
            if name == ".git" {
                continue;
            }
            let path = if base.is_empty() { name.clone() } else { format!("{base}/{name}") };
            let metadata = if entry.file_type()?.is_symlink() {
                // Links that are broken or lead outside could not be opened anyway.
                self.existing(&path).ok().and_then(|target| target.metadata().ok())
            } else {
                entry.metadata().ok()
            };
            let Some(metadata) = metadata else { continue };
            let is_dir = metadata.is_dir();
            let size = if is_dir { 0 } else { metadata.len() };
            entries.push(FileEntry { name, path, is_dir, size });
        }
        entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
        Ok(FileTree { path: base, entries })
    }

    fn read_sync(&self, path: &str) -> Result<FileContent> {
        let bytes = self.read_bytes_sync(path, MAX_FILE_BYTES)?;
        let size = bytes.len() as u64;
        if bytes.contains(&0) {
            return Err(NodeError::NotText);
        }
        let content = String::from_utf8(bytes).map_err(|_| NodeError::NotText)?;
        Ok(FileContent { path: Self::relative(path)?, content, size })
    }

    /// Reads a file of any kind that is at most `limit` bytes long.
    pub async fn read_bytes(&self, path: &str, limit: u64) -> Result<Vec<u8>> {
        self.blocking(path, move |root, path| root.read_bytes_sync(path, limit)).await
    }

    fn read_bytes_sync(&self, path: &str, limit: u64) -> Result<Vec<u8>> {
        let file = self.existing(path)?;
        let metadata = file.metadata()?;
        // Also keeps FIFOs and devices from blocking the read.
        if !metadata.is_file() {
            return Err(NodeError::Invalid(format!("not a regular file: {path}")));
        }
        let size = metadata.len();
        if size > limit {
            return Err(NodeError::TooLarge { size, limit });
        }
        let mut bytes = Vec::with_capacity(size as usize);
        // The file may have grown since the check above.
        fs::File::open(&file)?.take(limit + 1).read_to_end(&mut bytes)?;
        let size = bytes.len() as u64;
        if size > limit {
            return Err(NodeError::TooLarge { size, limit });
        }
        Ok(bytes)
    }

    fn write_sync(&self, path: &str, content: String) -> Result<FileContent> {
        let size = content.len() as u64;
        if size > MAX_FILE_BYTES {
            return Err(NodeError::TooLarge { size, limit: MAX_FILE_BYTES });
        }
        self.write_bytes_sync(path, content.as_bytes())?;
        Ok(FileContent { path: Self::relative(path)?, content, size })
    }

    /// Creates or replaces a file. Returns its absolute path.
    pub async fn write_bytes(
        &self,
        path: &str,
        content: impl AsRef<[u8]> + Send + 'static,
    ) -> Result<String> {
        self.blocking(path, move |root, path| root.write_bytes_sync(path, content.as_ref())).await
    }

    fn write_bytes_sync(&self, path: &str, content: &[u8]) -> Result<String> {
        let target = self.writable(path)?;
        let parent = target.parent().expect("a file inside the root has a parent");
        fs::create_dir_all(parent)?;
        let existing = target.metadata().ok();
        if existing.as_ref().is_some_and(|m| !m.is_file()) {
            return Err(NodeError::Invalid(format!("not a regular file: {path}")));
        }
        // Replace atomically so a crash never leaves a half-written source file.
        let temp = parent.join(format!(".kame-{}.tmp", uuid::Uuid::new_v4().simple()));
        let replace = || -> std::io::Result<()> {
            fs::write(&temp, content)?;
            if let Some(metadata) = existing {
                fs::set_permissions(&temp, metadata.permissions())?;
            }
            fs::rename(&temp, &target)
        };
        replace().inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })?;
        Ok(target.into_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use camino::Utf8Path;

    fn project() -> (tempfile::TempDir, ProjectRoot) {
        let dir = tempfile::tempdir().unwrap();
        let root = ProjectRoot::open(Utf8Path::from_path(dir.path()).unwrap()).unwrap();
        (dir, root)
    }

    #[tokio::test]
    async fn write_read_and_list() {
        let (_dir, root) = project();
        root.write("docs/a.md", "one".into()).await.unwrap();
        root.write("docs/a.md", "두번째".into()).await.unwrap();
        root.write("Z.txt", "z".into()).await.unwrap();
        assert_eq!(root.read("docs/a.md").await.unwrap().content, "두번째");

        let top = root.tree("").await.unwrap();
        let names: Vec<_> = top.entries.iter().map(|e| (e.path.as_str(), e.is_dir)).collect();
        assert_eq!(names, [("docs", true), ("Z.txt", false)]);
        // No temp files are left behind, and children carry full relative paths.
        let docs = root.tree("docs").await.unwrap();
        assert_eq!(docs.entries.len(), 1);
        assert_eq!(docs.entries[0].path, "docs/a.md");
    }

    #[tokio::test]
    async fn refuses_binary_large_and_outside_files() {
        let (dir, root) = project();
        fs::write(dir.path().join("bin"), [1, 0, 2]).unwrap();
        fs::write(dir.path().join("big"), vec![b'a'; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert!(matches!(root.read("bin").await, Err(NodeError::NotText)));
        assert!(matches!(root.read("big").await, Err(NodeError::TooLarge { .. })));
        assert!(matches!(root.read("nope").await, Err(NodeError::NotFound(_))));
        let escape = root.write("../evil", "x".into()).await;
        assert!(matches!(escape, Err(NodeError::OutsideProject(_))));
    }
}
