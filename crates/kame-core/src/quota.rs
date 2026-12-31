//! What is left of the AI subscriptions used on this machine.

use crate::{error::Result, settings, store::now, Core};
use chrono::{DateTime, Local, NaiveTime, TimeDelta, Utc};
use kame_ai::QuotaReading;
use kame_protocol::*;
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

/// How long an answer of a CLI is reused, as starting it takes seconds.
const MAX_AGE: Duration = Duration::from_secs(60);

/// Providers with limits or costs, in the order they are shown. Not Gemini, which
/// is only used through Antigravity.
const SHOWN: [(Provider, &str); 6] = [
    (Provider::ClaudeCli, "Claude"),
    (Provider::AgyCli, "Antigravity"),
    (Provider::CodexCli, "Codex"),
    (Provider::OpencodeCli, "OpenCode"),
    (Provider::Anthropic, "Claude API"),
    (Provider::Openai, "OpenAI API"),
];

/// Other servers may be of a version that still tells about all providers.
pub(crate) fn is_hidden(provider: &str) -> bool {
    [Provider::GeminiCli, Provider::Google].iter().any(|p| p.as_str() == provider)
}

#[derive(Default)]
pub(crate) struct Quotas {
    agy: Asked,
    claude: Asked,
    codex: Asked,
    /// Where the CLIs keep their logs, if not in the user's home directory.
    home: OnceLock<PathBuf>,
}

/// The last answer of a CLI. Locked while the CLI runs, so that it never runs
/// twice at the same time.
#[derive(Default)]
struct Asked(tokio::sync::Mutex<Option<Answer>>);

#[derive(Clone)]
struct Answer {
    program: PathBuf,
    asked: Instant,
    fetched_at: String,
    buckets: Result<Vec<QuotaBucket>, String>,
}

impl Quotas {
    pub fn set_home(&self, home: &Path) {
        let _ = self.home.set(home.to_owned());
    }
}

impl Asked {
    /// Answers with `true` if the CLI was asked just now.
    async fn ask(&self, provider: Provider, program: PathBuf, refresh: bool) -> (Answer, bool) {
        let requested = Instant::now();
        let mut cached = self.0.lock().await;
        if let Some(answer) = cached.as_ref().filter(|a| a.program == program) {
            // Also when another request got it while this one was waiting.
            if answer.asked >= requested || (!refresh && answer.asked.elapsed() < MAX_AGE) {
                return (answer.clone(), false);
            }
        }
        let asked = Instant::now();
        let buckets = match provider {
            Provider::ClaudeCli => kame_ai::claude_quota(&program).await,
            Provider::CodexCli => kame_ai::codex_quota(&program).await,
            _ => kame_ai::agy_quota(&program).await,
        };
        let buckets = buckets.map_err(|e| format!("{e:#}"));
        let answer = Answer { program, asked, fetched_at: now(), buckets };
        *cached = Some(answer.clone());
        (answer, true)
    }
}

async fn ask_agy(core: &Core, refresh: bool) -> Result<Option<Answer>> {
    let Some(program) = program(core, Provider::AgyCli).await? else { return Ok(None) };
    Ok(Some(core.quotas.agy.ask(Provider::AgyCli, program, refresh).await.0))
}

/// Saves what `claude` answers. Without an answer, what is known already counts.
async fn ask_claude(core: &Core, refresh: bool) -> Result<()> {
    let provider = Provider::ClaudeCli;
    let Some(program) = program(core, provider).await? else { return Ok(()) };
    if let (answer, true) = core.quotas.claude.ask(provider, program, refresh).await {
        match answer.buckets {
            Ok(buckets) => record(core, provider, buckets).await,
            Err(error) => tracing::debug!(error, "claude did not tell its limits"),
        }
    }
    Ok(())
}

/// Saves what `codex` answers. Without an answer, what is known already counts.
async fn ask_codex(core: &Core, refresh: bool) -> Result<()> {
    let provider = Provider::CodexCli;
    let Some(program) = program(core, provider).await? else { return Ok(()) };
    if let (answer, true) = core.quotas.codex.ask(provider, program, refresh).await {
        match answer.buckets {
            Ok(buckets) => record(core, provider, buckets).await,
            Err(error) => tracing::debug!(error, "codex did not tell its limits"),
        }
    }
    Ok(())
}

