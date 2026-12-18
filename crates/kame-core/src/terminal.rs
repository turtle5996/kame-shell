//! Interactive shells over a WebSocket: `GET /ws/nodes/{id}/terminal`. One on
//! another node is passed on to the `kame-core` there.

use crate::{
    error::{AppError, Result},
    remote::{self, Remote},
    store::non_empty,
    worktrees, AppState, Core,
};
use axum::{
    extract::{
        ws::{Message as ClientFrame, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    response::Response,
};
use futures::{
    stream::{SplitSink, SplitStream},
    SinkExt, StreamExt,
};
use kame_node::paths::{expand_home, home_dir};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{interval, timeout, timeout_at, Instant},
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{self, Message as Frame},
};

/// The server's own node, by whatever id others know it.
const LOCAL: &str = "local";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const PING_INTERVAL: Duration = Duration::from_secs(30);
/// Pings are answered in time by everyone who is still there. Without this, the
/// shell of a client that lost its network would stay forever.
const SILENCE_LIMIT: Duration = Duration::from_secs(90);
const EXIT_POLL: Duration = Duration::from_millis(100);
/// Output can still be on its way when the shell is gone already. Programs left in
/// the background may go on writing, though.
const LAST_OUTPUT_GAP: Duration = Duration::from_millis(200);
const LAST_OUTPUT_LIMIT: Duration = Duration::from_secs(2);
/// Large enough for anything that is pasted.
const MAX_CLIENT_MESSAGE: usize = 4 * 1024 * 1024;
const READ_BUFFER: usize = 16 * 1024;
const QUEUED_CHUNKS: usize = 64;

#[derive(Deserialize)]
pub(crate) struct TerminalQuery {
    project_id: Option<String>,
    worktree_id: Option<String>,
    cwd: Option<String>,
    cols: Option<u16>,
    rows: Option<u16>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMsg {
    Input { data: String },
    Resize { cols: u16, rows: u16 },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerMsg<'a> {
    Ready { node_id: &'a str, shell: &'a str, cwd: &'a str },
    Output { data: String },
    Exit { code: u32 },
    Error { message: String },
}

impl ServerMsg<'_> {
    fn frame(&self) -> ClientFrame {
        ClientFrame::text(serde_json::to_string(self).expect("plain data"))
    }
}

type ClientSink = SplitSink<WebSocket, ClientFrame>;
type ClientStream = SplitStream<WebSocket>;

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { cols: cols.clamp(20, 400), rows: rows.clamp(5, 120), pixel_width: 0, pixel_height: 0 }
}

/// `GET /ws/nodes/{id}/terminal`. Problems are reported as a message, since
/// browsers do not show why a WebSocket was refused.
pub(crate) async fn connect(
    State(core): State<AppState>,
    Path(node_id): Path<String>,
    Query(query): Query<TerminalQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade.max_message_size(MAX_CLIENT_MESSAGE).on_upgrade(move |client| async move {
        let (mut sink, stream) = client.split();
        if let Err(error) = run(&core, &node_id, query, &mut sink, stream).await {
            tracing::warn!(%error, node_id, "terminal failed");
            // Fails if it is the client who is gone.
            let _ = sink.send(ServerMsg::Error { message: error.message }.frame()).await;
        }
        let _ = sink.send(ClientFrame::Close(None)).await;
    })
}

async fn run(
    core: &Core,
    node_id: &str,
    query: TerminalQuery,
    sink: &mut ClientSink,
    stream: ClientStream,
) -> Result<()> {
    let node_id = if node_id == LOCAL { &core.local_node_id } else { node_id };
    let remote = remote::of(core, node_id).await?;
    let size = size(query.cols.unwrap_or(80), query.rows.unwrap_or(24));
    let project = project_dir(core, node_id, query.project_id, query.worktree_id).await?;
    if let Some(remote) = remote {
        return proxy(&remote, project.or(non_empty(query.cwd)), size, sink, stream).await;
    }
    let cwd = match project {
        Some(dir) if is_dir(&dir).await => dir,
        Some(dir) => return Err(AppError::bad_request(format!("폴더를 찾을 수 없습니다: {dir}"))),
        None => start_dir(query.cwd).await?,
    };
    let spawned = tokio::task::spawn_blocking(move || Shell::spawn(&cwd, size).map(|s| (s, cwd)));
    let (spawned, cwd) = spawned
        .await
        .map_err(AppError::internal)?
        .map_err(|e| AppError::bad_request(format!("셸을 시작할 수 없습니다: {e:#}")))?;
    let ready = ServerMsg::Ready { node_id, shell: &spawned.0.program, cwd: &cwd };
    if sink.send(ready.frame()).await.is_ok() {
        let (mut shell, output) = spawned;
        shell.converse(output, sink, stream).await;
    }
    Ok(())
}

/// The directory of a project on that node, or of its worktree.
async fn project_dir(
    core: &Core,
    node_id: &str,
    project_id: Option<String>,
    worktree_id: Option<String>,
) -> Result<Option<String>> {
    let Some(id) = non_empty(project_id) else { return Ok(None) };
    let project = core.store.project(&id).await?;
    if project.node_id != node_id {
        return Err(AppError::bad_request("the project is on a different node"));
    }
    let worktree = worktrees::scope(&core.store, &project, worktree_id).await?;
    Ok(Some(worktree.map_or(project.root_path, |w| w.path)))
}

async fn is_dir(path: &str) -> bool {
    tokio::fs::metadata(path).await.is_ok_and(|m| m.is_dir())
}

async fn start_dir(wanted: Option<String>) -> Result<String> {
    if let Some(dir) = non_empty(wanted).map(|dir| expand_home(&dir)) {
        if is_dir(&dir).await {
            return Ok(dir);
        }
    }
    let home = home_dir().ok_or_else(|| AppError::internal("this user has no home directory"))?;
    Ok(home.to_string_lossy().into_owned())
}

// ---- on this machine ----

/// The shells to try, with their arguments.
#[cfg(unix)]
fn shells() -> Vec<(String, &'static str)> {
    let usual = std::env::var("SHELL").ok();
    let mut shells: Vec<_> =
        usual.into_iter().chain(["/bin/bash".into(), "/bin/sh".into()]).collect();
    shells.retain(|shell| std::path::Path::new(shell).is_file());
    let with_args = |shell: String| {
        // As a login shell it has the user's `PATH`, even if the app was not started
        // from a terminal. Not every plain `sh` knows the option.
        let arg = if shell.ends_with("/sh") || shell.ends_with("/dash") { "-i" } else { "-l" };
        (shell, arg)
    };
    shells.into_iter().map(with_args).collect()
}

#[cfg(windows)]
fn shells() -> Vec<(String, &'static str)> {
    let cmd = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into());
    vec![("powershell.exe".into(), "-NoLogo"), (cmd, "/Q")]
}

