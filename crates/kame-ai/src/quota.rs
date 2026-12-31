//! How much of a subscription's limits is left, as reported by the agent CLIs.

mod logs;

use crate::cli;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, SecondsFormat, TimeDelta, Utc};
use kame_protocol::{Provider, QuotaBucket};
use serde_json::Value;
use std::{
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

/// A limit and when the provider reported it.
#[derive(Debug, Clone, PartialEq)]
pub struct QuotaReading {
    pub bucket: QuotaBucket,
    pub seen_at: DateTime<Utc>,
}

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ERROR_CHARS: usize = 300;

/// Asks `agy` for its limits, which spends no tokens.
pub async fn agy_quota(program: &Path) -> Result<Vec<QuotaBucket>> {
    let _guard = cli::AGY_AUTH_LOCK.lock().await;
    parse_agy_usage(&ask(cli::command(program).args(["usage", "--json"])).await?)
}

/// Asks `claude` for its limits, which spends no tokens as it answers by itself.
pub async fn claude_quota(program: &Path) -> Result<Vec<QuotaBucket>> {
    /// A version that does not know the command might pass it on to the model,
    /// which must not happen every minute.
    static SPENDS: AtomicBool = AtomicBool::new(false);
    if SPENDS.load(Ordering::Relaxed) {
        bail!("이 버전의 claude는 /usage에 토큰을 사용하므로 조회하지 않습니다.");
    }
    // Without the user's hooks and MCP servers, which would start every time.
    let args = ["-p", "/usage", "--output-format", "json", "--no-session-persistence"];
    let mut command = cli::command(program);
    command.args(args).args(["--safe-mode", "--strict-mcp-config"]);
    // Times are told in the local time zone.
    let answer = ask(command.env("TZ", "UTC")).await?;
    // With `verbose` in the user's settings, it is a list of all events.
    let last = answer.as_array().and_then(|events| events.last());
    let result = last.unwrap_or(&answer);
    if result["num_turns"].as_i64() > Some(0) || result["total_cost_usd"].as_f64() > Some(0.0) {
        SPENDS.store(true, Ordering::Relaxed);
    }
    parse_claude_usage(result, Utc::now())
}

/// Asks `codex` for its subscription limits via `app-server` JSON-RPC, which spends no tokens.
pub async fn codex_quota(program: &Path) -> Result<Vec<QuotaBucket>> {
    let mut command = cli::command(program);
    command
        .arg("app-server")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .with_context(|| format!("{}을(를) 실행할 수 없습니다.", program.display()))?;
    let mut stdin = child.stdin.take().context("codex stdin을 열 수 없습니다.")?;
    let stdout = child.stdout.take().context("codex stdout을 열 수 없습니다.")?;
    let stderr = child.stderr.take();
    // Drain stderr concurrently so verbose logs never fill the pipe buffer.
    let stderr_task = tokio::spawn(async move {
        let Some(mut err) = stderr else { return String::new() };
        let mut snippet = Vec::new();
        let mut buf = [0u8; 1024];
        while let Ok(n) = err.read(&mut buf).await {
            if n == 0 {
                break;
            }
            if snippet.len() < 4096 {
                let take = (4096 - snippet.len()).min(n);
                snippet.extend_from_slice(&buf[..take]);
            }
        }
        String::from_utf8_lossy(&snippet).into_owned()
    });

    let rpc = async {
        let mut lines = BufReader::new(stdout).lines();
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"kame-shell","version":"0.1.0"}}}"#;
        stdin.write_all(init.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.flush().await?;

        let Some(init_resp) = read_rpc_response(&mut lines, 1).await? else {
            return Ok(None);
        };
        if let Some(error) = rpc_error(&init_resp) {
            bail!("codex initialize: {}", shorten(&error));
        }

        let query = concat!(
            r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"account/rateLimits/read","params":{}}"#,
            "\n",
        );
        stdin.write_all(query.as_bytes()).await?;
        stdin.flush().await?;
        read_rpc_response(&mut lines, 2).await
    };

    let outcome = tokio::time::timeout(TIMEOUT, rpc).await;
    drop(stdin);
    let _ = child.kill().await;
    let stderr_text = stderr_task.await.unwrap_or_default();

    let response = outcome
        .with_context(|| format!("{}초 안에 응답이 없습니다.", TIMEOUT.as_secs()))??
        .with_context(|| {
            let detail =
                stderr_text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("출력 없음");
            format!("{} app-server 실행 실패: {}", program.display(), shorten(detail))
        })?;
    parse_codex_rate_limits(&response)
}

