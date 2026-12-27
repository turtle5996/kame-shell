//! Turns Markdown written for a screen into text that is pleasant to hear.

const CODE_NOTICE: &str = "코드는 화면을 확인하세요.";
const MAX_CHARS: usize = 1500;
/// What follows is not looked at: far more than is ever said, and it bounds the
/// time that odd texts take.
const MAX_INPUT_BYTES: usize = 100_000;
/// Longer link texts and addresses are not links, for the same reason.
const MAX_LINK_BYTES: usize = 2048;

/// Replaces code blocks with a short notice, drops Markdown syntax and URLs, and
/// keeps about the first 1,500 characters.
pub fn clean_for_speech(markdown: &str) -> String {
    let mut end = markdown.len().min(MAX_INPUT_BYTES);
    while !markdown.is_char_boundary(end) {
        end -= 1;
    }
    let text = markdown[..end].replace("\r\n", "\n");
    let mut lines: Vec<String> = Vec::new();
    let mut rest = text.as_str();
    loop {
        let block = find_code_block(rest);
        let prose = block.as_ref().map_or(rest, |b| &rest[..b.start]);
        lines.extend(prose.lines().map(clean_line).filter(|line| !line.is_empty()));
        let Some(block) = block else { break };
        if lines.last().is_none_or(|line| line != CODE_NOTICE) {
            lines.push(CODE_NOTICE.into());
        }
        rest = &rest[block.end..];
    }
    shorten(lines.join("\n"))
}

/// The next fenced block. One that is never closed, as in a reply that was cut
/// off, reaches to the end.
fn find_code_block(text: &str) -> Option<std::ops::Range<usize>> {
    let mut line_start = 0;
    for line in text.split_inclusive('\n') {
        let fence = if is_fence(line, '~', 3) { '~' } else { '`' };
        let open = if fence == '~' { line.find("~~~") } else { line.find("```") };
        if let Some(open) = open {
            let length = run(&line[open..], fence);
            let info = open + length;
            // ```` ```x``` ```` within a line.
            if fence == '`' {
                if let Some(close) = line[info..].find(&"`".repeat(length)) {
                    let close = info + close;
                    let end = close + run(&line[close..], fence);
                    return Some(line_start + open..line_start + end);
                }
            }
            let mut end = line_start + line.len();
            for inner in text[end..].split_inclusive('\n') {
                end += inner.len();
                if is_fence(inner, fence, length) && inner.trim().chars().all(|c| c == fence) {
                    break;
                }
            }
            return Some(line_start + open..end);
        }
        line_start += line.len();
    }
    None
}

fn is_fence(line: &str, fence: char, length: usize) -> bool {
    run(line.trim_start(), fence) >= length
}

/// How often `c`, which is ASCII, is repeated at the start.
fn run(text: &str, c: char) -> usize {
    text.len() - text.trim_start_matches(c).len()
}

fn clean_line(line: &str) -> String {
    let mut line = line.trim();
    // Markers can be nested, as in `> - **text**`.
    loop {
        let heading = run(line, '#');
        let stripped = if (1..=6).contains(&heading) && !line[heading..].starts_with(is_word) {
            Some(&line[heading..])
        } else {
            ["> ", "- ", "* ", "+ ", "[ ] ", "[x] ", "[X] "]
                .iter()
                .find_map(|marker| line.strip_prefix(marker))
                .or_else(|| line.strip_prefix('>'))
        };
        match stripped {
            Some(rest) => line = rest.trim_start(),
            None => break,
        }
    }
    // Rules and the second row of tables.
    if line.chars().all(|c| matches!(c, '-' | '*' | '_' | '=' | '|' | ':' | ' ')) {
        return String::new();
    }
    let cells: String;
    if line.starts_with('|') {
        let filled = line.split('|').map(str::trim).filter(|cell| !cell.is_empty());
        cells = filled.collect::<Vec<_>>().join(", ");
        line = &cells;
    }
    let text = strip_emphasis(&strip_urls(&strip_actions(&strip_links(line))));
    let text = text.replace("<>", "").replace("()", "").replace("[]", "");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric()
}

