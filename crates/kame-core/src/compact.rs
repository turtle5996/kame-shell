//! Shortens long conversations: older messages are replaced by a digest of
//! excerpts. No AI is asked, so this is instant and free.

use crate::{
    chat::{self, Turn},
    error::{AppError, Result},
    remote,
    store::{new_id, now},
    AppState, Core, Store,
};
use axum::http::StatusCode;
use kame_protocol::*;
use reqwest::Method;

/// The most recent messages, which are never touched.
const KEEP: usize = 4;
/// Below this, there is too little to gain.
const MIN_MESSAGES: usize = 6;
const MAX_EXCERPT_CHARS: usize = 280;
/// Of all excerpts together, so that compacting again and again stays small.
const MAX_DIGEST_CHARS: usize = 8000;

const TITLE: &str = "[이전 대화 요약]";
const TOO_SHORT: &str = "압축할 이전 대화가 충분하지 않습니다.";

pub async fn run(core: &AppState, session_id: &str) -> Result<CompactResponse> {
    let session = core.store.session(session_id).await?;
    let turn = Turn::begin(core, &session)?;
    let result = compact(core, &session).await;
    turn.finish(&result);
    result
}

/// Handles the message `/compact`. `None` for any other one.
pub async fn maybe_handle_slash(
    core: &AppState,
    session: &Session,
    content: &str,
) -> Result<Option<PostMessageResponse>> {
    if content.trim() != "/compact" {
        return Ok(None);
    }
    let turn = Turn::begin(core, session)?;
    let result = run_slash(core, session, content.trim()).await;
    turn.finish(&result);
    result.map(Some)
}

async fn run_slash(core: &Core, session: &Session, command: &str) -> Result<PostMessageResponse> {
    // Before the command is stored, as it would count as a recent message.
    let done = compact(core, session).await?;
    let reply = match done.summary {
        Some(_) => format!("✅ 이전 메시지 {}개를 요약으로 압축했습니다.", done.removed_messages),
        None => done.message.unwrap_or_default(),
    };
    let user_message = core.store.add_message(&new_id(), &session.id, Role::User, command).await?;
    chat::command_reply(core, session, user_message, &reply).await
}

/// The caller holds the session's [`Turn`].
pub(crate) async fn compact(core: &Core, session: &Session) -> Result<CompactResponse> {
    // The AI of another machine reads the history kept there, not this copy.
    if let Some(id) = core.store.remote_session_id(&session.id).await? {
        if let Some(remote) = remote::of(core, &session.node_id).await? {
            match remote.call(Method::POST, &format!("/sessions/{id}/compact"), None).await {
                // It lost the session, and starts a new one on the next message.
                Err(error) if error.status == StatusCode::NOT_FOUND => {}
                result => drop(result?),
            }
        }
    }
    let messages = core.store.messages(&session.id, i64::MAX).await?;
    if messages.len() < MIN_MESSAGES {
        return Ok(CompactResponse { message: Some(TOO_SHORT.into()), ..Default::default() });
    }
    let older = &messages[..messages.len() - KEEP];
    let summary = digest(older);
    core.store.replace_messages(&session.id, older, &summary).await?;
    Ok(CompactResponse {
        compacted: true,
        message: None,
        removed_messages: older.len(),
        summary: Some(summary),
    })
}

fn digest(messages: &[Message]) -> String {
    let mut lines: Vec<String> = Vec::new();
    for message in messages {
        match message.content.strip_prefix(TITLE) {
            // Excerpts are not shortened a second time.
            Some(earlier) if message.role == Role::System => {
                lines.extend(earlier.lines().filter(|l| l.starts_with("- ")).map(str::to_owned));
            }
            _ => lines.extend(excerpt(message)),
        }
    }
    // The first line is usually what the conversation is about, so it stays.
    let mut budget =
        MAX_DIGEST_CHARS.saturating_sub(lines.first().map_or(0, |l| l.chars().count()));
    let rest = lines.get(1..).unwrap_or_default();
    let fitting = rest.iter().rev().take_while(|line| {
        let left = budget.checked_sub(line.chars().count());
        budget = left.unwrap_or(0);
        left.is_some()
    });
    let omitted = rest.len() - fitting.count();
    let mut text = format!("{TITLE}\n오래된 메시지에서 발췌한 내용입니다.\n");
    for (n, line) in lines.iter().enumerate() {
        if n == 1 && omitted > 0 {
            text.push_str(&format!("\n(중간 {omitted}개 생략)"));
        }
        if n == 0 || n > omitted {
            text.push('\n');
            text.push_str(line);
        }
    }
    text
}

