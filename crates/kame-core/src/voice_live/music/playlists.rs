//! Persistent playlists. Only stable queries and metadata are shared between nodes.
use super::{resolve_and_register, MusicTrack};
use crate::{
    error::{AppError, Result},
    store::{new_id, now},
    AppState,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
pub(crate) struct MusicPlaylist {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    #[sqlx(skip)]
    #[serde(default)]
    pub tracks: Vec<MusicPlaylistTrack>,
}

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
pub(crate) struct MusicPlaylistTrack {
    pub id: String,
    pub playlist_id: String,
    pub title: String,
    pub channel: Option<String>,
    pub query: String,
    pub duration_secs: Option<u64>,
    pub position: i64,
    pub created_at: String,
}

#[derive(Deserialize)]
struct NewPlaylist {
    name: String,
}

#[derive(Clone, Deserialize)]
pub(in crate::voice_live) struct NewTrack {
    pub query: String,
    pub title: Option<String>,
    pub channel: Option<String>,
    pub duration_secs: Option<u64>,
}

impl NewTrack {
    pub(super) fn from_track(track: &MusicTrack, query: &str) -> Self {
        Self {
            query: track.url.clone().unwrap_or_else(|| query.to_owned()),
            title: Some(track.title.clone()),
            channel: track.channel.clone(),
            duration_secs: track.duration_secs,
        }
    }
}

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/voice/live/playlists", get(list).post(create))
        .route("/voice/live/playlists/{id}", delete(remove))
        .route("/voice/live/playlists/{id}/tracks", post(add_track))
        .route("/voice/live/playlists/{id}/tracks/{track_id}", delete(remove_track))
}

async fn list(State(core): State<AppState>) -> Result<Json<Vec<MusicPlaylist>>> {
    Ok(Json(load(&core.store.db, None).await?))
}

async fn create(
    State(core): State<AppState>,
    Json(body): Json<NewPlaylist>,
) -> Result<Json<MusicPlaylist>> {
    Ok(Json(create_playlist(&core.store.db, &body.name).await?))
}

async fn remove(State(core): State<AppState>, Path(id): Path<String>) -> Result<StatusCode> {
    delete_playlist(&core.store.db, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_track(
    State(core): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<NewTrack>,
) -> Result<Json<MusicPlaylistTrack>> {
    Ok(Json(append(&core.store.db, &id, input).await?))
}

async fn remove_track(
    State(core): State<AppState>,
    Path((id, track)): Path<(String, String)>,
) -> Result<StatusCode> {
    delete_track(&core.store.db, &id, &track).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn load(db: &SqlitePool, id: Option<&str>) -> Result<Vec<MusicPlaylist>> {
    let mut tx = db.begin().await?;
    let mut lists = sqlx::query_as::<_, MusicPlaylist>(
        "SELECT * FROM music_playlists WHERE ?1 IS NULL OR id = ?1 ORDER BY updated_at DESC, id",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    for list in &mut lists {
        list.tracks = sqlx::query_as(
            "SELECT * FROM music_playlist_items WHERE playlist_id = ? ORDER BY position, id",
        )
        .bind(&list.id)
        .fetch_all(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(lists)
}

pub(super) async fn find(db: &SqlitePool, key: &str) -> Result<MusicPlaylist> {
    if key.is_empty() {
        return Err(AppError::bad_request("재생목록 이름을 입력하세요."));
    }
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM music_playlists WHERE id = ?1 OR name = ?1 COLLATE NOCASE ORDER BY id = ?1 DESC LIMIT 2",
    )
    .bind(key)
    .fetch_all(db)
    .await?;
    let missing = || AppError::not_found("playlist", key);
    let id = ids.first().ok_or_else(missing)?;
    if ids.len() > 1 && id != key {
        return Err(AppError::conflict("같은 이름의 재생목록이 여러 개입니다. ID로 지정하세요."));
    }
    load(db, Some(id)).await?.pop().ok_or_else(missing)
}

async fn create_playlist(db: &SqlitePool, name: &str) -> Result<MusicPlaylist> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::bad_request("재생목록 이름을 입력하세요."));
    }
    Ok(sqlx::query_as(
        "INSERT INTO music_playlists (id, name, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?3) RETURNING *",
    )
    .bind(new_id())
    .bind(name)
    .bind(now())
    .fetch_one(db)
    .await?)
}

async fn delete_playlist(db: &SqlitePool, id: &str) -> Result<()> {
    let mut tx = db.begin().await?;
    tombstone(&mut tx, id, &now()).await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn tombstone(
    conn: &mut SqliteConnection,
    id: &str,
    deleted_at: &str,
) -> Result<()> {
    sqlx::query("INSERT OR IGNORE INTO deleted_music_playlists (id, deleted_at) VALUES (?, ?)")
        .bind(id)
        .bind(deleted_at)
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM music_playlists WHERE id = ?").bind(id).execute(conn).await?;
    Ok(())
}

// Acquire the write lock before allocating a position. Even edits in the same
// millisecond must advance the version exchanged by live_sync.
async fn touch(conn: &mut SqliteConnection, id: &str) -> Result<()> {
    let result = sqlx::query(
        "UPDATE music_playlists SET updated_at = MAX(?, strftime('%Y-%m-%dT%H:%M:%fZ', updated_at, '+0.001 seconds'))
         WHERE id = ?",
    )
    .bind(now())
    .bind(id)
    .execute(conn)
    .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("playlist", id));
    }
    Ok(())
}

async fn append(db: &SqlitePool, id: &str, mut input: NewTrack) -> Result<MusicPlaylistTrack> {
    input.query = input.query.trim().to_owned();
    if input.query.is_empty() {
        return Err(AppError::bad_request("곡 이름이나 검색어를 입력하세요."));
    }
    let inputs = if input.title.as_deref().is_none_or(|s| s.trim().is_empty()) {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM music_playlists WHERE id = ?)")
                .bind(id)
                .fetch_one(db)
                .await?;
        if !exists {
            return Err(AppError::not_found("playlist", id));
        }
        if super::is_youtube_playlist_url(&input.query) {
            super::resolve_playlist_tracks(&input.query).await?
        } else {
            let track = resolve_and_register(&input.query).await?;
            vec![NewTrack::from_track(&track, &input.query)]
        }
    } else {
        vec![input]
    };
    let mut tx = db.begin().await?;
    touch(&mut tx, id).await?;
    let position: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position) + 1, 0) FROM music_playlist_items WHERE playlist_id = ?",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let mut first = None;
    for (offset, input) in inputs.into_iter().enumerate() {
        let track = MusicPlaylistTrack {
            id: new_id(),
            playlist_id: id.to_owned(),
            title: input.title.unwrap().trim().to_owned(),
            channel: input.channel,
            query: input.query,
            duration_secs: input.duration_secs,
            position: position + offset as i64,
            created_at: now(),
        };
        insert_track(&mut tx, &track).await?;
        first.get_or_insert(track);
    }
    tx.commit().await?;
    Ok(first.expect("resolved tracks are nonempty"))
}

