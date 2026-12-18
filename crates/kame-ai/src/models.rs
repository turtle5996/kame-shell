//! Which models a provider offers: asked live where possible, else from a catalog.

use crate::{cli, probe, settings::ProviderSettings, ProviderFactory};
use anyhow::{bail, Result};
use kame_protocol::{BackendType, ModelSource, Provider, ProviderModels};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// How long a caller waits for a CLI.
const CLI_WAIT: Duration = Duration::from_secs(3);
/// How long a CLI may go on after that. `agy models` takes 3 to 9 seconds, so
/// its answer is often only there for the next caller.
const CLI_LIMIT: Duration = Duration::from_secs(20);
const CACHE_TTL: Duration = Duration::from_secs(10 * 60);

/// By program, when it was asked and what it answered.
type Listings = HashMap<PathBuf, (Instant, Vec<String>)>;
static CACHE: LazyLock<Mutex<Listings>> = LazyLock::new(Default::default);

/// The models that can be chosen for a provider, without duplicates.
pub async fn list_models(
    factory: &(impl ProviderFactory + ?Sized),
    provider: Provider,
    saved: &ProviderSettings,
) -> Vec<String> {
    available_models(factory, provider, saved).await.models
}

/// [`list_models`], and whether the provider itself named them.
pub async fn available_models(
    factory: &(impl ProviderFactory + ?Sized),
    provider: Provider,
    saved: &ProviderSettings,
) -> ProviderModels {
    let is_cli = provider.backend_type() == BackendType::Cli;
    let live = if is_cli {
        cli_models(provider, saved).await
    } else {
        probe::live_models(factory, provider, saved).await
    };
    let known = catalog(provider).iter().map(|&model| model.to_owned());
    let (models, source) = match live {
        // A CLI also takes names that it does not list, such as aliases.
        Ok(models) if is_cli => (models.into_iter().chain(known).collect(), ModelSource::Live),
        Ok(models) => (models, ModelSource::Live),
        Err(error) => {
            tracing::debug!(%provider, "no live model list: {error:#}");
            (known.collect(), ModelSource::Catalog)
        }
    };
    ProviderModels { models: unique(models), source }
}

fn unique(mut models: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    models.retain(|model| seen.insert(model.clone()));
    models
}

fn catalog(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Anthropic => &["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"],
        Provider::Google => &["gemini-flash-latest", "gemini-2.5-pro", "gemini-2.5-flash"],
        Provider::Openai => &["gpt-5.4", "gpt-5.4-mini", "gpt-5", "o3", "o4-mini"],
        Provider::Ollama => &["qwen3"],
        // `agy` refuses a name it does not know, so these are the ones it lists,
        // without the effort suffix where that is optional.
        Provider::AgyCli => &[
            "gemini-4-neon",
            "gemini-4-carbon",
            "gemini-4-hydrogen",
            "gemini-pro-orchestrator-neon",
            "gemini-pro-orchestrator",
            "gemini-pro-orchestrator-argon",
        ],
        Provider::ClaudeCli => &[
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "claude-sonnet-4-6",
            "claude-haiku-4-5",
            "opus",
            "sonnet",
            "haiku",
        ],
        Provider::CodexCli => &["gpt-5.4", "gpt-5.4-mini", "o3", "o4-mini"],
        Provider::GeminiCli => &["gemini-2.5-pro", "gemini-2.5-flash"],
        // Depends entirely on the services the user connected to it.
        Provider::OpencodeCli => &[],
        Provider::Llamacpp | Provider::Mlx | Provider::Vllm => &[],
    }
}

async fn cli_models(provider: Provider, saved: &ProviderSettings) -> Result<Vec<String>> {
    // The others would take `models` for a prompt.
    if !matches!(provider, Provider::AgyCli | Provider::OpencodeCli) {
        bail!("the CLI has no command that lists models");
    }
    let program = cli::resolve(provider, saved.cli_path.as_deref())?;
    let cached = CACHE.lock().unwrap_or_else(PoisonError::into_inner).get(&program).cloned();
    let stale = match cached {
        Some((at, models)) if at.elapsed() < CACHE_TTL => return Ok(models),
        other => other.map(|(_, models)| models),
    };
    // A task of its own, so that it outlives an impatient caller.
    let listing = tokio::spawn(async move {
        let models = tokio::time::timeout(CLI_LIMIT, run_models(&program)).await??;
        let entry = (Instant::now(), models.clone());
        CACHE.lock().unwrap_or_else(PoisonError::into_inner).insert(program, entry);
        anyhow::Ok(models)
    });
    match (tokio::time::timeout(CLI_WAIT, listing).await, stale) {
        (Ok(listed), _) => listed?,
        (Err(_), Some(models)) => Ok(models),
        (Err(_), None) => bail!("no answer within {} seconds", CLI_WAIT.as_secs()),
    }
}

async fn run_models(program: &Path) -> Result<Vec<String>> {
    let output = cli::command(program)
        .arg("models")
        .env("NO_COLOR", "1")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .output()
        .await?;
    if !output.status.success() {
        bail!("{} models failed ({})", program.display(), output.status);
    }
    let models = parse_list(&String::from_utf8_lossy(&output.stdout));
    if models.is_empty() {
        bail!("{} listed no models", program.display());
    }
    Ok(models)
}

/// One model per line, which a tab may separate from its display name.
fn parse_list(text: &str) -> Vec<String> {
    let names = text.lines().filter_map(|line| line.split('\t').next()).map(str::trim);
    let is_model = |name: &&str| {
        name.contains(['-', '/'])
            && name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@".contains(c))
    };
    names.filter(is_model).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_model_names_are_taken_from_a_listing() {
        let agy = "Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\n\n";
        assert_eq!(parse_list(agy), ["gemini-4-neon-high"]);
        let opencode = "opencode/big-pickle\r\nollama/qwen3:8b\n\u{1b}[0mnot-this\n--- | ---\n";
        assert_eq!(parse_list(opencode), ["opencode/big-pickle", "ollama/qwen3:8b"]);
    }
}