/// Keeps what a chat learned. The chat itself goes on if that fails.
pub(crate) async fn record(core: &Core, provider: Provider, buckets: Vec<QuotaBucket>) {
    let seen_at = Utc::now();
    let readings: Vec<_> =
        buckets.into_iter().map(|bucket| QuotaReading { bucket, seen_at }).collect();
    if let Err(error) = core.store.save_quotas(provider, &readings).await {
        tracing::warn!(?error, %provider, "cannot save limits");
    }
}

/// The limits a CLI last told, when asked, in a chat here or according to its own logs,
/// that have not been reset since.
async fn current(core: &Core, provider: Provider, now: DateTime<Utc>) -> Result<Vec<QuotaBucket>> {
    let home = core.quotas.home.get().cloned();
    let read = move || kame_ai::logged_quota(provider, home.as_deref());
    let mut logged = tokio::task::spawn_blocking(read).await.unwrap_or_default();
    logged.retain(|reading| !is_reset(reading, now));
    core.store.save_quotas(provider, &logged).await?;

    let mut buckets = Vec::new();
    for reading in core.store.quotas(provider).await? {
        if is_reset(&reading, now) {
            core.store.delete_quota(provider, &reading).await?;
        } else {
            buckets.push(reading.bucket);
        }
    }
    buckets.sort_by(|a, b| {
        let key = |b: &QuotaBucket| (b.window != QuotaBucket::FIVE_HOURS, b.id.clone());
        key(a).cmp(&key(b))
    });
    Ok(buckets)
}

/// Without a known time, a limit is over when its window is at the latest.
fn is_reset(reading: &QuotaReading, now: DateTime<Utc>) -> bool {
    let QuotaReading { bucket, seen_at } = reading;
    let reset = bucket.reset_at.as_deref().and_then(|at| DateTime::parse_from_rfc3339(at).ok());
    let window = match bucket.window.as_str() {
        QuotaBucket::FIVE_HOURS => TimeDelta::hours(5),
        _ => TimeDelta::days(7),
    };
    reset.map_or(*seen_at + window, |at| at.to_utc()) <= now
}

/// The limits and today's costs of every AI that is set up on this machine.
pub(crate) async fn local(core: &Core, refresh: bool) -> Result<NodeQuotasResponse> {
    let usable = settings::list(&core.store, core.providers.as_ref()).await?;
    let costs = core.store.costs_since(&core.local_node_id, midnight()).await?;
    // A CLI is also shown when it is installed but set to a path that does not work.
    let is_shown = |provider: Provider| {
        usable.iter().filter(|s| s.provider == provider).any(|s| {
            s.configured || (s.backend_type == BackendType::Cli && s.detected_binary.is_some())
        })
    };
    // Each takes seconds.
    let (mut agy, (), ()) =
        tokio::try_join!(ask_agy(core, refresh), ask_claude(core, refresh), ask_codex(core, refresh))?;
    let mut fetched_at = now();
    let mut providers = Vec::new();
    for (provider, name) in SHOWN {
        if !is_shown(provider) {
            continue;
        }
        let limits = match provider {
            Provider::AgyCli => match agy.take() {
                Some(answer) => {
                    fetched_at = answer.fetched_at;
                    answer.buckets
                }
                None => Err("`agy` CLI가 설치되어 있지 않거나 PATH에 없습니다.".into()),
            },
            Provider::ClaudeCli | Provider::CodexCli => {
                Ok(current(core, provider, Utc::now()).await?)
            }
            _ => Ok(Vec::new()),
        };
        let (status, buckets, error) = match limits {
            Ok(buckets) if buckets.is_empty() => ("estimated", buckets, None),
            Ok(buckets) => ("live", buckets, None),
            Err(error) => ("unavailable", Vec::new(), Some(error)),
        };
        providers.push(ProviderQuota {
            provider: provider.to_string(),
            name: name.to_owned(),
            plan: None,
            reset_at: first_reset(&buckets),
            buckets,
            today_cost_usd: Some(costs.get(provider.as_str()).copied().unwrap_or(0.0)),
            status: status.to_owned(),
            error,
        });
    }
    Ok(NodeQuotasResponse { node_id: core.local_node_id.clone(), fetched_at, providers })
}

