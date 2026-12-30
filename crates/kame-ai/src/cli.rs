use crate::{http::handle_line, parse, unsupported, AiProvider, Pricing, ProviderSettings};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use kame_protocol::{
    BackendType, ChatRequest, PermissionMode, Provider, Role, StreamEvent, TokenUsageRecord,
};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc,
};

/// Serializes short `agy` subprocesses (`models`, `usage`) so they don't race on
/// macOS keychain token refreshes and trigger `exit status 45` duplicate-item errors.
pub(crate) static AGY_AUTH_LOCK: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(Default::default);

/// Detects `agy` keychain / auth failures and returns an actionable hint.
pub(crate) fn agy_auth_hint(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    let is_auth = lower.contains("not logged in")
        || lower.contains("silent auth failed")
        || lower.contains("keyring")
        || lower.contains("keychain")
        || lower.contains("exit status 45")
        || lower.contains("errsec");
    is_auth.then_some(
        "macOS 키체인 인증 충돌/잠금일 수 있습니다. 터미널에서 `security unlock-keychain` 후 \
         `security delete-generic-password -s gemini -a antigravity-unified && agy login`을 \
         실행해 보세요.",
    )
}

/// Enough to show why a CLI failed; the rest is drained and discarded.
const MAX_STDERR: u64 = 16 * 1024;
/// Limit for replies that are not streamed as events.
const MAX_PLAIN_REPLY: usize = 1024 * 1024;
/// How much of an event is logged when there was no reply.
const MAX_LOGGED_EVENT: usize = 2 * 1024;
const MAX_CALL_CHARS: usize = 60;

/// What Claude may do without asking, besides running `kame`.
const CLAUDE_DEFAULT_TOOLS: [&str; 8] = [
    "Read",
    "Glob",
    "Grep",
    "Bash(ls:*)",
    "Bash(pwd)",
    "Bash(git status:*)",
    "Bash(git diff:*)",
    "Bash(git log:*)",
];

/// Agent CLIs run non-interactively over plain pipes. No PTY is involved, so
/// behaviour is the same on macOS, Linux and Windows.
pub struct CliProvider {
    provider: Provider,
    program: PathBuf,
    /// Saved key; without one the CLI uses its own login.
    api_key: Option<String>,
    env: Vec<(String, String)>,
    memory_file: Option<PathBuf>,
    attachments_dir: Option<PathBuf>,
    computer_use: bool,
    permission_mode: PermissionMode,
    allowed_tools: Vec<String>,
    pricing: Pricing,
}

impl CliProvider {
    pub fn new(provider: Provider, saved: &ProviderSettings, pricing: Pricing) -> Result<Self> {
        let program = resolve(provider, saved.cli_path.as_deref())?;
        Ok(Self {
            provider,
            program,
            api_key: saved.api_key.clone(),
            env: saved.child_env.clone(),
            memory_file: saved.memory_file.clone(),
            attachments_dir: saved.attachments_dir.clone(),
            computer_use: saved.computer_use,
            permission_mode: saved.permission_mode.unwrap_or_default(),
            allowed_tools: saved.allowed_tools.clone(),
            pricing,
        })
    }

    /// Runs a specific executable instead of searching for one.
    pub fn with_program(provider: Provider, program: PathBuf, pricing: Pricing) -> Self {
        Self {
            provider,
            program,
            api_key: None,
            env: Vec::new(),
            memory_file: None,
            attachments_dir: None,
            computer_use: false,
            permission_mode: PermissionMode::Safe,
            allowed_tools: Vec::new(),
            pricing,
        }
    }

