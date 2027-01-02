//! Which model a call talks to, and what takes over when it fails.

use super::{
    calls::{Fingerprint, LiveSessionStore},
    dialect::{Dialect, OUTPUT_RATE},
    gemini,
    link::Link,
    openai,
};
use kame_protocol::{LiveServerMsg, Role, VoiceSettings};
use kame_voice::ApiAccess;
use std::{
    collections::VecDeque,
    hash::{DefaultHasher, Hash, Hasher},
    time::Duration,
};
use tokio_tungstenite::tungstenite::handshake::client::Request;

/// How much of the talk a model that takes over is told.
const MAX_CONTINUATION_BYTES: usize = 4000;
/// What `live_idle_minutes` counts; short in tests so that they do not wait.
const IDLE_UNIT: Duration =
    if cfg!(test) { Duration::from_millis(100) } else { Duration::from_secs(60) };

pub(super) struct Session {
    /// For people.
    pub(super) service: &'static str,
    /// How long a call may go on with nothing said; `None` is for ever.
    pub(super) idle: Option<Duration>,
    pub(super) models: Models,
    pub(super) current: Candidate,
}

/// What it takes to talk to one of the models.
pub(super) struct Candidate {
    pub(super) model: String,
    pub(super) request: Request,
    pub(super) dialect: Box<dyn Dialect>,
    /// Set for backends whose sessions later calls can resume.
    pub(super) fingerprint: Option<Fingerprint>,
    /// Whether the setup asks to go on with the session of an earlier call.
    pub(super) used_cached_handle: bool,
}

impl Candidate {
    /// What the client is told once it can talk.
    pub(super) fn ready(&self, backend: &str) -> LiveServerMsg {
        let (backend, model) = (backend.to_owned(), self.model.clone());
        LiveServerMsg::Ready { backend, model, sample_rate: OUTPUT_RATE }
    }
}

/// Whom to call: a model, and the key and server to reach it with.
#[derive(Clone, PartialEq)]
pub(super) struct Target {
    pub(super) key: String,
    pub(super) base_url: Option<String>,
    pub(super) model: String,
}

/// What a call falls back to, and what a candidate is made of.
pub(super) struct Models {
    pub(super) backend: &'static str,
    pub(super) voice: Option<String>,
    pub(super) language: String,
    pub(super) through_tts: bool,
    pub(super) spectator: bool,
    pub(super) primary_model: String,
    /// Taken once the primary fails.
    pub(super) fallback: Option<Target>,
}

impl Models {
    pub(super) fn candidate(
        &self,
        target: Target,
        use_cached_handle: bool,
        cache: &LiveSessionStore,
    ) -> Result<Candidate, String> {
        let Target { key, base_url, model } = target;
        if self.backend == openai::BACKEND {
            let request = openai::request(base_url.as_deref(), &key, &model)?;
            let dialect = Box::new(openai::OpenAi::new(&model, self.voice.as_deref()));
            return Ok(Candidate {
                model,
                request,
                dialect,
                fingerprint: None,
                used_cached_handle: false,
            });
        }
        let voice = if model == self.primary_model {
            self.voice.as_deref()
        } else {
            gemini::compatible_voice(&model, self.voice.as_deref())
        };
        let request = gemini::request(base_url.as_deref(), &key)?;
        let mut dialect = gemini::Gemini::new(&model, voice).speaking(&self.language);
        if self.through_tts {
            dialect = dialect.through_tts();
        }
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let fingerprint = Fingerprint {
            key_hash: hasher.finish(),
            model: model.clone(),
            voice: voice.map(str::to_owned),
            language: self.language.clone(),
            through_tts: self.through_tts,
            spectator: self.spectator,
            base_url,
        };
        let handle = use_cached_handle.then(|| cache.handle(&fingerprint)).flatten();
        let used_cached_handle = handle.is_some();
        Ok(Candidate {
            model,
            request,
            dialect: Box::new(dialect.with_handle(handle)),
            fingerprint: Some(fingerprint),
            used_cached_handle,
        })
    }

    pub(super) fn has_next(&self) -> bool {
        self.fallback.is_some()
    }

    /// The fallback, or else `reason` as the error.
    fn next(
        &mut self,
        reason: &str,
        use_cached_handle: bool,
        cache: &LiveSessionStore,
    ) -> Result<Candidate, String> {
        let target = self.fallback.take().ok_or_else(|| reason.to_owned())?;
        tracing::warn!(to = %target.model, reason, "switching to the live fallback");
        self.candidate(target, use_cached_handle, cache)
    }

    /// Gives up on `from` for the fallback.
    pub(super) fn switch(
        &mut self,
        from: &Candidate,
        reason: &str,
        use_cached_handle: bool,
        cache: &LiveSessionStore,
    ) -> Result<Candidate, String> {
        cache.forget(from.dialect.resumption_handle());
        self.next(reason, use_cached_handle, cache)
    }

