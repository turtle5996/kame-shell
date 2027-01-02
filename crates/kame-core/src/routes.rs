use crate::{
    activity::Activity,
    ai_update, attachments, automations, browse, browser, chat, checkpoints, compact, discord,
    discord_voice, discovery,
    error::{AppError, Result},
    failover, google, live_sync, mesh, overview, pair, permissions, persona, ping, preview, push,
    quota, remote,
    remote_exec::RemoteFile,
    settings, shared_memory, slack,
    store::{is_synced, non_empty},
    tasks, telegram, terminal, transfer, update, voice, voice_live, voice_live_files,
    voice_live_log, wol, workers, worktrees, AppState, Core,
};
use axum::{
    extract::{
        ws::{Message as Frame, WebSocket, WebSocketUpgrade},
        DefaultBodyLimit, FromRequestParts, Path, Query, Request, State,
    },
    http::{header, request::Parts, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
    Json, Router,
};
use chrono::{DateTime, Days, NaiveDate, TimeDelta, Utc};
use kame_node::{computer_use, ProjectRoot, MAX_FILE_BYTES};
use kame_protocol::*;
use serde::Deserialize;
use std::time::Duration;
use tokio::{
    sync::broadcast::error::RecvError,
    time::{Instant, MissedTickBehavior},
};
use tower_http::cors::CorsLayer;

/// Origins of the desktop webview on each platform, and of the Vite dev server.
const ALLOWED_ORIGINS: [&str; 5] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
    "http://localhost:1420",
    "http://127.0.0.1:1420",
];

pub fn router(core: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(ALLOWED_ORIGINS.map(HeaderValue::from_static))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE, header::RANGE])
        .expose_headers([header::CONTENT_RANGE, header::ACCEPT_RANGES, header::CONTENT_LENGTH]);

    let api = Router::new()
        .route("/node", get(own_node))
        .route("/discover", post(discover))
        .route("/pair", get(pairing_info))
        .route("/nodes/pair", post(pair_node))
        .route("/nodes", get(list_nodes).post(create_node))
        .route("/nodes/{id}", patch(update_node).delete(delete_node))
        .route("/nodes/{id}/ping", post(ping_node))
        .route("/nodes/{id}/sync", post(sync_node))
        .route("/nodes/{id}/discover", post(discover_on_node))
        .route("/nodes/{id}/settings/providers", get(list_node_providers))
        .route("/nodes/{id}/settings/providers/{provider}", put(update_node_provider))
        .route("/nodes/{id}/settings/providers/{provider}/test", post(test_node_provider))
        .route("/nodes/{id}/providers/{provider}/models", get(node_provider_models))
        .route("/nodes/{id}/set-main", post(set_main))
        .route("/nodes/{id}/heartbeat", post(heartbeat))
        .route("/nodes/{id}/computer-use/act", post(post_act))
        .route("/nodes/{id}/computer-use/lease", post(post_lease))
        .route("/nodes/{id}/computer-use/fence", post(post_fence))
        .route("/nodes/{id}/computer-use", patch(set_computer_use).post(use_computer))
        .route("/nodes/{id}/computer/warm", post(warm_computer))
        .route("/nodes/{id}/computer/run", post(run_computer))
        .route("/nodes/{id}/computer/control", post(control_computer))
        .route("/nodes/{id}/primary-ai", patch(set_primary_ai))
        .route("/nodes/{id}/files", delete(delete_file))
        .route("/nodes/{id}/files/tree", get(file_tree))
        .route("/nodes/{id}/files/content", get(read_file).put(write_file))
        .route("/nodes/{id}/files/download", get(download_file))
        .route("/nodes/{id}/files/mkdir", post(make_directory))
        .route("/nodes/{id}/files/rename", post(rename_file))
        .route("/nodes/{id}/files/duplicate", post(duplicate_file))
        .route("/nodes/{id}/git/diff", get(git_diff))
        .route("/projects", get(list_projects).post(create_project))
        .route("/projects/{id}", delete(delete_project))
        .route("/projects/{id}/files", get(|InProject(file): InProject| file_tree(file)))
        .route(
            "/projects/{id}/files/content",
            get(|InProject(file): InProject| read_file(file))
                .put(|InProject(file): InProject, body: Json<WriteFile>| write_file(file, body)),
        )
        .route("/projects/{id}/git/diff", get(|InProject(file): InProject| git_diff(file)))
        .route("/profiles", get(list_profiles).post(create_profile))
        .route("/profiles/{id}", patch(update_profile))
        .merge(persona::routes())
        .merge(shared_memory::routes())
        .merge(checkpoints::routes())
        .merge(permissions::routes())
        .merge(push::routes())
        .merge(browse::routes())
        .merge(browser::routes())
        .merge(failover::routes())
        .merge(mesh::routes())
        .merge(transfer::routes())
        .merge(update::routes())
        .merge(crate::mobile_update::routes())
        .merge(ai_update::routes())
        .merge(discord::routes())
        .merge(discord_voice::routes())
        .merge(telegram::routes())
        .merge(slack::routes())
        .merge(google::routes(core.clone()))
        .merge(attachments::routes())
        .merge(preview::routes())
        .merge(automations::routes())
        .merge(tasks::routes())
        .merge(wol::routes())
        .merge(workers::routes())
        .merge(overview::routes())
        .merge(worktrees::routes())
        .merge(crate::project_copy::routes())
        .merge(voice::routes())
        .merge(voice_live_log::routes())
        .merge(voice_live_files::routes())
        .merge(voice_live::music::routes())
        .merge(live_sync::routes())
        .route("/sessions", get(list_sessions).post(create_session))
        .route("/sessions/{id}", get(get_session).delete(delete_session))
        .route("/sessions/{id}/messages", get(list_messages).post(post_message))
        .route("/sessions/{id}/messages/{message_id}", delete(delete_message))
        .route("/sessions/{id}/cancel", post(cancel_reply))
        .route("/sessions/{id}/notify", post(notify_session))
        .route("/sessions/{id}/compact", post(compact_session))
        .route("/sessions/{id}/model", patch(switch_model))
        .route("/usage", get(usage_summary))
        .route("/usage/summary", get(usage_summary))
        .route("/quotas", get(own_quotas))
        .route("/nodes/{id}/quotas", get(node_quotas))
        .route("/settings/providers", get(list_providers))
        .route("/settings/providers/{provider}", put(update_provider))
        .route("/settings/providers/{provider}/test", post(test_provider))
        .route("/providers/{provider}/models", get(provider_models))
        // JSON escaping can double the size of a file.
        .layer(DefaultBodyLimit::max(MAX_FILE_BYTES as usize * 2 + 1024));

    Router::new()
        .nest("/api/v1", api)
        .route("/ws/client", get(client_ws))
        .route("/ws/browser", get(browser::connect))
        .route("/ws/nodes/{id}/browser", get(browser::connect_node))
        .route("/ws/voice/live", get(voice_live::connect))
        .route("/ws/nodes/{id}/terminal", get(terminal::connect))
        .route_layer(middleware::from_fn_with_state(core.clone(), authenticate))
        .route("/api/v1/health", get(health))
        .merge(automations::public_routes())
        .merge(google::public_routes())
        .layer(cors)
        .with_state(core)
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

