use crate::{slugify, NodeError, ProjectRoot, Result};
use camino::{Utf8Path, Utf8PathBuf};
use kame_protocol::{GitDiff, MergeWorktreeResult};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{io::AsyncReadExt, process::Command};

pub const MAX_DIFF_BYTES: u64 = 1024 * 1024;
/// Where a project keeps its worktrees.
const WORKTREES: &str = ".kame-worktrees";
/// The length of a directory name under it.
const MAX_SLUG: usize = 60;
/// How many files with conflicts are named.
const MAX_LISTED: usize = 10;
/// The refs that keep checkpoints.
const CHECKPOINTS: &str = "refs/kame-checkpoints";

/// The tracked files of a repository at some point in time.
#[derive(Debug, Clone, PartialEq)]
pub struct GitCheckpoint {
    /// The commit with the files, which is `head_sha` if nothing was changed.
    pub git_ref: String,
    pub head_sha: String,
    /// How many files differed from `HEAD`, including untracked ones.
    pub changed_files: usize,
}

/// Accepts names that git allows and that cannot be taken for an option, a range
/// or any other revision syntax. Surrounding whitespace is removed.
pub fn validate_branch_name(name: &str) -> Result<String> {
    let name = name.trim();
    let invalid =
        |why: &str| Err(NodeError::Invalid(format!("브랜치 이름이 올바르지 않습니다: {why}")));
    if name.is_empty() {
        return invalid("이름이 비어 있습니다.");
    }
    if name.starts_with('-') {
        return invalid("`-`로 시작할 수 없습니다.");
    }
    let forbidden = |c: char| c.is_whitespace() || c.is_control() || r"~^:?*[\".contains(c);
    if let Some(c) = name.chars().find(|c| forbidden(*c)) {
        return invalid(&format!("{c:?} 문자는 사용할 수 없습니다."));
    }
    if name.contains("..") || name.contains("@{") || name.ends_with('.') {
        return invalid("`..`, `@{` 또는 마지막 `.`은 사용할 수 없습니다.");
    }
    let bad_part = |part: &str| part.is_empty() || part.starts_with('.') || part.ends_with(".lock");
    if name.split('/').any(bad_part) {
        return invalid(
            "`/` 사이의 이름은 비어 있거나 `.`으로 시작하거나 `.lock`으로 끝날 수 없습니다.",
        );
    }
    if name == "@" || name == "HEAD" || name.starts_with("refs/") {
        return invalid("git이 예약한 이름입니다.");
    }
    Ok(name.to_owned())
}

/// Checks out a branch in a directory of its own under [`WORKTREES`], and creates
/// the branch at `base_branch`, or else `HEAD`, unless it exists.
pub async fn create_worktree(
    repo_root: &Path,
    branch: &str,
    base_branch: Option<&str>,
) -> Result<PathBuf> {
    let root = open_repository(repo_root)?;
    let branch = validate_branch_name(branch)?;
    let base = base_branch.map(validate_branch_name).transpose()?;
    root.ignore_worktrees().await?;
    // The user may have deleted the directory of an earlier one.
    root.run_git(&["worktree", "prune"]).await?;

    let dir = root.path().join(WORKTREES);
    tokio::fs::create_dir_all(&dir).await?;
    // Fails if it is a link that leads out of the project.
    root.existing(WORKTREES)?;
    let path = unused_path(&dir, &branch);
    if root.has_branch(&branch).await? {
        if let Some(path) = root.checkout_of(&branch).await? {
            return Err(NodeError::Conflict(format!(
                "`{branch}` 브랜치는 이미 다른 곳에서 사용 중입니다: {path}"
            )));
        }
        root.run_git(&["worktree", "add", "--quiet", path.as_str(), &branch]).await?;
    } else {
        let start = base.as_deref().unwrap_or("HEAD");
        if !root
            .succeeds(&["rev-parse", "--verify", "--quiet", &format!("{start}^{{commit}}")])
            .await?
        {
            return Err(NodeError::Invalid(match base {
                Some(base) => format!("기준 브랜치를 찾을 수 없습니다: {base}"),
                None => "워크트리를 만들려면 저장소에 커밋이 하나 이상 있어야 합니다.".into(),
            }));
        }
        let args =
            ["worktree", "add", "--quiet", "--no-track", "-b", &branch, path.as_str(), start];
        root.run_git(&args).await?;
    }
    Ok(ProjectRoot::open(&path)?.path().as_std_path().to_owned())
}

/// A branch that is checked out somewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWorktree {
    pub path: PathBuf,
    pub branch: String,
}

/// Every checkout of a branch, the repository's own first, whoever made it.
/// Detached ones and those whose directory is gone are left out.
pub async fn list_worktrees(repo_root: &Path) -> Result<Vec<GitWorktree>> {
    let root = open_repository(repo_root)?;
    let list = root.read_git(&["worktree", "list", "--porcelain"]).await?;
    let mut found = Vec::new();
    for entry in list.split("\n\n") {
        let (mut path, mut branch, mut gone) = (None, None, false);
        for line in entry.lines() {
            if let Some(dir) = line.strip_prefix("worktree ") {
                path = Some(dir);
            } else if let Some(name) = line.strip_prefix("branch refs/heads/") {
                branch = Some(name);
            } else if line == "bare" || line.split(' ').next() == Some("prunable") {
                gone = true;
            }
        }
        if let (Some(path), Some(branch), false) = (path, branch, gone) {
            if Path::new(path).is_dir() {
                found.push(GitWorktree { path: path.into(), branch: branch.to_owned() });
            }
        }
    }
    Ok(found)
}

