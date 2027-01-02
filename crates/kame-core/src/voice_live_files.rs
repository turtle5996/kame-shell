//! The Live Box: what was dictated in live calls (`<data_dir>/voice_notes/*.md`)
//! together with the files that the user and the live AI share with each other.
//! The latter are kept in `<data_dir>/voice_files` like attachments: each as
//! `<id>-<name>`, next to `<id>.json` which describes it.

use crate::{
    attachments, chat,
    discord::shorten,
    error::{AppError, Result},
    preview, remote, remote_exec,
    store::{new_id, non_empty, now, timestamp},
    voice_live::voice_session,
    workers, AppState, Core,
};
use axum::{
    extract::{DefaultBodyLimit, Path as UrlPath, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use kame_node::NodeError;
use kame_protocol::*;
use reqwest::Method;
use serde::Deserialize;
use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tokio::sync::broadcast::error::RecvError;

/// Fits the largest file in Base64.
const MAX_BODY: usize = attachments::MAX_BODY;
/// The largest text that is shown, edited or put into a message.
pub(crate) const MAX_TEXT_BYTES: usize = 512 * 1024;
const MAX_LISTED: usize = 200;
/// How much of a text is looked at for its title and preview.
const HEAD_BYTES: u64 = 8 * 1024;
const PREVIEW_CHARS: usize = 120;
const TITLE_CHARS: usize = 200;
const NOTE_PREFIX: &str = "note:";
const MARKDOWN: &str = "text/markdown";
const UNKNOWN_TYPE: &str = "application/octet-stream";
/// How a note says that it has no target.
pub(crate) const UNDECIDED: &str = "지정 안 함";

/// Relative to `/api/v1`.
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/voice/live/files",
            get(list_files).post(upload).layer(DefaultBodyLimit::max(MAX_BODY)),
        )
        .route("/voice/live/files/{id}", get(read_file).put(update).delete(remove))
        .route("/voice/live/files/{id}/download", get(download))
        .route("/voice/live/files/{id}/dispatch", post(dispatch))
}

async fn list_files(State(core): State<AppState>) -> Result<Json<Vec<LiveFileItem>>> {
    Ok(Json(list(&core, MAX_LISTED).await?))
}

async fn upload(
    State(core): State<AppState>,
    Json(body): Json<UploadLiveFile>,
) -> Result<impl IntoResponse> {
    let bytes = STANDARD
        .decode(body.data_base64.trim())
        .map_err(|_| AppError::bad_request("data_base64 is not valid Base64"))?;
    let new = NewFile {
        name: body.name,
        mime_type: body.mime_type,
        title: body.title,
        source: "user",
        ..Default::default()
    };
    Ok((StatusCode::CREATED, Json(save(&core, new, bytes).await?)))
}

async fn read_file(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<LiveFileDetail>> {
    Ok(Json(detail(&core, &id).await?))
}

async fn update(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<UpdateLiveFile>,
) -> Result<Json<LiveFileDetail>> {
    if body.content.len() > MAX_TEXT_BYTES {
        return Err(AppError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("the text must not be larger than {} KB", MAX_TEXT_BYTES / 1024),
        ));
    }
    blocking(&core, move |data| {
        let found = find(data, &id)?;
        // What cannot be shown would be lost.
        if found.detail()?.text.is_none() {
            return Err(AppError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "only text files of up to 512 KB can be edited",
            ));
        }
        let mut part = found.path.clone().into_os_string();
        part.push(format!(".{}.part", new_id()));
        let written = fs::write(&part, &body.content).and_then(|()| fs::rename(&part, &found.path));
        if written.is_err() {
            let _ = fs::remove_file(&part);
        }
        written.map_err(NodeError::Io)?;
        find(data, &id)?.detail()
    })
    .await
    .map(Json)
}

