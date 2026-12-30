//! Wire-format parsing. Each backend streams one JSON object per line (SSE
//! `data:` lines or NDJSON), so a format is just a function over one object.

use anyhow::{bail, Result};
use kame_protocol::{BackendType, Provider, QuotaBucket, TokenUsageRecord};
use serde_json::Value;

/// State accumulated over one assistant turn.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Turn {
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub model: Option<String>,
    /// Cost stated by the backend itself, preferred over our estimate.
    pub reported_cost: Option<f64>,
    /// The backend signalled a normal end; without it the reply was cut off.
    pub finished: bool,
    /// What was returned so far. Kept by the caller of the [`ParseFn`].
    pub reply: String,
    /// The step whose text was streamed last (`agy`).
    pub step: Option<i64>,
    /// Reported along the way, but possibly recovered from.
    pub last_error: Option<String>,
    /// Tools the CLI was not allowed to use.
    pub denied: Vec<String>,
    /// What the tool that failed last was asked to do (`agy`).
    pub failed_call: Option<String>,
    /// Limits reported by the last line, until they are passed on (`claude`, `codex`).
    pub rate_limits: Vec<QuotaBucket>,
    /// The session in which the CLI keeps the conversation (`claude`).
    pub cli_session_id: Option<String>,
    /// Tokens of the prompt of the latest step (`claude`).
    pub context: Option<i64>,
}

impl Turn {
    /// Something readable was returned.
    pub fn has_text(&self) -> bool {
        !is_blank(&self.reply)
    }

    /// What is left of the final text, as CLIs repeat there what they streamed.
    fn unseen(&self, whole: &Value) -> Option<String> {
        let whole = whole.as_str().filter(|w| !is_blank(w))?;
        if !self.has_text() {
            return Some(whole.to_owned());
        }
        // Paragraphs are separated differently here and there.
        let squash = |text: &str| text.chars().filter(|c| !is_invisible(*c)).collect::<String>();
        if squash(&self.reply).contains(&squash(whole)) {
            return None;
        }
        Some(match whole.trim_start().strip_prefix(self.reply.trim()) {
            Some(rest) => rest.to_owned(),
            None => format!("\n\n{whole}"),
        })
    }

    fn deny(&mut self, tool: Option<String>) {
        let tool = tool.unwrap_or_else(|| "a tool".into());
        if !self.denied.contains(&tool) {
            self.denied.push(tool);
        }
    }

    pub fn into_record(
        self,
        backend_type: BackendType,
        provider: Provider,
        requested_model: &str,
        price: impl FnOnce(&str, &Turn) -> f64,
    ) -> TokenUsageRecord {
        let model = match &self.model {
            Some(m) => m.clone(),
            None if requested_model.is_empty() => "default".to_owned(),
            None => requested_model.to_owned(),
        };
        let cost = match backend_type {
            BackendType::Local => 0.0,
            _ => self.reported_cost.unwrap_or_else(|| price(&model, &self)),
        };
        TokenUsageRecord {
            backend_type,
            provider,
            model,
            input_tokens: self.input,
            output_tokens: self.output,
            cache_read_tokens: self.cache_read,
            cache_write_tokens: self.cache_write,
            estimated_cost_usd: cost,
        }
    }
}

/// Consumes one object, updates the turn and returns any new reply text.
pub(crate) type ParseFn = fn(&Value, &mut Turn) -> Result<Option<String>>;

/// Splits a byte stream into lines without breaking multi-byte characters.
#[derive(Default)]
pub(crate) struct LineBuffer(Vec<u8>);

impl LineBuffer {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.0.extend_from_slice(bytes);
        let Some(end) = self.0.iter().rposition(|b| *b == b'\n') else {
            return Vec::new();
        };
        let complete: Vec<u8> = self.0.drain(..=end).collect();
        String::from_utf8_lossy(&complete).lines().map(str::to_owned).collect()
    }

    pub fn finish(self) -> Option<String> {
        (!self.0.is_empty()).then(|| String::from_utf8_lossy(&self.0).into_owned())
    }
}

/// Extracts the JSON object of an SSE or NDJSON line; other lines are noise.
pub(crate) fn json_payload(line: &str) -> Option<Value> {
    let line = line.trim();
    let body = line.strip_prefix("data:").unwrap_or(line).trim_start();
    body.starts_with('{').then(|| serde_json::from_str(body).ok())?
}

fn is_invisible(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}')
}