fn command(program: &str, arg: &str, cwd: &str) -> CommandBuilder {
    let mut command = CommandBuilder::new(program);
    command.arg(arg);
    command.cwd(cwd);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    // Apps and services often run without a locale, and shells would then take
    // Korean input apart.
    #[cfg(unix)]
    if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|name| command.get_env(name).is_none()) {
        command.env("LANG", if cfg!(target_os = "macos") { "en_US.UTF-8" } else { "C.UTF-8" });
    }
    command
}

struct Pty {
    child: Box<dyn Child + Send + Sync>,
    master: Box<dyn MasterPty + Send>,
    input: mpsc::Sender<Vec<u8>>,
}

/// A running shell, which ends when this is dropped.
struct Shell {
    program: String,
    /// Taken on drop.
    pty: Option<Pty>,
}

impl Shell {
    /// Starts a shell, and returns what it prints as well. Blocks.
    fn spawn(cwd: &str, size: PtySize) -> anyhow::Result<(Self, mpsc::Receiver<Vec<u8>>)> {
        let pair = native_pty_system().openpty(size)?;
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let mut started = Err(anyhow::anyhow!("no shell found"));
        for (program, arg) in shells() {
            started = pair.slave.spawn_command(command(&program, arg, cwd)).map(|c| (program, c));
            if started.is_ok() {
                break;
            }
        }
        let (program, child) = started?;

        let (input, mut typed) = mpsc::channel::<Vec<u8>>(QUEUED_CHUNKS);
        let (printed, output) = mpsc::channel(QUEUED_CHUNKS);
        tokio::task::spawn_blocking(move || {
            while let Some(bytes) = typed.blocking_recv() {
                if writer.write_all(&bytes).and_then(|()| writer.flush()).is_err() {
                    break;
                }
            }
        });
        tokio::task::spawn_blocking(move || {
            let mut buffer = vec![0; READ_BUFFER];
            loop {
                let count = match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => count,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                // Goes on without a client as well: neither can a shell exit on macOS
                // nor a console close on Windows until all output was read.
                let _ = printed.blocking_send(buffer[..count].to_vec());
            }
        });
        let pty = Some(Pty { child, master: pair.master, input });
        Ok((Self { program, pty }, output))
    }

