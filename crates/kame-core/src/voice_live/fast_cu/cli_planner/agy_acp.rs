use super::{command, Config, Image, Transport, PROMPT};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{collections::VecDeque, path::Path};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

const AGENT: &str = r#"---
name: kame-cu
description: Kame desktop planner
mainAgent: true
subagent: false
inheritCustomizations: false
inheritMcp: false
tools: []
---

# Instructions
"#;

struct Agy {
    _child: Child,
    workspace: tempfile::TempDir,
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
    outgoing: VecDeque<u8>,
    next_id: u64,
    in_flight: Option<u64>,
    session: Option<String>,
    used: bool,
    can_close: bool,
    config: Config,
    images: bool,
}

pub(super) async fn spawn(program: &Path, config: &Config) -> Result<Box<dyn Transport>> {
    // Keep the normal OAuth store, but isolate the agent and every session's cwd.
    let workspace = tempfile::Builder::new().prefix("kame-cu-").tempdir()?;
    let agents = workspace.path().join(".agents/agents");
    std::fs::create_dir_all(&agents)?;
    std::fs::write(agents.join("kame-cu.md"), format!("{AGENT}{PROMPT}\n"))?;

    let mut child = command(program)
        .args(["acp", "--agent", "kame-cu"])
        .current_dir(workspace.path())
        .spawn()
        .context("starting agy acp")?;
    let mut agy = Agy {
        stdin: child.stdin.take().context("missing agy stdin")?,
        stdout: BufReader::new(child.stdout.take().context("missing agy stdout")?).lines(),
        _child: child,
        workspace,
        outgoing: VecDeque::new(),
        next_id: 1,
        in_flight: None,
        session: None,
        used: false,
        can_close: false,
        config: config.clone(),
        images: true,
    };
    let (init, _) = agy.request("initialize", json!({
        "protocolVersion": 1,
        "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
        "clientInfo": {"name": "kame-shell", "version": env!("CARGO_PKG_VERSION")}
    })).await?;
    agy.can_close =
        init.pointer("/agentCapabilities/sessionCapabilities/close").is_some_and(Value::is_object);
    agy.images =
        init.pointer("/agentCapabilities/promptCapabilities/image") != Some(&Value::Bool(false));
    agy.request("authenticate", json!({"methodId": "oauth-personal"}))
        .await
        .context("agy authentication failed, run `agy login`")?;
    agy.reset().await?;
    Ok(Box::new(agy))
}

const LEVELS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

fn split_model(model: &str) -> (&str, Option<&str>) {
    model
        .rsplit_once('-')
        .filter(|(_, level)| LEVELS.contains(level))
        .map_or((model, None), |(base, level)| (base, Some(level)))
}

// Prefer the lower level on a tie. Model and thought selectors can have different ranges.
fn closest<'a>(want: &str, values: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let rank = |level: &str| LEVELS.iter().position(|&v| v == level);
    let target = rank(want)?;
    values
        .filter_map(|v| Some((rank(v)?, v)))
        .min_by_key(|&(i, _)| (i.abs_diff(target), i))
        .map(|(_, v)| v)
}

fn choices(option: &Value) -> impl Iterator<Item = &str> {
    option["options"].as_array().into_iter().flatten().filter_map(|v| v["value"].as_str())
}

