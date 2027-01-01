use anyhow::{Context, Result};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    SqlitePool,
};
use std::{path::Path, time::Duration};

/// The database holds API keys, so only its owner may read it. SQLite gives
/// its WAL files the same permissions as the database.
#[cfg(unix)]
fn restrict(path: &Path) -> std::io::Result<()> {
    use std::{
        fs::{set_permissions, OpenOptions, Permissions},
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    OpenOptions::new().append(true).create(true).mode(0o600).open(path)?;
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        if Path::new(&file).exists() {
            set_permissions(&file, Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

pub async fn open(path: &Path) -> Result<SqlitePool> {
    #[cfg(unix)]
    restrict(path).with_context(|| format!("cannot protect {}", path.display()))?;
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        // Safe against corruption in WAL mode, without an fsync per commit.
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5))
        .pragma("cache_size", "-1024") // 1 MiB per connection
        .pragma("journal_size_limit", "4194304")
        .optimize_on_close(true, None);
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .min_connections(1)
        .idle_timeout(Duration::from_secs(60))
        .connect_with(options)
        .await
        .with_context(|| format!("cannot open database {}", path.display()))?;
    sqlx::migrate!().run(&pool).await.context("database migration failed")?;
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS music_playlists (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS music_playlist_items (
            id TEXT PRIMARY KEY,
            playlist_id TEXT NOT NULL REFERENCES music_playlists(id) ON DELETE CASCADE,
            title TEXT NOT NULL, channel TEXT, query TEXT NOT NULL, duration_secs INTEGER,
            position INTEGER NOT NULL, created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS music_playlist_order ON music_playlist_items(playlist_id, position);
        CREATE TABLE IF NOT EXISTS deleted_music_playlists (
            id TEXT PRIMARY KEY, deleted_at TEXT NOT NULL
        );",
    )
    .execute(&pool)
    .await?;
    Ok(pool)
}

/// For a look at a database that a server may have open.
pub async fn open_read_only(path: &Path) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .busy_timeout(Duration::from_secs(5));
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .with_context(|| format!("cannot open database {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migrations_create_the_schema_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kame.db");
        open(&path).await.unwrap().close().await;
        let pool = open(&path).await.unwrap(); // reopening must be a no-op

        let tables: Vec<String> =
            sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table'")
                .fetch_all(&pool)
                .await
                .unwrap();
        for table in [
            "nodes",
            "projects",
            "worktrees",
            "ai_profiles",
            "sessions",
            "messages",
            "tasks",
            "file_transfers",
            "voice_settings",
            "token_usage",
            "provider_configs",
            "discord_bindings",
            "telegram_bindings",
            "slack_bindings",
            "google_account",
            "automations",
            "automation_runs",
            "workers",
            "quota_snapshots",
            "checkpoints",
            "permission_requests",
            "permission_allowlist",
            "shared_memory",
            "push_devices",
            "music_playlists",
            "music_playlist_items",
            "deleted_music_playlists",
        ] {
            assert!(tables.iter().any(|t| t == table), "missing table {table}");
        }
        let mode: String =
            sqlx::query_scalar("PRAGMA journal_mode").fetch_one(&pool).await.unwrap();
        assert_eq!(mode, "wal");
        #[cfg(unix)]
        for file in ["kame.db", "kame.db-wal"] {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(file)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{file}");
        }
    }

    #[tokio::test]
    async fn schema_allows_only_one_main_host() {
        let dir = tempfile::tempdir().unwrap();
        let pool = open(&dir.path().join("kame.db")).await.unwrap();
        let insert = |id: &'static str| {
            sqlx::query(
                "INSERT INTO nodes (id, name, os, is_main_host, mode, accent_color)
                 VALUES (?, 'n', 'linux', 1, 'hub', '#fff')",
            )
            .bind(id)
            .execute(&pool)
        };
        insert("a").await.unwrap();
        assert!(insert("b").await.is_err());
    }
}
