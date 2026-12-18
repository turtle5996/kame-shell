//! Copies files between nodes: over the API, and with `/send` and `/pull` in a
//! chat. The bytes always pass through this server, which holds the API tokens.
//! Each server only reads and writes inside its own projects and its inbox.

use crate::{
    chat::{self, Turn},
    error::{AppError, Result},
    remote::{self, Remote},
    store::{new_id, non_empty, now},
    AppState, Core,
};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Query, State},
    http::{header, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use futures::stream;
use kame_node::{paths::expand_home, NodeError, ProjectRoot};
use kame_protocol::*;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{convert::Infallible, path::Path, time::Duration};

/// How much is hashed, sent and reported as progress at a time.
const CHUNK: usize = 1024 * 1024;
/// Enough for the largest file over a slow link.
const TIMEOUT: Duration = Duration::from_secs(15 * 60);
const SHA256_HEADER: &str = "x-kame-sha256";
/// What the database accepts as `triggered_by`.
const TRIGGERS: [&str; 4] = ["ui_drag", "chat_command", "natural_lang", "cli"];
const OUTSIDE: &str = "등록된 프로젝트나 inbox 폴더 안의 경로만 사용할 수 있습니다";

pub fn routes() -> Router<AppState> {
    let limit = DefaultBodyLimit::max(MAX_TRANSFER_BYTES as usize);
    Router::new()
        .route("/transfers", get(list).post(create))
        .route("/transfers/receive", post(receive).layer(limit))
        .route("/transfers/content", get(content))
}

async fn list(State(core): State<AppState>) -> Result<Json<Vec<FileTransfer>>> {
    Ok(Json(core.store.transfers().await?))
}

/// Answers when the file has arrived; progress is announced as events.
async fn create(
    State(core): State<AppState>,
    Json(body): Json<CreateTransferRequest>,
) -> Result<impl IntoResponse> {
    Ok((StatusCode::CREATED, Json(start(&core, body).await?)))
}

async fn receive(
    State(core): State<AppState>,
    Query(query): Query<ReceiveTransfer>,
    body: Bytes,
) -> Result<Json<ReceivedFile>> {
    Ok(Json(save(&core, query, body).await?))
}

#[derive(Serialize, Deserialize)]
struct ContentQuery {
    path: String,
    project_id: Option<String>,
}

/// Any file of this machine that may be sent, as raw bytes.
async fn content(
    State(core): State<AppState>,
    Query(query): Query<ContentQuery>,
) -> Result<impl IntoResponse> {
    let bytes = load(&core, query.project_id, &query.path).await?;
    let headers = [
        (header::CONTENT_TYPE.as_str(), "application/octet-stream".to_owned()),
        (SHA256_HEADER, sha256(&bytes).await?),
    ];
    Ok((headers, bytes))
}

// ---- files of this machine ----

async fn sha256(bytes: &Bytes) -> Result<String> {
    let bytes = bytes.clone();
    let hash = tokio::task::spawn_blocking(move || {
        let mut hasher = Sha256::new();
        bytes.chunks(CHUNK).for_each(|chunk| hasher.update(chunk));
        format!("{:x}", hasher.finalize())
    });
    hash.await.map_err(|_| crashed())
}

fn crashed() -> AppError {
    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "the file transfer crashed")
}

fn inbox(core: &Core) -> Result<ProjectRoot> {
    let dir = std::path::absolute(core.store.data_dir().join("inbox")).map_err(NodeError::Io)?;
    std::fs::create_dir_all(&dir).map_err(NodeError::Io)?;
    let dir = dir.to_str().ok_or_else(|| AppError::bad_request("the inbox path is not UTF-8"))?;
    Ok(ProjectRoot::open(dir)?)
}

async fn local_project(core: &Core, id: &str) -> Result<ProjectRoot> {
    let project = core.store.project(id).await?;
    if project.node_id != core.local_node_id {
        return Err(AppError::bad_request("the project is on a different node"));
    }
    Ok(ProjectRoot::open(&project.root_path)?)
}

