use crate::{
    client::{send, send_raw, Client},
    pick_ai, print,
};
use anyhow::Result;
use clap::{ArgGroup, Subcommand};
use kame_protocol::{AiProfile, Automation, AutomationRun, AutomationTrigger, CreateAutomation};
use reqwest::Method;

#[derive(Subcommand)]
pub enum AutomationCommand {
    /// List the automations, which are those of the Automations page of the UI.
    List,
    /// Send a prompt to an AI on a schedule, once, or when a webhook is called.
    #[command(group = ArgGroup::new("trigger").required(true).args(["cron", "once", "webhook"]))]
    Add {
        #[arg(long)]
        name: String,
        /// What the AI is told on every run.
        #[arg(long)]
        prompt: String,
        /// Five cron fields like "0 9 * * 1-5", `@daily`, or `@every 30m`.
        #[arg(long, value_name = "EXPR")]
        cron: Option<String>,
        /// Run a single time, at a time like 2026-01-31T09:00:00+09:00.
        #[arg(long, value_name = "RFC3339")]
        once: Option<String>,
        /// Run whenever `/hooks/<id>` of the server is called.
        #[arg(long)]
        webhook: bool,
        /// Name or id of the server to run on, instead of the one this talks to.
        #[arg(long, value_name = "NODE_ID")]
        node: Option<String>,
        /// Which of the server's AIs to ask, instead of its main AI.
        #[arg(long, value_name = "AI_PROFILE_ID")]
        ai: Option<String>,
        /// Post the outcome to Discord.
        #[arg(long)]
        discord: bool,
    },
    /// Run an automation now.
    Run { id: String },
    /// Delete an automation.
    Delete { id: String },
}

pub async fn run(client: &Client, command: AutomationCommand, json: bool) -> Result<()> {
    match command {
        AutomationCommand::List => {
            let automations: Vec<Automation> = client.get("/automations", &[]).await?;
            print(json, &automations, |a| {
                format!(
                    "{}  {:<24} {:<16} {:<8} {:<20} {:<8} {}",
                    a.id,
                    a.name,
                    a.node_id,
                    a.trigger_type,
                    a.schedule.as_deref().unwrap_or("-"),
                    if a.enabled { "enabled" } else { "disabled" },
                    a.next_run_at.as_deref().unwrap_or("-"),
                )
            })
        }
        AutomationCommand::Add { name, prompt, cron, once, webhook: _, node, ai, discord } => {
            let (trigger_type, schedule) = match (cron, once) {
                (Some(cron), _) => (AutomationTrigger::Cron, Some(cron)),
                (_, Some(once)) => (AutomationTrigger::Once, Some(once)),
                _ => (AutomationTrigger::Webhook, None),
            };
            let (node_id, ai_profile_id) = target(client, node, ai).await?;
            let body = CreateAutomation {
                name,
                node_id,
                ai_profile_id,
                enabled: None,
                trigger_type,
                schedule,
                prompt,
                notify_discord: discord,
                timezone: None,
            };
            let made: Automation =
                send(client.request(Method::POST, "/automations").json(&body)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&made)?);
                return Ok(());
            }
            println!("id:          {}", made.id);
            println!("name:        {}", made.name);
            println!("schedule:    {}", made.schedule.as_deref().unwrap_or("-"));
            println!("next_run_at: {}", made.next_run_at.as_deref().unwrap_or("-"));
            println!("node_id:     {}", made.node_id);
            Ok(())
        }
        AutomationCommand::Run { id } => {
            let path = format!("/automations/{id}/run");
            let run: AutomationRun = send(client.request(Method::POST, &path)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&run)?);
            } else {
                println!("{}  {}", run.id, run.status);
            }
            Ok(())
        }
        AutomationCommand::Delete { id } => {
            send_raw(client.request(Method::DELETE, &format!("/automations/{id}"))).await?;
            eprintln!("deleted {id}");
            Ok(())
        }
    }
}

/// The ids behind the given names. What is not known here is left to the server,
/// as `list` shows ids of the Main Host, which may differ.
async fn target(
    client: &Client,
    node: Option<String>,
    ai: Option<String>,
) -> Result<(Option<String>, Option<String>)> {
    let found = match &node {
        Some(node) => client.node(node).await.ok(),
        None if ai.is_some() => Some(client.get("/node", &[]).await?),
        None => None,
    };
    let ai = match (&found, ai) {
        (Some(found), Some(ai)) => {
            let profiles: Vec<AiProfile> = client.get("/profiles", &[]).await?;
            Some(pick_ai(found, &profiles, Some(&ai)).map(|p| p.id.clone()).unwrap_or(ai))
        }
        (_, ai) => ai,
    };
    Ok((node.map(|node| found.map_or(node, |found| found.id)), ai))
}
