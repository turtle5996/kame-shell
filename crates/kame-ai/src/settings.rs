//! Where a provider is reached and with which credentials: saved settings
//! first, then the environment, then the built-in default.

use crate::ProviderFactory;
use anyhow::{bail, ensure, Result};
use kame_protocol::{AiProfile, BackendType, PermissionMode, Provider};
use std::{fmt, path::PathBuf};

/// The user's settings for one provider. `None` means "not set".
#[derive(Clone, Default, PartialEq)]
pub struct ProviderSettings {
    pub api_key: Option<String>,
    pub base_url: Option<String>,
    pub cli_path: Option<String>,
    pub default_model: Option<String>,
    /// Set for each chat, never saved: extra environment of an agent CLI. It
    /// holds the API token, so `Debug` leaves it out.
    pub child_env: Vec<(String, String)>,
    /// Set for each chat, never saved: the file an agent CLI may keep notes in.
    pub memory_file: Option<PathBuf>,
    /// Set for each chat, never saved: the directory of the files attached to it.
    pub attachments_dir: Option<PathBuf>,
    /// Set for each chat, never saved: whether an agent CLI may use the desktop
    /// of the node it runs on.
    pub computer_use: bool,
    /// Set for each chat from the profile, which wins over `KAME_PERMISSION_MODE`.
    pub permission_mode: Option<PermissionMode>,
    /// Set for each chat, never saved: tools the user allowed an agent CLI to use,
    /// by the names in [`kame_protocol::StreamEvent::Denied`].
    pub allowed_tools: Vec<String>,
}

// By hand, so that a key can never end up in a log.
impl fmt::Debug for ProviderSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderSettings")
            .field("api_key", &self.api_key.as_ref().map(|_| "<hidden>"))
            .field("base_url", &self.base_url)
            .field("cli_path", &self.cli_path)
            .field("default_model", &self.default_model)
            .finish_non_exhaustive()
    }
}

/// What an HTTP backend actually connects to.
#[derive(Clone, Default)]
pub(crate) struct Connection {
    pub base_url: String,
    pub api_key: Option<String>,
}

fn default_base_url(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "https://api.anthropic.com",
        Provider::Google => "https://generativelanguage.googleapis.com",
        Provider::Openai => "https://api.openai.com/v1",
        Provider::Ollama => "http://127.0.0.1:11434",
        Provider::Llamacpp | Provider::Mlx => "http://127.0.0.1:8080/v1",
        Provider::Vllm => "http://127.0.0.1:8000/v1",
        Provider::ClaudeCli
        | Provider::GeminiCli
        | Provider::CodexCli
        | Provider::AgyCli
        | Provider::OpencodeCli => "",
    }
}

fn clean(url: Option<&str>) -> Option<&str> {
    url.map(|u| u.trim().trim_end_matches('/')).filter(|u| !u.is_empty())
}

/// Resolves the endpoint and key. `profile_url` overrides the saved endpoint.
pub(crate) fn connection(
    factory: &(impl ProviderFactory + ?Sized),
    provider: Provider,
    profile_url: Option<&str>,
    saved: &ProviderSettings,
) -> Connection {
    let default = default_base_url(provider);
    let saved_url = clean(saved.base_url.as_deref());
    let env_url = factory.environment_base_url(provider);
    let base_url =
        clean(profile_url).or(saved_url).or(clean(env_url.as_deref())).unwrap_or(default);
    // The saved key belongs to the saved endpoint. OpenAI-compatible servers are
    // third parties, so a key meant for another one is never forwarded to them.
    let same_endpoint = provider != Provider::Openai || base_url == saved_url.unwrap_or(default);
    let api_key = saved
        .api_key
        .clone()
        .filter(|_| same_endpoint)
        .or_else(|| factory.environment_key(provider, base_url != default));
    Connection { base_url: base_url.to_owned(), api_key }
}

/// The key the provider's saved endpoint is used with, from settings or environment.
pub fn effective_key(
    factory: &(impl ProviderFactory + ?Sized),
    provider: Provider,
    saved: &ProviderSettings,
) -> Option<String> {
    match provider.backend_type() {
        BackendType::Cli => saved.api_key.clone(),
        _ => connection(factory, provider, None, saved).api_key,
    }
}

/// Whether chats of this profile would fail for want of a key. Servers that are
/// merely compatible with OpenAI often need none.
pub fn lacks_key(
    factory: &(impl ProviderFactory + ?Sized),
    profile: &AiProfile,
    saved: &ProviderSettings,
) -> bool {
    let provider = profile.provider;
    if provider.backend_type() != BackendType::Api {
        return false;
    }
    let to = connection(factory, provider, profile.base_url.as_deref(), saved);
    to.api_key.is_none() && (provider != Provider::Openai || crate::http::is_openai(&to.base_url))
}

