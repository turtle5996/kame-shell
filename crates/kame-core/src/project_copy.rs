//! Copies the repository of a project to another server, so that a branch can be
//! made there as well. The history passes through this server as a git bundle:
//! the other one needs no access to where the project was cloned from.

use crate::{
    browse,
    error::{AppError, Result},
    remote::{self, Remote},
    store::non_empty,
    AppState, Core,
};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path as UrlPath, Query, State},
    http::{header, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use kame_node::paths::{expand_home, home_dir};
use kame_protocol::*;
use reqwest::Method;
use std::{path::PathBuf, time::Duration};

/// The largest history that is copied; it is held in memory on its way.
const MAX_BUNDLE_BYTES: u64 = 512 * 1024 * 1024;
/// Enough for the largest one over a slow link.
const TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Where the project was cloned from, as the server with the files knows it.
const ORIGIN_HEADER: &str = "x-kame-origin";
const REPO_HEADER: &str = "x-kame-repo";

pub fn routes() -> Router<AppState> {
    let limit = DefaultBodyLimit::max(MAX_BUNDLE_BYTES as usize);
    Router::new()
        .route("/projects/{id}/copy", post(copy))
        .route("/projects/{id}/bundle", get(bundle))
        .route("/projects/receive", post(receive).layer(limit))
}

async fn copy(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<CopyProject>,
) -> Result<(StatusCode, Json<Project>)> {
    let source = core.store.project(&id).await?;
    if source.kind != ProjectKind::Git {
        return Err(AppError::bad_request("git 프로젝트만 다른 서버로 복사할 수 있습니다."));
    }
    // A client that goes away must not leave it half done.
    let task = tokio::spawn(async move { copy_to(&core, source, body).await });
    Ok((StatusCode::CREATED, Json(task.await.map_err(AppError::internal)??)))
}

async fn copy_to(core: &Core, source: Project, to: CopyProject) -> Result<Project> {
    // Such as after an attempt whose branch could not be made.
    let known = core.repo_ids.fill(core.store.projects().await?);
    let wanted = known.iter().find(|p| p.id == source.id).and_then(|p| p.repo_id.clone());
    let same = |p: &&Project| p.node_id == to.node_id && wanted.is_some() && p.repo_id == wanted;
    if let Some(copy) = known.iter().find(same) {
        return Ok(copy.clone());
    }
    let target = remote::of(core, &to.node_id).await?;
    let from = remote::of(core, &source.node_id).await?;
    let (bytes, origin, repo_id) = match &from {
        Some(from) => fetch(core, from, &source).await?,
        None => pack(&source).await?,
    };
    let query = ReceiveProject {
        name: source.name.clone(),
        repo_id,
        branch: source.default_branch.clone(),
        origin,
        parent: to.parent,
    };
    let there = match &target {
        Some(target) => {
            let request = target
                .request(Method::POST, "/projects/receive")
                .query(&query)
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(bytes)
                .timeout(TIMEOUT);
            target.decode::<Project>(target.send(request).await?)?
        }
        None => return unpack(core, query, bytes).await,
    };
    register(core, to.node_id, there).await
}

/// Adds a project whose files are in place, or finds the one that is there already.
async fn register(core: &Core, node_id: String, found: Project) -> Result<Project> {
    let new = CreateProject {
        name: found.name,
        root_path: found.root_path.clone(),
        node_id: Some(node_id.clone()),
        kind: Some(ProjectKind::Git),
        default_branch: found.default_branch,
        ..Default::default()
    };
    let mut project = match browse::create_project(core, new).await {
        Err(error) if error.status == StatusCode::CONFLICT => {
            let known = core.store.projects().await?.into_iter();
            let mut same = known.filter(|p| p.node_id == node_id);
            same.find(|p| p.root_path == found.root_path).ok_or(error)?
        }
        result => result?,
    };
    if let Some(id) = found.repo_id {
        core.repo_ids.set(&project.id, id.clone());
        project.repo_id = Some(id);
    }
    core.emit(ClientEvent::ProjectsUpdated {});
    Ok(project)
}

// ---- the server that has the files ----

type Packed = (Bytes, Option<String>, String);

async fn pack(project: &Project) -> Result<Packed> {
    let root = project.root_path.as_ref();
    let repo_id = kame_node::repo_id(root).await?.ok_or_else(no_commits)?;
    let bytes = kame_node::bundle(root, MAX_BUNDLE_BYTES).await?;
    Ok((bytes.into(), kame_node::origin_url(root).await?, repo_id))
}

fn no_commits() -> AppError {
    AppError::bad_request("저장소에 커밋이 하나 이상 있어야 다른 서버로 복사할 수 있습니다.")
}

async fn bundle(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
) -> Result<impl IntoResponse> {
    let project = core.store.project(&id).await?;
    if project.node_id != core.local_node_id {
        return Err(AppError::bad_request("the project is on a different node"));
    }
    let (bytes, origin, repo_id) = pack(&project).await?;
    let mut headers = header::HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "application/octet-stream".parse().unwrap());
    headers.insert(REPO_HEADER, repo_id.parse().map_err(AppError::internal)?);
    if let Some(origin) = origin.and_then(|url| url.parse().ok()) {
        headers.insert(ORIGIN_HEADER, origin);
    }
    Ok((headers, bytes))
}

