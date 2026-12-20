//! Finds and creates the directories that projects are made of, on this machine
//! or on the one behind a node.

use crate::{
    error::{AppError, Result},
    remote::{self, Remote},
    remote_exec::ACTION_TIMEOUT,
    store::{non_empty, required},
    AppState, Core,
};
use axum::{
    extract::{Path as UrlPath, Query, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use kame_node::{
    paths::{canonicalize, expand_home, home_dir},
    NodeError, ProjectRoot,
};
use kame_protocol::{
    BrowseEntry, BrowseResponse, CreateProject, DiscoveredProject, Project, ProjectKind,
};
use reqwest::Method;
use serde::Deserialize;
use std::{
    collections::HashSet,
    io,
    path::{Component, Path, PathBuf},
};

const MAX_ENTRIES: usize = 200;
const MAX_PROJECTS: usize = 50;
/// Directories read while looking for projects, so that a huge home stays quick.
const MAX_SCANNED: usize = 5000;
const SCAN_DEPTH: usize = 2;
/// Where projects usually are, and whether every directory in it is one.
const PROJECT_ROOTS: [(&str, bool); 9] = [
    ("pj", true),
    ("projects", true),
    ("Projects", true),
    ("workspace", false),
    ("workspaces", false),
    ("dev", false),
    ("code", false),
    ("src", false),
    // The home directory itself comes last, as the cap keeps what is found first.
    ("", false),
];

/// Personal folders in the home directory, most of which macOS guards with a
/// permission prompt of their own. Looking for projects must not set those off;
/// they can still be browsed on purpose.
const PERSONAL_FOLDERS: [&str; 9] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Movies",
    "Music",
    "Pictures",
    "Public",
    "Applications",
];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/browse", get(browse_here))
        .route("/nodes/{id}/browse", get(browse_node))
        .route("/discover-projects", get(discover_here))
        .route("/nodes/{id}/discover-projects", get(discover_on_node))
}

#[derive(Deserialize)]
struct BrowseQuery {
    #[serde(default)]
    path: String,
}

async fn browse_here(Query(query): Query<BrowseQuery>) -> Result<Json<BrowseResponse>> {
    Ok(Json(blocking(move || browse(&query.path)).await?))
}

async fn browse_node(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<BrowseQuery>,
) -> Result<Json<BrowseResponse>> {
    match remote::of(&core, &id).await? {
        Some(remote) => Ok(Json(remote.browse(&query.path).await?)),
        None => browse_here(Query(query)).await,
    }
}

async fn discover_here() -> Result<Json<Vec<DiscoveredProject>>> {
    let found = blocking(|| Ok(home_dir().map(|home| discover(&home)).unwrap_or_default()));
    Ok(Json(found.await?))
}

