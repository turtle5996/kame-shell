use anyhow::{bail, Context, Result};
use kame_protocol::{ApiError, ComputerUseAction, ComputerUseResult, Node, Project};
use reqwest::{Method, RequestBuilder};
use serde::de::DeserializeOwned;

pub struct Client {
    http: reqwest::Client,
    server: String,
    token: String,
}

impl Client {
    pub fn new(server: &str, token: String) -> Self {
        let server = server.trim_end_matches('/').to_owned();
        Self { http: reqwest::Client::new(), server, token }
    }

    pub fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http.request(method, format!("{}/api/v1{path}", self.server)).bearer_auth(&self.token)
    }

    /// `http` becomes `ws` and `https` becomes `wss`.
    pub fn events_url(&self) -> String {
        format!("{}/ws/client?token={}", self.server.replacen("http", "ws", 1), self.token)
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        send(self.request(Method::GET, path).query(query)).await
    }

    /// Finds a node by id, or by name when that is unambiguous. Case is ignored.
    pub async fn node(&self, wanted: &str) -> Result<Node> {
        let mut nodes: Vec<Node> = self.get("/nodes", &[]).await?;
        let wanted = wanted.to_lowercase();
        if let Some(index) = nodes.iter().position(|n| n.id == wanted) {
            return Ok(nodes.swap_remove(index));
        }
        let mut named = nodes.into_iter().filter(|n| n.name.to_lowercase() == wanted);
        match (named.next(), named.next()) {
            (Some(node), None) => Ok(node),
            (None, _) => bail!("no node named `{wanted}` (see `kame nodes`)"),
            (Some(_), Some(_)) => bail!("several nodes are named `{wanted}`; use the id"),
        }
    }

    /// Runs one action on a node's desktop, by default that of the server itself.
    pub async fn use_computer(
        &self,
        node: Option<&str>,
        action: &ComputerUseAction,
    ) -> Result<ComputerUseResult> {
        let node: Node = match node {
            Some(wanted) => self.node(wanted).await?,
            None => self.get("/node", &[]).await?,
        };
        let path = format!("/nodes/{}/computer-use", node.id);
        send(self.request(Method::POST, &path).json(action)).await
    }

    /// Finds a project by id, or by name when that is unambiguous.
    pub async fn project(&self, wanted: &str) -> Result<Project> {
        let projects: Vec<Project> = self.get("/projects", &[]).await?;
        if let Some(project) = projects.iter().find(|p| p.id == wanted) {
            return Ok(project.clone());
        }
        pick_named(projects, wanted)
    }
}

fn pick_named(projects: Vec<Project>, wanted: &str) -> Result<Project> {
    let mut named: Vec<Project> = projects.into_iter().filter(|p| p.name == wanted).collect();
    match named.len() {
        0 => bail!("no project named `{wanted}` (see `kame projects list`)"),
        1 => Ok(named.remove(0)),
        _ => {
            let list: Vec<String> = named
                .iter()
                .map(|p| format!("  {} (node {}, {})", p.id, p.node_id, p.root_path))
                .collect();
            bail!("several projects are named `{wanted}`; use the id:\n{}", list.join("\n"))
        }
    }
}

pub async fn send_raw(request: RequestBuilder) -> Result<reqwest::Response> {
    let response =
        request.send().await.context("cannot reach kame-core; is it running? (`kame-core`)")?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    match response.json::<ApiError>().await {
        Ok(body) => bail!("{} ({status})", body.error),
        Err(_) => bail!("server returned {status}"),
    }
}

pub async fn send<T: DeserializeOwned>(request: RequestBuilder) -> Result<T> {
    send_raw(request).await?.json().await.context("unexpected response from kame-core")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kame_protocol::ProjectKind;

    fn project(id: &str, node_id: &str, name: &str) -> Project {
        Project {
            id: id.into(),
            node_id: node_id.into(),
            name: name.into(),
            root_path: format!("/{node_id}/{name}"),
            kind: ProjectKind::Git,
            default_branch: None,
            default_ai_profile_id: None,
            created_at: String::new(),
            repo_id: None,
        }
    }

    #[test]
    fn shared_names_list_every_match() {
        let all = vec![project("p1", "mac", "kame"), project("p2", "server", "kame")];
        let error = pick_named(all.clone(), "kame").unwrap_err().to_string();
        assert!(error.contains("p1 (node mac, /mac/kame)"), "{error}");
        assert!(error.contains("p2 (node server, /server/kame)"), "{error}");
        assert!(pick_named(all.clone(), "other").unwrap_err().to_string().contains("no project"));
        assert_eq!(pick_named(all[..1].to_vec(), "kame").unwrap().id, "p1");
    }
}