/// The directory that contains an absolute path, and the rest of that path.
async fn locate(core: &Core, path: &str) -> Result<(ProjectRoot, String)> {
    let projects = core.store.projects().await?.into_iter();
    let own = projects.filter(|p| p.node_id == core.local_node_id);
    // A project whose directory is gone contains nothing.
    let roots = own.filter_map(|p| ProjectRoot::open(&p.root_path).ok());
    std::iter::once(inbox(core)?)
        .chain(roots)
        .find_map(|root| root.strip(path).map(|rest| (root, rest)))
        .ok_or_else(|| AppError::new(StatusCode::FORBIDDEN, format!("{OUTSIDE}: {path}")))
}

async fn load(core: &Core, project_id: Option<String>, path: &str) -> Result<Bytes> {
    let path = expand_home(path);
    if Path::new(&path).is_absolute() {
        let (root, rest) = locate(core, &path).await?;
        return Ok(root.read_bytes(&rest, MAX_TRANSFER_BYTES).await?.into());
    }
    if let Some(id) = non_empty(project_id) {
        match local_project(core, &id).await?.read_bytes(&path, MAX_TRANSFER_BYTES).await {
            // It may have been received earlier.
            Err(NodeError::NotFound(_)) => {}
            result => return Ok(result?.into()),
        }
    }
    let received = inbox(core)?.read_bytes(&path, MAX_TRANSFER_BYTES).await;
    Ok(received
        .map_err(|e| match e {
            // Not with the path of the inbox, where nobody meant to look.
            NodeError::NotFound(_) => NodeError::NotFound(path),
            e => e,
        })?
        .into())
}

async fn save(core: &Core, file: ReceiveTransfer, bytes: Bytes) -> Result<ReceivedFile> {
    let name = file_name(&file.filename)?;
    if name != file.filename {
        return Err(AppError::bad_request("filename must not contain a path"));
    }
    let hash = sha256(&bytes).await?;
    if !hash.eq_ignore_ascii_case(&file.sha256) {
        return Err(AppError::bad_request("SHA-256 mismatch: the file was damaged on its way"));
    }
    let (root, path) = match non_empty(file.target_path) {
        None => (inbox(core)?, name.to_owned()),
        Some(wanted) => {
            let wanted = expand_home(wanted.trim());
            let (root, mut path) = if Path::new(&wanted).is_absolute() {
                locate(core, &wanted).await?
            } else {
                let root = match non_empty(file.project_id) {
                    Some(id) => local_project(core, &id).await?,
                    None => inbox(core)?,
                };
                (root, ProjectRoot::relative(&wanted)?)
            };
            let is_dir = path.is_empty()
                || wanted.ends_with(['/', '\\'])
                || root.path().join(&path).is_dir();
            if is_dir {
                path = format!("{path}/{name}").trim_start_matches('/').to_owned();
            }
            (root, path)
        }
    };
    let size_bytes = bytes.len() as u64;
    let saved_path = root.write_bytes(&path, bytes).await?;
    Ok(ReceivedFile { saved_path, size_bytes, sha256: hash })
}

/// The last part of a path of any platform.
fn file_name(path: &str) -> Result<&str> {
    let name = path.trim().rsplit(['/', '\\']).next().unwrap_or_default();
    if matches!(name, "" | "." | ".." | "~") || name.contains('\0') {
        return Err(AppError::bad_request(format!("not a file name: {path:?}")));
    }
    Ok(name)
}

// ---- transfers ----

/// One end of a transfer. `None` is this machine.
struct End {
    remote: Option<Remote>,
    /// Our id of the project that relative paths there belong to.
    project: Option<Project>,
}

impl End {
    async fn open(core: &Core, node_id: &str, project: Option<&Project>) -> Result<Self> {
        let project = project.filter(|p| p.node_id == node_id).cloned();
        Ok(Self { remote: remote::of(core, node_id).await?, project })
    }

    /// The id of the project on the machine of this end.
    async fn project_id(&self, core: &Core) -> Result<Option<String>> {
        Ok(match (&self.project, &self.remote) {
            (Some(project), Some(remote)) => Some(remote.own_project_id(core, project).await?),
            (Some(project), None) => Some(project.id.clone()),
            (None, _) => None,
        })
    }
}