/// One line about a message, or `None` if there is nothing in it.
fn excerpt(message: &Message) -> Option<String> {
    let who = match message.role {
        Role::User => "사용자",
        Role::Assistant => "AI",
        Role::Tool => "도구",
        Role::System => "시스템",
    };
    let mut text = shorten(&message.content);
    if !message.attachments.is_empty() {
        let names: Vec<&str> = message.attachments.iter().map(|a| a.name.as_str()).collect();
        text = format!("{text} (첨부: {})", names.join(", ")).trim_start().to_owned();
    }
    (!text.is_empty()).then(|| format!("- {who}: {text}"))
}

/// On one line, without the middle of a long text, as conclusions come last.
fn shorten(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = text.chars().count();
    if count <= MAX_EXCERPT_CHARS {
        return text;
    }
    let tail = MAX_EXCERPT_CHARS / 3;
    let head: String = text.chars().take(MAX_EXCERPT_CHARS - tail).collect();
    let tail: String = text.chars().skip(count - tail).collect();
    format!("{head} … {tail}")
}

impl Store {
    /// Puts a summary in the place of the oldest messages of a session.
    async fn replace_messages(
        &self,
        session_id: &str,
        older: &[Message],
        summary: &str,
    ) -> Result<()> {
        let Some(last) = older.last() else { return Ok(()) };
        let ids: Vec<&str> = older.iter().map(|m| m.id.as_str()).collect();
        let ids = serde_json::json!(ids).to_string();
        let mut tx = self.db.begin().await?;
        // Messages are ordered by rowid, so the summary takes over the last one.
        // It only needs to reach the upstream Main Host if one of them did not.
        let added = sqlx::query(
            "UPDATE messages SET id = ?1, role = 'system', content = ?2, input_modality = 'text',
                attachments_json = NULL,
                synced_at = iif((SELECT COUNT(*) FROM messages WHERE synced_at IS NULL
                    AND id IN (SELECT value FROM json_each(?3))) = 0, ?4, NULL)
             WHERE id = ?5 AND session_id = ?6",
        )
        .bind(new_id())
        .bind(summary)
        .bind(&ids)
        .bind(now())
        .bind(&last.id)
        .bind(session_id)
        .execute(&mut *tx)
        .await?;
        let removed = sqlx::query(
            "DELETE FROM messages WHERE session_id = ? AND id IN (SELECT value FROM json_each(?))",
        )
        .bind(session_id)
        .bind(&ids)
        .execute(&mut *tx)
        .await?;
        if added.rows_affected() + removed.rows_affected() != older.len() as u64 {
            return Err(AppError::conflict("the conversation changed meanwhile"));
        }
        // An agent CLI would go on with the whole conversation otherwise.
        sqlx::query("UPDATE sessions SET cli_session_id = NULL WHERE id = ?")
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: Role, content: &str) -> Message {
        Message {
            id: new_id(),
            session_id: "s".into(),
            role,
            content: content.into(),
            input_modality: InputModality::Text,
            attachments: Vec::new(),
            created_at: now(),
        }
    }

    #[test]
    fn digests_have_one_line_per_message() {
        let long = format!("시작 {} 끝", "가".repeat(1000));
        let text = digest(&[
            message(Role::User, "첫\n질문"),
            message(Role::Assistant, &long),
            message(Role::User, "  "),
        ]);
        assert!(text.starts_with(TITLE));
        let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("- ")).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "- 사용자: 첫 질문");
        assert!(lines[1].starts_with("- AI: 시작 ") && lines[1].ends_with(" 끝"));
        assert!(lines[1].chars().count() < MAX_EXCERPT_CHARS + 20);

        // A digest of a digest keeps its lines.
        let again = digest(&[message(Role::System, &text), message(Role::User, "다음")]);
        assert_eq!(again, format!("{text}\n- 사용자: 다음"));
    }

    #[test]
    fn digests_are_limited_and_keep_the_first_and_latest_lines() {
        let messages: Vec<Message> =
            (0..200).map(|n| message(Role::User, &format!("{n} {}", "x".repeat(200)))).collect();
        let text = digest(&messages);
        assert!(text.chars().count() < MAX_DIGEST_CHARS + 200);
        assert!(text.contains("- 사용자: 0 x") && text.contains("- 사용자: 199 x"));
        assert!(!text.contains("- 사용자: 1 x") && text.contains("개 생략)"));
        assert_eq!(text.matches("- 사용자").count() + omitted(&text), 200);
    }

    fn omitted(text: &str) -> usize {
        let (_, rest) = text.split_once("(중간 ").unwrap();
        rest.split_once('개').unwrap().0.parse().unwrap()
    }
}