impl Agy {
    async fn send(&mut self, message: Value) -> Result<()> {
        // A dropped turn may have written only part of a large image. Keep the
        // unwritten bytes ahead of session/cancel so each line stays intact.
        serde_json::to_writer(&mut self.outgoing, &message)?;
        self.outgoing.push_back(b'\n');
        self.stdin.write_all_buf(&mut self.outgoing).await?;
        self.stdin.flush().await?;
        Ok(())
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<(Value, String)> {
        self.rpc(method, params, false).await
    }

    async fn rpc(
        &mut self,
        method: &str,
        params: Value,
        optional: bool,
    ) -> Result<(Value, String)> {
        let id = self.next_id;
        self.next_id += 1;
        if method == "session/prompt" {
            self.in_flight = Some(id);
        }
        let mut message = json!({"jsonrpc": "2.0", "id": id, "method": method});
        message["params"] = params;
        self.send(message).await?;

        let mut text = String::new();
        let mut message_id = None;
        loop {
            let line = self.stdout.next_line().await?.ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "agy ACP EOF")
            })?;
            if !line.trim_start().starts_with('{') {
                continue;
            }
            let mut msg: Value = serde_json::from_str(&line).context("invalid agy ACP message")?;
            // Server requests have their own ID space and can collide with our prompt ID.
            if let Some(name) = msg["method"].as_str() {
                if let Some(server_id) = msg.get("id") {
                    let reply = if name == "session/request_permission" {
                        json!({"jsonrpc":"2.0", "id":server_id, "result":{"outcome":{"outcome":"cancelled"}}})
                    } else {
                        json!({"jsonrpc":"2.0", "id":server_id, "error":{"code":-32601, "message":"Method not found"}})
                    };
                    self.send(reply).await?;
                }
                let params = &msg["params"];
                if self.in_flight != Some(id)
                    || params["sessionId"]
                        .as_str()
                        .is_some_and(|sid| Some(sid) != self.session.as_deref())
                {
                    continue;
                }
                let update = &params["update"];
                let kind = update["sessionUpdate"].as_str();
                if name == "session/request_permission"
                    || name.starts_with("terminal/")
                    || name.starts_with("fs/")
                    || (name == "session/update"
                        && matches!(kind, Some("tool_call" | "tool_call_update")))
                {
                    // Never wait for a tool to complete, even if the server asks no permission.
                    self.cancel().await.context("cancelling agy tool call")?;
                    bail!("agy planner attempted to use a tool");
                }
                if name == "session/update"
                    && kind == Some("agent_message_chunk")
                    && params["sessionId"].as_str() == self.session.as_deref()
                {
                    if let Some(mid) = update["messageId"].as_str() {
                        if message_id.as_deref() != Some(mid) {
                            text.clear();
                            message_id = Some(mid.to_owned());
                        }
                    }
                    if let Some(chunk) = update["content"]["text"].as_str() {
                        text.push_str(chunk);
                    }
                }
                continue;
            }
            if msg["id"].as_u64() != Some(id) {
                continue;
            }
            self.in_flight = None;
            if let Some(error) = msg.get("error") {
                let reason = error["message"].as_str().unwrap_or("ACP error");
                if optional {
                    tracing::debug!(method, reason, "agy declined optional session setting");
                    return Ok((Value::Null, text));
                }
                bail!("agy {method}: {reason}");
            }
            let result = msg.get_mut("result").context("agy ACP response missing result")?;
            return Ok((result.take(), text));
        }
    }

    async fn configure(&mut self, sid: &str, session: &Value) -> Result<()> {
        let options = session["configOptions"].as_array().map(Vec::as_slice).unwrap_or_default();
        let model_option = options.iter().find(|o| o["category"] == "model" || o["id"] == "model");
        let current = session["models"]["currentModelId"]
            .as_str()
            .or_else(|| model_option?.get("currentValue")?.as_str());
        let config = self.config.clone();
        let selected = config.model.as_deref().filter(|m| !m.is_empty() && *m != "default");
        let model = selected.or(current).unwrap_or_default();
        let (base, suffix) = split_model(model);
        let effort = selected.and(suffix).unwrap_or(&config.effort);
        let orchestrator = base.contains("orchestrator");
        let models: Vec<_> = session["models"]["availableModels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["modelId"].as_str())
            .collect();
        let selectors: Vec<_> = model_option.into_iter().flat_map(choices).collect();
        let levels = models.iter().chain(&selectors).filter_map(|&id| {
            let (family, level) = split_model(id);
            level.filter(|_| family == base)
        });
        let variant = closest(effort, levels).filter(|_| !orchestrator);
        let target = variant.map_or_else(|| base.to_owned(), |v| format!("{base}-{v}"));
        let same_family = current.is_some_and(|id| split_model(id).0 == base);
        // Real agy advertises suffixed IDs in models, but bare families in configOptions.
        // Never synthesize an unsupported suffix or strip the current one speculatively.
        let offered = models.contains(&target.as_str());
        let selector = model_option.filter(|_| selectors.contains(&target.as_str()));
        if current != Some(target.as_str()) && (variant.is_some() || !same_family) {
            if let Some(option) = selector.filter(|_| !offered) {
                self.set_option(sid, option, &target, same_family).await?;
            } else if offered || (selected.is_some() && models.is_empty() && selectors.is_empty()) {
                self.rpc(
                    "session/set_model",
                    json!({"sessionId": sid, "modelId": target}),
                    same_family,
                )
                .await?;
            } else if selected.is_some() {
                bail!("agy model unavailable: {base}");
            }
        }
        if let Some(tools) = options.iter().find(|o| o["id"] == "tools") {
            if let Some(off) = choices(tools).find(|v| matches!(*v, "none" | "disabled" | "off")) {
                if tools["currentValue"] != off {
                    self.set_option(sid, tools, off, false).await?;
                }
            }
        }
        if let Some(option) = options
            .iter()
            .find(|o| {
                let id = o["id"].as_str().unwrap_or_default();
                o["category"] == "thought_level"
                    || o["category"] == "reasoning_effort"
                    || id.contains("thought")
                    || id.contains("effort")
            })
            .filter(|_| !orchestrator)
        {
            // A family change can invalidate the previous model's thought selector.
            let level = if option["options"].is_array() {
                closest(variant.unwrap_or(effort), choices(option))
                    .filter(|v| variant.is_none() || variant == Some(*v))
            } else {
                Some(variant.unwrap_or(effort))
            };
            if let Some(level) =
                level.filter(|&v| option["currentValue"] != v && option["id"].is_string())
            {
                self.set_option(sid, option, level, true).await?;
            }
        }
        Ok(())
    }

    async fn set_option(
        &mut self,
        sid: &str,
        option: &Value,
        value: &str,
        optional: bool,
    ) -> Result<()> {
        let id = option["id"].as_str().context("missing agy config option id")?;
        self.rpc(
            "session/set_config_option",
            json!({"sessionId": sid, "configId": id, "value": value}),
            optional,
        )
        .await?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl Transport for Agy {
    async fn turn(&mut self, text: &str, image: Option<Image<'_>>) -> Result<String> {
        ensure!(image.is_none() || self.images, "agy does not support image prompts");
        if self.used || self.session.is_none() {
            self.reset().await?;
        }
        let mut prompt = vec![json!({"type": "text", "text": text})];
        if let Some(image) = image {
            prompt.push(json!({"type": "image", "mimeType": image.mime, "data": image.data}));
        }
        let mut params = json!({"sessionId": self.session});
        params["prompt"] = Value::Array(prompt);
        // A session is single-use even when the prompt future is dropped.
        self.used = true;
        let (result, mut answer) = self.request("session/prompt", params).await?;
        ensure!(result["stopReason"] != "cancelled", "agy prompt cancelled");
        if answer.trim().is_empty() {
            answer = result["text"].as_str().unwrap_or_default().to_owned();
        }
        ensure!(!answer.trim().is_empty(), "empty agy answer");
        Ok(answer)
    }

    async fn cancel(&mut self) -> Result<()> {
        if self.in_flight.take().is_some() {
            let sid = self.session.as_deref().context("missing active agy session")?;
            self.send(
                json!({"jsonrpc":"2.0", "method":"session/cancel", "params":{"sessionId":sid}}),
            )
            .await?;
        }
        Ok(())
    }

    async fn reset(&mut self) -> Result<()> {
        self.cancel().await?;
        if let Some(sid) = self.session.take().filter(|_| self.can_close) {
            self.rpc("session/close", json!({"sessionId":sid}), true).await?;
        }
        let (session, _) = self
            .request(
                "session/new",
                json!({
                    "cwd": self.workspace.path(), "mcpServers": []
                }),
            )
            .await?;
        let sid = session["sessionId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("agy session/new missing sessionId")?;
        self.configure(sid, &session).await?;
        self.session = Some(sid.to_owned());
        self.used = false;
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

    const MOCK: &str = r#"#!/usr/bin/env python3
import json, pathlib, signal, sys, time
signal.alarm(10)
root = pathlib.Path(sys.argv[0]).parent
assert sys.argv[1:] == ['acp', '--agent', 'kame-cu']
cwd = pathlib.Path.cwd()
agent = (cwd / '.agents/agents/kame-cu.md').read_text()
for line in ['name: kame-cu', 'mainAgent: true', 'subagent: false',
             'inheritCustomizations: false', 'inheritMcp: false', 'tools: []']:
    assert line in agent.splitlines()
(root / 'workspace').write_text(str(cwd))

def send(**msg):
    print(json.dumps(dict(jsonrpc='2.0', **msg)), flush=True)

def expect(method):
    msg = json.loads(input())
    assert msg['jsonrpc'] == '2.0' and msg['method'] == method
    return msg.get('id'), msg['params']

def reply(i, **result):
    send(id=i, result=result)

def new(sid, **options):
    i, p = expect('session/new')
    assert pathlib.Path(p['cwd']).samefile(cwd) and p['mcpServers'] == []
    reply(i, sessionId=sid, **options)

def prompt(sid):
    i, p = expect('session/prompt')
    assert p['sessionId'] == sid
    return i, p['prompt']

def chunk(sid, text, kind='agent_message_chunk', **fields):
    send(method='session/update', params=dict(sessionId=sid,
         update=dict(sessionUpdate=kind, content=dict(type='text', text=text), **fields)))

i, p = expect('initialize')
assert p['protocolVersion'] == 1 and not any(p['clientCapabilities']['fs'].values())
caps = dict(promptCapabilities=dict(image=True))
if (root / 'close').exists():
    caps['sessionCapabilities'] = dict(close={})
reply(i, protocolVersion=1, agentCapabilities=caps)
i, p = expect('authenticate')
assert p['methodId'] == 'oauth-personal'
reply(i)
"#;

    async fn mock(dir: &Path, script: &str, model: Option<&str>) -> Result<Box<dyn Transport>> {
        mock_effort(dir, script, model, "low").await
    }

    async fn mock_effort(
        dir: &Path,
        script: &str,
        model: Option<&str>,
        effort: &str,
    ) -> Result<Box<dyn Transport>> {
        let program = dir.join("mock-agy");
        fs::write(&program, format!("{MOCK}{script}"))?;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
        let config = Config {
            provider: kame_protocol::Provider::AgyCli,
            program: program.clone(),
            model: model.map(str::to_owned),
            effort: effort.into(),
        };
        spawn(&program, &config).await
    }

    #[tokio::test]
    async fn isolated_standby_configures_each_fresh_session() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
new('first', models=dict(currentModelId='other', availableModels=[dict(modelId='gemini-4-neon-low')]),
    configOptions=[dict(id='reasoning_effort', currentValue='high')])
i, p = expect('session/set_model')
assert p == dict(sessionId='first', modelId='gemini-4-neon-low')
reply(i)
i, p = expect('session/set_config_option')
assert p == dict(sessionId='first', configId='reasoning_effort', value='low')
(root / 'ready').touch()
reply(i)
i, blocks = prompt('first')
assert blocks == [dict(type='text', text='look'), dict(type='image', mimeType='image/png', data='YWJj')]
chunk('first', 'hel')
chunk('first', 'hidden', 'agent_thought_chunk')
chunk('other', 'wrong')
chunk('first', 'lo')
reply(i, stopReason='end_turn')
new('again', models=dict(currentModelId='gemini-4-neon-low'))
i, blocks = prompt('again')
assert blocks == [dict(type='text', text='again')]
reply(i, text='same')
new('second', models=dict(currentModelId='gemini-4-neon-low'))
i, _ = prompt('second')
reply(i, text='fresh')
"#;
        let mut client = mock(dir.path(), script, Some("gemini-4-neon")).await?;
        assert!(dir.path().join("ready").exists());
        let workspace = PathBuf::from(fs::read_to_string(dir.path().join("workspace"))?);
        assert_ne!(workspace, std::env::current_dir()?);
        assert!(fs::read_to_string(workspace.join(".agents/agents/kame-cu.md"))?.contains(PROMPT));
        let image = Image { mime: "image/png", data: "YWJj" };
        assert_eq!(client.turn("look", Some(image)).await?, "hello");
        client.cancel().await?;
        assert_eq!(client.turn("again", None).await?, "same");
        client.reset().await?;
        assert_eq!(client.turn("next", None).await?, "fresh");
        drop(client);
        assert!(!workspace.exists());
        Ok(())
    }

    #[tokio::test]
    async fn selects_effort_variant_of_default_model_from_config_options() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
new('default', configOptions=[dict(category='model', id='selector',
    currentValue='gemini-4-neon-high', options=[dict(value='gemini-4-neon-low')])])
i, p = expect('session/set_config_option')
assert p == dict(sessionId='default', configId='selector', value='gemini-4-neon-low')
reply(i)
i, _ = prompt('default')
reply(i, text='ok')
"#;
        let mut client = mock(dir.path(), script, None).await?;
        assert_eq!(client.turn("plan", None).await?, "ok");
        Ok(())
    }

    #[tokio::test]
    async fn max_uses_advertised_family_and_tolerates_optional_effort_errors() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
for n, (family, best) in enumerate([('gemini-4-neon', 'xhigh'), ('gemini-4-carbon', 'high')]):
    sid = str(n)
    models = ['gemini-4-neon-high', 'gemini-4-neon-xhigh', 'gemini-4-neon-low',
              'gemini-4-carbon-medium', 'gemini-4-carbon-high', 'gemini-4-carbon-low']
    new(sid, models=dict(currentModelId=family+'-low',
        availableModels=[dict(modelId=m, name=m) for m in models]),
        configOptions=[
            dict(id='model', category='model', type='select', currentValue=family,
                 options=[dict(value=m, name=m) for m in ['gemini-4-neon', 'gemini-4-carbon']]),
            dict(id='thought_level', category='thought_level', type='select', currentValue='low',
                 options=[dict(value=v, name=v) for v in ['low','medium','high','xhigh']])])
    i, p = expect('session/set_model')
    assert p == dict(sessionId=sid, modelId=family+'-'+best)
    if n:
        send(id=i, error=dict(code=-32601, message='unsupported model setter'))
    else:
        reply(i)
    i, p = expect('session/set_config_option')
    assert p == dict(sessionId=sid, configId='thought_level', value=best)
    send(id=i, error=dict(code=-32602, message='optional selector rejected'))
    i, _ = prompt(sid)
    reply(i, text=best)
"#;
        let mut client = mock_effort(dir.path(), script, None, "max").await?;
        assert_eq!(client.turn("first", None).await?, "xhigh");
        assert_eq!(client.turn("second", None).await?, "high");
        Ok(())
    }

    #[tokio::test]
    async fn config_only_uses_closest_advertised_effort() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
new('config', configOptions=[dict(id='thought_level', currentValue='low',
    options=[dict(value=v) for v in ['low', 'medium', 'high']])])
i, p = expect('session/set_config_option')
assert p == dict(sessionId='config', configId='thought_level', value='high')
reply(i)
i, _ = prompt('config')
reply(i, text='ok')
"#;
        let mut client = mock_effort(dir.path(), script, None, "max").await?;
        assert_eq!(client.turn("plan", None).await?, "ok");
        Ok(())
    }

    #[tokio::test]
    async fn aborts_tools_without_waiting_for_prompt_response() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
for kind in ['tool_call', 'tool_call_update', 'session/request_permission', 'terminal/create']:
    new(kind, configOptions=[dict(id='tools', currentValue='all',
        options=[dict(value='all'), dict(value='none')])])
    i, p = expect('session/set_config_option')
    assert p == dict(sessionId=kind, configId='tools', value='none')
    reply(i)
    i, _ = prompt(kind)
    chunk(kind, 'must not return')
    if kind.startswith('tool_'):
        send(method='session/update', params=dict(sessionId=kind,
            update=dict(sessionUpdate=kind, toolCallId='call', status='in_progress')))
    else:
        send(id=i, method=kind, params=dict(sessionId=kind))
        denied = json.loads(input())
        assert denied['id'] == i
        if kind == 'session/request_permission':
            assert denied['result']['outcome']['outcome'] == 'cancelled'
        else:
            assert denied['error']['code'] == -32601
    assert expect('session/cancel') == (None, dict(sessionId=kind))
new('clean')
i, _ = prompt('clean')
chunk('tool_call', 'stale', 'tool_call_update')
reply(i, text='clean')
"#;
        let mut client = mock(dir.path(), script, None).await?;
        for _ in 0..4 {
            let error = client.turn("plan", None).await.unwrap_err();
            assert!(error.to_string().contains("tool"), "{error}");
        }
        assert_eq!(client.turn("plan", None).await?, "clean");
        Ok(())
    }

    #[tokio::test]
    async fn twelve_turns_one_process_fresh_sessions_only_latest_message() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("close"), "")?;
        let script = r#"