    /// The prompt itself goes through stdin, avoiding OS argument limits and quoting.
    fn args(&self, model: &str, effort: Option<&str>, resume: Option<&str>) -> Vec<String> {
        let mut args: Vec<&str> = match self.provider {
            Provider::CodexCli => vec!["exec", "--json", "--skip-git-repo-check"],
            // A piped prompt already implies print mode in `agy`, whose `-p` is
            // an option that takes the prompt as its value.
            Provider::GeminiCli | Provider::AgyCli => vec!["--output-format", "stream-json"],
            Provider::OpencodeCli => vec!["run", "--format", "json"],
            _ => vec![
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
            ],
        };
        if let Some(id) = resume {
            args.extend(["--resume", id]);
        }
        if !model.is_empty() {
            args.extend(["--model", model]);
        }
        if matches!(self.provider, Provider::ClaudeCli | Provider::AgyCli) {
            if let Some(effort) = effort.filter(|e| !e.is_empty()) {
                args.extend(["--effort", effort]);
            }
            if self.permission_mode == PermissionMode::AutoApprove {
                args.push("--dangerously-skip-permissions");
            }
        }
        if self.provider == Provider::AgyCli && self.permission_mode == PermissionMode::AcceptEdits
        {
            args.extend(["--mode", "accept-edits"]);
        }
        if self.provider == Provider::ClaudeCli
            && self.permission_mode == PermissionMode::AcceptEdits
        {
            args.extend(["--permission-mode", "acceptEdits"]);
        }
        if self.provider == Provider::GeminiCli {
            match self.permission_mode {
                PermissionMode::AutoApprove => args.extend(["--approval-mode", "yolo"]),
                PermissionMode::AcceptEdits => args.extend(["--approval-mode", "auto_edit"]),
                PermissionMode::Safe => {}
            }
        }
        let codex_effort = (self.provider == Provider::CodexCli)
            .then_some(effort)
            .flatten()
            .filter(|e| !e.is_empty())
            .map(|e| {
                let mapped = if e == "max" { "xhigh" } else { e };
                format!("model_reasoning_effort={mapped}")
            });
        if let Some(ref cfg) = codex_effort {
            args.extend(["-c", cfg.as_str()]);
        }
        if self.provider == Provider::CodexCli {
            match self.permission_mode {
                PermissionMode::AutoApprove => {
                    args.push("--dangerously-bypass-approvals-and-sandbox");
                }
                PermissionMode::AcceptEdits => {
                    args.extend(["--sandbox", "workspace-write"]);
                    if !self.env.is_empty() {
                        args.extend(["-c", "sandbox_workspace_write.network_access=true"]);
                    }
                }
                PermissionMode::Safe => {}
            }
            args.push("-");
        }
        let mut args: Vec<String> = args.into_iter().map(str::to_owned).collect();
        if self.provider == Provider::ClaudeCli {
            args.extend(self.claude_permissions());
        }
        if self.provider == Provider::AgyCli {
            args.extend(self.agy_permissions());
        }
        args
    }

