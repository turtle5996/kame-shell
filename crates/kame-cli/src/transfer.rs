//! `kame send` and `kame pull`: copy files between servers.

use crate::client::{send, Client};
use anyhow::Result;
use kame_protocol::*;
use reqwest::Method;
use std::path::{Component, Path, PathBuf};

pub async fn send_file(
    client: &Client,
    node: &str,
    path: String,
    to: Option<String>,
    project: Option<&str>,
    json: bool,
) -> Result<()> {
    let target = client.node(node).await?;
    let (project_id, source_path) = match project {
        Some(wanted) => (Some(client.project(wanted).await?.id), path),
        // Anything that is not here may still be in the inbox.
        None if Path::new(&path).exists() => (None, absolute(&path)?),
        None => (None, path),
    };
    let body = CreateTransferRequest {
        source_node_id: None,
        target_node_id: target.id,
        source_path,
        target_path: to,
        project_id,
        triggered_by: Some("cli".into()),
    };
    run(client, &body, &target.name, json).await
}

pub async fn pull_file(
    client: &Client,
    node: &str,
    path: String,
    to: Option<String>,
    json: bool,
) -> Result<()> {
    let source = client.node(node).await?;
    let own: Node = client.get("/node", &[]).await?;
    let body = CreateTransferRequest {
        source_node_id: Some(source.id),
        target_node_id: own.id,
        source_path: path,
        target_path: to.map(|to| absolute(&to)).transpose()?,
        project_id: None,
        triggered_by: Some("cli".into()),
    };
    run(client, &body, &own.name, json).await
}

async fn run(
    client: &Client,
    body: &CreateTransferRequest,
    target: &str,
    json: bool,
) -> Result<()> {
    let done: FileTransfer = send(client.request(Method::POST, "/transfers").json(body)).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&done)?);
        return Ok(());
    }
    println!("{target}:{}", done.target_path);
    let size = done.size_bytes.unwrap_or_default();
    eprintln!("{size} bytes, sha256 {}", done.sha256.unwrap_or_default());
    Ok(())
}

/// Resolves a path against the current directory, also its `..`, which the server
/// refuses. A trailing `/` stays, since it marks a directory.
fn absolute(path: &str) -> Result<String> {
    if path.starts_with("~/") {
        return Ok(path.to_owned());
    }
    let mut resolved = PathBuf::new();
    for component in std::path::absolute(path)?.components() {
        match component {
            Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other),
        }
    }
    let mut resolved = resolved.to_string_lossy().into_owned();
    if path.ends_with(std::path::is_separator) && !resolved.ends_with(std::path::is_separator) {
        resolved.push('/');
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_resolved_here() {
        let here = std::env::current_dir().unwrap();
        let text = |path: PathBuf| path.to_str().unwrap().to_owned();
        assert_eq!(absolute("a/../b.txt").unwrap(), text(here.join("b.txt")));
        assert_eq!(absolute(".").unwrap(), text(here.clone()));
        assert_eq!(absolute("../").unwrap(), text(here.parent().unwrap().into()) + "/");
        assert_eq!(absolute("~/x").unwrap(), "~/x");
    }
}
