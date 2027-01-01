//! The expressions of the character on the screen.

pub(super) const EXPRESSIONS: [&str; 9] =
    ["neutral", "happy", "angry", "sad", "surprised", "shy", "thinking", "laugh", "wave"];
const MAX_AVATAR_EXPRESSIONS: usize = 64;
const MAX_EXPRESSION_LEN: usize = 128;

pub(crate) fn parse_expressions(raw: Option<String>) -> Vec<String> {
    let Some(raw) = raw else { return Vec::new() };
    let items: Vec<String> = serde_json::from_str::<Vec<String>>(&raw)
        .unwrap_or_else(|_| raw.split(',').map(str::to_owned).collect());
    let mut out = Vec::new();
    for item in items {
        let name = item.trim();
        if name.is_empty()
            || name.len() > MAX_EXPRESSION_LEN
            || name.eq_ignore_ascii_case("neutral")
            || out.iter().any(|existing: &String| existing.to_lowercase() == name.to_lowercase())
        {
            continue;
        }
        out.push(name.to_owned());
        if out.len() >= MAX_AVATAR_EXPRESSIONS {
            break;
        }
    }
    out
}

pub(crate) fn resolve_expression(raw: Option<&str>, available: &[String]) -> String {
    let trimmed = raw.map(str::trim).unwrap_or_default();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("neutral") {
        return "neutral".to_owned();
    }
    let lower = trimmed.to_lowercase();
    if let Some(found) = available.iter().find(|e| e.to_lowercase() == lower) {
        return found.clone();
    }
    if let Some(found) = EXPRESSIONS.iter().copied().find(|e| e.eq_ignore_ascii_case(trimmed)) {
        return found.to_owned();
    }
    if trimmed.len() <= MAX_EXPRESSION_LEN {
        trimmed.to_owned()
    } else {
        "neutral".to_owned()
    }
}
