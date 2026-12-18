//! The keys that can be pressed, as `Input.dispatchKeyEvent` wants them.

use serde_json::{json, Value};

/// `KeyboardEvent.key`, `.code`, `.keyCode`, and the text that the key types.
const NAMED: [(&str, &str, u32, &str); 15] = [
    ("Enter", "Enter", 13, "\r"),
    ("Backspace", "Backspace", 8, ""),
    ("Tab", "Tab", 9, ""),
    ("Escape", "Escape", 27, ""),
    ("Delete", "Delete", 46, ""),
    ("Insert", "Insert", 45, ""),
    ("ArrowLeft", "ArrowLeft", 37, ""),
    ("ArrowUp", "ArrowUp", 38, ""),
    ("ArrowRight", "ArrowRight", 39, ""),
    ("ArrowDown", "ArrowDown", 40, ""),
    ("PageUp", "PageUp", 33, ""),
    ("PageDown", "PageDown", 34, ""),
    ("End", "End", 35, ""),
    ("Home", "Home", 36, ""),
    (" ", "Space", 32, " "),
];

#[derive(Debug, PartialEq)]
pub(crate) struct Key {
    key: String,
    code: String,
    key_code: u32,
    text: String,
}

impl Key {
    /// Finds one by its name, or makes one for a single character.
    pub fn named(name: &str) -> Option<Self> {
        if let Some((key, code, key_code, text)) =
            NAMED.into_iter().find(|(key, code, ..)| [*key, *code].contains(&name))
        {
            let (key, code, text) = (key.into(), code.into(), text.into());
            return Some(Self { key, code, key_code, text });
        }
        let mut chars = name.chars();
        let (Some(char), None) = (chars.next(), chars.next()) else { return None };
        if char.is_control() {
            return None;
        }
        let upper = char.to_ascii_uppercase();
        let (code, key_code) = match upper {
            'A'..='Z' => (format!("Key{upper}"), upper.into()),
            '0'..='9' => (format!("Digit{upper}"), upper.into()),
            // It depends on the layout of the keyboard.
            _ => (String::new(), 0),
        };
        Some(Self { key: name.into(), code, key_code, text: name.into() })
    }

    /// Pressing it, and letting it go.
    pub fn events(&self) -> [Value; 2] {
        let Self { key, code, key_code, text } = self;
        let up = json!({"type": "keyUp", "key": key, "code": code,
            "windowsVirtualKeyCode": key_code});
        let mut down = up.clone();
        down["type"] = "keyDown".into();
        if !text.is_empty() {
            down["text"] = text.as_str().into();
        }
        [down, up]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let [down, up] = Key::named("Enter").unwrap().events();
        assert_eq!(
            down,
            json!({"type": "keyDown", "key": "Enter", "code": "Enter",
                "windowsVirtualKeyCode": 13, "text": "\r"})
        );
        assert_eq!((&up["type"], up.get("text")), (&json!("keyUp"), None));
        assert_eq!(Key::named("Tab").unwrap().events()[0].get("text"), None);
        assert_eq!(Key::named("Space"), Key::named(" "));
        for (name, code, key_code) in [("a", "KeyA", 65), ("Z", "KeyZ", 90), ("7", "Digit7", 55)] {
            let key = Key::named(name).unwrap();
            assert_eq!((&*key.code, key.key_code, &*key.text), (code, key_code, name));
        }
        assert_eq!(Key::named("한").unwrap().text, "한");
        for bad in ["", "Nope", "enter", "\n"] {
            assert_eq!(Key::named(bad), None, "{bad:?}");
        }
    }
}
