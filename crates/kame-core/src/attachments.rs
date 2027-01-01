//! Files sent along with chat messages, kept in `<data_dir>/attachments` so that
//! agent CLIs can open them. Each is stored as `<id>-<name>`, next to `<id>.json`
//! which describes it.

use crate::{
    error::{AppError, Result},
    store::new_id,
    AppState, Core,
};
use axum::{
    extract::{DefaultBodyLimit, Path as UrlPath, State},
    http::{header, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use kame_node::NodeError;
use kame_protocol::{Attachment, UploadAttachment};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tokio::fs;

pub(crate) const MAX_BYTES: usize = 100 * 1024 * 1024;
/// Fits the largest file in Base64.
pub(crate) const MAX_BODY: usize = MAX_BYTES.div_ceil(3) * 4 + 1024 * 1024;
/// More than that is a mistake, and each one costs tokens.
const MAX_PER_MESSAGE: usize = 20;
/// Leaves room for the id, as file systems allow 255 bytes.
const MAX_NAME_BYTES: usize = 150;
const UNKNOWN_TYPE: &str = "application/octet-stream";

/// Relative to `/api/v1`.
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/attachments", post(upload).layer(DefaultBodyLimit::max(MAX_BODY)))
        .route("/attachments/{id}", get(download))
}

async fn upload(
    State(core): State<AppState>,
    Json(body): Json<UploadAttachment>,
) -> Result<impl IntoResponse> {
    let bytes = STANDARD
        .decode(body.data_base64.trim())
        .map_err(|_| AppError::bad_request("data_base64 is not valid Base64"))?;
    Ok((StatusCode::CREATED, Json(save(&core, &body.name, &body.mime_type, &bytes).await?)))
}

async fn download(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
) -> Result<impl IntoResponse> {
    let (attachment, bytes) = load(&core, &id).await?;
    let headers = [
        (header::CONTENT_TYPE, attachment.mime_type),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
    ];
    Ok((headers, bytes))
}

/// The directory as programs should be told about it. It exists afterwards.
pub(crate) async fn dir(core: &Core) -> Result<PathBuf> {
    let dir = core.store.data_dir().join("attachments");
    fs::create_dir_all(&dir).await.map_err(NodeError::Io)?;
    // Without links, as Claude compares real paths. As for an
    // AI's memory, Windows paths are left in their usual form.
    let full = if cfg!(windows) { std::path::absolute(&dir) } else { dir.canonicalize() };
    Ok(full.unwrap_or(dir))
}

pub(crate) async fn save(
    core: &Core,
    name: &str,
    mime_type: &str,
    bytes: &[u8],
) -> Result<Attachment> {
    if bytes.is_empty() {
        return Err(AppError::bad_request("the file is empty"));
    }
    if bytes.len() > MAX_BYTES {
        return Err(AppError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("attachments must not be larger than {} MB", MAX_BYTES / 1024 / 1024),
        ));
    }
    let (id, name) = (new_id(), safe_name(name));
    let dir = dir(core).await?;
    let path = dir.join(format!("{id}-{name}"));
    let attachment = Attachment {
        path: path.to_str().ok_or_else(|| AppError::bad_request("the path is not UTF-8"))?.into(),
        mime_type: clean_type(mime_type),
        size_bytes: bytes.len() as u64,
        name,
        id,
    };
    fs::write(&path, bytes).await.map_err(NodeError::Io)?;
    let description = serde_json::json!(attachment).to_string();
    fs::write(dir.join(format!("{}.json", attachment.id)), description)
        .await
        .map_err(NodeError::Io)?;
    Ok(attachment)
}

async fn find(core: &Core, id: &str) -> Result<Attachment> {
    let unknown = || AppError::not_found("attachment", id);
    // Nothing else may become part of a path.
    let canonical = uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id);
    if !canonical {
        return Err(unknown());
    }
    let dir = dir(core).await?;
    let json = match fs::read(dir.join(format!("{id}.json"))).await {
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(unknown()),
        result => result.map_err(NodeError::Io)?,
    };
    let mut found: Attachment = serde_json::from_slice(&json).map_err(|_| unknown())?;
    // The data directory may have been moved since.
    let path = dir.join(format!("{id}-{}", found.name));
    if !path.is_file() {
        return Err(unknown());
    }
    found.path = path.to_string_lossy().into_owned();
    Ok(found)
}