async fn remove(State(core): State<AppState>, UrlPath(id): UrlPath<String>) -> Result<StatusCode> {
    blocking(&core, move |data| {
        let found = find(data, &id)?;
        fs::remove_file(&found.path).map_err(NodeError::Io)?;
        if found.saved.is_some() {
            fs::remove_file(files_dir(data).join(format!("{id}.json"))).map_err(NodeError::Io)?;
        }
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[derive(Deserialize)]
struct DownloadQuery {
    download: Option<String>,
}

async fn download(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<DownloadQuery>,
) -> Result<impl IntoResponse> {
    let (item, bytes) = load(&core, &id).await?;
    let mut disposition = preview::content_disposition(Path::new(&item.name));
    if !preview::is_download(query.download.as_deref()) {
        disposition = disposition.replacen("attachment", "inline", 1);
    }
    let mut mime_type = item.mime_type;
    if mime_type.starts_with("text/") {
        mime_type.push_str("; charset=utf-8");
    }
    let mut headers = HeaderMap::new();
    for (name, value) in [
        (header::CONTENT_TYPE, mime_type.as_str()),
        (header::CONTENT_DISPOSITION, disposition.as_str()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        // The URL may contain the token.
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_str(value).map_err(AppError::internal)?);
    }
    // A page must not run as this server's origin, which has the API. Browsers do
    // not show a PDF in a sandbox.
    if mime_type != "application/pdf" {
        headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
    }
    Ok((headers, bytes))
}

// ---- files ----

fn notes_dir(data: &Path) -> PathBuf {
    data.join("voice_notes")
}

fn files_dir(data: &Path) -> PathBuf {
    data.join("voice_files")
}

/// Runs work on files, given the data directory.
async fn blocking<T: Send + 'static>(
    core: &Core,
    work: impl FnOnce(&Path) -> Result<T> + Send + 'static,
) -> Result<T> {
    let data = core.store.data_dir().to_owned();
    tokio::task::spawn_blocking(move || work(&data)).await.map_err(AppError::internal)?
}

/// A file that is there.
struct Found {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
    /// How it was described when it was saved; `None` for a dictated note.
    saved: Option<LiveFileItem>,
}

impl Found {
    /// `None` unless it is a regular file, and not a link to one either.
    fn at(path: PathBuf, saved: Option<LiveFileItem>) -> Option<Self> {
        let metadata = fs::symlink_metadata(&path).ok().filter(fs::Metadata::is_file)?;
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        Some(Self { path, size: metadata.len(), modified, saved })
    }

    fn item(&self) -> Result<LiveFileItem> {
        let updated_at = timestamp(self.modified.into());
        let is_note = self.saved.is_none();
        let mut item = self.saved.clone().unwrap_or_else(|| {
            let name = self.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            LiveFileItem {
                id: format!("{NOTE_PREFIX}{name}"),
                name,
                title: None,
                kind: "note".into(),
                source: "dictation".into(),
                mime_type: MARKDOWN.into(),
                size_bytes: 0,
                created_at: updated_at.clone(),
                updated_at: String::new(),
                project: None,
                node: None,
                preview: None,
            }
        });
        item.size_bytes = self.size;
        item.updated_at = updated_at;
        if is_text(&item.mime_type) {
            let mut head = Vec::new();
            fs::File::open(&self.path)
                .and_then(|file| file.take(HEAD_BYTES).read_to_end(&mut head))
                .map_err(NodeError::Io)?;
            describe(&mut item, &String::from_utf8_lossy(&head), is_note);
        }
        Ok(item)
    }

    fn detail(&self) -> Result<LiveFileDetail> {
        let item = self.item()?;
        let text = if is_text(&item.mime_type) && self.size <= MAX_TEXT_BYTES as u64 {
            String::from_utf8(fs::read(&self.path).map_err(NodeError::Io)?).ok()
        } else {
            None
        };
        Ok(LiveFileDetail { item, text })
    }
}

/// Fills in what a text says about itself.
fn describe(item: &mut LiveFileItem, text: &str, is_note: bool) {
    let mut lines = text.lines().map(str::trim);
    if item.mime_type != MARKDOWN {
        item.preview = lines.find(|line| !line.is_empty()).map(|l| shorten(l, PREVIEW_CHARS));
        return;
    }
    if item.title.is_none() {
        item.title = text
            .lines()
            .next()
            .and_then(|line| line.trim_start_matches('\u{feff}').strip_prefix("# "))
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(|title| shorten(title, TITLE_CHARS));
    }
    for line in lines {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if is_note {
            let target = |value: &str| {
                Some(value.trim()).filter(|v| !v.is_empty() && *v != UNDECIDED).map(str::to_owned)
            };
            if let Some(started) = line.strip_prefix("- 기록 시작:") {
                let format = "%Y-%m-%d %H:%M:%S %:z";
                if let Ok(at) = chrono::DateTime::parse_from_str(started.trim(), format) {
                    item.created_at = timestamp(at.into());
                }
                continue;
            }
            if let Some(project) = line.strip_prefix("- 대상 프로젝트:") {
                item.project = target(project);
                continue;
            }
            if let Some(node) = line.strip_prefix("- 대상 노드:") {
                item.node = target(node);
                continue;
            }
        }
        let said = if is_note { without_clock(line) } else { line };
        item.preview = Some(shorten(said, PREVIEW_CHARS));
        break;
    }
}

/// What was said in a line of a note, such as `1. [12:34:56] 안녕`.
fn without_clock(line: &str) -> &str {
    line.split_once(". [")
        .filter(|(number, _)| number.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|(_, rest)| rest.split_once("] "))
        .map_or(line, |(_, said)| said)
}

/// Nothing else may become part of a path.
fn is_file_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
}

fn is_note_name(name: &str) -> bool {
    name.len() > ".md".len()
        && name.ends_with(".md")
        && !name.contains("..")
        // A colon would name a drive or a stream on Windows.
        && !name.contains(|c: char| matches!(c, '/' | '\\' | ':') || c.is_control())
}

fn find(data: &Path, id: &str) -> Result<Found> {
    let unknown = || AppError::not_found("live file", id);
    if let Some(name) = id.strip_prefix(NOTE_PREFIX) {
        if !is_note_name(name) {
            return Err(AppError::bad_request("invalid note name"));
        }
        return Found::at(notes_dir(data).join(name), None).ok_or_else(unknown);
    }
    if !is_file_id(id) {
        return Err(unknown());
    }
    let dir = files_dir(data);
    let json = match fs::read(dir.join(format!("{id}.json"))) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(unknown()),
        result => result.map_err(NodeError::Io)?,
    };
    let saved: LiveFileItem = serde_json::from_slice(&json).map_err(|_| unknown())?;
    if saved.id != id || attachments::safe_name(&saved.name) != saved.name {
        return Err(unknown());
    }
    Found::at(dir.join(format!("{id}-{}", saved.name)), Some(saved)).ok_or_else(unknown)
}