async fn read_rpc_response(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    expected_id: i64,
) -> Result<Option<Value>> {
    while let Some(line) = lines.next_line().await? {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if msg["id"].as_i64() == Some(expected_id) {
            return Ok(Some(msg));
        }
    }
    Ok(None)
}

fn rpc_error(msg: &Value) -> Option<String> {
    let err = &msg["error"];
    if err.is_null() {
        return None;
    }
    Some(err["message"].as_str().map(str::to_owned).unwrap_or_else(|| err.to_string()))
}

/// The answer of `codex app-server`'s `account/rateLimits/read`.
fn parse_codex_rate_limits(response: &Value) -> Result<Vec<QuotaBucket>> {
    if let Some(error) = rpc_error(response) {
        bail!("codex rateLimits: {}", shorten(&error));
    }
    let result = &response["result"];
    let mut buckets = codex_limits(&result["rateLimits"]);
    if buckets.is_empty() {
        buckets = codex_limits(&result["rateLimitsByLimitId"]["codex"]);
    }
    if buckets.is_empty() {
        bail!("codex가 할당량을 알려주지 않았습니다.");
    }
    Ok(buckets)
}

/// The JSON that a program answers with.
async fn ask(command: &mut Command) -> Result<Value> {
    let program = command.as_std().get_program().to_string_lossy().into_owned();
    let run = command.current_dir(std::env::temp_dir()).stdin(Stdio::null()).output();
    let output = tokio::time::timeout(TIMEOUT, run)
        .await
        .with_context(|| format!("{}초 안에 응답이 없습니다.", TIMEOUT.as_secs()))?
        .with_context(|| format!("{program}을(를) 실행할 수 없습니다."))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let answer = stdout.find(['{', '[']).and_then(|at| serde_json::from_str(&stdout[at..]).ok());
    answer.with_context(|| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = [&*stderr, &*stdout].into_iter().flat_map(str::lines);
        let detail = detail.map(str::trim).find(|l| !l.is_empty()).unwrap_or("출력 없음");
        format!("{program} 실행 실패 ({}): {}", output.status, shorten(detail))
    })
}

fn shorten(text: &str) -> String {
    text.chars().take(MAX_ERROR_CHARS).collect()
}

/// The answer of `agy usage --json`.
fn parse_agy_usage(answer: &Value) -> Result<Vec<QuotaBucket>> {
    if let Some(status) = answer["status"].as_str().filter(|s| *s != "SUCCESS") {
        bail!("agy usage: {}", shorten(answer["error"].as_str().unwrap_or(status)));
    }
    let groups = answer["command"]["data"]["groups"].as_array();
    let groups = groups.context("agy가 할당량을 알려주지 않았습니다.")?;
    let mut all = Vec::new();
    for group in groups {
        let name = group_label(group["name"].as_str().unwrap_or_default());
        let mut buckets: Vec<QuotaBucket> = group["buckets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| {
                // Left out when it is unknown, which is not the same as used up.
                let remaining = b["remaining_fraction"].as_f64()?;
                let reset_at = b["reset_time"].as_str().filter(|t| !t.is_empty());
                let (id, window) = (b["id"].as_str()?, b["window"].as_str()?);
                Some(bucket(id, &name, window, remaining * 100.0, reset_at.map(str::to_owned)))
            })
            .collect();
        buckets.sort_by_key(|b| b.window != QuotaBucket::FIVE_HOURS);
        all.extend(buckets);
    }
    if all.is_empty() {
        bail!("agy가 할당량을 알려주지 않았습니다.");
    }
    Ok(all)
}

