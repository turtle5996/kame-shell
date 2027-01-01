//! Scheduled tasks.

use super::{find_node, MAX_STATUS_BYTES};
use crate::{
    automations,
    error::{AppError, Result as CoreResult},
    voice_live::dialect::{is_yes, ToolCall},
    workers, AppState,
};
use kame_protocol::{AutomationTrigger, CreateAutomation, Node};

pub(super) async fn create_automation(core: &AppState, call: &ToolCall) -> CoreResult<String> {
    let (name, prompt) = (call.required("name")?, call.required("prompt")?);
    let notify_discord =
        call.optional("discord").is_some_and(|v| is_yes(&v)) || call.arguments["discord"] == true;
    let (trigger_type, schedule) = match (call.optional("cron"), call.optional("once")) {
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
    let node = match call.optional("node").as_deref() {
        Some(wanted) => Some(find_node(&nodes, wanted)?),
        None => nodes
            .iter()
            .find(|n| n.is_main_host)
            .or_else(|| nodes.iter().find(|n| n.id == core.local_node_id)),
    };
    let node_id = node.map(|n| n.id.clone());
    let ai_profile_id = match (call.optional("ai").as_deref(), node) {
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
    let node_label = node_label(&nodes, &created.node_id);
    let discord = if created.notify_discord { ", 디스코드 알림 켜짐" } else { "" };
    let next = created.next_run_at.as_deref().unwrap_or("-");
    Ok(format!(
        "{} 자동화를 등록했습니다 (id: {}, 노드 {node_label}, 일정 {}, 다음 실행 {next}{discord}).",
        created.name,
        created.id,
        created.schedule.as_deref().unwrap_or("-")
    ))
}

pub(super) async fn list_automations(core: &AppState) -> CoreResult<String> {
    let list = automations::list_all(core).await?;
    if list.is_empty() {
        return Ok("등록된 자동화가 없습니다.".into());
    }
    let nodes = core.store.nodes().await?;
    let lines: Vec<String> = list
        .iter()
        .map(|a| {
            let node_label = node_label(&nodes, &a.node_id);
            let schedule = a.schedule.as_deref().unwrap_or("-");
            let kind = match a.trigger_type {
                AutomationTrigger::Cron => format!("반복 {schedule}"),
                AutomationTrigger::Once => format!("한 번 {schedule}"),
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

pub(super) async fn delete_automation(core: &AppState, id: String) -> CoreResult<String> {
    let label = automations::list_all(core).await?.into_iter().find(|a| a.id == id).map(|a| a.name);
    automations::delete_any(core, &id).await?;
    Ok(match label {
        Some(name) => format!("{name} 자동화를 삭제했습니다 (id: {id})."),
        None => format!("자동화를 삭제했습니다 (id: {id})."),
    })
}

/// The name of the node, or its id if it is not known.
fn node_label<'a>(nodes: &'a [Node], id: &'a str) -> &'a str {
    nodes.iter().find(|n| n.id == id).map_or(id, |n| n.name.as_str())
}
