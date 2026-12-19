use crate::{http, parse, unsupported, AiProvider, Pricing};
use anyhow::Result;
use async_trait::async_trait;
use kame_protocol::{BackendType, ChatRequest, Provider, Role, StreamEvent, TokenUsageRecord};
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use tokio::sync::mpsc;

/// Hosted HTTP APIs: Anthropic, Gemini and anything OpenAI-compatible.
pub struct ApiProvider {
    provider: Provider,
    base_url: String,
    api_key: Option<String>,
    pricing: Pricing,
    client: Client,
}

impl ApiProvider {
    pub fn new(
        provider: Provider,
        base_url: String,
        api_key: Option<String>,
        pricing: Pricing,
    ) -> Result<Self> {
        if provider.backend_type() != BackendType::Api {
            return unsupported(provider, BackendType::Api);
        }
        let base_url = base_url.trim_end_matches('/').to_owned();
        Ok(Self { provider, base_url, api_key, pricing, client: http::client()? })
    }

    fn key(&self) -> Result<&str> {
        http::require_key(self.provider, self.api_key.as_deref())
    }

    fn anthropic(&self, req: &ChatRequest) -> Result<RequestBuilder> {
        let mut body = json!({
            "model": req.model,
            "max_tokens": req.max_output_tokens.unwrap_or(64_000),
            "stream": true,
            // Caches the conversation so far; the next turn rereads it cheaply.
            "cache_control": {"type": "ephemeral"},
            "messages": dialogue(req, |role, content| json!({"role": role, "content": content})),
        });
        if let Some(system) = &req.system {
            body["system"] = json!(system);
        }
        Ok(self
            .client
            .post(format!("{}/v1/messages", self.base_url))
            .header("x-api-key", self.key()?)
            .header("anthropic-version", http::ANTHROPIC_VERSION)
            .json(&body))
    }

    fn gemini(&self, req: &ChatRequest) -> Result<RequestBuilder> {
        let contents = dialogue(req, |role, content| {
            let role = if role == Role::Assistant { "model" } else { "user" };
            json!({"role": role, "parts": [{"text": content}]})
        });
        let mut body = json!({ "contents": contents });
        if let Some(system) = &req.system {
            body["systemInstruction"] = json!({"parts": [{"text": system}]});
        }
        if let Some(max) = req.max_output_tokens {
            body["generationConfig"] = json!({ "maxOutputTokens": max });
        }
        let url =
            format!("{}/v1beta/models/{}:streamGenerateContent?alt=sse", self.base_url, req.model);
        Ok(self.client.post(url).header("x-goog-api-key", self.key()?).json(&body))
    }

    fn openai(&self, req: &ChatRequest) -> Result<RequestBuilder> {
        // Compatible servers often need no key.
        let key = if http::is_openai(&self.base_url) {
            Some(self.key()?)
        } else {
            self.api_key.as_deref()
        };
        Ok(http::openai_request(&self.client, &self.base_url, key, req))
    }
}

fn dialogue(req: &ChatRequest, f: impl Fn(Role, &str) -> Value) -> Vec<Value> {
    req.messages
        .iter()
        .filter(|m| http::is_dialogue(m.role))
        .map(|m| f(m.role, &m.content))
        .collect()
}

#[async_trait]
impl AiProvider for ApiProvider {
    fn backend_type(&self) -> BackendType {
        BackendType::Api
    }

    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<TokenUsageRecord> {
        let (request, parser): (_, parse::ParseFn) = match self.provider {
            Provider::Anthropic => (self.anthropic(&req)?, parse::anthropic),
            Provider::Google => (self.gemini(&req)?, parse::gemini),
            _ => (self.openai(&req)?, parse::openai),
        };
        let turn = http::stream(request, parser, &tx).await?;
        let usage = turn.into_record(BackendType::Api, self.provider, &req.model, |model, t| {
            self.pricing.estimate(model, t)
        });
        let _ = tx
            .send(StreamEvent::Done {
                usage: usage.clone(),
                cli_session_id: None,
                context_tokens: None,
            })
            .await;
        Ok(usage)
    }
}
