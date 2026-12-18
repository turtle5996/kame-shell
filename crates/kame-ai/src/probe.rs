//! Quick connectivity checks for the settings screen.

use crate::{
    cli, http,
    settings::{connection, ProviderSettings},
    ProviderFactory,
};
use anyhow::{bail, Context, Result};
use kame_protocol::{BackendType, Provider, ProviderTestResult};
use reqwest::{redirect::Policy, Client};
use serde_json::Value;
use std::{
    process::Stdio,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_MESSAGE_CHARS: usize = 400;

#[derive(Default)]
struct Outcome {
    message: String,
    version: Option<String>,
    models: Vec<String>,
}

/// Checks that a provider is reachable and accepts its credentials, without
/// spending any tokens. Problems are part of the result, never an error.
pub async fn test_provider(
    factory: &(impl ProviderFactory + ?Sized),
    provider: Provider,
    saved: &ProviderSettings,
) -> ProviderTestResult {
    let started = Instant::now();
    let check = async {
        match provider.backend_type() {
            BackendType::Cli => version(provider, saved).await,
            _ => models(factory, provider, saved).await,
        }
    };
    let result = match tokio::time::timeout(TIMEOUT, check).await {
        Ok(result) => result.map_err(|e| format!("{e:#}")),
        Err(_) => Err(format!("no answer within {} seconds", TIMEOUT.as_secs())),
    };
    let ok = result.is_ok();
    let outcome = result.unwrap_or_else(|message| Outcome { message, ..Default::default() });
    ProviderTestResult {
        provider,
        ok,
        message: outcome.message.chars().take(MAX_MESSAGE_CHARS).collect(),
        latency_ms: started.elapsed().as_millis() as u64,
        version: outcome.version,
        models: outcome.models,
    }
}

async fn version(provider: Provider, saved: &ProviderSettings) -> Result<Outcome> {
    let program = cli::resolve(provider, saved.cli_path.as_deref())?;
    let output = cli::command(&program)
        .arg("--version")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .output()
        .await
        .with_context(|| format!("failed to start {}", program.display()))?;
    let first_line = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes);
        text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_owned)
    };
    let (stdout, stderr) = (first_line(&output.stdout), first_line(&output.stderr));
    if !output.status.success() {
        let detail = stderr.or(stdout).unwrap_or_default();
        bail!("{} --version failed ({}): {detail}", program.display(), output.status);
    }
    let version = stdout.or(stderr).context("the CLI did not report a version")?;
    let version: String = version.chars().take(MAX_MESSAGE_CHARS).collect();
    Ok(Outcome { message: version.clone(), version: Some(version), models: Vec::new() })
}

/// The models an HTTP backend says it has.
pub(crate) async fn live_models(
    factory: &(impl ProviderFactory + ?Sized),
    provider: Provider,
    saved: &ProviderSettings,
) -> Result<Vec<String>> {
    let answer = tokio::time::timeout(TIMEOUT, models(factory, provider, saved)).await;
    Ok(answer.context("no answer in time")??.models)
}

async fn models(
    factory: &(impl ProviderFactory + ?Sized),
    provider: Provider,
    saved: &ProviderSettings,
) -> Result<Outcome> {
    let to = connection(factory, provider, None, saved);
    let (base, key) = (&to.base_url, to.api_key.as_deref());
    // Redirects are refused because custom key headers would follow them to another host.
    let client = Client::builder().redirect(Policy::none()).build()?;
    let get = |path: &str| client.get(format!("{base}{path}"));
    let request = match provider {
        Provider::Anthropic => get("/v1/models?limit=100")
            .header("x-api-key", http::require_key(provider, key)?)
            .header("anthropic-version", http::ANTHROPIC_VERSION),
        Provider::Google => get("/v1beta/models?pageSize=100")
            .header("x-goog-api-key", http::require_key(provider, key)?),
        Provider::Ollama => get("/api/tags"),
        Provider::Openai if http::is_openai(base) => {
            get("/models").bearer_auth(http::require_key(provider, key)?)
        }
        _ => match key {
            Some(key) => get("/models").bearer_auth(key),
            None => get("/models"),
        },
    };
    let check = async {
        let response = request.send().await.with_context(|| format!("could not reach {base}"))?;
        let status = response.status();
        let body = response.text().await.context("the answer was cut off")?;
        if !status.is_success() {
            bail!("{base} returned {status}: {}", http::error_detail(&body));
        }
        let names = serde_json::from_str(&body).ok().as_ref().and_then(model_names);
        names.with_context(|| format!("{base} did not answer with a model list"))
    };
    let models = check.await.map_err(|error| {
        // Some services repeat the rejected key in their error message.
        let text = format!("{error:#}");
        anyhow::Error::msg(match key {
            Some(key) => text.replace(key, "<key>"),
            None => text,
        })
    })?;
    let plural = if models.len() == 1 { "" } else { "s" };
    let message = format!("connected, {} model{plural} available", models.len());
    Ok(Outcome { message, version: None, models })
}

/// `{"data": [{"id"}]}` (Anthropic, OpenAI) or `{"models": [{"name"}]}` (Gemini, Ollama).
fn model_names(body: &Value) -> Option<Vec<String>> {
    let (list, field) = match (body["data"].as_array(), body["models"].as_array()) {
        (Some(list), _) => (list, "id"),
        (None, Some(list)) => (list, "name"),
        _ => return None,
    };
    let names = list.iter().filter_map(|m| m[field].as_str());
    Some(names.map(|n| n.strip_prefix("models/").unwrap_or(n).to_owned()).collect())
}
