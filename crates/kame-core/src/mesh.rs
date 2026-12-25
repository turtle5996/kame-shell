//! Keeps every server of the cluster aware of all others, so that a server has
//! to be paired only once, with any of them.

use crate::{
    error::{AppError, Result},
    failover, pair, ping,
    remote::Remote,
    AppState, Core,
};
use axum::{extract::State, routing::post, Json, Router};
use kame_protocol::*;
use reqwest::{Method, Url};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    net::{lookup_host, UdpSocket},
    task::JoinSet,
    time::timeout,
};

/// For one server, with looking up its name.
const TIMEOUT: Duration = Duration::from_secs(8);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/nodes/mesh-sync", post(receive))
        .route("/nodes/mesh-broadcast", post(send_now))
}

async fn send_now(State(core): State<AppState>) -> Result<Json<MeshBroadcastResult>> {
    Ok(Json(broadcast_mesh(&core).await?))
}

// ---- receiving ----

async fn receive(
    State(core): State<AppState>,
    Json(request): Json<MeshSyncRequest>,
) -> Result<Json<MeshSyncResult>> {
    let own_urls = own_urls(&core);
    let is_self = |peer: &MeshPeer| {
        peer.api_token.trim() == core.token
            || peer.id == core.local_node_id
            || ping::base_url(&peer.address).is_ok_and(|url| own_urls.contains(&url))
    };
    let mut result = MeshSyncResult { added: 0, updated: 0, skipped_self: 0 };
    let mut nodes = Vec::new();
    let mut main_host = None;
    // The ids here of the peers.
    let mut ids = Vec::new();
    // Whether the sender takes this server for the Main Host, if it says so.
    let mut is_main_host = None;
    // Two lists at once would register the same server twice.
    let registering = core.registering.lock().await;
    for peer in &request.peers {
        if is_self(peer) {
            result.skipped_self += 1;
            ids.push((peer, core.local_node_id.clone()));
            is_main_host = Some(is_main_host.unwrap_or(false) || peer.is_main_host);
            continue;
        }
        let (node, added) = match core.store.upsert_peer(peer, &core.local_node_id).await {
            Ok(saved) => saved,
            // The others are still worth knowing.
            Err(error) if error.status.is_client_error() => {
                tracing::warn!(%error, ?peer, "ignored a peer");
                continue;
            }
            Err(error) => return Err(error),
        };
        if added {
            result.added += 1;
        } else {
            result.updated += 1;
        }
        if peer.is_main_host {
            main_host = Some(node.id.clone());
        }
        let node = match &peer.primary_ai_profile_id {
            Some(profile) => adopt_primary_ai(&core, node, profile).await,
            None => node,
        };
        core.emit(ClientEvent::NodeStatus(node.clone()));
        ids.push((peer, node.id.clone()));
        nodes.push((node.id, peer.primary_ai_profile_id.clone()));
    }

    // Last, as the server that wakes another may come after it in the list.
    for (peer, id) in &ids {
        let relay = peer.wol_relay_node_id.as_deref().map(|relay| {
            let known = ids.iter().find(|(other, _)| other.id == relay);
            known.map_or(relay, |(_, id)| id.as_str())
        });
        match core.store.adopt_wol(id, peer, relay).await {
            Ok(Some(node)) => core.emit(ClientEvent::NodeStatus(node)),
            Ok(None) => {}
            Err(error) if error.status.is_client_error() => {
                tracing::warn!(%error, ?peer, "ignored the Wake-on-LAN settings of a peer");
            }
            Err(error) => return Err(error),
        }
    }

    // Every server is born as its own Main Host, so the sender's view counts.
    let is_main_host = match is_main_host {
        Some(is_main_host) => is_main_host,
        None => {
            let known = core.store.nodes().await?;
            failover::main_host(&core, &known).await?.as_ref() == Some(&core.local_node_id)
        }
    };
    if is_main_host {
        if !core.store.node(&core.local_node_id).await?.is_main_host {
            core.store.set_main_host(&core.local_node_id).await?;
            core.emit(ClientEvent::MainHostChanged { node_id: core.local_node_id.clone() });
        }
        failover::follow(&core, &core.local_node_id).await?;
    } else if let Some(id) = &main_host {
        failover::follow(&core, id).await?;
    }
    drop(registering);

    // Not waited for, as the sender is waiting for us.
    for (id, primary_ai) in nodes {
        let core = core.clone();
        tokio::spawn(async move {
            if let Err(error) = ping::ping(&core, &id).await {
                tracing::warn!(%error, node = id, "cannot refresh a peer");
            }
            // The ping brings its AIs, which a new main AI may be one of.
            if let (Some(profile), Ok(node)) = (primary_ai, core.store.node(&id).await) {
                let before = node.primary_ai_profile_id.clone();
                let node = adopt_primary_ai(&core, node, &profile).await;
                if node.primary_ai_profile_id != before {
                    core.emit(ClientEvent::NodeStatus(node));
                }
            }
        });
    }
    // The sender may not know who is known here, nor they the sender. This ends
    // once nobody learns of anyone new.
    if result.added > 0 {
        spawn_broadcast(core);
    }
    Ok(Json(result))
}

