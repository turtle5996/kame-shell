//! One player per live call. The websocket and the model share the same queue.
use super::{
    playlists::{self, MusicPlaylist, NewTrack},
    recommend_next, resolve_and_register, warm, MusicTrack,
};
use crate::{
    error::{AppError, Result},
    voice_live::dialect::ToolCall,
};
use futures::future::BoxFuture;
use kame_protocol::{LiveServerMsg, MusicQueueEntry};
use serde_json::Value;
use sqlx::SqlitePool;
use std::{collections::VecDeque, sync::Arc, time::Duration};
use uuid::Uuid;

/// Until a song has started, which is to go first.
const WARM_DELAY: Duration = Duration::from_secs(5);
const MAX_AUTO_SKIPS: usize = 5;

#[derive(Clone)]
struct QueueTrack {
    query: String,
    title: String,
    channel: Option<String>,
}

#[derive(Clone)]
struct Queue {
    playlist_id: String,
    playlist_name: String,
    items: Arc<[QueueTrack]>,
    index: usize,
    shuffle: bool,
}

impl Queue {
    fn new(list: MusicPlaylist, shuffle: bool, start_index: usize) -> Result<Self> {
        let mut items: Vec<_> = list
            .tracks
            .into_iter()
            .map(|track| QueueTrack {
                query: track.query,
                title: track.title,
                channel: track.channel,
            })
            .collect();
        if items.is_empty() {
            return Err(AppError::bad_request("재생목록이 비어 있습니다."));
        }
        let index = if shuffle {
            items.sort_by_cached_key(|_| Uuid::new_v4());
            0
        } else {
            start_index.min(items.len() - 1)
        };
        Ok(Self {
            playlist_id: list.id,
            playlist_name: list.name,
            items: items.into(),
            index,
            shuffle,
        })
    }

    fn next(&self) -> Option<Self> {
        let index = self.index + 1;
        (index < self.items.len()).then(|| Self { index, ..self.clone() })
    }

    fn shuffle_remaining(&mut self) -> bool {
        let rest_start = self.index + 1;
        if rest_start >= self.items.len() {
            return false;
        }
        let mut items: Vec<_> = self.items.iter().cloned().collect();
        items[rest_start..].sort_by_cached_key(|_| Uuid::new_v4());
        self.items = items.into();
        self.shuffle = true;
        true
    }

    fn entries(&self) -> Vec<MusicQueueEntry> {
        self.items
            .iter()
            .map(|item| MusicQueueEntry { title: item.title.clone(), channel: item.channel.clone() })
            .collect()
    }
}

struct Selection {
    track: MusicTrack,
    query: String,
    queue: Option<Queue>,
    skipped: usize,
}

async fn resolve(query: String, queue: Option<Queue>) -> Result<Selection> {
    let track = resolve_and_register(&query).await?;
    Ok(Selection { track, query, queue, skipped: 0 })
}

