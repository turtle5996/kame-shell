use crate::parse::{json_payload, LineBuffer, ParseFn, Turn};
use anyhow::{bail, Context, Result};
use futures::StreamExt;
use kame_protocol::{ChatRequest, Provider, Role, StreamEvent};
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;

pub(crate) const ANTHROPIC_VERSION: &str = "2026-10-21";

/// OpenAI itself, as opposed to a server that speaks the same protocol.
pub(crate) fn is_openai(base_url: &str) -> bool {
    base_url.starts_with("https://api.openai.com/")
}

pub(crate) fn require_key(provider: Provider, key: Option<&str>) -> Result<&str> {
    let variable = match provider {
        Provider::Anthropic => "ANTHROPIC_API_KEY",
        Provider::Google => "GEMINI_API_KEY",
        _ => "OPENAI_API_KEY",
    };
    key.with_context(|| {
        format!("no API key for `{provider}`: save one in the settings or set {variable}")
    })
}

/// The human-readable part of an error response.
pub(crate) fn error_detail(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            let error = &v["error"];
            error["message"].as_str().or(error.as_str()).map(str::to_owned)
        })
        .unwrap_or_else(|| body.chars().take(300).collect())
}

pub(crate) fn client() -> Result<Client> {
    Ok(Client::builder()
        .connect_timeout(Duration::from_secs(10))
        // Idle limit, generous enough for a local model being loaded.
        .read_timeout(Duration::from_secs(300))
        .build()?)
}

/// Sends the request and feeds each streamed JSON line through `parse`.
pub(crate) async fn stream(
    request: RequestBuilder,
    parse: ParseFn,
    tx: &mpsc::Sender<StreamEvent>,
) -> Result<Turn> {
    let response = request.send().await.context("could not reach the AI endpoint")?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        bail!("AI endpoint returned {status}: {}", error_detail(&body));
    }

    let mut turn = Turn::default();
    let mut buffer = LineBuffer::default();
    let mut body = response.bytes_stream();
    while let Some(chunk) = body.next().await {
        for line in buffer.push(&chunk.context("AI stream interrupted")?) {
            handle_line(&line, parse, &mut turn, tx).await?;
        }
    }
    if let Some(line) = buffer.finish() {
        handle_line(&line, parse, &mut turn, tx).await?;
    }
    if !turn.finished {
        bail!("AI stream ended before the reply was complete");
    }
    Ok(turn)
}

pub(crate) async fn handle_line(
    line: &str,
    parse: ParseFn,
    turn: &mut Turn,
    tx: &mpsc::Sender<StreamEvent>,
) -> Result<()> {
    if let Some(value) = json_payload(line) {
        let text = parse(&value, turn)?;
        if !turn.rate_limits.is_empty() {
            let buckets = std::mem::take(&mut turn.rate_limits);
            let _ = tx.send(StreamEvent::RateLimit { buckets }).await;
        }
        if let Some(text) = text {
            turn.reply.push_str(&text);
            let _ = tx.send(StreamEvent::Delta { text }).await;
        }
    }
    Ok(())
}

/// `[{role, content}]` with the system prompt first (OpenAI and Ollama shape).
pub(crate) fn role_messages(req: &ChatRequest) -> Vec<Value> {
    let system = req.system.iter().map(|s| json!({"role": "system", "content": s}));
    let turns = req.messages.iter().map(|m| json!({"role": m.role, "content": m.content}));
    system.chain(turns).collect()
}

pub(crate) fn openai_request(
    client: &Client,
    base_url: &str,
    api_key: Option<&str>,
    req: &ChatRequest,
) -> RequestBuilder {
    let body = json!({
        "model": req.model,
        "messages": role_messages(req),
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    let request = client.post(format!("{base_url}/chat/completions")).json(&body);
    match api_key {
        Some(key) => request.bearer_auth(key),
        None => request,
    }
}

pub(crate) fn is_dialogue(role: Role) -> bool {
    matches!(role, Role::User | Role::Assistant)
}
