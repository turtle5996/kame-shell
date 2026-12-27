//! What is running and waiting across all servers and projects, at a glance.

use crate::{
    chat,
    discord::shorten,
    error::{AppError, Result},
    remote::{self, Remote},
    tasks,
    voice_live::plain_key,
    workers, AppState, Core,
};
use axum::{
    extract::{Query, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use futures::future::join_all;
use kame_protocol::*;
use reqwest::Method;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 100;
const MAX_SUMMARY_CHARS: usize = 120;
const STATUSES: [&str; 6] = ["running", "all", "todo", "review", "done", "failed"];

pub fn routes() -> Router<AppState> {
    Router::new().route("/overview", get(overview))
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct OverviewFilter {
    /// Id or name of a node, or a part of its name.
    pub node: Option<String>,
    /// The same for a project.
    pub project: Option<String>,
    /// One of [`STATUSES`]. Without it: what is running and the open cards, plus
    /// what finished lately if nothing is running.
    pub status: Option<String>,
    /// Of each list.
    pub limit: Option<usize>,
}

async fn overview(
    State(core): State<AppState>,
    headers: HeaderMap,
    Query(filter): Query<OverviewFilter>,
) -> Result<Json<OverviewResponse>> {
    let peers = !headers.contains_key(workers::FORWARDED);
    Ok(Json(gather(&core, &filter, peers).await?))
}

/// Over this server and its connected peers.
pub(crate) async fn snapshot(core: &Core, filter: &OverviewFilter) -> Result<OverviewResponse> {
    gather(core, filter, true).await
}

/// A node or project as asked for: exactly if something is called that, or else
/// by a part of the name.
pub(crate) struct Wanted {
    text: String,
    key: String,
    exact: bool,
}

impl Wanted {
    pub fn new<'a>(
        text: Option<&str>,
        known: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Option<Self> {
        let text = text.map(str::trim).filter(|t| !t.is_empty())?.to_owned();
        let exact = known.into_iter().any(|(id, name)| id == text || name == text);
        Some(Self { key: plain_key(&text), text, exact })
    }

    pub fn matches(&self, id: Option<&str>, name: Option<&str>) -> bool {
        if self.exact {
            return id == Some(self.text.as_str()) || name == Some(self.text.as_str());
        }
        !self.key.is_empty() && name.is_some_and(|name| plain_key(name).contains(&self.key))
    }
}

/// Names for the ids of this server.
pub(crate) struct Names {
    pub nodes: Vec<Node>,
    pub projects: Vec<Project>,
    pub profiles: Vec<AiProfile>,
}

impl Names {
    pub async fn load(core: &Core) -> Result<Self> {
        Ok(Self {
            nodes: core.store.nodes().await?,
            projects: core.store.projects().await?,
            profiles: core.store.profiles().await?,
        })
    }

    pub fn node(&self, id: &str) -> String {
        let node = self.nodes.iter().find(|n| n.id == id);
        node.map_or_else(|| id.to_owned(), |n| n.name.clone())
    }

    pub fn project(&self, id: Option<&str>) -> Option<String> {
        let id = id?;
        self.projects.iter().find(|p| p.id == id).map(|p| p.name.clone())
    }

    fn profile(&self, id: &str) -> Option<&AiProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn ai(&self, id: &str) -> String {
        self.profile(id).map_or_else(|| id.to_owned(), |p| p.name.clone())
    }

    pub fn wanted_node(&self, text: Option<&str>) -> Option<Wanted> {
        Wanted::new(text, self.nodes.iter().map(|n| (n.id.as_str(), n.name.as_str())))
    }

    pub fn wanted_project(&self, text: Option<&str>) -> Option<Wanted> {
        Wanted::new(text, self.projects.iter().map(|p| (p.id.as_str(), p.name.as_str())))
    }

    fn session(
        &self,
        session: Session,
        project_name: Option<String>,
        started_at: Option<String>,
    ) -> OverviewSession {
        let model = session.model.or_else(|| {
            self.profile(&session.ai_profile_id).map(|p| p.model.clone()).filter(|m| !m.is_empty())
        });
        OverviewSession {
            node_name: self.node(&session.node_id),
            project_name: self.project(session.project_id.as_deref()).or(project_name),
            ai_name: self.ai(&session.ai_profile_id),
            id: session.id,
            node_id: session.node_id,
            project_id: session.project_id,
            ai_profile_id: session.ai_profile_id,
            model,
            effort: session.effort,
            source: session.source,
            started_at,
        }
    }
}

/// Marks the sessions of workers, which are listed as workers.
const WORKER_SOURCE: &str = "worker";

/// The chats this server runs or had others run.
async fn local_sessions(core: &Core, names: &Names) -> (Vec<OverviewSession>, HashSet<String>) {
    let (mut sessions, mut mirrored) = (Vec::new(), HashSet::new());
    for (id, started_at) in chat::busy_sessions(core) {
        // Also of workers, so that a peer's copy of them is not listed.
        if let Ok(Some(remote_id)) = core.store.remote_session_id(&id).await {
            mirrored.insert(remote_id);
        }
        match core.store.session(&id).await {
            Ok(session) if session.source != WORKER_SOURCE => {
                sessions.push(names.session(session, None, Some(started_at)));
            }
            _ => {}
        }
    }
    (sessions, mirrored)
}

/// The chats that run on a peer itself. Those it had another server run are
/// reported by that one. Nothing if it cannot be asked.
async fn peer_sessions(
    core: &Core,
    node: &Node,
    names: &Names,
    mirrored: &HashSet<String>,
) -> Vec<OverviewSession> {
    let Ok(remote) = Remote::open(core, node).await else { return Vec::new() };
    let get = |path: &str| {
        let request = remote.request(Method::GET, path).header(workers::FORWARDED, "1");
        remote.send(request.timeout(workers::REMOTE_TIMEOUT))
    };
    let (sessions, projects, own) = tokio::join!(get("/sessions"), get("/projects"), get("/node"));
    let (Ok(sessions), Ok(own)) = (sessions, own) else { return Vec::new() };
    let Ok(own) = serde_json::from_value::<Node>(own) else { return Vec::new() };
    let projects: Vec<Project> = projects.map(|v| remote::known(&v)).unwrap_or_default();
    let ids: HashMap<_, _> = workers::project_map(&names.projects, &node.id, &projects);
    remote::known::<Session>(&sessions)
        .into_iter()
        .filter(|s| {
            s.busy && s.node_id == own.id && s.source != WORKER_SOURCE && !mirrored.contains(&s.id)
        })
        .map(|mut session| {
            let name = session.project_id.as_ref().and_then(|id| {
                projects.iter().find(|p| &p.id == id).map(|p| p.name.clone())
            });
            if let Some(id) = session.project_id.as_ref().and_then(|id| ids.get(id)) {
                session.project_id = Some(id.clone());
            }
            session.node_id = node.id.clone();
            if !session.ai_profile_id.contains(':') {
                session.ai_profile_id = format!("{}:{}", node.id, session.ai_profile_id);
            }
            let started_at = session.busy_since.clone();
            names.session(session, name, started_at)
        })
        .collect()
}

async fn gather(core: &Core, filter: &OverviewFilter, peers: bool) -> Result<OverviewResponse> {
    let status = filter.status.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let status = status.map(str::to_ascii_lowercase);
    if let Some(status) = status.as_deref().filter(|s| !STATUSES.contains(s)) {
        let message = format!("status must be one of {}, not `{status}`", STATUSES.join(", "));
        return Err(AppError::bad_request(message));
    }
    let names = Names::load(core).await?;

    let (mut sessions, mirrored) = local_sessions(core, &names).await;
    let workers = if peers {
        let nodes = workers::reachable_peers(core).await.unwrap_or_default();
        let others = nodes.iter().map(|n| peer_sessions(core, n, &names, &mirrored));
        let (others, workers) = tokio::join!(join_all(others), workers::list_all(core));
        sessions.extend(others.into_iter().flatten());
        workers?
    } else {
        workers::list_local(&core.store).await?
    };
    sessions.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    let workers = workers
        .into_iter()
        .map(|w| OverviewWorker {
            node_name: names.node(&w.node_id),
            project_name: names.project(w.project_id.as_deref()),
            ai_name: names.ai(&w.ai_profile_id),
            summary: summary(w.error.as_deref().or(w.output.as_deref())),
            id: w.id,
            title: w.title,
            status: w.status,
            node_id: w.node_id,
            project_id: w.project_id,
            ai_profile_id: w.ai_profile_id,
            worktree_path: w.worktree_path,
            started_at: w.started_at,
            finished_at: w.finished_at,
        })
        .collect();
    let tasks = tasks::list(&core.store)
        .await?
        .into_iter()
        .map(|t| OverviewTask {
            node_name: names.node(&t.node_id),
            project_name: names.project(t.project_id.as_deref()),
            ai_name: t.ai_profile_id.as_deref().map(|id| names.ai(id)),
            summary: summary(t.summary.as_deref()),
            id: t.id,
            title: t.title,
            status: t.status.as_str().to_owned(),
            node_id: t.node_id,
            project_id: t.project_id,
            ai_profile_id: t.ai_profile_id,
            started_at: t.started_at,
            finished_at: t.finished_at,
        })
        .collect();
    let nodes = names
        .nodes
        .iter()
        .map(|n| OverviewNode {
            id: n.id.clone(),
            name: n.name.clone(),
            status: n.mode.as_str().to_owned(),
            is_main_host: n.is_main_host,
        })
        .collect();
    let all = OverviewResponse { nodes, active_sessions: sessions, workers, tasks };
    let node = names.wanted_node(filter.node.as_deref());
    let project = names.wanted_project(filter.project.as_deref());
    let limit = filter.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    Ok(select(all, node.as_ref(), project.as_ref(), status.as_deref(), limit))
}

fn summary(text: Option<&str>) -> Option<String> {
    let text = text.map(str::trim).filter(|t| !t.is_empty())?;
    Some(shorten(text, MAX_SUMMARY_CHARS))
}

/// Whether a worker or card of this status belongs to what was asked for. A
/// canceled worker counts as failed, as its card does.
pub(crate) fn status_matches(wanted: &str, status: &str) -> bool {
    wanted == "all" || wanted == status || (wanted == "failed" && status == "canceled")
}

/// Keeps what was asked for.
fn select(
    mut all: OverviewResponse,
    node: Option<&Wanted>,
    project: Option<&Wanted>,
    status: Option<&str>,
    limit: usize,
) -> OverviewResponse {
    let on = |node_id: &str, node_name: &str, id: &Option<String>, name: &Option<String>| {
        node.is_none_or(|w| w.matches(Some(node_id), Some(node_name)))
            && project.is_none_or(|w| w.matches(id.as_deref(), name.as_deref()))
    };
    all.nodes.retain(|n| node.is_none_or(|w| w.matches(Some(&n.id), Some(&n.name))));
    all.active_sessions
        .retain(|s| on(&s.node_id, &s.node_name, &s.project_id, &s.project_name));
    all.workers.retain(|w| on(&w.node_id, &w.node_name, &w.project_id, &w.project_name));
    all.tasks.retain(|t| on(&t.node_id, &t.node_name, &t.project_id, &t.project_name));

    // Running ones first, then the newest.
    all.workers.sort_by(|a, b| {
        (b.status == "running", &b.started_at).cmp(&(a.status == "running", &a.started_at))
    });
    match status {
        Some(wanted) => {
            if !matches!(wanted, "running" | "all") {
                all.active_sessions.clear();
            }
            all.workers.retain(|w| status_matches(wanted, &w.status));
            all.tasks.retain(|t| status_matches(wanted, &t.status));
        }
        None => {
            let idle = all.active_sessions.is_empty()
                && all.workers.iter().all(|w| w.status != "running");
            all.workers.retain(|w| idle || w.status == "running");
            all.tasks.retain(|t| matches!(t.status.as_str(), "todo" | "running" | "review"));
        }
    }
    all.active_sessions.truncate(limit);
    all.workers.truncate(limit);
    all.tasks.truncate(limit);
    all
}

/// How long something has run, or ran until `finished_at`.
pub(crate) fn elapsed(
    started_at: &str,
    finished_at: Option<&str>,
    now: DateTime<Utc>,
) -> Option<String> {
    let parse = |at: &str| DateTime::parse_from_rfc3339(at).ok().map(|t| t.with_timezone(&Utc));
    let end = match finished_at {
        Some(at) => parse(at)?,
        None => now,
    };
    let seconds = (end - parse(started_at)?).num_seconds().max(0);
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60);
    Some(match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds}초"),
        (0, 0, _) => format!("{minutes}분"),
        (0, ..) => format!("{hours}시간 {minutes}분"),
        _ => format!("{days}일 {hours}시간"),
    })
}

