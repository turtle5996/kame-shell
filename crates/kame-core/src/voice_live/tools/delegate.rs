//! Handing requests to the chats of AIs.

use super::{computer_node, find_node, find_project, lookup::resolve_computer_use_ai};
use crate::{
    chat,
    error::{AppError, Result as CoreResult},
    voice_live::{dialect::ToolCall, fast_cu, LiveContext, MAX_ANSWER_BYTES},
    workers, AppState, Core,
};
use kame_protocol::{Node, Project, Provider, SwitchModel};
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
    pub(in crate::voice_live) fn of(call: &ToolCall) -> Self {
        Self {
            ai: call.optional("ai"),
            model: call.optional("model"),
            effort: call.optional("effort").map(|effort| effort.to_lowercase()),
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
    for_call(node, reply?.assistant_message.content)
}

fn is_fast(ai: &str) -> bool {
    matches!(ai, fast_cu::DIRECT_AI | "fast_cli" | "fast_codex" | "fast_claude" | "fast_agy")
}

fn automatic(selected: Option<&str>) -> bool {
    matches!(selected, None | Some("fast_cli"))
}

fn use_fast(selected: Option<&str>) -> bool {
    selected.is_none_or(is_fast)
}

// Reject known cross-provider names, but leave custom CLI aliases to the CLI.
fn compatible(provider: Provider, model: &str) -> bool {
    use Provider::*;
    let name = model.trim().to_ascii_lowercase();
    let name = name.strip_prefix("models/").unwrap_or(&name);
    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| name.starts_with(*prefix));
    let gemini = starts(&["gemini", "flash"]) || name.contains(" flash");
    match provider {
        Google => gemini,
        CodexCli | Openai | ClaudeCli | Anthropic | AgyCli | GeminiCli => {
            if starts(&["gpt", "codex", "o1", "o3", "o4", "astra", "sol", "luna", "terra"]) {
                matches!(provider, CodexCli | Openai)
            } else if starts(&["claude", "sonnet", "opus", "haiku", "fable"]) {
                matches!(provider, ClaudeCli | Anthropic)
                    || (provider == AgyCli
                        && name.strip_prefix("claude-").is_some_and(|id| !id.is_empty()))
            } else {
                !gemini || matches!(provider, AgyCli | GeminiCli)
            }
        }
        _ => true,
    }
}

fn provider_model<'a>(
    provider: Provider,
    requested: Option<&'a str>,
    saved: Option<&'a str>,
) -> CoreResult<Option<&'a str>> {
    if let Some(model) = requested {
        if !compatible(provider, model) {
            return Err(AppError::bad_request(format!(
                "{provider}에서 {model} 모델을 사용할 수 없습니다."
            )));
        }
        return Ok(Some(model));
    }
    Ok(saved.filter(|model| compatible(provider, model)))
}

fn candidates(selected: Option<&str>, primary: Option<Provider>) -> Vec<Provider> {
    use Provider::{AgyCli, ClaudeCli, CodexCli};
    match selected {
        Some(fast_cu::DIRECT_AI) => vec![Provider::Google],
        Some("fast_codex") => vec![CodexCli],
        Some("fast_claude") => vec![ClaudeCli],
        Some("fast_agy") => vec![AgyCli],
        _ => {
            let mut order = vec![CodexCli, ClaudeCli, AgyCli];
            order.sort_by_key(|p| Some(*p) != primary);
            order
        }
    }
}

// Only a failure before the first plan is safe to replay. None resumes regular chat.
async fn try_planners<F: std::future::Future<Output = CoreResult<fast_cu::Outcome>>>(
    selected: Option<&str>,
    primary: Option<Provider>,
    mut attempt: impl FnMut(Provider) -> F,
) -> CoreResult<Option<String>> {
    let mut attempted = false;
    for provider in candidates(selected, primary) {
        match attempt(provider).await? {
            fast_cu::Outcome::Complete(answer) => return Ok(Some(answer)),
            fast_cu::Outcome::Missing => continue,
            fast_cu::Outcome::Unavailable(_) if automatic(selected) => attempted = true,
            fast_cu::Outcome::Unavailable(reason) => return Err(AppError::bad_request(reason)),
        }
    }
    if !attempted && selected.is_some() {
        return Err(AppError::bad_request(
            "메인 호스트에 선택한 빠른 CLI가 설치되어 있지 않습니다.",
        ));
    }
    Ok(None)
}