async fn resolve_queue(mut queue: Queue) -> Result<Selection> {
    let mut skipped = 0;
    loop {
        let query = queue.items[queue.index].query.clone();
        match resolve_and_register(&query).await {
            Ok(track) => return Ok(Selection { track, query, queue: Some(queue), skipped }),
            Err(err) if super::is_track_unavailable_error(&err) && skipped < MAX_AUTO_SKIPS => {
                tracing::warn!(
                    title = %queue.items[queue.index].title,
                    index = queue.index,
                    error = %err.message,
                    "skipping unavailable track in queue"
                );
                let Some(next) = queue.next() else {
                    return Err(err);
                };
                queue = next;
                skipped += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

type Search = BoxFuture<'static, Result<Selection>>;

#[derive(Default)]
pub(in crate::voice_live) struct Player {
    current: Option<(String, NewTrack)>,
    queue: Option<Queue>,
    paused: bool,
    autoplay: bool,
    history: VecDeque<String>,
    search: Option<(Option<ToolCall>, Search)>,
}

pub(in crate::voice_live) enum Command {
    Play(String),
    Playlist { key: String, shuffle: bool, start_index: usize, by_id: bool },
    ShuffleQueue,
    Next,
    Pause,
    Resume,
    Stop,
    Volume(f32),
    Autoplay(bool),
}

impl Command {
    pub(in crate::voice_live) fn tool(action: &str, args: &Value) -> Result<Self> {
        let text = |key: &str| args[key].as_str().unwrap_or_default().trim().to_owned();
        match action {
            "play" => Ok(Self::Play(text("query"))),
            "playlist_play" => Ok(Self::Playlist {
                key: text("playlist"),
                shuffle: args["shuffle"]
                    .as_bool()
                    .unwrap_or_else(|| text("shuffle").eq_ignore_ascii_case("true")),
                start_index: 0,
                by_id: false,
            }),
            "next" => Ok(Self::Next),
            "pause" => Ok(Self::Pause),
            "resume" => Ok(Self::Resume),
            "stop" => Ok(Self::Stop),
            "autoplay" => args["enabled"]
                .as_bool()
                .or_else(|| text("enabled").to_ascii_lowercase().parse().ok())
                .map(Self::Autoplay)
                .ok_or_else(|| {
                    AppError::bad_request("자동재생 여부를 true 또는 false로 지정하세요.")
                }),
            "volume" => args["volume"]
                .as_f64()
                .or_else(|| text("volume").trim_end_matches('%').parse().ok())
                .filter(|v| v.is_finite())
                .map(|v| Self::Volume((v.clamp(0.0, 100.0) / 100.0) as f32))
                .ok_or_else(|| AppError::bad_request("volume은 0~100 사이의 숫자여야 합니다.")),
            _ => Err(AppError::bad_request("알 수 없는 음악 명령입니다.")),
        }
    }
}

pub(in crate::voice_live) struct Applied {
    pub message: LiveServerMsg,
    pub text: String,
    pub summary: String,
}

fn control(
    action: &str,
    volume: Option<f32>,
    autoplay: Option<bool>,
    text: &str,
    summary: &str,
) -> Applied {
    Applied {
        message: LiveServerMsg::Music {
            action: action.into(),
            volume,
            autoplay,
            track_id: None,
            title: None,
            channel: None,
            duration_secs: None,
            url: None,
            playlist_id: None,
            playlist_name: None,
            queue_index: None,
            queue_len: None,
            queue_shuffled: None,
            queue_items: None,
        },
        text: text.into(),
        summary: summary.into(),
    }
}

impl Player {
    pub(in crate::voice_live) fn current_track(&self) -> Option<NewTrack> {
        self.current.as_ref().map(|(_, track)| track.clone())
    }

    pub(in crate::voice_live) fn ended(&self, id: Option<&str>) -> bool {
        self.search.is_none()
            && self.current.as_ref().is_some_and(|(current, _)| id.is_none_or(|id| current == id))
    }

    pub(in crate::voice_live) fn pending_call(&self) -> Option<&ToolCall> {
        self.search.as_ref()?.0.as_ref()
    }

    pub(in crate::voice_live) fn cancel(&mut self) -> Option<ToolCall> {
        self.search.take()?.0
    }

    // A new lookup supersedes the previous one. Keep the old playback until
    // the new selection is ready, so a failed search doesn't lose the queue.
    pub(in crate::voice_live) fn apply(
        &mut self,
        db: &SqlitePool,
        command: Command,
        call: Option<ToolCall>,
        cancel: impl FnOnce(ToolCall),
    ) -> Option<Applied> {
        if !matches!(
            command,
            Command::Volume(_) | Command::Resume | Command::Autoplay(_) | Command::ShuffleQueue
        ) {
            if let Some(old) = self.cancel() {
                cancel(old);
            }
        }
        let search: Search = match command {
            Command::Play(query) => Box::pin(resolve(query, None)),
            Command::Playlist { key, shuffle, start_index, by_id } => {
                let db = db.clone();
                Box::pin(async move {
                    let list = if by_id {
                        playlists::load(&db, Some(&key))
                            .await?
                            .pop()
                            .ok_or_else(|| AppError::not_found("playlist", &key))?
                    } else {
                        playlists::find(&db, &key).await?
                    };
                    let queue = Queue::new(list, shuffle, start_index)?;
                    resolve_queue(queue).await
                })
            }
            Command::ShuffleQueue => {
                let Some(queue) = self.queue.as_mut() else {
                    return Some(control(
                        "queue",
                        None,
                        None,
                        "셔플할 재생목록이 없습니다.",
                        "대기열 없음",
                    ));
                };
                queue.shuffle_remaining();
                let message = LiveServerMsg::Music {
                    action: "queue".into(),
                    track_id: None,
                    title: None,
                    channel: None,
                    duration_secs: None,
                    url: None,
                    volume: None,
                    autoplay: None,
                    playlist_id: Some(queue.playlist_id.clone()),
                    playlist_name: Some(queue.playlist_name.clone()),
                    queue_index: Some(queue.index),
                    queue_len: Some(queue.items.len()),
                    queue_shuffled: Some(queue.shuffle),
                    queue_items: Some(queue.entries()),
                };
                self.warm_next();
                return Some(Applied {
                    message,
                    text: "남은 재생목록 순서를 섞었습니다.".into(),
                    summary: "대기열 셔플".into(),
                });
            }
            Command::Next => {
                if let Some(queue) = self.queue.as_ref().and_then(Queue::next) {
                    Box::pin(resolve_queue(queue))
                } else if let Some(find) = self.recommend() {
                    Box::pin(async move {
                        let track = find.await?;
                        let query = track.url.clone().unwrap_or_else(|| track.title.clone());
                        Ok(Selection { track, query, queue: None, skipped: 0 })
                    })
                } else {
                    return Some(self.stop());
                }
            }
            Command::Autoplay(enabled) => {
                self.autoplay = enabled;
                self.warm_next();
                let (text, summary) = if enabled {
                    ("추천곡 자동재생을 켰습니다.", "자동재생 켜짐")
                } else {
                    ("추천곡 자동재생을 껐습니다.", "자동재생 꺼짐")
                };
                return Some(control("autoplay", None, Some(enabled), text, summary));
            }
            Command::Stop => return Some(self.stop()),
            Command::Pause => {
                self.paused = true;
                return Some(control(
                    "pause",
                    None,
                    None,
                    "음악을 일시 정지했습니다.",
                    "음악 일시 정지",
                ));
            }
            Command::Resume => {
                self.paused = false;
                return Some(control(
                    "resume",
                    None,
                    None,
                    "음악을 다시 재생합니다.",
                    "음악 다시 재생",
                ));
            }
            Command::Volume(value) => {
                let value = value.clamp(0.0, 1.0);
                let pct = (value * 100.0).round();
                return Some(control(
                    "volume",
                    Some(value),
                    None,
                    &format!("음악 볼륨을 {pct}%로 조절했습니다."),
                    &format!("볼륨 {pct}%"),
                ));
            }
        };
        self.search = Some((call, search));
        None
    }

    fn recommend(&self) -> Option<BoxFuture<'static, Result<MusicTrack>>> {
        let current = self.current_track().filter(|_| self.autoplay)?;
        let history: Vec<_> = self.history.iter().cloned().collect();
        Some(Box::pin(async move {
            recommend_next(
                Some(&current.query),
                current.title.as_deref(),
                current.channel.as_deref(),
                &history,
            )
            .await
        }))
    }

    /// Gets the next song ready while the current one plays.
    fn warm_next(&self) {
        // Tests count what is looked for.
        if cfg!(test) {
            return;
        }
        let find = match self.queue.as_ref().and_then(Queue::next) {
            Some(queue) => {
                let query = queue.items[queue.index].query.clone();
                Box::pin(async move { resolve_and_register(&query).await })
            }
            None => match self.recommend() {
                Some(find) => find,
                None => return,
            },
        };
        warm(async move {
            tokio::time::sleep(WARM_DELAY).await;
            find.await
        });
    }

    fn stop(&mut self) -> Applied {
        self.current = None;
        self.queue = None;
        self.paused = false;
        control("stop", None, None, "음악을 정지했습니다.", "음악 정지")
    }

    // Await in the session select loop so a microphone frame never has to
    // wait for an external search. Dropping this wait keeps the lookup alive.
    pub(in crate::voice_live) async fn wait(&mut self) -> (Option<ToolCall>, Result<Applied>) {
        let Some((_, search)) = &mut self.search else { return std::future::pending().await };
        let result = search.await;
        let (call, _) = self.search.take().unwrap();
        (call, result.map(|selection| self.play(selection)))
    }

    fn play(&mut self, Selection { track, query, queue, skipped }: Selection) -> Applied {
        let current = NewTrack::from_track(&track, &query);
        self.history.push_back(current.query.clone());
        if self.history.len() > 30 {
            self.history.pop_front();
        }
        self.current = Some((track.id.clone(), current));
        self.paused = false;
        self.queue = queue;
        self.warm_next();
        let queue = self.queue.as_ref();
        let label = match &track.channel {
            Some(ch) => format!("{} — {}", track.title, ch),
            None => track.title.clone(),
        };
        let mode = if queue.is_some_and(|q| q.shuffle) { "무작위 재생" } else { "재생" };
        let text = if skipped > 0 {
            format!(
                "이용 불가한 곡 {skipped}개를 건너뛰고 '{label}' {mode}을 요청했습니다. 실제 재생 중 오류가 나면 화면에 표시됩니다."
            )
        } else {
            format!(
                "'{label}' {mode}을 요청했습니다. 실제 재생 중 오류가 나면 화면에 표시됩니다."
            )
        };
        Applied {
            message: LiveServerMsg::Music {
                action: "play".into(),
                track_id: Some(track.id),
                title: Some(track.title),
                channel: track.channel,
                duration_secs: track.duration_secs,
                url: track.url,
                volume: None,
                autoplay: None,
                playlist_id: queue.map(|q| q.playlist_id.clone()),
                playlist_name: queue.map(|q| q.playlist_name.clone()),
                queue_index: queue.map(|q| q.index),
                queue_len: queue.map(|q| q.items.len()),
                queue_shuffled: queue.map(|q| q.shuffle),
                queue_items: queue.map(Queue::entries),
            },
            text,
            summary: label,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn music_tool_shuffles_once_and_next_exhausts_the_queue() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::open(&dir.path().join("music.db")).await.unwrap();
        let args = json!({"playlist":"Mix", "shuffle":"true"});
        playlists::edit(&db, "playlist_create", &args, None).await.unwrap();
        for title in ["A", "B", "C"] {
            let meta = json!({"title": title});
            let input = json!({"playlist":"Mix", "query":format!("fixture:{meta}")});
            playlists::edit(&db, "playlist_add", &input, None).await.unwrap();
        }
        let mut player = Player::default();
        let mut heard = Vec::new();
        for (index, action) in ["playlist_play", "next", "next"].into_iter().enumerate() {
            let command = Command::tool(action, &args).unwrap();
            assert!(player.apply(&db, command, None, |_| unreachable!()).is_none());
            let (_, result) = player.wait().await;
            let msg = serde_json::to_value(result.unwrap().message).unwrap();
            assert_eq!(msg["queue_index"], index);
            assert_eq!(msg["queue_len"], 3);
            assert!(player.queue.as_ref().unwrap().shuffle);
            heard.push(msg["title"].as_str().unwrap().to_owned());
        }
        heard.sort();
        assert_eq!(heard, ["A", "B", "C"]);
        let stop = player.apply(&db, Command::Next, None, |_| unreachable!()).unwrap();
        assert_eq!(
            serde_json::to_value(stop.message).unwrap(),
            json!({"type":"music","action":"stop"})
        );
        assert!(player.current_track().is_none() && player.queue.is_none());
        assert!(!player.ended(None));
    }

    async fn play_next(player: &mut Player, db: &SqlitePool, command: Command) -> Result<Value> {
        assert!(player.apply(db, command, None, |_| unreachable!()).is_none());
        let (_, result) = player.wait().await;
        result.map(|applied| serde_json::to_value(applied.message).unwrap())
    }

    #[tokio::test]
    async fn autoplay_recommends_after_the_last_track_without_repeats() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::open(&dir.path().join("music.db")).await.unwrap();
        // B recommends itself, so a second recommendation would be a repeat.
        let repeat = json!({"id":"bbb", "title":"B"});
        let b = json!({"id":"bbb", "title":format!("fixture_rec:{repeat}")});
        let a = json!({"title":"A", "webpage_url":format!("fixture_rec:{b}")});
        let play = || Command::Play(format!("fixture:{a}"));

        let mut player = Player::default();
        play_next(&mut player, &db, play()).await.unwrap();
        let stop = player.apply(&db, Command::Next, None, |_| unreachable!()).unwrap();
        assert_eq!(
            serde_json::to_value(stop.message).unwrap(),
            json!({"type":"music","action":"stop"})
        );

        let on = Command::tool("autoplay", &json!({"enabled": true})).unwrap();
        let on = player.apply(&db, on, None, |_| unreachable!()).unwrap();
        assert_eq!(
            serde_json::to_value(on.message).unwrap(),
            json!({"type":"music","action":"autoplay","autoplay":true})
        );
        // Nothing to base a recommendation on yet.
        assert!(player.apply(&db, Command::Next, None, |_| unreachable!()).is_some());

        play_next(&mut player, &db, play()).await.unwrap();
        let next = play_next(&mut player, &db, Command::Next).await.unwrap();
        assert_eq!(next["action"], "play");
        assert_eq!(next["url"], "https://www.youtube.com/watch?v=bbb");
        assert!(next.get("queue_index").is_none());
        let err = play_next(&mut player, &db, Command::Next).await.unwrap_err();
        assert_eq!(err.status, axum::http::StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn autoplay_waits_for_the_queue_and_history_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::open(&dir.path().join("music.db")).await.unwrap();
        let rec = json!({"id":"rec", "title":"추천"});
        let list = json!({"playlist":"Mix"});
        playlists::edit(&db, "playlist_create", &list, None).await.unwrap();
        for title in ["A", "B"] {
            // Saved tracks keep their URL as the query, so nest the fixtures.
            let meta = json!({"title":title, "webpage_url":format!("fixture_rec:{rec}")});
            let inner = json!({"title":title, "webpage_url":format!("fixture:{meta}")});
            let input = json!({"playlist":"Mix", "query":format!("fixture:{inner}")});
            playlists::edit(&db, "playlist_add", &input, None).await.unwrap();
        }
        let mut player = Player { autoplay: true, ..Player::default() };
        let first = Command::tool("playlist_play", &list).unwrap();
        assert_eq!(play_next(&mut player, &db, first).await.unwrap()["title"], "A");
        assert_eq!(play_next(&mut player, &db, Command::Next).await.unwrap()["title"], "B");
        assert_eq!(play_next(&mut player, &db, Command::Next).await.unwrap()["title"], "추천");
        assert!(player.queue.is_none());

        for i in 0..35 {
            let play = Command::Play(format!("fixture:{}", json!({"id":format!("v{i}")})));
            play_next(&mut player, &db, play).await.unwrap();
        }
        assert_eq!(player.history.len(), 30);
        assert_eq!(player.history[0], "https://www.youtube.com/watch?v=v5");
    }

    #[test]
    fn autoplay_tool_reads_booleans_and_strings() {
        for (args, expected) in [
            (json!({"enabled": true}), true),
            (json!({"enabled": "false"}), false),
            (json!({"enabled": "True"}), true),
        ] {
            let command = Command::tool("autoplay", &args).unwrap();
            assert!(matches!(command, Command::Autoplay(enabled) if enabled == expected));
        }
        assert!(Command::tool("autoplay", &json!({})).is_err());
    }

    #[tokio::test]
    async fn playlist_start_index_and_shuffle_queue_keep_current_track() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::open(&dir.path().join("music.db")).await.unwrap();
        let list = json!({"playlist":"Order"});
        playlists::edit(&db, "playlist_create", &list, None).await.unwrap();
        for title in ["A", "B", "C", "D"] {
            let meta = json!({"title": title});
            let input = json!({"playlist":"Order", "query":format!("fixture:{meta}")});
            playlists::edit(&db, "playlist_add", &input, None).await.unwrap();
        }
        let mut player = Player::default();
        let start = Command::Playlist {
            key: "Order".into(),
            shuffle: false,
            start_index: 1,
            by_id: false,
        };
        let msg = play_next(&mut player, &db, start).await.unwrap();
        assert_eq!(msg["title"], "B");
        assert_eq!(msg["queue_index"], 1);
        assert_eq!(msg["queue_len"], 4);
        assert_eq!(msg["queue_shuffled"], false);
        assert_eq!(msg["queue_items"].as_array().unwrap().len(), 4);

        let shuffled = player.apply(&db, Command::ShuffleQueue, None, |_| unreachable!()).unwrap();
        let shuffled_msg = serde_json::to_value(shuffled.message).unwrap();
        assert_eq!(shuffled_msg["action"], "queue");
        assert_eq!(shuffled_msg["queue_index"], 1);
        assert_eq!(shuffled_msg["queue_shuffled"], true);
        let items = shuffled_msg["queue_items"].as_array().unwrap();
        assert_eq!(items[0]["title"], "A");
        assert_eq!(items[1]["title"], "B");
        let mut rest: Vec<_> = items[2..].iter().map(|i| i["title"].as_str().unwrap()).collect();
        rest.sort();
        assert_eq!(rest, ["C", "D"]);
    }

    #[tokio::test]
    async fn unavailable_tracks_in_queue_are_skipped_with_limit() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::open(&dir.path().join("music.db")).await.unwrap();
        let list = json!({"playlist":"Skip"});
        playlists::edit(&db, "playlist_create", &list, None).await.unwrap();
        for query in [
            format!("fixture:{}", json!({"title":"Playable1"})),
            format!("fixture:{}", json!({"title":"Blocked1","webpage_url":"fixture_unavailable"})),
            format!("fixture:{}", json!({"title":"Blocked2","webpage_url":"fixture_unavailable"})),
            format!("fixture:{}", json!({"title":"Playable2"})),
        ] {
            playlists::edit(&db, "playlist_add", &json!({"playlist":"Skip","query":query}), None)
                .await
                .unwrap();
        }
        let mut player = Player::default();
        let start = Command::Playlist {
            key: "Skip".into(),
            shuffle: false,
            start_index: 0,
            by_id: false,
        };
        assert_eq!(play_next(&mut player, &db, start).await.unwrap()["title"], "Playable1");

        assert!(player.apply(&db, Command::Next, None, |_| unreachable!()).is_none());
        let (_, result) = player.wait().await;
        let applied = result.unwrap();
        let msg = serde_json::to_value(applied.message).unwrap();
        assert_eq!(msg["title"], "Playable2");
        assert_eq!(msg["queue_index"], 3);
        assert!(applied.text.contains("2개를 건너뛰고"));
    }
}
