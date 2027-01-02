//! Tool execution helpers for live voice calls.

mod automations;
pub(super) mod delegate;
pub(super) mod files;
mod google;
mod lookup;
mod quotas;
mod report;
mod search;

use super::{
    catalog::*,
    dialect::{is_yes, ToolCall, ToolResult},
    fast_cu, LiveContext, PendingLiveImage,
};
use crate::{
    browse,
    error::{AppError, Result as CoreResult},
    overview::{self, Names, OverviewFilter},
    project_copy, quota, remote, voice_live_log, workers, AppState,
};
use automations::{create_automation, delete_automation, list_automations};
use delegate::computer_task;
use files::live_file;
use kame_protocol::{ClientEvent, ComputerControl, CreateProject, SpawnWorkerRequest, SteerKind};
use lookup::default_node;
use report::describe_worker;
use search::web_search;
use serde_json::Value;
use tokio::sync::{mpsc, watch};

pub(super) use delegate::{ask_node, AiChoice};
pub(crate) use delegate::{voice_session, COMPUTER_TASK_TAG, COMPUTER_THREAD_PREFIX};
pub(crate) use lookup::plain_key;
pub(super) use lookup::{computer_node, find_node, find_project, request_target, runs_on};
pub(super) use quotas::format_quotas;
pub(super) use report::{
    background_result_message, background_result_note, collect_finished_workers, report_worker_done,
};

/// How many workers are listed when no one is asked about.
const LISTED_WORKERS: usize = 5;
/// How many of each kind the project status lists unless told otherwise.
const LISTED_ITEMS: usize = 5;
/// Room for a few lines of each kind, which all carry an id.
const MAX_STATUS_BYTES: usize = 4000;
const SEARCH_CALLS_LIMIT: i64 = 10;
const MAX_SEARCH_CALLS_BYTES: usize = 2000;
const RECENT_ABORT_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(5);

/// When the live model calls `kame_computer_control(action="steer")` after a one-shot task
/// already finished, return `(goal, node)` so `converse` can launch it on the non-blocking
/// `COMPUTER_TASK` background path instead of stalling or failing with "no active task".
pub(super) async fn steer_fallback_goal(
    core: &AppState,
    ctx: &LiveContext,
    call: &ToolCall,
) -> Option<(String, Option<String>)> {
    if call.name != COMPUTER_CONTROL {
        return None;
    }
    if call.arguments["action"].as_str().map(str::trim) != Some("steer") {
        return None;
    }
    let kind_ok = match call.optional("kind").map(|k| k.to_ascii_lowercase()).as_deref() {
        None | Some("replace" | "redirect" | "correct" | "append") => true,
        Some(_) => false,
    };
    if !kind_ok {
        return None;
    }
    let instruction = call.optional("instruction")?;
    let nodes = core.store.nodes().await.ok()?;
    let requested_node = call.optional("node");
    let mut node_id = computer_node(&nodes, ctx, requested_node.as_deref()).ok()?.id.clone();
    if requested_node.is_none() && !core.computer_sessions.is_active(&node_id) {
        if let [only] = core.computer_sessions.nodes().as_slice() {
            node_id.clone_from(only);
        }
    }
    if core.computer_sessions.is_active(&node_id)
        || core.computer_sessions.recently_aborted(&node_id, RECENT_ABORT_COOLDOWN)
    {
        return None;
    }
    Some((instruction, requested_node))
}

/// A call with its result and the images that came with it.
pub(super) type Finished = (ToolCall, ToolResult, Vec<PendingLiveImage>);

