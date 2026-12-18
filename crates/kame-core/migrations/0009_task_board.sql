-- `tasks` becomes the task board. Cards may have no AI yet, so the table is
-- rebuilt, as SQLite cannot drop NOT NULL. Nothing has written to it before.
PRAGMA defer_foreign_keys = ON;

CREATE TABLE tasks_new (
    id                TEXT PRIMARY KEY,
    title             TEXT NOT NULL,
    parent_session_id TEXT REFERENCES sessions (id) ON DELETE SET NULL,
    parent_task_id    TEXT REFERENCES tasks_new (id) ON DELETE SET NULL,
    ai_profile_id     TEXT REFERENCES ai_profiles (id) ON DELETE SET NULL,
    node_id           TEXT NOT NULL REFERENCES nodes (id),
    project_id        TEXT REFERENCES projects (id) ON DELETE SET NULL,
    worktree_id       TEXT REFERENCES worktrees (id) ON DELETE SET NULL,
    backend_type      TEXT CHECK (backend_type IN ('api', 'cli', 'local')),
    role              TEXT,
    override_model    TEXT,
    prompt            TEXT NOT NULL,
    status            TEXT NOT NULL DEFAULT 'todo'
                      CHECK (status IN ('todo', 'running', 'review', 'done', 'failed')),
    summary           TEXT,
    created_at        TEXT NOT NULL,
    started_at        TEXT,
    finished_at       TEXT
);
INSERT INTO tasks_new (id, title, parent_session_id, parent_task_id, ai_profile_id, node_id,
    worktree_id, backend_type, role, override_model, prompt, status, summary, created_at,
    started_at, finished_at)
SELECT id, substr(prompt, 1, 80), parent_session_id, parent_task_id, ai_profile_id, node_id,
    worktree_id, backend_type, role, override_model, prompt,
    iif(status IN ('todo', 'running', 'review', 'done', 'failed'), status, 'todo'), summary,
    coalesce(started_at, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')), started_at, finished_at
FROM tasks ORDER BY rowid;
DROP TABLE tasks;
ALTER TABLE tasks_new RENAME TO tasks;
CREATE INDEX tasks_parent ON tasks (parent_task_id);
