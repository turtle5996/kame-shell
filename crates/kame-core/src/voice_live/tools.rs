//! Tool execution helpers for live voice calls.

mod automations;
pub(super) mod delegate;
pub(super) mod files;
mod lookup;
mod quotas;
mod report;
mod search;

use super::{
    catalog::*,
    dialect::{ToolCall, ToolResult},
    fast_cu, LiveContext, PendingLiveImage,
};
use crate::{
    browse,
    error::{AppError, Result as CoreResult},
    google,
    overview::{self, Names, OverviewFilter},
    project_copy, quota, remote, voice_live_log, workers, AppState,
};
use automations::{create_automation, delete_automation, list_automations};
use files::live_file;
use kame_protocol::{
    ClientEvent, ComputerControl, CreateProject, GoogleEventChange, GoogleRequest,
    SpawnWorkerRequest,
};
use search::web_search;
use serde_json::Value;
use tokio::sync::{mpsc, watch};

pub(super) use delegate::{ask_node, AiChoice};
pub(crate) use delegate::{voice_session, COMPUTER_TASK_TAG, COMPUTER_THREAD_PREFIX};
pub(crate) use lookup::plain_key;
pub(super) use lookup::{computer_node, find_node, find_project};
pub(super) use quotas::format_quotas;
pub(super) use report::{
    background_result_message, background_result_note, collect_finished_workers,
    report_worker_done,
};
use delegate::computer_task;
use lookup::default_node;
use report::describe_worker;

/// How many workers are listed when no one is asked about.
const LISTED_WORKERS: usize = 5;
/// How many of each kind the project status lists unless told otherwise.
const LISTED_ITEMS: usize = 5;
/// Room for a few lines of each kind, which all carry an id.
const MAX_STATUS_BYTES: usize = 4000;
const MAX_GOOGLE_BYTES: usize = 6000;
const SEARCH_CALLS_LIMIT: i64 = 10;
const MAX_SEARCH_CALLS_BYTES: usize = 2000;

/// Runs apart from the session: work that was asked for is not left half done
/// when the user hangs up, and the talk goes on meanwhile.
pub(super) fn start_tool(
    core: &AppState,
    call: ToolCall,
    mut ctx: LiveContext,
    finished: mpsc::UnboundedSender<(ToolCall, ToolResult, Vec<PendingLiveImage>)>,
    mut interrupt: watch::Receiver<()>,
) {
    let core = core.clone();
    tokio::spawn(async move {
        // A concurrent result must not take this action's frame.
        ctx.pending_images = Default::default();
        let result = tokio::select! {
            biased;
            _ = interrupt.changed(), if call.name == QUICK_ACTION => Err("조작이 중단됐습니다. 이전 지시를 재시도하지 마세요.".into()),
            result = run_tool(&core, &call, &ctx) => result.map_err(|error| error.message),
        };
        let images = std::mem::take(&mut *ctx.pending_images.lock().unwrap());
        let _ = finished.send((call, result, images));
    });
}