/// Runs a transfer to its end, even when the client that asked for it goes away.
async fn start(core: &AppState, new: CreateTransferRequest) -> Result<FileTransfer> {
    let source_node_id =
        non_empty(new.source_node_id).unwrap_or_else(|| core.local_node_id.clone());
    let triggered_by = new.triggered_by.unwrap_or_else(|| TRIGGERS[0].to_owned());
    if !TRIGGERS.contains(&triggered_by.as_str()) {
        return Err(AppError::bad_request(format!("unknown triggered_by: {triggered_by}")));
    }
    let source_path = new.source_path.trim().to_owned();
    file_name(&source_path)?;
    let target_path = non_empty(new.target_path);
    // The target checks this again; here it saves sending the file.
    for path in [Some(&source_path), target_path.as_ref()].into_iter().flatten() {
        if path.split(['/', '\\']).any(|part| part == "..") {
            return Err(NodeError::OutsideProject(path.clone()).into());
        }
    }
    let project = match non_empty(new.project_id) {
        Some(id) => Some(core.store.project(&id).await?),
        None => None,
    };
    if let Some(project) = &project {
        if project.node_id != source_node_id && project.node_id != new.target_node_id {
            return Err(AppError::bad_request("the project is on neither of the two nodes"));
        }
    }
    let source = End::open(core, &source_node_id, project.as_ref()).await?;
    let target = End::open(core, &new.target_node_id, project.as_ref()).await?;

    let mut transfer = FileTransfer {
        id: new_id(),
        source_node_id,
        target_node_id: new.target_node_id,
        source_path,
        target_path: target_path.clone().unwrap_or_default(),
        size_bytes: None,
        sha256: None,
        status: TransferStatus::Transferring,
        triggered_by,
        created_at: now(),
    };
    core.store.save_transfer(&transfer).await?;
    let core = core.clone();
    let task = tokio::spawn(async move {
        let result = copy(&core, &mut transfer, &source, &target, target_path).await;
        transfer.status = match &result {
            Ok(()) => TransferStatus::Completed,
            Err(_) => TransferStatus::Failed,
        };
        let saved = core.store.save_transfer(&transfer).await;
        match result.and(saved) {
            Ok(()) => {
                core.emit(ClientEvent::TransferDone(transfer.clone()));
                Ok(transfer)
            }
            Err(error) => {
                let (id, message) = (transfer.id, error.message.clone());
                core.emit(ClientEvent::TransferFailed { id, error: message });
                Err(error)
            }
        }
    });
    task.await.map_err(|error| {
        tracing::error!(%error, "file transfer panicked");
        crashed()
    })?
}

async fn copy(
    core: &AppState,
    transfer: &mut FileTransfer,
    source: &End,
    target: &End,
    target_path: Option<String>,
) -> Result<()> {
    let project_id = source.project_id(core).await?;
    let path = &transfer.source_path;
    let (bytes, expected) = match &source.remote {
        None => (load(core, project_id, path).await?, None),
        Some(remote) => {
            let query = ContentQuery { path: path.clone(), project_id };
            let request =
                remote.request(Method::GET, "/transfers/content").query(&query).timeout(TIMEOUT);
            let (headers, bytes) = remote.fetch(request, MAX_TRANSFER_BYTES as usize).await?;
            let hash = headers.get(SHA256_HEADER).and_then(|hash| hash.to_str().ok());
            let hash = hash.ok_or_else(|| remote.unrecognized())?.to_owned();
            (bytes.into(), Some(hash))
        }
    };
    let hash = sha256(&bytes).await?;
    if expected.is_some_and(|expected| expected != hash) {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            "SHA-256 mismatch: the file was damaged on its way",
        ));
    }
    let total_bytes = bytes.len() as u64;
    transfer.size_bytes = Some(total_bytes);
    transfer.sha256 = Some(hash.clone());
    let id = transfer.id.clone();
    let events = core.clone();
    let progress = move |bytes_sent| {
        let (id, status) = (id.clone(), TransferStatus::Transferring);
        events.emit(ClientEvent::TransferProgress { id, status, bytes_sent, total_bytes });
    };
    progress(0);

    let file = ReceiveTransfer {
        filename: file_name(path)?.to_owned(),
        sha256: hash,
        target_path,
        project_id: target.project_id(core).await?,
    };
    let saved = match &target.remote {
        None => {
            let saved = save(core, file, bytes).await?;
            progress(total_bytes);
            saved
        }
        Some(remote) => {
            let chunks = (0..bytes.len()).step_by(CHUNK).map(move |from| {
                let to = bytes.len().min(from + CHUNK);
                progress(to as u64);
                Ok::<_, Infallible>(bytes.slice(from..to))
            });
            let request = remote
                .request(Method::POST, "/transfers/receive")
                .query(&file)
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(reqwest::Body::wrap_stream(stream::iter(chunks)))
                .timeout(TIMEOUT);
            let saved: ReceivedFile = remote.decode(remote.send(request).await?)?;
            if saved.sha256 != file.sha256 {
                return Err(remote.unrecognized());
            }
            saved
        }
    };
    transfer.target_path = saved.saved_path;
    Ok(())
}

