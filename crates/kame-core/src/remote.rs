//! Talks to the `kame-core` of another machine on behalf of the user.

use crate::{
    error::{AppError, Result, Silence},
    ping, Core,
};
use axum::http::{HeaderMap, StatusCode};
use kame_protocol::{
    AiProfile, ClientEvent, DiscoveryResult, Node, NodeQuotasResponse, UpdateProviderConfig,
};
use reqwest::{redirect::Policy, Client, Method, RequestBuilder, Url};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{sync::LazyLock, time::Duration};

/// Longer than the remote's own provider tests take.
const TIMEOUT: Duration = Duration::from_secs(12);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const KEEPALIVE: Duration = Duration::from_secs(15);
/// Fits the largest screenshot, which is 32 MiB before Base64.
const MAX_RESPONSE: usize = 48 * 1024 * 1024;
/// More than anyone has; keeps a broken server from flooding the database.
const MAX_PROFILES: usize = 200;

#[derive(Clone)]
pub(crate) struct Remote {
    node_id: String,
    name: String,
    base: String,
    token: Option<String>,
    client: Client,
}

/// Reused across `Remote` instances so requests share connection pools and TLS state.
static SHARED_CLIENT: LazyLock<Client> = LazyLock::new(|| {
    // Without redirects the token can only ever reach the saved address.
    Client::builder()
        .redirect(Policy::none())
        .timeout(TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .tcp_keepalive(KEEPALIVE)
        .build()
        .expect("HTTP client configuration is valid")
});

/// Asks a server for a status at `path`. The inner error is of one that runs, but is
/// too old to have it.
pub(crate) async fn node_status<T: DeserializeOwned>(
    core: &Core,
    node_id: &str,
    path: &str,
    timeout: Duration,
) -> Result<Result<T, String>> {
    let remote = of(core, node_id).await?.ok_or_else(|| AppError::not_found("node", node_id))?;
    let request = remote.request(Method::GET, path).timeout(timeout);
    let response =
        request.send().await.map_err(|_| remote.failed("응답이 없거나 연결할 수 없습니다."))?;
    match response.status() {
        StatusCode::OK => response.json().await.map(Ok).map_err(|_| remote.unrecognized()),
        status @ StatusCode::NOT_FOUND => Ok(Err(remote.refused(status).message)),
        status => Err(remote.refused(status)),
    }
}

impl Remote {
    pub async fn open(core: &Core, node: &Node) -> Result<Self> {
        let name = node.name.clone();
        let Some(address) = node.address.as_deref() else {
            return Err(AppError::bad_request(format!(
                "'{name}' 서버의 주소가 없습니다. 서버 주소를 먼저 입력하세요."
            )));
        };
        let token = core.store.node_api_token(&node.id).await?;
        Self::connect(node.id.clone(), name, address, token)
    }

    /// For a server at an address, which need not be a registered node.
    pub fn connect(
        node_id: String,
        name: String,
        address: &str,
        token: Option<String>,
    ) -> Result<Self> {
        Ok(Self {
            node_id,
            base: ping::base_url(address).map_err(AppError::bad_request)?,
            token,
            name,
            client: SHARED_CLIENT.clone(),
        })
    }

    /// For requests that may carry secrets, so they only go to a paired server.
    fn require_token(self) -> Result<Self> {
        if self.token.is_some() {
            return Ok(self);
        }
        Err(self.unauthorized())
    }

    fn unauthorized(&self) -> AppError {
        let name = &self.name;
        let message = if self.token.is_some() {
            format!("'{name}' 서버가 API 토큰을 거부했습니다. 토큰이 올바른지 확인하세요.")
        } else {
            format!("'{name}' 서버의 API 토큰이 없습니다. 서버 설정에서 토큰을 입력하세요.")
        };
        AppError::new(StatusCode::UNAUTHORIZED, message)
    }

    pub fn failed(&self, what: impl std::fmt::Display) -> AppError {
        AppError::new(StatusCode::BAD_GATEWAY, format!("'{}' 서버 {what}", self.name))
    }

    pub fn unrecognized(&self) -> AppError {
        self.failed("응답이 kame-core의 형식이 아닙니다.")
    }

    /// Its URL, as [`ping::base_url`] gives it.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// The id of the node here.
    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    /// The address of a WebSocket there, which contains the token.
    pub fn socket_url(&self, path: &str, query: &[(&str, String)]) -> Result<Url> {
        // `http` becomes `ws`, and `https` becomes `wss`.
        let base = self.base.replacen("http", "ws", 1);
        let mut url = Url::parse(&format!("{base}{path}")).map_err(AppError::internal)?;
        url.query_pairs_mut()
            .extend_pairs(query)
            .extend_pairs(self.token.as_ref().map(|token| ("token", token)));
        Ok(url)
    }

    /// Why a request was turned down, going by the status alone.
    pub fn refused(&self, status: StatusCode) -> AppError {
        match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => self.unauthorized(),
            StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => {
                self.failed("버전이 이 기능을 지원하지 않습니다. kame-core를 업데이트하세요.")
            }
            _ => self.failed(format!("오류: {status}")),
        }
    }

    pub fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let request = self.client.request(method, format!("{}/api/v1{path}", self.base));
        match &self.token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }

    pub async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&UpdateProviderConfig>,
    ) -> Result<Value> {
        let mut request = self.request(method, path);
        if let Some(body) = body {
            request = request.json(body);
        }
        self.send(request).await
    }

    /// Sends a [`Self::request`] and returns the JSON it is answered with.
    pub async fn send(&self, request: RequestBuilder) -> Result<Value> {
        let (_, bytes) = self.fetch(request, MAX_RESPONSE).await?;
        serde_json::from_slice(&bytes).map_err(|_| self.unrecognized())
    }

    /// Sends a [`Self::request`] and returns a successful answer of up to `limit` bytes.
    pub async fn fetch(
        &self,
        request: RequestBuilder,
        limit: usize,
    ) -> Result<(HeaderMap, Vec<u8>)> {
        let unreachable = |error: reqwest::Error| {
            let reason = if error.is_timeout() { "응답 시간 초과" } else { "연결 실패" };
            let silence =
                if error.is_connect() { Silence::NotConnected } else { Silence::NoAnswer };
            let error = self.failed(format!(
                "({})에 연결할 수 없습니다: {reason}. 서버와 kame-core가 실행 중인지 확인하세요.",
                self.base
            ));
            AppError { silence: Some(silence), ..error }
        };
        let mut response = request.send().await.map_err(unreachable)?;
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(self.unauthorized());
        }
        let headers = std::mem::take(response.headers_mut());
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(unreachable)? {
            if bytes.len() + chunk.len() > limit {
                return Err(self.failed("응답이 너무 큽니다."));
            }
            bytes.extend_from_slice(&chunk);
        }
        if status.is_success() {
            return Ok((headers, bytes));
        }
        let body = serde_json::from_slice::<Value>(&bytes).ok();
        match body.as_ref().and_then(|b| b["error"].as_str()) {
            // The request itself was wrong, which the user can correct, or asks for
            // something the machine cannot do.
            Some(error) if status.is_client_error() || status == StatusCode::NOT_IMPLEMENTED => {
                Err(AppError::new(status, error))
            }
            Some(error) => Err(self.failed(format!("오류({status}): {error}"))),
            // `kame-core` explains itself; this comes from something in front of it.
            None => Err(self.refused(status)),
        }
    }

    pub async fn providers(&self) -> Result<Value> {
        self.call(Method::GET, "/settings/providers", None).await
    }

    pub async fn update_provider(
        &self,
        core: &Core,
        provider: &str,
        change: &UpdateProviderConfig,
    ) -> Result<Value> {
        let path = format!("/settings/providers/{provider}");
        let saved = self.call(Method::PUT, &path, Some(change)).await?;
        // The setting is saved either way; the next sync catches up.
        if let Err(error) = self.sync_and_announce(core).await {
            tracing::warn!(%error, node = self.node_id, "profile sync failed");
        }
        Ok(saved)
    }

    pub async fn test_provider(&self, provider: &str) -> Result<Value> {
        self.call(Method::POST, &format!("/settings/providers/{provider}/test"), None).await
    }

    pub async fn provider_models(&self, provider: &str) -> Result<Value> {
        self.call(Method::GET, &format!("/providers/{provider}/models"), None).await
    }

    pub async fn quotas(&self, refresh: bool) -> Result<NodeQuotasResponse> {
        let path = if refresh { "/quotas?refresh=1" } else { "/quotas" };
        let quotas = self.call(Method::GET, path, None).await?;
        let mut quotas: NodeQuotasResponse =
            serde_json::from_value(quotas).map_err(|_| self.unrecognized())?;
        quotas.providers.retain(|p| !crate::quota::is_hidden(&p.provider));
        // The remote knows itself by another id than we do.
        Ok(NodeQuotasResponse { node_id: self.node_id.clone(), ..quotas })
    }

    pub async fn discover(&self, core: &Core) -> Result<DiscoveryResult> {
        let found = self.call(Method::POST, "/discover", None).await?;
        self.sync_if_changed(core).await?;
        let mut profiles = core.store.profiles().await?;
        profiles.retain(|p| p.default_node_id.as_deref() == Some(&self.node_id));
        Ok(DiscoveryResult {
            node: core.store.node(&self.node_id).await?,
            detected: known(&found["detected"]),
            profiles,
        })
    }

    async fn sync_and_announce(&self, core: &Core) -> Result<()> {
        self.sync(core).await?;
        announce(core, &self.node_id).await
    }

    /// Like [`Self::sync`], but tells clients, and only when something changed.
    /// Returns whether it did.
    pub async fn sync_if_changed(&self, core: &Core) -> Result<bool> {
        let (_, changed) = self.sync_checked(core).await?;
        if changed {
            announce(core, &self.node_id).await?;
        }
        Ok(changed)
    }

    /// The remote machine as it describes itself.
    pub async fn own_node(&self) -> Result<Option<Node>> {
        if let Ok(node) = self.call(Method::GET, "/node", None).await {
            return Ok(serde_json::from_value(node).ok());
        }
        // Older servers cannot tell which node they are; it is usually the Main Host.
        let nodes = self.call(Method::GET, "/nodes", None).await?;
        Ok(known::<Node>(&nodes).into_iter().find(|n| n.is_main_host))
    }

    /// Copies the AIs that run on the remote machine. Returns how many.
    pub async fn sync(&self, core: &Core) -> Result<usize> {
        Ok(self.sync_checked(core).await?.0)
    }

    /// Like [`Self::sync`], but also returns whether anything changed here.
    async fn sync_checked(&self, core: &Core) -> Result<(usize, bool)> {
        let profiles = self.call(Method::GET, "/profiles", None).await?;
        if !profiles.is_array() {
            return Err(self.unrecognized());
        }
        // Without it there is no telling which profiles are its own, and those left
        // out would be deleted here.
        let own = self.own_node().await?;
        let mut profiles: Vec<AiProfile> = known(&profiles);
        // What the remote copied from others, possibly from us, is not its own.
        profiles.retain(|p| {
            let node = p.default_node_id.as_deref();
            !crate::store::is_synced(&p.id)
                && (node.is_none() || node == own.as_ref().map(|n: &Node| n.id.as_str()))
        });
        profiles.truncate(MAX_PROFILES);
        let count = profiles.len();
        let changed = core.store.sync_remote(&self.node_id, profiles, own.as_ref()).await?;
        Ok((count, changed))
    }
}

/// The items this version understands, so that a newer server still works.
pub(crate) fn known<T: serde::de::DeserializeOwned>(list: &Value) -> Vec<T> {
    let items = list.as_array().into_iter().flatten();
    items.filter_map(|item| T::deserialize(item).ok()).collect()
}

/// Makes clients load a node's state and profiles again.
pub(crate) async fn announce(core: &Core, node_id: &str) -> Result<()> {
    core.emit(ClientEvent::NodeStatus(core.store.node(node_id).await?));
    core.emit(ClientEvent::ProfilesUpdated { node_id: node_id.to_owned() });
    Ok(())
}

/// The server behind a node, or `None` when it is this one.
pub(crate) async fn of(core: &Core, node_id: &str) -> Result<Option<Remote>> {
    let node = core.store.node(node_id).await?;
    if node.id == core.local_node_id {
        return Ok(None);
    }
    Remote::open(core, &node).await?.require_token().map(Some)
}
