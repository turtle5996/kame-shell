//! Unified AI execution layer: every backend is an [`AiProvider`].

mod api;
pub mod cli;
mod http;
mod local;
mod models;
mod parse;
mod pricing;
mod probe;
mod quota;
mod settings;

use anyhow::{bail, Result};
use async_trait::async_trait;
use kame_protocol::{
    AiProfile, BackendType, ChatRequest, PermissionMode, Provider, StreamEvent, TokenUsageRecord,
};
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use tokio::sync::mpsc;

pub use api::ApiProvider;
pub use cli::{detect_binary, find_cli, is_tool_name, key_variable, CliProvider};
pub use local::LocalProvider;
pub use models::{available_models, list_models};
pub use parse::is_blank;
pub use pricing::{ModelPrice, Pricing};
pub use probe::test_provider;
pub use quota::{agy_quota, claude_quota, codex_quota, logged_quota, QuotaReading};
pub use settings::{
    effective_key, effective_model, lacks_key, validate_base_url, ProviderSettings,
};

#[async_trait]
pub trait AiProvider: Send + Sync {
    fn backend_type(&self) -> BackendType;

    /// Streams the reply as `Delta` events, with `RateLimit` and `Denied` in
    /// between when the backend reports them, then one `Done`, and returns the usage.
    /// A dropped receiver does not abort the turn; dropping the future does.
    async fn stream_chat(
        &self,
        req: ChatRequest,
        chunk_tx: mpsc::Sender<StreamEvent>,
    ) -> Result<TokenUsageRecord>;
}

/// Secrets and prices shared by all providers.
#[derive(Debug, Clone, Default)]
pub struct AiConfig {
    /// Fallback for variables missing from the process environment. Desktop
    /// apps launched from Finder/Explorer do not inherit shell exports.
    pub secrets: HashMap<String, String>,
    pub pricing: Pricing,
}

impl AiConfig {
    pub fn secret(&self, names: &[&str]) -> Option<String> {
        names.iter().find_map(|name| {
            std::env::var(name)
                .ok()
                .or_else(|| self.secrets.get(*name).cloned())
                .filter(|v| !v.trim().is_empty())
        })
    }

    /// `KAME_PERMISSION_MODE`. A value that makes no sense grants nothing.
    fn permission_mode(&self) -> Option<PermissionMode> {
        let value = self.secret(&["KAME_PERMISSION_MODE"])?;
        let mode = PermissionMode::parse(&value);
        if mode.is_none() {
            tracing::warn!(value, "KAME_PERMISSION_MODE must be `safe` or `auto_approve`");
        }
        mode
    }
}

/// Creates the adapter for a profile.
pub trait ProviderFactory: Send + Sync {
    /// `saved` are the user's settings for the profile's provider. They win
    /// over the environment, but not over the profile itself.
    fn create(&self, profile: &AiProfile, saved: &ProviderSettings) -> Result<Arc<dyn AiProvider>>;

    /// The key the environment provides. `custom_endpoint` is true when it
    /// would be sent somewhere other than the provider's own address.
    fn environment_key(&self, _provider: Provider, _custom_endpoint: bool) -> Option<String> {
        None
    }

    fn environment_base_url(&self, _provider: Provider) -> Option<String> {
        None
    }

    /// Where a provider's program is installed, ignoring any configured path.
    fn detect_binary(&self, provider: Provider) -> Option<PathBuf> {
        cli::detect_binary(provider)
    }
}

impl ProviderFactory for AiConfig {
    fn create(&self, profile: &AiProfile, saved: &ProviderSettings) -> Result<Arc<dyn AiProvider>> {
        let provider = profile.provider;
        let to = settings::connection(self, provider, profile.base_url.as_deref(), saved);
        if effective_model(profile, saved).is_empty() && provider.backend_type() != BackendType::Cli
        {
            bail!("profile `{}` has no model configured", profile.id);
        }
        let pricing = self.pricing.clone();
        Ok(match provider.backend_type() {
            BackendType::Api => {
                Arc::new(ApiProvider::new(provider, to.base_url, to.api_key, pricing)?)
            }
            BackendType::Cli => {
                let mut saved = saved.clone();
                saved.permission_mode = saved.permission_mode.or_else(|| self.permission_mode());
                Arc::new(CliProvider::new(provider, &saved, pricing)?)
            }
            BackendType::Local => Arc::new(LocalProvider::new(provider, to.base_url)?),
        })
    }

    fn environment_key(&self, provider: Provider, custom_endpoint: bool) -> Option<String> {
        match provider {
            Provider::Anthropic => self.secret(&["ANTHROPIC_API_KEY"]),
            Provider::Google => self.secret(&["GEMINI_API_KEY", "GOOGLE_API_KEY"]),
            // Never forward the OpenAI key to a third-party endpoint.
            Provider::Openai if custom_endpoint => self.secret(&["OPENAI_COMPATIBLE_API_KEY"]),
            Provider::Openai => self.secret(&["OPENAI_API_KEY"]),
            _ => None,
        }
    }

    fn environment_base_url(&self, provider: Provider) -> Option<String> {
        match provider {
            Provider::Ollama => settings::ollama_host_url(&self.secret(&["OLLAMA_HOST"])?),
            _ => None,
        }
    }
}

/// Shortens `text` to roughly `max` bytes, keeping the start and the end.
pub fn truncate_middle(text: String, max: usize) -> String {
    if text.len() <= max {
        return text;
    }
    let mut head = max / 2;
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = text.len() - max / 2;
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    format!("{}\n[… {} bytes omitted …]\n{}", &text[..head], tail - head, &text[tail..])
}

pub(crate) fn unsupported<T>(provider: Provider, backend: BackendType) -> Result<T> {
    bail!("provider `{provider}` is not a `{backend}` backend")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_keeps_both_ends_and_whole_characters() {
        assert_eq!(truncate_middle("short".into(), 10), "short");
        let cut = truncate_middle("가".repeat(100), 20);
        assert!(cut.starts_with("가가가\n[…") && cut.ends_with("…]\n가가가"), "{cut}");
    }
}
