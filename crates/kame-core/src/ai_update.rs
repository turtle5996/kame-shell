//! Daily version checks and remote updates for installed AI CLIs on each server.

use crate::{
    error::{AppError, Result},
    remote, AppState, Core,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use futures::future::join_all;
use kame_protocol::*;
use reqwest::{Client, Method};
use std::{
    collections::HashMap,
    path::PathBuf,
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{process::Command, task::JoinSet, time::timeout};

/// How often installed AI CLIs are checked for updates automatically.
const DAILY_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Delay before the first automatic check after server startup.
const INITIAL_DELAY: Duration = Duration::from_secs(15);
/// Reuse a recent check when the client didn't ask for a forced refresh.
const CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const REMOTE_TIMEOUT: Duration = Duration::from_secs(4);
const UPDATE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_OUTPUT_CHARS: usize = 600;

struct CliSpec {
    provider: Provider,
    name: &'static str,
    npm_package: Option<&'static str>,
    /// True when the CLI updates itself via `<binary> update`.
    self_update: bool,
}

const SPECS: &[CliSpec] = &[
    CliSpec {
        provider: Provider::ClaudeCli,
        name: "Claude Code",
        npm_package: Some("@anthropic-ai/claude-code"),
        self_update: true,
    },
    CliSpec {
        provider: Provider::AgyCli,
        name: "Antigravity",
        npm_package: None,
        self_update: true,
    },
    CliSpec {
        provider: Provider::CodexCli,
        name: "Codex",
        npm_package: Some("@openai/codex"),
        self_update: false,
    },
    CliSpec {
        provider: Provider::GeminiCli,
        name: "Gemini CLI",
        npm_package: Some("@google/gemini-cli"),
        self_update: false,
    },
    CliSpec {
        provider: Provider::OpencodeCli,
        name: "OpenCode",
        npm_package: Some("opencode-ai"),
        self_update: false,
    },
];

fn spec_for(provider: Provider) -> Option<&'static CliSpec> {
    SPECS.iter().find(|s| s.provider == provider)
}

fn update_command_label(spec: &CliSpec) -> String {
    if spec.self_update {
        let bin = match spec.provider {
            Provider::ClaudeCli => "claude",
            Provider::AgyCli => "agy",
            _ => "cli",
        };
        format!("{bin} update")
    } else if let Some(pkg) = spec.npm_package {
        format!("npm install -g {pkg}@latest")
    } else {
        String::new()
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/ai-updates/status", get(own_status))
        .route("/ai-updates/cluster", get(cluster_status))
        .route("/nodes/{id}/ai-updates", post(trigger_update))
}

#[derive(Default)]
struct StateInner {
    checked_at: Option<String>,
    checked_instant: Option<Instant>,
    clis: Vec<AiCliStatus>,
    progress: HashMap<Provider, Progress>,
}

#[derive(Default, Clone)]
struct Progress {
    updating: bool,
    last_message: Option<String>,
}

#[derive(Default)]
pub(crate) struct AiUpdates {
    inner: Mutex<StateInner>,
    /// Prevents concurrent scans from hammering npm/CLI probes.
    scanning: tokio::sync::Mutex<()>,
}

#[derive(serde::Deserialize, Default)]
struct StatusQuery {
    #[serde(default)]
    refresh: bool,
}

/// Checks installed AI CLIs shortly after boot and once a day thereafter.
pub(crate) fn spawn_check(core: AppState) -> JoinSet<()> {
    let mut tasks = JoinSet::new();
    tasks.spawn(async move {
        tokio::time::sleep(INITIAL_DELAY).await;
        loop {
            let _ = check_local(&core, true).await;
            tokio::time::sleep(DAILY_INTERVAL).await;
        }
    });
    tasks
}

async fn own_status(
    State(core): State<AppState>,
    Query(query): Query<StatusQuery>,
) -> Result<Json<NodeAiUpdateStatus>> {
    Ok(Json(check_local(&core, query.refresh).await?))
}

async fn cluster_status(
    State(core): State<AppState>,
    Query(query): Query<StatusQuery>,
) -> Result<Json<ClusterAiUpdateStatus>> {
    let nodes = core.store.nodes().await?;
    let statuses = nodes.iter().map(async |node| {
        if node.id == core.local_node_id {
            return check_local(&core, query.refresh).await;
        }
        Ok(remote_status(&core, node, query.refresh).await)
    });
    let nodes = join_all(statuses).await.into_iter().collect::<Result<_>>()?;
    Ok(Json(ClusterAiUpdateStatus { nodes }))
}

async fn remote_status(core: &Core, node: &Node, refresh: bool) -> NodeAiUpdateStatus {
    let failed = |online: bool, message: String| NodeAiUpdateStatus {
        node_id: node.id.clone(),
        node_name: node.name.clone(),
        online,
        checked_at: None,
        clis: Vec::new(),
        error: Some(message),
    };
    let asked = async {
        let remote = remote::of(core, &node.id)
            .await?
            .ok_or_else(|| AppError::not_found("node", &node.id))?;
        let path = if refresh { "/ai-updates/status?refresh=true" } else { "/ai-updates/status" };
        let request = remote.request(Method::GET, path).timeout(REMOTE_TIMEOUT);
        let response =
            request.send().await.map_err(|_| remote.failed("응답이 없거나 연결할 수 없습니다."))?;
        match response.status() {
            StatusCode::OK => response.json().await.map_err(|_| remote.unrecognized()),
            status @ StatusCode::NOT_FOUND => Ok(failed(true, remote.refused(status).message)),
            status => Err(remote.refused(status)),
        }
    };
    match asked.await {
        Ok(status) => {
            NodeAiUpdateStatus { node_id: node.id.clone(), node_name: node.name.clone(), ..status }
        }
        Err(error) => failed(false, error.message),
    }
}

async fn check_local(core: &Core, force: bool) -> Result<NodeAiUpdateStatus> {
    let node = core.store.node(&core.local_node_id).await?;
    if !force {
        let guard = core.ai_updates.inner.lock().unwrap();
        if guard.checked_instant.is_some_and(|at| at.elapsed() < CACHE_TTL) {
            return Ok(snapshot(&node, &guard));
        }
    }
    let _scan = core.ai_updates.scanning.lock().await;
    if !force {
        let guard = core.ai_updates.inner.lock().unwrap();
        if guard.checked_instant.is_some_and(|at| at.elapsed() < CACHE_TTL) {
            return Ok(snapshot(&node, &guard));
        }
    }

    let client = Client::builder().timeout(PROBE_TIMEOUT).build().ok();
    let checks = SPECS.iter().map(|spec| probe_cli(core, spec, client.as_ref()));
    let clis: Vec<AiCliStatus> = join_all(checks).await.into_iter().flatten().collect();
    let checked_at = Utc::now().to_rfc3339();

    let mut guard = core.ai_updates.inner.lock().unwrap();
    guard.clis = clis;
    guard.checked_at = Some(checked_at);
    guard.checked_instant = Some(Instant::now());
    Ok(snapshot(&node, &guard))
}

fn snapshot(node: &Node, inner: &StateInner) -> NodeAiUpdateStatus {
    let clis = inner
        .clis
        .iter()
        .cloned()
        .map(|mut cli| {
            if let Some(progress) = inner.progress.get(&cli.provider) {
                cli.updating = progress.updating;
                cli.last_message = progress.last_message.clone();
            }
            cli
        })
        .collect();
    NodeAiUpdateStatus {
        node_id: node.id.clone(),
        node_name: node.name.clone(),
        online: true,
        checked_at: inner.checked_at.clone(),
        clis,
        error: None,
    }
}

async fn probe_cli(core: &Core, spec: &CliSpec, client: Option<&Client>) -> Option<AiCliStatus> {
    let program = find_program(core, spec.provider).await?;
    let installed_version = cli_version(&program).await;
    let latest_version = match (client, spec.npm_package) {
        (Some(client), Some(pkg)) => npm_latest(client, pkg).await,
        _ => None,
    };
    let update_available = match (&installed_version, &latest_version) {
        (Some(inst), Some(lat)) => is_newer_version(lat, inst),
        _ => false,
    };
    Some(AiCliStatus {
        provider: spec.provider,
        name: spec.name.to_owned(),
        installed_version,
        latest_version,
        update_available,
        update_command: Some(update_command_label(spec)),
        updating: false,
        last_message: None,
    })
}

async fn find_program(core: &Core, provider: Provider) -> Option<PathBuf> {
    let configured = core
        .store
        .provider_settings(provider)
        .await
        .ok()
        .and_then(|s| s.cli_path);
    if let Some(path) = configured.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    core.providers.detect_binary(provider)
}

async fn cli_version(program: &PathBuf) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let output = timeout(PROBE_TIMEOUT, cmd.output()).await.ok()?.ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    extract_version(&stdout).or_else(|| extract_version(&stderr))
}

async fn npm_latest(client: &Client, package: &str) -> Option<String> {
    let url = format!("https://registry.npmjs.org/{package}/latest");
    let res = client.get(url).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let body: serde_json::Value = res.json().await.ok()?;
    body["version"].as_str().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned)
}

