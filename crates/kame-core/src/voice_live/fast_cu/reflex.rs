//! Only complete, single-action utterances should bypass planning.
use kame_protocol::{ComputerUseAction as Action, Os};

pub(super) fn try_match(goal: &str, os: Os) -> Option<Action> {
    let raw = goal.trim();
    if raw.contains(['\n', '\r']) {
        return None;
    }
    let raw = raw.trim_end_matches(['.', '!', '?', ',', '。', '！', '？']).trim();
    let lower = raw.to_ascii_lowercase();
    let mac = os == Os::Macos;
    let modifier = if mac { "cmd" } else { "ctrl" };
    let compact = lower.replace(' ', "");
    let command = ["주세요", "줘요", "줄래요", "줄래", "줘"]
        .iter()
        .find_map(|s| compact.strip_suffix(s))
        .unwrap_or(&compact);
    let keys = match command {
        "복사" | "복사해" | "copy" => "mod+c",
        "붙여넣기" | "붙여넣어" | "paste" => "mod+v",
        "잘라내기" | "잘라내" | "cut" => "mod+x",
        "실행취소" | "실행취소해" | "되돌려" | "undo" => "mod+z",
        "다시실행" | "다시실행해" | "redo" => {
            if mac {
                "cmd+shift+z"
            } else {
                "ctrl+y"
            }
        }
        "전체선택" | "전체선택해" | "selectall" => "mod+a",
        "엔터" | "엔터쳐" | "enter" | "pressenter" => "enter",
        "탭닫아" | "closetab" => "mod+w",
        "창닫아" | "closewindow" => {
            if mac {
                "cmd+shift+w"
            } else {
                "alt+f4"
            }
        }
        "새탭" | "새탭열어" | "newtab" | "opennewtab" => "mod+t",
        "새로고침" | "새로고침해" | "refresh" | "reload" => "mod+r",
        "뒤로" | "back" | "goback" => {
            if mac {
                "cmd+["
            } else {
                "alt+left"
            }
        }
        "앞으로" | "forward" | "goforward" => {
            if mac {
                "cmd+]"
            } else {
                "alt+right"
            }
        }
        "저장" | "저장해" | "save" => "mod+s",
        "찾기" | "검색창" | "find" => "mod+f",
        "esc" | "escape" | "닫아" => "esc",
        "스페이스" | "일시정지" | "재생" | "space" | "pause" | "play" => "space",
        _ => "",
    };
    if !keys.is_empty() {
        return Some(Action::Hotkey {
            keys: keys.split('+').map(|k| if k == "mod" { modifier } else { k }.into()).collect(),
        });
    }
    let (lines, direction) = if let Some(rest) = command.strip_prefix("조금") {
        (3, rest)
    } else if let Some(rest) = command.strip_prefix("많이") {
        (20, rest)
    } else {
        (8, command)
    };
    let delta_y = match direction {
        "아래로내려"
        | "밑으로내려"
        | "내려"
        | "아래로스크롤"
        | "밑으로스크롤"
        | "아래로스크롤해"
        | "밑으로스크롤해"
        | "scrolldown" => -lines,
        "위로올려" | "올려" | "위로스크롤" | "위로스크롤해" | "scrollup" => lines,
        _ => 0,
    };
    if delta_y != 0 {
        // Scroll within the main content area without requesting a screen capture.
        return Some(Action::Scroll { x: 400, y: 300, delta_x: 0, delta_y });
    }

    if let Some(url) = web(raw) {
        return Some(url);
    }
    if [
        "켜서",
        "켜고",
        "열고",
        "열어서",
        "실행하고",
        "실행해서",
        "띄우고",
        "띄워서",
        "클릭하고",
        "검색하고",
        "입력하고",
        "복사하고",
        "붙여넣고",
        "닫고",
        "저장하고",
        "누르고",
        "내리고",
        "올리고",
        "적고",
        "그리고",
        "한다음",
        "한뒤",
        "한후",
    ]
    .iter()
    .any(|part| compact.contains(part))
        || lower.split_whitespace().any(|w| matches!(w, "and" | "then" | "after" | "also"))
    {
        return None;
    }
    let polite = ["주세요", "줘요", "줄래요", "줄래", "줘"]
        .iter()
        .find_map(|s| raw.strip_suffix(s))
        .unwrap_or(raw)
        .trim_end();
    for suffix in ["입력해", "적어", "쳐"] {
        if let Some(prefix) = polite.strip_suffix(suffix) {
            let text = prefix.trim_end().strip_suffix("라고")?.trim();
            if text.is_empty()
                || ["켜", "열어", "실행", "클릭", "검색해", "open "]
                    .iter()
                    .any(|v| text.to_ascii_lowercase().contains(v))
            {
                return None;
            }
            return Some(Action::TypeText { text: text.into() });
        }
    }
    let target = if lower.starts_with("open ") {
        raw[5..].trim()
    } else {
        let name = ["실행해", "열어", "켜"]
            .iter()
            .find_map(|v| polite.strip_suffix(v))?
            .trim();
        name.strip_suffix(['을', '를']).unwrap_or(name).trim()
    };
    if let Some(url) = web(target) {
        return Some(url);
    }
    if target.is_empty()
        || target.len() > 80
        || !target.chars().all(|c| c.is_alphanumeric() || " .-_+".contains(c))
    {
        return None;
    }
    let alias = target.to_ascii_lowercase().replace(' ', "");
    let app = match alias.as_str() {
        "메모장" | "메모" | "notes" | "notepad" => {
            if os == Os::Windows {
                "notepad"
            } else {
                "Notes"
            }
        }
        "크롬" | "구글크롬" | "chrome" | "googlechrome" => "Google Chrome",
        "사파리" | "safari" => "Safari",
        "파인더" | "finder" => "Finder",
        "터미널" | "terminal" => "Terminal",
        "카톡" | "카카오톡" | "kakaotalk" => "KakaoTalk",
        "슬랙" | "slack" => "Slack",
        "디스코드" | "discord" => "Discord",
        "파폭" | "파이어폭스" | "firefox" => "Firefox",
        "계산기" | "calculator" => "Calculator",
        "설정" | "시스템설정" | "settings" | "systemsettings" => {
            if mac {
                "System Settings"
            } else {
                "Settings"
            }
        }
        "브이에스코드" | "vscode" | "visualstudiocode" => "Visual Studio Code",
        "유튜브" | "youtube" => "https://www.youtube.com",
        "네이버" | "naver" => "https://www.naver.com",
        "구글" | "google" => "https://www.google.com",
        "지메일" | "gmail" => "https://mail.google.com",
        "깃허브" | "github" => "https://github.com",
        _ if (target.contains(' ')
            && !target.split_whitespace().all(|word| word.starts_with(char::is_uppercase)))
            || target.starts_with(['-', '.'])
            || ["열어", "실행해", "켜", "클릭", "검색해"].iter().any(|v| target.contains(v)) =>
        {
            return None
        }
        _ => target,
    };
    Some(Action::Open { target: app.into() })
}