/// The directories of every checkout git still knows, detached ones included, so
/// that a checkout in the middle of a rebase is not taken for gone.
pub async fn worktree_paths(repo_root: &Path) -> Result<Vec<PathBuf>> {
    let root = open_repository(repo_root)?;
    let list = root.read_git(&["worktree", "list", "--porcelain"]).await?;
    let mut found = Vec::new();
    for entry in list.split("\n\n") {
        let path = entry.lines().find_map(|line| line.strip_prefix("worktree "));
        let gone = entry.lines().any(|line| line.split(' ').next() == Some("prunable"));
        if let (Some(path), false) = (path, gone) {
            if Path::new(path).is_dir() {
                found.push(path.into());
            }
        }
    }
    Ok(found)
}

/// Tells repositories apart: the first commit of the history, which every
/// clone shares. `None` for a repository without commits.
pub async fn repo_id(repo_root: &Path) -> Result<Option<String>> {
    let root = open_repository(repo_root)?;
    let Ok(roots) = root.read_git(&["rev-list", "--max-parents=0", "HEAD"]).await else {
        return Ok(None);
    };
    // Merged histories have several; the smallest is the same everywhere.
    Ok(roots.lines().map(str::trim).filter(|l| !l.is_empty()).min().map(str::to_owned))
}

/// The local branches and tags with their history, as a git bundle.
pub async fn bundle(repo_root: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    let root = open_repository(repo_root)?;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("bundle");
    let args = ["bundle", "create", utf8(&file)?.as_str(), "--branches", "--tags"];
    root.run_git(&args).await?;
    let size = tokio::fs::metadata(&file).await?.len();
    if size > max_bytes {
        let mib = |bytes: u64| bytes.div_ceil(1024 * 1024);
        return Err(NodeError::Invalid(format!(
            "저장소가 너무 커서 복사할 수 없습니다: {}MB (최대 {}MB)",
            mib(size),
            mib(max_bytes)
        )));
    }
    Ok(tokio::fs::read(&file).await?)
}

/// The URL of the remote `origin`, without a password or token in it.
pub async fn origin_url(repo_root: &Path) -> Result<Option<String>> {
    let root = open_repository(repo_root)?;
    let url = root.read_git(&["config", "--get", "remote.origin.url"]).await.unwrap_or_default();
    Ok(Some(without_credentials(url.trim())).filter(|url| !url.is_empty()))
}

fn without_credentials(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) if scheme.starts_with("http") => {
            let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
            format!("{scheme}://{host}{path}")
        }
        _ => url.to_owned(),
    }
}

/// Makes a repository of a [`bundle`] in a new directory of `parent`, and returns
/// its path. A directory with that name that is the same repository, going by its
/// [`repo_id`], is returned as it is; any other is left alone.
pub async fn unbundle(
    parent: &Path,
    name: &str,
    id: &str,
    branch: Option<&str>,
    origin: Option<&str>,
    bytes: &[u8],
) -> Result<PathBuf> {
    let branch = branch.map(validate_branch_name).transpose()?;
    let forbidden = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
    let name = name.replace(forbidden, "-");
    let name = match name.trim_matches(|c: char| c == '.' || c.is_whitespace()) {
        "" => "project",
        name => name,
    };
    let mut path = parent.join(name);
    for number in 2.. {
        // Fails if it exists, so nothing of the user's is ever written to.
        match tokio::fs::create_dir(&path).await {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        if matches!(repo_id(&path).await, Ok(Some(found)) if found == id) {
            return Ok(path);
        }
        path = parent.join(format!("{name}-{number}"));
    }
    let made = fill(&path, branch, origin, bytes).await;
    if made.is_err() {
        // It was made above, so there is nothing else in it.
        let _ = tokio::fs::remove_dir_all(&path).await;
    }
    made.map(|()| path)
}

async fn fill(
    path: &Path,
    branch: Option<String>,
    origin: Option<&str>,
    bytes: &[u8],
) -> Result<()> {
    let root = ProjectRoot::open(utf8(path)?)?;
    root.git_init().await?;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("bundle");
    tokio::fs::write(&file, bytes).await?;
    let (heads, tags) = ("refs/heads/*:refs/heads/*", "refs/tags/*:refs/tags/*");
    let file = utf8(&file)?.as_str();
    root.run_git(&["fetch", "--quiet", "--update-head-ok", file, heads, tags]).await?;
    let branch = match branch {
        Some(branch) if root.has_branch(&branch).await? => branch,
        _ => {
            let all = list_branches(path).await?;
            let first = ["main", "master"].into_iter().find(|b| all.iter().any(|a| a == b));
            let first = first.map(str::to_owned).or_else(|| all.first().cloned());
            first.ok_or_else(|| NodeError::Invalid("저장소에 브랜치가 없습니다.".into()))?
        }
    };
    root.run_git(&["checkout", "--quiet", "--force", &branch, "--"]).await?;
    if let Some(origin) = origin {
        root.run_git(&["remote", "add", "--", "origin", origin]).await?;
    }
    Ok(())
}

/// The names of the local branches.
pub async fn list_branches(repo_root: &Path) -> Result<Vec<String>> {
    let root = open_repository(repo_root)?;
    let list = root.read_git(&["for-each-ref", "--format=%(refname)", "refs/heads"]).await?;
    Ok(list.lines().filter_map(|l| l.strip_prefix("refs/heads/")).map(str::to_owned).collect())
}

/// Merges a branch into `target_branch`, or else the current branch of the
/// repository. If that is another one, it is checked out again afterwards.
pub async fn merge_worktree_branch(
    repo_root: &Path,
    branch: &str,
    target_branch: Option<&str>,
) -> Result<MergeWorktreeResult> {
    let root = open_repository(repo_root)?;
    let branch = validate_branch_name(branch)?;
    let current = root.current_branch().await;
    let target = match (target_branch, &current) {
        (Some(target), _) => validate_branch_name(target)?,
        (None, Some(current)) => current.clone(),
        (None, None) => {
            let message = "프로젝트가 브랜치에 있지 않습니다. 병합할 대상 브랜치를 지정하세요.";
            return Err(NodeError::Invalid(message.into()));
        }
    };
    if branch == target {
        let message = format!("`{branch}` 브랜치를 자기 자신에 병합할 수 없습니다.");
        return Err(NodeError::Invalid(message));
    }
    for name in [&branch, &target] {
        if !root.has_branch(name).await? {
            return Err(NodeError::Invalid(format!("브랜치를 찾을 수 없습니다: {name}")));
        }
    }
    if root.is_merging().await? {
        let message = "프로젝트에 끝나지 않은 병합이 있습니다. 먼저 완료하거나 취소하세요.";
        return Err(NodeError::Conflict(message.into()));
    }
    let changes = root.count_changes().await?;
    if changes > 0 {
        return Err(NodeError::Conflict(format!(
            "프로젝트에 커밋되지 않은 변경 사항이 {changes}개 있어 병합할 수 없습니다. 먼저 커밋하거나 되돌리세요."
        )));
    }

    if current.as_ref() == Some(&target) {
        return root.merge(&branch, target, false).await;
    }
    if let Some(path) = root.checkout_of(&target).await? {
        return Err(NodeError::Conflict(format!(
            "대상 브랜치 `{target}`이(가) 다른 워크트리에서 사용 중입니다: {path}"
        )));
    }
    let back = match &current {
        Some(branch) => vec!["switch", "--quiet", "--no-guess", branch],
        None => vec!["switch", "--quiet", "--detach"],
    };
    let head = root.read_git(&["rev-parse", "HEAD"]).await?;
    let back = if current.is_none() { [&back[..], &[head.trim()]].concat() } else { back };
    root.run_git(&["switch", "--quiet", "--no-guess", &target]).await?;
    let merged = root.merge(&branch, target, false).await;
    let returned = root.run_git(&back).await;
    let merged = merged?;
    returned?;
    Ok(merged)
}

/// What became of the work of a worker in a worktree of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinishedWork {
    /// The branch is now part of `target`.
    Merged { target: String },
    /// Nothing was merged, for this reason.
    Kept { reason: String },
}