    /// Connects the shell to the client until one of them leaves. Both directions
    /// are independent, so that a program that does not read cannot hold up its
    /// own output.
    async fn converse(
        &mut self,
        output: mpsc::Receiver<Vec<u8>>,
        sink: &mut ClientSink,
        stream: ClientStream,
    ) {
        let Some(Pty { child, master, input }) = &mut self.pty else { return };
        tokio::select! {
            () = type_in(stream, master, input) => {}
            _ = show(child, output, sink) => {}
        }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let Some(Pty { mut child, master, input }) = self.pty.take() else { return };
        // Waits for the shell, which must not hold up the server.
        std::thread::spawn(move || {
            // The id of one that ended may belong to another process by now.
            if !matches!(child.try_wait(), Ok(Some(_))) {
                let _ = child.kill();
                let _ = child.wait();
            }
            // Only now: when its writer goes, the terminal gets a newline, and that
            // would run a command that was typed but not entered.
            drop(input);
            drop(master);
        });
    }
}

/// Passes on what the client sends until it leaves.
async fn type_in(
    mut stream: ClientStream,
    master: &mut Box<dyn MasterPty + Send>,
    input: &mut mpsc::Sender<Vec<u8>>,
) {
    while let Ok(Some(Ok(frame))) = timeout(SILENCE_LIMIT, stream.next()).await {
        let bytes = match frame {
            ClientFrame::Text(text) => match serde_json::from_str(&text) {
                Ok(ClientMsg::Input { data }) => data.into_bytes(),
                Ok(ClientMsg::Resize { cols, rows }) => {
                    if let Err(error) = master.resize(size(cols, rows)) {
                        tracing::debug!(%error, "cannot resize a terminal");
                    }
                    continue;
                }
                // Perhaps from a newer client; nothing that should end the shell.
                Err(error) => {
                    tracing::debug!(%error, "unknown terminal message");
                    continue;
                }
            },
            ClientFrame::Binary(bytes) => bytes.to_vec(),
            ClientFrame::Close(_) => return,
            ClientFrame::Ping(_) | ClientFrame::Pong(_) => continue,
        };
        // Fails when the shell is about to exit, which the client is told next.
        let _ = input.send(bytes).await;
    }
}

