use crate::{
    client::{send, send_raw, Client},
    print,
};
use anyhow::{Context, Result};
use clap::Subcommand;
use kame_protocol::{CreateWorktree, MergeWorktree, MergeWorktreeResult, Worktree};
use reqwest::Method;

/// Projects are given by id or name, worktrees by id or branch.
#[derive(Subcommand)]
pub enum WorktreeCommand {
    /// List the worktrees of a project, with its own checkout.
    List {
        #[arg(value_name = "PROJECT_ID")]
        project: String,
    },
    /// Check out a branch in a directory of its own. A new branch is created.
    Create {
        #[arg(value_name = "PROJECT_ID")]
        project: String,
        branch: String,
        /// What a new branch starts at, instead of the project's current commit.
        #[arg(long)]
        base: Option<String>,
    },
    /// Merge the branch of a worktree.
    Merge {
        #[arg(value_name = "PROJECT_ID")]
        project: String,
        #[arg(value_name = "WORKTREE_ID")]
        worktree: String,
        /// The branch to merge into, instead of the project's default branch.
        #[arg(long)]
        target: Option<String>,
    },
    /// Delete a worktree with everything in it that was not committed.
    Delete {
        #[arg(value_name = "PROJECT_ID")]
        project: String,
        #[arg(value_name = "WORKTREE_ID")]
        worktree: String,
        /// Delete its branch as well, if that is merged.
        #[arg(long)]
        delete_branch: bool,
    },
}

pub async fn run(client: &Client, command: WorktreeCommand, json: bool) -> Result<()> {
    let row = |w: &Worktree| format!("{}  {:<24} {}", w.id, w.branch, w.path);
    match command {
        WorktreeCommand::List { project } => {
            let list = list_url(client, &project).await?;
            print(json, &client.get::<Vec<Worktree>>(&list, &[]).await?, row)
        }
        WorktreeCommand::Create { project, branch, base } => {
            let list = list_url(client, &project).await?;
            let body = CreateWorktree { branch, base_branch: base };
            let made = send(client.request(Method::POST, &list).json(&body)).await?;
            print(json, &[made], row)
        }
        WorktreeCommand::Merge { project, worktree, target } => {
            let list = list_url(client, &project).await?;
            let worktree = find(client, &list, &worktree).await?;
            let url = format!("{list}/{}/merge", worktree.id);
            let body = MergeWorktree { target_branch: target };
            let merged: MergeWorktreeResult =
                send(client.request(Method::POST, &url).json(&body)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&merged)?);
            } else {
                println!("{}", merged.message);
            }
            Ok(())
        }
        WorktreeCommand::Delete { project, worktree, delete_branch } => {
            let list = list_url(client, &project).await?;
            let worktree = find(client, &list, &worktree).await?;
            let request = client.request(Method::DELETE, &format!("{list}/{}", worktree.id));
            send_raw(request.query(&[("delete_branch", delete_branch)])).await?;
            eprintln!("removed the worktree of {}", worktree.branch);
            Ok(())
        }
    }
}

async fn list_url(client: &Client, project: &str) -> Result<String> {
    Ok(format!("/projects/{}/worktrees", client.project(project).await?.id))
}

async fn find(client: &Client, list: &str, wanted: &str) -> Result<Worktree> {
    let all: Vec<Worktree> = client.get(list, &[]).await?;
    let found = all.iter().find(|w| w.id == wanted).or(all.iter().find(|w| w.branch == wanted));
    found.cloned().with_context(|| {
        format!("no worktree `{wanted}` in this project (see `kame worktree list`)")
    })
}