/// The answer of `claude -p /usage`, which is meant for people:
/// `Current session: 32% used · 44m of 5h · resets Dec 16 at 9:20am (UTC)`
fn parse_claude_usage(result: &Value, now: DateTime<Utc>) -> Result<Vec<QuotaBucket>> {
    let text = result["result"].as_str().unwrap_or_default();
    if result["is_error"] == true {
        bail!("claude /usage: {}", shorten(text));
    }
    let windows = [
        ("Current session:", "claude-5h", QuotaBucket::FIVE_HOURS),
        // Others are for a single model.
        ("Current week (all models):", "claude-weekly", QuotaBucket::WEEKLY),
    ];
    let limits = windows.into_iter().filter_map(|(title, id, window)| {
        let line = text.lines().find_map(|line| line.trim().strip_prefix(title))?;
        let used: f64 = line.split_once("% used")?.0.trim().parse().ok()?;
        let reset = line.split_once("resets ").and_then(|(_, at)| parse_reset(at, now));
        let reset = reset.map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, true));
        Some(bucket(id, "Claude", window, 100.0 - used, reset))
    });
    let limits: Vec<_> = limits.collect();
    if limits.is_empty() {
        bail!("claude가 할당량을 알려주지 않았습니다.");
    }
    Ok(limits)
}

/// `Dec 18 at 1pm (UTC)`, also with a year or, for today and tomorrow, no date.
fn parse_reset(text: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let (text, _) = text.split_once("(UTC)")?;
    let words = text.split([' ', ',']).filter(|word| !word.is_empty() && *word != "at");
    let words: Vec<&str> = words.collect();
    let (time, date) = words.split_last()?;
    let (digits, half) = time.split_at_checked(time.len().checked_sub(2)?)?;
    let (hour, minute) = digits.split_once(':').unwrap_or((digits, "00"));
    let time = format!("{hour}:{minute} {half}");
    let time = NaiveTime::parse_from_str(&time, "%I:%M %p").ok()?;

    let on = |year: i32, month: &str, day: &str| {
        let date = NaiveDate::parse_from_str(&format!("{year} {month} {day}"), "%Y %b %d").ok()?;
        Some(date.and_time(time).and_utc())
    };
    match date {
        [] => {
            let today = now.date_naive().and_time(time).and_utc();
            Some(if today < now { today + TimeDelta::days(1) } else { today })
        }
        // Around New Year, the next one may be meant.
        [month, day] => [now.year(), now.year() + 1]
            .into_iter()
            .filter_map(|year| on(year, month, day))
            .find(|at| *at > now - TimeDelta::days(30)),
        [month, day, year] => on(year.parse().ok()?, month, day),
        _ => None,
    }
}

/// `Claude and GPT models` becomes `Claude/GPT`.
fn group_label(name: &str) -> String {
    let name = name.trim();
    let name = name.strip_suffix(" models").or(name.strip_suffix(" Models")).unwrap_or(name);
    name.replace(" and ", "/")
}

fn bucket(
    id: &str,
    name: &str,
    window: &str,
    remaining_percent: f64,
    reset_at: Option<String>,
) -> QuotaBucket {
    let remaining_percent = remaining_percent.clamp(0.0, 100.0);
    let period = if window == QuotaBucket::WEEKLY { "주간" } else { window };
    QuotaBucket {
        id: id.to_owned(),
        label: format!("{name} {period}"),
        window: window.to_owned(),
        used_percent: (100.0 - remaining_percent).clamp(0.0, 100.0),
        remaining_percent,
        reset_at,
    }
}

/// The `rate_limit_info` of Claude's `rate_limit_event`. Older versions only
/// describe the limit that matters most, and may leave out how much is used
/// unless it is all of it.
pub(crate) fn claude_limits(info: &Value) -> Vec<QuotaBucket> {
    let windows = [
        ("five_hour", "claude-5h", QuotaBucket::FIVE_HOURS),
        ("seven_day", "claude-weekly", QuotaBucket::WEEKLY),
    ];
    let limits = windows.into_iter().filter_map(|(kind, id, window)| {
        let candidates = [&info["unifiedWindows"][kind], &info[kind]];
        let single = (info["rateLimitType"] == kind).then_some(info);
        let (used, limit) = candidates.into_iter().chain(single).find_map(|limit| {
            let used_up = (limit["status"] == "rejected").then_some(1.0);
            Some((limit["utilization"].as_f64().or(used_up)?, limit))
        })?;
        let reset_at = unix_time(&limit["resetsAt"]);
        Some(bucket(id, "Claude", window, 100.0 - used * 100.0, reset_at))
    });
    limits.collect()
}

