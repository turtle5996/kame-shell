-- See docs/DATA_MODEL.md. Timestamps are ISO-8601 UTC text with milliseconds,
-- so string order is time order.

CREATE TABLE core_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE nodes (
    id                   TEXT PRIMARY KEY,
    name                 TEXT NOT NULL,
    os                   TEXT NOT NULL CHECK (os IN ('macos', 'windows', 'linux')),
    is_main_host         INTEGER NOT NULL DEFAULT 0 CHECK (is_main_host IN (0, 1)),
    mode                 TEXT NOT NULL CHECK (mode IN ('hub', 'connected', 'standalone', 'offline')),
    accent_color         TEXT NOT NULL,
    address              TEXT,
    discord_binding_json TEXT,
    last_seen_at         TEXT
);
-- At most one Main Host.
CREATE UNIQUE INDEX nodes_single_main_host ON nodes (is_main_host) WHERE is_main_host = 1;

CREATE TABLE projects (
    id             TEXT PRIMARY KEY,
    node_id        TEXT NOT NULL REFERENCES nodes (id),
    name           TEXT NOT NULL,
    root_path      TEXT NOT NULL,
    kind           TEXT NOT NULL CHECK (kind IN ('git', 'folder')),
    default_branch TEXT,
    created_at     TEXT NOT NULL,
    UNIQUE (node_id, root_path)
);

CREATE TABLE worktrees (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    branch     TEXT NOT NULL,
    path       TEXT NOT NULL,
    status     TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'archived')),
    created_at TEXT NOT NULL
);
CREATE INDEX worktrees_project ON worktrees (project_id);

CREATE TABLE ai_profiles (
    id                 TEXT PRIMARY KEY,
    name               TEXT NOT NULL,
    color              TEXT NOT NULL,
    backend_type       TEXT NOT NULL CHECK (backend_type IN ('api', 'cli', 'local')),
    provider           TEXT NOT NULL,
    model              TEXT NOT NULL,
    default_node_id    TEXT REFERENCES nodes (id) ON DELETE SET NULL,
    voice_id           TEXT,
    home_dir           TEXT,
    base_url           TEXT,
    messenger_bindings TEXT NOT NULL DEFAULT '[]'
);

CREATE TABLE sessions (
    id                 TEXT PRIMARY KEY,
    ai_profile_id      TEXT NOT NULL REFERENCES ai_profiles (id),
    node_id            TEXT NOT NULL REFERENCES nodes (id),
    project_id         TEXT REFERENCES projects (id) ON DELETE SET NULL,
    worktree_id        TEXT REFERENCES worktrees (id) ON DELETE SET NULL,
    model              TEXT, -- overrides the profile's model when set
    source             TEXT NOT NULL DEFAULT 'ui',
    external_thread_id TEXT,
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL
);
CREATE INDEX sessions_recent ON sessions (updated_at);

CREATE TABLE messages (
    id               TEXT PRIMARY KEY,
    session_id       TEXT NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    role             TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'tool', 'system')),
    content          TEXT NOT NULL,
    input_modality   TEXT NOT NULL DEFAULT 'text' CHECK (input_modality IN ('text', 'voice')),
    attachments_json TEXT,
    synced_at        TEXT,
    created_at       TEXT NOT NULL
);
CREATE INDEX messages_session ON messages (session_id);

-- Used from Phase 2 on. `parent_task_id`, `role` and `override_model` describe
-- sub-agent trees.
CREATE TABLE tasks (
    id                TEXT PRIMARY KEY,
    parent_session_id TEXT REFERENCES sessions (id) ON DELETE SET NULL,
    parent_task_id    TEXT REFERENCES tasks (id) ON DELETE SET NULL,
    ai_profile_id     TEXT NOT NULL REFERENCES ai_profiles (id),
    node_id           TEXT NOT NULL REFERENCES nodes (id),
    worktree_id       TEXT REFERENCES worktrees (id) ON DELETE SET NULL,
    backend_type      TEXT NOT NULL CHECK (backend_type IN ('api', 'cli', 'local')),
    role              TEXT,
    override_model    TEXT,
    prompt            TEXT NOT NULL,
    status            TEXT NOT NULL,
    summary           TEXT,
    started_at        TEXT,
    finished_at       TEXT
);
CREATE INDEX tasks_parent ON tasks (parent_task_id);

CREATE TABLE file_transfers (
    id             TEXT PRIMARY KEY,
    source_node_id TEXT NOT NULL,
    target_node_id TEXT NOT NULL,
    source_path    TEXT NOT NULL,
    target_path    TEXT NOT NULL,
    size_bytes     INTEGER,
    sha256         TEXT,
    status         TEXT NOT NULL DEFAULT 'queued'
                   CHECK (status IN ('queued', 'transferring', 'completed', 'failed')),
    triggered_by   TEXT NOT NULL
                   CHECK (triggered_by IN ('chat_command', 'natural_lang', 'ui_drag', 'cli')),
    created_at     TEXT NOT NULL
);

CREATE TABLE voice_settings (
    id               TEXT PRIMARY KEY,
    stt_backend      TEXT NOT NULL DEFAULT 'local_whisper',
    tts_backend      TEXT NOT NULL DEFAULT 'local_piper',
    voice_mode       TEXT NOT NULL DEFAULT 'off'
                     CHECK (voice_mode IN ('push_to_talk', 'hands_free_vad', 'off')),
    auto_speak_reply INTEGER NOT NULL DEFAULT 0 CHECK (auto_speak_reply IN (0, 1)),
    language         TEXT NOT NULL DEFAULT 'auto'
);
INSERT INTO voice_settings (id) VALUES ('default');

CREATE TABLE token_usage (
    id                 TEXT PRIMARY KEY,
    ai_profile_id      TEXT NOT NULL,
    node_id            TEXT NOT NULL,
    session_id         TEXT REFERENCES sessions (id) ON DELETE SET NULL,
    task_id            TEXT REFERENCES tasks (id) ON DELETE SET NULL,
    backend_type       TEXT NOT NULL CHECK (backend_type IN ('api', 'cli', 'local')),
    provider           TEXT NOT NULL,
    model              TEXT NOT NULL,
    input_tokens       INTEGER NOT NULL,
    output_tokens      INTEGER NOT NULL,
    cache_read_tokens  INTEGER NOT NULL DEFAULT 0,
    cache_write_tokens INTEGER NOT NULL DEFAULT 0,
    estimated_cost_usd REAL NOT NULL,
    created_at         TEXT NOT NULL,
    CHECK (backend_type <> 'local' OR estimated_cost_usd = 0.0)
);
CREATE INDEX token_usage_created ON token_usage (created_at);
