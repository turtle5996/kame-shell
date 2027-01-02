use anyhow::{bail, Context, Result};
use kame_protocol::{ApiError, ComputerUseAction, ComputerUseResult, Node, Project};
use reqwest::{Method, RequestBuilder, Response, StatusCode};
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
        legacy: bool,
    ) -> Result<ComputerUseResult> {
        let node: Node = match node {
            Some(wanted) => self.node(wanted).await?,
            None => self.get("/node", &[]).await?,
        };
        let path = format!("/nodes/{}/computer-use", node.id);
        if legacy {
            return send(self.request(Method::POST, &path).json(action)).await;
        }
        use kame_protocol::{
            ComputerActRequest, ComputerActResponse, ComputerActStatus, ComputerLeaseRequest,
            ComputerLeaseResponse,
        };
        // Older servers know these actions, but have no leases.
        let basic = !matches!(
            action,
            ComputerUseAction::Observe { .. }
                | ComputerUseAction::InvokeElement { .. }
                | ComputerUseAction::SetElementValue { .. }
                | ComputerUseAction::ClickVerified { .. }
        );
        let task_id = format!(
            "cli-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let mut lease =
            ComputerLeaseRequest { task_id: task_id.clone(), ttl_ms: 15000, release: false };
        let lease_url = format!("{path}/lease");
        let response = connect(self.request(Method::POST, &lease_url).json(&lease)).await?;
        if matches!(response.status(), StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED) {
            // An approval means nothing to a server that never asked for one.
            if basic {
                return send(self.request(Method::POST, &path).json(action)).await;
            }
            bail!("the server does not support this action; update kame-core")
        }
        let granted: ComputerLeaseResponse = decode(accepted(response).await?).await?;
        if !granted.granted {
            bail!("desktop is busy")
        }
        let req = ComputerActRequest {
            task_id: task_id.clone(),
            epoch: 1,
            seq: 1,
            action: action.clone(),
            approval_id: None,
            target_label: None,
        };
        let result: Result<ComputerActResponse> = send(
            self.request(Method::POST, &format!("{path}/act"))
                .header("x-kame-wait-approval", "1")
                .timeout(std::time::Duration::from_secs(100))
                .json(&req),
        )
        .await;
        lease.release = true;
        let _: Result<ComputerLeaseResponse> =
            send(self.request(Method::POST, &lease_url).json(&lease)).await;
        let reply = result?;
        match reply.status {
            ComputerActStatus::Done => reply.result.context("missing desktop result"),
            ComputerActStatus::NeedsApproval => bail!(
                "{}",
                serde_json::json!({"status":"pending_approval","summary":reply.approval_summary})
            ),
            ComputerActStatus::Canceled => bail!(
                "{}",
                serde_json::json!({"status":"denied_or_canceled","summary":reply.approval_summary})
            ),
            status => bail!("desktop action failed: {status:?} {:?}", reply.error),
        }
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

async fn connect(request: RequestBuilder) -> Result<Response> {
    request.send().await.context("cannot reach kame-core; is it running? (`kame-core`)")
}

pub async fn send_raw(request: RequestBuilder) -> Result<Response> {
    accepted(connect(request).await?).await
}

async fn accepted(response: Response) -> Result<Response> {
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
    decode(send_raw(request).await?).await
}

async fn decode<T: DeserializeOwned>(response: Response) -> Result<T> {
    response.json().await.context("unexpected response from kame-core")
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

    /// Answers requests like a server from before leases, and returns their paths.
    async fn old_server() -> (Client, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = Client::new(&format!("http://{}", listener.local_addr().unwrap()), "t".into());
        let paths = std::sync::Arc::<std::sync::Mutex<Vec<String>>>::default();
        let seen = paths.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = Vec::new();
                while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                    if socket.read_buf(&mut request).await.unwrap_or(0) == 0 {
                        break;
                    }
                }
                let request = String::from_utf8_lossy(&request).into_owned();
                let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
                let (status, body) = match path.as_str() {
                    "/api/v1/node" => ("200 OK", NODE),
                    "/api/v1/nodes/n/computer-use" => ("200 OK", r#"{"type":"done"}"#),
                    _ => ("404 Not Found", ""),
                };
                seen.lock().unwrap().push(path);
                let length = body.len();
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        (client, paths)
    }

    const NODE: &str = r##"{"id":"n","name":"n","os":"linux","is_main_host":true,"mode":"hub",
        "accent_color":"#fff","has_gui":true,"computer_use_enabled":true}"##;

    #[tokio::test]
    async fn only_basic_actions_fall_back_on_servers_without_leases() {
        let open = ComputerUseAction::Open { target: "Safari".into() };
        let scroll = ComputerUseAction::Scroll { x: 1, y: 2, delta_x: 0, delta_y: 3 };
        let invoke = ComputerUseAction::InvokeElement { element_id: "e1".into() };
        for (action, works) in [(&open, true), (&scroll, true), (&invoke, false)] {
            let (client, paths) = old_server().await;
            let result = client.use_computer(None, action, false).await;
            assert_eq!(result.is_ok(), works, "{result:?}");
            let sent = paths.lock().unwrap().iter().any(|path| path.ends_with("/computer-use"));
            assert_eq!(sent, works);
        }
    }
}