async fn authenticate(
    State(core): State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response> {
    let header = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    // Browsers cannot set headers on a WebSocket, an `<img>` or an `<iframe>`,
    // so those may use `?token=`.
    let path = request.uri().path();
    let query = (header.is_none()
        && (path.starts_with("/ws/")
            || path == preview::PATH
            || path.starts_with("/api/v1/attachments/")
            || (path.starts_with("/api/v1/voice/live/files/") && path.ends_with("/download"))
            || (path.starts_with("/api/v1/voice/live/music/") && path.ends_with("/stream"))
            || (path.starts_with("/api/v1/nodes/") && path.ends_with("/files/download"))))
    .then(|| Query::<TokenQuery>::try_from_uri(request.uri()).ok()?.0.token)
    .flatten();
    let given = header.or(query.as_deref()).unwrap_or_default();
    if !constant_time_eq(given.as_bytes(), core.token.as_bytes()) {
        return Err(AppError::new(StatusCode::UNAUTHORIZED, "missing or invalid API token"));
    }
    Ok(next.run(request).await)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

async fn health() -> Json<Health> {
    Json(Health { service: "kame-core".into(), version: env!("CARGO_PKG_VERSION").into() })
}

// ---- nodes ----

async fn list_nodes(State(core): State<AppState>) -> Result<Json<Vec<Node>>> {
    Ok(Json(core.store.nodes().await?))
}

async fn create_node(
    State(core): State<AppState>,
    Json(body): Json<CreateNodeRequest>,
) -> Result<impl IntoResponse> {
    let node = core.store.create_node(body).await?;
    core.emit(ClientEvent::NodeStatus(node.clone()));
    Ok((StatusCode::CREATED, Json(node)))
}

/// The machine this server runs on, which other servers ask for when they sync.
async fn own_node(State(core): State<AppState>) -> Result<Json<Node>> {
    Ok(Json(core.store.node(&core.local_node_id).await?))
}

async fn pairing_info(State(core): State<AppState>) -> Result<Json<PairingInfo>> {
    Ok(Json(pair::info(&core).await?))
}

async fn pair_node(
    State(core): State<AppState>,
    Json(body): Json<PairNodeRequest>,
) -> Result<impl IntoResponse> {
    let node = pair::pair(&core, &body.pairing_code).await?;
    mesh::spawn_broadcast(core);
    Ok((StatusCode::CREATED, Json(node)))
}

async fn update_node(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateNodeRequest>,
) -> Result<Json<Node>> {
    let wol_changed = body.wol_enabled.is_some()
        || body.wol_mac.is_some()
        || body.wol_broadcast.is_some()
        || body.wol_relay_node_id.is_some();
    let node = core.store.update_node(&id, body).await?;
    if !node.has_gui {
        desktop_gate(&core, &id).set_consent(false);
        let _ = core.computer_sessions.control(&core, &id, ComputerControl::Abort);
    }
    core.emit(ClientEvent::NodeStatus(node.clone()));
    if wol_changed {
        // Any server may be the one that is asked to wake it.
        mesh::spawn_broadcast(core);
    }
    Ok(Json(node))
}

async fn delete_node(State(core): State<AppState>, Path(id): Path<String>) -> Result<StatusCode> {
    if id == core.local_node_id {
        return Err(AppError::bad_request("the machine running kame-core cannot be deleted"));
    }
    core.store.delete_node(&id).await?;
    // Profiles of this machine that were set to run there come back.
    core.store.adopt_profiles(&core.local_node_id).await?;
    // Its Discord binding is gone with it.
    core.discord_gateway.sync(&core).await;
    core.telegram_bots.sync(&core).await;
    core.slack_bots.sync(&core).await;
    core.emit(ClientEvent::NodeDeleted { node_id: id.clone() });
    core.emit(ClientEvent::ProfilesUpdated { node_id: id });
    Ok(StatusCode::NO_CONTENT)
}

async fn ping_node(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<NodePingResult>> {
    Ok(Json(ping::ping(&core, &id).await?))
}

async fn sync_node(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<NodePingResult>> {
    Ok(Json(ping::sync(&core, &id).await?))
}

async fn set_main(State(core): State<AppState>, Path(id): Path<String>) -> Result<Json<Node>> {
    let node = core.store.set_main_host(&id).await?;
    core.emit(ClientEvent::MainHostChanged { node_id: id });
    failover::follow(&core, &node.id).await?;
    mesh::spawn_broadcast(core);
    Ok(Json(node))
}

async fn heartbeat(State(core): State<AppState>, Path(id): Path<String>) -> Result<Json<Node>> {
    let (node, changed) = core.store.heartbeat(&id).await?;
    if changed {
        core.emit(ClientEvent::NodeStatus(node.clone()));
    }
    Ok(Json(node))
}

async fn set_primary_ai(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetPrimaryAi>,
) -> Result<Json<Node>> {
    let node = core.store.set_primary_ai(&id, &body.ai_profile_id).await?;
    core.emit(ClientEvent::NodeStatus(node.clone()));
    if node.id == core.local_node_id {
        // The others learn of it, so that every app shows the same.
        mesh::spawn_broadcast(core);
    } else {
        // The server itself has to know: it uses its main AI's memory.
        let (core, profile) = (core.clone(), body.ai_profile_id.clone());
        tokio::spawn(async move {
            if let Err(error) = mesh::tell_primary_ai(&core, &id, &profile).await {
                tracing::warn!(%error, node = id, "cannot tell a server its main AI");
            }
        });
    }
    Ok(Json(node))
}

// ---- computer use ----

pub(crate) fn desktop_gate(core: &Core, id: &str) -> std::sync::Arc<computer_use::ExecutionGate> {
    if id == core.local_node_id {
        return core.computer_gate.clone();
    }
    core.legacy_gates.lock().unwrap().entry(id.to_owned()).or_default().clone()
}

async fn set_computer_use(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetComputerUse>,
) -> Result<Json<Node>> {
    if !core.store.node(&id).await?.has_gui {
        return Err(kame_node::NodeError::NoGui(id).into());
    }
    if !body.computer_use_enabled {
        desktop_gate(&core, &id).set_consent(false);
        let _ = core.computer_sessions.control(&core, &id, ComputerControl::Abort);
    }
    let enabled = match remote::of(&core, &id).await? {
        Some(remote) => match remote.set_computer_use(body.computer_use_enabled).await {
            Ok(updated) => updated.computer_use_enabled,
            Err(_) if !body.computer_use_enabled => false,
            Err(error) => return Err(error),
        },
        None => body.computer_use_enabled,
    };
    let node = core.store.set_computer_use(&id, enabled).await?;
    desktop_gate(&core, &id).set_consent(enabled);
    if !enabled {
        let _ = core.computer_sessions.control(&core, &id, ComputerControl::Abort);
    }
    core.emit(ClientEvent::NodeStatus(node.clone()));
    Ok(Json(node))
}

async fn post_act(
    State(core): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(mut req): Json<ComputerActRequest>,
) -> Result<Json<ComputerActResponse>> {
    let cli = headers.contains_key("x-kame-wait-approval")
        && req.task_id.starts_with("cli-")
        && req.epoch == 1;
    if !cli {
        return computer_act(&core, &id, req).await.map(Json);
    }
    if req.approval_id.take().is_some_and(|id| !id.is_empty()) {
        return Err(AppError::bad_request("CLI wait cannot accept an approval_id"));
    }
    let mut reply = computer_act(&core, &id, req.clone()).await?;
    if reply.status != ComputerActStatus::NeedsApproval {
        return Ok(Json(reply));
    }
    let challenge = reply
        .approval_id
        .take()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::conflict("missing approval challenge"))?;
    use crate::computer_session::{ComputerSessions, Status};
    let (mut session, _guard) = ComputerSessions::cli(&core, &id, req.task_id.clone())?;
    session.wait_lease().await?;
    let answer = session.await_node_confirm(challenge.clone());
    session.emit_status(
        &core,
        "confirming",
        Status {
            confirm_prompt: Some(
                reply.approval_summary.clone().unwrap_or_else(|| "이 동작을 실행할까요?".into()),
            ),
            ..Default::default()
        },
    );
    let approved = tokio::select! {
        biased;
        _=session.interrupted()=>false,
        answer=tokio::time::timeout(Duration::from_secs(60),answer)=>matches!(answer,Ok(Ok(true))),
    };
    session.forget_confirm();
    if !approved || session.is_aborted() || session.epoch() != req.epoch {
        reply.status = ComputerActStatus::Canceled;
        reply.error = Some("denied, canceled or timed out".into());
        return Ok(Json(reply));
    }
    req.approval_id = Some(challenge);
    let mut result = computer_act(&core, &id, req).await?;
    result.approval_id = None;
    Ok(Json(result))
}

async fn post_lease(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ComputerLeaseRequest>,
) -> Result<Json<ComputerLeaseResponse>> {
    computer_use::authorize(&core.store.node(&id).await?)?;
    computer_lease(&core, &id, req).await.map(Json)
}

async fn post_fence(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ComputerFenceRequest>,
) -> Result<Json<()>> {
    computer_fence(&core, &id, req).await.map(Json)
}

pub(crate) async fn computer_fence(
    core: &AppState,
    id: &str,
    req: ComputerFenceRequest,
) -> Result<()> {
    desktop_gate(core, id).fence(req.clone());
    if id != core.local_node_id {
        let remote = remote::of(core, id).await?.ok_or_else(|| AppError::not_found("node", id))?;
        remote.computer_fence(&req).await?;
    }
    Ok(())
}

pub(crate) async fn computer_lease(
    core: &AppState,
    id: &str,
    req: ComputerLeaseRequest,
) -> Result<ComputerLeaseResponse> {
    if id == core.local_node_id {
        return Ok(core.computer_gate.handle_lease(req));
    }
    let remote = remote::of(core, id).await?.ok_or_else(|| AppError::not_found("node", id))?;
    Ok(remote
        .computer_lease(&req)
        .await?
        .unwrap_or_else(|| desktop_gate(core, id).handle_lease(req)))
}

pub(crate) async fn computer_act(
    core: &AppState,
    id: &str,
    req: ComputerActRequest,
) -> Result<ComputerActResponse> {
    let node = core.store.node(id).await?;
    computer_use::authorize(&node)?;
    let remote = remote::of(core, id).await?;
    let _activity = Activity::begin(core, id, "computer_use").await?;
    let pointer = pointer_event(id, &req.action);
    let reply = if let Some(remote) = remote {
        if let Some(reply) = remote.computer_act(&req).await? {
            reply
        } else {
            // Finish identity discovery before the gate's final cancellation check.
            let own_id = remote.own_id().await?;
            let action = req.action.clone();
            let forward = Box::pin(async move {
                remote
                    .use_computer_at(&own_id, &action)
                    .await
                    .and_then(|value| remote.decode(value))
                    .map_err(|e| kame_node::NodeError::ComputerUse(e.message))
            });
            computer_use::execute_legacy(&desktop_gate(core, id), &node, req, forward).await?
        }
    } else {
        computer_use::execute_gated(&core.computer_gate, core.computer.clone(), &node, req).await?
    };
    if reply.status == ComputerActStatus::Done {
        if let Some(event) = pointer {
            core.emit(event);
        }
    }
    Ok(reply)
}

async fn warm_computer(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let warmed = voice_live::fast_cu::warm_for_node(&core, &id).await?;
    Ok(Json(serde_json::json!({"ok":true,"warmed":warmed})))
}

#[derive(Deserialize)]
struct DirectRun {
    goal: String,
    #[serde(rename = "source")]
    _source: Option<String>,
}

async fn run_computer(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<DirectRun>,
) -> Result<Json<serde_json::Value>> {
    let result = voice_live::fast_cu::run_direct(&core, &id, &request.goal).await?;
    Ok(Json(
        serde_json::json!({"ok":true,"reflex":result.reflex,"steered":result.steered,"summary":result.summary}),
    ))
}

async fn use_computer(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(action): Json<ComputerUseAction>,
) -> Result<Json<ComputerUseResult>> {
    computer_action(&core, &id, &action).await.map(Json)
}

/// Stops, redirects or answers the computer task this server runs on a node.
async fn control_computer(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(control): Json<ComputerControl>,
) -> Result<StatusCode> {
    core.computer_sessions.control(&core, &id, control)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Runs a Computer Use action on a node, here or on its own server.
pub(crate) async fn computer_action(
    core: &AppState,
    node_id: &str,
    action: &ComputerUseAction,
) -> Result<ComputerUseResult> {
    let node = core.store.node(node_id).await?;
    let remote = remote::of(core, &node.id).await?;
    // Refused actions never reach the node, so they are not activity either.
    computer_use::authorize(&node)?;
    // Remote v1 inputs must not bypass a lease held in this hub for an older node.
    if remote.is_some()
        && !matches!(
            action,
            ComputerUseAction::Observe { .. }
                | ComputerUseAction::Screenshot
                | ComputerUseAction::FindText { .. }
                | ComputerUseAction::ListWindows
        )
    {
        let mut lease = ComputerLeaseRequest {
            task_id: uuid::Uuid::new_v4().to_string(),
            ttl_ms: 30000,
            release: false,
        };
        if !computer_lease(core, node_id, lease.clone()).await?.granted {
            return Err(AppError::conflict("desktop is busy"));
        }
        let req = ComputerActRequest {
            task_id: lease.task_id.clone(),
            seq: 1,
            epoch: 1,
            action: action.clone(),
            approval_id: None,
            target_label: None,
        };
        let reply = computer_act(core, node_id, req).await;
        lease.release = true;
        let _ = computer_lease(core, node_id, lease).await;
        let reply = reply?;
        return match reply.status {
            ComputerActStatus::Done => {
                reply.result.ok_or_else(|| AppError::conflict("missing desktop result"))
            }
            ComputerActStatus::NeedsApproval => {
                Err(AppError::new(StatusCode::FORBIDDEN, "approval required via computer-use/act"))
            }
            _ => Err(AppError::conflict("input canceled")),
        };
    }
    let _activity = Activity::begin(core, &node.id, "computer_use").await?;
    let result = match remote {
        // The user's consent given on that machine is checked there as well.
        Some(remote) => {
            remote.decode(remote.use_computer_at(&remote.own_id().await?, action).await?)?
        }
        None => core
            .computer_gate
            .execute_v1(core.computer.clone(), &node, action.clone())
            .await?
            .ok_or_else(|| {
                AppError::conflict("컴퓨터가 다른 작업에서 사용 중이거나 중단되었습니다.")
            })?,
    };
    if let Some(event) = pointer_event(node_id, action) {
        core.emit(event);
    }
    Ok(result)
}

/// What the virtual cursor shows for an action; none for those without input.
fn pointer_event(node_id: &str, action: &ComputerUseAction) -> Option<ClientEvent> {
    let preview = |text: &str| Some(text.chars().take(40).collect::<String>());
    let (action, x, y, text) = match action {
        ComputerUseAction::Open { target } => ("open", None, None, preview(target)),
        ComputerUseAction::ClickVerified { x, y, .. } | ComputerUseAction::Click { x, y } => {
            ("click", Some(*x), Some(*y), None)
        }
        ComputerUseAction::DoubleClick { x, y } => ("double_click", Some(*x), Some(*y), None),
        ComputerUseAction::RightClick { x, y } => ("right_click", Some(*x), Some(*y), None),
        ComputerUseAction::Scroll { x, y, .. } => ("scroll", Some(*x), Some(*y), None),
        ComputerUseAction::TypeText { text } => ("type", None, None, preview(text)),
        ComputerUseAction::Hotkey { keys } => ("hotkey", None, None, Some(keys.join("+"))),
        ComputerUseAction::Observe { .. }
        | ComputerUseAction::InvokeElement { .. }
        | ComputerUseAction::SetElementValue { .. }
        | ComputerUseAction::Screenshot
        | ComputerUseAction::FindText { .. }
        | ComputerUseAction::ListWindows => return None,
    };
    Some(ClientEvent::ComputerPointer {
        node_id: node_id.to_string(),
        action: action.into(),
        x,
        y,
        text_preview: text,
    })
}

// ---- files ----

#[derive(Deserialize)]
struct FileQuery {
    /// Not needed where it is part of the path.
    project_id: Option<String>,
    worktree_id: Option<String>,
    #[serde(default)]
    path: String,
}

/// The path named by the request, with the project that is its sandbox.
enum ProjectFile {
    Local(ProjectRoot, String),
    Remote(RemoteFile),
}

impl ProjectFile {
    async fn open(
        core: &AppState,
        node_id: &str,
        project_id: String,
        worktree_id: Option<String>,
        path: String,
    ) -> Result<Self> {
        let node = core.store.node(node_id).await?;
        let worktree_id = non_empty(worktree_id);
        if let Some(remote) = remote::of(core, node_id).await? {
            let file = RemoteFile::open(core, remote, &node, project_id, worktree_id, path);
            return Ok(Self::Remote(file.await?));
        }
        let project = core.store.project(&project_id).await?;
        if project.node_id != node_id {
            return Err(AppError::bad_request("the project is on a different node"));
        }
        let worktree = worktrees::scope(&core.store, &project, worktree_id).await?;
        Ok(Self::Local(worktrees::open(&project, worktree.as_ref())?, path))
    }
}

/// The id in the path of a request, and its query.
async fn file_query(parts: &mut Parts, core: &AppState) -> Result<(String, FileQuery)> {
    let Path(id) = Path::<String>::from_request_parts(parts, core)
        .await
        .map_err(|e| AppError::bad_request(e.body_text()))?;
    let Query(query) = Query::<FileQuery>::from_request_parts(parts, core)
        .await
        .map_err(|e| AppError::bad_request(e.body_text()))?;
    Ok((id, query))
}

/// For URLs that begin with the node.
impl FromRequestParts<AppState> for ProjectFile {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, core: &AppState) -> Result<Self> {
        let (node_id, query) = file_query(parts, core).await?;
        let project_id =
            query.project_id.ok_or_else(|| AppError::bad_request("project_id is required"))?;
        Self::open(core, &node_id, project_id, query.worktree_id, query.path).await
    }
}

/// For URLs that begin with the project, wherever it is.
struct InProject(ProjectFile);

impl FromRequestParts<AppState> for InProject {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, core: &AppState) -> Result<Self> {
        let (id, query) = file_query(parts, core).await?;
        let node_id = core.store.project(&id).await?.node_id;
        ProjectFile::open(core, &node_id, id, query.worktree_id, query.path).await.map(Self)
    }
}

async fn file_tree(file: ProjectFile) -> Result<Response> {
    Ok(match file {
        ProjectFile::Local(root, path) => Json(root.tree(&path).await?).into_response(),
        ProjectFile::Remote(file) => {
            Json(file.call(Method::GET, "files/tree", None::<&()>).await?).into_response()
        }
    })
}

async fn read_file(file: ProjectFile) -> Result<Response> {
    Ok(match file {
        ProjectFile::Local(root, path) => Json(root.read(&path).await?).into_response(),
        ProjectFile::Remote(file) => {
            Json(file.call(Method::GET, "files/content", None::<&()>).await?).into_response()
        }
    })
}

async fn download_file(file: ProjectFile) -> Result<Response> {
    let (path, bytes) = match file {
        ProjectFile::Local(root, path) => {
            let bytes = root.read_bytes(&path, kame_protocol::MAX_TRANSFER_BYTES).await?;
            (path, bytes)
        }
        ProjectFile::Remote(file) => file.download().await?,
    };
    let mut headers = HeaderMap::new();
    headers
        .insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/octet-stream"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, header::HeaderValue::from_static("no-referrer"));
    if let Ok(value) =
        header::HeaderValue::from_str(&preview::content_disposition(std::path::Path::new(&path)))
    {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    Ok((headers, bytes).into_response())
}

async fn write_file(file: ProjectFile, Json(body): Json<WriteFile>) -> Result<Response> {
    Ok(match file {
        ProjectFile::Local(root, path) => {
            Json(root.write(&path, body.content).await?).into_response()
        }
        ProjectFile::Remote(file) => {
            Json(file.call(Method::PUT, "files/content", Some(&body)).await?).into_response()
        }
    })
}

async fn make_directory(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MakeDirectory>,
) -> Result<(StatusCode, Json<ChangedPath>)> {
    let (project, worktree) = (body.project_id.clone(), body.worktree_id.clone());
    let made = match ProjectFile::open(&core, &id, project, worktree, body.path.clone()).await? {
        ProjectFile::Local(root, path) => ChangedPath { path: root.mkdir(&path).await? },
        ProjectFile::Remote(file) => file.change("files/mkdir", &body).await?,
    };
    Ok((StatusCode::CREATED, Json(made)))
}

async fn rename_file(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RenameFile>,
) -> Result<Json<ChangedPath>> {
    let (project, worktree) = (body.project_id.clone(), body.worktree_id.clone());
    Ok(Json(match ProjectFile::open(&core, &id, project, worktree, body.from.clone()).await? {
        ProjectFile::Local(root, from) => ChangedPath { path: root.rename(&from, &body.to).await? },
        ProjectFile::Remote(file) => file.change("files/rename", &body).await?,
    }))
}

async fn duplicate_file(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DuplicateFile>,
) -> Result<(StatusCode, Json<ChangedPath>)> {
    let (project, worktree) = (body.project_id.clone(), body.worktree_id.clone());
    let copy = match ProjectFile::open(&core, &id, project, worktree, body.path.clone()).await? {
        ProjectFile::Local(root, path) => ChangedPath { path: root.duplicate(&path).await? },
        ProjectFile::Remote(file) => file.change("files/duplicate", &body).await?,
    };
    Ok((StatusCode::CREATED, Json(copy)))
}

async fn delete_file(file: ProjectFile) -> Result<StatusCode> {
    match file {
        ProjectFile::Local(root, path) => root.delete(&path).await?,
        ProjectFile::Remote(file) => file.delete().await?,
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn git_diff(file: ProjectFile) -> Result<Response> {
    Ok(match file {
        ProjectFile::Local(root, path) => Json(root.git_diff(&path).await?).into_response(),
        ProjectFile::Remote(file) => {
            Json(file.call(Method::GET, "git/diff", None::<&()>).await?).into_response()
        }
    })
}

// ---- projects ----

async fn list_projects(State(core): State<AppState>) -> Result<Json<Vec<Project>>> {
    Ok(Json(core.repo_ids.fill(core.store.projects().await?)))
}

async fn create_project(
    State(core): State<AppState>,
    Json(body): Json<CreateProject>,
) -> Result<impl IntoResponse> {
    let project = browse::create_project(&core, body).await?;
    core.emit(ClientEvent::ProjectsUpdated {});
    Ok((StatusCode::CREATED, Json(project)))
}

async fn delete_project(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    let project = core.store.project(&id).await?;
    core.store.delete_project(&id).await?;
    // Its node would bring it back when it resyncs, so remember it is gone.
    if project.node_id != core.local_node_id {
        core.store.record_deleted_project(&project.node_id, &project.root_path).await?;
        let notify = (core.clone(), project.node_id, project.root_path);
        tokio::spawn(async move {
            crate::failover::notify_deleted(&notify.0, &notify.1, &notify.2).await
        });
    }
    core.emit(ClientEvent::ProjectsUpdated {});
    Ok(StatusCode::NO_CONTENT)
}

// ---- profiles ----

async fn list_profiles(State(core): State<AppState>) -> Result<Json<Vec<AiProfile>>> {
    Ok(Json(core.store.profiles().await?))
}

async fn create_profile(
    State(core): State<AppState>,
    Json(mut body): Json<CreateProfile>,
) -> Result<impl IntoResponse> {
    if body.default_node_id.as_deref().is_none_or(|id| id.trim().is_empty()) {
        body.default_node_id = Some(core.local_node_id.clone());
    }
    Ok((StatusCode::CREATED, Json(core.store.create_profile(body).await?)))
}

async fn update_profile(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(mut body): Json<UpdateProfile>,
) -> Result<Json<AiProfile>> {
    if body.default_node_id.as_deref().is_some_and(|id| id.trim().is_empty()) {
        body.default_node_id = Some(core.local_node_id.clone());
    }
    Ok(Json(core.store.update_profile(&id, body).await?))
}

// ---- sessions ----

#[derive(Deserialize)]
struct SessionQuery {
    project_id: Option<String>,
    ai_profile_id: Option<String>,
}

async fn list_sessions(
    State(core): State<AppState>,
    Query(q): Query<SessionQuery>,
) -> Result<Json<Vec<Session>>> {
    let sessions = core.store.sessions(q.project_id.as_deref(), q.ai_profile_id.as_deref()).await?;
    Ok(Json(sessions.into_iter().map(|session| with_busy(&core, session)).collect()))
}

async fn get_session(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Session>> {
    Ok(Json(with_busy(&core, core.store.session(&id).await?)))
}

fn with_busy(core: &Core, session: Session) -> Session {
    let busy_since = chat::busy_info(core, &session.id);
    Session { busy: busy_since.is_some(), busy_since, ..session }
}

async fn create_session(
    State(core): State<AppState>,
    Json(body): Json<CreateSession>,
) -> Result<impl IntoResponse> {
    Ok((StatusCode::CREATED, Json(core.store.create_session(body).await?)))
}

async fn switch_model(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SwitchModel>,
) -> Result<Json<Session>> {
    Ok(Json(with_busy(&core, core.store.switch_model(&id, body).await?)))
}

async fn list_messages(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<Message>>> {
    core.store.session(&id).await?;
    Ok(Json(core.store.messages(&id, 500).await?))
}

async fn post_message(
    State(core): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<PostMessage>,
) -> Result<Json<PostMessageResponse>> {
    // Dropped with this request if the server that sent it goes away.
    let _relayed = headers.contains_key(workers::FORWARDED).then(|| core.push.relay(&id));
    // Phones are told even when the client does not wait for the reply.
    let reply = tokio::spawn(async move {
        let reply = chat::send(core.clone(), id, body.content, body.attachments).await?;
        push::reply_done(&core, &reply.assistant_message).await;
        Ok::<_, AppError>(reply)
    });
    Ok(Json(reply.await.map_err(AppError::internal)??))
}

async fn notify_session(
    State(core): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<NotifySessionRequest>,
) -> Result<Json<Message>> {
    let forwarded = headers.contains_key(workers::FORWARDED);
    let message = chat::notify_session(&core, &id, &body.content, forwarded).await?;
    if !forwarded {
        push::reply_done(&core, &message).await;
    }
    Ok(Json(message))
}

async fn cancel_reply(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CancelResponse>> {
    Ok(Json(CancelResponse { canceled: chat::cancel(&core, &id).await? }))
}

async fn compact_session(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CompactResponse>> {
    Ok(Json(compact::run(&core, &id).await?))
}

async fn delete_session(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    if chat::busy_info(&core, &id).is_some() {
        return Err(AppError::conflict("session is running"));
    }
    core.store.delete_session(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_message(
    State(core): State<AppState>,
    Path((session_id, message_id)): Path<(String, String)>,
) -> Result<StatusCode> {
    if chat::busy_info(&core, &session_id).is_some() {
        return Err(AppError::conflict("session is running"));
    }
    core.store.delete_session_message(&session_id, &message_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- provider settings ----

async fn list_providers(State(core): State<AppState>) -> Result<Json<Vec<ProviderStatus>>> {
    // One that is shown as installed should be usable as well.
    discovery::attach_and_announce(&core).await?;
    Ok(Json(settings::list(&core.store, core.providers.as_ref()).await?))
}

async fn update_provider(
    State(core): State<AppState>,
    Path(provider): Path<String>,
    Json(body): Json<UpdateProviderConfig>,
) -> Result<Json<ProviderStatus>> {
    let status = settings::update(&core, settings::parse(&provider)?, body).await?;
    // A new key or path can make an AI available.
    discovery::run_and_announce(&core).await?;
    Ok(Json(status))
}

async fn test_provider(
    State(core): State<AppState>,
    Path(provider): Path<String>,
) -> Result<Json<ProviderTestResult>> {
    Ok(Json(settings::test(&core, settings::parse(&provider)?).await?))
}

async fn provider_models(
    State(core): State<AppState>,
    Path(provider): Path<String>,
) -> Result<Json<ProviderModels>> {
    Ok(Json(settings::models(&core, settings::parse(&provider)?).await?))
}

async fn discover(State(core): State<AppState>) -> Result<Json<DiscoveryResult>> {
    Ok(Json(discovery::run_and_announce(&core).await?))
}

// The same for any node: handled here for this machine, else by the node's own server.

async fn discover_on_node(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DiscoveryResult>> {
    match remote::of(&core, &id).await? {
        Some(remote) => Ok(Json(remote.discover(&core).await?)),
        None => discover(State(core)).await,
    }
}

async fn list_node_providers(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response> {
    Ok(match remote::of(&core, &id).await? {
        Some(remote) => {
            let statuses = remote.providers().await?;
            // The settings can be shown either way; the next sync catches up.
            if let Err(error) = sync_listed(&core, &remote, &remote::known(&statuses)).await {
                tracing::warn!(%error, node = id, "profile sync failed");
            }
            Json(statuses).into_response()
        }
        None => list_providers(State(core)).await?.into_response(),
    })
}

/// Copies the AIs of a node whose providers were just listed.
async fn sync_listed(
    core: &Core,
    remote: &remote::Remote,
    statuses: &[ProviderStatus],
) -> Result<()> {
    let mut profiles = core.store.profiles().await?;
    profiles.retain(|p| is_synced(&p.id) && p.default_node_id.as_deref() == Some(remote.node_id()));
    let is_missing = statuses.iter().any(|s| {
        s.configured
            && discovery::is_preset_provider(s.provider)
            && !profiles.iter().any(|p| p.provider == s.provider)
    });
    if is_missing {
        // Older servers do not attach new AIs when they list their providers.
        remote.discover(core).await?;
    } else {
        remote.sync_if_changed(core).await?;
    }
    Ok(())
}

async fn update_node_provider(
    State(core): State<AppState>,
    Path((id, provider)): Path<(String, String)>,
    Json(body): Json<UpdateProviderConfig>,
) -> Result<Response> {
    // Checked here too, as the name becomes part of the remote URL.
    let known = settings::parse(&provider)?;
    Ok(match remote::of(&core, &id).await? {
        Some(remote) => {
            Json(remote.update_provider(&core, known.as_str(), &body).await?).into_response()
        }
        None => update_provider(State(core), Path(provider), Json(body)).await?.into_response(),
    })
}

async fn test_node_provider(
    State(core): State<AppState>,
    Path((id, provider)): Path<(String, String)>,
) -> Result<Response> {
    let known = settings::parse(&provider)?;
    Ok(match remote::of(&core, &id).await? {
        Some(remote) => Json(remote.test_provider(known.as_str()).await?).into_response(),
        None => test_provider(State(core), Path(provider)).await?.into_response(),
    })
}

async fn node_provider_models(
    State(core): State<AppState>,
    Path((id, provider)): Path<(String, String)>,
) -> Result<Response> {
    let known = settings::parse(&provider)?;
    Ok(match remote::of(&core, &id).await? {
        Some(remote) => Json(remote.provider_models(known.as_str()).await?).into_response(),
        None => provider_models(State(core), Path(provider)).await?.into_response(),
    })
}

// ---- usage ----

#[derive(Deserialize)]
struct UsageQuery {
    from: Option<String>,
    to: Option<String>,
    group_by: Option<String>,
    /// How far the user's clock is ahead of UTC. Days begin and end by it.
    tz_offset_minutes: Option<i32>,
}

/// The offsets that exist on earth.
const TZ_OFFSETS: std::ops::RangeInclusive<i32> = -720..=840;

async fn usage_summary(
    State(core): State<AppState>,
    Query(q): Query<UsageQuery>,
) -> Result<Json<UsageSummary>> {
    let offset = q.tz_offset_minutes.unwrap_or(0).clamp(*TZ_OFFSETS.start(), *TZ_OFFSETS.end());
    let from = q.from.as_deref().map(|t| parse_time(t, false, offset)).transpose()?;
    let to = q.to.as_deref().map(|t| parse_time(t, true, offset)).transpose()?;
    let group_by = q.group_by.as_deref().unwrap_or("model");
    Ok(Json(core.store.usage_summary(from, to, group_by, offset).await?))
}

#[derive(Deserialize)]
struct QuotaQuery {
    refresh: Option<String>,
}

impl QuotaQuery {
    fn refresh(&self) -> bool {
        matches!(self.refresh.as_deref(), Some("1" | "true"))
    }
}

/// The limits of the AIs on this machine, which other servers ask for.
async fn own_quotas(
    State(core): State<AppState>,
    Query(q): Query<QuotaQuery>,
) -> Result<Json<NodeQuotasResponse>> {
    Ok(Json(quota::local(&core, q.refresh()).await?))
}

async fn node_quotas(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<QuotaQuery>,
) -> Result<Json<NodeQuotasResponse>> {
    Ok(Json(match remote::of(&core, &id).await? {
        Some(remote) => remote.quotas(q.refresh()).await?,
        None => quota::local(&core, q.refresh()).await?,
    }))
}

/// RFC 3339, or a date in the zone `offset` minutes ahead of UTC. A date used as
/// the end includes that whole day.
fn parse_time(text: &str, is_end: bool, offset: i32) -> Result<DateTime<Utc>> {
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Ok(time.to_utc());
    }
    text.parse::<NaiveDate>()
        .ok()
        .and_then(|day| day.checked_add_days(Days::new(is_end.into())))
        .and_then(|day| day.and_hms_opt(0, 0, 0))
        .and_then(|time| time.and_utc().checked_sub_signed(TimeDelta::minutes(offset.into())))
        .ok_or_else(|| AppError::bad_request(format!("not a date or RFC 3339 time: {text}")))
}

// ---- WebSocket ----

async fn client_ws(State(core): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    // Clients only ever send control frames.
    upgrade.max_message_size(4096).on_upgrade(move |socket| push_events(core, socket))
}

/// How often an idle event stream is checked, so that dead sockets do not linger.
const KEEPALIVE: Duration = Duration::from_secs(20);
/// Drop silent connections that fail to answer pings across two keepalive cycles.
const PING_TIMEOUT: Duration = Duration::from_secs(45);

/// Sends the state of every node, then each event as it happens.
async fn push_events(core: AppState, mut socket: WebSocket) {
    // Subscribed before the snapshot, so nothing falls in between.
    let mut events = core.events.subscribe();
    let Ok(nodes) = core.store.nodes().await else { return };
    for node in nodes {
        if send_event(&mut socket, &ClientEvent::NodeStatus(node)).await.is_err() {
            return;
        }
    }
    for status in core.computer_sessions.snapshot() {
        if send_event(&mut socket, &status).await.is_err() {
            return;
        }
    }
    let mut keepalive = tokio::time::interval_at(Instant::now() + KEEPALIVE, KEEPALIVE);
    keepalive.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut last_rx = Instant::now();
    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                if last_rx.elapsed() > PING_TIMEOUT { return }
                if socket.send(Frame::Ping(Default::default())).await.is_err() { return }
            }
            event = events.recv() => match event {
                Ok(event) => if send_event(&mut socket, &event).await.is_err() { return },
                // Reconnecting restores the current computer session snapshot.
                Err(RecvError::Lagged(_)) => return,
                Err(RecvError::Closed) => return,
            },
            frame = socket.recv() => match frame {
                Some(Ok(Frame::Close(_)) | Err(_)) | None => return,
                Some(Ok(Frame::Text(text))) => {
                    last_rx = Instant::now();
                    if text == "ping" && socket.send(Frame::Text("pong".into())).await.is_err() {
                        return;
                    }
                }
                Some(Ok(_)) => { last_rx = Instant::now(); }
            },
        }
    }
}

async fn send_event(socket: &mut WebSocket, event: &ClientEvent) -> Result<(), axum::Error> {
    let json = serde_json::to_string(event).map_err(axum::Error::new)?;
    socket.send(Frame::text(json)).await
}

#[cfg(test)]
mod pointer_tests {
    use super::*;

    #[test]
    fn only_input_actions_move_the_pointer() {
        assert!(pointer_event("n", &ComputerUseAction::Screenshot).is_none());
        let open = ComputerUseAction::Open { target: "Safari".into() };
        let json = serde_json::to_value(pointer_event("n", &open).unwrap()).unwrap();
        assert_eq!(json["data"]["action"], "open");
        assert_eq!(json["data"]["text_preview"], "Safari");
        let click = pointer_event("n", &ComputerUseAction::Click { x: 3, y: 4 }).unwrap();
        let json = serde_json::to_value(click).unwrap();
        assert_eq!(json["type"], "computer.pointer");
        assert_eq!(json["data"]["x"], 3);
        for (action, name) in [
            (ComputerUseAction::DoubleClick { x: 3, y: 4 }, "double_click"),
            (ComputerUseAction::RightClick { x: 3, y: 4 }, "right_click"),
            (ComputerUseAction::Scroll { x: 3, y: 4, delta_x: 0, delta_y: -5 }, "scroll"),
        ] {
            let json = serde_json::to_value(pointer_event("n", &action).unwrap()).unwrap();
            assert_eq!(json["data"]["action"], name);
            assert_eq!((&json["data"]["x"], &json["data"]["y"]), (&3.into(), &4.into()));
        }
        let keys = ComputerUseAction::Hotkey { keys: vec!["cmd".into(), "t".into()] };
        let json = serde_json::to_value(pointer_event("n", &keys).unwrap()).unwrap();
        assert_eq!(json["data"]["text_preview"], "cmd+t");
    }
}
