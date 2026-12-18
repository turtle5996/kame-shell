//! Drives the real adapters against an in-process HTTP server and a real child process.

use kame_ai::{
    available_models, list_models, test_provider, AiConfig, AiProvider, LocalProvider,
    ProviderFactory, ProviderSettings,
};
use kame_protocol::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
};

/// Serves one canned response and returns its base URL.
async fn serve_once(status: &'static str, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut seen = Vec::new();
        let mut buf = [0u8; 4096];
        // The JSON request body is the last thing sent and ends with `}`.
        // A GET has no body and ends with its headers.
        while !seen.ends_with(b"}") && !(seen.starts_with(b"GET") && seen.ends_with(b"\r\n\r\n")) {
            let n = socket.read(&mut buf).await.unwrap();
            seen.extend_from_slice(&buf[..n]);
        }
        let head = format!("HTTP/1.1 {status}\r\nconnection: close\r\n\r\n{body}");
        socket.write_all(head.as_bytes()).await.unwrap();
    });
    url
}

fn request() -> ChatRequest {
    ChatRequest {
        model: "m".into(),
        messages: vec![ChatMessage { role: Role::User, content: "hi".into() }],
        ..Default::default()
    }
}

async fn collect(provider: &dyn AiProvider) -> anyhow::Result<(String, TokenUsageRecord)> {
    let (tx, mut rx) = mpsc::channel(64);
    let usage = provider.stream_chat(request(), tx).await?;
    let mut text = String::new();
    while let Some(event) = rx.recv().await {
        if let StreamEvent::Delta { text: t } = event {
            text.push_str(&t);
        }
    }
    Ok((text, usage))
}

#[tokio::test]
async fn ollama_streams_and_costs_nothing() {
    let url = serve_once(
        "200 OK",
        "{\"message\":{\"content\":\"he\"},\"done\":false}\n{\"message\":{\"content\":\"y\"},\"done\":true,\"prompt_eval_count\":4,\"eval_count\":2}\n",
    )
    .await;
    let provider = LocalProvider::new(Provider::Ollama, url).unwrap();
    let (text, usage) = collect(&provider).await.unwrap();
    assert_eq!(text, "hey");
    assert_eq!((usage.input_tokens, usage.output_tokens), (4, 2));
    assert_eq!(usage.estimated_cost_usd, 0.0);
    assert_eq!(provider.backend_type(), BackendType::Local);
}

#[tokio::test]
async fn truncated_streams_and_http_errors_are_failures() {
    let url = serve_once("200 OK", "{\"message\":{\"content\":\"he\"},\"done\":false}\n").await;
    let provider = LocalProvider::new(Provider::Ollama, url).unwrap();
    assert!(collect(&provider).await.unwrap_err().to_string().contains("ended before"));

    let url = serve_once("404 Not Found", "{\"error\":\"model 'm' not found\"}").await;
    let provider = LocalProvider::new(Provider::Ollama, url).unwrap();
    assert!(collect(&provider).await.unwrap_err().to_string().contains("model 'm' not found"));
}

#[tokio::test]
async fn factory_selects_the_openai_compatible_api_adapter() {
    let url = serve_once(
        "200 OK",
        "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":1}}\n\ndata: [DONE]\n\n",
    )
    .await;
    let profile = AiProfile {
        id: "p".into(),
        name: "p".into(),
        color: "#fff".into(),
        backend_type: BackendType::Api,
        provider: Provider::Openai,
        model: "m".into(),
        default_node_id: None,
        voice_id: None,
        home_dir: None,
        base_url: Some(url),
        role_title: None,
    };
    let provider = AiConfig::default().create(&profile, &ProviderSettings::default()).unwrap();
    assert_eq!(provider.backend_type(), BackendType::Api);
    let (text, usage) = collect(provider.as_ref()).await.unwrap();
    assert_eq!((text.as_str(), usage.input_tokens), ("ok", 3));
}

