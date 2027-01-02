use super::*;
use async_trait::async_trait;
use cli_planner::{pool::Lease, Image};

// History preserves opaque Gemini thought signatures. Other planners only read
// text, action results and the most recent screen from these same turns.
#[async_trait]
pub(super) trait FastPlanner: Send {
    async fn plan(&mut self, contents: &mut [Value]) -> Result<Value>;
    async fn cancel(&mut self) {}
    async fn finish(&mut self) {}
}

pub(super) struct Gemini {
    client: reqwest::Client,
    key: String,
    server: String,
    model: String,
    body: Value,
    node_id: String,
}
fn declaration(tool: &Tool) -> Value {
    let mut declared = json!({"name": tool.name, "description": tool.description});
    // Gemini refuses an object schema without properties.
    if !tool.parameters.is_empty() {
        let mut schema = tool.schema("OBJECT", "STRING");
        if tool.name == "observe" {
            for key in ["include_screenshot", "include_ocr"] {
                schema["properties"][key]["type"] = json!("BOOLEAN");
            }
        }
        declared["parameters"] = schema;
    }
    declared
}

fn failed(e: reqwest::Error) -> AppError {
    AppError::bad_request(format!("Gemini 요청에 실패했습니다: {}", e.without_url()))
}
impl Gemini {
    pub(super) async fn new(core: &AppState, node_id: &str, model: Option<&str>) -> Result<Self> {
        let keys = crate::voice::live_api_keys(core).await?;
        let key = keys.google.key.ok_or_else(|| {
            AppError::bad_request(
                "Gemini Flash 직접 실행에는 Gemini API 키가 필요합니다. 설정 → 음성에서 키를 저장하세요.",
            )
        })?;
        let model = model_id(model);
        let server = keys
            .google
            .base_url
            .as_deref()
            .unwrap_or(gemini::SERVER)
            .trim_end_matches('/')
            .to_owned();
        let client = reqwest::Client::builder()
            // The key must not follow to another server.
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(failed)?;
        let declarations: Vec<Value> = FAST_TOOLS.iter().map(declaration).collect();
        let mut body = json!({
            "systemInstruction": {"parts": [{"text": SYSTEM}]},
            "tools": [{"functionDeclarations": declarations}],
        });
        if model.starts_with("gemini-2.5-flash") {
            body["generationConfig"] = no_thinking();
        }

        Ok(Self { client, key, server, model, body, node_id: node_id.into() })
    }
}
#[async_trait]
impl FastPlanner for Gemini {
    async fn plan(&mut self, contents: &mut [Value]) -> Result<Value> {
        let Self { client, key, server, model, body, node_id } = self;
        let mut retried = false;
        loop {
            body["contents"] = Value::Array(contents.to_vec());
            let reply = client
                .post(format!("{server}/v1beta/models/{model}:generateContent"))
                .header("x-goog-api-key", key.as_str())
                .json(&body)
                .send()
                .await
                .map_err(failed)?;
            let status = reply.status();
            let reply: Value = reply.json().await.unwrap_or_default();
            if status.is_success() {
                return Ok(reply["candidates"][0]["content"].clone());
            }
            let detail = reply["error"]["message"].as_str().unwrap_or_default();
            tracing::warn!(%node_id, %model, %status, detail, "fast_cu Gemini request failed");
            let retryable = matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504);
            if retryable && !retried {
                retried = true;
                tokio::time::sleep(RETRY_DELAY).await;
            } else if retryable && model.as_str() != FALLBACK_MODEL {
                tracing::warn!(%node_id, %model, "fast_cu falls back to {FALLBACK_MODEL}");
                *model = FALLBACK_MODEL.into();
                body["generationConfig"] = no_thinking();
                forget_signatures(contents);
                retried = false;
            } else {
                break Err(AppError::bad_request(format!("Gemini 오류 ({status}): {detail}")));
            }
        }
    }
}

fn parse(raw: &str) -> Option<Value> {
    let raw = raw.trim();
    let body = if let Some(fenced) = raw.strip_prefix("```") {
        let (lang, body) = fenced.split_once('\n')?;
        if !matches!(lang.trim(), "" | "json") {
            return None;
        }
        body.strip_suffix("```")?.trim()
    } else {
        raw
    };
    let v: Value = serde_json::from_str(body).ok()?;
    let name = v["action"].as_str()?;
    let nonempty = |v: &Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
    let part = if name == "done" && nonempty(&v["summary"]) {
        json!({"text":v["summary"]})
    } else {
        let tool = FAST_TOOLS.iter().find(|t| t.name == name)?;
        let args = v.get("args").cloned().unwrap_or_else(|| json!({}));
        if !args.is_object()
            || tool.parameters.iter().any(|(key, _, required)| {
                let value = &args[*key];
                if !required && value.is_null() {
                    return false;
                }
                match *key {
                    "x" | "y" | "delta_y" | "delta_x" => !value
                        .as_f64()
                        .or_else(|| value.as_str()?.trim().parse().ok())
                        .is_some_and(f64::is_finite),
                    "include_screenshot" | "include_ocr" => observe::flag(value).is_err(),
                    "value" => !value.is_string(),
                    // An element without a label may be reported as such.
                    "target_label" if !required => !value.is_string(),
                    "text" => value.as_str().is_none_or(str::is_empty),
                    _ => !nonempty(value),
                }
            })
        {
            return None;
        }
        json!({"functionCall":{"name":name,"args":args}})
    };
    Some(json!({"role":"model","parts":[part]}))
}