async fn fetch(core: &Core, from: &Remote, project: &Project) -> Result<Packed> {
    let id = from.own_project_id(core, project).await?;
    let request = from.request(Method::GET, &format!("/projects/{id}/bundle")).timeout(TIMEOUT);
    let (headers, bytes) = from.fetch(request, MAX_BUNDLE_BYTES as usize).await?;
    let text = |name| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let repo_id = text(REPO_HEADER).ok_or_else(|| from.unrecognized())?;
    Ok((bytes.into(), text(ORIGIN_HEADER), repo_id))
}

// ---- the server that gets them ----

async fn receive(
    State(core): State<AppState>,
    Query(query): Query<ReceiveProject>,
    body: Bytes,
) -> Result<(StatusCode, Json<Project>)> {
    let task = tokio::spawn(async move { unpack(&core, query, body).await });
    Ok((StatusCode::CREATED, Json(task.await.map_err(AppError::internal)??)))
}

async fn unpack(core: &Core, new: ReceiveProject, bytes: Bytes) -> Result<Project> {
    let parent = match non_empty(new.parent) {
        Some(parent) => PathBuf::from(expand_home(parent.trim())),
        None => projects_dir()?,
    };
    let shown = parent.to_str().ok_or_else(|| AppError::internal("the path is not UTF-8"))?;
    browse::create_dir(shown).await?;
    let branch = new.branch.as_deref();
    let origin = new.origin.as_deref();
    let path =
        kame_node::unbundle(&parent, &new.name, &new.repo_id, branch, origin, &bytes).await?;
    let root_path = path.to_str().ok_or_else(|| AppError::internal("the path is not UTF-8"))?;
    let found = Project {
        id: String::new(),
        node_id: core.local_node_id.clone(),
        name: new.name,
        root_path: root_path.to_owned(),
        kind: ProjectKind::Git,
        default_branch: None,
        default_ai_profile_id: None,
        created_at: String::new(),
        repo_id: Some(new.repo_id),
    };
    register(core, core.local_node_id.clone(), found).await
}

/// Where this user keeps projects, by the same names that are searched for them.
pub(crate) fn projects_dir() -> Result<PathBuf> {
    let home = home_dir().ok_or_else(|| AppError::internal("there is no home directory"))?;
    let used = ["pj", "projects", "Projects"].map(|name| home.join(name));
    Ok(used.iter().find(|dir| dir.is_dir()).unwrap_or(&used[1]).clone())
}