/// Whether a reply has nothing to read. Models that have nothing to say may
/// answer with a line break or a zero-width space.
pub fn is_blank(text: &str) -> bool {
    text.chars().all(is_invisible)
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

fn error_text(v: &Value) -> String {
    text(&v["message"]).or_else(|| text(v)).unwrap_or_else(|| v.to_string())
}

fn anthropic_usage(usage: &Value, turn: &mut Turn) {
    // Counts are cumulative; `message_delta` may repeat only some of them.
    for (key, slot) in [
        ("input_tokens", &mut turn.input),
        ("output_tokens", &mut turn.output),
        ("cache_read_input_tokens", &mut turn.cache_read),
        ("cache_creation_input_tokens", &mut turn.cache_write),
    ] {
        if let Some(n) = usage[key].as_i64() {
            *slot = n;
        }
    }
}

pub(crate) fn anthropic(v: &Value, turn: &mut Turn) -> Result<Option<String>> {
    match v["type"].as_str() {
        Some("message_start") => {
            turn.model = text(&v["message"]["model"]);
            anthropic_usage(&v["message"]["usage"], turn);
        }
        Some("content_block_delta") => return Ok(text(&v["delta"]["text"])),
        Some("message_delta") => {
            anthropic_usage(&v["usage"], turn);
            if v["delta"]["stop_reason"] == "refusal" {
                bail!("the model declined this request");
            }
        }
        Some("message_stop") => turn.finished = true,
        Some("error") => bail!("Anthropic API: {}", error_text(&v["error"])),
        _ => {}
    }
    Ok(None)
}

pub(crate) fn openai(v: &Value, turn: &mut Turn) -> Result<Option<String>> {
    if !v["error"].is_null() {
        bail!("API error: {}", error_text(&v["error"]));
    }
    if let Some(model) = text(&v["model"]) {
        turn.model = Some(model);
    }
    let usage = &v["usage"];
    if usage.is_object() {
        turn.cache_read = int(&usage["prompt_tokens_details"]["cached_tokens"]);
        turn.input = (int(&usage["prompt_tokens"]) - turn.cache_read).max(0);
        turn.output = int(&usage["completion_tokens"]);
    }
    let choice = &v["choices"][0];
    turn.finished |= choice["finish_reason"].is_string();
    Ok(text(&choice["delta"]["content"]))
}

pub(crate) fn gemini(v: &Value, turn: &mut Turn) -> Result<Option<String>> {
    if !v["error"].is_null() {
        bail!("Gemini API: {}", error_text(&v["error"]));
    }
    if let Some(reason) = v["promptFeedback"]["blockReason"].as_str() {
        bail!("Gemini blocked the prompt: {reason}");
    }
    if let Some(model) = text(&v["modelVersion"]) {
        turn.model = Some(model);
    }
    let usage = &v["usageMetadata"];
    if usage.is_object() {
        turn.cache_read = int(&usage["cachedContentTokenCount"]);
        turn.input = (int(&usage["promptTokenCount"]) - turn.cache_read).max(0);
        // Thinking tokens are billed as output but reported separately.
        turn.output = int(&usage["candidatesTokenCount"]) + int(&usage["thoughtsTokenCount"]);
    }
    let candidate = &v["candidates"][0];
    turn.finished |= candidate["finishReason"].is_string();
    let reply: String = candidate["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["thought"] != true)
        .filter_map(|p| p["text"].as_str())
        .collect();
    Ok((!reply.is_empty()).then_some(reply))
}

pub(crate) fn ollama(v: &Value, turn: &mut Turn) -> Result<Option<String>> {
    if !v["error"].is_null() {
        bail!("Ollama: {}", error_text(&v["error"]));
    }
    if v["done"] == true {
        turn.input = int(&v["prompt_eval_count"]);
        turn.output = int(&v["eval_count"]);
        turn.finished = true;
    }
    Ok(text(&v["message"]["content"]))
}

/// `claude -p --output-format stream-json --verbose --include-partial-messages`
pub(crate) fn claude_cli(v: &Value, turn: &mut Turn) -> Result<Option<String>> {
    match v["type"].as_str() {
        // Sub-agent output carries a parent id and is not part of the reply.
        Some("stream_event") if v["parent_tool_use_id"].is_null() => {
            let event = &v["event"];
            match event["type"].as_str() {
                Some("message_start") => {
                    turn.model = text(&event["message"]["model"]);
                    let usage = &event["message"]["usage"];
                    if usage.is_object() {
                        turn.context = Some(
                            int(&usage["input_tokens"])
                                + int(&usage["cache_read_input_tokens"])
                                + int(&usage["cache_creation_input_tokens"]),
                        );
                    }
                }
                // Separate the text around tool calls into paragraphs.
                Some("content_block_start")
                    if event["content_block"]["type"] == "text" && turn.has_text() =>
                {
                    return Ok(Some("\n\n".into()));
                }
                Some("content_block_delta") => {
                    return Ok(text(&event["delta"]["text"]));
                }
                _ => {}
            }
        }
        Some("system") if v["subtype"] == "init" => {
            turn.cli_session_id = text(&v["session_id"]);
        }
        Some("rate_limit_event") => {
            turn.rate_limits = crate::quota::claude_limits(&v["rate_limit_info"]);
        }
        Some("result") => {
            if v["is_error"] == true {
                let detail = text(&v["result"])
                    .or_else(|| text(&v["errors"][0]))
                    .or_else(|| text(&v["subtype"]));
                bail!("claude CLI: {}", detail.unwrap_or_else(|| "unknown error".into()));
            }
            if let Some(id) = text(&v["session_id"]) {
                turn.cli_session_id = Some(id);
            }
            anthropic_usage(&v["usage"], turn);
            turn.reported_cost = v["total_cost_usd"].as_f64();
            turn.finished = true;
            for denial in v["permission_denials"].as_array().into_iter().flatten() {
                turn.deny(text(&denial["tool_name"]));
            }
            // Older CLIs emit no partial messages, only this final text.
            return Ok(turn.unseen(&v["result"]));
        }
        _ => {}
    }
    Ok(None)
}

/// `gemini --output-format stream-json`
pub(crate) fn gemini_cli(v: &Value, turn: &mut Turn) -> Result<Option<String>> {
    match v["type"].as_str() {
        Some("init") => turn.model = text(&v["model"]),
        Some("message") if v["role"] == "assistant" => return Ok(text(&v["content"])),
        Some("tool_result") if v["status"] == "error" => {
            let kind = v["error"]["type"].as_str().unwrap_or_default();
            let message = v["error"]["message"].as_str().unwrap_or_default();
            let lower = message.to_ascii_lowercase();
            if kind == "TOOL_NOT_ALLOWED"
                || lower.contains("denied")
                || lower.contains("policy")
                || lower.contains("approval")
                || lower.contains("permission")
            {
                turn.deny(text(&v["tool_name"]).or_else(|| text(&v["tool_id"])));
            }
        }
        Some("result") => {
            if v["status"] == "error" {
                bail!("gemini CLI: {}", error_text(&v["error"]));
            }
            let stats = &v["stats"];
            turn.cache_read = int(&stats["cached"]);
            turn.input = (int(&stats["input_tokens"]) - turn.cache_read).max(0);
            turn.output = int(&stats["output_tokens"]);
            turn.finished = true;
        }
        _ => {}
    }
    Ok(None)
}

/// `codex exec --json`, both the current events and the older `{"id", "msg"}` ones.
pub(crate) fn codex_cli(v: &Value, turn: &mut Turn) -> Result<Option<String>> {
    let legacy = v["msg"].is_object();
    let event = if legacy { &v["msg"] } else { v };
    if event["rate_limits"].is_object() {
        turn.rate_limits = crate::quota::codex_limits(&event["rate_limits"]);
    }
    let usage = match event["type"].as_str() {
        Some("item.completed") if v["item"]["type"] == "agent_message" => {
            return Ok(codex_reply(&v["item"]["text"], turn));
        }
        Some("agent_message") if legacy => return Ok(codex_reply(&event["message"], turn)),
        Some("turn.completed") => {
            turn.finished = true;
            &v["usage"]
        }
        // Cumulative for the whole run.
        Some("token_count") if legacy => match &event["info"]["total_token_usage"] {
            Value::Null => event,
            total => total,
        },
        Some("task_complete") if legacy => {
            turn.finished = true;
            return Ok(turn.unseen(&event["last_agent_message"]));
        }
        Some("turn.failed") => bail!("codex CLI: {}", error_text(&v["error"])),
        // Also sent for reconnects, after which the turn carries on.
        Some("error") => {
            turn.last_error = Some(error_text(event));
            return Ok(None);
        }
        _ => return Ok(None),
    };
    if usage["input_tokens"].is_i64() {
        turn.cache_read = int(&usage["cached_input_tokens"]);
        turn.input = (int(&usage["input_tokens"]) - turn.cache_read).max(0);
        turn.output = int(&usage["output_tokens"]);
    }
    Ok(None)
}

/// `agy --output-format stream-json`
pub(crate) fn agy_cli(v: &Value, turn: &mut Turn) -> Result<Option<String>> {
    match v["event"].as_str() {
        Some("step_update") => {
            let update = &v["step_update"];
            if update["step_type"] == "tool" && update["state"] == "ERROR" {
                let given = update["tool_info"]["parameters"].as_object();
                turn.failed_call = given.and_then(|p| p.values().find_map(text));
            }
            if update["step_type"] != "agent_response" {
                return Ok(None);
            }
            let Some(delta) = text(&update["text_delta"]) else { return Ok(None) };
            // Separate the text around tool calls into paragraphs.
            let step = update["step_index"].as_i64();
            let separator = if turn.has_text() && turn.step != step { "\n\n" } else { "" };
            turn.step = step;
            Ok(Some(format!("{separator}{delta}")))
        }
        Some("result") => {
            let result = &v["result"];
            if result["status"] != "SUCCESS" {
                let detail = text(&result["error"]).or_else(|| text(&result["status"]));
                bail!("agy CLI: {}", detail.unwrap_or_else(|| "unknown error".into()));
            }
            let usage = &result["usage"];
            // Thinking is part of the output; the total tells what input includes.
            turn.output = int(&usage["output_tokens"]);
            turn.cache_read = int(&usage["cache_read_tokens"]);
            turn.input = (int(&usage["total_tokens"]) - turn.output - turn.cache_read).max(0);
            turn.finished = true;
            // A refused tool ends the run right there, still as a "SUCCESS".
            for denied in result["denied_actions"].as_array().into_iter().flatten() {
                turn.deny(text(&denied["display_name"]).or_else(|| text(&denied["action"])));
            }
            Ok(turn.unseen(&result["response"]))
        }
        _ => Ok(None),
    }
}

/// `opencode run --format json`
pub(crate) fn opencode_cli(v: &Value, turn: &mut Turn) -> Result<Option<String>> {
    let part = &v["part"];
    match v["type"].as_str() {
        Some("text") => return Ok(codex_reply(&part["text"], turn)),
        // One per model call, so a turn with tools has several.
        Some("step_finish") => {
            let tokens = &part["tokens"];
            turn.input += int(&tokens["input"]);
            turn.output += int(&tokens["output"]) + int(&tokens["reasoning"]);
            turn.cache_read += int(&tokens["cache"]["read"]);
            turn.cache_write += int(&tokens["cache"]["write"]);
            if let Some(cost) = part["cost"].as_f64() {
                *turn.reported_cost.get_or_insert(0.0) += cost;
            }
            turn.finished = part["reason"] != "tool-calls";
        }
        Some("error") => {
            let error = &v["error"];
            let detail = text(&error["data"]["message"]).unwrap_or_else(|| error_text(error));
            bail!("opencode CLI: {detail}");
        }
        _ => {}
    }
    Ok(None)
}

/// Messages arrive whole; several in one turn become paragraphs.
fn codex_reply(message: &Value, turn: &Turn) -> Option<String> {
    let reply = text(message)?;
    let separator = if turn.has_text() { "\n\n" } else { "" };
    Some(format!("{separator}{reply}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(parse: ParseFn, lines: &str) -> Result<(String, Turn)> {
        let mut turn = Turn::default();
        for v in lines.lines().filter_map(json_payload) {
            let text = parse(&v, &mut turn)?;
            turn.reply.extend(text);
        }
        Ok((turn.reply.clone(), turn))
    }

    fn counts(t: &Turn) -> (i64, i64, i64, i64) {
        (t.input, t.output, t.cache_read, t.cache_write)
    }

    #[test]
    fn line_buffer_keeps_split_utf8_intact() {
        let bytes = "안녕\n하".as_bytes();
        let mut buf = LineBuffer::default();
        assert!(buf.push(&bytes[..4]).is_empty());
        assert_eq!(buf.push(&bytes[4..]), ["안녕"]);
        assert_eq!(buf.finish().as_deref(), Some("하"));
    }

    #[test]
    fn anthropic_sse() {
        let (reply, turn) = run(anthropic, r#"
event: message_start
data: {"type":"message_start","message":{"model":"claude-opus-5-5","usage":{"input_tokens":10,"cache_read_input_tokens":3,"cache_creation_input_tokens":4,"output_tokens":1}}}
data: {"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"hmm"}}
data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"Hel"}}
data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"lo"}}
data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":12}}
data: {"type":"message_stop"}"#).unwrap();
        assert_eq!(reply, "Hello");
        assert_eq!(counts(&turn), (10, 12, 3, 4));
        assert!(turn.finished);
    }

    #[test]
    fn anthropic_errors_and_refusals_fail_the_turn() {
        let overloaded =
            r#"data: {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
        assert!(run(anthropic, overloaded).unwrap_err().to_string().contains("Overloaded"));
        let refusal =
            r#"data: {"type":"message_delta","delta":{"stop_reason":"refusal"},"usage":{}}"#;
        assert!(run(anthropic, refusal).is_err());
    }

    #[test]
    fn openai_sse() {
        let (reply, turn) = run(openai, r#"
data: {"model":"gpt-5","choices":[{"delta":{"content":"Hi"},"finish_reason":null}],"usage":null}
data: {"model":"gpt-5","choices":[{"delta":{},"finish_reason":"stop"}]}
data: {"model":"gpt-5","choices":[],"usage":{"prompt_tokens":20,"completion_tokens":5,"prompt_tokens_details":{"cached_tokens":8}}}
data: [DONE]"#).unwrap();
        assert_eq!(reply, "Hi");
        assert_eq!(counts(&turn), (12, 5, 8, 0));
        assert!(turn.finished);
    }

    #[test]
    fn gemini_sse_skips_thoughts() {
        let (reply, turn) = run(gemini, r#"
data: {"candidates":[{"content":{"parts":[{"text":"plan","thought":true},{"text":"Hi"}]}}]}
data: {"candidates":[{"content":{"parts":[{"text":"!"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":9,"candidatesTokenCount":2,"thoughtsTokenCount":5}}"#).unwrap();
        assert_eq!(reply, "Hi!");
        assert_eq!(counts(&turn), (9, 7, 0, 0));
    }

    #[test]
    fn ollama_ndjson_is_free() {
        let (reply, turn) = run(ollama, r#"
{"model":"qwen3","message":{"role":"assistant","content":"Hi"},"done":false}
{"model":"qwen3","message":{"role":"assistant","content":""},"done":true,"prompt_eval_count":7,"eval_count":3}"#).unwrap();
        assert_eq!(reply, "Hi");
        let record = turn.into_record(BackendType::Local, Provider::Ollama, "qwen3", |_, _| 9.9);
        assert_eq!((record.input_tokens, record.output_tokens), (7, 3));
        assert_eq!(record.estimated_cost_usd, 0.0);
    }

    #[test]
    fn claude_cli_stream_json() {
        let (reply, turn) = run(claude_cli, r#"
{"type":"system","subtype":"init","model":"claude-haiku-5-5"}
{"type":"stream_event","event":{"type":"message_start","message":{"model":"claude-haiku-5-5"}},"parent_tool_use_id":null}
{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}},"parent_tool_use_id":null}
{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}},"parent_tool_use_id":null}
{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"nested"}},"parent_tool_use_id":"toolu_1"}
{"type":"assistant","message":{"content":[{"type":"text","text":"hi"}]}}
{"type":"result","subtype":"success","is_error":false,"result":"hi","total_cost_usd":0.0027,"usage":{"input_tokens":2,"cache_creation_input_tokens":12798,"cache_read_input_tokens":9673,"output_tokens":4}}"#).unwrap();
        assert_eq!(reply, "hi");
        assert_eq!(counts(&turn), (2, 4, 9673, 12798));
        assert_eq!(turn.reported_cost, Some(0.0027));
    }

    #[test]
    fn claude_cli_context_is_the_prompt_of_the_last_main_step() {
        let (_, turn) = run(claude_cli, r#"
{"type":"stream_event","event":{"type":"message_start","message":{"usage":{"input_tokens":5,"cache_read_input_tokens":100,"cache_creation_input_tokens":10}}},"parent_tool_use_id":null}
{"type":"stream_event","event":{"type":"message_start","message":{"usage":{"input_tokens":3,"cache_read_input_tokens":200,"cache_creation_input_tokens":20}}},"parent_tool_use_id":null}
{"type":"stream_event","event":{"type":"message_start","message":{"usage":{"input_tokens":9,"cache_read_input_tokens":9000}}},"parent_tool_use_id":"toolu_1"}
{"type":"result","result":"hi","usage":{"input_tokens":8,"cache_read_input_tokens":300,"output_tokens":4}}"#).unwrap();
        assert_eq!(turn.context, Some(223));
    }

    #[test]
    fn claude_cli_tells_its_session() {
        let init = r#"{"type":"system","subtype":"init","session_id":"s-1"}"#;
        let result = r#"{"type":"result","result":"hi","session_id":"s-2"}"#;
        let without = r#"{"type":"result","result":"hi"}"#;
        let other = r#"{"type":"system","subtype":"status","session_id":"s-3"}"#;
        for (lines, expected) in [
            (vec![init, without], Some("s-1")),
            (vec![result], Some("s-2")),
            (vec![init, result], Some("s-2")),
            (vec![other, without], None),
        ] {
            let (_, turn) = run(claude_cli, &lines.join("\n")).unwrap();
            assert_eq!(turn.cli_session_id.as_deref(), expected, "{lines:?}");
        }
    }

    #[tokio::test]
    async fn claude_cli_rate_limits_are_passed_on() {
        let line = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"five_hour","unifiedWindows":{"five_hour":{"utilization":0.25,"resetsAt":1797412800},"seven_day":{"utilization":0.4,"resetsAt":1797598800}}}}"#;
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let mut turn = Turn::default();
        crate::http::handle_line(line, claude_cli, &mut turn, &tx).await.unwrap();
        crate::http::handle_line("{}", claude_cli, &mut turn, &tx).await.unwrap();
        drop(tx);
        let Some(kame_protocol::StreamEvent::RateLimit { buckets }) = rx.recv().await else {
            panic!("no rate limit");
        };
        let used: Vec<f64> = buckets.iter().map(|b| b.used_percent).collect();
        assert_eq!(used, [25.0, 40.0]);
        assert!(rx.recv().await.is_none() && !turn.has_text());
    }

    #[test]
    fn codex_cli_rate_limits() {
        for line in [
            r#"{"id":"0","msg":{"type":"token_count","info":null,"rate_limits":{"primary":{"used_percent":25.0,"window_minutes":299,"resets_at":1797412800},"secondary":{"used_percent":40.0,"window_minutes":10079,"resets_at":1797598800}}}}"#,
            r#"{"type":"token_count","rate_limits":{"primary":{"used_percent":25.0,"resets_at":1797412800},"secondary":{"used_percent":40.0,"resets_at":1797598800}}}"#,
        ] {
            let (_, turn) = run(codex_cli, line).unwrap();
            let left: Vec<f64> = turn.rate_limits.iter().map(|b| b.remaining_percent).collect();
            assert_eq!(left, [75.0, 60.0]);
            assert_eq!(turn.rate_limits[0].reset_at.as_deref(), Some("2026-12-16T09:20:00Z"));
        }
    }

    #[test]
    fn claude_cli_without_partials_and_with_errors() {
        let (reply, _) =
            run(claude_cli, r#"{"type":"result","is_error":false,"result":"whole"}"#).unwrap();
        assert_eq!(reply, "whole");
        let err = run(claude_cli, r#"{"type":"result","is_error":true,"result":"Not logged in"}"#);
        assert!(err.unwrap_err().to_string().contains("Not logged in"));
    }

    #[test]
    fn gemini_and_codex_cli_stream_json() {
        let (reply, turn) = run(gemini_cli, r#"
Loaded cached credentials.
{"type":"init","session_id":"x","model":"gemini-2.5-pro"}
{"type":"message","role":"user","content":"q"}
{"type":"message","role":"assistant","content":"Hi","delta":true}
{"type":"result","status":"success","stats":{"total_tokens":12,"input_tokens":10,"output_tokens":2}}"#).unwrap();
        assert_eq!((reply.as_str(), counts(&turn)), ("Hi", (10, 2, 0, 0)));

        let (reply, turn) = run(
            codex_cli,
            r#"
{"type":"item.completed","item":{"type":"reasoning","text":"..."}}
{"type":"item.completed","item":{"type":"agent_message","text":"Hi"}}
{"type":"turn.completed","usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2}}"#,
        )
        .unwrap();
        assert_eq!((reply.as_str(), counts(&turn)), ("Hi", (6, 2, 4, 0)));
    }

    #[test]
    fn agy_cli_stream_json() {
        let (reply, turn) = run(agy_cli, r#"
{"event":"init","conversation_id":"c","init":{"cwd":"/tmp"}}
{"event":"step_update","step_update":{"step_index":0,"state":"DONE","step_type":"user_input"}}
{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"Look"}}
{"event":"step_update","step_update":{"step_index":1,"state":"DONE","step_type":"agent_response","text_delta":"ing."}}
{"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"tool_call","text_delta":"ls"}}
{"event":"step_update","step_update":{"step_index":3,"state":"DONE","step_type":"agent_response","text_delta":"Done."}}
{"event":"result","result":{"status":"SUCCESS","response":"Done.","usage":{"input_tokens":100,"output_tokens":24,"thinking_tokens":22,"cache_read_tokens":40,"total_tokens":124}}}"#).unwrap();
        assert_eq!(reply, "Looking.\n\nDone.");
        assert_eq!(counts(&turn), (60, 24, 40, 0));
        assert!(turn.finished);

        let failed = r#"{"event":"result","result":{"status":"ERROR","error":"not logged in"}}"#;
        assert!(run(agy_cli, failed).unwrap_err().to_string().contains("not logged in"));
    }

    /// Recorded from agy 1.5.31, without the list of tools and the ids.
    #[test]
    fn agy_cli_real_output() {
        let (reply, turn) = run(agy_cli, r#"
{"event":"init","conversation_id":"e7526e8b","init":{"cwd":"/tmp","tools":["run_command"],"permission_mode":"request-review"}}
{"event":"step_update","step_update":{"conversation_id":"e7526e8b","step_index":0,"state":"DONE","step_type":"user_input"}}
{"event":"step_update","step_update":{"conversation_id":"e7526e8b","step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"Hi! How can "}}
{"event":"step_update","step_update":{"conversation_id":"e7526e8b","step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"I"}}
{"event":"step_update","step_update":{"conversation_id":"e7526e8b","step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":" help you to"}}
{"event":"step_update","step_update":{"conversation_id":"e7526e8b","step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"day?"}}
{"event":"step_update","step_update":{"conversation_id":"e7526e8b","step_index":1,"state":"DONE","step_type":"agent_response","text_delta":"\n","duration_seconds":2.885786,"usage":{"input_tokens":11654,"output_tokens":26,"thinking_tokens":16,"cache_read_tokens":0,"total_tokens":11680}}}
{"event":"result","result":{"conversation_id":"e7526e8b","status":"SUCCESS","response":"Hi! How can I help you today?\n","duration_seconds":2.918393,"num_turns":1,"usage":{"input_tokens":11654,"output_tokens":26,"thinking_tokens":16,"cache_read_tokens":0,"total_tokens":11680}}}"#).unwrap();
        assert_eq!(reply, "Hi! How can I help you today?\n");
        assert_eq!(counts(&turn), (11654, 26, 0, 0));
        assert!(turn.finished && turn.denied.is_empty());
    }

    /// Recorded from agy 1.5.31: this is what an empty reply is made of.
    #[test]
    fn agy_cli_stops_silently_at_a_refused_tool() {
        let (reply, turn) = run(agy_cli, r#"
{"event":"step_update","step_update":{"conversation_id":"a09d8bfe","step_index":0,"state":"DONE","step_type":"user_input"}}
{"event":"step_update","step_update":{"conversation_id":"a09d8bfe","step_index":1,"state":"DONE","step_type":"agent_response","duration_seconds":3.04234,"usage":{"input_tokens":11661,"output_tokens":90,"thinking_tokens":51,"cache_read_tokens":0,"total_tokens":11751}}}
{"event":"step_update","step_update":{"conversation_id":"a09d8bfe","step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"run_command","tool_info":{"name":"run_command","parameters":{"CommandLine":"uptime"}}}}
{"event":"step_update","step_update":{"conversation_id":"a09d8bfe","step_index":2,"state":"ERROR","step_type":"tool","tool_name":"run_command","duration_seconds":0.456205,"tool_info":{"name":"run_command","parameters":{"CommandLine":"uptime"},"error":{"type":"TOOL_ERROR","message":"permission check failed for command \"uptime\": user denied permission to run command:\nuptime"}}}}
{"event":"result","result":{"conversation_id":"a09d8bfe","status":"SUCCESS","response":"","duration_seconds":3.096843,"num_turns":1,"usage":{"input_tokens":11661,"output_tokens":90,"thinking_tokens":51,"cache_read_tokens":0,"total_tokens":11751},"denied_actions":[{"action":"command","display_name":"Bash"}]}}"#).unwrap();
        assert_eq!(reply, "");
        assert!(turn.finished && !turn.has_text());
        assert_eq!(turn.denied, ["Bash"]);
        assert_eq!(turn.failed_call.as_deref(), Some("uptime"));
    }

    #[test]
    fn final_texts_are_neither_lost_nor_repeated() {
        let agy = |deltas: &[(i64, &str)], response: &str| {
            let mut lines: Vec<String> = deltas
                .iter()
                .map(|(step, text)| {
                    serde_json::json!({"event": "step_update", "step_update": {"step_index": step,
                        "step_type": "agent_response", "text_delta": text}})
                    .to_string()
                })
                .collect();
            let result = serde_json::json!({"status": "SUCCESS", "response": response});
            lines.push(serde_json::json!({"event": "result", "result": result}).to_string());
            run(agy_cli, &lines.join("\n")).unwrap().0
        };
        // Only blanks were streamed.
        assert_eq!(agy(&[(1, "\n")], "Done.").trim(), "Done.");
        assert_eq!(agy(&[], "Done."), "Done.");
        assert_eq!(agy(&[(1, "Do")], "Done."), "Done.");
        assert_eq!(agy(&[(1, "Looking.")], "Done."), "Looking.\n\nDone.");
        // agy joins its steps with a single line break.
        assert_eq!(agy(&[(3, "done\n"), (5, "More.\n")], "done\nMore.\n"), "done\n\n\nMore.\n");

        let (reply, turn) = run(claude_cli, r#"
{"type":"stream_event","event":{"type":"content_block_delta","delta":{"text":"Looking."}},"parent_tool_use_id":null}
{"type":"result","is_error":false,"result":"Done.","permission_denials":[{"tool_name":"Bash","tool_input":{}},{"tool_name":"Bash","tool_input":{}}]}"#).unwrap();
        assert_eq!((reply.as_str(), turn.denied), ("Looking.\n\nDone.", vec!["Bash".to_owned()]));

        let legacy = r#"{"msg":{"type":"task_complete","last_agent_message":"Hi"}}"#;
        assert_eq!(run(codex_cli, legacy).unwrap().0, "Hi");
    }

    #[test]
    fn invisible_replies_are_blank() {
        assert!(is_blank("") && is_blank(" \n") && is_blank("\u{200b}\n"));
        assert!(!is_blank("👍") && !is_blank(" 가\u{200b}"));
    }

    #[test]
    fn opencode_cli_json() {
        let (reply, turn) = run(opencode_cli, r#"
{"type":"step_start","sessionID":"s","part":{"type":"step-start"}}
{"type":"text","sessionID":"s","part":{"type":"text","text":"Looking."}}
{"type":"step_finish","sessionID":"s","part":{"reason":"tool-calls","cost":0.5,"tokens":{"input":10,"output":2,"reasoning":1,"cache":{"read":4,"write":3}}}}
{"type":"tool_use","sessionID":"s","part":{"type":"tool","tool":"bash"}}
{"type":"text","sessionID":"s","part":{"type":"text","text":"Done."}}
{"type":"step_finish","sessionID":"s","part":{"reason":"stop","cost":0.25,"tokens":{"input":5,"output":1,"reasoning":0,"cache":{"read":0,"write":0}}}}"#).unwrap();
        assert_eq!(reply, "Looking.\n\nDone.");
        assert_eq!(counts(&turn), (15, 4, 4, 3));
        assert_eq!((turn.reported_cost, turn.finished), (Some(0.75), true));

        let failed = r#"{"type":"error","error":{"name":"E","data":{"message":"no provider"}}}"#;
        assert!(run(opencode_cli, failed).unwrap_err().to_string().contains("no provider"));
    }

    #[test]
    fn codex_cli_events() {
        let (reply, turn) = run(
            codex_cli,
            r#"
Reading prompt from stdin...
{"type":"thread.started","thread_id":"t"}
{"type":"turn.started"}
{"type":"item.completed","item":{"id":"0","type":"agent_message","text":"Looking."}}
{"type":"item.started","item":{"id":"1","type":"command_execution","command":"ls"}}
{"type":"item.completed","item":{"id":"1","type":"command_execution","aggregated_output":"x"}}
{"type":"error","message":"Reconnecting... 1/5"}
{"type":"item.completed","item":{"id":"2","type":"agent_message","text":"Done."}}
{"type":"turn.completed","usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":7}}"#,
        )
        .unwrap();
        assert_eq!(reply, "Looking.\n\nDone.");
        assert_eq!(counts(&turn), (40, 7, 60, 0));
        assert!(turn.finished);

        let failed = r#"{"type":"turn.failed","error":{"message":"usage limit reached"}}"#;
        assert!(run(codex_cli, failed).unwrap_err().to_string().contains("usage limit reached"));
    }

    #[test]
    fn codex_cli_legacy_events() {
        let (reply, turn) = run(codex_cli, r#"
{"id":"0","msg":{"type":"task_started"}}
{"id":"0","msg":{"type":"agent_reasoning","text":"hmm"}}
{"id":"0","msg":{"type":"agent_message","message":"Hi"}}
{"id":"0","msg":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2}}}}
{"id":"0","msg":{"type":"task_complete","last_agent_message":"Hi"}}"#).unwrap();
        assert_eq!((reply.as_str(), counts(&turn)), ("Hi", (6, 2, 4, 0)));
        assert!(turn.finished);
    }
}