/// The names in a directory, which need not exist.
fn names_in(dir: &Path) -> Result<Vec<String>> {
    match fs::read_dir(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        entries => Ok(entries
            .map_err(NodeError::Io)?
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect()),
    }
}

/// The newest ones first.
pub(crate) async fn list(core: &Core, limit: usize) -> Result<Vec<LiveFileItem>> {
    blocking(core, move |data| {
        let notes = names_in(&notes_dir(data))?;
        let notes =
            notes.into_iter().filter(|n| is_note_name(n)).map(|n| format!("{NOTE_PREFIX}{n}"));
        let files = names_in(&files_dir(data))?;
        let files = files.iter().filter_map(|n| n.strip_suffix(".json"));
        let files = files.filter(|id| is_file_id(id)).map(str::to_owned);
        // One that cannot be read, or was deleted meanwhile, does not hide the rest.
        let mut found: Vec<_> = notes.chain(files).filter_map(|id| find(data, &id).ok()).collect();
        found.sort_by_key(|file| std::cmp::Reverse(file.modified));
        Ok(found.iter().filter_map(|file| file.item().ok()).take(limit).collect())
    })
    .await
}

pub(crate) async fn detail(core: &Core, id: &str) -> Result<LiveFileDetail> {
    let id = id.to_owned();
    blocking(core, move |data| find(data, &id)?.detail()).await
}

pub(crate) async fn load(core: &Core, id: &str) -> Result<(LiveFileItem, Vec<u8>)> {
    let id = id.to_owned();
    blocking(core, move |data| {
        let found = find(data, &id)?;
        Ok((found.item()?, fs::read(&found.path).map_err(NodeError::Io)?))
    })
    .await
}

/// A dictated note that was just written.
pub(crate) async fn inspect_note(core: &Core, path: &Path) -> Result<LiveFileItem> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let id = format!("{NOTE_PREFIX}{name}");
    blocking(core, move |data| find(data, &id)?.item()).await
}

#[derive(Default)]
pub(crate) struct NewFile {
    pub name: String,
    /// Guessed if it is empty.
    pub mime_type: String,
    pub title: Option<String>,
    /// `user` or `ai`.
    pub source: &'static str,
    pub project: Option<String>,
    pub node: Option<String>,
}