/// Runs apart from the session: work that was asked for is not left half done
/// when the user hangs up, and the talk goes on meanwhile.
pub(super) fn start_tool(
    core: &AppState,
    call: ToolCall,
    mut ctx: LiveContext,
    finished: mpsc::UnboundedSender<Finished>,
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

pub(super) async fn run_tool(
    core: &AppState,
    call: &ToolCall,
    ctx: &LiveContext,
) -> CoreResult<String> {
    match call.name.as_str() {
        ASK_NODE => {
            let choice = AiChoice::of(call);
            let nodes = core.store.nodes().await?;
            let node = computer_node(&nodes, ctx, call.optional("node").as_deref())?.name.clone();
            ask_node(core, &node, call.optional("project"), call.required("message")?, choice).await
        }
        SPAWN_WORKER => {
            let AiChoice { ai, model, effort } = AiChoice::of(call);
            let mut new = SpawnWorkerRequest {
                title: call.optional("title"),
                prompt: call.required("prompt")?,
                ai_profile_id: ai,
                model,
                effort,
                worktree_name: call.optional("worktree"),
                base_branch: call.optional("base_branch"),
                ..Default::default()
            };
            let nodes = core.store.nodes().await?;
            let wanted_project = call.optional("project");
            if let Some(wanted) = call.optional("node") {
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
            if let Some(id) = call.optional("id") {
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
            let worker = workers::cancel_any(core, &call.required("id")?).await?;
            let names = Names::load(core).await?;
            let result = match worker.status.as_str() {
                "canceled" => "워커가 취소되었습니다",
                "running" => "취소를 요청했지만 워커가 아직 실행 중입니다",
                _ => "워커가 이미 끝나 있어 취소하지 않았습니다",
            };
            Ok(format!("{result}: {}", describe_worker(&worker, &names, false)))
        }
        PROJECT_STATUS => {
            let node = match call.optional("node") {
                Some(wanted) => {
                    let nodes = core.store.nodes().await?;
                    Some(find_node(&nodes, &wanted)?.id.clone())
                }
                None => None,
            };
            // Models may send a number in spite of the schema.
            let limit = match &call.arguments["limit"] {
                Value::Number(limit) => limit.as_f64().map(|limit| limit as usize),
                _ => call.optional("limit").and_then(|limit| limit.parse().ok()),
            };
            let filter = OverviewFilter {
                node,
                project: call.optional("project"),
                status: call.optional("status"),
                // The summary says how many more there are.
                limit: Some(usize::MAX),
            };
            let found = overview::snapshot(core, &filter).await?;
            let limit = limit.unwrap_or(LISTED_ITEMS).max(1);
            let summary = overview::format_korean_summary(&found, limit);
            Ok(kame_ai::truncate_middle(summary, MAX_STATUS_BYTES))
        }
        WEB_SEARCH => web_search(core, &call.required("query")?).await,
        QUICK_ACTION => {
            let nodes = core.store.nodes().await?;
            let node = computer_node(&nodes, ctx, call.optional("node").as_deref())?;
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
            let mut control = match call.required("action")?.as_str() {
                "steer" => {
                    let kind = call
                        .optional("kind")
                        .map(|kind| serde_json::from_value::<SteerKind>(Value::String(kind)))
                        .transpose()
                        .map_err(|_| AppError::bad_request("invalid steering kind"))?;
                    ComputerControl::Steer {
                        kind,
                        approval_id: call.optional("approval_id"),
                        instruction: call.optional("instruction").unwrap_or_default(),
                    }
                }
                "abort" => ComputerControl::Abort,
                "approve" => ComputerControl::Approve { approval_id: call.optional("approval_id") },
                "reject" => ComputerControl::Reject { approval_id: call.optional("approval_id") },
                _ => {
                    return Err(AppError::bad_request(
                        "action must be one of: steer, abort, approve, reject",
                    ))
                }
            };
            let nodes = core.store.nodes().await?;
            let mut node = computer_node(&nodes, ctx, call.optional("node").as_deref())?.id.clone();
            // With one task running, that is the one meant.
            if call.optional("node").is_none() && !core.computer_sessions.is_active(&node) {
                if let [only] = core.computer_sessions.nodes().as_slice() {
                    node.clone_from(only);
                }
            }
            match &mut control {
                ComputerControl::Approve { approval_id }
                | ComputerControl::Reject { approval_id }
                | ComputerControl::Steer {
                    kind: Some(SteerKind::Approve | SteerKind::Deny),
                    approval_id,
                    ..
                } => {
                    let expired = || AppError::conflict("확인 요청 후 사용자의 답변이 필요합니다.");
                    let (id, created, _) =
                        core.computer_sessions.pending(&node).ok_or_else(expired)?;
                    if ctx.last_user.is_none_or(|heard| heard <= created)
                        || approval_id.as_ref().is_some_and(|given| given != &id)
                    {
                        return Err(expired());
                    }
                    *approval_id = Some(id);
                }
                _ => {}
            }
            let mut completion = None;
            let message = core.computer_sessions.control_with_completion(
                core,
                &node,
                control,
                &mut completion,
            )?;
            let Some(done) = completion else { return Ok(message.into()) };
            let (summary, shot) = done
                .await
                .map_err(|_| AppError::conflict("승인된 작업의 결과를 확인하지 못했습니다."))??;
            if let Some(shot) = shot {
                ctx.pending_images.lock().unwrap().push(super::PendingLiveImage {
                    mime_type: shot.mime_type,
                    data: shot.data_base64,
                    name: Some("screen".into()),
                });
            }
            Ok(summary)
        }
        COMPUTER_TASK => {
            computer_task(
                core,
                ctx,
                call.required("goal")?,
                call.optional("node"),
                call.optional("project"),
                AiChoice::of(call),
            )
            .await
        }
        CREATE_PROJECT => create_project(core, ctx, call).await,
        CREATE_AUTOMATION => create_automation(core, call).await,
        LIST_AUTOMATIONS => list_automations(core).await,
        DELETE_AUTOMATION => delete_automation(core, call.required("id")?).await,
        GOOGLE_LOOKUP => google::lookup(core, call).await,
        GOOGLE_EVENT => google::event(core, call).await,
        GOOGLE_MAIL => google::mail(core, call).await,
        LIVE_FILE => live_file(core, call, ctx).await,
        SEARCH_CALLS => {
            let query = call.required("query")?;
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
            let node = computer_node(&nodes, ctx, call.optional("node").as_deref())?;
            let refresh = call.optional("refresh").is_some_and(|v| is_yes(&v));
            let response = match remote::of(core, &node.id).await? {
                Some(remote) => remote.quotas(refresh).await?,
                None => quota::local(core, refresh).await?,
            };
            Ok(format_quotas(&node.name, &response))
        }
        other => Err(AppError::bad_request(format!("there is no tool `{other}`"))),
    }
}

async fn create_project(core: &AppState, ctx: &LiveContext, call: &ToolCall) -> CoreResult<String> {
    let name = call.required("name")?;
    let init_git = !call.optional("init_git").is_some_and(|v| v.eq_ignore_ascii_case("false"))
        && call.arguments["init_git"] != false;
    // The name becomes a folder of its own.
    if name.contains(['/', '\\']) || name.contains("..") || name == "." {
        return Err(AppError::bad_request(format!("`{name}` cannot be a project name")));
    }
    let nodes = core.store.nodes().await?;
    let node = computer_node(&nodes, ctx, call.optional("node").as_deref())?;
    let root_path = match call.optional("path") {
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