    /// The CLI's own session to go on with, if there is one.
    fn resumed<'a>(&self, req: &'a ChatRequest) -> Option<&'a str> {
        let id = req.cli_session_id.as_deref().filter(|id| !id.is_empty());
        id.filter(|_| self.provider == Provider::ClaudeCli)
    }

    /// `agy` has no option for single tools, but takes settings for one session.
    fn agy_permissions(&self) -> Vec<String> {
        let mut rules: Vec<&str> =
            self.allowed_tools.iter().filter_map(|tool| agy_rule(tool)).collect();
        if !self.env.is_empty() {
            rules.push("command(kame *)");
        }
        rules.sort_unstable();
        rules.dedup();
        let deny = (!self.env.is_empty() && !self.computer_use)
            .then_some(vec!["command(kame computer *)"]);
        if rules.is_empty() && deny.is_none() {
            return Vec::new();
        }
        let mut permissions = serde_json::Map::new();
        if !rules.is_empty() {
            permissions.insert("allow".into(), serde_json::json!(rules));
        }
        if let Some(deny) = deny {
            permissions.insert("deny".into(), serde_json::json!(deny));
        }
        let settings = serde_json::json!({ "permissions": permissions });
        vec!["--settings".to_owned(), settings.to_string()]
    }

    /// Claude refuses whatever it would have to ask for, as nobody can answer.
    /// Only looking around, talking to the cluster, its own memory, attached files and,
    /// with the user's consent, the desktop are allowed in advance.
    fn claude_permissions(&self) -> Vec<String> {
        let mut rules: Vec<String> = CLAUDE_DEFAULT_TOOLS.map(str::to_owned).into();
        if !self.env.is_empty() {
            rules.push("Bash(kame:*)".to_owned());
            let dir = std::env::temp_dir();
            let dir = dir.canonicalize().unwrap_or(dir);
            if let Some(dir) = dir.to_str().filter(|dir| dir.starts_with('/')) {
                rules.push(format!("Read(/{}/kame-browser-*.png)", dir.trim_end_matches('/')));
            }
        }
        if self.computer_use {
            rules.push("Bash(kame computer:*)".to_owned());
            // `kame computer screenshot` saves here, outside the working directory.
            let dir = std::env::temp_dir();
            let dir = dir.canonicalize().unwrap_or(dir);
            if let Some(dir) = dir.to_str().filter(|dir| dir.starts_with('/')) {
                let dir = dir.trim_end_matches('/');
                rules.push(format!("Read(/{dir}/kame-shot-*.png)"));
                rules.push(format!("Read(/{dir}/kame-shot-*.jpg)"));
            }
        }
        // In a rule, `//` starts an absolute path. Windows paths have no such form.
        if let Some(path) = self.memory_file.as_ref().and_then(|p| p.to_str()) {
            if path.starts_with('/') {
                rules.extend([format!("Read(/{path})"), format!("Edit(/{path})")]);
            }
        }
        if let Some(dir) = self.attachments_dir.as_ref().and_then(|p| p.to_str()) {
            if dir.starts_with('/') {
                rules.push(format!("Read(/{}/*)", dir.trim_end_matches('/')));
            }
        }
        for tool in self.allowed_tools.iter().filter(|tool| is_tool_name(tool)) {
            if !rules.contains(tool) {
                rules.push(tool.clone());
            }
        }
        rules.insert(0, "--allowedTools".to_owned());
        if !self.computer_use {
            // `Bash(kame:*)` includes it. A refusal also wins over auto-approval.
            rules.extend(["--disallowedTools", "Bash(kame computer:*)"].map(str::to_owned));
        }
        rules
    }

    /// Why a turn that ended normally has no reply, if it was for lack of permission.
    fn refusal(&self, turn: &parse::Turn, errors: &str) -> Option<String> {
        // Not every version of `agy` lists what it refused.
        if turn.denied.is_empty() && !errors.contains("auto-denied") {
            return None;
        }
        let tools = if turn.denied.is_empty() { "a tool".into() } else { turn.denied.join(", ") };
        let call = turn.failed_call.as_deref().map_or_else(String::new, |call| {
            let line = call.lines().next().unwrap_or_default();
            let short: String = line.chars().take(MAX_CALL_CHARS).collect();
            format!(" (`{short}{}`)", if short.len() < call.len() { "…" } else { "" })
        });
        Some(format!(
            "{} stopped without an answer, as it has no permission to use {tools}{call}. Allow it \
             in that CLI's settings, or set KAME_PERMISSION_MODE=auto_approve on its server to \
             allow everything.",
            self.provider
        ))
    }
}

/// Whether a CLI reported this as the name of a tool, which can be allowed. It
/// becomes an argument, so it must not look like an option or a list of rules.
pub fn is_tool_name(name: &str) -> bool {
    name.len() <= 200
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-.:".contains(c))
}

/// The rule that allows `agy` a tool, by the name it shows or the one it uses itself.
fn agy_rule(tool: &str) -> Option<&'static str> {
    Some(match tool.to_ascii_lowercase().as_str() {
        "bash" | "command" | "run_command" => "command(*)",
        "read" | "read_file" | "view_file" => "read_file(*)",
        "write" | "edit" | "write_file" | "edit_file" => "write_file(*)",
        "webfetch" | "read_url" => "read_url(*)",
        "execute_url" => "execute_url(*)",
        "mcp" => "mcp(*)",
        _ => return None,
    })
}

