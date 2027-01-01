//! Web search with an AI CLI.

use crate::{
    error::{AppError, Result as CoreResult},
    Core,
};
use kame_protocol::{BackendType, ChatMessage, ChatRequest, Role, StreamEvent};
use std::time::Duration;
use tokio::{sync::mpsc, time::timeout};

const SEARCH_TIMEOUT: Duration = Duration::from_secs(60);
const SEARCH_SYSTEM: &str =
    "반드시 웹 검색을 사용해 최신·정확한 정보를 찾아라. 스니펫만으로 부족하면 원문 페이지를 \
     직접 확인해라. 사실·수치·날짜·고유명사·출처명을 정확히 포함해 한국어로 충실하게 답하되, \
     서론·마크다운·후속 질문은 빼라. 확인되지 않은 내용은 추측하지 말고 없다고 말해라.";
/// Web search results carry Korean UTF-8 (3 bytes/char), so give them more room than short tool summaries.
const MAX_SEARCH_ANSWER_BYTES: usize = 4000;
const SEARCH_ALLOWED_TOOLS: [&str; 2] = ["WebSearch", "WebFetch"];

/// Runs a one-shot web search through this node's AI CLI without touching any chat thread.
pub(in crate::voice_live) async fn web_search(core: &Core, query: &str) -> CoreResult<String> {
    let nodes = core.store.nodes().await?;
    let node = nodes
        .iter()
        .find(|n| n.is_main_host)
        .or_else(|| nodes.first())
        .ok_or_else(|| AppError::bad_request("no local node is configured for web search"))?;
    let profiles = core.store.profiles().await?;
    let own: Vec<_> = profiles
        .iter()
        .filter(|p| p.default_node_id.as_ref().map_or(node.is_main_host, |id| *id == node.id))
        .collect();
    let profile = own
        .iter()
        .copied()
        .find(|p| Some(&p.id) == node.primary_ai_profile_id.as_ref())
        .or_else(|| own.iter().copied().find(|p| p.backend_type == BackendType::Cli))
        .or_else(|| own.first().copied())
        .ok_or_else(|| AppError::bad_request(format!("{} has no AI configured for web search", node.name)))?;
    let mut profile = profile.clone();
    let mut saved = core.store.provider_settings(profile.provider).await?;
    profile.model = kame_ai::effective_model(&profile, &saved);
    if profile.backend_type == BackendType::Cli {
        saved.child_env = core.cli_env();
        saved.permission_mode = core.store.permission_mode(&profile.id).await?;
        for tool in SEARCH_ALLOWED_TOOLS {
            if !saved.allowed_tools.iter().any(|t| t == tool) {
                saved.allowed_tools.push(tool.to_owned());
            }
        }
    }
    let provider = core
        .providers
        .create(&profile, &saved)
        .map_err(|e| AppError::bad_request(format!("web search failed: {e:#}")))?;
    let request = ChatRequest {
        model: profile.model.clone(),
        system: Some(SEARCH_SYSTEM.into()),
        messages: vec![ChatMessage { role: Role::User, content: query.to_owned() }],
        working_dir: None,
        max_output_tokens: None,
        effort: None,
        cli_session_id: None,
    };
    let (tx, mut rx) = mpsc::channel(64);
    let mut reply = String::new();
    let mut denied: Vec<String> = Vec::new();
    let collect = async {
        while let Some(event) = rx.recv().await {
            match event {
                StreamEvent::Delta { text } => reply.push_str(&text),
                StreamEvent::Denied { tools } => {
                    for tool in tools {
                        if !denied.contains(&tool) {
                            denied.push(tool);
                        }
                    }
                }
                _ => {}
            }
        }
    };
    let run = async {
        let (result, ()) = tokio::join!(provider.stream_chat(request, tx), collect);
        result
    };
    let result = timeout(SEARCH_TIMEOUT, run)
        .await
        .map_err(|_| AppError::bad_request("web search timed out"))?
        .map_err(|e| AppError::bad_request(format!("web search failed: {e:#}")))?;
    let _ = result;
    if kame_ai::is_blank(&reply) {
        if !denied.is_empty() {
            return Err(AppError::bad_request(format!(
                "web search could not run (permission denied for: {})",
                denied.join(", ")
            )));
        }
        return Err(AppError::bad_request("web search returned an empty reply"));
    }
    Ok(kame_ai::truncate_middle(reply.trim().to_owned(), MAX_SEARCH_ANSWER_BYTES))
}
