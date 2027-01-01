//! Saying the answers of a live call with the TTS of the voice settings, one
//! sentence after the other, while the call goes on.

use base64::{engine::general_purpose::STANDARD, Engine};
use kame_protocol::{LiveServerMsg, VoiceSettings};
use kame_voice::{clean_for_speech, ApiKeys, Speech, VoiceError};
use std::{collections::VecDeque, path::PathBuf, sync::Arc, time::Duration};
use tokio::{task::JoinSet, time::Instant};

/// What goes on for longer without an end is cut, not to wait for it.
const MAX_CHARS: usize = 200;
/// A guess at how long one character takes at the normal speed. The audio may be
/// of any format, so its length is not read from it.
const CHAR_TIME: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 150 });
const FAILED: &str = "TTS 음성 합성에 실패했습니다. 음성 설정을 확인하세요.";

/// Puts the pieces of a transcript together into sentences.
#[derive(Default)]
pub(super) struct Splitter {
    buffer: String,
}

impl Splitter {
    /// Gives the sentences that are complete now.
    pub fn push(&mut self, piece: &str) -> Vec<String> {
        self.buffer.push_str(piece);
        let mut done = Vec::new();
        while let Some(end) = self.end() {
            let rest = self.buffer.split_off(end);
            done.extend(sayable(&std::mem::replace(&mut self.buffer, rest)));
        }
        done
    }

    pub fn flush(&mut self) -> Option<String> {
        sayable(&std::mem::take(&mut self.buffer))
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
    }

    /// Where the first sentence ends, if it does.
    fn end(&self) -> Option<usize> {
        let mut chars = self.buffer.char_indices().peekable();
        let (mut count, mut pause) = (0, None);
        // `[웃는다. 손을 흔든다.]` can only be left out as a whole.
        let mut in_brackets = false;
        while let Some((at, c)) = chars.next() {
            let after = at + c.len_utf8();
            count += 1;
            if count > MAX_CHARS {
                return Some(pause.unwrap_or(at));
            }
            match c {
                '[' => in_brackets = true,
                ']' => in_brackets = false,
                '\n' => return Some(after),
                _ if in_brackets => {}
                '。' | '！' | '？' | '…' => return Some(after),
                // Not in `3.5`, `...` or an address, as far as one can tell yet.
                '.' | '!' | '?' if chars.peek().is_some_and(|(_, next)| next.is_whitespace()) => {
                    return Some(after)
                }
                c if c == ',' || c.is_whitespace() => pause = Some(after),
                _ => {}
            }
        }
        None
    }
}

fn sayable(text: &str) -> Option<String> {
    text.contains(char::is_alphanumeric).then(|| text.trim().to_owned())
}

struct Voice {
    settings: VoiceSettings,
    keys: ApiKeys,
    voices_dir: PathBuf,
}

/// The queue of what TTS has to say. The default one says nothing.
#[derive(Default)]
pub(super) struct Speaker {
    voice: Option<Arc<Voice>>,
    waiting: VecDeque<String>,
    /// At most one, so that the order stays. Dropping it stops the synthesis.
    running: JoinSet<(String, Result<Speech, VoiceError>)>,
    /// When what was sent has probably been played.
    played_at: Option<Instant>,
    /// A failure was told in this turn.
    told: bool,
}

impl Speaker {
    pub fn new(settings: VoiceSettings, keys: ApiKeys, voices_dir: PathBuf) -> Self {
        let voice = Some(Arc::new(Voice { settings, keys, voices_dir }));
        Self { voice, ..Default::default() }
    }

    pub fn say(&mut self, sentence: String) {
        self.waiting.push_back(sentence);
        self.start();
    }

    /// Whether something is still being made.
    pub fn busy(&self) -> bool {
        !self.running.is_empty()
    }

    fn start(&mut self) {
        let Some(voice) = &self.voice else { return };
        while !self.busy() {
            let Some(sentence) = self.waiting.pop_front() else { return };
            // Such as a piece of code, which is not read out.
            if !clean_for_speech(&sentence).contains(char::is_alphanumeric) {
                continue;
            }
            let voice = voice.clone();
            self.running.spawn(async move {
                let Voice { settings, keys, voices_dir } = &*voice;
                let speech = kame_voice::synthesize(settings, keys, voices_dir, &sentence).await;
                (sentence, speech)
            });
        }
    }