/// The `rate_limits` of Codex's `token_count` events or `account/rateLimits/read`.
pub(crate) fn codex_limits(limits: &Value) -> Vec<QuotaBucket> {
    // Some models have limits of their own, which are not the subscription's.
    let limit_id = limits["limit_id"].as_str().or_else(|| limits["limitId"].as_str());
    if limit_id.is_some_and(|id| id != "codex") {
        return Vec::new();
    }
    let windows = [("primary", QuotaBucket::FIVE_HOURS), ("secondary", QuotaBucket::WEEKLY)];
    let buckets = windows.into_iter().filter_map(|(kind, usual)| {
        let limit = &limits[kind];
        let used = limit["used_percent"].as_f64().or_else(|| limit["usedPercent"].as_f64())?;
        // Plans with a single limit have the weekly one first. Versions differ by a minute.
        let minutes =
            limit["window_minutes"].as_i64().or_else(|| limit["windowDurationMins"].as_i64());
        let window = match minutes {
            None => usual,
            Some(295..=305) => QuotaBucket::FIVE_HOURS,
            Some(10_070..=10_090) => QuotaBucket::WEEKLY,
            Some(_) => return None,
        };
        let reset = if limit["resets_at"].is_null() { &limit["resetsAt"] } else { &limit["resets_at"] };
        let id = format!("codex-{window}");
        Some(bucket(&id, "Codex", window, 100.0 - used, unix_time(reset)))
    });
    buckets.collect()
}

fn unix_time(seconds: &Value) -> Option<String> {
    let at = DateTime::from_timestamp(seconds.as_i64()?, 0)?;
    Some(at.to_rfc3339_opts(SecondsFormat::Secs, true))
}

