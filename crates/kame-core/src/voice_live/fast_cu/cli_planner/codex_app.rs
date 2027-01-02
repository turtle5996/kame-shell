use super::{command, Config, Image, Transport, PROMPT};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{io::Write, path::Path};
use tempfile::{TempDir, TempPath};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

struct Codex {
    child: Child,
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
    cwd: TempDir,
    config: Config,
    next_id: u64,
    writing: bool,
    thread: String,
    used: bool,
    blocked: bool,
    active: Option<Turn>,
}

// A dropped turn future may still be waiting for its authoritative turn/start reply.
enum Turn {
    Starting(u64),
    Running(String),
}

pub(super) async fn spawn(program: &Path, config: &Config) -> Result<Box<dyn Transport>> {
    let cwd = tempfile::tempdir()?;
    let mut child = command(program)
        .current_dir(cwd.path())
        .args([
            "app-server",
            "--listen",
            "stdio://",
            "--disable",
            "plugins",
            "--disable",
            "apps",
            "--disable",
            "hooks",
            "-c",
            "mcp_servers={}",
            "-c",
            "skills.bundled.enabled=false",
            "-c",
            "skills.include_instructions=false",
            "-c",
            "notify=[]",
        ])
        .spawn()
        .context("starting Codex app-server")?;
    let mut client = Codex {
        stdin: child.stdin.take().context("missing Codex stdin")?,
        stdout: BufReader::new(child.stdout.take().context("missing Codex stdout")?).lines(),
        child,
        cwd,
        config: config.clone(),
        next_id: 1,
        writing: false,
        thread: String::new(),
        used: false,
        blocked: false,
        active: None,
    };
    let info = json!({
        "clientInfo": {"name": "kame-shell", "version": env!("CARGO_PKG_VERSION")},
        "capabilities": {"experimentalApi": true}
    });
    client.request("initialize", info).await?;
    client.send(json!({"method": "initialized", "params": {}})).await?;
    let model = client.standby().await?;
    if config.effort == "max" {
        let model = model.as_deref().or(config.model.as_deref());
        client.config.effort = client.max_effort(model).await?.to_owned();
    }
    Ok(Box::new(client))
}

fn tool_event(message: &Value) -> bool {
    let Some(method) = message["method"].as_str() else { return false };
    // This client has no server-side requests to service, including approvals.
    if message.get("id").is_some() {
        return true;
    }
    let method = method.to_ascii_lowercase();
    if method.contains("mcp")
        || method.contains("tool")
        || method.contains("approval")
        || method.starts_with("command/")
        || method.starts_with("hook/")
    {
        return true;
    }
    match method.as_str() {
        "item/started" | "item/completed" | "rawresponseitem/completed" => !matches!(
            message["params"]["item"]["type"].as_str(),
            Some(
                "userMessage"
                    | "agentMessage"
                    | "message"
                    | "reasoning"
                    | "plan"
                    | "contextCompaction"
            )
        ),
        _ => {
            method.starts_with("item/")
                && !method.starts_with("item/agentmessage/")
                && !method.starts_with("item/reasoning/")
                && !method.starts_with("item/plan/")
        }
    }
}

impl Codex {
    async fn send(&mut self, mut message: Value) -> Result<()> {
        message["jsonrpc"] = json!("2.0");
        let mut line = serde_json::to_vec(&message)?;
        line.push(b'\n');
        // write_all can be cancelled partway through a frame. Discard that process.
        ensure!(!self.blocked, "Codex tools disabled");
        ensure!(!self.writing, "incomplete Codex request");
        self.writing = true;
        self.stdin.write_all(&line).await?;
        self.stdin.flush().await?;
        self.writing = false;
        Ok(())
    }