/// `OLLAMA_HOST` is a listen address such as `0.0.0.0` or `box:1234`, not always a URL.
pub(crate) fn ollama_host_url(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('/');
    if host.is_empty() {
        return None;
    }
    let (scheme, rest) = host.split_once("://").unwrap_or(("http", host));
    let url = reqwest::Url::parse(&format!("{scheme}://{rest}")).ok()?;
    // A wildcard address can be listened on, but not connected to.
    let name = match url.host_str()? {
        "0.0.0.0" | "[::]" => "127.0.0.1",
        name => name,
    };
    let has_port = rest
        .split('/')
        .next()?
        .rsplit_once(':')
        .is_some_and(|(_, p)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let port = match url.port_or_known_default() {
        Some(port) if has_port || host.contains("://") => port,
        _ => 11434,
    };
    Some(format!("{scheme}://{name}:{port}{}", url.path().trim_end_matches('/')))
}

/// Rejects endpoints that could never work or that would store a password in plain view.
pub fn validate_base_url(text: &str) -> Result<()> {
    let Ok(url) = reqwest::Url::parse(text) else {
        bail!("base_url is not a valid URL");
    };
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "base_url must start with http:// or https://"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "base_url must not contain a user name or password"
    );
    ensure!(
        url.query().is_none() && url.fragment().is_none(),
        "base_url must not contain a query or fragment"
    );
    Ok(())
}

/// The model a profile runs with: its own, or the provider's saved default.
pub fn effective_model(profile: &AiProfile, saved: &ProviderSettings) -> String {
    if !profile.model.trim().is_empty() {
        return profile.model.clone();
    }
    saved.default_model.clone().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AiProvider;
    use std::sync::Arc;

    struct Env;
    impl ProviderFactory for Env {
        fn create(&self, _: &AiProfile, _: &ProviderSettings) -> Result<Arc<dyn AiProvider>> {
            unreachable!()
        }
        fn environment_key(&self, _: Provider, custom: bool) -> Option<String> {
            Some(if custom { "env-compatible" } else { "env" }.into())
        }
    }

    fn resolve(
        provider: Provider,
        profile: Option<&str>,
        key: &str,
        url: &str,
    ) -> (String, String) {
        let text = |t: &str| (!t.is_empty()).then(|| t.to_owned());
        let saved =
            ProviderSettings { api_key: text(key), base_url: text(url), ..Default::default() };
        let c = connection(&Env, provider, profile, &saved);
        (c.base_url, c.api_key.unwrap())
    }

    #[test]
    fn saved_settings_win_over_the_environment() {
        let official = "https://api.openai.com/v1";
        let is = |got: (String, String), url: &str, key: &str| {
            assert_eq!((got.0.as_str(), got.1.as_str()), (url, key));
        };
        is(resolve(Provider::Openai, None, "", ""), official, "env");
        is(resolve(Provider::Openai, None, "saved", ""), official, "saved");
        is(resolve(Provider::Openai, None, "saved", "http://a/v1/"), "http://a/v1", "saved");
        // Spelling out the default endpoint does not make it a third party.
        is(resolve(Provider::Openai, None, "", "https://api.openai.com/v1/"), official, "env");
        is(resolve(Provider::Openai, None, "", "http://a"), "http://a", "env-compatible");
        // A key saved for one server is not sent to another.
        let other = resolve(Provider::Openai, Some("http://b"), "saved", "http://a");
        is(other, "http://b", "env-compatible");
        is(resolve(Provider::Anthropic, Some("http://b"), "saved", ""), "http://b", "saved");
    }

    #[test]
    fn ollama_host_forms() {
        for (host, url) in [
            ("0.0.0.0", "http://127.0.0.1:11434"),
            ("box:1234", "http://box:1234"),
            ("box:80", "http://box:80"),
            ("http://box:1234/", "http://box:1234"),
            ("https://box", "https://box:443"),
            ("[::]:9000", "http://127.0.0.1:9000"),
        ] {
            assert_eq!(ollama_host_url(host).as_deref(), Some(url), "{host}");
        }
        assert_eq!(ollama_host_url(" "), None);
    }

    #[test]
    fn base_url_validation() {
        for good in ["https://api.example.com/v1", "http://127.0.0.1:11434"] {
            assert!(validate_base_url(good).is_ok(), "{good}");
        }
        for bad in ["example.com", "file:///etc/passwd", "https://u:p@example.com", "http://a?k=v"]
        {
            assert!(validate_base_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn debug_output_hides_the_key() {
        let saved = ProviderSettings { api_key: Some("sk-secret".into()), ..Default::default() };
        assert!(!format!("{saved:?}").contains("sk-secret"));
    }
}