impl NewFile {
    /// Going by its name and type.
    pub fn is_text(&self) -> bool {
        is_text(&type_of(&self.name, &self.mime_type, b"text"))
    }
}

pub(crate) async fn save(core: &Core, new: NewFile, bytes: Vec<u8>) -> Result<LiveFileItem> {
    if bytes.is_empty() {
        return Err(AppError::bad_request("the file is empty"));
    }
    if bytes.len() > attachments::MAX_BYTES {
        return Err(AppError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("files must not be larger than {} MB", attachments::MAX_BYTES / 1024 / 1024),
        ));
    }
    let name = attachments::safe_name(&new.name);
    let mime_type = type_of(&name, &new.mime_type, &bytes);
    let title = non_empty(new.title)
        .map(|title| shorten(&title.split_whitespace().collect::<Vec<_>>().join(" "), TITLE_CHARS));
    let at = now();
    let item = LiveFileItem {
        id: new_id(),
        title,
        kind: if mime_type == MARKDOWN { "note" } else { "file" }.into(),
        source: new.source.into(),
        size_bytes: bytes.len() as u64,
        created_at: at.clone(),
        updated_at: at,
        project: new.project,
        node: new.node,
        preview: None,
        name,
        mime_type,
    };
    blocking(core, move |data| {
        let dir = files_dir(data);
        fs::create_dir_all(&dir).map_err(NodeError::Io)?;
        let path = dir.join(format!("{}-{}", item.id, item.name));
        fs::write(&path, bytes).map_err(NodeError::Io)?;
        // It is only there once it is described.
        let description = serde_json::json!(item).to_string();
        let described = fs::write(dir.join(format!("{}.json", item.id)), description);
        if described.is_err() {
            let _ = fs::remove_file(&path);
        }
        described.map_err(NodeError::Io)?;
        find(data, &item.id)?.item()
    })
    .await
}

/// The type as given, unless the name or the content tells better: browsers know
/// few kinds of text, and take `.ts` for a video.
fn type_of(name: &str, given: &str, bytes: &[u8]) -> String {
    let given = attachments::clean_type(given);
    let guess = guess_type(name);
    if guess == MARKDOWN || given == "text/x-markdown" {
        return MARKDOWN.into();
    }
    if given == UNKNOWN_TYPE || (is_text(guess) && !is_text(&given)) {
        let is_plain =
            guess == UNKNOWN_TYPE && !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok();
        return if is_plain { "text/plain" } else { guess }.into();
    }
    given
}

fn guess_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "md" | "markdown" => MARKDOWN,
        "txt" | "log" | "rs" | "ts" | "tsx" | "jsx" | "py" | "go" | "java" | "kt" | "swift"
        | "c" | "h" | "cpp" | "sh" | "ps1" | "sql" | "ini" | "conf" | "diff" | "patch" => {
            "text/plain"
        }
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "yaml" | "yml" => "application/yaml",
        "toml" => "application/toml",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        _ => UNKNOWN_TYPE,
    }
}

pub(crate) fn is_text(mime_type: &str) -> bool {
    mime_type.starts_with("text/")
        || mime_type.ends_with("+json")
        || mime_type.ends_with("+xml")
        || [
            "application/json",
            "application/yaml",
            "application/x-yaml",
            "application/toml",
            "application/xml",
            "application/javascript",
            "application/sql",
            "application/x-sh",
        ]
        .contains(&mime_type)
}

// ---- dispatch ----

async fn dispatch(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<DispatchLiveFileRequest>,
) -> Result<Json<DispatchLiveFileResponse>> {
    dispatch_file(&core, &id, body).await.map(Json)
}