pub(crate) async fn insert_track(
    conn: &mut SqliteConnection,
    track: &MusicPlaylistTrack,
) -> Result<()> {
    let duration = track
        .duration_secs
        .map(i64::try_from)
        .transpose()
        .map_err(|_| AppError::bad_request("곡 길이가 너무 깁니다."))?;
    sqlx::query(
        "INSERT INTO music_playlist_items (id, playlist_id, title, channel, query, duration_secs, position, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&track.id)
    .bind(&track.playlist_id)
    .bind(&track.title)
    .bind(&track.channel)
    .bind(&track.query)
    .bind(duration)
    .bind(track.position)
    .bind(&track.created_at)
    .execute(conn)
    .await?;
    Ok(())
}

async fn delete_track(db: &SqlitePool, id: &str, track: &str) -> Result<()> {
    let mut tx = db.begin().await?;
    touch(&mut tx, id).await?;
    let result = sqlx::query("DELETE FROM music_playlist_items WHERE playlist_id = ? AND id = ?")
        .bind(id)
        .bind(track)
        .execute(&mut *tx)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::not_found("track", track));
    }
    tx.commit().await?;
    Ok(())
}

pub(in crate::voice_live) async fn edit(
    db: &SqlitePool,
    action: &str,
    args: &serde_json::Value,
    current: Option<NewTrack>,
) -> Result<String> {
    let text = |key: &str| args[key].as_str().unwrap_or_default().trim();
    let key = text("playlist");
    let query = text("query");
    match action {
        "playlist_list" => {
            let lists = load(db, None).await?;
            if lists.is_empty() {
                return Ok("저장된 재생목록이 없습니다.".into());
            }
            Ok(lists
                .iter()
                .map(|list| {
                    let titles =
                        list.tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>().join(", ");
                    format!("{} ({}, {}곡) {}", list.name, list.id, list.tracks.len(), titles)
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        "playlist_create" => {
            let list = create_playlist(db, key).await?;
            Ok(format!("'{}' 재생목록을 만들었습니다.", list.name))
        }
        "playlist_add" => {
            let list = find(db, key).await?;
            let input = if query.is_empty() {
                current.ok_or_else(|| AppError::bad_request("재생 중인 곡이 없습니다."))?
            } else {
                NewTrack { query: query.into(), title: None, channel: None, duration_secs: None }
            };
            let track = append(db, &list.id, input).await?;
            Ok(format!("'{}'에 '{}'을 추가했습니다.", list.name, track.title))
        }
        "playlist_remove" => {
            let list = find(db, key).await?;
            let track = list
                .tracks
                .iter()
                .find(|t| t.id == query || t.query == query || t.title.eq_ignore_ascii_case(query))
                .ok_or_else(|| AppError::not_found("track", query))?;
            delete_track(db, &list.id, &track.id).await?;
            Ok(format!("'{}'에서 '{}'을 삭제했습니다.", list.name, track.title))
        }
        "playlist_delete" => {
            let list = find(db, key).await?;
            delete_playlist(db, &list.id).await?;
            Ok(format!("'{}' 재생목록을 삭제했습니다.", list.name))
        }
        _ => Err(AppError::bad_request("알 수 없는 재생목록 명령입니다.")),
    }
}
