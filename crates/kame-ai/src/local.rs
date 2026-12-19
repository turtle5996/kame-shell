use crate::{http, parse, unsupported, AiProvider};
use anyhow::Result;
use async_trait::async_trait;
use kame_protocol::{BackendType, ChatRequest, Provider, StreamEvent, TokenUsageRecord};
use reqwest::Client;
use serde_json::json;
use tokio::sync::mpsc;

/// Models running on the user's own hardware. Cost is always zero.
pub struct LocalProvider {
    provider: Provider,
    base_url: String,
    client: Client,
}

impl LocalProvider {
    pub fn new(provider: Provider, base_url: String) -> Result<Self> {
        if provider.backend_type() != BackendType::Local {
            return unsupported(provider, BackendType::Local);
        }
        Ok(Self {
            provider,
            base_url: base_url.trim_end_matches('/').to_owned(),
            client: http::client()?,
        })
    }
}

#[async_trait]
impl AiProvider for LocalProvider {
    fn backend_type(&self) -> BackendType {
        BackendType::Local
    }

    async fn stream_chat(
        &self,
        req: ChatRequest,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<TokenUsageRecord> {
        let (request, parser): (_, parse::ParseFn) = if self.provider == Provider::Ollama {
            let body = json!({
                "model": req.model,
                "messages": http::role_messages(&req),
                "stream": true,
            });
            let request = self.client.post(format!("{}/api/chat", self.base_url)).json(&body);
            (request, parse::ollama)
        } else {
            (http::openai_request(&self.client, &self.base_url, None, &req), parse::openai)
        };
        let turn = http::stream(request, parser, &tx).await?;
        let usage = turn.into_record(BackendType::Local, self.provider, &req.model, |_, _| 0.0);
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