pub(super) async fn run_tool(core: &AppState, call: &ToolCall, ctx: &LiveContext) -> CoreResult<String> {
    let argument = |name: &str| {
        let value = call.arguments[name].as_str().map(str::trim).filter(|v| !v.is_empty());
        value.map(str::to_owned).ok_or_else(|| AppError::bad_request(format!("{name} is required")))
    };
    let optional = |name: &str| {
        call.arguments[name]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    match call.name.as_str() {
        ASK_NODE => {
            let choice = AiChoice::of(&optional);
            let nodes = core.store.nodes().await?;
            let node = computer_node(&nodes, ctx, optional("node").as_deref())?.name.clone();
            ask_node(core, &node, optional("project"), argument("message")?, choice).await
        }
        SPAWN_WORKER => {
            let AiChoice { ai, model, effort } = AiChoice::of(&optional);
            let mut new = SpawnWorkerRequest {
                title: optional("title"),
                prompt: argument("prompt")?,
                ai_profile_id: ai,
                model,
                effort,
                worktree_name: optional("worktree"),
                base_branch: optional("base_branch"),
                ..Default::default()
            };
            let nodes = core.store.nodes().await?;
            let wanted_project = optional("project");
            if let Some(wanted) = optional("node") {
                new.node_id = Some(find_node(&nodes, &wanted)?.id.clone());
            } else if wanted_project.is_none() {
                new.node_id = default_node(&nodes, ctx).map(|n| n.id.clone());
            }
            if let Some(wanted) = wanted_project {
                let projects = core.store.projects().await?;
                let project = find_project(&projects, new.node_id.as_deref(), &wanted)?;
                new.project_id = Some(project.id.clone());
                new.node_id.get_or_insert_with(|| project.node_id.clone());
            }
            let worker = workers::spawn(core, new).await?;
            ctx.started_workers.lock().unwrap().insert(worker.id.clone());
            let names = Names::load(core).await?;
            Ok(format!(
                "워커를 시작했습니다: {} (끝나면 결과가 자동으로 전달되니 {WORKER_STATUS}로 \
                 확인하지 않아도 됩니다)",
                describe_worker(&worker, &names, false)
            ))
        }
        WORKER_STATUS => {
            if let Some(id) = optional("id") {
                let worker = workers::find_any(core, &id).await?;
                return Ok(describe_worker(&worker, &Names::load(core).await?, true));
            }
            let mut workers = workers::list_all(core).await?;
            if workers.is_empty() {
                return Ok("워커가 없습니다.".into());
            }
            // Running ones first; they are the newest first already.
            workers.sort_by_key(|w| w.status != "running");
            workers.truncate(LISTED_WORKERS);
            let names = Names::load(core).await?;
            let lines: Vec<_> = workers.iter().map(|w| describe_worker(w, &names, false)).collect();
            Ok(kame_ai::truncate_middle(lines.join("\n"), MAX_STATUS_BYTES))
        }
        CANCEL_WORKER => {
            let worker = workers::cancel_any(core, &argument("id")?).await?;
            let names = Names::load(core).await?;
            let result = match worker.status.as_str() {
                "canceled" => "워커가 취소되었습니다",
                "running" => "취소를 요청했지만 워커가 아직 실행 중입니다",
                _ => "워커가 이미 끝나 있어 취소하지 않았습니다",
            };
            Ok(format!("{result}: {}", describe_worker(&worker, &names, false)))
        }
        PROJECT_STATUS => {
            let node = match optional("node") {
                Some(wanted) => {
                    let nodes = core.store.nodes().await?;
                    Some(find_node(&nodes, &wanted)?.id.clone())
                }
                None => None,
            };
            // Models may send a number in spite of the schema.
            let limit = match &call.arguments["limit"] {
                Value::Number(limit) => limit.as_f64().map(|limit| limit as usize),
                _ => optional("limit").and_then(|limit| limit.parse().ok()),
            };
            let filter = OverviewFilter {
                node,
                project: optional("project"),
                status: optional("status"),
                // The summary says how many more there are.
                limit: Some(usize::MAX),
            };
            let found = overview::snapshot(core, &filter).await?;
            let limit = limit.unwrap_or(LISTED_ITEMS).max(1);
            let summary = overview::format_korean_summary(&found, limit);
            Ok(kame_ai::truncate_middle(summary, MAX_STATUS_BYTES))
        }
        WEB_SEARCH => web_search(core, &argument("query")?).await,
        QUICK_ACTION => {
            let nodes = core.store.nodes().await?;
            let node = computer_node(&nodes, ctx, optional("node").as_deref())?;
            let mut states = ctx
                .quick
                .try_lock()
                .map_err(|_| AppError::conflict("이전 조작의 결과를 기다리세요."))?;
            let state = states.entry(node.id.clone()).or_default();
            let (summary, image) =
                fast_cu::quick_action(core, node, &call.arguments, state).await?;
            if let Some(image) = image {
                ctx.pending_images.lock().unwrap().push(image);
            }
            Ok(summary)
        }
        COMPUTER_CONTROL => {
            let control = match argument("action")?.as_str() {
                "steer" => ComputerControl::Steer { instruction: argument("instruction")? },
                "abort" => ComputerControl::Abort,
                "approve" => ComputerControl::Approve,
                "reject" => ComputerControl::Reject,
                _ => {
                    return Err(AppError::bad_request(
                        "action must be one of: steer, abort, approve, reject",
                    ))
                }
            };
            let nodes = core.store.nodes().await?;
            let mut node = computer_node(&nodes, ctx, optional("node").as_deref())?.id.clone();
            // With one task running, that is the one meant.
            if optional("node").is_none() && !core.computer_sessions.is_active(&node) {
                if let [only] = core.computer_sessions.nodes().as_slice() {
                    node.clone_from(only);
                }
            }
            core.computer_sessions.control(core, &node, control).map(str::to_owned)
        }
        COMPUTER_TASK => {
            computer_task(
                core,
                ctx,
                argument("goal")?,
                optional("node"),
                optional("project"),
                AiChoice::of(&optional),
            )
            .await
        }
        CREATE_PROJECT => {
            let name = argument("name")?;
            let init_git = !optional("init_git").is_some_and(|v| v.eq_ignore_ascii_case("false"))
                && call.arguments["init_git"] != false;
            create_project(core, ctx, name, optional("node"), optional("path"), init_git).await
        }
        CREATE_AUTOMATION => {
            create_automation(
                core,
                argument("name")?,
                argument("prompt")?,
                optional("cron"),
                optional("once"),
                optional("node"),
                optional("ai"),
                optional("discord").is_some_and(|v| {
                    matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes")
                }) || call.arguments["discord"] == true,
            )
            .await
        }
        LIST_AUTOMATIONS => list_automations(core).await,
        DELETE_AUTOMATION => delete_automation(core, argument("id")?).await,
        GOOGLE_LOOKUP => {
            let number = |name: &str| match &call.arguments[name] {
                Value::Number(n) => n.as_u64().and_then(|v| u32::try_from(v).ok()),
                _ => optional(name).and_then(|s| s.parse().ok()),
            };
            let request = match argument("action")?.as_str() {
                "brief" => GoogleRequest::Brief { days: number("days") },
                "events" => GoogleRequest::Events {
                    from: optional("from"),
                    to: optional("to"),
                    query: optional("query"),
                },
                "mail" => GoogleRequest::Mail { query: optional("query"), limit: number("limit") },
                "read_mail" => GoogleRequest::ReadMail { id: argument("id")? },
                "drive" => GoogleRequest::Drive {
                    query: optional("query"),
                    limit: number("limit"),
                    folder_id: None,
                    page_token: None,
                },
                "read_file" => GoogleRequest::ReadFile { id: argument("id")? },
                _ => {
                    return Err(AppError::bad_request(
                        "action must be one of: brief, events, mail, read_mail, drive, read_file",
                    ))
                }
            };
            let reply = google::ask(core, request).await?;
            Ok(kame_ai::truncate_middle(reply.text, MAX_GOOGLE_BYTES))
        }
        GOOGLE_EVENT => {
            let change = GoogleEventChange {
                title: optional("title"),
                start: optional("start"),
                end: optional("end"),
                location: optional("location"),
                description: optional("description"),
            };
            let calendar = optional("calendar");
            let request = match argument("action")?.as_str() {
                "create" => GoogleRequest::CreateEvent(change),
                "update" => GoogleRequest::UpdateEvent { id: argument("id")?, calendar, change },
                "delete" => GoogleRequest::DeleteEvent { id: argument("id")?, calendar },
                _ => {
                    return Err(AppError::bad_request(
                        "action must be one of: create, update, delete",
                    ))
                }
            };
            Ok(google::ask(core, request).await?.text)
        }
        GOOGLE_MAIL => {
            let action = argument("action")?;
            let (starred, unread, archive, trash) = match action.as_str() {
                "empty_trash" => {
                    return Ok(google::ask(core, GoogleRequest::EmptyMailTrash).await?.text)
                }
                "trash" => (None, None, None, Some(true)),
                "untrash" => (None, None, None, Some(false)),
                "archive" => (None, None, Some(true), None),
                "unarchive" => (None, None, Some(false), None),
                "star" => (Some(true), None, None, None),
                "unstar" => (Some(false), None, None, None),
                "read" => (None, Some(false), None, None),
                "unread" => (None, Some(true), None, None),
                _ => {
                    return Err(AppError::bad_request(
                        "action must be one of: trash, untrash, empty_trash, archive, unarchive, star, unstar, read, unread",
                    ))
                }
            };
            let ids: Vec<String> = argument("id")?
                .split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect();
            if ids.is_empty() {
                return Err(AppError::bad_request("id is required"));
            }
            let id = String::new();
            let request = GoogleRequest::ModifyMail { id, ids, starred, unread, archive, trash };
            Ok(google::ask(core, request).await?.text)
        }
        LIVE_FILE => live_file(core, call, ctx).await,
        SEARCH_CALLS => {
            let query = argument("query")?;
            let found = voice_live_log::search_transcript(
                &core.store.db,
                &query,
                SEARCH_CALLS_LIMIT,
                MAX_SEARCH_CALLS_BYTES,
            )
            .await?;
            if found.is_empty() {
                Ok(format!("'{query}'에 대한 과거 통화 기록을 찾지 못했습니다."))
            } else {
                Ok(found)
            }
        }
        CLI_QUOTA => {
            let nodes = core.store.nodes().await?;
            let node = computer_node(&nodes, ctx, optional("node").as_deref())?;
            let refresh = optional("refresh")
                .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes"));
            let response = match remote::of(core, &node.id).await? {
                Some(remote) => remote.quotas(refresh).await?,
                None => quota::local(core, refresh).await?,
            };
            Ok(format_quotas(&node.name, &response))
        }
        other => Err(AppError::bad_request(format!("there is no tool `{other}`"))),
    }
}

pub(super) async fn create_project(
    core: &AppState,
    ctx: &LiveContext,
    name: String,
    node_name: Option<String>,
    path: Option<String>,
    init_git: bool,
) -> CoreResult<String> {
    // The name becomes a folder of its own.
    if name.contains(['/', '\\']) || name.contains("..") || name == "." {
        return Err(AppError::bad_request(format!("`{name}` cannot be a project name")));
    }
    let nodes = core.store.nodes().await?;
    let node = computer_node(&nodes, ctx, node_name.as_deref())?;
    let root_path = match path {
        Some(path) => path,
        None => match remote::of(core, &node.id).await? {
            // Only that machine knows which of these it has.
            Some(remote) => {
                let mut parent = "~/projects";
                for dir in ["~/pj", "~/projects", "~/Projects"] {
                    if remote.browse(dir).await.is_ok() {
                        parent = dir;
                        break;
                    }
                }
                format!("{parent}/{name}")
            }
            None => project_copy::projects_dir()?.join(&name).to_string_lossy().into_owned(),
        },
    };
    let new = CreateProject {
        name,
        root_path,
        node_id: Some(node.id.clone()),
        kind: None,
        default_branch: None,
        default_ai_profile_id: None,
        create_dir: true,
        init_git,
    };
    let project = browse::create_project(core, new).await?;
    core.emit(ClientEvent::ProjectsUpdated {});
    Ok(format!(
        "{} 프로젝트를 만들었습니다 (노드 {}, 경로 {}).",
        project.name, node.name, project.root_path
    ))
}
