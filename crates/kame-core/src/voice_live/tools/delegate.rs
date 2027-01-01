//! Handing requests to the chats of AIs.

use super::{computer_node, find_node, find_project, lookup::resolve_computer_use_ai};
use crate::{
    chat,
    error::{AppError, Result as CoreResult},
    voice_live::{fast_cu, LiveContext, MAX_ANSWER_BYTES},
    workers, AppState, Core,
};
use kame_protocol::{Node, Project, SwitchModel};
use std::time::Duration;
use tokio::time::timeout;

/// The user waits in silence for a tool. What takes longer goes on in its chat.
const TOOL_TIMEOUT: Duration = Duration::from_secs(180);
/// Computer tasks acknowledge immediately and run in the background, so they
/// do not hold up the call and can take longer than synchronous tools.
const COMPUTER_TASK_TIMEOUT: Duration = Duration::from_secs(300);
pub(in crate::voice_live) const SESSION_SOURCE: &str = "voice";
/// Opens what a computer task asks of an AI in its chat.
pub(crate) const COMPUTER_TASK_TAG: &str = "[라이브 음성 컴퓨터 작업]";
/// The chats of computer tasks, one for each node and project.
pub(crate) const COMPUTER_THREAD_PREFIX: &str = "voice:cu:";

/// Which AI is to do something and how, as far as the user said so.
#[derive(Default)]
pub(in crate::voice_live) struct AiChoice {
    pub(in crate::voice_live) ai: Option<String>,
    pub(in crate::voice_live) model: Option<String>,
    pub(in crate::voice_live) effort: Option<String>,
}

impl AiChoice {
    pub(in crate::voice_live) fn of(optional: &impl Fn(&str) -> Option<String>) -> Self {
        Self {
            ai: optional("ai"),
            model: optional("model"),
            effort: optional("effort").map(|effort| effort.to_lowercase()),
        }
    }
}

/// The voice chat of a project, or else of a node, with the given AI or its main one.
pub(crate) async fn voice_session(
    core: &Core,
    node: &Node,
    project: Option<&Project>,
    ai: Option<String>,
) -> CoreResult<kame_protocol::Session> {
    let ai = ai
        .or_else(|| project.and_then(|p| p.default_ai_profile_id.clone()))
        .or_else(|| node.primary_ai_profile_id.clone())
        .ok_or_else(|| AppError::conflict(format!("{} has no primary AI", node.name)))?;
    let thread = match project {
        Some(project) => format!("voice:{}:{}", node.id, project.id),
        None => format!("voice:{}", node.id),
    };
    let project_id = project.map(|p| p.id.as_str());
    core.store.thread_session_in_project(SESSION_SOURCE, &thread, &node.id, &ai, project_id).await
}

/// Continues the voice chat with a node's main AI, or with the matching project's chat when
/// `project_name` is given so the request shows up inside that project in the UI.
pub(in crate::voice_live) async fn ask_node(
    core: &AppState,
    name: &str,
    project_name: Option<String>,
    message: String,
    choice: AiChoice,
) -> CoreResult<String> {
    let nodes = core.store.nodes().await?;
    let requested_node = find_node(&nodes, name)?;
    let (node, project) = if let Some(wanted) = project_name {
        let projects = core.store.projects().await?;
        let project = find_project(&projects, Some(&requested_node.id), &wanted)?.clone();
        let node = nodes.iter().find(|n| n.id == project.node_id).unwrap_or(requested_node);
        (node, Some(project))
    } else {
        (requested_node, None)
    };
    let ai = match choice.ai.as_deref() {
        Some(wanted) => {
            Some(workers::pick_ai(node, &core.store.profiles().await?, Some(wanted))?.id.clone())
        }
        None => None,
    };
    let session = voice_session(core, node, project.as_ref(), ai).await?;
    if choice.model.is_some() || choice.effort.is_some() {
        let change =
            SwitchModel { ai_profile_id: None, model: choice.model, effort: choice.effort };
        core.store.switch_model(&session.id, change).await?;
    }
    let reply = chat::send(core.clone(), session.id, message, Vec::new());
    let Ok(reply) = timeout(TOOL_TIMEOUT, reply).await else {
        let where_text = match &project {
            Some(project) => format!("{} 프로젝트의 채팅", project.name),
            None => "그 노드의 채팅".into(),
        };
        return Ok(format!(
            "{}에서 아직 작업 중입니다. 답은 나중에 {where_text}에서 볼 수 있습니다.",
            node.name
        ));
    };
    let answer = reply?.assistant_message.content;
    if kame_ai::is_blank(&answer) {
        return Err(AppError::bad_request(format!("{} sent an empty reply", node.name)));
    }
    Ok(kame_ai::truncate_middle(answer, MAX_ANSWER_BYTES))
}