    /// What to tell the client about the next sentence, which may be nothing.
    /// `None` if there is none to wait for. Safe to cancel.
    pub async fn next(&mut self) -> Option<Option<LiveServerMsg>> {
        let finished = self.running.join_next().await?;
        self.start();
        let message = match finished {
            Ok((sentence, Ok(speech))) => {
                self.sent(&sentence);
                let data = STANDARD.encode(&speech.audio);
                Some(LiveServerMsg::Speech { mime_type: speech.mime_type, data })
            }
            Ok((_, Err(error))) => self.failure(&error.to_string()),
            Err(error) => self.failure(&error.to_string()),
        };
        Some(message)
    }

    fn failure(&mut self, reason: &str) -> Option<LiveServerMsg> {
        tracing::warn!(reason, "could not say a sentence of a live call");
        let first = !std::mem::replace(&mut self.told, true);
        first.then(|| LiveServerMsg::Error { message: FAILED.into() })
    }

    fn sent(&mut self, sentence: &str) {
        let rate = self.voice.as_ref().map_or(1.0, |v| v.settings.speech_rate);
        let length = sentence.chars().count() as u32;
        let length = (CHAR_TIME * length).div_f32(kame_voice::clamp_rate(rate));
        let after = self.played_at.map_or_else(Instant::now, |at| at.max(Instant::now()));
        self.played_at = Some(after + length);
    }

    /// When the call can end, if it is not before `wanted` nor after `latest`.
    pub fn done_by(&self, wanted: Instant, latest: Instant) -> Instant {
        if self.busy() {
            return latest;
        }
        self.played_at.map_or(wanted, |at| at.clamp(wanted, latest))
    }

    pub fn new_turn(&mut self) {
        self.told = false;
    }

    /// Forgets what was not sent yet.
    pub fn interrupt(&mut self) {
        self.waiting.clear();
        self.running = JoinSet::new();
        self.played_at = None;
        self.told = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(pieces: &[&str]) -> Vec<String> {
        let mut splitter = Splitter::default();
        let mut sentences: Vec<_> = pieces.iter().flat_map(|p| splitter.push(p)).collect();
        sentences.extend(splitter.flush());
        sentences
    }

    #[test]
    fn sentences_end_at_punctuation() {
        assert_eq!(
            split(&["안녕하", "세요. 반가", "워요! 네?"]),
            ["안녕하세요.", "반가워요!", "네?"]
        );
        assert_eq!(
            split(&["好。네！응？음…끝\n다음"]),
            ["好。", "네！", "응？", "음…", "끝", "다음"]
        );
        // Only once it is known what follows.
        let mut splitter = Splitter::default();
        assert!(splitter.push("끝.").is_empty());
        assert_eq!(splitter.push(" "), ["끝."]);
        assert_eq!(splitter.flush(), None);
    }

    #[test]
    fn numbers_and_addresses_stay_whole() {
        assert_eq!(split(&["값은 3", ".", "5, v0.", "2입니다"]), ["값은 3.5, v0.2입니다"]);
        assert_eq!(split(&["음.", ".", ". 좋아"]), ["음...", "좋아"]);
        assert_eq!(split(&["https://a.", "b/c?d=1 를 보세요"]), ["https://a.b/c?d=1 를 보세요"]);
    }

    #[test]
    fn bracketed_actions_stay_whole() {
        assert_eq!(
            split(&["[웃는다. 손을", " 흔든다…] 안녕! 네"]),
            ["[웃는다. 손을 흔든다…] 안녕!", "네"]
        );
        assert_eq!(split(&["[닫히지 않음. 네\n다음"]), ["[닫히지 않음. 네", "다음"]);
    }

    #[test]
    fn overlong_text_is_cut() {
        let words = "가나 ".repeat(100);
        let pieces = split(&[&words]);
        assert_eq!(pieces.len(), 2);
        assert!(pieces.iter().all(|p| p.chars().count() <= MAX_CHARS && p.ends_with("가나")));
        let comma = format!("{},{}", "a".repeat(150), "b".repeat(100));
        assert_eq!(split(&[&comma]), [format!("{},", "a".repeat(150)), "b".repeat(100)]);
        let solid = "한".repeat(450);
        let lengths: Vec<_> = split(&[&solid]).iter().map(|p| p.chars().count()).collect();
        assert_eq!(lengths, [200, 200, 50]);
    }

    #[test]
    fn what_cannot_be_said_is_skipped() {
        assert!(split(&["… ! \n ?? ", "- "]).is_empty());
        let mut splitter = Splitter::default();
        splitter.push("버릴 말");
        splitter.clear();
        assert_eq!(splitter.flush(), None);
    }
}