/// Finds the CLI's executable. A configured path is used as is: when it does not
/// work that is an error, not a reason to run something else.
pub(crate) fn resolve(provider: Provider, cli_path: Option<&str>) -> Result<PathBuf> {
    let name = match provider {
        Provider::ClaudeCli => "claude",
        Provider::GeminiCli => "gemini",
        Provider::CodexCli => "codex",
        Provider::AgyCli => "agy",
        Provider::OpencodeCli => "opencode",
        other => return unsupported(other, BackendType::Cli),
    };
    let Some(path) = cli_path.map(str::trim).filter(|p| !p.is_empty()) else {
        return find(name).with_context(|| format!("`{name}` CLI is not installed or not on PATH"));
    };
    let path = match (path.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    };
    if !path.is_absolute() && path.components().count() > 1 {
        bail!("cli_path must be an absolute path or a command name: {}", path.display());
    }
    find(&path).with_context(|| format!("no executable at {}", path.display()))
}

/// The variable a CLI reads its key from. The others only use their own login.
pub fn key_variable(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::ClaudeCli => Some("ANTHROPIC_API_KEY"),
        Provider::GeminiCli => Some("GEMINI_API_KEY"),
        Provider::CodexCli => Some("CODEX_API_KEY"),
        _ => None,
    }
}

/// The executable that chats with a CLI provider run.
pub fn find_cli(provider: Provider, saved: &ProviderSettings) -> Result<PathBuf> {
    resolve(provider, saved.cli_path.as_deref())
}

/// Where a provider's program is installed, ignoring any configured path.
pub fn detect_binary(provider: Provider) -> Option<PathBuf> {
    match provider {
        Provider::Ollama => find("ollama"),
        _ => resolve(provider, None).ok(),
    }
}

fn find(program: impl AsRef<OsStr>) -> Option<PathBuf> {
    // `which` also finds `.cmd`/`.exe` shims through PATHEXT on Windows.
    which::which_in(program, Some(search_path()), std::env::temp_dir()).ok()
}

/// A child process that ends with us and can find its interpreter (e.g. `node`).
pub(crate) fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env("PATH", search_path()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
}

/// [`search_path`] starting with the `kame` that was installed along with us,
/// as an older one elsewhere may lack commands.
fn path_with_own_cli() -> OsString {
    let path = search_path();
    let own = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_owned));
    let cli = format!("kame{}", std::env::consts::EXE_SUFFIX);
    let Some(own) = own.filter(|dir| dir.join(cli).is_file()) else {
        return path; // Includes `~/.cargo/bin`.
    };
    let dirs = std::iter::once(own).chain(std::env::split_paths(&path));
    std::env::join_paths(dirs).unwrap_or(path)
}

/// `PATH` plus the usual install locations, which GUI apps do not inherit.
fn search_path() -> OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&current).collect();
    if let Some(home) = dirs::home_dir() {
        dirs.extend(home_bin_dirs(&home));
    }
    if cfg!(windows) {
        dirs.extend(dirs::config_dir().map(|d| d.join("npm")));
        dirs.extend(dirs::data_local_dir().map(|d| d.join("pnpm")));
    } else {
        let system =
            ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin", "/opt/local/bin"];
        dirs.extend(system.map(PathBuf::from));
    }
    std::env::join_paths(dirs).unwrap_or(current)
}

/// Where package and version managers put executables under a home directory.
fn home_bin_dirs(home: &Path) -> Vec<PathBuf> {
    let fixed = [
        ".kame/bin",
        ".local/bin",
        ".opencode/bin",
        ".npm-global/bin",
        ".bun/bin",
        ".volta/bin",
        ".cargo/bin",
    ];
    let managed = [
        ".local/share/fnm/aliases/default/bin",
        "Library/Application Support/fnm/aliases/default/bin",
        ".local/share/mise/shims",
        ".asdf/shims",
        "Library/pnpm",
        ".local/share/pnpm",
        ".yarn/bin",
    ];
    let mut dirs: Vec<PathBuf> = fixed.iter().map(|sub| home.join(sub)).collect();
    dirs.extend(nvm_bin_dirs(home));
    dirs.extend(managed.iter().map(|sub| home.join(sub)));
    dirs
}