/// Runs a computer-use / browser / CLI task in a separate thread session so screenshots never
/// enter the live voice call context. Node priority: spoken `node_name` -> active UI node ->
/// main host -> first node.
pub(in crate::voice_live) async fn computer_task(
    core: &AppState,
    ctx: &LiveContext,
    goal: String,
    node_name: Option<String>,
    project_name: Option<String>,
    choice: AiChoice,
) -> CoreResult<String> {
    let nodes = core.store.nodes().await?;
    let node = computer_node(&nodes, ctx, node_name.as_deref())?;
    let model_override = choice.model.as_deref();
    let setting = |value: &'_ Option<String>| {
        value.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
    };
    // A model of another provider asked for by name needs that provider's CLI.
    let saved_ai = setting(&ctx.computer_use_ai);
    if choice.ai.as_ref().or(saved_ai.as_ref()).is_some_and(|ai| ai == fast_cu::DIRECT_AI)
        && model_override.is_none_or(|m| {
            let m = m.to_lowercase();
            m.contains("gemini") || m.contains("flash")
        })
    {
        // A second loop would fight the first one for the mouse.
        if core.computer_sessions.steer(&node.id, &goal) {
            return Ok("진행 중인 작업에 새 지시를 바로 반영했습니다.".into());
        }
        let saved = setting(&ctx.computer_use_model)
            .filter(|_| saved_ai.as_deref() == Some(fast_cu::DIRECT_AI));
        let model = model_override.or(saved.as_deref());
        let task = fast_cu::run_task(core, &node.id, model, &goal);
        return timeout(COMPUTER_TASK_TIMEOUT, task)
            .await
            .map_err(|_| AppError::bad_request("computer task timed out"))?;
    }

    let projects = core.store.projects().await?;
    let project = if let Some(wanted) = project_name.as_deref() {
        Some(find_project(&projects, Some(&node.id), wanted)?.clone())
    } else {
        ctx.active_project_id
            .as_deref()
            .and_then(|id| projects.iter().find(|p| p.id == id && p.node_id == node.id))
            .cloned()
    };

    let profiles = core.store.profiles().await?;
    let usual = resolve_computer_use_ai(&profiles, node, project.as_ref(), saved_ai.as_deref());
    // The saved model is one of the usual AI, which another one may not have.
    let (ai, saved_model) = match choice.ai.as_deref().filter(|ai| *ai != fast_cu::DIRECT_AI) {
        Some(wanted) => {
            let ai = workers::pick_ai(node, &profiles, Some(wanted))?.id.clone();
            let same = usual.as_ref() == Some(&ai)
                && saved_ai.as_deref() != Some(fast_cu::DIRECT_AI);
            (ai, setting(&ctx.computer_use_model).filter(|_| same))
        }
        None => {
            let ai = usual
                .ok_or_else(|| AppError::conflict(format!("{} has no AI configured", node.name)))?;
            // A model saved for the direct mode is not one a CLI knows.
            let direct = saved_ai.as_deref() == Some(fast_cu::DIRECT_AI);
            (ai, setting(&ctx.computer_use_model).filter(|_| !direct))
        }
    };

    let project_id = project.as_ref().map(|p| p.id.as_str());
    let thread = match project_id {
        Some(pid) => format!("{COMPUTER_THREAD_PREFIX}{}:{pid}", node.id),
        None => format!("{COMPUTER_THREAD_PREFIX}{}", node.id),
    };
    let session = core
        .store
        .thread_session_in_project(SESSION_SOURCE, &thread, &node.id, &ai, project_id)
        .await?;

    let chosen_model = model_override.or(saved_model.as_deref());
    core.store.set_session_model(&session.id, chosen_model).await?;
    let chosen_effort = choice.effort.or_else(|| setting(&ctx.computer_use_effort));
    core.store.set_session_effort(&session.id, chosen_effort.as_deref()).await?;

    let gui_note = if node.computer_use_enabled {
        "3) GUI computer_use(네이티브 앱 조작이 꼭 필요할 때만; ListWindows로 창을 먼저 확인하고 불필요한 반복 스크린샷을 피해라)."
    } else {
        "참고: 이 노드는 GUI computer_use 권한이 꺼져 있으므로 1) CLI/셸과 2) kame browser(CDP)만 사용하라."
    };
    let message = format!(
        "{COMPUTER_TASK_TAG}\n\
         실행 우선순위: 1) CLI/셸 명령 2) kame browser(CDP) {gui_note}\n\
         파괴적 작업(삭제·결제·전송)은 실행하지 말고 확인이 필요하다고 알려라.\n\
         결과는 핵심만 1~2문장으로 짧게 요약하라.\n\n\
         요청: {goal}"
    );
    let reply = chat::send(core.clone(), session.id, message, Vec::new());
    let Ok(reply) = timeout(COMPUTER_TASK_TIMEOUT, reply).await else {
        let where_text = match &project {
            Some(project) => format!("{} 프로젝트의 채팅", project.name),
            None => "컴퓨터 작업 채팅".into(),
        };
        return Ok(format!(
            "아직 작업을 진행 중입니다. 결과는 나중에 {where_text}에서 볼 수 있습니다."
        ));
    };
    let answer = reply?.assistant_message.content;
    if kame_ai::is_blank(&answer) {
        return Err(AppError::bad_request(format!("{} sent an empty reply", node.name)));
    }
    Ok(kame_ai::truncate_middle(answer, MAX_ANSWER_BYTES))
}