fn setting(value: &Option<String>) -> Option<String> {
    value.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

pub(in crate::voice_live) async fn warm_planner(
    core: &AppState,
    node: &Node,
    ctx: &LiveContext,
) -> CoreResult<bool> {
    let selected = ctx.computer_use_ai.as_deref();
    if !use_fast(selected) || selected == Some(fast_cu::DIRECT_AI) {
        return Ok(false);
    }
    let local = core.store.node(&core.local_node_id).await?;
    let primary = core
        .store
        .profiles()
        .await?
        .into_iter()
        .find(|p| Some(&p.id) == local.primary_ai_profile_id.as_ref())
        .map(|p| p.provider);
    Ok(fast_plan(core, node, ctx, &AiChoice::default(), primary, None).await?.is_some())
}

// A missing goal prepares the same CLI configuration without submitting a turn.
async fn fast_plan(
    core: &AppState,
    node: &Node,
    ctx: &LiveContext,
    choice: &AiChoice,
    primary: Option<Provider>,
    goal: Option<&str>,
) -> CoreResult<Option<String>> {
    let saved_ai = setting(&ctx.computer_use_ai);
    let selected = choice.ai.as_deref().or(saved_ai.as_deref());
    let model_override = choice.model.as_deref();
    let same = selected == saved_ai.as_deref();
    let saved = setting(&ctx.computer_use_model).filter(|_| same);
    let saved = saved.as_deref();
    try_planners(selected, primary, |provider| async move {
        let mut model = match provider_model(provider, model_override, saved) {
            Ok(model) => model,
            Err(e) if automatic(selected) => return Ok(fast_cu::Outcome::Unavailable(e.message)),
            Err(e) => return Err(e),
        };
        let cli = if provider == Provider::Google {
            None
        } else {
            let settings = core.store.provider_settings(provider).await?;
            let program = if settings.cli_path.is_some() {
                kame_ai::find_cli(provider, &settings).ok()
            } else {
                core.providers.detect_binary(provider)
            };
            let Some(program) = program.filter(|p| p.is_file()) else {
                return Ok(fast_cu::Outcome::Missing);
            };
            if automatic(selected) && provider == Provider::AgyCli {
                if let Some(id) = model.filter(|m| m.to_ascii_lowercase().starts_with("claude-")) {
                    let models =
                        kame_ai::list_models(core.providers.as_ref(), provider, &settings).await;
                    if !models.iter().any(|m| m == id) {
                        if model_override.is_some() {
                            return Ok(fast_cu::Outcome::Unavailable(format!(
                                "agy: {id} 모델을 찾을 수 없습니다."
                            )));
                        }
                        model = None;
                    }
                }
            }
            Some(fast_cu::Config {
                provider,
                program,
                model: model.map(str::to_owned),
                effort: setting(&choice.effort)
                    .or_else(|| setting(&ctx.computer_use_effort).filter(|_| same))
                    .unwrap_or_else(|| "low".into()),
            })
        };
        if let Some(goal) = goal {
            fast_cu::run_task(core, &node.id, model, cli, goal).await
        } else if let Some(config) = cli {
            match core.fast_planners.warm(config).await {
                Ok(()) => Ok(fast_cu::Outcome::Complete(String::new())),
                Err(e) => Ok(fast_cu::Outcome::Unavailable(e.to_string())),
            }
        } else {
            Ok(fast_cu::Outcome::Missing)
        }
    })
    .await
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
    let saved_ai = setting(&ctx.computer_use_ai);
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
    let selected = choice.ai.as_deref().or(saved_ai.as_deref());
    if !automatic(selected)
        && selected.is_some_and(is_fast)
        && (!node.has_gui || !node.computer_use_enabled)
    {
        return Err(AppError::bad_request(format!(
            "{}에서 빠른 컴퓨터 제어를 사용하려면 GUI와 Computer Use 권한이 필요합니다.",
            node.name
        )));
    }
    if node.has_gui && node.computer_use_enabled && use_fast(selected) {
        if core.computer_sessions.steer(&node.id, &goal) {
            return Ok(fast_cu::STEERED.into());
        }
        let primary = nodes
            .iter()
            .find(|n| n.id == core.local_node_id)
            .and_then(|n| n.primary_ai_profile_id.as_ref())
            .and_then(|id| profiles.iter().find(|p| p.id == *id))
            .map(|p| p.provider);
        let task = fast_plan(core, node, ctx, &choice, primary, Some(&goal));
        if let Some(answer) = timeout(COMPUTER_TASK_TIMEOUT, task)
            .await
            .map_err(|_| AppError::bad_request("computer task timed out"))??
        {
            return Ok(answer);
        }
    }
    let saved_fast = saved_ai.as_deref().is_some_and(is_fast);
    let usual = resolve_computer_use_ai(
        &profiles,
        node,
        project.as_ref(),
        saved_ai.as_deref().filter(|ai| !is_fast(ai)),
    );
    // The saved model is one of the usual AI, which another one may not have.
    let (ai, saved_model) = match choice.ai.as_deref().filter(|ai| !is_fast(ai)) {
        Some(wanted) => {
            let ai = workers::pick_ai(node, &profiles, Some(wanted))?.id.clone();
            let same = usual.as_ref() == Some(&ai) && !saved_fast;
            (ai, setting(&ctx.computer_use_model).filter(|_| same))
        }
        None => {
            let ai = usual
                .ok_or_else(|| AppError::conflict(format!("{} has no AI configured", node.name)))?;
            (ai, setting(&ctx.computer_use_model).filter(|_| !saved_fast))
        }
    };

    let chosen_model = match profiles.iter().find(|p| p.id == ai) {
        Some(profile) => provider_model(profile.provider, model_override, saved_model.as_deref())?,
        None => model_override.or(saved_model.as_deref()),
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

    core.store.set_session_model(&session.id, chosen_model).await?;
    let chosen_effort =
        choice.effort.or_else(|| setting(&ctx.computer_use_effort).filter(|_| !saved_fast));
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
    for_call(node, reply?.assistant_message.content)
}

/// An answer as the model gets it.
fn for_call(node: &Node, answer: String) -> CoreResult<String> {
    if kame_ai::is_blank(&answer) {
        return Err(AppError::bad_request(format!("{} sent an empty reply", node.name)));
    }
    Ok(kame_ai::truncate_middle(answer, MAX_ANSWER_BYTES))
}

#[test]
fn planner_priority_and_explicit_choices() {
    use Provider::{AgyCli, ClaudeCli, CodexCli};
    assert_eq!(candidates(None, Some(Provider::Google)), [CodexCli, ClaudeCli, AgyCli]);
    assert_eq!(candidates(Some("fast_cli"), Some(AgyCli)), [AgyCli, CodexCli, ClaudeCli]);
    for (id, provider) in
        [("fast_agy", AgyCli), ("fast_codex", CodexCli), ("fast_claude", ClaudeCli)]
    {
        assert!(is_fast(id));
        assert_eq!(candidates(Some(id), Some(ClaudeCli)), [provider]);
    }
    assert!(is_fast("gemini_flash_direct"));
    assert!(!is_fast("codex"));
}

#[test]
fn fast_planner_is_default_even_with_active_project() {
    assert!(use_fast(None));
    for ai in ["fast_cli", "fast_agy", "fast_codex", "fast_claude", fast_cu::DIRECT_AI] {
        assert!(use_fast(Some(ai)));
    }
    assert!(!use_fast(Some("claude")));
    assert_eq!(candidates(Some(fast_cu::DIRECT_AI), None), [Provider::Google]);
}

#[test]
fn incompatible_saved_models_are_dropped_and_explicit_conflicts_fail() {
    use Provider::{AgyCli, ClaudeCli, CodexCli, Google};
    for (provider, valid, invalid) in [
        (CodexCli, "gpt-6.3-astra", "sonnet"),
        (ClaudeCli, "Claude Opus", "gemini-4-neon"),
        (AgyCli, "claude-sonnet-5-5", "sonnet"),
        (AgyCli, "gemini-4-neon", "GPT-5"),
        (Google, "models/gemini-2.5-flash", "claude-sonnet-5-6"),
    ] {
        assert_eq!(provider_model(provider, None, Some(invalid)).unwrap(), None);
        assert!(provider_model(provider, Some(invalid), Some(valid)).is_err());
        assert_eq!(provider_model(provider, Some(valid), Some(invalid)).unwrap(), Some(valid));
        assert_eq!(provider_model(provider, None, Some(valid)).unwrap(), Some(valid));
    }
    assert!(compatible(ClaudeCli, "custom-alias"));
}

#[tokio::test]
async fn auto_retries_only_unavailable_planners_then_resumes_chat() {
    use fast_cu::Outcome::{Complete, Unavailable};
    use Provider::{AgyCli, ClaudeCli, CodexCli};
    for selected in [None, Some("fast_cli")] {
        let mut tried = Vec::new();
        let answer = try_planners(selected, Some(ClaudeCli), |provider| {
            tried.push(provider);
            async move {
                Ok(if provider == CodexCli {
                    Complete("ok".into())
                } else {
                    Unavailable("offline".into())
                })
            }
        })
        .await
        .unwrap();
        assert_eq!(tried, [ClaudeCli, CodexCli]);
        assert_eq!(answer.as_deref(), Some("ok"));

        tried.clear();
        let answer = try_planners(selected, None, |provider| {
            tried.push(provider);
            async move { Ok(Unavailable("offline".into())) }
        })
        .await
        .unwrap();
        assert_eq!(tried, [CodexCli, ClaudeCli, AgyCli]);
        assert_eq!(answer, None);
    }

    for ai in ["fast_codex", fast_cu::DIRECT_AI] {
        let error = try_planners(Some(ai), None, async |_| Ok(Unavailable("offline".into())))
            .await
            .unwrap_err();
        assert_eq!(error.message, "offline");
    }
    let mut attempts = 0;
    let result = try_planners(None, None, |_| {
        attempts += 1;
        async { Err(AppError::bad_request("after first plan")) }
    })
    .await;
    assert!(result.is_err());
    assert_eq!(attempts, 1);
}
