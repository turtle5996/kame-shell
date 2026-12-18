use crate::{
    client::{send, send_raw, Client},
    print,
};
use anyhow::{Context, Result};
use clap::Subcommand;
use kame_protocol::{CreateProject, Node, Project, ProjectKind};
use reqwest::Method;
use std::path::{Component, Path, PathBuf};

#[derive(Subcommand)]
pub enum ProjectCommand {
    /// List the registered projects.
    List,
    /// Register a directory, which is created if needed.
    Add {
        path: String,
        /// Defaults to the name of the directory.
        #[arg(long)]
        name: Option<String>,
        /// Name or id of the server it is on, instead of the one this talks to.
        #[arg(long)]
        node: Option<String>,
        /// Register it as a git project, which can have worktrees. Runs `git init`
        /// unless it is a repository already.
        #[arg(long)]
        git: bool,
    },
    /// Unregister a project (id or name). Its files are kept.
    Delete { id: String },
}

pub async fn run(client: &Client, command: ProjectCommand, json: bool) -> Result<()> {
    match command {
        ProjectCommand::List => {
            let projects: Vec<Project> = client.get("/projects", &[]).await?;
            print(json, &projects, |p| {
                format!("{}  {:<20} {:<16} {:<6}  {}", p.id, p.name, p.node_id, p.kind, p.root_path)
            })
        }
        ProjectCommand::Add { path, name, node, git } => {
            let own: Node = client.get("/node", &[]).await?;
            let node_id = match node {
                Some(node) => client.node(&node).await?.id,
                None => own.id.clone(),
            };
            // Only a local path can be made absolute from here, and the server
            // knows the home directory.
            let root_path =
                if node_id == own.id && !path.starts_with('~') { absolute(&path)? } else { path };
            let body = CreateProject {
                name: name.unwrap_or_else(|| folder_name(&root_path).to_owned()),
                root_path,
                node_id: Some(node_id),
                kind: Some(if git { ProjectKind::Git } else { ProjectKind::Folder }),
                create_dir: true,
                init_git: git,
                ..Default::default()
            };
            let made: Project = send(client.request(Method::POST, "/projects").json(&body)).await?;
            print(json, &[made], |p| format!("{}  {}  {}", p.id, p.name, p.root_path))
        }
        ProjectCommand::Delete { id } => delete(client, &id).await,
    }
}

pub async fn delete(client: &Client, wanted: &str) -> Result<()> {
    let project = client.project(wanted).await?;
    send_raw(client.request(Method::DELETE, &format!("/projects/{}", project.id))).await?;
    eprintln!("removed {} (files kept)", project.name);
    Ok(())
}

/// The last part of a path of any system.
pub fn folder_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Also resolves `..`, as the server creates no directories through it.
fn absolute(path: &str) -> Result<String> {
    let full = std::path::absolute(path).with_context(|| format!("invalid path: `{path}`"))?;
    Ok(without_parents(&full).to_string_lossy().into_owned())
}

fn without_parents(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            // The parent of what a link leads to, not of the link.
            plain = plain.canonicalize().unwrap_or(plain);
            plain.pop();
        } else {
            plain.push(part);
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names() {
        for path in ["/a/app", "/a/app/", "C:\\a\\app", "app"] {
            assert_eq!(folder_name(path), "app", "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn parents_are_resolved() {
        let plain = |path: &str| without_parents(Path::new(path));
        assert_eq!(plain("/nope/a/../b"), Path::new("/nope/b"));
        assert_eq!(plain("/nope/../../b"), Path::new("/b"));
    }
}
