//! What pages print, and what goes wrong in them.

use chrono::{DateTime, SecondsFormat, Utc};
use kame_protocol::BrowserConsoleEntry;
use serde_json::Value;
use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
};

const MAX_ENTRIES: usize = 100;
const MAX_TEXT_CHARS: usize = 4000;

/// The most recent entries, oldest first.
#[derive(Default)]
pub(crate) struct Console(Mutex<VecDeque<BrowserConsoleEntry>>);

impl Console {
    pub fn push(&self, mut entry: BrowserConsoleEntry) {
        if let Some((end, _)) = entry.text.char_indices().nth(MAX_TEXT_CHARS) {
            entry.text.truncate(end);
            entry.text.push('…');
        }
        let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if entries.len() == MAX_ENTRIES {
            entries.pop_front();
        }
        entries.push_back(entry);
    }

    pub fn entries(&self) -> Vec<BrowserConsoleEntry> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect()
    }

    pub fn errors(&self) -> u32 {
        let entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        entries.iter().filter(|e| e.level == "error").count() as u32
    }

    pub fn clear(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

/// The entry for an event, if it is one that belongs in the console.
pub(crate) fn entry(method: &str, params: &Value) -> Option<BrowserConsoleEntry> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let (level, source, message, place, time) = match method {
        "Runtime.consoleAPICalled" => {
            let args = params["args"].as_array().map(Vec::as_slice).unwrap_or_default();
            let message = args.iter().map(remote_object).collect::<Vec<_>>().join(" ");
            let place = &params["stackTrace"]["callFrames"][0];
            (text(&params["type"]), "console", message, place, &params["timestamp"])
        }
        "Runtime.exceptionThrown" => {
            let details = &params["exceptionDetails"];
            ("error".into(), "exception", exception(details), details, &params["timestamp"])
        }
        "Log.entryAdded" => {
            let entry = &params["entry"];
            (text(&entry["level"]), "browser", text(&entry["text"]), entry, &entry["timestamp"])
        }
        "Page.javascriptDialogOpening" => {
            let message =
                format!("{} (accepted): {}", text(&params["type"]), text(&params["message"]));
            ("info".into(), "dialog", message, params, &Value::Null)
        }
        "Page.windowOpen" => {
            let message = format!(
                "the page opened a new tab, which is not followed: {}",
                text(&params["url"])
            );
            ("info".into(), "browser", message, &Value::Null, &Value::Null)
        }
        _ => return None,
    };
    let time = time.as_f64().and_then(|ms| DateTime::from_timestamp_millis(ms as i64));
    Some(BrowserConsoleEntry {
        level,
        source: source.into(),
        text: message,
        url: place["url"].as_str().filter(|u| !u.is_empty()).map(str::to_owned),
        line: place["lineNumber"].as_u64().map(|line| line as u32 + 1),
        timestamp: time.unwrap_or_else(Utc::now).to_rfc3339_opts(SecondsFormat::Millis, true),
    })
}

/// `TypeError: ...` with its stack, from CDP's `ExceptionDetails`.
pub(crate) fn exception(details: &Value) -> String {
    match &details["exception"] {
        Value::Null => details["text"].as_str().unwrap_or("unknown error").to_owned(),
        thrown => remote_object(thrown),
    }
}

/// A CDP `RemoteObject` the way a console shows it.
fn remote_object(object: &Value) -> String {
    match &object["value"] {
        Value::String(text) => return text.clone(),
        Value::Null => {}
        value => return value.to_string(),
    }
    if let Some(preview) = object.get("preview").filter(|_| object["subtype"] != "error") {
        return preview_text(preview);
    }
    ["unserializableValue", "description", "subtype", "type"]
        .iter()
        .find_map(|key| object[key].as_str())
        .unwrap_or_default()
        .to_owned()
}

fn preview_text(preview: &Value) -> String {
    let is_array = preview["subtype"] == "array";
    let Some(properties) = preview["properties"].as_array() else {
        return preview["description"].as_str().unwrap_or_default().to_owned();
    };
    let mut parts: Vec<String> = properties
        .iter()
        .map(|p| {
            let value = p["value"].as_str().unwrap_or_default();
            let value = if p["type"] == "string" { format!("{value:?}") } else { value.to_owned() };
            match &p["name"] {
                Value::String(name) if !is_array => format!("{name}: {value}"),
                _ => value,
            }
        })
        .collect();
    if preview["overflow"] == true {
        parts.push("…".into());
    }
    let text = parts.join(", ");
    match preview["description"].as_str() {
        _ if is_array => format!("[{text}]"),
        None | Some("Object") => format!("{{{text}}}"),
        Some(class) => format!("{class} {{{text}}}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn console_calls() {
        let params = json!({
            "type": "warning", "timestamp": 1_700_000_000_000.5,
            "args": [
                {"type": "string", "value": "안녕"},
                {"type": "number", "value": 3},
                {"type": "undefined"},
                {"type": "object", "subtype": "null", "value": null},
                {"type": "object", "description": "Object", "preview": {"description": "Object",
                    "properties": [{"name": "a", "type": "number", "value": "1"},
                                   {"name": "b", "type": "string", "value": "x"}]}},
                {"type": "object", "subtype": "array", "preview": {"subtype": "array",
                    "description": "Array(2)", "overflow": true,
                    "properties": [{"name": "0", "type": "number", "value": "1"}]}},
            ],
            "stackTrace": {"callFrames": [{"url": "http://x/a.js", "lineNumber": 4}]},
        });
        let entry = entry("Runtime.consoleAPICalled", &params).unwrap();
        assert_eq!(entry.text, r#"안녕 3 undefined null {a: 1, b: "x"} [1, …]"#);
        assert_eq!((entry.level.as_str(), entry.source.as_str()), ("warning", "console"));
        assert_eq!((entry.url.as_deref(), entry.line), (Some("http://x/a.js"), Some(5)));
        assert_eq!(entry.timestamp, "2023-11-14T22:13:20.000Z");
    }

    #[test]
    fn exceptions_and_browser_messages() {
        let thrown = json!({"timestamp": 1, "exceptionDetails": {"text": "Uncaught",
            "lineNumber": 0, "exception": {"type": "object", "subtype": "error",
            "description": "TypeError: no\n    at x", "preview": {}}}});
        let thrown = entry("Runtime.exceptionThrown", &thrown).unwrap();
        assert_eq!(thrown.text, "TypeError: no\n    at x");
        assert_eq!((thrown.source.as_str(), thrown.line), ("exception", Some(1)));
        let log = json!({"entry": {"level": "error", "text": "404", "url": "http://x/y"}});
        assert_eq!(entry("Log.entryAdded", &log).unwrap().source, "browser");
        assert!(entry("Page.loadEventFired", &json!({})).is_none());
    }

    #[test]
    fn keeps_the_last_entries() {
        let console = Console::default();
        let params = |text: String| json!({"entry": {"level": "info", "text": text}});
        for i in 0..MAX_ENTRIES + 5 {
            console.push(entry("Log.entryAdded", &params(i.to_string())).unwrap());
        }
        let entries = console.entries();
        assert_eq!((entries.len(), entries[0].text.as_str()), (MAX_ENTRIES, "5"));
        console.push(entry("Log.entryAdded", &params("가".repeat(9999))).unwrap());
        assert_eq!(console.entries().last().unwrap().text.chars().count(), MAX_TEXT_CHARS + 1);
    }
}