/// Sends what the shell prints, and how it ended. Fails if the client is gone.
async fn show(
    child: &mut Box<dyn Child + Send + Sync>,
    mut output: mpsc::Receiver<Vec<u8>>,
    sink: &mut ClientSink,
) -> Result<(), axum::Error> {
    let mut decoder = Utf8Decoder::default();
    let mut exit_poll = interval(EXIT_POLL);
    let mut ping = interval(PING_INTERVAL);
    let mut open = true;
    let code = loop {
        tokio::select! {
            chunk = output.recv(), if open => match chunk {
                Some(chunk) => print(sink, decoder.decode(&chunk)).await?,
                None => open = false,
            },
            _ = exit_poll.tick() => match child.try_wait() {
                Ok(Some(status)) => break status.exit_code(),
                Ok(None) => {}
                Err(error) => {
                    let message = format!("셸의 상태를 알 수 없습니다: {error}");
                    return sink.send(ServerMsg::Error { message }.frame()).await;
                }
            },
            _ = ping.tick() => sink.send(ClientFrame::Ping(Default::default())).await?,
        }
    };
    let rest = async {
        while let Ok(Some(chunk)) = timeout(LAST_OUTPUT_GAP, output.recv()).await {
            print(sink, decoder.decode(&chunk)).await?;
        }
        Ok(())
    };
    timeout(LAST_OUTPUT_LIMIT, rest).await.unwrap_or(Ok(()))?;
    print(sink, decoder.finish()).await?;
    sink.send(ServerMsg::Exit { code }.frame()).await
}

async fn print(sink: &mut ClientSink, data: String) -> Result<(), axum::Error> {
    if data.is_empty() {
        return Ok(());
    }
    sink.send(ServerMsg::Output { data }.frame()).await
}

/// Decodes text that arrives in pieces, which may end in the middle of a character.
#[derive(Default)]
struct Utf8Decoder {
    /// The beginning of a character.
    pending: Vec<u8>,
}

impl Utf8Decoder {
    fn decode(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut text = String::with_capacity(self.pending.len());
        let mut rest = self.pending.as_slice();
        while let Err(error) = std::str::from_utf8(rest) {
            let (valid, invalid) = rest.split_at(error.valid_up_to());
            text.push_str(&String::from_utf8_lossy(valid));
            let Some(length) = error.error_len() else {
                self.pending = invalid.to_vec();
                return text;
            };
            text.push(char::REPLACEMENT_CHARACTER);
            rest = &invalid[length..];
        }
        text.push_str(&String::from_utf8_lossy(rest));
        self.pending.clear();
        text
    }

    /// What is left at the end, which is no character.
    fn finish(self) -> String {
        String::from_utf8_lossy(&self.pending).into_owned()
    }
}

// ---- on another machine ----

/// Connects the client to a shell on another server until one of them leaves.
async fn proxy(
    remote: &Remote,
    cwd: Option<String>,
    size: PtySize,
    sink: &mut ClientSink,
    mut stream: ClientStream,
) -> Result<()> {
    let mut query = vec![("cols", size.cols.to_string()), ("rows", size.rows.to_string())];
    query.extend(cwd.map(|cwd| ("cwd", cwd)));
    // It may know itself by another id than we do.
    let url = remote.socket_url(&format!("/ws/nodes/{LOCAL}/terminal"), &query)?;
    let (upstream, _) = timeout(CONNECT_TIMEOUT, connect_async(url.as_str()))
        .await
        .map_err(|_| remote.failed("연결 시간이 초과되었습니다."))?
        .map_err(|error| match error {
            tungstenite::Error::Http(response) => remote.refused(response.status()),
            error => remote.failed(format!("터미널에 연결할 수 없습니다: {error}")),
        })?;
    let (mut to_remote, mut from_remote) = upstream.split();

    let typing = async {
        while let Ok(Some(Ok(frame))) = timeout(SILENCE_LIMIT, stream.next()).await {
            let frame = match frame {
                ClientFrame::Text(text) => Frame::text(text.as_str()),
                ClientFrame::Binary(bytes) => Frame::Binary(bytes),
                ClientFrame::Close(_) => break,
                ClientFrame::Ping(_) | ClientFrame::Pong(_) => continue,
            };
            if to_remote.send(frame).await.is_err() {
                // The other direction knows why.
                std::future::pending::<()>().await;
            }
        }
        let _ = timeout(Duration::from_secs(1), to_remote.send(Frame::Close(None))).await;
        Ok(())
    };
    let showing = async {
        let mut ping = interval(PING_INTERVAL);
        let lost = || remote.failed("터미널 연결이 끊어졌습니다.");
        let mut heard = Instant::now();
        loop {
            let frame = tokio::select! {
                frame = timeout_at(heard + SILENCE_LIMIT, from_remote.next()) => frame,
                _ = ping.tick() => {
                    if sink.send(ClientFrame::Ping(Default::default())).await.is_err() {
                        return Ok(());
                    }
                    continue;
                }
            };
            heard = Instant::now();
            let frame = match frame {
                Ok(Some(Ok(Frame::Text(text)))) => ClientFrame::text(own_ready(remote, &text)),
                Ok(Some(Ok(Frame::Binary(bytes)))) => ClientFrame::Binary(bytes),
                Ok(Some(Ok(Frame::Close(_)))) => return Ok(()),
                Ok(Some(Ok(_))) => continue,
                Ok(Some(Err(_)) | None) | Err(_) => return Err(lost()),
            };
            if sink.send(frame).await.is_err() {
                return Ok(());
            }
        }
    };
    tokio::select! {
        done = typing => done,
        done = showing => done,
    }
}

