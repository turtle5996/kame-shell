-- AIs that work in the background. Each has a card in `tasks` with the same id,
-- which users may move or delete without losing the result.
CREATE TABLE workers (
    id            TEXT PRIMARY KEY,
    title         TEXT NOT NULL,
    status        TEXT NOT NULL CHECK (status IN ('running', 'done', 'failed', 'canceled')),
    node_id       TEXT NOT NULL,
    ai_profile_id TEXT NOT NULL,
    project_id    TEXT,
    worktree_path TEXT,
    output        TEXT,
    error         TEXT,
    started_at    TEXT NOT NULL,
    finished_at   TEXT
);