fn place(node: &str, project: &Option<String>) -> String {
    match project {
        Some(project) => format!("{node}/{project}"),
        None => node.to_owned(),
    }
}

fn status_label(status: &str) -> &str {
    match status {
        "todo" => "할 일",
        "running" => "실행 중",
        "review" => "검토",
        "done" => "완료",
        "failed" => "실패",
        "canceled" => "취소",
        other => other,
    }
}

fn section(lines: &mut Vec<String>, title: &str, rows: Vec<String>, limit: usize) {
    if rows.is_empty() {
        return;
    }
    let count = rows.len();
    lines.push(format!("[{title} {count}건]"));
    lines.extend(rows.into_iter().take(limit).map(|row| format!("- {row}")));
    if count > limit {
        lines.push(format!("- 외 {}건", count - limit));
    }
}

/// Short enough to be read out, with at most `limit` lines of each kind.
pub(crate) fn format_korean_summary(overview: &OverviewResponse, limit: usize) -> String {
    let now = Utc::now();
    let worker = |w: &OverviewWorker| {
        let mut about = vec![place(&w.node_name, &w.project_name), w.ai_name.clone()];
        let time = elapsed(&w.started_at, w.finished_at.as_deref(), now);
        about.extend(time.map(|t| match w.finished_at {
            Some(_) => format!("{t} 걸림"),
            None => format!("{t} 경과"),
        }));
        about.push(format!("ID {}", w.id));
        let mut line = format!("{} ({})", w.title, about.join(", "));
        if w.status != "running" {
            line = format!("[{}] {line}", status_label(&w.status));
            if let Some(summary) = &w.summary {
                line = format!("{line}: {summary}");
            }
        }
        line
    };
    let (running, finished): (Vec<_>, Vec<_>) =
        overview.workers.iter().partition(|w| w.status == "running");
    let sessions = overview.active_sessions.iter().map(|s| {
        let source = match s.source.as_str() {
            "voice" => "음성",
            "ui" => "채팅",
            "remote" => "원격",
            other => other,
        };
        let ai = match &s.model {
            Some(model) => format!("{} {model}", s.ai_name),
            None => s.ai_name.clone(),
        };
        let mut about = vec![ai];
        let time = s.started_at.as_deref().and_then(|at| elapsed(at, None, now));
        about.extend(time.map(|t| format!("{t} 경과")));
        about.push(format!("ID {}", s.id));
        format!("{source} {} ({})", place(&s.node_name, &s.project_name), about.join(", "))
    });
    // A worker's card says nothing more than the worker.
    let tasks = overview.tasks.iter().filter(|t| overview.workers.iter().all(|w| w.id != t.id));
    let tasks = tasks.map(|t| {
        let mut about = vec![place(&t.node_name, &t.project_name)];
        about.extend(t.ai_name.clone());
        about.push(format!("ID {}", t.id));
        format!("[{}] {} ({})", status_label(&t.status), t.title, about.join(", "))
    });

    let mut lines = Vec::new();
    section(&mut lines, "실행 중 워커", running.into_iter().map(worker).collect(), limit);
    section(&mut lines, "진행 중 대화", sessions.collect(), limit);
    section(&mut lines, "작업 보드", tasks.collect(), limit);
    section(&mut lines, "끝난 워커", finished.into_iter().map(worker).collect(), limit);
    if lines.is_empty() {
        return "조건에 맞는 실행 중이거나 등록된 작업이 없습니다.".into();
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worker(id: &str, node: &str, project: Option<&str>, status: &str) -> OverviewWorker {
        OverviewWorker {
            id: id.into(),
            title: format!("title {id}"),
            status: status.into(),
            node_id: node.to_lowercase(),
            node_name: node.into(),
            project_name: project.map(Into::into),
            project_id: project.map(|p| format!("id-{p}")),
            ai_name: "Claude".into(),
            started_at: "2026-01-01T00:00:00Z".into(),
            ..Default::default()
        }
    }

    fn task(id: &str, status: &str) -> OverviewTask {
        OverviewTask {
            id: id.into(),
            title: format!("card {id}"),
            status: status.into(),
            node_name: "Turtle Server".into(),
            node_id: "turtle server".into(),
            ..Default::default()
        }
    }

    fn sample() -> OverviewResponse {
        OverviewResponse {
            workers: vec![
                worker("done", "MacBook", Some("kame-shell"), "done"),
                worker("run", "Turtle Server", Some("kame-shell"), "running"),
                worker("stop", "MacBook", None, "canceled"),
            ],
            tasks: vec![task("run", "running"), task("t", "todo"), task("f", "failed")],
            ..Default::default()
        }
    }

    fn ids(overview: &OverviewResponse) -> (Vec<&str>, Vec<&str>) {
        (
            overview.workers.iter().map(|w| w.id.as_str()).collect(),
            overview.tasks.iter().map(|t| t.id.as_str()).collect(),
        )
    }

    #[test]
    fn filters_by_node_project_and_status() {
        let by = |node, project, status| {
            let node = Wanted::new(node, [("macbook", "MacBook")]);
            let project = Wanted::new(project, []);
            select(sample(), node.as_ref(), project.as_ref(), status, 20)
        };
        assert_eq!(ids(&by(None, None, None)), (vec!["run"], vec!["run", "t"]));
        assert_eq!(ids(&by(None, None, Some("failed"))), (vec!["stop"], vec!["f"]));
        assert_eq!(ids(&by(None, None, Some("todo"))), (vec![], vec!["t"]));
        assert_eq!(ids(&by(Some("turtle-server"), None, Some("all"))).0, ["run"]);
        assert_eq!(ids(&by(None, Some("Kame Shell"), Some("all"))).0, ["run", "done"]);
        // Nothing runs on the MacBook, so what finished there is shown.
        assert_eq!(ids(&by(Some("macbook"), None, None)).0, ["done", "stop"]);
        assert_eq!(select(sample(), None, None, Some("all"), 1).workers.len(), 1);
    }

    #[test]
    fn an_exact_name_is_not_widened() {
        let wanted = Wanted::new(Some("mac"), [("mac", "mac"), ("mac2", "mac2")]).unwrap();
        assert!(wanted.matches(Some("mac"), Some("mac")));
        assert!(!wanted.matches(Some("mac2"), Some("mac2")));
    }

    #[test]
    fn summary_lists_each_thing_once() {
        let text = format_korean_summary(&sample(), 1);
        assert!(text.starts_with("[실행 중 워커 1건]\n- title run (Turtle Server/kame-shell, Claude, "));
        assert!(text.contains("[작업 보드 2건]\n- [할 일] card t"), "{text}");
        assert!(text.contains("- 외 1건"), "{text}");
        assert!(text.contains("[끝난 워커 2건]\n- [완료] title done"), "{text}");
        assert!(!text.contains("card run"), "{text}");
        assert!(format_korean_summary(&OverviewResponse::default(), 5).contains("없습니다"));
    }

    #[test]
    fn elapsed_time_is_read_in_korean() {
        let now = "2026-01-02T02:05:00Z".parse().unwrap();
        let from = |at| elapsed(at, None, now).unwrap();
        assert_eq!(from("2026-01-02T02:04:30Z"), "30초");
        assert_eq!(from("2026-01-02T00:00:00Z"), "2시간 5분");
        assert_eq!(from("2026-01-01T00:00:00Z"), "1일 2시간");
        assert_eq!(elapsed("bad", None, now), None);
    }
}
