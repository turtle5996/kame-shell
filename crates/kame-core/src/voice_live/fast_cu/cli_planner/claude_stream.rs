use super::*;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout},
};

struct Claude {
    child: Child,
    _cwd: tempfile::TempDir,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    turns: usize,
    sent_lines: usize,
    config: Config,
}

// Each serialized part is one line. Earlier lines can lose screen data between turns.
fn delta<'a>(text: &'a str, sent: &mut usize) -> &'a str {
    let skip = *sent;
    *sent = text.bytes().filter(|b| *b == b'\n').count();
    if skip == 0 || skip > *sent {
        return text;
    }
    &text[text.match_indices('\n').nth(skip - 1).unwrap().0 + 1..]
}

#[test]
fn changed_screen_does_not_resend_history() {
    let mut sent = 0;
    assert_eq!(delta("goal\nscreen\n", &mut sent), "goal\nscreen\n");
    assert_eq!(delta("goal\nshort\nnext\n", &mut sent), "next\n");
    assert_eq!(delta("goal\nshort\nnext\nretry", &mut sent), "retry");
}

impl Claude {
    fn start(config: &Config) -> Result<Self> {
        let mut cmd = command(&config.program);
        let cwd = tempfile::tempdir()?;
        cmd.current_dir(cwd.path()).args([
            "--setting-sources",
            "",
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--tools",
            "",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--no-session-persistence",
            "--system-prompt",
            PROMPT,
            "--effort",
            &config.effort,
        ]);
        if let Some(model) = &config.model {
            cmd.arg("--model").arg(model);
        }
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().context("Claude stdin")?;
        let lines = BufReader::new(child.stdout.take().context("Claude stdout")?).lines();
        Ok(Self { child, _cwd: cwd, stdin, lines, turns: 0, sent_lines: 0, config: config.clone() })
    }
}

pub(super) async fn spawn(config: &Config) -> Result<Box<dyn Transport>> {
    Ok(Box::new(Claude::start(config)?))
}

#[async_trait::async_trait]
impl Transport for Claude {
    async fn turn(&mut self, text: &str, image: Option<Image<'_>>) -> Result<String> {
        if self.turns >= 10 {
            self.reset().await?;
        }
        self.turns += 1;
        // The stream retains its own conversation. A new process starts with
        // empty history, so rotation and EOF recovery replay the whole prompt.
        let delta = delta(text, &mut self.sent_lines);
        let mut blocks = vec![json!({"type":"text","text":delta})];
        if let Some(img) = image {
            blocks.push(json!({"type":"image","source":{"type":"base64","media_type":img.mime,"data":img.data}}));
        }
        let mut bytes =
            serde_json::to_vec(&json!({"type":"user","message":{"role":"user","content":blocks}}))?;
        bytes.push(b'\n');
        self.stdin.write_all(&bytes).await?;
        self.stdin.flush().await?;
        let mut fallback = String::new();
        while let Some(line) = self.lines.next_line().await? {
            if line.trim().is_empty() {
                continue;
            }
            let event: Value = serde_json::from_str(&line)?;
            match event["type"].as_str() {
                Some("assistant") => {
                    fallback = event["message"]["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|b| b["type"] == "text")
                        .filter_map(|b| b["text"].as_str())
                        .collect();
                }
                Some("result") => {
                    anyhow::ensure!(event["is_error"] != true, "Claude 실행 실패");
                    return Ok(event["result"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&fallback)
                        .to_owned());
                }
                _ => {}
            }
        }
        Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into())
    }
    async fn cancel(&mut self) -> Result<()> {
        self.reset().await
    }
    async fn reset(&mut self) -> Result<()> {
        self.child.kill().await?;
        *self = Self::start(&self.config)?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[tokio::test]
async fn stream_images_cancel_and_rotation() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let program = tmp.path().join("mock");
    std::fs::write(&program,r#"#!/usr/bin/env python3
import json,sys,os
a=sys.argv
assert a[a.index('--setting-sources')+1]=='' and not os.listdir('.')
assert a[a.index('--tools')+1]=='' and '--strict-mcp-config' in a
assert a[a.index('--model')+1]=='test' and a[a.index('--effort')+1]=='low'
assert a[a.index('--input-format')+1]==a[a.index('--output-format')+1]=='stream-json'
assert '\n' not in a[a.index('--system-prompt')+1]
for line in sys.stdin:
    v=json.loads(line)
    assert v['type']=='user' and v['message']['role']=='user'
    blocks=v['message']['content']
    if blocks[0]['text'].endswith('next\n'):
        assert blocks[0]['text']=='next\n'
    assert blocks[1]['source']==dict(type='base64',media_type='image/png',data='AAA=')
    print(json.dumps(dict(type='assistant',message=dict(content=[dict(type='text',text=str(os.getpid()))]))))
    print('{"type":"result","is_error":false}',flush=True)
"#).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let config = Config {
        program,
        provider: Provider::ClaudeCli,
        model: Some("test".into()),
        effort: "low".into(),
    };
    let mut cli = spawn(&config).await.unwrap();
    let img = Some(Image { mime: "image/png", data: "AAA=" });
    let first = cli.turn("goal\n", img).await.unwrap();
    assert_eq!(cli.turn("goal\nnext\n", img).await.unwrap(), first);
    for _ in 2..10 {
        assert_eq!(cli.turn("2", img).await.unwrap(), first);
    }
    let next = cli.turn("3", img).await.unwrap();
    assert_ne!(first, next);
    cli.cancel().await.unwrap();
    assert_ne!(next, cli.turn("4", img).await.unwrap());
}