#[async_trait]
impl FastPlanner for Lease {
    async fn plan(&mut self, contents: &mut [Value]) -> Result<Value> {
        // Replay compact text on every request so a replacement process has
        // enough context even after a crash, rotation or interruption.
        let mut text = String::new();
        let mut image = None;
        for turn in contents {
            for part in turn["parts"].as_array().into_iter().flatten() {
                if let Some(img) = part.get("inlineData") {
                    if let (Some(mime), Some(data)) =
                        (img["mimeType"].as_str(), img["data"].as_str())
                    {
                        image = Some(Image { mime, data });
                    }
                } else if part["text"] != "(이전 화면 생략)" {
                    text.push_str(&part.to_string());
                    text.push('\n');
                }
            }
        }
        for _ in 0..2 {
            let raw = self
                .turn(&text, image)
                .await
                .map_err(|e| AppError::bad_request(format!("빠른 CLI 실행 실패: {e}")))?;
            if let Some(content) = parse(&raw) {
                return Ok(content);
            }
            text.push_str("Invalid response. Return one raw JSON action with all required arguments, including target_label for click/double_click/right_click.");
        }
        Err(AppError::bad_request("빠른 CLI가 올바른 JSON 동작을 반환하지 않았습니다."))
    }
    async fn cancel(&mut self) {
        Lease::cancel(self).await;
    }
    async fn finish(&mut self) {
        Lease::finish(self).await;
    }
}

#[test]
fn only_one_labeled_action_or_summary() {
    assert_eq!(
        parse(r#"{"action":"screenshot"}"#).unwrap()["parts"][0]["functionCall"]["name"],
        "screenshot"
    );
    assert_eq!(
        parse("```json\n{\"action\":\"done\",\"summary\":\"ok\"}\n```").unwrap()["parts"][0]
            ["text"],
        "ok"
    );
    assert!(parse(r#"I refuse to run {"action":"screenshot"}"#).is_none());
    assert!(parse(r#"Here {"action":"done","summary":"{ok}"} thanks"#).is_none());
    for bad in [
        r#"First {"action":"screenshot"} then {"action":"list_windows"}"#,
        "oops",
        "{}",
        "{}{}",
        r#"{"action":"shell"}"#,
        r#"{"action":"done","summary":" "}"#,
        r#"{"action":"double_click","args":{"x":1,"y":2,"target_label":" "}}"#,
        r#"{"action":"right_click","args":{"x":1,"y":2}}"#,
    ] {
        assert!(parse(bad).is_none(), "{bad}");
    }
}

#[test]
fn observation_tools_match_both_planners() {
    for (name, args) in [
        ("observe", json!({"include_screenshot":true,"include_ocr":false})),
        ("invoke_element", json!({"element_id":"e2"})),
        ("invoke_element", json!({"element_id":"e2","target_label":"Delete"})),
        ("set_value", json!({"element_id":"e3","value":""})),
        ("click_verified", json!({"x":10,"y":50,"expected_role":"button"})),
    ] {
        let call = parse(&json!({"action":name,"args":args}).to_string()).unwrap();
        assert_eq!(call["parts"][0]["functionCall"]["args"], args);
        let schema = declaration(FAST_TOOLS.iter().find(|t| t.name == name).unwrap());
        for key in args.as_object().unwrap().keys() {
            let kind = &schema["parameters"]["properties"][key.as_str()]["type"];
            assert_eq!(kind, if name == "observe" { "BOOLEAN" } else { "STRING" });
        }
    }
    for bad in [
        r#"{"action":"observe","args":{"include_ocr":"maybe"}}"#,
        r#"{"action":"invoke_element","args":{"element_id":" "}}"#,
        r#"{"action":"invoke_element","args":{"element_id":"e2","target_label":1}}"#,
        r#"{"action":"set_value","args":{"element_id":"e3"}}"#,
        r#"{"action":"click_verified","args":{"x":1,"y":2,"expected_label":false}}"#,
    ] {
        assert!(parse(bad).is_none(), "{bad}");
    }
}