pub(crate) async fn dispatch_file(
    core: &AppState,
    id: &str,
    body: DispatchLiveFileRequest,
) -> Result<DispatchLiveFileResponse> {
    let to_worker = match non_empty(body.mode).as_deref() {
        None | Some("chat") => false,
        Some("worker") => true,
        _ => return Err(AppError::bad_request("mode must be chat or worker")),
    };
    let (node, project) =
        target(core, non_empty(body.node_id), non_empty(body.project_id)).await?;
    let LiveFileDetail { item, text } = detail(core, id).await?;
    let instruction = non_empty(body.instruction);

    let mut files = Vec::new();
    let content = match text {
        Some(text) => {
            let path = {
                let id = id.to_owned();
                blocking(core, move |data| Ok(find(data, &id)?.path)).await?
            };
            let place = format!("원본 파일: {}", path.display());
            message(&item, instruction.as_deref(), &place, Some(&text))
        }
        None => {
            let (_, bytes) = load(core, id).await?;
            let file = attachments::save(core, &item.name, &item.mime_type, &bytes).await?;
            let place = if to_worker {
                format!("파일 경로: {}", path_on(core, &node, &file).await?)
            } else {
                files.push(file);
                "파일은 이 메시지에 첨부되어 있습니다.".into()
            };
            message(&item, instruction.as_deref(), &place, None)
        }
    };

    let label = item.title.as_deref().unwrap_or(&item.name);
    let place = match &project {
        Some(project) => format!("{} 프로젝트({})", project.name, node.name),
        None => format!("{} 노드", node.name),
    };
    if to_worker {
        let new = SpawnWorkerRequest {
            title: Some(format!("라이브 박스: {label}")),
            prompt: content,
            node_id: Some(node.id),
            project_id: project.map(|p| p.id),
            ..Default::default()
        };
        let worker = workers::spawn(core, new).await?;
        return Ok(DispatchLiveFileResponse {
            mode: "worker".into(),
            session_id: worker.session_id,
            worker_id: Some(worker.id),
            message: format!("{place}에서 '{label}' 파일로 워커를 시작했습니다."),
        });
    }
    let session = voice_session(core, &node, project.as_ref(), None).await?;
    let session_id = session.id.clone();
    start_chat(core, session.id, content, files).await?;
    Ok(DispatchLiveFileResponse {
        mode: "chat".into(),
        session_id: Some(session_id),
        worker_id: None,
        message: format!("{place} 채팅으로 '{label}' 파일을 보냈습니다."),
    })
}

async fn target(
    core: &Core,
    node_id: Option<String>,
    project_id: Option<String>,
) -> Result<(Node, Option<Project>)> {
    let project = match project_id {
        Some(id) => Some(core.store.project(&id).await?),
        None => None,
    };
    let node_id = match (node_id, &project) {
        (Some(node), Some(project)) if node != project.node_id => {
            return Err(AppError::bad_request("the project is on a different node"));
        }
        (_, Some(project)) => project.node_id.clone(),
        (Some(node), None) => node,
        (None, None) => core.local_node_id.clone(),
    };
    Ok((core.store.node(&node_id).await?, project))
}

/// Where an AI on the node can open the file, which is sent there if need be.
async fn path_on(core: &Core, node: &Node, file: &Attachment) -> Result<String> {
    let Some(remote) = remote::of(core, &node.id).await? else { return Ok(file.path.clone()) };
    let upload = attachments::to_upload(core, file).await?;
    let there: Attachment =
        remote.execute(Method::POST, "/attachments", &upload, remote_exec::UPLOAD_TIMEOUT).await?;
    Ok(there.path)
}

fn message(
    item: &LiveFileItem,
    instruction: Option<&str>,
    place: &str,
    text: Option<&str>,
) -> String {
    let what = if item.source == "dictation" {
        "사용자가 라이브 음성 통화에서 말한 내용을 요약 없이 그대로 받아 적은 메모입니다. 말버릇·반복·음성 \
         인식 오류는 문맥에 맞게 바로잡아 이해하세요."
    } else {
        "사용자가 라이브 박스에서 전달한 파일입니다."
    };
    let request = match instruction {
        Some(instruction) => format!("사용자 지시: {}", instruction.trim()),
        None => {
            "별도 지시가 없으니 내용을 확인해 요청 사항이 있으면 정리한 뒤 수행하고, 없으면 핵심을 \
                 요약해 주세요."
                .into()
        }
    };
    let mut message = format!(
        "[라이브 박스 파일 전달]\n{what}\n{request}\n\n파일 이름: {} ({})\n{place}",
        item.name, item.mime_type
    );
    if let Some(text) = text {
        message.push_str(&format!("\n\n--- 파일 내용 ---\n{text}"));
    }
    message
}