async fn load(core: &Core, id: &str) -> Result<(Attachment, Vec<u8>)> {
    let found = find(core, id).await?;
    let bytes = fs::read(&found.path).await.map_err(NodeError::Io)?;
    Ok((found, bytes))
}

/// What is stored under the ids. The rest of what a client says about them,
/// above all the path, is not trusted.
pub(crate) async fn resolve(core: &Core, given: &[Attachment]) -> Result<Vec<Attachment>> {
    if given.len() > MAX_PER_MESSAGE {
        let message = format!("a message can have at most {MAX_PER_MESSAGE} attachments");
        return Err(AppError::bad_request(message));
    }
    let mut found = Vec::new();
    for attachment in given {
        found.push(find(core, &attachment.id).await?);
    }
    Ok(found)
}

/// The file in the form another server accepts.
pub(crate) async fn to_upload(core: &Core, attachment: &Attachment) -> Result<UploadAttachment> {
    let (found, bytes) = load(core, &attachment.id).await?;
    Ok(UploadAttachment {
        name: found.name,
        mime_type: found.mime_type,
        data_base64: STANDARD.encode(bytes),
    })
}

/// Tells an AI about the files of a message. `dir` is where it may read them;
/// those elsewhere, or all without it, are only mentioned.
pub(crate) fn prompt_lines(attachments: &[Attachment], dir: Option<&Path>) -> String {
    let line = |a: &Attachment| {
        if dir.is_some() && Path::new(&a.path).parent() == dir {
            format!("[Attached file: {} ({})]", a.path, a.mime_type)
        } else {
            format!("[Attached file that you cannot open: {} ({})]", a.name, a.mime_type)
        }
    };
    attachments.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// A file name that is valid everywhere and cannot be mistaken for anything else
/// in a path or a prompt. Keeps letters of all languages, and the extension.
pub(crate) fn safe_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    let name: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    // Windows drops dots at the end.
    let name = name.trim_matches('.');
    if name.is_empty() {
        return "file".into();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if extension.len() <= 16 => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    let mut end = stem.len().min(MAX_NAME_BYTES - extension.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{extension}", &stem[..end])
}

/// `type/subtype` without parameters.
pub(crate) fn clean_type(mime_type: &str) -> String {
    let plain = mime_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    let token = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
    };
    let valid = plain.len() <= 127
        && plain.split_once('/').is_some_and(|(kind, subtype)| token(kind) && token(subtype));
    if valid {
        plain
    } else {
        UNKNOWN_TYPE.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe() {
        for (given, safe) in [
            ("photo.png", "photo.png"),
            ("../../etc/passwd", "passwd"),
            ("C:\\x\\내 사진 (1).png", "내_사진__1_.png"),
            ("a]\n[b.txt", "a___b.txt"),
            ("..", "file"),
            ("", "file"),
        ] {
            assert_eq!(safe_name(given), safe);
            assert_eq!(safe_name(safe), safe);
        }
        let long = safe_name(&format!("{}.png", "가".repeat(200)));
        assert!(long.len() <= MAX_NAME_BYTES && long.ends_with("가.png"), "{long}");
        assert_eq!(safe_name(&long), long);
    }

    #[test]
    fn types_are_plain() {
        assert_eq!(clean_type("text/Plain; charset=utf-8"), "text/plain");
        assert_eq!(clean_type("image/svg+xml"), "image/svg+xml");
        for bad in ["", "image", "image/", "a/b c", "a/b\r\nX: y", "a/b/c"] {
            assert_eq!(clean_type(bad), UNKNOWN_TYPE, "{bad:?}");
        }
    }
}
