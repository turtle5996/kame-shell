use crate::{
    client::{send, Client},
    print, read_stdin,
};
use anyhow::{bail, Result};
use clap::Subcommand;
use kame_protocol::{Project, SpawnWorkerRequest, WorkerInfo};
use reqwest::Method;
use std::time::Duration;
use tokio::time::Instant;

const POLL: Duration = Duration::from_secs(1);

#[derive(Subcommand)]
pub enum Worker {
    /// Give an AI a task to do in the background, and print the worker's id.
    Spawn {
        /// Id or name of the AI, e.g. claude or antigravity, instead of the main one.
        #[arg(long)]
        ai: Option<String>,
        /// Name or id of the server to work on, instead of the Main Host.
        #[arg(long)]
        node: Option<String>,
        /// Work inside a project (name or id).
        #[arg(long)]
        project: Option<String>,
        /// Work in a git worktree of the project, which is created if needed.
        #[arg(long, requires = "project")]
        worktree: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        model: Option<String>,
        /// low, medium, high or max.
        #[arg(long)]
        effort: Option<String>,
        /// The task; read from stdin when omitted.
        prompt: Vec<String>,
    },
    /// List workers, newest first.
    List,
    /// Wait until all of these workers have ended, and print their results.
    /// Fails if one of them did not succeed.
    Wait {
        #[arg(required = true)]
        ids: Vec<String>,
        /// Give up after this many seconds; the workers go on.
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// Stop a running worker.
    Cancel { id: String },
}

/// The project of this machine that the current directory is in; `None` when
/// there is none or it cannot be told.
async fn here(client: &Client) -> Option<Project> {
    let cwd = std::env::current_dir().ok()?;
    let own: kame_protocol::Node = client.get("/node", &[]).await.ok()?;
    let projects: Vec<Project> = client.get("/projects", &[]).await.ok()?;
    containing(&cwd, &own.id, projects)
}

/// The deepest of the projects on `node_id` whose folder holds `dir`.
fn containing(dir: &std::path::Path, node_id: &str, projects: Vec<Project>) -> Option<Project> {
    projects
        .into_iter()
        .filter(|p| p.node_id == node_id && dir.starts_with(&p.root_path))
        .max_by_key(|p| p.root_path.len())
}

pub async fn run(client: &Client, command: Worker, json: bool) -> Result<()> {
    match command {
        Worker::Spawn { ai, node, project, worktree, title, model, effort, prompt } => {
            let prompt = if prompt.is_empty() { read_stdin()? } else { prompt.join(" ") };
            let node_id = match node {
                Some(node) => Some(client.node(&node).await?.id),
                None => None,
            };
            let project: Option<Project> = match project {
                Some(project) => Some(client.project(&project).await?),
                // AIs run this inside the project they work on, which is where
                // the worker belongs, and is shown.
                None => here(client).await.filter(|p| node_id.as_ref().is_none_or(|id| *id == p.node_id)),
            };
            let body = SpawnWorkerRequest {
                title,
                prompt,
                ai_profile_id: ai,
                node_id,
                project_id: project.map(|p| p.id),
                worktree_name: worktree,
                model,
                effort,
            };
            let worker: WorkerInfo =
                send(client.request(Method::POST, "/workers").json(&body)).await?;
            show(&worker, json)
        }
        Worker::List => {
            let workers: Vec<WorkerInfo> = client.get("/workers", &[]).await?;
            if !json {
                println!("{:<36}  {:<8}  {:<20}  {:<16}  TITLE", "ID", "STATUS", "AI", "NODE");
            }
            print(json, &workers, |w| {
                format!(
                    "{:<36}  {:<8}  {:<20}  {:<16}  {}",
                    w.id, w.status, w.ai_profile_id, w.node_id, w.title
                )
            })
        }
        Worker::Wait { ids, timeout } => wait(client, &ids, timeout, json).await,
        Worker::Cancel { id } => {
            let path = format!("/workers/{id}/cancel");
            show(&send(client.request(Method::POST, &path)).await?, json)
        }
    }
}

fn show(worker: &WorkerInfo, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(worker)?);
        return Ok(());
    }
    println!("{}  {}", worker.id, worker.status);
    if let Some(path) = &worker.worktree_path {
        println!("worktree: {path}");
    }
    Ok(())
}

async fn wait(client: &Client, ids: &[String], timeout: Option<u64>, json: bool) -> Result<()> {
    let started = Instant::now();
    let mut ended = Vec::new();
    for (index, id) in ids.iter().enumerate() {
        let path = format!("/workers/{id}");
        ended.push(loop {
            let worker: WorkerInfo = client.get(&path, &[]).await?;
            if worker.status != "running" {
                break worker;
            }
            if timeout.is_some_and(|limit| started.elapsed() >= Duration::from_secs(limit)) {
                // What is known so far must not get lost.
                print(json, &ended, report)?;
                bail!("timed out waiting for {}", ids[index..].join(", "));
            }
            tokio::time::sleep(POLL).await;
        });
    }
    print(json, &ended, report)?;
    let failed = ended.iter().filter(|w| w.status != "done").count();
    if failed > 0 {
        bail!("{failed} of {} workers did not succeed", ended.len());
    }
    Ok(())
}

fn report(worker: &WorkerInfo) -> String {
    let text = worker.output.as_deref().or(worker.error.as_deref()).unwrap_or_default();
    let mut report = format!("== {} [{}] {}", worker.id, worker.status, worker.title);
    if let Some(path) = &worker.worktree_path {
        report.push_str(&format!("\nworktree: {path}"));
    }
    format!("{report}\n{}\n", text.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kame_protocol::ProjectKind;
    use std::path::Path;

    fn project(id: &str, node_id: &str, root_path: &str) -> Project {
        Project {
            id: id.into(),
            node_id: node_id.into(),
            name: id.into(),
            root_path: root_path.into(),
            kind: ProjectKind::Git,
            default_branch: None,
            default_ai_profile_id: None,
            created_at: String::new(),
            repo_id: None,
        }
    }

    #[test]
    fn the_deepest_project_of_this_machine_holds_the_directory() {
        let all = || {
            vec![
                project("outer", "mac", "/Users/me/pj"),
                project("inner", "mac", "/Users/me/pj/app"),
                project("elsewhere", "pc", "/Users/me/pj/app/sub"),
                project("prefix", "mac", "/Users/me/pj/ap"),
            ]
        };
        let found = |dir: &str| containing(Path::new(dir), "mac", all()).map(|p| p.id);
        assert_eq!(found("/Users/me/pj/app/.kame-worktrees/fix/src").as_deref(), Some("inner"));
        assert_eq!(found("/Users/me/pj/app/sub").as_deref(), Some("inner"));
        assert_eq!(found("/Users/me/pj/apple").as_deref(), Some("outer"));
        assert_eq!(found("/tmp"), None);
    }
}