/// `[text](url)` and `![text](url)` become `text`.
fn strip_links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let (before, link) = rest.split_at(open);
        let Some((text, after)) = split_link(link) else {
            out.push_str(before);
            out.push('[');
            rest = &link[1..];
            continue;
        };
        out.push_str(before.strip_suffix('!').unwrap_or(before));
        // An image can be the text of a link.
        let inner = text.strip_prefix("![").and_then(|alt| alt.split(']').next());
        out.push_str(inner.unwrap_or(text));
        rest = after;
    }
    out + rest
}

/// Drops what is done rather than said, as in `[웃으며] 안녕`, but keeps `a[i]`,
/// `[1]` and the words of `` `[section]` ``.
fn strip_actions(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let (before, group) = rest.split_at(open);
        out.push_str(before);
        let index = out.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        let end = closing(group, b'[', b']').filter(|_| !index);
        let Some(end) = end.filter(|&end| group[..end].contains(char::is_alphabetic)) else {
            out.push('[');
            rest = &group[1..];
            continue;
        };
        if out.ends_with('`') {
            out.push_str(&group[1..end]);
        }
        rest = &group[end + 1..];
    }
    out + rest
}

/// The text of the link at the start and what follows it.
fn split_link(link: &str) -> Option<(&str, &str)> {
    let text_end = closing(link, b'[', b']')?;
    let target = &link[text_end + 1..];
    if !target.starts_with('(') {
        return None;
    }
    let target_end = closing(target, b'(', b')')?;
    Some((&link[1..text_end], &target[target_end + 1..]))
}