/// Takes the main AI that a server told for itself, if that AI is known here.
async fn adopt_primary_ai(core: &Core, node: Node, profile: &str) -> Node {
    let id = profile_here(&core.local_node_id, &node.id, profile);
    if node.primary_ai_profile_id.as_deref() == Some(id.as_str()) {
        return node;
    }
    match core.store.set_primary_ai(&node.id, &id).await {
        Ok(changed) => changed,
        Err(error) => {
            tracing::debug!(%error, node = node.id, profile = id, "main AI of a peer is not known here");
            node
        }
    }
}

/// The id here of an AI profile of server `owner`, given by `owner`'s id for it:
/// its own AIs are known here with its id in front, and ours without one.
pub(crate) fn profile_here(local_node_id: &str, owner: &str, profile: &str) -> String {
    match profile.split_once(':') {
        Some((node, rest)) if node == local_node_id => rest.to_owned(),
        Some(_) => profile.to_owned(),
        None => format!("{owner}:{profile}"),
    }
}

/// Sets the main AI of another server on that server, which then tells everyone.
pub(crate) async fn tell_primary_ai(core: &Core, node_id: &str, profile: &str) -> Result<()> {
    let Some(remote) = crate::remote::of(core, node_id).await? else { return Ok(()) };
    let own: Node = remote.decode(remote.call(Method::GET, "/node", None).await?)?;
    // Their own AIs go by our id for them here, ours by none.
    let there = match profile.strip_prefix(&format!("{node_id}:")) {
        Some(theirs) => theirs.to_owned(),
        None if !profile.contains(':') => format!("{}:{profile}", core.local_node_id),
        None => profile.to_owned(),
    };
    if own.primary_ai_profile_id.as_deref() == Some(there.as_str()) {
        return Ok(());
    }
    let path = format!("/nodes/{}/primary-ai", own.id);
    let body = SetPrimaryAi { ai_profile_id: there };
    let _: Node = remote.execute(Method::PATCH, &path, &body, TIMEOUT).await?;
    Ok(())
}

/// Where this server may be registered by others.
pub(crate) fn own_urls(core: &Core) -> Vec<String> {
    let bound = core.address();
    let own = [bound.to_string(), crate::local_url(bound), pair::own_address(bound).to_string()];
    own.iter().filter_map(|address| ping::base_url(address).ok()).collect()
}

// ---- sending ----

/// Tells the other servers in the background, also those that take long.
pub(crate) fn spawn_broadcast(core: AppState) {
    tokio::spawn(async move {
        match broadcast_mesh(&core).await {
            Ok(result) => {
                for MeshBroadcastFailure { node_id, error } in result.failed_nodes {
                    tracing::warn!(node = node_id, error, "mesh sync failed");
                }
            }
            Err(error) => tracing::warn!(%error, "mesh sync failed"),
        }
    });
}

/// Sends every server we have a token for the list of all servers.
pub(crate) async fn broadcast_mesh(core: &Core) -> Result<MeshBroadcastResult> {
    let nodes = core.store.nodes().await?;
    let main_host = failover::main_host(core, &nodes).await?;
    let peer = |node: &Node, address: String, api_token: String| MeshPeer {
        id: node.id.clone(),
        name: node.name.clone(),
        os: node.os.to_string(),
        address,
        api_token,
        is_main_host: main_host.as_ref() == Some(&node.id),
        has_gui: node.has_gui,
        primary_ai_profile_id: None,
        wol_enabled: node.wol_enabled,
        wol_mac: node.wol_mac.clone(),
        wol_broadcast: node.wol_broadcast.clone(),
        wol_relay_node_id: node.wol_relay_node_id.clone(),
    };
    let mut own = None;
    let mut others = Vec::new();
    for node in &nodes {
        if node.id == core.local_node_id {
            // The address depends on who asks.
            own = Some(MeshPeer {
                primary_ai_profile_id: node.primary_ai_profile_id.clone(),
                ..peer(node, String::new(), core.token.clone())
            });
        } else if let Some(address) = &node.address {
            if let Some(token) = core.store.node_api_token(&node.id).await? {
                others.push(peer(node, address.clone(), token));
            }
        }
    }
    let own = own.ok_or_else(|| AppError::not_found("node", &core.local_node_id))?;

    let bound = core.address();
    let mut requests = JoinSet::new();
    for target in others.clone() {
        let (own, others) = (own.clone(), others.clone());
        requests.spawn(async move {
            let sent = timeout(TIMEOUT, send(&target, own, others, bound)).await;
            let error = match sent {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(error.message),
                Err(_) => Some(format!("'{}' 서버 응답 시간 초과", target.name)),
            };
            (target.id, error)
        });
    }
    let mut result = MeshBroadcastResult {
        total_peers: others.len(),
        synced_nodes: Vec::new(),
        failed_nodes: Vec::new(),
    };
    while let Some(sent) = requests.join_next().await {
        match sent {
            Ok((id, None)) => result.synced_nodes.push(id),
            Ok((node_id, Some(error))) => {
                result.failed_nodes.push(MeshBroadcastFailure { node_id, error });
            }
            Err(error) => tracing::error!(%error, "a mesh sync request crashed"),
        }
    }
    result.synced_nodes.sort();
    result.failed_nodes.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    Ok(result)
}