/// What a provider's CLI wrote to its own session logs about its limits, also
/// when it was used outside of this app. `home` replaces the user's own
/// directory. Blocks while reading.
pub fn logged_quota(provider: Provider, home: Option<&Path>) -> Vec<QuotaReading> {
    logs::read(provider, home)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Real output, without the descriptions.
    const AGY: &str = r#"{"conversation_id":"","status":"SUCCESS","response":"Gemini Models\tWeekly Limit Remaining\t54%","duration_seconds":0,"num_turns":0,"usage":{"total_tokens":0},"command":{"name":"usage","data":{"groups":[
{"name":"Gemini Models","buckets":[
{"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.5363257527351379,"reset_time":"2026-12-20T03:31:49Z"},
{"id":"gemini-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":0.8474917411804199,"reset_time":"2026-12-16T09:09:36Z"}]},
{"name":"Claude and GPT models","buckets":[
{"id":"3p-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":1},
{"id":"3p-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":1}]}]}}}"#;

    #[test]
    fn agy_usage_becomes_buckets() {
        let buckets = parse_agy_usage(&serde_json::from_str(AGY).unwrap()).unwrap();
        let rows: Vec<_> = buckets
            .iter()
            .map(|b| {
                let percent = (b.remaining_percent.round(), b.used_percent.round());
                (b.id.as_str(), b.label.as_str(), b.window.as_str(), percent, b.reset_at.as_deref())
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("gemini-5h", "Gemini 5h", "5h", (85.0, 15.0), Some("2026-12-16T09:09:36Z")),
                (
                    "gemini-weekly",
                    "Gemini 주간",
                    "weekly",
                    (54.0, 46.0),
                    Some("2026-12-20T03:31:49Z")
                ),
                ("3p-5h", "Claude/GPT 5h", "5h", (100.0, 0.0), None),
                ("3p-weekly", "Claude/GPT 주간", "weekly", (100.0, 0.0), None),
            ]
        );
        assert!((buckets[0].remaining_percent - 84.74917411804199).abs() < 1e-9);
    }

    #[test]
    fn agy_percentages_are_bounded_and_unknown_ones_left_out() {
        let answer = json!({"command": {"data": {"groups": [{"name": "X", "buckets": [
            {"id": "a", "window": "5h", "remaining_fraction": 1.2},
            {"id": "b", "window": "5h", "remaining_fraction": -0.1},
            {"id": "c", "window": "5h"},
        ]}]}}});
        let used: Vec<f64> =
            parse_agy_usage(&answer).unwrap().iter().map(|b| b.used_percent).collect();
        assert_eq!(used, [0.0, 100.0]);

        let failed = parse_agy_usage(&json!({"status": "ERROR", "error": "not signed in"}));
        assert!(failed.unwrap_err().to_string().contains("not signed in"));
        assert!(parse_agy_usage(&json!({"status": "SUCCESS"})).is_err());
    }

    #[test]
    fn claude_limits_of_new_and_old_versions() {
        let info = json!({"status": "allowed", "resetsAt": 1797412800, "rateLimitType": "five_hour",
            "unifiedWindows": {
                "five_hour": {"utilization": 0.25, "resetsAt": 1797412800, "status": "allowed"},
                "seven_day": {"utilization": 0.4, "resetsAt": 1797598800, "status": "allowed"}}});
        let limits = claude_limits(&info);
        assert_eq!(limits.len(), 2);
        assert_eq!((limits[0].label.as_str(), limits[0].used_percent), ("Claude 5h", 25.0));
        assert_eq!(limits[0].reset_at.as_deref(), Some("2026-12-16T09:20:00Z"));
        assert_eq!((limits[1].label.as_str(), limits[1].remaining_percent), ("Claude 주간", 60.0));

        let old =
            json!({"rateLimitType": "seven_day", "utilization": 0.75, "resetsAt": 1797598800});
        let limits = claude_limits(&old);
        assert_eq!((limits.len(), limits[0].id.as_str()), (1, "claude-weekly"));
        assert_eq!(limits[0].used_percent, 75.0);
        assert!(claude_limits(&json!({"rateLimitType": "five_hour", "resetsAt": 1})).is_empty());

        let hit = json!({"status": "rejected", "rateLimitType": "five_hour", "resetsAt": 1});
        assert_eq!(claude_limits(&hit)[0].remaining_percent, 0.0);
    }

    #[test]
    fn claude_usage_becomes_buckets() {
        let now = "2026-12-16T05:10:00Z".parse().unwrap();
        let parse = |text: &str| parse_claude_usage(&json!({"result": text}), now);
        // Real output of 2.1.345.
        let buckets = parse("You are currently using your subscription to power your Claude Code usage\n\nCurrent session: 35% used · 50m of 5h · resets Dec 16 at 9:20am (UTC)\nCurrent week (all models): 42% used · day 5 of 7 · resets Dec 18 at 1pm (UTC)\n\nLast 24h · 605 requests · 52 sessions\n  28%  Run fewer sessions at once").unwrap();
        let rows: Vec<_> = buckets
            .iter()
            .map(|b| (&*b.id, b.used_percent, b.remaining_percent, b.reset_at.as_deref()))
            .collect();
        assert_eq!(
            rows,
            [
                ("claude-5h", 35.0, 65.0, Some("2026-12-16T09:20:00Z")),
                ("claude-weekly", 42.0, 58.0, Some("2026-12-18T13:00:00Z")),
            ]
        );
        // Nothing used yet, and a limit of one model.
        let buckets =
            parse("Current session: 0% used\nCurrent week (Fable): 9% used · resets 1pm (UTC)");
        let buckets = buckets.unwrap();
        assert_eq!((buckets.len(), &buckets[0].reset_at), (1, &None));
        assert!(parse("Total cost: $0.00").is_err());
        assert!(parse_claude_usage(&json!({"is_error": true, "result": "Not logged in"}), now)
            .unwrap_err()
            .to_string()
            .contains("Not logged in"));
    }

    #[test]
    fn claude_reset_times() {
        let reset = |text: &str, now: &str| {
            let at = parse_reset(text, now.parse().unwrap());
            at.map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, true)).unwrap_or_default()
        };
        let now = "2026-12-30T22:00:00Z";
        assert_eq!(reset("Jan 2 at 1pm (UTC)", now), "2027-01-02T13:00:00Z");
        assert_eq!(reset("Jan 2, 2027 at 12am (UTC)", now), "2027-01-02T00:00:00Z");
        assert_eq!(reset("11:30pm (UTC)", now), "2026-12-30T23:30:00Z");
        assert_eq!(reset("2am (UTC)", now), "2026-12-31T02:00:00Z");
        for unknown in ["Jan 2 at 1pm (Asia/Seoul)", "soon (UTC)", "(UTC)", ""] {
            assert_eq!(reset(unknown, now), "", "{unknown}");
        }
    }

    #[test]
    fn codex_limits_are_told_apart_by_their_length() {
        let rows = |limits: Value| {
            let buckets = codex_limits(&limits).into_iter();
            buckets.map(|b| (b.id, b.label, b.remaining_percent)).collect::<Vec<_>>()
        };
        let weekly = ("codex-weekly".to_owned(), "Codex 주간".to_owned(), 60.0);
        assert_eq!(
            rows(json!({"primary": {"used_percent": 120.0}, "secondary": {"used_percent": 40}})),
            [("codex-5h".into(), "Codex 5h".into(), 0.0), weekly.clone()]
        );
        let only = json!({"used_percent": 40.0, "window_minutes": 10080, "resets_at": 1});
        assert_eq!(
            rows(json!({"limit_id": "codex", "primary": only, "secondary": null})),
            [weekly]
        );
        assert!(rows(json!({"limit_id": "codex_other", "primary": only})).is_empty());
        let monthly = json!({"used_percent": 1.0, "window_minutes": 43200});
        assert!(rows(json!({"primary": monthly})).is_empty());
    }

    #[test]
    fn codex_app_server_rate_limits_become_buckets() {
        let response = json!({
            "id": 2,
            "result": {
                "rateLimits": {
                    "limitId": "codex",
                    "primary": {"usedPercent": 8, "windowDurationMins": 300, "resetsAt": 1798738599},
                    "secondary": {"usedPercent": 1, "windowDurationMins": 10080, "resetsAt": 1799325399}
                }
            }
        });
        let buckets = parse_codex_rate_limits(&response).unwrap();
        let rows: Vec<_> = buckets
            .iter()
            .map(|b| (b.id.as_str(), b.label.as_str(), b.used_percent, b.remaining_percent, b.reset_at.as_deref()))
            .collect();
        assert_eq!(
            rows,
            [
                ("codex-5h", "Codex 5h", 8.0, 92.0, Some("2026-12-31T17:36:39Z")),
                ("codex-weekly", "Codex 주간", 1.0, 99.0, Some("2027-01-07T12:36:39Z")),
            ]
        );

        // Falls back to rateLimitsByLimitId["codex"] when top-level rateLimits is for another model.
        let by_id = json!({
            "id": 2,
            "result": {
                "rateLimits": {"limitId": "codex_other", "primary": {"usedPercent": 50, "windowDurationMins": 300}},
                "rateLimitsByLimitId": {
                    "codex": {"limitId": "codex", "primary": {"usedPercent": 25, "windowDurationMins": 300}}
                }
            }
        });
        let fallback = parse_codex_rate_limits(&by_id).unwrap();
        assert_eq!((fallback.len(), fallback[0].remaining_percent), (1, 75.0));

        // RPC errors and empty results fail cleanly.
        let err = parse_codex_rate_limits(&json!({"id": 2, "error": {"code": -32600, "message": "codex account authentication required"}}));
        assert!(err.unwrap_err().to_string().contains("authentication required"));
        assert!(parse_codex_rate_limits(&json!({"id": 2, "result": {}})).is_err());
    }
}