async fn program(core: &Core, provider: Provider) -> Result<Option<PathBuf>> {
    let saved = core.store.provider_settings(provider).await?;
    Ok(match saved.cli_path {
        Some(_) => kame_ai::find_cli(provider, &saved).ok(),
        None => core.providers.detect_binary(provider),
    })
}

/// The start of the user's day, as in the app's own totals for today.
fn midnight() -> DateTime<Utc> {
    let now = Local::now();
    // Skipped by a change of the clocks in a few places.
    now.with_time(NaiveTime::MIN).earliest().unwrap_or(now).to_utc()
}

fn first_reset(buckets: &[QuotaBucket]) -> Option<String> {
    let short = buckets.iter().filter(|b| b.window == QuotaBucket::FIVE_HOURS);
    short
        .filter_map(|b| b.reset_at.as_ref())
        .min_by_key(|at| DateTime::parse_from_rfc3339(at).ok().map_or(i64::MAX, |t| t.timestamp()))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bucket(id: &str, window: &str, used_percent: f64, reset_at: &str) -> QuotaBucket {
        QuotaBucket {
            id: id.into(),
            label: id.into(),
            window: window.into(),
            used_percent,
            remaining_percent: 100.0 - used_percent,
            reset_at: Some(reset_at.into()),
        }
    }

    #[tokio::test]
    async fn snapshots_survive_a_restart_until_they_are_reset() {
        let dir = tempfile::tempdir().unwrap();
        let open = || async {
            let ai = Box::new(kame_ai::AiConfig::default());
            let core = Core::open(dir.path(), "token".into(), ai).await.unwrap();
            core.set_cli_home(dir.path());
            core
        };
        let at = |time: &str| time.parse::<DateTime<Utc>>().unwrap();
        let read = |bucket, time| QuotaReading { bucket, seen_at: at(time) };
        let claude = Provider::ClaudeCli;

        let core = open().await;
        let week = bucket("w", "weekly", 10.0, "2026-01-08T00:00:00Z");
        let hours = |used| bucket("h", "5h", used, "2026-01-01T05:00:00Z");
        let forever = QuotaBucket { reset_at: None, ..bucket("n", "5h", 5.0, "") };
        core.store
            .save_quotas(
                claude,
                &[
                    read(week, "2026-01-01T00:00:00Z"),
                    read(hours(30.0), "2026-01-01T02:00:00Z"),
                    read(forever, "2026-01-01T00:00:00Z"),
                ],
            )
            .await
            .unwrap();
        // An event may leave out some limits, and logs may be behind.
        let older = [read(hours(20.0), "2026-01-01T01:00:00Z")];
        core.store.save_quotas(claude, &older).await.unwrap();
        core.store.db.close().await;

        let core = open().await;
        let known = |time: &str| {
            let (core, now) = (&core, at(time));
            async move {
                let known = current(core, claude, now).await.unwrap().into_iter();
                known.map(|b| (b.id, b.used_percent)).collect::<Vec<_>>()
            }
        };
        let (h, w, n) = (("h".into(), 30.0), ("w".into(), 10.0), ("n".into(), 5.0));
        assert_eq!(known("2026-01-01T04:00:00Z").await, [h, n, w.clone()]);
        assert_eq!(known("2026-01-01T06:00:00Z").await, [w]);
        assert_eq!(core.store.quotas(claude).await.unwrap().len(), 1);
        assert!(known("2026-01-09T00:00:00Z").await.is_empty());
        assert!(core.store.quotas(claude).await.unwrap().is_empty());
    }

    #[test]
    fn the_first_five_hour_reset_counts() {
        let buckets = [
            bucket("w", "weekly", 0.0, "2026-01-01T01:00:00Z"),
            bucket("a", "5h", 0.0, "2026-01-01T05:00:00Z"),
            bucket("b", "5h", 0.0, "2026-01-01T04:00:00Z"),
        ];
        assert_eq!(first_reset(&buckets).as_deref(), Some("2026-01-01T04:00:00Z"));
        assert_eq!(first_reset(&buckets[..1]), None);
    }
}