// ---- chat commands ----

const USAGE: &str = "사용법:\n\
    - `/send @<서버> <파일 경로> [/to <저장 경로>]`\n\
    - `/pull @<서버> <원격 파일 경로> [/to <저장 경로>]`";

/// The transfer command a message consists of.
pub(crate) fn slash_command(content: &str) -> Option<&str> {
    content.split_whitespace().next().filter(|word| matches!(*word, "/send" | "/pull"))
}

/// Runs `/send` and `/pull` without asking the AI. `None` for any other message.
/// What goes wrong with the transfer is told in the reply.
pub(crate) async fn maybe_handle_slash(
    core: &AppState,
    session: &Session,
    content: &str,
) -> Result<Option<PostMessageResponse>> {
    let text = content.trim();
    let Some(command) = slash_command(text) else { return Ok(None) };
    let is_send = command == "/send";
    let arguments = text[command.len()..].trim().to_owned();
    let turn = Turn::begin(core, session)?;
    let (core, session, content) = (core.clone(), session.clone(), content.to_owned());
    // Like any other turn, this ends even when the client goes away.
    let task = tokio::spawn(async move {
        let result = async {
            let store = &core.store;
            let user_message =
                store.add_message(&new_id(), &session.id, Role::User, &content).await?;
            let reply = run_slash(&core, &session, is_send, &arguments)
                .await
                .unwrap_or_else(|error| format!("❌ 파일 전송 실패: {error}"));
            chat::command_reply(&core, &session, user_message, &reply).await
        }
        .await;
        turn.finish(&result);
        result
    });
    task.await.map_err(|_| crashed())?.map(Some)
}

async fn run_slash(
    core: &AppState,
    session: &Session,
    is_send: bool,
    arguments: &str,
) -> Result<String> {
    let usage = || AppError::bad_request(USAGE);
    let nodes = core.store.nodes().await?;
    let mention = arguments.strip_prefix('@').ok_or_else(usage)?;
    let (node, paths) = mentioned(&nodes, mention)?;
    let (path, to) = split_paths(paths).ok_or_else(usage)?;
    // The other end is where the chat happens, or else this machine.
    let here = if session.node_id == node.id { &core.local_node_id } else { &session.node_id };
    let (source, target) = if is_send { (here, &node.id) } else { (&node.id, here) };
    let done = start(
        core,
        CreateTransferRequest {
            source_node_id: Some(source.clone()),
            target_node_id: target.clone(),
            source_path: path.to_owned(),
            target_path: to.map(str::to_owned),
            project_id: session.project_id.clone(),
            triggered_by: Some("chat_command".into()),
        },
    )
    .await?;
    let name =
        |id: &str| nodes.iter().find(|n| n.id == id).map_or(id.to_owned(), |n| n.name.clone());
    Ok(format!(
        "✅ 파일을 {}.\n\n- 파일: `{}` ({})\n- 경로: {} → {}\n- 저장 위치: `{}`\n- SHA-256: `{}`",
        if is_send { "보냈습니다" } else { "가져왔습니다" },
        file_name(&done.source_path)?,
        human_size(done.size_bytes.unwrap_or_default()),
        name(source),
        name(target),
        done.target_path,
        done.sha256.unwrap_or_default().get(..12).unwrap_or_default(),
    ))
}

