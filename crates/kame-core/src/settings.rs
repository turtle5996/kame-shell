//! Provider settings as shown to and changed by the user.

use crate::{
    error::{AppError, Result},
    Core, Store,
};
use kame_ai::{ProviderFactory, ProviderSettings};
use kame_protocol::*;

pub fn parse(name: &str) -> Result<Provider> {
    name.parse()
        .ok()
        .filter(|p| Provider::CONFIGURABLE.contains(p))
        .ok_or_else(|| AppError::not_found("provider", name))
}

pub async fn list(store: &Store, factory: &dyn ProviderFactory) -> Result<Vec<ProviderStatus>> {
    let mut all = Vec::new();
    for provider in Provider::CONFIGURABLE {
        all.push(status(factory, provider, store.provider_settings(provider).await?));
    }
    Ok(all)
}

pub async fn test(core: &Core, provider: Provider) -> Result<ProviderTestResult> {
    let saved = core.store.provider_settings(provider).await?;
    Ok(kame_ai::test_provider(core.providers.as_ref(), provider, &saved).await)
}

pub async fn models(core: &Core, provider: Provider) -> Result<ProviderModels> {
    let saved = core.store.provider_settings(provider).await?;
    Ok(kame_ai::available_models(core.providers.as_ref(), provider, &saved).await)
}

pub async fn update(
    core: &Core,
    provider: Provider,
    change: UpdateProviderConfig,
) -> Result<ProviderStatus> {
    let mut saved = core.store.provider_settings(provider).await?;
    if change.clear_api_key {
        saved.api_key = None;
    }
    if let Some(key) = trimmed(change.api_key.as_deref()) {
        // Anything else could not be sent in an HTTP header.
        if !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(AppError::bad_request("api_key contains invalid characters"));
        }
        saved.api_key = Some(key);
    }
    for (slot, value) in [
        (&mut saved.base_url, &change.base_url),
        (&mut saved.cli_path, &change.cli_path),
        (&mut saved.default_model, &change.default_model),
    ] {
        if value.is_some() {
            *slot = trimmed(value.as_deref());
        }
    }

    // Refuse what would be stored but have no effect.
    let backend = provider.backend_type();
    let takes_key = match backend {
        BackendType::Api => true,
        BackendType::Cli => kame_ai::key_variable(provider).is_some(),
        BackendType::Local => false,
    };
    for (given, applies, field) in [
        (saved.api_key.is_some(), takes_key, "api_key"),
        (saved.base_url.is_some(), backend != BackendType::Cli, "base_url"),
        (saved.cli_path.is_some(), backend == BackendType::Cli, "cli_path"),
    ] {
        if given && !applies {
            return Err(AppError::bad_request(format!("`{provider}` does not use {field}")));
        }
    }
    if let Some(url) = &saved.base_url {
        kame_ai::validate_base_url(url).map_err(|e| AppError::bad_request(e.to_string()))?;
    }
    core.store.save_provider_settings(provider, &saved).await?;
    Ok(status(core.providers.as_ref(), provider, saved))
}

/// Refuses an AI that cannot run on this machine, instead of letting it fail
/// halfway or run something else.
pub(crate) async fn ensure_provider_ready(core: &Core, profile: &AiProfile) -> Result<()> {
    let provider = profile.provider;
    let saved = core.store.provider_settings(provider).await?;
    let factory = core.providers.as_ref();
    let label = provider_label(provider);
    match provider.backend_type() {
        BackendType::Api if kame_ai::lacks_key(factory, profile, &saved) => {
            Err(AppError::bad_request(format!(
                "'{label}' API 키가 설정되어 있지 않아 작업을 실행할 수 없습니다."
            )))
        }
        BackendType::Cli if !status(factory, provider, saved).configured => {
            Err(AppError::bad_request(format!(
                "'{label}' CLI가 이 서버에 설치되어 있지 않아 작업을 실행할 수 없습니다."
            )))
        }
        _ => Ok(()),
    }
}

fn provider_label(provider: Provider) -> &'static str {
    match provider {
        Provider::ClaudeCli => "Claude",
        Provider::AgyCli => "Antigravity",
        Provider::CodexCli => "Codex",
        Provider::OpencodeCli => "OpenCode",
        Provider::GeminiCli => "Gemini",
        Provider::Anthropic => "Anthropic",
        Provider::Openai => "OpenAI",
        Provider::Google => "Google",
        other => other.as_str(),
    }
}

pub(crate) fn trimmed(text: Option<&str>) -> Option<String> {
    text.map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned)
}

fn status(
    factory: &dyn ProviderFactory,
    provider: Provider,
    saved: ProviderSettings,
) -> ProviderStatus {
    let key = kame_ai::effective_key(factory, provider, &saved);
    let detected = factory.detect_binary(provider);
    let configured = match provider.backend_type() {
        BackendType::Api => key.is_some(),
        // A configured path is used even when it does not work.
        BackendType::Cli if saved.cli_path.is_some() => kame_ai::find_cli(provider, &saved).is_ok(),
        BackendType::Cli => detected.is_some(),
        BackendType::Local => {
            saved.base_url.is_some()
                || factory.environment_base_url(provider).is_some()
                || detected.is_some()
        }
    };
    ProviderStatus {
        provider,
        backend_type: provider.backend_type(),
        configured,
        has_api_key: key.is_some(),
        api_key_masked: key.as_deref().map(mask),
        base_url: saved.base_url,
        cli_path: saved.cli_path,
        detected_binary: detected.map(|p| p.to_string_lossy().into_owned()),
        default_model: saved.default_model,
    }
}

/// Keeps the well-known prefix and the last four characters of a key that is
/// long enough to stay secret without them.
pub(crate) fn mask(key: &str) -> String {
    let prefix = ["sk-ant-", "sk-proj-", "sk-", "AIza"].into_iter().find(|p| key.starts_with(p));
    let length = key.chars().count();
    let tail: String =
        if length >= 20 { key.chars().skip(length - 4).collect() } else { "".into() };
    format!("{}...{tail}", prefix.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_keys_stay_secret() {
        assert_eq!(mask("sk-ant-api03-abcdefghijklmnop-a1b2"), "sk-ant-...a1b2");
        assert_eq!(mask("AIzaSyAbcdefghijklmnopqrstuvwxyz"), "AIza...wxyz");
        assert_eq!(mask("0123456789abcdef0123456789abcdef"), "...cdef");
        assert_eq!(mask("sk-short"), "sk-...");
        assert_eq!(mask("비밀"), "...");
    }
}
