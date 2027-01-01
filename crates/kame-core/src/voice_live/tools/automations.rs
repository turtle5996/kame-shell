//! Scheduled tasks.

use super::{find_node, MAX_STATUS_BYTES};
use crate::{
    automations,
    error::{AppError, Result as CoreResult},
    workers, AppState,
};
use kame_protocol::{AutomationTrigger, CreateAutomation};

#[allow(clippy::too_many_arguments)]
pub(in crate::voice_live) async fn create_automation(
    core: &AppState,
    name: String,
    prompt: String,
    cron: Option<String>,
    once: Option<String>,
    node_name: Option<String>,
    ai_name: Option<String>,
    notify_discord: bool,
) -> CoreResult<String> {
    let (trigger_type, schedule) = match (cron, once) {
        (Some(expr), None) => (AutomationTrigger::Cron, Some(expr)),
        (None, Some(at)) => (AutomationTrigger::Once, Some(at)),
        (Some(_), Some(_)) => {
            return Err(AppError::bad_request("specify either `cron` or `once`, not both"));
        }
        (None, None) => {
            return Err(AppError::bad_request("either `cron` or `once` is required"));
        }
    };
    let nodes = core.store.nodes().await?;
    let node = match node_name.as_deref() {
        Some(wanted) => Some(find_node(&nodes, wanted)?),
        None => nodes.iter().find(|n| n.is_main_host).or_else(|| nodes.iter().find(|n| n.id == core.local_node_id)),
    };
    let node_id = node.map(|n| n.id.clone());
    let ai_profile_id = match (ai_name.as_deref(), node) {
        (Some(wanted), Some(node)) => {
            Some(workers::pick_ai(node, &core.store.profiles().await?, Some(wanted))?.id.clone())
        }
        (Some(_), None) => return Err(AppError::bad_request("no node found for the automation")),
        (None, _) => None,
    };
    let created = automations::create_any(
        core,
        CreateAutomation {
            name,
            node_id,
            ai_profile_id,
            enabled: Some(true),
            trigger_type,
            schedule,
            prompt,
            notify_discord,
            timezone: None,
        },
    )
    .await?;
    let node_label = nodes
        .iter()
        .find(|n| n.id == created.node_id)
        .map_or(created.node_id.as_str(), |n| n.name.as_str());
    let discord = if created.notify_discord { ", 디스코드 알림 켜짐" } else { "" };
    let next = created.next_run_at.as_deref().unwrap_or("-");
    Ok(format!(
        "{} 자동화를 등록했습니다 (id: {}, 노드 {node_label}, 일정 {}, 다음 실행 {next}{discord}).",
        created.name,
        created.id,
        created.schedule.as_deref().unwrap_or("-")
    ))
}

pub(in crate::voice_live) async fn list_automations(core: &AppState) -> CoreResult<String> {
    let list = automations::list_all(core).await?;
    if list.is_empty() {
        return Ok("등록된 자동화가 없습니다.".into());
    }
    let nodes = core.store.nodes().await?;
    let lines: Vec<String> = list
        .iter()
        .map(|a| {
            let node_label = nodes
                .iter()
                .find(|n| n.id == a.node_id)
                .map_or(a.node_id.as_str(), |n| n.name.as_str());
            let kind = match a.trigger_type {
                AutomationTrigger::Cron => format!("반복 {}", a.schedule.as_deref().unwrap_or("-")),
                AutomationTrigger::Once => format!("한 번 {}", a.schedule.as_deref().unwrap_or("-")),
                AutomationTrigger::Webhook => "웹훅".to_owned(),
            };
            let state = if a.enabled { "켜짐" } else { "꺼짐" };
            let next = a.next_run_at.as_deref().unwrap_or("-");
            let discord = if a.notify_discord { ", 디스코드 알림" } else { "" };
            format!(
                "{} (id: {}, {kind}, 노드 {node_label}, {state}, 다음 실행 {next}{discord})",
                a.name, a.id
            )
        })
        .collect();
    Ok(kame_ai::truncate_middle(lines.join("\n"), MAX_STATUS_BYTES))
}

pub(in crate::voice_live) async fn delete_automation(core: &AppState, id: String) -> CoreResult<String> {
    let label = automations::list_all(core)
        .await?
        .into_iter()
        .find(|a| a.id == id)
        .map(|a| a.name);
    automations::delete_any(core, &id).await?;
    Ok(match label {
        Some(name) => format!("{name} 자동화를 삭제했습니다 (id: {id})."),
        None => format!("자동화를 삭제했습니다 (id: {id})."),
    })
}