async fn discover_on_node(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<Vec<DiscoveredProject>>> {
    match remote::of(&core, &id).await? {
        Some(remote) => Ok(Json(remote.discover_projects().await?)),
        None => discover_here().await,
    }
}

impl Remote {
    pub async fn browse(&self, path: &str) -> Result<BrowseResponse> {
        let request = self.request(Method::GET, "/browse").query(&[("path", path)]);
        self.decode(self.send(request).await?)
    }

    async fn discover_projects(&self) -> Result<Vec<DiscoveredProject>> {
        let request = self.request(Method::GET, "/discover-projects").timeout(ACTION_TIMEOUT);
        self.decode(self.send(request).await?)
    }
}

/// Registers a project. What has to be created for it is created on its own node.
pub(crate) async fn create_project(core: &Core, mut new: CreateProject) -> Result<Project> {
    let mut repo_id = None;
    if new.create_dir || new.init_git {
        let node_id = match non_empty(new.node_id.take()) {
            Some(id) => id,
            None => core.store.main_host_id().await?,
        };
        if let Some(remote) = remote::of(core, &node_id).await? {
            // Nothing should be created there for a request that fails here.
            required(&new.name, "name")?;
            required(&new.root_path, "root_path")?;
            if let Some(id) = non_empty(new.default_ai_profile_id.clone()) {
                core.store.profile(&id).await?;
            }
            let there = remote.create_project(&new).await?;
            new.root_path = there.root_path;
            let kind = if new.init_git { ProjectKind::Git } else { there.kind };
            new.kind = new.kind.or(Some(kind));
            new.default_branch = there.default_branch;
            repo_id = there.repo_id;
        }
        new.node_id = Some(node_id);
    }
    let mut project = core.store.create_project(new, &core.local_node_id).await?;
    if project.kind == ProjectKind::Git {
        // Known at once, so copies on other nodes group together right away.
        if repo_id.is_none() && project.node_id == core.local_node_id {
            repo_id =
                kame_node::repo_id(project.root_path.as_ref()).await.unwrap_or_else(|error| {
                    tracing::debug!(%error, project = project.id, "cannot read the repository id");
                    None
                });
        }
        if let Some(id) = repo_id {
            core.repo_ids.set(&project.id, id.clone());
            project.repo_id = Some(id);
        }
    }
    Ok(project)
}

/// Creates a directory, with its parents, unless it exists. New ones have to be
/// in the home directory, also after following links.
pub(crate) async fn create_dir(path: &str) -> Result<()> {
    let target = PathBuf::from(path);
    blocking(move || create_dir_in(home_dir().as_deref(), &target)).await
}

fn create_dir_in(home: Option<&Path>, target: &Path) -> Result<()> {
    let shown = target.display();
    if !target.is_absolute() {
        return Err(AppError::bad_request(format!("project path must be absolute: {shown}")));
    }
    if target.is_dir() {
        return Ok(());
    }
    let outside = || {
        AppError::new(
            StatusCode::FORBIDDEN,
            format!("directories can only be created in the home directory: {shown}"),
        )
    };
    if target.components().any(|c| c == Component::ParentDir) {
        return Err(outside());
    }
    let home = canonicalize(home.ok_or_else(outside)?).map_err(|e| io_error(e, target))?;
    // Also sees dangling links, which then cannot be resolved.
    let existing = target.ancestors().find(|p| p.symlink_metadata().is_ok());
    let existing = existing.ok_or_else(outside)?;
    if !canonicalize(existing).map_err(|e| io_error(e, existing))?.starts_with(&home) {
        return Err(outside());
    }
    std::fs::create_dir_all(target).map_err(|e| io_error(e, target))
}

/// Refuses to turn everything the user has into one repository.
pub(crate) async fn init_git(root: &ProjectRoot) -> Result<()> {
    let home = home_dir().and_then(|home| canonicalize(&home).ok());
    if !root.is_git() && home.is_some_and(|home| home.starts_with(root.path())) {
        return Err(AppError::bad_request("the home directory cannot become a git repository"));
    }
    Ok(root.git_init().await?)
}

fn browse(path: &str) -> Result<BrowseResponse> {
    let path = match path.trim() {
        "" => home_dir().unwrap_or_else(|| "/".into()),
        path => expand_home(path).into(),
    };
    if !path.is_absolute() {
        return Err(AppError::bad_request(format!("path must be absolute: {}", path.display())));
    }
    let current = canonicalize(&path).map_err(|e| io_error(e, &path))?;
    if !current.is_dir() {
        return Err(AppError::bad_request(format!("not a directory: {}", path.display())));
    }
    let mut found = subdirectories(&current, true).map_err(|e| io_error(e, &current))?;
    found.truncate(MAX_ENTRIES);
    let entries = found.into_iter().map(|(name, path)| BrowseEntry {
        name,
        is_git: is_git(&path),
        path: path.to_string_lossy().into_owned(),
    });
    Ok(BrowseResponse {
        entries: entries.collect(),
        parent_path: current.parent().map(|p| p.to_string_lossy().into_owned()),
        current_path: current.to_string_lossy().into_owned(),
    })
}

fn discover(home: &Path) -> Vec<DiscoveredProject> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut budget = MAX_SCANNED;
    for (root, all) in PROJECT_ROOTS {
        let is_home = root.is_empty();
        // Also merges `projects` and `Projects` where case does not matter.
        let Ok(root) = canonicalize(&home.join(root)) else { continue };
        let mut level = vec![root];
        for depth in 0..SCAN_DEPTH {
            let mut next = Vec::new();
            for dir in level {
                if budget == 0 {
                    break;
                }
                budget -= 1;
                // Unreadable directories are none of the user's projects. Links are
                // skipped, as they may lead anywhere.
                for (name, path) in subdirectories(&dir, false).unwrap_or_default() {
                    // Before anything in it is touched.
                    if is_home && depth == 0 && PERSONAL_FOLDERS.contains(&name.as_str()) {
                        continue;
                    }
                    let is_git = is_git(&path);
                    if (is_git || (all && depth == 0)) && seen.insert(path.clone()) {
                        let path = path.to_string_lossy().into_owned();
                        found.push(DiscoveredProject { name, path, is_git });
                    }
                    if !is_git {
                        next.push(path);
                    }
                }
            }
            level = next;
        }
    }
    // Repositories are the surer guess.
    found.sort_by_key(|p| !p.is_git);
    found.truncate(MAX_PROJECTS);
    found.sort_by_cached_key(|p| (p.name.to_lowercase(), p.path.clone()));
    found
}

/// Names and paths of the directories that may be of interest, by name.
fn subdirectories(dir: &Path, follow_links: bool) -> io::Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)?.flatten() {
        // Other names could not be sent back by the client.
        let Ok(name) = entry.file_name().into_string() else { continue };
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        let is_dir = match entry.file_type() {
            Ok(kind) if kind.is_symlink() => follow_links && entry.path().is_dir(),
            Ok(kind) => kind.is_dir(),
            Err(_) => false,
        };
        if is_dir {
            found.push((name, entry.path()));
        }
    }
    found.sort_by_cached_key(|(name, _)| (name.to_lowercase(), name.clone()));
    Ok(found)
}

/// A worktree has a `.git` file rather than a directory.
fn is_git(dir: &Path) -> bool {
    dir.join(".git").exists()
}

fn io_error(error: io::Error, path: &Path) -> AppError {
    match error.kind() {
        io::ErrorKind::NotFound => NodeError::NotFound(path.display().to_string()).into(),
        io::ErrorKind::PermissionDenied => {
            AppError::new(StatusCode::FORBIDDEN, format!("permission denied: {}", path.display()))
        }
        _ => AppError::bad_request(format!("{}: {error}", path.display())),
    }
}

/// Runs file system work, which may be slow, outside of the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|error| {
        tracing::error!(%error, "file system task failed");
        Err(AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error"))
    })
}
