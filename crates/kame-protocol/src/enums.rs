use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownVariant(pub String);

impl fmt::Display for UnknownVariant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown value: {}", self.0)
    }
}
impl std::error::Error for UnknownVariant {}

/// Declares an enum whose serde, `Display` and `FromStr` forms are one string,
/// so the JSON and SQLite representations can never drift apart.
macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $text)] $variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.pad(self.as_str()) }
        }
        impl FromStr for $name {
            type Err = UnknownVariant;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s { $($text => Ok($name::$variant),)+ other => Err(UnknownVariant(other.to_owned())) }
            }
        }
    };
}

string_enum!(
    /// How an AI profile is executed.
    BackendType { Api => "api", Cli => "cli", Local => "local" }
);
string_enum!(
    /// Where a list of models comes from: the provider itself, or what is built in.
    ModelSource { Live => "live", Catalog => "catalog" }
);
string_enum!(Os { Macos => "macos", Windows => "windows", Linux => "linux" });
string_enum!(NodeMode {
    Hub => "hub", Connected => "connected", Standalone => "standalone", Offline => "offline",
});
string_enum!(ProjectKind { Git => "git", Folder => "folder" });
string_enum!(Role { User => "user", Assistant => "assistant", Tool => "tool", System => "system" });
string_enum!(InputModality { Text => "text", Voice => "voice" });
string_enum!(TransferStatus {
    Queued => "queued", Transferring => "transferring", Completed => "completed", Failed => "failed",
});
string_enum!(
    /// How a node posts to Discord.
    DiscordMode { Webhook => "webhook", BotToken => "bot_token" }
);
string_enum!(AutomationTrigger { Cron => "cron", Once => "once", Webhook => "webhook" });
string_enum!(AutomationStatus {
    Running => "running", Completed => "completed", Failed => "failed",
});
string_enum!(
    /// The column of the task board a task is in.
    TaskStatus {
        Todo => "todo", Running => "running", Review => "review", Done => "done", Failed => "failed",
    }
);
string_enum!(Provider {
    Anthropic => "anthropic", Google => "google", Openai => "openai",
    ClaudeCli => "claude-cli", GeminiCli => "gemini-cli", CodexCli => "codex-cli",
    AgyCli => "agy-cli", OpencodeCli => "opencode-cli",
    Ollama => "ollama", Llamacpp => "llamacpp", Vllm => "vllm", Mlx => "mlx",
});

impl Os {
    pub fn current() -> Self {
        match std::env::consts::OS {
            "macos" => Os::Macos,
            "windows" => Os::Windows,
            _ => Os::Linux,
        }
    }
}

impl Provider {
    /// The only backend type each provider can run under.
    pub fn backend_type(self) -> BackendType {
        match self {
            Provider::Anthropic | Provider::Google | Provider::Openai => BackendType::Api,
            Provider::ClaudeCli
            | Provider::GeminiCli
            | Provider::CodexCli
            | Provider::AgyCli
            | Provider::OpencodeCli => BackendType::Cli,
            Provider::Ollama | Provider::Llamacpp | Provider::Vllm | Provider::Mlx => {
                BackendType::Local
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_and_json_forms_agree() {
        for p in Provider::ALL {
            assert_eq!(p.as_str().parse::<Provider>().unwrap(), *p);
            assert_eq!(serde_json::to_string(p).unwrap(), format!("\"{p}\""));
        }
        assert_eq!("api".parse::<BackendType>().unwrap(), BackendType::Api);
        assert!("API".parse::<BackendType>().is_err());
    }
}
