//! Limits found in the session logs that the CLIs keep for themselves.

use super::{claude_limits, codex_limits, QuotaReading};
use chrono::{DateTime, Utc};
use kame_protocol::{Provider, QuotaBucket};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

const MAX_FILES: usize = 5;
/// Read from the end of each file.
const MAX_TAIL: u64 = 256 * 1024;

pub(super) fn read(provider: Provider, home: Option<&Path>) -> Vec<QuotaReading> {
    // `depth` is how many directories are between `logs` and the files.
    let (variable, dir, logs, depth, parse): (_, _, _, _, fn(&Value) -> Vec<QuotaBucket>) =
        match provider {
            Provider::ClaudeCli => ("CLAUDE_CONFIG_DIR", ".claude", "projects", 1, claude_line),
            Provider::CodexCli => ("CODEX_HOME", ".codex", "sessions", 3, codex_line),
            _ => return Vec::new(),
        };
    let root = match home {
        Some(home) => Some(home.join(dir)),
        None => std::env::var_os(variable)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|home| home.join(dir))),
    };
    let mut files = Vec::new();
    if let Some(root) = root {
        find_logs(&root.join(logs), depth, &mut files);
    }
    files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    let mut newest = Vec::new();
    for (modified, path) in files.into_iter().take(MAX_FILES) {
        match tail(&path) {
            Ok(text) => collect(&text, modified.into(), parse, &mut newest),
            Err(error) => tracing::debug!(%error, path = %path.display(), "unreadable session log"),
        }
    }
    newest
}

/// Links are not followed.
fn find_logs(dir: &Path, depth: usize, found: &mut Vec<(SystemTime, PathBuf)>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, Ok(kind)) = (entry.path(), entry.file_type()) else { continue };
        if kind.is_dir() && depth > 0 {
            find_logs(&path, depth - 1, found);
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "jsonl") {
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                found.push((modified, path));
            }
        }
    }
}

/// The last whole lines of a file.
fn tail(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(MAX_TAIL);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(MAX_TAIL).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(match text.split_once('\n') {
        Some((_, rest)) if start > 0 => rest.to_owned(),
        None if start > 0 => String::new(),
        _ => text.into_owned(),
    })
}

/// Adds the limits in a log, keeping the latest report of each.
fn collect(
    log: &str,
    modified: DateTime<Utc>,
    parse: fn(&Value) -> Vec<QuotaBucket>,
    newest: &mut Vec<QuotaReading>,
) {
    let now = Utc::now();
    // Most lines are long and about something else.
    for line in log.lines().filter(|line| line.contains("\"rate_limit")) {
        let Ok(value) = serde_json::from_str::<Value>(line) else { continue };
        let time = value["timestamp"].as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok());
        let seen_at = time.map_or(modified, |t| t.to_utc()).min(now);
        for bucket in parse(&value) {
            let reading = QuotaReading { bucket, seen_at };
            match newest.iter_mut().find(|r| r.bucket.id == reading.bucket.id) {
                Some(old) if old.seen_at <= seen_at => *old = reading,
                Some(_) => {}
                None => newest.push(reading),
            }
        }
    }
}

/// Either the event itself or, as Claude saves it, a reply that hit a limit.
fn claude_line(line: &Value) -> Vec<QuotaBucket> {
    let infos = [&line["rate_limit_info"], &line["apiErrorParams"]["rate_limit_info"]];
    infos.into_iter().find(|info| info.is_object()).map(claude_limits).unwrap_or_default()
}