/// The message, with the id that the node has here if it is the one that tells it.
fn own_ready(remote: &Remote, text: &str) -> String {
    #[derive(Deserialize)]
    struct Ready {
        shell: String,
        cwd: String,
    }
    // Output is never parsed; it can be long.
    let ready = text.starts_with(r#"{"type":"ready""#).then(|| serde_json::from_str(text).ok());
    match ready.flatten() {
        Some(Ready { shell, cwd }) => {
            let ready = ServerMsg::Ready { node_id: remote.node_id(), shell: &shell, cwd: &cwd };
            serde_json::to_string(&ready).expect("plain data")
        }
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_survive_being_split() {
        let text = "a한글🐢z";
        for at in 0..=text.len() {
            let mut decoder = Utf8Decoder::default();
            let (start, end) = text.as_bytes().split_at(at);
            assert_eq!(decoder.decode(start) + &decoder.decode(end), text);
            assert_eq!(decoder.finish(), "");
        }
        let mut decoder = Utf8Decoder::default();
        let bytes: String = text.bytes().map(|b| decoder.decode(&[b])).collect();
        assert_eq!(bytes, text);
    }

    #[test]
    fn what_is_not_text_is_replaced() {
        let mut decoder = Utf8Decoder::default();
        assert_eq!(decoder.decode(b"a\xffb\xed\x95"), "a\u{fffd}b");
        assert_eq!(decoder.decode(b"c"), "\u{fffd}c");
        assert_eq!(decoder.decode(b"\xed"), "");
        assert_eq!(decoder.finish(), "\u{fffd}");
    }

    #[test]
    fn sizes_are_limited() {
        let limited = |cols, rows| (size(cols, rows).cols, size(cols, rows).rows);
        assert_eq!(limited(0, 0), (20, 5));
        assert_eq!(limited(120, 36), (120, 36));
        assert_eq!(limited(u16::MAX, u16::MAX), (400, 120));
    }

    /// Nothing that was typed but not entered may run when the client leaves.
    #[cfg(unix)]
    #[tokio::test]
    async fn dropped_shells_end_without_running_anything() {
        let dir = tempfile::tempdir().unwrap();
        let (mut shell, mut output) =
            Shell::spawn(dir.path().to_str().unwrap(), size(80, 24)).unwrap();
        let pty = shell.pty.as_mut().unwrap();
        let pid = pty.child.process_id().unwrap().to_string();
        pty.input.send(b"touch entered\ntouch typed".to_vec()).await.unwrap();
        let mut printed = String::new();
        while !(dir.path().join("entered").exists() && printed.contains("touch typed")) {
            let chunk = timeout(Duration::from_secs(20), output.recv()).await.unwrap().unwrap();
            printed.push_str(&String::from_utf8_lossy(&chunk));
        }
        drop(shell);
        let exists = || {
            let ps = std::process::Command::new("ps").args(["-p", &pid]).output().unwrap();
            ps.status.success()
        };
        for _ in 0..100 {
            if !exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!exists(), "the shell is still there");
        while timeout(Duration::from_secs(5), output.recv()).await.unwrap().is_some() {}
        assert!(!dir.path().join("typed").exists());
    }
}