fn extract_version(text: &str) -> Option<String> {
    for token in text.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')') {
        let cleaned = token.trim().trim_start_matches('v');
        if semver_tuple(cleaned).is_some() {
            return Some(cleaned.to_owned());
        }
    }
    None
}

fn semver_tuple(text: &str) -> Option<(u32, u32, u32)> {
    let core = text.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

fn is_newer_version(latest: &str, installed: &str) -> bool {
    match (semver_tuple(latest), semver_tuple(installed)) {
        (Some(lat), Some(inst)) => lat > inst,
        _ => false,
    }
}

async fn trigger_update(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TriggerAiUpdateRequest>,
) -> Result<(StatusCode, Json<TriggerAiUpdateResponse>)> {
    let response = if id == "local" || id == core.local_node_id {
        begin_local(core, body.provider).await?
    } else {
        let remote =
            remote::of(&core, &id).await?.ok_or_else(|| AppError::not_found("node", &id))?;
        let request = remote.request(Method::POST, "/nodes/local/ai-updates").json(&body);
        let response = remote.decode(remote.send(request).await?)?;
        TriggerAiUpdateResponse { node_id: id, ..response }
    };
    Ok((StatusCode::ACCEPTED, Json(response)))
}

async fn begin_local(core: AppState, provider: Provider) -> Result<TriggerAiUpdateResponse> {
    let Some(spec) = spec_for(provider) else {
        return Err(AppError::bad_request("지원하지 않는 CLI 프로바이더입니다."));
    };
    let program = find_program(&core, provider)
        .await
        .ok_or_else(|| AppError::not_found("cli", spec.name))?;
    {
        let mut guard = core.ai_updates.inner.lock().unwrap();
        let entry = guard.progress.entry(provider).or_default();
        if entry.updating {
            return Err(AppError::conflict(format!("{} 업데이트가 이미 진행 중입니다.", spec.name)));
        }
        entry.updating = true;
        entry.last_message = Some(format!("{} 업데이트 중...", spec.name));
    }
    let node_id = core.local_node_id.clone();
    let label = update_command_label(spec);
    tokio::spawn(async move {
        let message = run_update(spec, program).await;
        {
            let mut guard = core.ai_updates.inner.lock().unwrap();
            let entry = guard.progress.entry(provider).or_default();
            entry.updating = false;
            entry.last_message = Some(message);
        }
        let _ = check_local(&core, true).await;
    });
    Ok(TriggerAiUpdateResponse {
        accepted: true,
        node_id,
        provider,
        message: format!("{} 업데이트를 시작했습니다. ({label})", spec.name),
    })
}

async fn run_update(spec: &CliSpec, program: PathBuf) -> String {
    let mut cmd = if spec.self_update {
        let mut c = Command::new(&program);
        c.arg("update");
        c
    } else if let Some(pkg) = spec.npm_package {
        let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
        let mut c = Command::new(npm);
        c.args(["install", "-g", &format!("{pkg}@latest")]);
        c
    } else {
        return format!("{}의 업데이트 명령이 정의되지 않았습니다.", spec.name);
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);

    match timeout(UPDATE_TIMEOUT, cmd.output()).await {
        Ok(Ok(output)) if output.status.success() => {
            let tail = output_tail(&output.stdout, &output.stderr);
            if tail.is_empty() {
                format!("{} 업데이트가 완료되었습니다.", spec.name)
            } else {
                format!("{} 업데이트 완료: {tail}", spec.name)
            }
        }
        Ok(Ok(output)) => {
            let tail = output_tail(&output.stderr, &output.stdout);
            format!(
                "{} 업데이트 실패 ({}): {}",
                spec.name,
                output.status,
                if tail.is_empty() { "출력 없음".into() } else { tail }
            )
        }
        Ok(Err(error)) => format!("{} 업데이트 실행 실패: {error}", spec.name),
        Err(_) => format!("{} 업데이트가 시간 초과되었습니다.", spec.name),
    }
}

fn output_tail(primary: &[u8], secondary: &[u8]) -> String {
    let text = String::from_utf8_lossy(if primary.is_empty() { secondary } else { primary });
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= MAX_OUTPUT_CHARS {
        trimmed.to_owned()
    } else {
        trimmed.chars().skip(count - MAX_OUTPUT_CHARS).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions_from_cli_output() {
        assert_eq!(extract_version("2.1.357 (Claude Code)").as_deref(), Some("2.1.357"));
        assert_eq!(extract_version("1.6.3\n").as_deref(), Some("1.6.3"));
        assert_eq!(extract_version("codex v0.42.1").as_deref(), Some("0.42.1"));
        assert_eq!(extract_version("no version here"), None);
    }

    #[test]
    fn compares_semver_versions() {
        assert!(is_newer_version("2.2.0", "2.1.357"));
        assert!(is_newer_version("2.1.358", "2.1.357"));
        assert!(!is_newer_version("2.1.357", "2.1.357"));
        assert!(!is_newer_version("2.1.300", "2.1.357"));
    }
}