/// The node whose id or name `text` starts with, and the text after it. Names may
/// contain spaces, so the longest match counts; ids go before names.
fn mentioned<'a, 'b>(nodes: &'a [Node], text: &'b str) -> Result<(&'a Node, &'b str)> {
    let after = |name: &str| {
        let found = text.get(..name.len())?.to_lowercase() == name.to_lowercase();
        let rest = &text[found.then_some(name.len())?..];
        (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some(rest)
    };
    let mut found: Vec<_> = nodes
        .iter()
        .flat_map(|n| [(n, &n.id, true), (n, &n.name, false)])
        .filter_map(|(n, name, is_id)| Some(((name.len(), is_id), n, after(name)?)))
        .collect();
    found.sort_by_key(|(rank, ..)| std::cmp::Reverse(*rank));
    match found.as_slice() {
        [] => {
            let wanted = text.split_whitespace().next().unwrap_or_default();
            Err(AppError::bad_request(format!("`@{wanted}` 서버를 찾을 수 없습니다.\n\n{USAGE}")))
        }
        [(a, first, _), (b, second, _), ..] if a == b && first.id != second.id => {
            Err(AppError::bad_request(format!(
                "이름이 `{}`인 서버가 여러 개입니다. ID(`@{}` 또는 `@{}`)를 사용하세요.",
                first.name, first.id, second.id
            )))
        }
        [(_, node, rest), ..] => Ok((node, rest)),
    }
}

/// `<path> [/to <path>]`. Paths may contain spaces, and may be quoted.
fn split_paths(text: &str) -> Option<(&str, Option<&str>)> {
    let (from, to) = match text.trim_end().rsplit_once(" /to ") {
        Some((from, to)) => (from, Some(unquoted(to)?)),
        None if text.trim_end().ends_with(" /to") => return None,
        None => (text, None),
    };
    Some((unquoted(from)?, to))
}

/// `None` when there is nothing in it.
fn unquoted(text: &str) -> Option<&str> {
    let text = text.trim();
    let inner = ['"', '\'', '`']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(text);
    (!inner.trim().is_empty()).then_some(inner)
}

fn human_size(bytes: u64) -> String {
    match bytes as f64 {
        b if b < 1024.0 => format!("{bytes} B"),
        b if b < 1024.0 * 1024.0 => format!("{:.1} KB", b / 1024.0),
        b => format!("{:.1} MB", b / 1024.0 / 1024.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_paths() {
        assert_eq!(split_paths(" a b.txt "), Some(("a b.txt", None)));
        assert_eq!(split_paths(" a /to docs/ "), Some(("a", Some("docs/"))));
        assert_eq!(split_paths(" \"a b\" /to 'c d'"), Some(("a b", Some("c d"))));
        for bad in ["", " ", " a /to", " /to x", " a /to  ", " \"\""] {
            assert_eq!(split_paths(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn slash_nodes() {
        let node = |id: &str, name: &str| -> Node {
            serde_json::from_value(serde_json::json!({
                "id": id, "name": name, "os": "linux", "is_main_host": false,
                "mode": "connected", "accent_color": "#fff", "address": null, "last_seen_at": null,
            }))
            .unwrap()
        };
        let nodes =
            [node("gpu", "GPU"), node("gpu-2", "GPU Box"), node("a", "서버"), node("b", "서버")];
        let find = |text| mentioned(&nodes, text).map(|(n, rest)| (n.id.as_str(), rest)).ok();
        assert_eq!(find("gpu x"), Some(("gpu", " x")));
        assert_eq!(find("Gpu box x"), Some(("gpu-2", " x")));
        assert_eq!(find("gpu-2 x"), Some(("gpu-2", " x")));
        assert_eq!(find("gpu"), Some(("gpu", "")));
        for bad in ["gpus x", "nas x", "서버 x", "", "서"] {
            assert_eq!(find(bad), None, "{bad}");
        }
    }

    #[test]
    fn file_names() {
        assert_eq!(file_name("a/b.txt").unwrap(), "b.txt");
        assert_eq!(file_name("C:\\x\\b c.txt").unwrap(), "b c.txt");
        for bad in ["", "a/", "..", "a/..", "x\0"] {
            assert!(file_name(bad).is_err(), "{bad:?}");
        }
    }
}