for n in range(12):
    sid = str(n)
    if n:
        i, p = expect('session/close')
        assert p == dict(sessionId=str(n-1))
        reply(i)
    new(sid)
    i, blocks = prompt(sid)
    assert blocks == [dict(type='text', text=sid)]
    chunk(sid, 'preliminary', messageId='draft')
    chunk(sid, 'answer ', messageId='final')
    chunk(str(n-1), 'late', messageId='old')
    chunk(sid, 'hidden', 'agent_thought_chunk', messageId='thought')
    chunk(sid, sid, messageId='final')
    reply(i, stopReason='end_turn')
"#;
        let mut client = mock(dir.path(), script, None).await?;
        for n in 0..12 {
            assert_eq!(client.turn(&n.to_string(), None).await?, format!("answer {n}"));
        }
        Ok(())
    }

    #[tokio::test]
    async fn cancel_dropped_prompt_ignores_late_chunks_and_error() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
new('old')
old, _ = prompt('old')
chunk('old', 'partial')
(root / 'started').touch()
assert expect('session/cancel') == (None, dict(sessionId='old'))
new('fresh')
i, _ = prompt('fresh')
assert i != old
chunk('old', 'stale')
send(id=old, error=dict(code=-32800, message='cancelled'))
chunk('fresh', 'valid')
reply(i, stopReason='end_turn')
"#;
        let mut client = mock(dir.path(), script, None).await?;
        tokio::select! {
            result = client.turn("old", None) => panic!("prompt ended before cancel: {result:?}"),
            _ = async {
                while !dir.path().join("started").exists() {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            } => {}
        }
        client.cancel().await?;
        client.cancel().await?;
        assert_eq!(client.turn("replacement", None).await?, "valid");
        Ok(())
    }

    #[tokio::test]
    async fn cancel_during_image_write_preserves_framing_and_reports_eof() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let script = r#"
new('old')
while not (root / 'read').exists():
    time.sleep(0.005)
_, blocks = prompt('old')
assert len(blocks[1]['data']) == 1024 * 1024
assert expect('session/cancel') == (None, dict(sessionId='old'))
new('next')
i, _ = prompt('next')
reply(i, text='ok')
new('exit')
prompt('exit')
"#;
        let mut client = mock(dir.path(), script, None).await?;
        let data = "A".repeat(1024 * 1024);
        let image = Image { mime: "image/jpeg", data: &data };
        tokio::select! {
            biased;
            result = client.turn("large", Some(image)) => panic!("unexpected result: {result:?}"),
            _ = std::future::ready(()) => {}
        }
        fs::write(dir.path().join("read"), "")?;
        client.cancel().await?;
        client.reset().await?;
        assert_eq!(client.turn("next", None).await?, "ok");
        assert!(client.turn("exit", None).await.unwrap_err().to_string().contains("EOF"));
        Ok(())
    }
}