    /// What to try after `current` failed before the call was ready: the same
    /// without the handle of an earlier call, then the fallback.
    pub(super) fn after_failure(
        &mut self,
        current: &mut Candidate,
        error: &str,
        cache: &LiveSessionStore,
    ) -> Result<(), String> {
        let quota = is_quota_error(error) && self.has_next();
        if current.used_cached_handle && !quota {
            tracing::info!(reason = %error, "starting a new live session");
            cache.forget(current.dialect.resumption_handle());
            current.dialect.clear_resumption_handle();
            current.used_cached_handle = false;
        } else {
            *current = self.switch(current, error, true, cache)?;
        }
        Ok(())
    }
}

impl Session {
    pub(super) fn new(
        settings: &VoiceSettings,
        keys: &kame_voice::ApiKeys,
        fallback_keys: &kame_voice::ApiKeys,
        through_tts: bool,
        spectator: bool,
        cache: &LiveSessionStore,
    ) -> Result<Self, String> {
        let idle = (settings.live_idle_minutes > 0).then(|| IDLE_UNIT * settings.live_idle_minutes);
        let (backend, service, access, fallback_access, missing, default) = match settings.live_backend.as_str() {
            gemini::BACKEND => (
                gemini::BACKEND,
                "Gemini",
                &keys.google,
                &fallback_keys.google,
                "Gemini Live에는 API 키가 필요합니다. 설정 → 음성 → 실시간 네이티브 음성 통화에서 \
                 Gemini Live API 키를 저장하거나 GEMINI_API_KEY를 지정하세요.",
                gemini::DEFAULT_MODEL,
            ),
            openai::BACKEND => (
                openai::BACKEND,
                "OpenAI",
                &keys.openai,
                &fallback_keys.openai,
                "OpenAI Realtime에는 API 키가 필요합니다. 설정 → 음성 → 실시간 네이티브 음성 통화에서 \
                 OpenAI Realtime API 키를 저장하거나 OPENAI_API_KEY를 지정하세요.",
                openai::DEFAULT_MODEL,
            ),
            _ => return Err("실시간 음성 대화가 꺼져 있습니다. 설정에서 백엔드를 선택하세요.".into()),
        };
        let normalized = |model: &str| {
            if backend == gemini::BACKEND {
                gemini::model_name(model)
            } else {
                model.to_owned()
            }
        };
        let target = |access: &ApiAccess, model: &str| {
            access.key.clone().map(|key| Target {
                key,
                base_url: access.base_url.clone(),
                model: model.to_owned(),
            })
        };
        let primary_model = normalized(settings.live_model.as_deref().unwrap_or(default));
        let fallback_model = settings
            .live_fallback_model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map_or_else(|| primary_model.clone(), normalized);
        let primary = target(access, &primary_model);
        // Without a key of its own it uses the primary one, at the same server.
        let fallback = target(fallback_access, &fallback_model)
            .or_else(|| target(access, &fallback_model))
            .filter(|fallback| Some(fallback) != primary.as_ref());
        let mut models = Models {
            backend,
            voice: settings.live_voice.clone(),
            language: settings.language.clone(),
            through_tts,
            spectator,
            primary_model,
            fallback,
        };
        let first = primary
            .ok_or_else(|| missing.to_owned())
            .and_then(|primary| models.candidate(primary, true, cache));
        let current = match first {
            Ok(current) => current,
            Err(error) => models.next(&error, true, cache)?,
        };
        Ok(Self { service, idle, models, current })
    }
}

/// Whether a backend refused because of a rate or usage limit.
pub(super) fn is_quota_error(error: &str) -> bool {
    let error = error.to_lowercase();
    [
        "429",
        "too many requests",
        "resource_exhausted",
        "resource exhausted",
        "quota",
        "rate limit",
        "rate_limit",
        "ratelimit",
        "daily limit",
        "limit exceeded",
        "usage limit",
    ]
    .iter()
    .any(|sign| error.contains(sign))
}

/// The latest of what was said in this call, for a model that takes it over.
#[derive(Default)]
pub(super) struct Turns(VecDeque<String>);

impl Turns {
    pub(super) fn add(&mut self, role: Role, text: &str) {
        let who = if role == Role::User { "사용자" } else { "AI" };
        let mut line = format!("{who}: {text}");
        if line.len() > MAX_CONTINUATION_BYTES {
            let mut at = line.len() - MAX_CONTINUATION_BYTES;
            while !line.is_char_boundary(at) {
                at += 1;
            }
            line.drain(..at);
        }
        self.0.push_back(line);
        while self.0.len() > 1
            && self.0.iter().map(|line| line.len() + 1).sum::<usize>() > MAX_CONTINUATION_BYTES
        {
            self.0.pop_front();
        }
    }

    pub(super) fn continuation(&self, instructions: &str) -> String {
        if self.0.is_empty() {
            return instructions.to_owned();
        }
        let said: Vec<_> = self.0.iter().map(String::as_str).collect();
        format!(
            "{instructions}\n\n[방금까지 이어지던 현재 통화 내용 (모델 자동 전환으로 이어받음)]\n{}",
            said.join("\n")
        )
    }
}

/// Connects to the current candidate, or else to what is left to try.
pub(super) async fn open(
    service: &'static str,
    models: &mut Models,
    current: &mut Candidate,
    cache: &LiveSessionStore,
) -> Result<Link, String> {
    loop {
        match Link::open(service, current.request.clone()).await {
            Ok(link) => return Ok(link),
            Err(error) => models.after_failure(current, &error, cache)?,
        }
    }
}
