//! The user's Google calendar, mail and Drive.

use crate::{
    error::{AppError, Result as CoreResult},
    google,
    voice_live::dialect::ToolCall,
    AppState,
};
use kame_protocol::{GoogleEventChange, GoogleRequest};
use serde_json::Value;

const MAX_GOOGLE_BYTES: usize = 6000;

pub(super) async fn lookup(core: &AppState, call: &ToolCall) -> CoreResult<String> {
    let number = |name: &str| match &call.arguments[name] {
        Value::Number(n) => n.as_u64().and_then(|v| u32::try_from(v).ok()),
        _ => call.optional(name).and_then(|s| s.parse().ok()),
    };
    let request = match call.required("action")?.as_str() {
        "brief" => GoogleRequest::Brief { days: number("days") },
        "events" => GoogleRequest::Events {
            from: call.optional("from"),
            to: call.optional("to"),
            query: call.optional("query"),
        },
        "mail" => GoogleRequest::Mail { query: call.optional("query"), limit: number("limit") },
        "read_mail" => GoogleRequest::ReadMail { id: call.required("id")? },
        "drive" => GoogleRequest::Drive {
            query: call.optional("query"),
            limit: number("limit"),
            folder_id: None,
            page_token: None,
        },
        "read_file" => GoogleRequest::ReadFile { id: call.required("id")? },
        _ => {
            return Err(AppError::bad_request(
                "action must be one of: brief, events, mail, read_mail, drive, read_file",
            ))
        }
    };
    let reply = google::ask(core, request).await?;
    Ok(kame_ai::truncate_middle(reply.text, MAX_GOOGLE_BYTES))
}

pub(super) async fn event(core: &AppState, call: &ToolCall) -> CoreResult<String> {
    let change = GoogleEventChange {
        title: call.optional("title"),
        start: call.optional("start"),
        end: call.optional("end"),
        location: call.optional("location"),
        description: call.optional("description"),
    };
    let calendar = call.optional("calendar");
    let request = match call.required("action")?.as_str() {
        "create" => GoogleRequest::CreateEvent(change),
        "update" => GoogleRequest::UpdateEvent { id: call.required("id")?, calendar, change },
        "delete" => GoogleRequest::DeleteEvent { id: call.required("id")?, calendar },
        _ => return Err(AppError::bad_request("action must be one of: create, update, delete")),
    };
    Ok(google::ask(core, request).await?.text)
}

pub(super) async fn mail(core: &AppState, call: &ToolCall) -> CoreResult<String> {
    let action = call.required("action")?;
    let (starred, unread, archive, trash) = match action.as_str() {
        "empty_trash" => {
            return Ok(google::ask(core, GoogleRequest::EmptyMailTrash).await?.text)
        }
        "trash" => (None, None, None, Some(true)),
        "untrash" => (None, None, None, Some(false)),
        "archive" => (None, None, Some(true), None),
        "unarchive" => (None, None, Some(false), None),
        "star" => (Some(true), None, None, None),
        "unstar" => (Some(false), None, None, None),
        "read" => (None, Some(false), None, None),
        "unread" => (None, Some(true), None, None),
        _ => {
            return Err(AppError::bad_request(
                "action must be one of: trash, untrash, empty_trash, archive, unarchive, star, unstar, read, unread",
            ))
        }
    };
    let ids: Vec<String> = call
        .required("id")?
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    if ids.is_empty() {
        return Err(AppError::bad_request("id is required"));
    }
    let id = String::new();
    let request = GoogleRequest::ModifyMail { id, ids, starred, unread, archive, trash };
    Ok(google::ask(core, request).await?.text)
}
