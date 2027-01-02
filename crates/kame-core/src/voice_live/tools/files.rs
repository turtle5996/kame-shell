//! The files of the Live Box.

use super::{find_project, plain_key};
use crate::{
    attachments,
    error::{AppError, Result as CoreResult},
    voice_live::{dialect::ToolCall, LiveContext, PendingLiveImage},
    voice_live_files::{self, NewFile},
    AppState, Core,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use kame_node::ProjectRoot;
use kame_protocol::{DispatchLiveFileRequest, LiveFileDetail, LiveFileItem};

/// What is read of a file in the Live Box, and of the list of them.
pub(in crate::voice_live) const MAX_FILE_TEXT_BYTES: usize = 4000;
const MAX_FILES_BYTES: usize = 6000;
const LISTED_FILES: usize = 20;
const MAX_LIVE_IMAGE_READ_BYTES: usize = 4 * 1024 * 1024;

/// Lists, reads and adds to the files of the Live Box.
pub(super) async fn live_file(
    core: &AppState,
    call: &ToolCall,
    ctx: &LiveContext,
) -> CoreResult<String> {
    let added = |item: LiveFileItem| {
        let text = format!("라이브 박스에 {} 파일을 올렸습니다 (ID {}).", item.name, item.id);
        ctx.shared_files.lock().unwrap().push(item);
        text
    };
    match call.required("action")?.to_lowercase().as_str() {
        "list" => {
            let items = voice_live_files::list(core, LISTED_FILES).await?;
            if items.is_empty() {
                return Ok("라이브 박스가 비어 있습니다.".into());
            }
            let lines: Vec<_> = items.iter().map(describe_file).collect();
            Ok(kame_ai::truncate_middle(lines.join("\n"), MAX_FILES_BYTES))
        }
        "read" => {
            let wanted = call
                .optional("id")
                .or_else(|| call.optional("name"))
                .ok_or_else(|| AppError::bad_request("id or name is required"))?;
            let LiveFileDetail { item, text } = find_file(core, &wanted).await?;
            let about = describe_file(&item);
            if let Some(text) = text {
                return Ok(format!(
                    "{about}\n\n{}",
                    kame_ai::truncate_middle(text, MAX_FILE_TEXT_BYTES)
                ));
            }
            let base_mime = base_mime_type(&item.mime_type);
            if is_inline_live_image(base_mime) {
                let (_, bytes) = voice_live_files::load(core, &item.id).await?;
                if bytes.len() > MAX_LIVE_IMAGE_READ_BYTES {
                    return Err(AppError::bad_request(format!(
                        "이미지 용량이 커서 직접 불러올 수 없습니다 ({about}). 보관함에서 '통화로 보내기'를 누르면 자동 축소해 보낼 수 있습니다."
                    )));
                }
                ctx.pending_images.lock().unwrap().push(PendingLiveImage {
                    mime_type: base_mime.to_owned(),
                    data: STANDARD.encode(&bytes),
                    name: Some(item.name.clone()),
                });
                return Ok(format!(
                    "이미지를 통화 화면으로 불러왔습니다: {about}. 방금 전달된 이미지를 직접 보고 답하세요."
                ));
            }
            if voice_live_files::is_text(base_mime) {
                let (_, bytes) = voice_live_files::load(core, &item.id).await?;
                if !bytes.contains(&0) {
                    let text = String::from_utf8_lossy(&bytes);
                    return Ok(format!(
                        "{about}\n\n{}",
                        kame_ai::truncate_middle(text.into_owned(), MAX_FILE_TEXT_BYTES)
                    ));
                }
            }
            Err(AppError::bad_request(format!(
                "이 파일 형식({})은 통화에서 직접 내용을 열람할 수 없습니다: {about}. 텍스트·마크다운·이미지(PNG/JPEG/WebP) 파일만 직접 확인할 수 있으며, 다른 파일은 보관함의 '프로젝트로 보내기'로 처리할 수 있습니다.",
                item.mime_type
            )))
        }
        "save" => {
            let mut name = call.required("name")?;
            if !name.contains('.') {
                name.push_str(".md");
            }
            call.required("content")?;
            let content = call.arguments["content"].as_str().unwrap_or_default();
            if content.len() > voice_live_files::MAX_TEXT_BYTES {
                return Err(AppError::bad_request("content must not be larger than 512 KB"));
            }
            let new = NewFile {
                name,
                mime_type: call.optional("mime_type").unwrap_or_default(),
                title: call.optional("title"),
                source: "ai",
                ..Default::default()
            };
            if !new.is_text() {
                return Err(AppError::bad_request(
                    "save는 텍스트·마크다운 파일만 만들 수 있습니다. 이미 있는 파일은 share_path로 공유하세요.",
                ));
            }
            voice_live_files::save(core, new, content.as_bytes().to_vec()).await.map(added)
        }
        "share_path" => {
            let path = call.required("path")?;
            let projects = core.store.projects().await?;
            let wanted = call
                .optional("project")
                .or_else(|| ctx.active_project_id.clone())
                .ok_or_else(|| AppError::bad_request("project is required"))?;
            let project = find_project(&projects, Some(&core.local_node_id), &wanted)?;
            let node = core.store.node(&project.node_id).await?;
            if node.id != core.local_node_id {
                return Err(AppError::bad_request(format!(
                    "{} 프로젝트는 다른 노드({})에 있어 파일을 바로 공유할 수 없습니다.",
                    project.name, node.name
                )));
            }
            let root = ProjectRoot::open(&project.root_path)?;
            let bytes = root.read_bytes(&path, attachments::MAX_BYTES as u64).await?;
            let new = NewFile {
                name: path,
                title: call.optional("title"),
                source: "ai",
                project: Some(project.name.clone()),
                node: Some(node.name),
                ..Default::default()
            };
            voice_live_files::save(core, new, bytes).await.map(added)
        }
        "dispatch" => {
            let wanted = call
                .optional("id")
                .or_else(|| call.optional("name"))
                .ok_or_else(|| AppError::bad_request("id or name is required"))?;
            let LiveFileDetail { item, .. } = find_file(core, &wanted).await?;
            let node_id = match call.optional("node") {
                Some(wanted_node) => {
                    let nodes = core.store.nodes().await?;
                    let key = plain_key(&wanted_node);
                    let found = nodes
                        .iter()
                        .find(|n| n.id == wanted_node || n.name.eq_ignore_ascii_case(&wanted_node))
                        .or_else(|| nodes.iter().find(|n| plain_key(&n.name) == key))
                        .ok_or_else(|| AppError::not_found("node", &wanted_node))?;
                    Some(found.id.clone())
                }
                None => None,
            };
            let project_id = match call.optional("project").or_else(|| ctx.active_project_id.clone()) {
                Some(wanted_project) => {
                    let projects = core.store.projects().await?;
                    let project = find_project(&projects, node_id.as_deref(), &wanted_project)?;
                    Some(project.id.clone())
                }
                None => None,
            };
            let res = voice_live_files::dispatch_file(
                core,
                &item.id,
                DispatchLiveFileRequest {
                    node_id,
                    project_id,
                    mode: call.optional("mode"),
                    instruction: call.optional("instruction"),
                },
            )
            .await?;
            Ok(res.message)
        }
        _ => Err(AppError::bad_request(
            "action must be one of: list, read, save, share_path, dispatch",
        )),
    }
}

fn base_mime_type(mime: &str) -> &str {
    mime.split(';').next().unwrap_or("").trim()
}

fn is_inline_live_image(mime: &str) -> bool {
    matches!(mime.to_ascii_lowercase().as_str(), "image/png" | "image/jpeg" | "image/webp")
}

fn describe_file(item: &LiveFileItem) -> String {
    let mut about = vec![
        item.kind.clone(),
        item.mime_type.clone(),
        item.source.clone(),
        size_text(item.size_bytes),
    ];
    about.extend(item.project.as_ref().map(|project| format!("프로젝트 {project}")));
    about.push(format!("ID {}", item.id));
    let title = item.title.as_ref().map(|title| format!(" \"{title}\"")).unwrap_or_default();
    format!("{}{title} ({})", item.name, about.join(", "))
}

fn size_text(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", bytes / 1024),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// By id, or else the newest one with such a name or title.
async fn find_file(core: &Core, wanted: &str) -> CoreResult<LiveFileDetail> {
    if let Ok(found) = voice_live_files::detail(core, wanted).await {
        return Ok(found);
    }
    let items = voice_live_files::list(core, usize::MAX).await?;
    let key = plain_key(wanted);
    let similar = |test: &dyn Fn(&str) -> bool| {
        items.iter().find(|item| {
            test(&plain_key(&item.name))
                || item.title.as_deref().is_some_and(|t| test(&plain_key(t)))
        })
    };
    let found = items
        .iter()
        .find(|item| item.name == wanted)
        .or_else(|| similar(&|name| name == key))
        .or_else(|| similar(&|name| !key.is_empty() && name.contains(&key)))
        .ok_or_else(|| AppError::not_found("live file", wanted))?;
    voice_live_files::detail(core, &found.id).await
}