/// The `bin` of every Node installed by nvm, newest version first.
fn nvm_bin_dirs(home: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) else {
        return Vec::new();
    };
    let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
        .flatten()
        .map(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // Compared as numbers, because v9 sorts after v24 as text.
            let version = name.trim_start_matches('v').split('.').map_while(|n| n.parse().ok());
            (version.collect(), entry.path().join("bin"))
        })
        .collect();
    versions.sort_by(|a, b| b.cmp(a));
    versions.into_iter().map(|(_, bin)| bin).collect()
}

/// CLIs take a single prompt, so earlier turns are included as a transcript, unless
/// the CLI resumes a session that has them.
fn render_prompt(req: &ChatRequest, resumed: bool) -> String {
    let mut prompt = String::new();
    if resumed {
        return req.messages.last().map_or(prompt, |last| last.content.clone());
    }
    if let Some(system) = &req.system {
        prompt.push_str(&format!("<instructions>\n{system}\n</instructions>\n\n"));
    }
    let Some((last, history)) = req.messages.split_last() else {
        return prompt;
    };
    if !history.is_empty() {
        prompt.push_str("<conversation_so_far>\n");
        for m in history {
            let who = if m.role == Role::Assistant { "Assistant" } else { "User" };
            prompt.push_str(&format!("{who}: {}\n\n", m.content));
        }
        prompt.push_str("</conversation_so_far>\n\n");
    }
    prompt + &last.content
}