/// Commits what is left in a worktree with `message`, then merges its branch into
/// `base` if the repository's own folder is on `base` and has nothing uncommitted.
/// Fast-forwards where it can. A merge with conflicts is undone.
pub async fn merge_finished_worktree(
    repo_root: &Path,
    wt_path: &Path,
    branch: &str,
    base: &str,
    message: &str,
) -> Result<FinishedWork> {
    let root = open_repository(repo_root)?;
    let (branch, base) = (validate_branch_name(branch)?, validate_branch_name(base)?);
    let checkout = ProjectRoot::open(utf8(wt_path)?)?;
    if checkout.count_changes().await? > 0 {
        let mut args = checkout.ident_args().await?;
        let message = if message.trim().is_empty() { "kame-worker" } else { message.trim() };
        checkout.run_git(&["add", "--all"]).await?;
        args.extend(["commit", "--quiet", "--no-verify", "-m", message]);
        checkout.run_git(&args).await?;
    }
    let kept = |reason: String| Ok(FinishedWork::Kept { reason });
    if branch == base || !root.has_branch(&base).await? {
        return kept(format!("기준 브랜치 `{base}`을(를) 찾을 수 없습니다"));
    }
    if root.current_branch().await.as_deref() != Some(base.as_str()) {
        return kept(format!("프로젝트 폴더가 `{base}` 브랜치에 있지 않습니다"));
    }
    if root.is_merging().await? || root.count_changes().await? > 0 {
        return kept("프로젝트 폴더에 커밋되지 않은 변경 사항이 있습니다".to_owned());
    }
    match root.merge(&branch, base.clone(), true).await {
        Ok(_) => Ok(FinishedWork::Merged { target: base }),
        Err(NodeError::Conflict(_)) => kept(format!("`{base}`와(과) 충돌합니다")),
        Err(error) => Err(error),
    }
}

/// Deletes a worktree with everything in it that was not committed. Its branch is
/// only deleted on request, and only if nothing would be lost.
pub async fn remove_worktree(
    repo_root: &Path,
    wt_path: &Path,
    branch: Option<&str>,
    delete_branch: bool,
) -> Result<()> {
    let root = open_repository(repo_root)?;
    let path = utf8(wt_path)?;
    if path.exists() {
        if ProjectRoot::open(path)?.path() == root.path() {
            let message = "프로젝트의 기본 폴더는 워크트리로 삭제할 수 없습니다.";
            return Err(NodeError::Invalid(message.into()));
        }
        root.run_git(&["worktree", "remove", "--force", path.as_str()]).await?;
    }
    // Also forgets one whose directory was deleted by hand.
    root.run_git(&["worktree", "prune"]).await?;
    if let (true, Some(branch)) = (delete_branch, branch) {
        // Refused by git if it has commits that are nowhere else.
        let _ = root.run_git(&["branch", "--quiet", "-d", &validate_branch_name(branch)?]).await;
    }
    Ok(())
}

fn utf8(path: &Path) -> Result<&Utf8Path> {
    Utf8Path::from_path(path)
        .ok_or_else(|| NodeError::Invalid(format!("path is not UTF-8: {}", path.display())))
}

fn open_repository(path: &Path) -> Result<ProjectRoot> {
    let root = ProjectRoot::open(utf8(path)?)?;
    if !root.is_git() {
        return Err(NodeError::Invalid(format!("git 저장소가 아닙니다: {}", root.path())));
    }
    Ok(root)
}

/// Different branches can have the same slug, or none, so it may get a number.
fn unused_path(dir: &Utf8Path, branch: &str) -> Utf8PathBuf {
    let mut slug = slugify(branch);
    slug.truncate(MAX_SLUG);
    let slug = match slug.trim_end_matches('-') {
        "" => "worktree",
        slug => slug,
    };
    let numbered = (2..).map(|n| format!("{slug}-{n}"));
    let names = std::iter::once(slug.to_owned()).chain(numbered);
    let mut paths = names.map(|name| dir.join(name));
    paths.find(|path| path.symlink_metadata().is_err()).expect("there are enough numbers")
}

