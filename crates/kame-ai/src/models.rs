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
        Ok(models) if is_cli && provider != Provider::CodexCli => {
            (models.into_iter().chain(known).collect(), ModelSource::Live)
        }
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
        Provider::Anthropic => &[
            "claude-opus-5-6",
            "claude-sonnet-5-6",
            "claude-fable-5-2",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
        ],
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
            "claude-opus-5-6",
            "claude-sonnet-5-6",
            "claude-fable-5-2",
            "claude-haiku-5-5",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-4-5",
            "opus",
            "sonnet",
            "haiku",
        ],
        Provider::CodexCli => &[
            "gpt-6.3-astra",
            "gpt-6.2-astra",
            "gpt-6.2-sol",
            "gpt-6.1-terra",
            "gpt-6.1-sol",
            "gpt-6-astra",
            "gpt-6-sol",
            "gpt-6-luna",
            "gpt-5.6-luna",
        ],
        Provider::GeminiCli => &["gemini-2.5-pro", "gemini-2.5-flash"],
        // Depends entirely on the services the user connected to it.
        Provider::OpencodeCli => &[],
        Provider::Llamacpp | Provider::Mlx | Provider::Vllm => &[],
    }
}

async fn cli_models(provider: Provider, saved: &ProviderSettings) -> Result<Vec<String>> {
    if provider == Provider::ClaudeCli {
        return claude_cached_models();
    }
    // The others would take `models` for a prompt.
    if !matches!(provider, Provider::CodexCli | Provider::AgyCli | Provider::OpencodeCli) {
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
        let _guard =
            if provider == Provider::AgyCli { Some(cli::AGY_AUTH_LOCK.lock().await) } else { None };
        let models = tokio::time::timeout(CLI_LIMIT, run_models(&program, provider)).await??;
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

fn codex_models(data: &[u8]) -> Result<Vec<String>> {
    let catalog: serde_json::Value = serde_json::from_slice(data)?;
    Ok(catalog["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["visibility"] == "list")
        .filter_map(|m| m["slug"].as_str())
        .filter(|id| !id.trim().is_empty())
        .map(str::to_owned)
        .collect())
}

async fn run_models(program: &Path, provider: Provider) -> Result<Vec<String>> {
    let mut command = cli::command(program);
    if provider == Provider::CodexCli {
        command.arg("debug");
    }
    let output = command
        .arg("models")
        .env("NO_COLOR", "1")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .output()
        .await?;
    if !output.status.success() {
        bail!("{} models failed ({})", program.display(), output.status);
    }
    let models = if provider == Provider::CodexCli {
        codex_models(&output.stdout)?
    } else {
        parse_list(&String::from_utf8_lossy(&output.stdout))
    };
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
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@~".contains(c))
    };
    names.filter(is_model).map(str::to_owned).collect()
}

/// Reads the model catalog that Claude Code caches under `~/.claude/cache/model-catalog/`.
fn claude_cached_models() -> Result<Vec<String>> {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".claude")));
    let Some(dir) = config.map(|c| c.join("cache/model-catalog")) else {
        bail!("cannot locate Claude config directory");
    };
    let read_dir = std::fs::read_dir(&dir)?;
    let mut main_files = Vec::new();
    let mut badge_files = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let modified = entry.metadata().and_then(|m| m.modified()).ok();
        if name.ends_with("-cc.json") {
            main_files.push((modified, path));
        } else if name.ends_with("-cc.badges.json") {
            badge_files.push((modified, path));
        }
    }
    main_files.sort_by_key(|file| std::cmp::Reverse(file.0));
    badge_files.sort_by_key(|file| std::cmp::Reverse(file.0));
    for (_, path) in main_files.into_iter().chain(badge_files) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            let models = parse_claude_catalog(&text);
            if !models.is_empty() {
                return Ok(models);
            }
        }
    }
    bail!("no cached Claude model catalog found in {}", dir.display());
}

/// Extracts enabled model IDs from a Claude Code `*-cc.json` or `*-cc.badges.json`
/// cache file, placing `main` models before `overflow`.
fn parse_claude_catalog(text: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(entries) = value["catalog"]["config"]["models"].as_array() else {
        return Vec::new();
    };
    let mut main = Vec::new();
    let mut other = Vec::new();
    for entry in entries {
        if entry["disabled"].as_bool() == Some(true) {
            continue;
        }
        let section = entry["section"].as_str().unwrap_or("");
        if section == "deprecated" {
            continue;
        }
        let Some(id) = entry["id"].as_str().map(str::trim).filter(|id| !id.is_empty()) else {
            continue;
        };
        if section == "main" {
            main.push(id.to_owned());
        } else {
            other.push(id.to_owned());
        }
    }
    main.extend(other);
    unique(main)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_lists_visible_slugs_in_cli_order() {
        let data = br#"{"models":[{"slug":"future","visibility":"list"},{"slug":"internal","visibility":"hide"},{"slug":"gpt-6.2-sol","visibility":"list"}]}"#;
        assert_eq!(codex_models(data).unwrap(), ["future", "gpt-6.2-sol"]);
        assert!(codex_models(b"invalid").is_err());
        assert!(catalog(Provider::CodexCli).contains(&"gpt-6.3-astra"));
    }

    #[test]
    fn only_model_names_are_taken_from_a_listing() {
        let agy = "Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\n\n";
        assert_eq!(parse_list(agy), ["gemini-4-neon-high"]);
        let opencode = "opencode/big-pickle\r\nollama/qwen3:8b\n\u{1b}[0mnot-this\n--- | ---\n";
        assert_eq!(parse_list(opencode), ["opencode/big-pickle", "ollama/qwen3:8b"]);
        let latest = "openrouter/~openai/gpt-astra-latest";
        assert_eq!(parse_list(latest), [latest]);
    }

    #[test]
    fn claude_catalog_orders_main_and_skips_deprecated() {
        let json = r#"{
            "version": 2,
            "catalog": {
                "config": {
                    "models": [
                        {"id": "claude-opus-5-6", "section": "main"},
                        {"id": "claude-fable-5-2", "section": "main"},
                        {"id": "claude-opus-5-5", "section": "overflow"},
                        {"id": "claude-sonnet-4-6", "section": "deprecated", "disabled": true},
                        {"id": "claude-opus-5-6", "section": "overflow"}
                    ]
                }
            }
        }"#;
        assert_eq!(
            parse_claude_catalog(json),
            ["claude-opus-5-6", "claude-fable-5-2", "claude-opus-5-5"]
        );
    }
}