#[async_trait]
impl AiProvider for CliProvider {
    fn backend_type(&self) -> BackendType {
        BackendType::Cli
    }

    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<TokenUsageRecord> {
        let cwd = req.working_dir.as_deref().map_or_else(std::env::temp_dir, PathBuf::from);
        if !Path::new(&cwd).is_dir() {
            bail!("working directory does not exist: {}", cwd.display());
        }
        let resume = self.resumed(&req);
        let mut command = command(&self.program);
        command
            .args(self.args(&req.model, req.effort.as_deref(), resume))
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if !self.env.is_empty() {
            command.envs(self.env.iter().map(|(name, value)| (name, value)));
            command.env("PATH", path_with_own_cli());
        }
        if let Some(key) = &self.api_key {
            if let Some(variable) = key_variable(self.provider) {
                command.env(variable, key);
            }
        }

        let mut child = command
            .spawn()
            .with_context(|| format!("failed to start {}", self.program.display()))?;
        let mut stdin = child.stdin.take().context("child stdin unavailable")?;
        let stdout = child.stdout.take().context("child stdout unavailable")?;
        let mut stderr = child.stderr.take().context("child stderr unavailable")?;

        let parser: parse::ParseFn = match self.provider {
            Provider::GeminiCli => parse::gemini_cli,
            Provider::CodexCli => parse::codex_cli,
            Provider::AgyCli => parse::agy_cli,
            Provider::OpencodeCli => parse::opencode_cli,
            _ => parse::claude_cli,
        };
        let prompt = render_prompt(&req, resume.is_some());

        // All three pipes are serviced concurrently so no full buffer can deadlock.
        let write = async move {
            // A CLI that exits early closes the pipe; its own error is more useful.
            let _ = stdin.write_all(prompt.as_bytes()).await;
            let _ = stdin.shutdown().await;
        };
        let read_errors = async {
            let mut bytes = Vec::new();
            let _ = (&mut stderr).take(MAX_STDERR).read_to_end(&mut bytes).await;
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
            String::from_utf8_lossy(&bytes).trim().to_owned()
        };
        let read_reply = async {
            let mut turn = parse::Turn::default();
            let mut lines = BufReader::new(stdout).split(b'\n');
            let mut outcome = Ok(());
            let mut last_event = String::new();
            // Wrappers around codex may print the bare reply instead of events.
            let mut plain = String::new();
            let mut plain_only = self.provider == Provider::CodexCli;
            while let Some(line) = lines.next_segment().await? {
                let line = String::from_utf8_lossy(&line);
                if parse::json_payload(&line).is_some() {
                    plain_only = false;
                    last_event = line.clone().into_owned();
                }
                if plain_only && plain.len() < MAX_PLAIN_REPLY {
                    plain.push_str(line.trim_end_matches('\r'));
                    plain.push('\n');
                }
                // Keep draining after a failure so the process can exit by itself.
                if outcome.is_ok() {
                    outcome = handle_line(&line, parser, &mut turn, &tx).await;
                }
            }
            outcome.map(|()| (turn, if plain_only { plain } else { String::new() }, last_event))
        };
        let ((), errors, turn) = tokio::join!(write, read_errors, read_reply);
        let status = child.wait().await?;
        let (mut turn, plain, last_event) = turn?;
        if !turn.denied.is_empty() {
            let _ = tx.send(StreamEvent::Denied { tools: turn.denied.clone() }).await;
        }
        let plain = plain.trim();
        if status.success() && !plain.is_empty() {
            let _ = tx.send(StreamEvent::Delta { text: plain.to_owned() }).await;
            turn.reply.push_str(plain);
            turn.finished = true;
        }
        if !status.success() || !turn.finished {
            let mut tail: Vec<&str> = errors.lines().rev().take(5).collect();
            tail.extend(turn.last_error.as_deref());
            let tail = tail.join(" | ");
            if self.provider == Provider::AgyCli {
                if let Some(hint) = agy_auth_hint(&tail) {
                    bail!("{} {status} without a complete reply: {tail}\n{hint}", self.provider);
                }
            }
            bail!("{} {status} without a complete reply: {tail}", self.provider);
        }
        if !turn.has_text() {
            let event = crate::truncate_middle(last_event, MAX_LOGGED_EVENT);
            tracing::warn!(provider = %self.provider, event, stderr = errors, "empty reply");
            if let Some(reason) = self.refusal(&turn, &errors) {
                bail!(reason);
            }
        }

        let cli_session_id = turn.cli_session_id.take();
        let context_tokens = turn.context;
        let usage = turn.into_record(BackendType::Cli, self.provider, &req.model, |model, t| {
            self.pricing.estimate(model, t)
        });
        let _ = tx
            .send(StreamEvent::Done { usage: usage.clone(), cli_session_id, context_tokens })
            .await;
        Ok(usage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kame_protocol::ChatMessage;

    #[test]
    fn prompt_includes_history_only_when_present() {
        let msg = |role, content: &str| ChatMessage { role, content: content.into() };
        let mut req = ChatRequest { messages: vec![msg(Role::User, "hi")], ..Default::default() };
        assert_eq!(render_prompt(&req, false), "hi");
        req.messages.push(msg(Role::Assistant, "hello"));
        req.messages.push(msg(Role::User, "bye"));
        let prompt = render_prompt(&req, false);
        assert!(prompt.contains("Assistant: hello"));
        assert!(prompt.ends_with("bye"));
    }

    #[test]
    fn only_claude_resumes_sessions() {
        let msg = |role, content: &str| ChatMessage { role, content: content.into() };
        let req = |id: &str| ChatRequest {
            system: Some("be kind".into()),
            messages: vec![
                msg(Role::User, "hi"),
                msg(Role::Assistant, "hello"),
                msg(Role::User, "bye\n\n/files/a.png"),
            ],
            cli_session_id: Some(id.into()),
            ..Default::default()
        };
        let run = |provider, req: ChatRequest| {
            let cli = CliProvider::with_program(provider, "x".into(), Pricing::default());
            let resume = cli.resumed(&req);
            (cli.args("", None, resume), render_prompt(&req, resume.is_some()))
        };
        let (args, prompt) = run(Provider::ClaudeCli, req("s-1"));
        assert!(args.windows(2).any(|a| a == ["--resume", "s-1"]), "{args:?}");
        assert_eq!(prompt, "bye\n\n/files/a.png");

        for (provider, id) in
            [(Provider::ClaudeCli, ""), (Provider::AgyCli, "s-1"), (Provider::CodexCli, "s-1")]
        {
            let (args, prompt) = run(provider, req(id));
            assert!(!args.iter().any(|a| a == "--resume"), "{args:?}");
            // Without its own session, there is nothing to resume later.
            assert!(!args.iter().any(|a| a == "--no-session-persistence"), "{args:?}");
            assert!(prompt.contains("<instructions>") && prompt.contains("<conversation_so_far>"));
        }
    }

    #[test]
    fn agy_and_opencode_arguments() {
        let args = |provider, model| {
            CliProvider::with_program(provider, "x".into(), Pricing::default())
                .args(model, None, None)
        };
        assert_eq!(args(Provider::AgyCli, ""), ["--output-format", "stream-json"]);
        assert_eq!(args(Provider::AgyCli, "m"), ["--output-format", "stream-json", "--model", "m"]);
        assert_eq!(args(Provider::OpencodeCli, ""), ["run", "--format", "json"]);
        assert_eq!(
            args(Provider::OpencodeCli, "a/m"),
            ["run", "--format", "json", "--model", "a/m"]
        );
    }

    #[test]
    fn effort_and_auto_approval_reach_the_clis_that_know_them() {
        const SKIP: &str = "--dangerously-skip-permissions";
        for (provider, effort_supported) in [
            (Provider::ClaudeCli, true),
            (Provider::AgyCli, true),
            (Provider::CodexCli, true),
            (Provider::GeminiCli, false),
            (Provider::OpencodeCli, false),
        ] {
            let mut cli = CliProvider::with_program(provider, "x".into(), Pricing::default());
            let has_effort = |args: &[String]| {
                args.windows(2).any(|a| {
                    a == ["--effort", "high"] || a == ["-c", "model_reasoning_effort=high"]
                })
            };
            let args = cli.args("m", Some("high"), None);
            assert_eq!(has_effort(&args), effort_supported, "{args:?}");
            assert!(!args.iter().any(|a| a == SKIP), "{args:?}");
            for none in [None, Some("")] {
                let args = cli.args("m", none, None);
                assert!(
                    !args.iter().any(|a| a == "--effort" || a.contains("model_reasoning_effort")),
                    "{args:?}"
                );
            }
            cli.permission_mode = PermissionMode::AutoApprove;
            let args = cli.args("m", None, None);
            let auto_flag = match provider {
                Provider::ClaudeCli | Provider::AgyCli => args.iter().any(|a| a == SKIP),
                Provider::GeminiCli => args.windows(2).any(|a| a == ["--approval-mode", "yolo"]),
                Provider::CodexCli => {
                    args.iter().any(|a| a == "--dangerously-bypass-approvals-and-sandbox")
                }
                _ => true,
            };
            assert!(auto_flag, "{provider}: {args:?}");
        }

        // Codex accept_edits enables workspace-write and localhost network for `kame`.
        let mut codex =
            CliProvider::with_program(Provider::CodexCli, "x".into(), Pricing::default());
        codex.permission_mode = PermissionMode::AcceptEdits;
        codex.env.push(("KAME_URL".into(), "http://127.0.0.1:7878".into()));
        let args = codex.args("m", Some("max"), None);
        assert!(args.windows(2).any(|a| a == ["--sandbox", "workspace-write"]), "{args:?}");
        assert!(
            args.windows(2).any(|a| a == ["-c", "sandbox_workspace_write.network_access=true"]),
            "{args:?}"
        );
        assert!(args.windows(2).any(|a| a == ["-c", "model_reasoning_effort=xhigh"]), "{args:?}");

        // Agy pre-allows `kame` when session env is configured, denying `kame computer` unless enabled.
        let mut agy = CliProvider::with_program(Provider::AgyCli, "x".into(), Pricing::default());
        agy.env.push(("KAME_URL".into(), "http://127.0.0.1:7878".into()));
        let args = agy.args("m", None, None);
        let settings = args.last().unwrap();
        assert!(settings.contains("command(kame *)"), "{settings}");
        assert!(settings.contains("command(kame computer *)"), "{settings}");
    }

    #[test]
    fn claude_may_look_around_and_use_the_computer_only_when_enabled() {
        let rules = |computer_use| {
            let saved = ProviderSettings {
                cli_path: Some(std::env::current_exe().unwrap().to_string_lossy().into_owned()),
                child_env: vec![("KAME_URL".into(), "x".into())],
                computer_use,
                ..Default::default()
            };
            let claude = CliProvider::new(Provider::ClaudeCli, &saved, Pricing::default()).unwrap();
            let args = claude.claude_permissions();
            assert_eq!(args[0], "--allowedTools");
            let end = args.iter().position(|a| a == "--disallowedTools").unwrap_or(args.len());
            (args[1..end].to_vec(), args[end..].to_vec())
        };
        let (allowed, refused) = rules(false);
        for rule in CLAUDE_DEFAULT_TOOLS.into_iter().chain(["Bash(kame:*)"]) {
            assert!(allowed.iter().any(|r| r == rule), "{rule} not in {allowed:?}");
        }
        let computer = "Bash(kame computer:*)".to_owned();
        assert!(!allowed.contains(&computer), "{allowed:?}");
        assert_eq!(refused, ["--disallowedTools", &computer]);

        let (enabled, refused) = rules(true);
        assert!(enabled.starts_with(&allowed), "{enabled:?}");
        assert!(enabled.contains(&computer) && refused.is_empty(), "{enabled:?}");
        #[cfg(unix)]
        assert!(
            enabled.iter().any(|r| r.starts_with("Read(//") && r.ends_with("/kame-shot-*.png)")),
            "{enabled:?}"
        );
    }

    #[test]
    fn tools_the_user_allowed_reach_the_clis() {
        let cli = |provider, tools: &[&str]| {
            let mut cli = CliProvider::with_program(provider, "x".into(), Pricing::default());
            cli.allowed_tools = tools.iter().map(|tool| (*tool).to_owned()).collect();
            cli.args("", None, None)
        };
        let tools = ["WebFetch", "Read", "mcp__a__b", "--dangerously-skip-permissions", "a tool"];
        let args = cli(Provider::ClaudeCli, &tools);
        let allowed = args.iter().position(|a| a == "--allowedTools").unwrap();
        let refused = args.iter().position(|a| a == "--disallowedTools").unwrap();
        for (tool, count) in tools.into_iter().zip([1, 1, 1, 0, 0]) {
            let found = args[allowed..refused].iter().filter(|a| *a == tool).count();
            assert_eq!(found, count, "{tool}: {args:?}");
        }
        assert!(!args.contains(&tools[3].to_owned()));

        let args = cli(Provider::AgyCli, &["Bash", "Unknown"]);
        assert_eq!(args[2..], ["--settings", r#"{"permissions":{"allow":["command(*)"]}}"#]);
        assert_eq!(cli(Provider::AgyCli, &["Unknown"]).len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn claude_may_read_attached_files() {
        let mut claude =
            CliProvider::with_program(Provider::ClaudeCli, "x".into(), Pricing::default());
        // Without a server to talk to, `kame` is of no use.
        assert!(!claude.claude_permissions().contains(&"Bash(kame:*)".to_owned()));
        claude.attachments_dir = Some("/data/my files/attachments".into());
        let rule = "Read(//data/my files/attachments/*)".to_owned();
        assert!(claude.claude_permissions().contains(&rule));
    }

    #[test]
    fn finds_executables_in_the_newest_nvm_node() {
        let home = std::env::temp_dir().join(format!("kame-nvm-{}", std::process::id()));
        let install = |version: &str, name: &str| {
            let bin = home.join(".nvm/versions/node").join(version).join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            let program = bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            std::fs::write(&program, "").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
            }
            program
        };
        install("v9.11.2", "claude");
        let newest = install("v24.16.0", "claude");
        install("v24.9.0", "claude");
        let only_in_old = install("v9.11.2", "gemini");
        let opencode = home.join(format!(".opencode/bin/opencode{}", std::env::consts::EXE_SUFFIX));
        std::fs::create_dir_all(opencode.parent().unwrap()).unwrap();
        std::fs::copy(&newest, &opencode).unwrap();

        let path = std::env::join_paths(home_bin_dirs(&home)).unwrap();
        let find = |name: &str| which::which_in(name, Some(&path), &home).ok();
        let found = (find("claude"), find("gemini"), find("codex"), find("opencode"));
        std::fs::remove_dir_all(&home).unwrap();
        assert_eq!(found, (Some(newest), Some(only_in_old), None, Some(opencode)));
    }
}