/// Where the bracket at the start is closed.
fn closing(text: &str, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0;
    for (at, byte) in text.bytes().enumerate().take(MAX_LINK_BYTES) {
        if byte == open {
            depth += 1;
        } else if byte == close {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

fn strip_urls(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find("http") {
        let (before, url) = rest.split_at(at);
        out.push_str(before);
        if !url.starts_with("http://") && !url.starts_with("https://") {
            out.push_str("http");
            rest = &url["http".len()..];
            continue;
        }
        // Korean particles follow without a space: `https://a.b에서`.
        let ends = |c: char| !c.is_ascii_graphic() || "<>\"'`()[]{}*|".contains(c);
        let length = url.find(ends).unwrap_or(url.len());
        // The end of the sentence is not part of the address.
        let length = url[..length].trim_end_matches(['.', ',', ';', ':', '!', '?']).len();
        rest = &url[length..];
    }
    out + rest
}

/// Drops the marks of bold, italic, code and struck text, but keeps `a * b`
/// and `snake_case`.
fn strip_emphasis(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    for (i, &c) in chars.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| chars[i]);
        let after = chars.get(i + 1).copied();
        let blank = |c: Option<char>| c.is_some_and(char::is_whitespace);
        let word = |c: Option<char>| c.is_some_and(is_word);
        let dropped = match c {
            '`' => true,
            '*' => !(blank(before) && blank(after)),
            '_' => !(word(before) && word(after)),
            '~' => before == Some('~') || after == Some('~'),
            '\\' => after.is_some_and(|c| "*_`#[]()~>\\".contains(c)),
            _ => false,
        };
        if !dropped {
            out.push(c);
        }
    }
    out
}

/// Ends with a whole sentence if there is one in the second half, or else a word.
fn shorten(text: String) -> String {
    let Some((end, _)) = text.char_indices().nth(MAX_CHARS) else {
        return text;
    };
    let head = &text[..end];
    let half = end / 2;
    let sentence = head
        .char_indices()
        .filter(|&(at, c)| {
            let next = text[at + c.len_utf8()..].chars().next();
            c == '\n'
                || c == '。'
                || matches!(c, '.' | '!' | '?') && next.is_none_or(char::is_whitespace)
        })
        .map(|(at, c)| at + c.len_utf8())
        .next_back();
    let cut = sentence.filter(|&at| at > half);
    let cut = cut.or_else(|| head.rfind(char::is_whitespace).filter(|&at| at > half));
    head[..cut.unwrap_or(end)].trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(markdown: &str, spoken: &str) {
        assert_eq!(clean_for_speech(markdown), spoken, "{markdown}");
    }

    #[test]
    fn code_blocks_become_one_notice() {
        check(
            "수정했습니다.\n\n```rust\nfn main() {}\n```\n\n~~~\nls\n~~~\n```\nx\n```\n끝입니다.",
            "수정했습니다.\n코드는 화면을 확인하세요.\n끝입니다.",
        );
        check(
            "```sh\na\n```\n다음\n```sh\nb\n```",
            "코드는 화면을 확인하세요.\n다음\n코드는 화면을 확인하세요.",
        );
        // Cut off, indented in a list, inside another fence, and on one line.
        check("보세요\n```js\nlet a = 1;", "보세요\n코드는 화면을 확인하세요.");
        check("- 실행:\n  ```sh\n  ls\n  ```\n- 끝", "실행:\n코드는 화면을 확인하세요.\n끝");
        check("````md\n```\nx\n```\n````\n끝", "코드는 화면을 확인하세요.\n끝");
        check("앞 ```a = 1``` 뒤", "앞\n코드는 화면을 확인하세요.\n뒤");
    }

    #[test]
    fn markdown_is_dropped() {
        check(
            "## 결과 요약\n\n**굵게** 그리고 *기울임*, `cargo test`",
            "결과 요약\n굵게 그리고 기울임, cargo test",
        );
        check("> - [x] ~~취소~~ __완료__\n---\n1. 하나", "취소 완료\n1. 하나");
        check("| 이름 | 값 |\n|---|:-:|\n| 속도 | 빠름 |", "이름, 값\n속도, 빠름");
        check(r"snake_case, 2 * 3, C#, #42, \*별\*", "snake_case, 2 * 3, C#, #42, 별");
        check("", "");
        check("***", "");
    }

    #[test]
    fn links_and_urls() {
        check("[문서](https://docs.rs/a_(b)) 참고, ![로고](x.png)", "문서 참고, 로고");
        check("[![빌드](b.svg)](https://ci) 통과", "빌드 통과");
        check("https://example.com/a?b=1에서 확인하세요.", "에서 확인하세요.");
        check("주소는 <https://a.b>(http://c.d/e). http 서버", "주소는 . http 서버");
        check("[https://a.b](https://a.b) 끝", "끝");
    }

    #[test]
    fn actions_are_not_said() {
        check("[캐릭터 상호작용] 안녕하세요!", "안녕하세요!");
        check("안녕[웃음][손을 [크게] 흔든다] 반가워 **[끄덕]**", "안녕 반가워");
        check("[캐릭터 상호작용]", "");
        check("배열 a[0], a[i] 과 [1], `[dependencies]`", "배열 a[0], a[i] 과 [1], dependencies");
        check("[닫히지 않음", "[닫히지 않음");
    }

    #[test]
    fn long_texts_end_with_a_sentence() {
        let spoken = clean_for_speech(&"안녕하세요 반갑습니다. ".repeat(500));
        let length = spoken.chars().count();
        assert!((1400..=MAX_CHARS).contains(&length), "{length}");
        assert!(spoken.ends_with("반갑습니다."));
        assert_eq!(clean_for_speech(&"가".repeat(5000)).chars().count(), MAX_CHARS);
        // Must not take long.
        let started = std::time::Instant::now();
        clean_for_speech(&"[".repeat(1_000_000));
        clean_for_speech(&"`".repeat(1_000_000));
        clean_for_speech(&"``` ~".repeat(200_000));
        clean_for_speech(&"가".repeat(1_000_000));
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    }
}
