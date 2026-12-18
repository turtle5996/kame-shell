use crate::{AiProfile, BackendType, ModelSource, Node, Provider};
use serde::{Deserialize, Serialize};

impl Provider {
    /// Providers that have their own entry in the settings.
    pub const CONFIGURABLE: [Provider; 9] = [
        Provider::Anthropic,
        Provider::Google,
        Provider::Openai,
        Provider::ClaudeCli,
        Provider::GeminiCli,
        Provider::CodexCli,
        Provider::AgyCli,
        Provider::OpencodeCli,
        Provider::Ollama,
    ];
}

/// How a provider is set up. Never contains a whole API key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderStatus {
    pub provider: Provider,
    pub backend_type: BackendType,
    /// Has what it needs to be tried: a key, an executable or a local server.
    pub configured: bool,
    /// A key is saved or comes from the environment.
    pub has_api_key: bool,
    /// For example `sk-ant-...a1b2`.
    pub api_key_masked: Option<String>,
    /// Saved values only; `None` means the default is used.
    pub base_url: Option<String>,
    pub cli_path: Option<String>,
    /// Found on `PATH` or in a usual install location.
    pub detected_binary: Option<String>,
    pub default_model: Option<String>,
}

/// Fields left out are unchanged; an empty string clears a field, except for
/// `api_key`, which needs `clear_api_key`. Not `Debug`, as it carries a secret.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct UpdateProviderConfig {
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
    pub base_url: Option<String>,
    pub cli_path: Option<String>,
    pub default_model: Option<String>,
}

/// The models that can be chosen for a provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderModels {
    pub models: Vec<String>,
    pub source: ModelSource,
}

/// What a scan for installed and configured AIs found on a node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveryResult {
    pub node: Node,
    /// Providers that can be used right now.
    pub detected: Vec<Provider>,
    /// The profiles that run on the node.
    pub profiles: Vec<AiProfile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderTestResult {
    pub provider: Provider,
    pub ok: bool,
    pub message: String,
    pub latency_ms: u64,
    /// CLI backends only.
    pub version: Option<String>,
    /// HTTP backends only; may be just the first page.
    pub models: Vec<String>,
}