fn codex_line(line: &Value) -> Vec<QuotaBucket> {
    let events = [&line["payload"], &line["msg"], line];
    let limits = events.into_iter().map(|event| &event["rate_limits"]).find(|l| l.is_object());
    limits.map(codex_limits).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn write(home: &Path, path: &str, text: &str, age: u64) {
        let path = home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        let modified = SystemTime::now() - Duration::from_secs(age);
        File::options().write(true).open(&path).unwrap().set_modified(modified).unwrap();
    }

    fn found(provider: Provider, home: &Path) -> Vec<(String, f64, Option<String>)> {
        let mut found: Vec<_> = read(provider, Some(home))
            .into_iter()
            .map(|r| (r.bucket.id, r.bucket.remaining_percent, r.bucket.reset_at))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    #[test]
    fn claude_logs() {
        let home = tempfile::tempdir().unwrap();
        let event = |time: &str, five: f64, seven: f64| {
            format!(
                r#"{{"type":"rate_limit_event","timestamp":"{time}","rate_limit_info":{{"status":"allowed","unifiedWindows":{{"five_hour":{{"utilization":{five},"resetsAt":1797412800}},"seven_day":{{"utilization":{seven},"resetsAt":1797598800}}}}}}}}"#
            )
        };
        // Only the end is read, which starts in the middle of a line.
        let log = format!(
            "{}\n{}\n{}\n{}\nnot json \"rate_limit\n{{\"unfinished\": \"rate_limit",
            event("2026-01-01T00:00:09Z", 0.9, 0.9),
            "é".repeat(MAX_TAIL as usize),
            event("2026-01-01T00:00:02Z", 0.25, 0.5),
            // Merely quoted in a conversation.
            serde_json::json!({"message": event("2026-01-01T00:00:08Z", 0.8, 0.8)}),
        );
        write(home.path(), ".claude/projects/a/1.jsonl", &log, 10);
        let older = event("2026-01-01T00:00:01Z", 0.125, 0.125);
        write(home.path(), ".claude/projects/b/2.jsonl", &older, 5);
        let five = ("claude-5h".to_owned(), 75.0, Some("2026-12-16T09:20:00Z".to_owned()));
        let week = ("claude-weekly".to_owned(), 50.0, Some("2026-12-18T13:00:00Z".to_owned()));
        assert_eq!(found(Provider::ClaudeCli, home.path()), [five, week.clone()]);

        // What Claude 2.1 saves when a limit is hit.
        let hit = r#"{"type":"assistant","timestamp":"2026-01-01T00:00:03Z","apiErrorParams":{"rate_limit_info":{"status":"rejected","resetsAt":1797394800,"rateLimitType":"five_hour"}}}"#;
        write(home.path(), ".claude/projects/b/3.jsonl", hit, 0);
        let five = ("claude-5h".to_owned(), 0.0, Some("2026-12-16T04:20:00Z".to_owned()));
        assert_eq!(found(Provider::ClaudeCli, home.path()), [five, week]);
        assert!(found(Provider::CodexCli, home.path()).is_empty());
    }

    #[test]
    fn codex_logs() {
        let home = tempfile::tempdir().unwrap();
        let log = r#"{"timestamp":"2026-01-01T00:00:01Z","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"limit_id":"codex","primary":{"used_percent":10.0,"window_minutes":300,"resets_at":1797412800},"secondary":{"used_percent":20.0,"window_minutes":10080,"resets_at":1797598800}}}}
{"timestamp":"2026-01-01T00:00:02Z","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"limit_id":"codex","primary":{"used_percent":12.5,"window_minutes":300,"resets_at":1797412800},"secondary":{"used_percent":40.0,"window_minutes":10080,"resets_at":1797598800}}}}
{"timestamp":"2026-01-01T00:00:03Z","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":null}}
"#;
        write(home.path(), ".codex/sessions/2026/01/01/rollout-1.jsonl", log, 100);
        let expected = [
            ("codex-5h".to_owned(), 87.5, Some("2026-12-16T09:20:00Z".to_owned())),
            ("codex-weekly".to_owned(), 60.0, Some("2026-12-18T13:00:00Z".to_owned())),
        ];
        assert_eq!(found(Provider::CodexCli, home.path()), expected);

        // Only the files changed last are read.
        for i in 0..MAX_FILES {
            write(home.path(), &format!(".codex/sessions/2026/01/02/{i}.jsonl"), "{}", 1);
        }
        assert!(found(Provider::CodexCli, home.path()).is_empty());
    }
}