#[cfg(unix)]
fn script(name: &str, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::temp_dir().join(format!("kame-ai-{}-{name}", std::process::id()));
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
#[tokio::test]
async fn cli_pipes_the_prompt_and_reports_failures() {
    use kame_ai::{CliProvider, Pricing};
    let run = |path: std::path::PathBuf| async move {
        let provider =
            CliProvider::with_program(Provider::ClaudeCli, path.clone(), Pricing::default());
        let result = collect(&provider).await;
        std::fs::remove_file(path).unwrap();
        result
    };

    let echo = script(
        "ok",
        r#"read -r prompt; printf '{"type":"result","is_error":false,"result":"got %s","total_cost_usd":0.5,"usage":{"input_tokens":1,"output_tokens":2}}\n' "$prompt""#,
    );
    let (text, usage) = run(echo).await.unwrap();
    assert_eq!(text, "got hi");
    assert_eq!(usage.estimated_cost_usd, 0.5);

    let fail = script("fail", "echo 'please log in' >&2; exit 1");
    assert!(run(fail).await.unwrap_err().to_string().contains("please log in"));
}

#[cfg(unix)]
#[tokio::test]
async fn codex_runs_from_the_configured_path() {
    let profile = AiProfile {
        id: "codex".into(),
        name: "Codex".into(),
        color: "#fff".into(),
        backend_type: BackendType::Cli,
        provider: Provider::CodexCli,
        model: String::new(),
        default_node_id: None,
        voice_id: None,
        home_dir: None,
        base_url: None,
        role_title: None,
    };
    let run = |path: std::path::PathBuf| {
        let saved = ProviderSettings {
            api_key: Some("k1".into()),
            cli_path: Some(path.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let provider = AiConfig::default().create(&profile, &saved).unwrap();
        async move {
            let result = collect(provider.as_ref()).await;
            std::fs::remove_file(path).unwrap();
            result
        }
    };

    let events = script(
        "codex-json",
        r#"read -r prompt
printf '{"type":"item.completed","item":{"type":"agent_message","text":"%s|%s|%s"}}\n' "$*" "$prompt" "$CODEX_API_KEY"
echo '{"type":"turn.completed","usage":{"input_tokens":9,"cached_input_tokens":4,"output_tokens":2}}'"#,
    );
    let (text, usage) = run(events).await.unwrap();
    assert_eq!(text, "exec --json --skip-git-repo-check --model m -|hi|k1");
    assert_eq!((usage.input_tokens, usage.cache_read_tokens, usage.output_tokens), (5, 4, 2));

    let plain = script("codex-text", "cat >/dev/null; printf 'first\\n\\nsecond\\n'");
    assert_eq!(run(plain).await.unwrap().0, "first\n\nsecond");

    let broken = script("codex-cut", r#"echo '{"type":"error","message":"stream lost"}'; exit 1"#);
    assert!(run(broken).await.unwrap_err().to_string().contains("stream lost"));

    // A wrong path is reported instead of running some other codex.
    let saved = ProviderSettings { cli_path: Some("/nope/codex".into()), ..Default::default() };
    let error = AiConfig::default().create(&profile, &saved).err().unwrap();
    assert!(error.to_string().contains("/nope/codex"));
}

#[cfg(unix)]
#[tokio::test]
async fn claude_can_reach_the_cluster_and_its_memory() {
    let path = script(
        "claude-env",
        r#"cat >/dev/null; for a in "$@"; do case "$a" in *MEMORY.md*) rules="$rules|$a";; esac; done
printf '{"type":"result","is_error":false,"result":"%s|%s%s","usage":{}}\n' "$KAME_URL" "$KAME_TOKEN" "$rules""#,
    );
    let profile = AiProfile {
        id: "claude".into(),
        name: "Claude".into(),
        color: "#fff".into(),
        backend_type: BackendType::Cli,
        provider: Provider::ClaudeCli,
        model: String::new(),
        default_node_id: None,
        voice_id: None,
        home_dir: None,
        base_url: None,
        role_title: None,
    };
    let env = [("KAME_URL", "http://127.0.0.1:1"), ("KAME_TOKEN", "t0ken")];
    let saved = ProviderSettings {
        cli_path: Some(path.to_string_lossy().into_owned()),
        child_env: env.map(|(k, v)| (k.to_owned(), v.to_owned())).into(),
        memory_file: Some("/data dir/MEMORY.md".into()),
        ..Default::default()
    };
    assert!(!format!("{saved:?}").contains("t0ken"));
    let provider = AiConfig::default().create(&profile, &saved).unwrap();
    let (text, _) = collect(provider.as_ref()).await.unwrap();
    std::fs::remove_file(path).unwrap();
    let rules = "Read(//data dir/MEMORY.md)|Edit(//data dir/MEMORY.md)";
    assert_eq!(text, format!("http://127.0.0.1:1|t0ken|{rules}"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_refused_tool_is_reported_instead_of_an_empty_reply() {
    use kame_ai::{CliProvider, Pricing};
    let run = async |name: &str, events: &str| {
        let path = script(name, &format!("cat >/dev/null\n{events}"));
        let agy = CliProvider::with_program(Provider::AgyCli, path.clone(), Pricing::default());
        let result = collect(&agy).await;
        std::fs::remove_file(path).unwrap();
        result
    };
    let error = run(
        "agy-denied",
        r#"echo '{"event":"step_update","step_update":{"step_index":2,"state":"ERROR","step_type":"tool","tool_info":{"parameters":{"CommandLine":"kame --help"}}}}'
echo '{"event":"result","result":{"status":"SUCCESS","response":"","usage":{},"denied_actions":[{"action":"command","display_name":"Bash"}]}}'"#,
    )
    .await
    .unwrap_err()
    .to_string();
    for part in ["agy-cli", "Bash (`kame --help`)", "KAME_PERMISSION_MODE=auto_approve"] {
        assert!(error.contains(part), "{part} not in {error}");
    }
    assert!(error.chars().count() < 300, "{error}"); // What fits on Discord.

    let nothing = r#"echo '{"event":"result","result":{"status":"SUCCESS","response":" "}}'"#;
    let hint = r#"echo 'no output produced, so it was auto-denied' >&2"#;
    assert!(run("agy-old", &format!("{hint}\n{nothing}")).await.is_err());
    // Having nothing to say is not a failure.
    assert!(run("agy-silent", nothing).await.unwrap().0.trim().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn refused_tools_are_reported_whether_or_not_there_is_an_answer() {
    use kame_ai::{CliProvider, Pricing};
    for (name, provider, answer, fails) in [
        (
            "denied-claude",
            Provider::ClaudeCli,
            r#"{"type":"result","result":"I may not.","permission_denials":[{"tool_name":"Bash"}]}"#,
            false,
        ),
        (
            "denied-agy",
            Provider::AgyCli,
            r#"{"event":"result","result":{"status":"SUCCESS","response":"","denied_actions":[{"display_name":"Bash"}]}}"#,
            true,
        ),
    ] {
        let path = script(name, &format!("cat >/dev/null\necho '{answer}'"));
        let cli = CliProvider::with_program(provider, path.clone(), Pricing::default());
        let (tx, mut rx) = mpsc::channel(64);
        assert_eq!(cli.stream_chat(request(), tx).await.is_err(), fails, "{name}");
        std::fs::remove_file(path).unwrap();
        let mut denied = Vec::new();
        while let Some(event) = rx.recv().await {
            if let StreamEvent::Denied { tools } = event {
                denied.extend(tools);
            }
        }
        assert_eq!(denied, ["Bash"], "{name}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn the_permission_mode_comes_from_the_profile_or_the_environment() {
    use kame_protocol::PermissionMode::{AutoApprove, Safe};
    let path = script(
        "agy-mode",
        r#"cat >/dev/null; printf '{"event":"result","result":{"status":"SUCCESS","response":"%s"}}\n' "$*""#,
    );
    let profile: AiProfile = serde_json::from_value(serde_json::json!({
        "id": "p", "name": "p", "color": "#fff", "backend_type": "cli", "provider": "agy-cli",
        "model": "",
    }))
    .unwrap();
    for (environment, own, skips) in [
        ("", None, false),
        ("auto_approve", None, true),
        ("auto_approve", Some(Safe), false),
        ("", Some(AutoApprove), true),
        ("yolo", None, false),
    ] {
        let mut config = AiConfig::default();
        config.secrets.insert("KAME_PERMISSION_MODE".into(), environment.into());
        let saved = ProviderSettings {
            cli_path: Some(path.to_string_lossy().into_owned()),
            permission_mode: own,
            ..Default::default()
        };
        let agy = config.create(&profile, &saved).unwrap();
        let (args, _) = collect(agy.as_ref()).await.unwrap();
        assert_eq!(args.contains("--dangerously-skip-permissions"), skips, "{environment} {own:?}");
    }
    std::fs::remove_file(path).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn agy_and_opencode_chat_and_report_their_version() {
    for (provider, reply, args) in [
        (
            Provider::AgyCli,
            r#"{"event":"result","result":{"status":"SUCCESS","response":"%s|%s","usage":{}}}"#,
            "--output-format stream-json --model m",
        ),
        (
            Provider::OpencodeCli,
            r#"{"type":"text","part":{"text":"%s|%s"}}\n{"type":"step_finish","part":{"reason":"stop"}}"#,
            "run --format json --model m",
        ),
    ] {
        let path = script(
            provider.as_str(),
            &format!(
                "[ \"$1\" = --version ] && echo 1.2.3 && exit\nread -r prompt\nprintf '{reply}\\n' \"$*\" \"$prompt\""
            ),
        );
        let profile = AiProfile {
            id: "p".into(),
            name: "p".into(),
            color: "#fff".into(),
            backend_type: provider.backend_type(),
            provider,
            model: String::new(),
            default_node_id: None,
            voice_id: None,
            home_dir: None,
            base_url: None,
            role_title: None,
        };
        let saved = ProviderSettings {
            cli_path: Some(path.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let chat = AiConfig::default().create(&profile, &saved).unwrap();
        let (text, usage) = collect(chat.as_ref()).await.unwrap();
        let test = test_provider(&AiConfig::default(), provider, &saved).await;
        std::fs::remove_file(path).unwrap();
        assert_eq!(text, format!("{args}|hi"));
        assert_eq!((usage.backend_type, usage.provider), (BackendType::Cli, provider));
        assert_eq!((test.ok, test.version.as_deref()), (true, Some("1.2.3")), "{test:?}");
    }
}

#[tokio::test]
async fn api_probe_reports_models_and_never_repeats_the_key() {
    let probe = async |provider, status, body| {
        let saved = ProviderSettings {
            api_key: Some("sk-secret".into()),
            base_url: Some(serve_once(status, body).await),
            ..Default::default()
        };
        test_provider(&AiConfig::default(), provider, &saved).await
    };
    let result = probe(Provider::Google, "200 OK", r#"{"models":[{"name":"models/g"}]}"#).await;
    assert!(result.ok, "{result:?}");
    assert_eq!(result.models, ["g"]);
    let result = probe(Provider::Anthropic, "200 OK", r#"{"data":[{"id":"c"}]}"#).await;
    assert_eq!((result.ok, result.models), (true, vec!["c".to_owned()]));

    let body = r#"{"error":{"message":"Incorrect API key: sk-secret"}}"#;
    let result = probe(Provider::Openai, "401 Unauthorized", body).await;
    assert!(!result.ok && result.message.contains("401"), "{result:?}");
    assert!(!result.message.contains("sk-secret"));
    assert!(!probe(Provider::Openai, "200 OK", "<html>").await.ok);
}

#[cfg(unix)]
#[tokio::test]
async fn cli_models_are_listed_live_or_from_the_catalog() {
    let list = async |provider, path: &std::path::Path| {
        let cli_path = Some(path.to_string_lossy().into_owned());
        let saved = ProviderSettings { cli_path, ..Default::default() };
        available_models(&AiConfig::default(), provider, &saved).await
    };
    let quick = script(
        "models",
        r#"[ "$1" = models ] && printf 'Fetching...\nnew-model\tNew\ngemini-4-neon\tNeon\n'"#,
    );
    let found = list(Provider::AgyCli, &quick).await;
    std::fs::remove_file(quick).unwrap();
    assert_eq!(found.source, ModelSource::Live);
    assert_eq!(found.models[..3], ["new-model", "gemini-4-neon", "gemini-4-carbon"]);
    assert_eq!(found.models.iter().filter(|m| *m == "gemini-4-neon").count(), 1);

    let broken = script("models-broken", "echo some-error; exit 1");
    let found = list(Provider::AgyCli, &broken).await;
    std::fs::remove_file(broken).unwrap();
    assert_eq!((found.source, found.models[0].as_str()), (ModelSource::Catalog, "gemini-4-neon"));

    // A slow one is not waited for, but its answer is there later.
    let slow = script("models-slow", "sleep 4; echo a/slow-model");
    let started = std::time::Instant::now();
    assert_eq!(list(Provider::OpencodeCli, &slow).await.source, ModelSource::Catalog);
    assert!(started.elapsed() < std::time::Duration::from_millis(3800));
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let found = list(Provider::OpencodeCli, &slow).await;
    std::fs::remove_file(slow).unwrap();
    assert_eq!((found.source, found.models), (ModelSource::Live, vec!["a/slow-model".to_owned()]));
}

#[tokio::test]
async fn http_models_fall_back_to_the_catalog() {
    let list = async |status, body| {
        let saved = ProviderSettings {
            api_key: Some("k".into()),
            base_url: Some(serve_once(status, body).await),
            ..Default::default()
        };
        list_models(&AiConfig::default(), Provider::Anthropic, &saved).await
    };
    assert_eq!(list("200 OK", r#"{"data":[{"id":"c"}]}"#).await, ["c"]);
    assert_eq!(list("500 Oops", "").await[0], "claude-opus-5-5");
}