    async fn receive(&mut self) -> Result<Value> {
        let line = self.stdout.next_line().await?.ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "Codex app-server EOF")
        })?;
        let message: Value = serde_json::from_str(&line).context("invalid Codex response")?;
        if tool_event(&message) {
            // A tool may already be running, even before turn/start has replied.
            self.blocked = true;
            let _ = self.child.start_kill();
            bail!("Codex tool/MCP event blocked: {}", message["method"]);
        }
        Ok(message)
    }

    async fn begin(&mut self, method: &str, params: Value) -> Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"id": id, "method": method, "params": params})).await?;
        Ok(id)
    }

    async fn response(&mut self, id: u64) -> Result<Value> {
        loop {
            let mut message = self.receive().await?;
            if message["id"] != id {
                continue;
            }
            if !message["error"].is_null() {
                bail!("Codex app-server: {}", message["error"]["message"]);
            }
            return Ok(message.get_mut("result").context("missing Codex result")?.take());
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.begin(method, params).await?;
        self.response(id).await.with_context(|| format!("Codex {method}"))
    }

    async fn standby(&mut self) -> Result<Option<String>> {
        let mut params = json!({
            "cwd": self.cwd.path(),
            "ephemeral": true, "approvalPolicy": "never", "sandbox": "read-only",
            "baseInstructions": PROMPT, "developerInstructions": "Never use tools.",
            "personality": "none", "environments": [],
            "isolatedDynamicTools": true, "dynamicTools": [],
            "config": {
                "features.shell_tool": false, "features.unified_exec": false,
                "features.multi_agent": false, "features.multi_agent_v2": false,
                "features.js_repl": false, "features.apply_patch_freeform": false,
                "web_search": "disabled", "notify": []
            }
        });
        if let Some(model) = &self.config.model {
            params["model"] = json!(model);
        }
        let result = self.request("thread/start", params).await?;
        // An empty TOML table alone can merge with configured MCP servers.
        if result["isolatedDynamicTools"] != true {
            let settings = self.request("config/read", json!({})).await?;
            let servers = &settings["config"]["mcp_servers"];
            ensure!(
                result["isolatedDynamicTools"].is_null()
                    && (servers.is_null() || servers.as_object().is_some_and(|s| s.is_empty())),
                "Codex did not isolate configured MCP servers"
            );
        }
        self.thread = result["thread"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("missing Codex thread ID")?
            .to_owned();
        self.used = false;
        Ok(result["model"].as_str().map(str::to_owned))
    }

    async fn max_effort(&mut self, model: Option<&str>) -> Result<&'static str> {
        let list =
            self.request("model/list", json!({"includeHidden": true, "limit": 1000})).await?;
        let selected = list["data"].as_array().and_then(|models| {
            models.iter().find(|m| match model {
                Some(name) => m["model"] == name || m["id"] == name,
                None => m["isDefault"] == true,
            })
        });
        let options = selected.and_then(|m| m["supportedReasoningEfforts"].as_array());
        Ok(["max", "xhigh", "high", "medium", "low", "minimal", "none"]
            .into_iter()
            .find(|level| {
                options.is_some_and(|opts| opts.iter().any(|o| o["reasoningEffort"] == *level))
            })
            .unwrap_or("xhigh"))
    }

    async fn bind_turn(&mut self, id: u64) -> Result<String> {
        let result = self.response(id).await.context("Codex turn/start")?;
        Ok(result["turn"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("missing Codex turn ID")?
            .to_owned())
    }

    async fn answer(&mut self, turn: &str) -> Result<String> {
        let mut deltas = String::new();
        let mut final_text = None;
        loop {
            let message = self.receive().await?;
            let params = &message["params"];
            if params["threadId"] != self.thread {
                continue;
            }
            match message["method"].as_str() {
                Some("item/agentMessage/delta") if params["turnId"] == turn => {
                    if let Some(delta) = params["delta"].as_str() {
                        deltas.push_str(delta);
                    }
                }
                Some("item/completed")
                    if params["turnId"] == turn && params["item"]["type"] == "agentMessage" =>
                {
                    if let Some(text) = params["item"]["text"].as_str() {
                        final_text = Some(text.to_owned());
                    }
                }
                Some("turn/completed") if params["turn"]["id"] == turn => {
                    let done = &params["turn"];
                    ensure!(
                        done["status"] == "completed" && done["error"].is_null(),
                        "Codex turn {}: {}",
                        done["status"],
                        done["error"]["message"]
                    );
                    let text = final_text.unwrap_or(deltas);
                    ensure!(!text.trim().is_empty(), "empty Codex response");
                    return Ok(text);
                }
                _ => {}
            }
        }
    }
}

fn screenshot(dir: &Path, image: Image<'_>) -> Result<TempPath> {
    let suffix = match image.mime {
        "image/png" => ".png",
        "image/jpeg" => ".jpg",
        "image/webp" => ".webp",
        _ => bail!("unsupported Codex screenshot format"),
    };
    let mut file = tempfile::Builder::new().suffix(suffix).tempfile_in(dir)?;
    file.write_all(&STANDARD.decode(image.data)?)?;
    Ok(file.into_temp_path())
}

#[async_trait::async_trait]
impl Transport for Codex {
    async fn turn(&mut self, text: &str, image: Option<Image<'_>>) -> Result<String> {
        ensure!(self.active.is_none(), "Codex turn already active");
        if self.used {
            self.reset().await?;
        }
        // Keep the guard in the future so completion, errors and cancellation all unlink it.
        let path = image.map(|img| screenshot(self.cwd.path(), img)).transpose()?;
        let mut input = Vec::new();
        if let Some(path) = &path {
            input.push(
                json!({"type": "localImage", "path": path.to_str().context("invalid image path")?}),
            );
        }
        input.push(json!({"type": "text", "text": text}));
        let mut params = json!({
            "threadId": self.thread, "input": input, "effort": self.config.effort, "summary": "none"
        });
        if let Some(model) = &self.config.model {
            params["model"] = json!(model);
        }
        self.used = true;
        let id = self.begin("turn/start", params).await?;
        self.active = Some(Turn::Starting(id));
        let turn = self.bind_turn(id).await?;
        self.active = Some(Turn::Running(turn.clone()));
        let answer = self.answer(&turn).await;
        self.active = None;
        answer
    }

    async fn cancel(&mut self) -> Result<()> {
        ensure!(!self.blocked, "Codex tools disabled");
        ensure!(!self.thread.is_empty(), "incomplete Codex thread setup");
        ensure!(!self.writing, "incomplete Codex request");
        let turn = match self.active.take() {
            Some(Turn::Starting(id)) => self.bind_turn(id).await?,
            Some(Turn::Running(turn)) => turn,
            None => return Ok(()),
        };
        self.request("turn/interrupt", json!({"threadId": self.thread, "turnId": turn})).await?;
        Ok(())
    }

    async fn reset(&mut self) -> Result<()> {
        self.cancel().await?;
        let thread = std::mem::take(&mut self.thread);
        self.request("thread/unsubscribe", json!({"threadId": thread})).await?;
        self.standby().await.map(|_| ())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, time::Duration};
    use tokio::time::{sleep, timeout};

    async fn mock(dir: &Path, script: &str) -> Result<Box<dyn Transport>> {
        mock_effort(dir, script, "medium").await
    }

    async fn mock_effort(dir: &Path, script: &str, effort: &str) -> Result<Box<dyn Transport>> {
        let program = dir.join("mock-codex");
        let handshake = r#"#!/bin/sh
set -eu
printf '%s\n' "$@" > "$0.args"
recv() { IFS= read -r line; printf '%s\n' "$line" >> "$0.log"; }
recv
echo '{"id":1,"result":{}}'
recv
recv
echo '{"id":2,"result":{"isolatedDynamicTools":true,"thread":{"id":"a"}}}'
"#;
        fs::write(&program, format!("{handshake}{script}"))?;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
        let config = Config {
            program: program.clone(),
            provider: kame_protocol::Provider::CodexCli,
            model: Some("mock-model".into()),
            effort: effort.into(),
        };
        spawn(&program, &config).await
    }

    fn requests(dir: &Path) -> Vec<Value> {
        fs::read_to_string(dir.join("mock-codex.log"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn handshake_warms_and_replaces_an_isolated_thread() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
recv
echo '{"id":3,"result":{"turn":{"id":"first"}}}'
echo '{"method":"item/agentMessage/delta","params":{"threadId":"a","turnId":"first","delta":"partial"}}'
echo '{"method":"item/completed","params":{"threadId":"a","turnId":"first","item":{"type":"agentMessage","text":"final"}}}'
echo '{"method":"turn/completed","params":{"threadId":"a","turn":{"id":"first","status":"completed"}}}'
recv
echo '{"id":4,"result":{}}'
recv
echo '{"id":5,"result":{"isolatedDynamicTools":true,"thread":{"id":"b"}}}'
recv
echo '{"id":6,"result":{"turn":{"id":"second"}}}'
echo '{"method":"item/agentMessage/delta","params":{"threadId":"b","turnId":"second","delta":"fresh"}}'
echo '{"method":"turn/completed","params":{"threadId":"b","turn":{"id":"second","status":"completed"}}}'
"#;
        let mut client = mock(dir.path(), script).await?;
        let args = fs::read_to_string(dir.path().join("mock-codex.args"))?.replace('\n', " ");
        assert!(args.starts_with("app-server --listen stdio:// "));
        for flag in [
            "--disable plugins",
            "--disable apps",
            "--disable hooks",
            "-c mcp_servers={}",
            "-c skills.bundled.enabled=false",
            "-c skills.include_instructions=false",
            "-c notify=[]",
        ] {
            assert!(args.contains(flag), "{flag}");
        }
        let log = requests(dir.path());
        assert_eq!(log[0]["method"], "initialize");
        assert_eq!(log[1]["method"], "initialized");
        assert!(log[1].get("id").is_none());
        assert_eq!(log[2]["method"], "thread/start");
        let thread = &log[2]["params"];
        assert_eq!(thread["baseInstructions"], PROMPT);
        assert_eq!(thread["model"], "mock-model");
        assert_eq!(thread["approvalPolicy"], "never");
        assert_eq!(thread["sandbox"], "read-only");
        assert_eq!(thread["ephemeral"], true);
        assert_eq!(log[0]["params"]["capabilities"]["experimentalApi"], true);
        assert_eq!(thread["isolatedDynamicTools"], true);
        assert_eq!(thread["dynamicTools"], json!([]));
        assert_eq!(thread["environments"], json!([]));
        assert!(thread["developerInstructions"].is_string());
        assert_eq!(thread["config"]["web_search"], "disabled");
        for feature in [
            "shell_tool",
            "unified_exec",
            "multi_agent",
            "multi_agent_v2",
            "js_repl",
            "apply_patch_freeform",
        ] {
            assert_eq!(thread["config"][format!("features.{feature}")], false);
        }
        let image = Image { mime: "image/png", data: "YWJj" };
        assert_eq!(client.turn("look", Some(image)).await?, "final");
        let log = requests(dir.path());
        let start = &log[3]["params"];
        assert_eq!(start["threadId"], "a");
        assert_eq!(start["model"], "mock-model");
        assert_eq!(start["effort"], "medium");
        assert_eq!(start["input"][1]["text"], "look");
        assert!(!Path::new(start["input"][0]["path"].as_str().unwrap()).exists());
        client.reset().await?;
        assert_eq!(requests(dir.path())[5]["params"], *thread);
        assert_eq!(client.turn("next", None).await?, "fresh");
        assert_eq!(requests(dir.path())[6]["params"]["threadId"], "b");
        Ok(())
    }

    #[tokio::test]
    async fn refuses_configured_servers_when_isolation_is_unavailable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
recv
echo '{"id":3,"result":{}}'
recv
echo '{"id":4,"result":{"thread":{"id":"legacy"}}}'
recv
echo '{"id":5,"result":{"config":{"mcp_servers":{"example":{"enabled":true}}}}}'
"#;
        let mut client = mock(dir.path(), script).await?;
        let err = client.reset().await.unwrap_err();
        assert!(err.to_string().contains("MCP"));
        assert_eq!(requests(dir.path())[5]["method"], "config/read");
        Ok(())
    }

    #[tokio::test]
    async fn twelve_turns_share_one_process_but_never_a_thread() -> Result<()> {
        for supported in ["max", "xhigh", "high"] {
            let dir = tempfile::tempdir()?;
            let mut script = String::new();
            let mut reply = |id: usize, result: Value| {
                script.push_str(&format!("recv\necho '{}'\n", json!({"id":id, "result":result})));
                if result.get("turn").is_some() {
                    let thread = &result["turn"]["id"];
                    script.push_str(&format!("echo '{}'\necho '{}'\n",
                        json!({"method":"item/agentMessage/delta","params":{"threadId":thread,"turnId":thread,"delta":"ok"}}),
                        json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":thread,"status":"completed"}}})));
                }
            };
            reply(
                3,
                json!({"data":[
                    {"model":"other","supportedReasoningEfforts":[{"reasoningEffort":"max"}]},
                    {"model":"mock-model","supportedReasoningEfforts":[
                        {"reasoningEffort":"low"},{"reasoningEffort":supported}]}
                ]}),
            );
            for i in 0..12 {
                let id = 4 + 3 * i;
                let thread = if i == 0 { "a".to_owned() } else { i.to_string() };
                if i > 0 {
                    reply(id - 2, json!({}));
                    reply(id - 1, json!({"isolatedDynamicTools":true,"thread":{"id":thread}}));
                }
                reply(id, json!({"turn":{"id":thread}}));
            }
            let mut client = mock_effort(dir.path(), &script, "max").await?;
            for i in 0..12 {
                assert_eq!(client.turn(&i.to_string(), None).await?, "ok");
            }
            let log = requests(dir.path());
            assert_eq!(log[3]["method"], "model/list");
            assert_eq!(log.len(), 38);
            for i in 0..12 {
                let idx = 4 + 3 * i;
                if i > 0 {
                    assert_eq!(log[idx - 2]["method"], "thread/unsubscribe");
                    assert_eq!(
                        log[idx - 2]["params"]["threadId"],
                        log[idx - 3]["params"]["threadId"]
                    );
                    assert_eq!(log[idx - 1]["method"], "thread/start");
                    assert_eq!(log[idx - 1]["params"], log[2]["params"]);
                }
                assert_eq!(log[idx]["method"], "turn/start");
                let params = &log[idx]["params"];
                assert_eq!(params["threadId"], if i == 0 { "a".to_owned() } else { i.to_string() });
                assert_eq!(params["effort"], supported);
                assert_eq!(params["input"], json!([{"type":"text","text":i.to_string()}]));
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn tool_requests_and_notifications_abort_without_waiting_for_completion() -> Result<()> {
        for event in [
            json!({"id":3,"method":"item/commandExecution/requestApproval"}),
            json!({"id":3,"method":"item/tool/call"}),
            json!({"method":"mcpServer/startupStatus/updated"}),
            json!({"method":"item/mcpToolCall/progress"}),
            json!({"method":"item/started","params":{"item":{"type":"mcpToolCall"}}}),
            json!({"method":"item/completed","params":{"item":{"type":"webSearch"}}}),
            json!({"method":"item/started","params":{"item":{"type":"commandExecution"}}}),
            json!({"method":"rawResponseItem/completed","params":{"item":{"type":"function_call"}}}),
        ] {
            let dir = tempfile::tempdir()?;
            let mut script = String::from("recv\n");
            if event.get("id").is_none() {
                script.push_str("echo '{\"id\":3,\"result\":{\"turn\":{\"id\":\"t\"}}}'\n");
            }
            script.push_str(&format!("echo '{event}'\nrecv\n"));
            let mut client = mock(dir.path(), &script).await?;
            let err =
                timeout(Duration::from_secs(2), client.turn("look", None)).await?.unwrap_err();
            assert!(format!("{err:#}").contains("tool/MCP"), "{event}");
            assert!(client.reset().await.is_err());
            assert_eq!(requests(dir.path()).len(), 4);
        }
        Ok(())
    }

    async fn drop_turn(client: &mut dyn Transport, dir: &Path) -> Result<()> {
        let image = Image { mime: "image/jpeg", data: "YWJj" };
        let wait_for_start = async {
            while !dir.join("mock-codex.waiting").exists() {
                sleep(Duration::from_millis(5)).await;
            }
            let log = requests(dir);
            let path = Path::new(log[3]["params"]["input"][0]["path"].as_str().unwrap());
            assert_eq!(fs::read(path).unwrap(), b"abc");
            path.to_owned()
        };
        let path = tokio::select! {
            result = client.turn("look", Some(image)) => panic!("unexpected result: {result:?}"),
            path = wait_for_start => path,
        };
        assert!(!path.exists());
        fs::write(dir.join("mock-codex.ready"), "")?;
        client.cancel().await?;
        let log = requests(dir);
        assert_eq!(log[4]["method"], "turn/interrupt");
        assert_eq!(log[4]["params"], json!({"threadId":"a","turnId":"old"}));
        Ok(())
    }

    #[tokio::test]
    async fn interrupt_while_waiting_for_the_turn_id() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
recv
echo '{"method":"turn/started","params":{"threadId":"a","turn":{"id":"stale"}}}'
: > "$0.waiting"
while [ ! -f "$0.ready" ]; do sleep 0.01; done
echo '{"id":3,"result":{"turn":{"id":"old"}}}'
recv
echo '{"id":4,"result":{}}'
"#;
        let mut client = mock(dir.path(), script).await?;
        timeout(Duration::from_secs(5), drop_turn(client.as_mut(), dir.path())).await?
    }

    #[tokio::test]
    async fn interrupt_running_turn_and_ignore_unbound_or_late_messages() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
recv
echo '{"id":3,"result":{"turn":{"id":"old"}}}'
: > "$0.waiting"
recv
echo '{"id":4,"result":{}}'
recv
echo '{"id":5,"result":{}}'
recv
echo '{"id":6,"result":{"isolatedDynamicTools":true,"thread":{"id":"b"}}}'
recv
echo '{"method":"item/agentMessage/delta","params":{"threadId":"b","turnId":"new","delta":"early"}}'
echo '{"id":7,"result":{"turn":{"id":"new"}}}'
echo '{"method":"item/completed","params":{"threadId":"b","turnId":"old","item":{"type":"agentMessage","text":"late"}}}'
echo '{"method":"turn/completed","params":{"threadId":"b","turn":{"id":"old","status":"interrupted"}}}'
echo '{"method":"item/agentMessage/delta","params":{"threadId":"b","delta":"unbound"}}'
echo '{"method":"turn/completed","params":{"threadId":"b","turn":{"status":"completed"}}}'
echo '{"method":"item/agentMessage/delta","params":{"threadId":"a","turnId":"new","delta":"other"}}'
echo '{"method":"item/agentMessage/delta","params":{"threadId":"b","turnId":"new","delta":"ok"}}'
echo '{"method":"turn/completed","params":{"threadId":"b","turn":{"id":"new","status":"completed"}}}'
"#;
        let mut client = mock(dir.path(), script).await?;
        timeout(Duration::from_secs(5), drop_turn(client.as_mut(), dir.path())).await??;
        assert_eq!(client.turn("retry", None).await?, "ok");
        assert_eq!(requests(dir.path())[7]["params"]["threadId"], "b");
        assert!(client.turn("closed", None).await.is_err());
        Ok(())
    }
}
