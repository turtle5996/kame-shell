//! Checks whether another machine's `kame-core` answers at its address.

use crate::{
    error::{AppError, Result},
    push,
    remote::{self, Remote},
    AppState,
};
use chrono::{DateTime, Utc};
use kame_protocol::{ClientEvent, Node, NodeMode, NodePingResult, DEFAULT_PORT};
use reqwest::{redirect::Policy, Client, StatusCode, Url};
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};
use tokio::task::JoinSet;

const TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const TCP_KEEPALIVE: Duration = Duration::from_secs(15);

/// Shared by all probes, as they are frequent and a client is costly to build.
fn client() -> Result<&'static Client, String> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .tcp_keepalive(TCP_KEEPALIVE)
        .build()
        .map_err(|e| format!("cannot create an HTTP client: {e}"))?;
    Ok(CLIENT.get_or_init(|| client))
}

/// The URL behind a node address: an HTTP(S) URL, `host:port`, or a host name,
/// which gets the default port.
pub(crate) fn base_url(address: &str) -> Result<String, String> {
    let address = address.trim().trim_end_matches('/');
    let bare = !address.contains("://");
    let text = if bare { format!("http://{address}") } else { address.to_owned() };
    let mut url = Url::parse(&text).map_err(|_| format!("not a valid address: {address}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("the address must start with http:// or https://".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("the address must not contain a user name or password".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("the address must not contain a query or fragment".into());
    }
    // `Url` drops port 80, as it is the default of the scheme.
    let authority = address.split('/').next().unwrap_or_default();
    if bare && url.port().is_none() && !authority.ends_with(":80") {
        let _ = url.set_port(Some(DEFAULT_PORT));
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

enum Alive {
    /// Our requests are accepted, so there is more to ask for.
    Open(String),
    /// Answers, but wants a (different) token or has no API.
    Closed(String),
}

/// Asks for a sign of life. A server that wants a token is alive too.
async fn probe(address: &str, token: Option<&str>) -> Result<Alive, String> {
    let base = base_url(address)?;
    let check = async {
        let client = client()?;
        let mut last = StatusCode::OK;
        for path in ["/api/v1/nodes", "/health"] {
            let mut request = client.get(format!("{base}{path}"));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await;
            last = response.map_err(|_| format!("could not reach {base}"))?.status();
            if last.is_success() || matches!(last, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
            {
                let open = last.is_success() && path == "/api/v1/nodes";
                return Ok(open);
            }
        }
        Err(format!("{base} answered {last}, which is not a kame-core server"))
    };
    match tokio::time::timeout(TIMEOUT, check).await {
        Ok(Ok(true)) => Ok(Alive::Open(base)),
        Ok(Ok(false)) => Ok(Alive::Closed(base)),
        Ok(Err(message)) => Err(message),
        Err(_) => Err(format!("{base} did not answer within {} seconds", TIMEOUT.as_secs())),
    }
}

/// Tests the connection to a node, records the outcome as its status and copies
/// the node's AI profiles when its API accepts us.
pub(crate) async fn ping(core: &AppState, id: &str) -> Result<NodePingResult> {
    let node = core.store.node(id).await?;
    let result = |ok, status: &str, latency_ms, message| NodePingResult {
        ok,
        status: status.into(),
        latency_ms,
        message,
        synced_profiles: None,
    };
    if node.id == core.local_node_id {
        return Ok(result(true, node.mode.as_str(), 0, "this is the local machine".into()));
    }
    // Without an address nothing can be learned, so the status is left alone.
    let Some(address) = node.address.as_deref() else {
        return Ok(result(false, node.mode.as_str(), 0, "the node has no address".into()));
    };
    let started = Instant::now();
    let token = core.store.node_api_token(id).await?;
    let outcome = probe(address, token.as_deref()).await;
    let latency_ms = started.elapsed().as_millis() as u64;
    let updated = match outcome {
        Ok(_) => core.store.heartbeat(id).await?.0,
        Err(_) => core.store.mark_offline(id).await?,
    };
    if node.mode != NodeMode::Offline && updated.mode == NodeMode::Offline {
        push::nodes_offline(core, std::slice::from_ref(&updated)).await;
    }
    let status = updated.mode.as_str();
    Ok(match outcome {
        Ok(Alive::Open(url)) => {
            let synced = async { Remote::open(core, &node).await?.sync(core).await }.await;
            let (synced_profiles, detail) = match synced {
                Ok(count) => (Some(count), format!("AI 프로필 {count}개를 동기화했습니다")),
                Err(error) => (None, format!("AI 프로필을 동기화하지 못했습니다: {error}")),
            };
            if synced_profiles.is_some() {
                remote::announce(core, id).await?;
            } else {
                core.emit(ClientEvent::NodeStatus(updated));
            }
            let message = format!("connected to {url} · {detail}");
            NodePingResult { synced_profiles, ..result(true, status, latency_ms, message) }
        }
        Ok(Alive::Closed(url)) => {
            core.emit(ClientEvent::NodeStatus(updated));
            let detail = match token {
                Some(_) => "저장된 API 토큰이 거부되었습니다",
                None => "AI 프로필을 가져오려면 API 토큰을 저장하세요",
            };
            result(true, status, latency_ms, format!("connected to {url} · {detail}"))
        }
        Err(message) => {
            core.emit(ClientEvent::NodeStatus(updated));
            result(false, status, latency_ms, message)
        }
    })
}

/// Like [`ping`], but only a complete copy of the node's profiles is a success.
pub(crate) async fn sync(core: &AppState, id: &str) -> Result<NodePingResult> {
    if id == core.local_node_id {
        return Err(AppError::bad_request("the local machine has nothing to sync from"));
    }
    let mut result = ping(core, id).await?;
    result.ok &= result.synced_profiles.is_some();
    Ok(result)
}

/// Asks nodes that are offline or have been silent since `cutoff` for a sign of
/// life, so that a node which only answers pings does not expire and one that
/// was restarted comes back by itself.
pub(crate) async fn refresh_silent(core: &AppState, cutoff: DateTime<Utc>) {
    let nodes = match core.store.silent_nodes(&core.local_node_id, cutoff).await {
        Ok(nodes) => nodes,
        Err(error) => return tracing::warn!(%error, "cannot list silent nodes"),
    };
    let mut probes = JoinSet::new();
    for node in nodes {
        let core = core.clone();
        probes.spawn(async move {
            if let Err(error) = refresh(&core, &node).await {
                // Usually the node was deleted meanwhile.
                tracing::debug!(%error, node = node.id, "cannot refresh a node");
            }
        });
    }
    while probes.join_next().await.is_some() {}
}

async fn refresh(core: &AppState, node: &Node) -> Result<()> {
    let token = core.store.node_api_token(&node.id).await?;
    let address = node.address.as_deref().unwrap_or_default();
    let Ok(alive) = probe(address, token.as_deref()).await else { return Ok(()) };
    let (updated, changed) = core.store.heartbeat(&node.id).await?;
    if changed {
        tracing::info!(node = updated.id, "a node is back online");
        core.emit(ClientEvent::NodeStatus(updated.clone()));
    }
    if token.is_some() && matches!(alive, Alive::Open(_)) {
        // Not awaited, as a slow sync must not hold up the checks of other nodes.
        let core = core.clone();
        tokio::spawn(async move {
            let synced = async {
                let remote = Remote::open(&core, &updated).await?;
                // A quick restart, as for an update, goes unnoticed, yet the
                // new version may tell better what the machine has.
                if !changed {
                    return remote.sync_if_changed(&core).await.map(|_| ());
                }
                remote.sync(&core).await?;
                remote::announce(&core, &updated.id).await
            };
            if let Err(error) = synced.await {
                tracing::warn!(%error, node = updated.id, "profile sync failed");
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Core;
    use kame_ai::AiConfig;
    use kame_protocol::{CreateNodeRequest, NodeMode, Os, UpdateNodeRequest};

    #[test]
    fn addresses_become_urls() {
        for (address, url) in [
            ("http://100.64.0.1:7878/", "http://100.64.0.1:7878"),
            ("https://nas.example.ts.net", "https://nas.example.ts.net"),
            ("100.64.0.1:9000", "http://100.64.0.1:9000"),
            ("nas:80", "http://nas"),
            (" myserver ", "http://myserver:7878"),
            ("[::1]:7878", "http://[::1]:7878"),
            ("https://host/kame/", "https://host/kame"),
        ] {
            assert_eq!(base_url(address).as_deref(), Ok(url), "{address}");
        }
        for bad in ["", "ssh://nas", "http://me:secret@nas", "nas:port", "my server", "nas?x=1"] {
            assert!(base_url(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn silent_nodes_stay_online_while_they_answer() {
        let dir = tempfile::tempdir().unwrap();
        let ai = AiConfig { secrets: Default::default(), pricing: Default::default() };
        let core = Core::open(dir.path(), "t".into(), Box::new(ai)).await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let alive = listener.local_addr().unwrap().to_string();
        let app = axum::Router::new().route("/health", axum::routing::get(|| async { "ok" }));
        tokio::spawn(async move { axum::serve(listener, app).await });
        for (id, address) in [("alive", alive.as_str()), ("dead", "127.0.0.1:1")] {
            let new = CreateNodeRequest {
                id: Some(id.into()),
                name: id.into(),
                os: Os::Linux,
                address: address.into(),
                accent_color: None,
                has_gui: None,
                api_token: None,
            };
            core.store.create_node(new).await.unwrap();
            core.store.heartbeat(id).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
        let cutoff = Utc::now();
        tokio::time::sleep(Duration::from_millis(5)).await;
        refresh_silent(&core, cutoff).await;
        let expired = core.store.expire_nodes(&core.local_node_id, cutoff).await.unwrap();
        assert_eq!(expired.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["dead"]);
        assert_eq!(core.store.node("alive").await.unwrap().mode, NodeMode::Connected);
    }

    #[tokio::test]
    async fn offline_nodes_recover_once_they_answer() {
        let open = async |dir: &std::path::Path, token: &str| {
            let ai = AiConfig { secrets: Default::default(), pricing: Default::default() };
            Core::open(dir, token.into(), Box::new(ai)).await.unwrap()
        };
        let (dir, remote_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let core = open(dir.path(), "t").await;
        let remote = open(remote_dir.path(), "remote-token").await;
        // Bound but not listening, so connections are refused and nobody takes the port.
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let new = CreateNodeRequest {
            id: Some("pc".into()),
            name: "pc".into(),
            os: Os::Windows,
            address: socket.local_addr().unwrap().to_string(),
            accent_color: None,
            has_gui: None,
            api_token: Some("remote-token".into()),
        };
        core.store.create_node(new).await.unwrap();
        core.store.heartbeat("pc").await.unwrap();
        core.store.mark_offline("pc").await.unwrap();
        let mut events = core.events.subscribe();
        // It was seen after this, so only being offline makes it a candidate.
        let cutoff = Utc::now() - chrono::Duration::seconds(60);

        refresh_silent(&core, cutoff).await;
        assert_eq!(core.store.node("pc").await.unwrap().mode, NodeMode::Offline);
        assert!(events.try_recv().is_err());

        let listener = socket.listen(16).unwrap();
        tokio::spawn(async move { axum::serve(listener, crate::router(remote)).await });
        refresh_silent(&core, cutoff).await;
        assert_eq!(core.store.node("pc").await.unwrap().mode, NodeMode::Connected);
        let ClientEvent::NodeStatus(node) = events.try_recv().unwrap() else { panic!() };
        assert_eq!((node.id.as_str(), node.mode), ("pc", NodeMode::Connected));

        // Its profiles follow in the background.
        let synced = async {
            while !matches!(events.recv().await.unwrap(),
                ClientEvent::ProfilesUpdated { node_id } if node_id == "pc")
            {}
        };
        tokio::time::timeout(Duration::from_secs(10), synced).await.unwrap();

        // It is announced once, not on every pass.
        refresh_silent(&core, cutoff).await;
        assert!(events.try_recv().is_err());

        // What an update changed is noticed even though it never went offline.
        let real = core.store.node("pc").await.unwrap().has_gui;
        let stale = UpdateNodeRequest { has_gui: Some(!real), ..Default::default() };
        core.store.update_node("pc", stale).await.unwrap();
        refresh_silent(&core, Utc::now() + chrono::Duration::seconds(60)).await;
        let synced = async {
            while !matches!(events.recv().await.unwrap(),
                ClientEvent::ProfilesUpdated { node_id } if node_id == "pc")
            {}
        };
        tokio::time::timeout(Duration::from_secs(10), synced).await.unwrap();
        assert_eq!(core.store.node("pc").await.unwrap().has_gui, real);
    }
}