impl ProjectRoot {
    /// Keeps the worktrees out of the project's own changes.
    async fn ignore_worktrees(&self) -> Result<()> {
        let path = self.read_git(&["rev-parse", "--git-path", "info/exclude"]).await?;
        let path = self.path().join(path.trim_end_matches(['\r', '\n']));
        let mut text = match tokio::fs::read(&path).await {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        let line = format!("{WORKTREES}/");
        if String::from_utf8_lossy(&text).lines().any(|known| known.trim() == line) {
            return Ok(());
        }
        if text.last().is_some_and(|last| *last != b'\n') {
            text.push(b'\n');
        }
        text.extend_from_slice(format!("{line}\n").as_bytes());
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        Ok(tokio::fs::write(&path, text).await?)
    }

    async fn succeeds(&self, args: &[&str]) -> Result<bool> {
        Ok(self.git(args).output().await?.status.success())
    }

    async fn has_branch(&self, branch: &str) -> Result<bool> {
        let reference = format!("refs/heads/{branch}");
        self.succeeds(&["show-ref", "--verify", "--quiet", &reference]).await
    }

    async fn is_merging(&self) -> Result<bool> {
        self.succeeds(&["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).await
    }

    /// The checkout that has a branch, as it can only be in one at a time.
    async fn checkout_of(&self, branch: &str) -> Result<Option<String>> {
        let list = self.read_git(&["worktree", "list", "--porcelain"]).await?;
        let wanted = format!("branch refs/heads/{branch}");
        let mut path = None;
        for line in list.lines() {
            if let Some(found) = line.strip_prefix("worktree ") {
                path = Some(found);
            } else if line == wanted {
                return Ok(path.map(str::to_owned));
            }
        }
        Ok(None)
    }

    /// Merges into the branch that is checked out, or leaves everything as it was.
    async fn merge(
        &self,
        branch: &str,
        target_branch: String,
        fast_forward: bool,
    ) -> Result<MergeWorktreeResult> {
        let before = self.read_git(&["rev-parse", "HEAD"]).await?;
        let mut args = self.ident_args().await?;
        let reference = format!("refs/heads/{branch}");
        let message = format!("Merge branch '{branch}'");
        let ff = if fast_forward { "--ff" } else { "--no-ff" };
        args.extend(["merge", "--quiet", ff, "-m", &message, &reference]);
        if let Err(error) = self.run_git(&args).await {
            let unmerged = ["diff", "--name-only", "--diff-filter=U", "-z"];
            let files = self.read_git(&unmerged).await.unwrap_or_default();
            if self.is_merging().await? {
                self.run_git(&["merge", "--abort"]).await?;
            }
            let files: Vec<&str> = files.split_terminator('\0').collect();
            if files.is_empty() {
                return Err(error);
            }
            let more = match files.len().saturating_sub(MAX_LISTED) {
                0 => String::new(),
                more => format!(" 외 {more}개"),
            };
            let files = files[..files.len().min(MAX_LISTED)].join(", ");
            return Err(NodeError::Conflict(format!(
                "`{branch}` 브랜치를 `{target_branch}`에 병합하는 중 충돌이 발생해 병합을 취소했습니다. \
                 충돌 파일: {files}{more}. 워크트리에서 `{target_branch}`의 변경 사항을 먼저 반영한 뒤 다시 시도하세요."
            )));
        }
        let message = if self.read_git(&["rev-parse", "HEAD"]).await? == before {
            format!("`{target_branch}`에 이미 `{branch}`의 모든 커밋이 있습니다.")
        } else {
            format!("`{branch}` 브랜치를 `{target_branch}`에 병합했습니다.")
        };
        Ok(MergeWorktreeResult { merged: true, branch: branch.to_owned(), target_branch, message })
    }

    /// Who commits, for a server that was never told.
    async fn ident_args(&self) -> Result<Vec<&'static str>> {
        if self.succeeds(&["var", "GIT_COMMITTER_IDENT"]).await? {
            return Ok(Vec::new());
        }
        Ok(vec!["-c", "user.name=kame-shell", "-c", "user.email=kame-shell@localhost"])
    }

    pub fn is_git(&self) -> bool {
        // A worktree has a `.git` file rather than a directory.
        self.path().join(".git").exists()
    }

    pub async fn current_branch(&self) -> Option<String> {
        let output = self.git(&["symbolic-ref", "--short", "HEAD"]).output().await.ok()?;
        let branch = String::from_utf8(output.stdout).ok()?.trim().to_owned();
        (output.status.success() && !branch.is_empty()).then_some(branch)
    }

    /// Makes the directory a repository, unless it is one already.
    pub async fn git_init(&self) -> Result<()> {
        if self.is_git() {
            return Ok(());
        }
        let output = self.git(&["init", "--quiet"]).output().await.map_err(|e| {
            NodeError::Git(format!("cannot run `git init`, is git installed? ({e})"))
        })?;
        if !output.status.success() {
            return Err(NodeError::Git(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
        }
        Ok(())
    }

    /// A separate checkout under [`WORKTREES`], on a branch of its own that starts
    /// at `base`, or else at `HEAD`. One that exists is reused. Returns its path and branch.
    pub async fn add_worktree(
        &self,
        name: &str,
        base: Option<&str>,
    ) -> Result<(Utf8PathBuf, String)> {
        let base = base.map(validate_branch_name).transpose()?;
        let name = slugify(name);
        if name.is_empty() {
            let message = "the name of a worktree needs a letter from a to z or a digit";
            return Err(NodeError::Invalid(message.into()));
        }
        if !self.is_git() {
            return Err(NodeError::Invalid(format!("not a git repository: {}", self.path())));
        }
        let dir = self.path().join(WORKTREES);
        tokio::fs::create_dir_all(&dir).await?;
        // Fails if it is a link that leads out of the project.
        self.existing(WORKTREES)?;
        let ignore = dir.join(".gitignore");
        if !ignore.exists() {
            // Keeps the worktrees out of the project's own changes.
            tokio::fs::write(&ignore, "*\n").await?;
        }
        let path = dir.join(&name);
        let branch = format!("kame-worker/{name}");
        if path.join(".git").is_file() {
            let known = ProjectRoot::open(&path)?;
            return Ok((path, known.current_branch().await.unwrap_or(branch)));
        }

        // The user may have deleted the directory of an earlier one.
        self.run_git(&["worktree", "prune"]).await?;
        let reference = format!("refs/heads/{branch}");
        let exists = self.git(&["show-ref", "--verify", "--quiet", &reference]).status().await?;
        let mut args = vec!["worktree", "add", "--quiet"];
        if exists.success() {
            args.extend([path.as_str(), &branch]);
        } else {
            args.extend(["-b", &branch, path.as_str(), base.as_deref().unwrap_or("HEAD")]);
        }
        self.run_git(&args).await?;
        Ok((path, branch))
    }

    /// Keeps the current state of the tracked files as `refs/kame-checkpoints/<id>`,
    /// without touching the files, the index or the branch.
    pub async fn create_checkpoint(&self, id: &str, label: &str) -> Result<GitCheckpoint> {
        let head = self.git(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]);
        let head_sha = Self::stdout_of(head).await.map_err(|_| {
            NodeError::Invalid(
                "체크포인트를 만들려면 저장소에 커밋이 하나 이상 있어야 합니다.".into(),
            )
        })?;
        let head_sha = head_sha.trim().to_owned();
        let changed_files = self.count_changes().await?;
        let message = format!("kame-checkpoint: {label}");
        // Prints nothing if there is nothing to keep.
        let stash = self.read_git(&["stash", "create", &message]).await?.trim().to_owned();
        let git_ref = if stash.is_empty() { head_sha.clone() } else { stash };
        // Otherwise git would delete the commit some day, as nothing refers to it.
        self.run_git(&["update-ref", &format!("{CHECKPOINTS}/{id}"), &git_ref]).await?;
        Ok(GitCheckpoint { git_ref, head_sha, changed_files })
    }

    /// How many files differ from `HEAD`, including untracked ones.
    pub async fn count_changes(&self) -> Result<usize> {
        Ok(self.read_git(&["status", "--porcelain"]).await?.lines().count())
    }

    /// What has changed in tracked files since a commit.
    pub async fn diff_since(&self, commit: &str) -> Result<GitDiff> {
        self.diff(commit, "").await
    }

    /// Makes the tracked files what they were in a commit. The branch stays where it
    /// is, and untracked files are left alone. Changes that were not saved before
    /// are lost.
    pub async fn restore_files(&self, commit: &str) -> Result<()> {
        // Also deletes files that are tracked now, but were not then.
        let source = format!("--source={commit}");
        self.run_git(&["restore", &source, "--staged", "--worktree", "--", "."]).await
    }

    /// An untracked file that [`Self::restore_files`] would overwrite. No checkpoint
    /// contains those, so they would be lost.
    pub async fn untracked_in_the_way(&self, commit: &str) -> Result<Option<String>> {
        let args = ["diff", "--cached", "--name-only", "--no-renames", "--diff-filter=D", "-z"];
        let added = self.read_git(&[&args[..], &[commit, "--"]].concat()).await?;
        if added.is_empty() {
            return Ok(None);
        }
        let tracked = self.read_git(&["ls-files", "-z"]).await?;
        let tracked: HashSet<&str> = tracked.split_terminator('\0').collect();
        for path in added.split_terminator('\0') {
            let ends = path.match_indices('/').map(|(end, _)| end).chain([path.len()]);
            for part in ends.map(|end| &path[..end]) {
                let Ok(found) = self.path().join(part).symlink_metadata() else { break };
                let untracked = if !found.is_dir() {
                    !tracked.contains(part)
                } else if part == path {
                    !self.read_git(&["ls-files", "--others", "-z", "--", part]).await?.is_empty()
                } else {
                    continue;
                };
                if untracked {
                    return Ok(Some(part.to_owned()));
                }
                break;
            }
        }
        Ok(None)
    }

    async fn run_git(&self, args: &[&str]) -> Result<()> {
        self.read_git(args).await.map(drop)
    }

    /// Runs git without the repository's hooks, and returns what it prints.
    async fn read_git(&self, args: &[&str]) -> Result<String> {
        let args = [&["-c", "core.hooksPath=/dev/null"], args].concat();
        Self::stdout_of(self.git(&args)).await
    }

    async fn stdout_of(mut command: Command) -> Result<String> {
        let output = command.output().await?;
        if !output.status.success() {
            return Err(NodeError::Git(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Staged and unstaged changes to tracked files, relative to `HEAD`.
    pub async fn git_diff(&self, path: &str) -> Result<GitDiff> {
        // Only checked lexically: a deleted file no longer exists but has a diff.
        let path = Self::relative(path)?;
        let has_head = self
            .git(&["rev-parse", "--verify", "--quiet", "HEAD"])
            .output()
            .await?
            .status
            .success();
        // Before the first commit, compare with the index instead.
        let base = if has_head { "HEAD" } else { "--" };
        let diff = self.diff(base, &path).await?;
        Ok(GitDiff { path, ..diff })
    }

    /// Compares a commit, or the index if it is `--`, with the files on disk.
    async fn diff(&self, base: &str, path: &str) -> Result<GitDiff> {
        let mut command = self.git(&["diff", "--no-ext-diff", "--no-textconv", "--no-color"]);
        command.args(["--relative", base]);
        if base != "--" {
            command.arg("--");
        }
        command.arg(if path.is_empty() { "." } else { path });

        let mut child = command.spawn()?;
        let mut stdout = child.stdout.take().expect("stdout is piped").take(MAX_DIFF_BYTES + 1);
        let mut stderr = child.stderr.take().expect("stderr is piped").take(4096);
        let (mut diff, mut errors) = (Vec::new(), Vec::new());
        let (read, read_errors) =
            tokio::join!(stdout.read_to_end(&mut diff), stderr.read_to_end(&mut errors));
        read?;
        read_errors?;

        let truncated = diff.len() as u64 > MAX_DIFF_BYTES;
        if truncated {
            diff.truncate(MAX_DIFF_BYTES as usize);
            child.kill().await?;
        } else if !child.wait().await?.success() {
            return Err(NodeError::Git(String::from_utf8_lossy(&errors).trim().to_owned()));
        }
        Ok(GitDiff {
            path: path.to_owned(),
            diff: String::from_utf8_lossy(&diff).into_owned(),
            truncated,
        })
    }

    fn git(&self, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            // A hostile repository must not run programs or widen the path.
            .args(["--literal-pathspecs", "-c", "core.fsmonitor=false"])
            .args(args)
            .current_dir(self.path())
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn diffs_tracked_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = ProjectRoot::open(Utf8Path::from_path(dir.path()).unwrap()).unwrap();
        assert!(root.git_diff("").await.is_err(), "not a repository");

        assert!(root.git(&["init", "-q", "-b", "trunk"]).status().await.unwrap().success());
        root.write("a.txt", "one\n".into()).await.unwrap();
        root.write("b.txt", "one\n".into()).await.unwrap();
        assert!(root.git(&["add", "."]).status().await.unwrap().success());
        assert_eq!(root.git_diff("").await.unwrap().diff, "");
        let commit =
            ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--no-verify", "-m", "x"];
        assert!(root.git(&commit).status().await.unwrap().success());
        assert!(root.is_git());
        assert_eq!(root.current_branch().await.as_deref(), Some("trunk"));

        root.write("a.txt", "two\n".into()).await.unwrap();
        std::fs::remove_file(dir.path().join("b.txt")).unwrap();
        let all = root.git_diff("").await.unwrap();
        assert!(all.diff.contains("+two") && all.diff.contains("b.txt") && !all.truncated);
        let deleted = root.git_diff("b.txt").await.unwrap().diff;
        assert!(deleted.contains("-one") && !deleted.contains("a.txt"));
        assert!(matches!(root.git_diff("../x").await, Err(NodeError::OutsideProject(_))));
    }

    #[tokio::test]
    async fn worktrees_are_separate_and_reused() {
        let dir = tempfile::tempdir().unwrap();
        let root = ProjectRoot::open(Utf8Path::from_path(dir.path()).unwrap()).unwrap();
        assert!(matches!(root.add_worktree("a", None).await, Err(NodeError::Invalid(_))));
        root.git_init().await.unwrap();
        assert!(
            matches!(root.add_worktree("a", None).await, Err(NodeError::Git(_))),
            "no commit yet"
        );
        root.write("a.txt", "one\n".into()).await.unwrap();
        root.run_git(&["add", "."]).await.unwrap();
        let commit = ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"];
        root.run_git(&commit).await.unwrap();
        assert!(matches!(root.add_worktree("../", None).await, Err(NodeError::Invalid(_))));

        let (path, branch) = root.add_worktree("../Fix it", None).await.unwrap();
        assert_eq!(path, root.path().join(".kame-worktrees/fix-it"));
        assert_eq!(branch, "kame-worker/fix-it");
        std::fs::write(path.join("a.txt"), "two\n").unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "one\n");
        let status = root.git(&["status", "--porcelain"]).output().await.unwrap();
        assert_eq!(String::from_utf8_lossy(&status.stdout), "");

        assert_eq!(
            root.add_worktree("fix it", None).await.unwrap(),
            (path.clone(), branch.clone())
        );
        assert_eq!(std::fs::read_to_string(path.join("a.txt")).unwrap(), "two\n");
        // Its directory can be deleted by hand, which keeps the branch.
        std::fs::remove_dir_all(&path).unwrap();
        assert_eq!(
            root.add_worktree("fix it", None).await.unwrap(),
            (path.clone(), branch.clone())
        );
        assert_eq!(std::fs::read_to_string(path.join("a.txt")).unwrap(), "one\n");

        // A branch of a branch.
        std::fs::write(path.join("a.txt"), "three\n").unwrap();
        let commit_there = ["-C", path.as_str(), "-c", "user.name=t", "-c", "user.email=t@t"];
        root.run_git(&[&commit_there[..], &["commit", "-qam", "y"]].concat()).await.unwrap();
        let (nested, _) = root.add_worktree("nested", Some(&branch)).await.unwrap();
        assert_eq!(std::fs::read_to_string(nested.join("a.txt")).unwrap(), "three\n");
        assert!(root.add_worktree("other", Some("no-such-branch")).await.is_err());
    }

    #[test]
    fn branch_names_are_checked() {
        for name in ["main", "feat/a-b", "기능/로그인", "v1.2", "a@b", " padded "] {
            assert_eq!(validate_branch_name(name).unwrap(), name.trim());
        }
        for name in [
            "",
            " ",
            "-d",
            "a..b",
            "a b",
            "a~1",
            "a^",
            "a:b",
            "a?",
            "a*",
            "a[b",
            "a\\b",
            "a\nb",
            "a\0b",
            "/a",
            "a/",
            "a//b",
            ".a",
            "a/.b",
            "a.lock",
            "a.",
            "@",
            "HEAD",
            "a@{1}",
            "refs/heads/a",
        ] {
            assert!(matches!(validate_branch_name(name), Err(NodeError::Invalid(_))), "{name:?}");
        }
    }

    /// A repository with a commit on `main` that contains `a.txt`.
    async fn repository() -> (tempfile::TempDir, ProjectRoot) {
        let dir = tempfile::tempdir().unwrap();
        let root = ProjectRoot::open(Utf8Path::from_path(dir.path()).unwrap()).unwrap();
        root.run_git(&["init", "-q", "-b", "main"]).await.unwrap();
        commit(&root, "a.txt", "one\n").await;
        (dir, root)
    }

    async fn commit(root: &ProjectRoot, file: &str, text: &str) {
        root.write(file, text.into()).await.unwrap();
        root.run_git(&["add", "."]).await.unwrap();
        let commit = ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", file];
        root.run_git(&commit).await.unwrap();
    }

    #[tokio::test]
    async fn repositories_are_copied_as_bundles() {
        let (_dir, root) = repository().await;
        let repo = root.path().as_std_path();
        root.run_git(&["branch", "feat/a"]).await.unwrap();
        root.run_git(&["remote", "add", "origin", "https://me:secret@host/x.git"]).await.unwrap();
        let id = repo_id(repo).await.unwrap().unwrap();
        let origin = origin_url(repo).await.unwrap();
        assert_eq!(origin.as_deref(), Some("https://host/x.git"));
        assert!(matches!(bundle(repo, 1).await, Err(NodeError::Invalid(_))));
        let bytes = bundle(repo, u64::MAX).await.unwrap();

        // A folder of that name that is something else is left alone.
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().canonicalize().unwrap();
        std::fs::create_dir(parent.join("app")).unwrap();
        std::fs::write(parent.join("app/mine"), "x").unwrap();
        let copy = async |name, bytes| {
            unbundle(&parent, name, &id, Some("main"), origin.as_deref(), bytes).await
        };
        let made = copy("app", &bytes).await.unwrap();
        assert_eq!(made, parent.join("app-2"));
        assert_eq!(std::fs::read_dir(parent.join("app")).unwrap().count(), 1);
        assert_eq!(std::fs::read_to_string(made.join("a.txt")).unwrap(), "one\n");
        assert_eq!(list_branches(&made).await.unwrap(), ["feat/a", "main"]);
        assert_eq!(repo_id(&made).await.unwrap(), Some(id.clone()));
        assert_eq!(origin_url(&made).await.unwrap(), origin);
        let there = open_repository(&made).unwrap();
        assert_eq!(there.current_branch().await.as_deref(), Some("main"));
        assert_eq!(there.count_changes().await.unwrap(), 0);
        // The same repository is used as it is.
        assert_eq!(copy("app", &bytes).await.unwrap(), made);
        // Names stay inside, and nothing is left of a failure.
        assert_eq!(copy("../up", &bytes).await.unwrap(), parent.join("-up"));
        assert!(copy("bad", b"no bundle").await.is_err());
        assert!(!parent.join("bad").exists());
    }

    #[tokio::test]
    async fn branches_get_worktrees() {
        let (_dir, root) = repository().await;
        let repo = root.path().as_std_path();
        let path = create_worktree(repo, "feat/a", None).await.unwrap();
        assert_eq!(path, repo.join(".kame-worktrees/feat-a"));
        // The same slug, but another branch.
        let other = create_worktree(repo, "feat-a", Some("feat/a")).await.unwrap();
        assert_eq!(other, repo.join(".kame-worktrees/feat-a-2"));
        let korean = create_worktree(repo, "기능", None).await.unwrap();
        assert_eq!(korean, repo.join(".kame-worktrees/worktree"));
        assert_eq!(root.count_changes().await.unwrap(), 0);
        let exclude = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
        assert_eq!(exclude.lines().filter(|l| *l == ".kame-worktrees/").count(), 1);

        assert!(matches!(create_worktree(repo, "main", None).await, Err(NodeError::Conflict(_))));
        let no_base = create_worktree(repo, "x", Some("nope")).await;
        assert!(matches!(no_base, Err(NodeError::Invalid(_))));

        // An existing branch is checked out as it is.
        let worktree = ProjectRoot::open(utf8(&path).unwrap()).unwrap();
        commit(&worktree, "b.txt", "b\n").await;
        remove_worktree(repo, &path, Some("feat/a"), true).await.unwrap();
        assert!(!path.exists());
        assert!(root.has_branch("feat/a").await.unwrap(), "it is not merged");
        let path = create_worktree(repo, "feat/a", None).await.unwrap();
        assert!(path.join("b.txt").exists());

        // Deleted by hand, and merged.
        std::fs::remove_dir_all(&other).unwrap();
        remove_worktree(repo, &other, Some("feat-a"), true).await.unwrap();
        assert!(!root.has_branch("feat-a").await.unwrap());
        assert!(matches!(
            remove_worktree(repo, repo, None, false).await,
            Err(NodeError::Invalid(_))
        ));
        assert!(repo.join("a.txt").exists());
    }

    #[tokio::test]
    async fn worktrees_made_elsewhere_are_found() {
        let (dir, root) = repository().await;
        let repo = root.path().as_std_path();
        let branches = async || list_branches(repo).await.unwrap();
        assert_eq!(branches().await, ["main"]);
        // As another tool, or the user, would make them.
        let other = dir.path().join("elsewhere");
        let add = ["worktree", "add", "-q", "-b", "feat/x", other.to_str().unwrap()];
        root.run_git(&add).await.unwrap();
        root.run_git(&["branch", "loose"]).await.unwrap();
        let detached = dir.path().join("detached");
        root.run_git(&["worktree", "add", "-q", "--detach", detached.to_str().unwrap()])
            .await
            .unwrap();
        let gone = dir.path().join("gone");
        root.run_git(&["worktree", "add", "-q", "-b", "gone", gone.to_str().unwrap()])
            .await
            .unwrap();
        std::fs::remove_dir_all(&gone).unwrap();

        let found = list_worktrees(repo).await.unwrap();
        let found: Vec<_> = found.iter().map(|w| (w.path.clone(), w.branch.as_str())).collect();
        assert_eq!(found, [(repo.to_owned(), "main"), (other.canonicalize().unwrap(), "feat/x")]);
        assert_eq!(branches().await, ["feat/x", "gone", "loose", "main"]);
        // An existing branch without a checkout gets one.
        let path = create_worktree(repo, "loose", None).await.unwrap();
        let found = list_worktrees(repo).await.unwrap();
        assert!(found.iter().any(|w| (w.path.as_path(), w.branch.as_str()) == (&path, "loose")));
    }

    #[tokio::test]
    async fn worktrees_are_merged_or_nothing_happens() {
        let (_dir, root) = repository().await;
        let repo = root.path().as_std_path();
        let path = create_worktree(repo, "feat", None).await.unwrap();
        let worktree = ProjectRoot::open(utf8(&path).unwrap()).unwrap();
        commit(&worktree, "b.txt", "b\n").await;

        root.write("dirty", "x".into()).await.unwrap();
        let refused = merge_worktree_branch(repo, "feat", None).await;
        assert!(matches!(refused, Err(NodeError::Conflict(_))));
        std::fs::remove_file(repo.join("dirty")).unwrap();
        for (branch, target) in [("main", None), ("nope", None), ("feat", Some("nope"))] {
            let refused = merge_worktree_branch(repo, branch, target).await;
            assert!(matches!(refused, Err(NodeError::Invalid(_))), "{branch} {target:?}");
        }

        // Into a branch that is not checked out, which stays so.
        root.run_git(&["branch", "release"]).await.unwrap();
        let merged = merge_worktree_branch(repo, "feat", Some("release")).await.unwrap();
        assert_eq!((merged.merged, merged.target_branch.as_str()), (true, "release"));
        assert_eq!(root.current_branch().await.as_deref(), Some("main"));
        assert!(!repo.join("b.txt").exists());
        root.run_git(&["cat-file", "-e", "release:b.txt"]).await.unwrap();
        root.run_git(&["switch", "-q", "--detach"]).await.unwrap();
        assert!(merge_worktree_branch(repo, "feat", None).await.is_err(), "there is no target");
        merge_worktree_branch(repo, "feat", Some("main")).await.unwrap();
        assert_eq!(root.current_branch().await, None);
        root.run_git(&["switch", "-q", "main"]).await.unwrap();
        assert!(repo.join("b.txt").exists());

        commit(&worktree, "a.txt", "theirs\n").await;
        commit(&root, "a.txt", "ours\n").await;
        let head = root.read_git(&["rev-parse", "HEAD"]).await.unwrap();
        let Err(NodeError::Conflict(message)) = merge_worktree_branch(repo, "feat", None).await
        else {
            panic!("there is a conflict");
        };
        assert!(message.contains("a.txt"), "{message}");
        assert_eq!(root.read_git(&["rev-parse", "HEAD"]).await.unwrap(), head);
        assert_eq!(root.count_changes().await.unwrap(), 0);
        assert!(!root.is_merging().await.unwrap());
        assert_eq!(root.read("a.txt").await.unwrap().content, "ours\n");
    }

    #[tokio::test]
    async fn finished_work_is_committed_and_merged_only_if_clean() {
        let (_dir, root) = repository().await;
        let repo = root.path().as_std_path();
        let (path, branch) = root.add_worktree("job", None).await.unwrap();
        let wt = path.as_std_path();
        let finish = |message: &'static str| {
            let (branch, wt) = (branch.clone(), wt.to_owned());
            async move { merge_finished_worktree(repo, &wt, &branch, "main", message).await }
        };

        // Uncommitted files are committed, then fast-forwarded.
        std::fs::write(wt.join("new.txt"), "n\n").unwrap();
        let done = finish("add new").await.unwrap();
        assert_eq!(done, FinishedWork::Merged { target: "main".into() });
        assert_eq!(root.read_git(&["log", "-1", "--format=%s"]).await.unwrap().trim(), "add new");
        assert!(repo.join("new.txt").exists());
        remove_worktree(repo, wt, Some(&branch), true).await.unwrap();
        assert!(!root.has_branch(&branch).await.unwrap());

        // A dirty project folder, or another branch, keeps the branch.
        let (path, branch) = root.add_worktree("job", None).await.unwrap();
        let wt = path.as_std_path();
        std::fs::write(wt.join("two.txt"), "2\n").unwrap();
        root.write("dirty", "x".into()).await.unwrap();
        let kept = merge_finished_worktree(repo, wt, &branch, "main", "two").await.unwrap();
        assert!(matches!(kept, FinishedWork::Kept { .. }), "{kept:?}");
        std::fs::remove_file(repo.join("dirty")).unwrap();
        root.run_git(&["switch", "-q", "-c", "other"]).await.unwrap();
        let kept = merge_finished_worktree(repo, wt, &branch, "main", "two").await.unwrap();
        assert!(matches!(kept, FinishedWork::Kept { .. }), "{kept:?}");
        root.run_git(&["switch", "-q", "main"]).await.unwrap();

        // Conflicts are undone.
        commit(&root, "two.txt", "ours\n").await;
        let head = root.read_git(&["rev-parse", "HEAD"]).await.unwrap();
        let kept = merge_finished_worktree(repo, wt, &branch, "main", "two").await.unwrap();
        assert!(matches!(kept, FinishedWork::Kept { .. }), "{kept:?}");
        assert_eq!(root.read_git(&["rev-parse", "HEAD"]).await.unwrap(), head);
        assert!(!root.is_merging().await.unwrap());
        assert!(root.has_branch(&branch).await.unwrap());
    }
}