/// Returns once the AI is at work, or with the reason why it could not be asked.
/// Its answer appears in the chat.
async fn start_chat(
    core: &AppState,
    session_id: String,
    content: String,
    files: Vec<Attachment>,
) -> Result<()> {
    let mut events = core.events.subscribe();
    let mut sending = tokio::spawn({
        let (core, session_id) = (core.clone(), session_id.clone());
        async move {
            let sent = chat::send(core, session_id.clone(), content, files).await;
            if let Err(error) = &sent {
                tracing::warn!(%error, session_id, "a live file did not get an answer");
            }
            sent.map(|_| ())
        }
    });
    loop {
        tokio::select! {
            sent = &mut sending => return sent.map_err(AppError::internal)?,
            event = events.recv() => match event {
                Ok(ClientEvent::TurnState { session_id: id, status, .. })
                    if id == session_id && status == "running" => return Ok(()),
                Err(RecvError::Lagged(_)) if chat::busy_info(core, &session_id).is_some() => {
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(text: &str) -> LiveFileItem {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(notes_dir(dir.path())).unwrap();
        fs::write(notes_dir(dir.path()).join("a.md"), text).unwrap();
        find(dir.path(), "note:a.md").unwrap().item().unwrap()
    }

    #[test]
    fn notes_are_parsed() {
        let item = note(
            "# 로그인 수정\n\n- 기록 시작: 2026-12-31 09:00:00 +09:00\n- 대상 프로젝트: kame-shell\n\
             - 대상 노드: 지정 안 함\n\n## 사용자 발화 원문\n\n1. [09:00:05] 버튼을 파랗게\n2. [09:00:09] 끝\n",
        );
        assert_eq!((item.id.as_str(), item.name.as_str()), ("note:a.md", "a.md"));
        assert_eq!((item.kind.as_str(), item.source.as_str()), ("note", "dictation"));
        assert_eq!(item.title.as_deref(), Some("로그인 수정"));
        assert_eq!(item.project.as_deref(), Some("kame-shell"));
        assert_eq!(item.node, None);
        assert_eq!(item.preview.as_deref(), Some("버튼을 파랗게"));
        assert_eq!(item.created_at, "2026-12-31T00:00:00.000Z");

        let edited = note("그냥 글\n# 나중 제목\n");
        assert_eq!((edited.title, edited.preview.as_deref()), (None, Some("그냥 글")));
        assert_eq!(note("").preview, None);
        // Cut in the middle of a character.
        let long = note(&format!("a{}", "가".repeat(10_000)));
        assert_eq!(long.preview.unwrap().chars().count(), PREVIEW_CHARS);
    }

    #[test]
    fn only_plain_names_and_ids_are_looked_up() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(notes_dir(dir.path())).unwrap();
        fs::write(dir.path().join("secret.md"), "x").unwrap();
        let status = |id: &str| find(dir.path(), id).err().unwrap().status;
        for bad in [
            "../secret.md",
            "/etc/passwd",
            "a/b.md",
            "..\\secret.md",
            "a\0.md",
            "C:a.md",
            ".md",
            "a.txt",
            "a.md.part",
            "",
        ] {
            assert_eq!(status(&format!("note:{bad}")), StatusCode::BAD_REQUEST, "{bad:?}");
        }
        for unknown in
            ["note:gone.md", "../secret", "", "x", "00000000-0000-4000-8000-000000000000"]
        {
            assert_eq!(status(unknown), StatusCode::NOT_FOUND, "{unknown:?}");
        }
        #[cfg(unix)]
        {
            let link = notes_dir(dir.path()).join("link.md");
            std::os::unix::fs::symlink(dir.path().join("secret.md"), link).unwrap();
            assert_eq!(status("note:link.md"), StatusCode::NOT_FOUND);
        }
    }

    #[test]
    fn types_are_found_out() {
        for (name, given, bytes, expected) in [
            ("a.md", "", b"x" as &[u8], MARKDOWN),
            ("a.md", "text/plain", b"x", MARKDOWN),
            ("a.ts", "video/mp2t", b"x", "text/plain"),
            ("a.png", "", b"\x89", "image/png"),
            ("a.png", "image/png", b"\x89", "image/png"),
            ("Dockerfile", "", b"FROM x", "text/plain"),
            ("blob", "", b"\0", UNKNOWN_TYPE),
            ("a.csv", "text/csv; charset=utf-8", b"x", "text/csv"),
        ] {
            assert_eq!(type_of(name, given, bytes), expected, "{name} {given}");
        }
    }
}