fn web(target: &str) -> Option<Action> {
    if !(target.starts_with("https://") || target.starts_with("http://"))
        || target.contains(char::is_whitespace)
    {
        return None;
    }
    reqwest::Url::parse(target).ok()?.host_str()?;
    Some(Action::Open { target: target.into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn apps_and_pages() {
        for (goal, target) in [
            ("메모장 켜", "Notes"),
            ("메모장 켜줘.", "Notes"),
            ("크롬 열어주세요!", "Google Chrome"),
            ("유튜브 열어줄래?", "https://www.youtube.com"),
            ("크롬 열어줘", "Google Chrome"),
            ("사파리 실행해", "Safari"),
            ("카톡 켜", "KakaoTalk"),
            ("파폭 열어", "Firefox"),
            ("시스템 설정 열어", "System Settings"),
            ("open VSCode", "Visual Studio Code"),
            ("Open Figma", "Figma"),
            ("open Microsoft Word", "Microsoft Word"),
            ("노션을 열어", "노션"),
            ("유튜브 열어", "https://www.youtube.com"),
            ("open Gmail", "https://mail.google.com"),
            ("https://example.org/A?q=Z", "https://example.org/A?q=Z"),
            ("open https://example.org/A", "https://example.org/A"),
        ] {
            assert_eq!(
                try_match(goal, Os::Macos),
                Some(Action::Open { target: target.into() }),
                "{goal}"
            );
        }
        assert_eq!(
            try_match("메모 켜", Os::Windows),
            Some(Action::Open { target: "notepad".into() })
        );
    }
    #[test]
    fn single_inputs() {
        for (goal, os, keys) in [
            ("복사해", Os::Windows, "ctrl+c"),
            ("복사해 주세요.", Os::Macos, "cmd+c"),
            ("붙여넣어", Os::Macos, "cmd+v"),
            ("select all", Os::Linux, "ctrl+a"),
            ("창 닫아", Os::Windows, "alt+f4"),
            ("엔터 쳐", Os::Macos, "enter"),
            ("새 탭", Os::Macos, "cmd+t"),
            ("ESC", Os::Windows, "esc"),
        ] {
            assert_eq!(
                try_match(goal, os),
                Some(Action::Hotkey { keys: keys.split('+').map(String::from).collect() })
            );
        }
        for (goal, y) in [
            ("조금 내려", -3),
            ("많이 올려", 20),
            ("밑으로 스크롤", -8),
            ("위로 올려", 8),
            ("scroll down", -8),
        ] {
            assert!(
                matches!(try_match(goal,Os::Macos),Some(Action::Scroll{delta_y,..}) if delta_y==y)
            );
        }
        for ending in ["입력해", "적어줘", "쳐줘"] {
            assert_eq!(
                try_match(&format!("Hi  세상이라고 {ending}"), Os::Macos),
                Some(Action::TypeText { text: "Hi  세상이".into() })
            );
        }
    }
    #[test]
    fn defer_ambiguous_or_multiple_steps() {
        for goal in [
            "",
            "open ",
            "open file:///etc",
            "open Chrome and search",
            "open Chrome then open Slack",
            "메모장 켜서 안녕이라고 적어줘",
            "크롬 열고 유튜브 검색해",
            "켜고 메뉴 클릭해",
            "메모열고크롬켜",
            "카톡 열어 메모라고 입력해",
            "실행하고 사파리 열어",
            "안녕 입력해",
            "붙여넣고 엔터",
            "복사하고 안녕이라고 적어줘",
            "검색해줘",
            "저장해\n닫아",
            "https://example.org 열고 클릭해",
        ] {
            assert_eq!(try_match(goal, Os::Macos), None, "{goal}");
        }
    }
}