async fn send(
    target: &MeshPeer,
    mut own: MeshPeer,
    mut peers: Vec<MeshPeer>,
    bound: SocketAddr,
) -> Result<()> {
    own.address = reachable_address(bound, &target.address).await.to_string();
    peers.push(own);
    // Another machine would find itself at a loopback address.
    let local = is_loopback(&target.address);
    peers.retain(|peer| local || peer.id == target.id || !is_loopback(&peer.address));
    let remote = Remote::connect(
        target.id.clone(),
        target.name.clone(),
        &target.address,
        Some(target.api_token.clone()),
    )?;
    let request = remote.request(Method::POST, "/nodes/mesh-sync");
    let reply = remote.send(request.json(&MeshSyncRequest { peers })).await?;
    serde_json::from_value::<MeshSyncResult>(reply).map_err(|_| remote.unrecognized())?;
    Ok(())
}

pub(crate) fn is_loopback(address: &str) -> bool {
    let url = ping::base_url(address).ok().and_then(|url| Url::parse(&url).ok());
    let host = url.as_ref().and_then(Url::host_str).unwrap_or_default();
    let ip = host.trim_matches(['[', ']']).parse::<IpAddr>();
    host == "localhost" || ip.is_ok_and(|ip| ip.is_loopback())
}

/// The address at which the target reaches this server: the one listened on
/// when it is specific, else the one of the interface that leads to the target.
async fn reachable_address(bound: SocketAddr, target: &str) -> SocketAddr {
    if !bound.ip().is_loopback() && !bound.ip().is_unspecified() {
        return bound;
    }
    match route_to(target, bound.is_ipv4()).await {
        Some(ip) => SocketAddr::new(ip, bound.port()),
        None => pair::own_address(bound),
    }
}

async fn route_to(target: &str, ipv4_only: bool) -> Option<IpAddr> {
    let url = Url::parse(&ping::base_url(target).ok()?).ok()?;
    let host = format!("{}:{}", url.host_str()?, url.port_or_known_default()?);
    for address in lookup_host(host).await.ok()? {
        if ipv4_only && !address.is_ipv4() {
            continue;
        }
        let any: IpAddr = match address {
            SocketAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
            SocketAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
        };
        // Connecting a UDP socket sends nothing; it only picks the route.
        let Ok(socket) = UdpSocket::bind((any, 0)).await else { continue };
        if socket.connect(address).await.is_err() {
            continue;
        }
        match socket.local_addr() {
            Ok(own) if !own.ip().is_unspecified() => return Some(own.ip()),
            _ => continue,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn own_address_follows_the_route_to_the_target() {
        let address = async |bound: &str, target: &str| {
            reachable_address(bound.parse().unwrap(), target).await.to_string()
        };
        assert_eq!(address("100.64.0.9:7878", "127.0.0.1:1").await, "100.64.0.9:7878");
        for bound in ["0.0.0.0:9000", "127.0.0.1:9000", "[::]:9000"] {
            assert_eq!(address(bound, "http://127.0.0.1:1").await, "127.0.0.1:9000");
        }
    }

    #[test]
    fn loopback_addresses_are_recognized() {
        for local in ["127.0.0.1:7878", "localhost", "http://[::1]:1"] {
            assert!(is_loopback(local), "{local}");
        }
        for other in ["100.64.0.1:7878", "nas", "https://nas.ts.net"] {
            assert!(!is_loopback(other), "{other}");
        }
    }
}
