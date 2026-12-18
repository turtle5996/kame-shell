-- What every AI on every server is told. The newest text wins between servers.
CREATE TABLE shared_memory (
    id         TEXT PRIMARY KEY DEFAULT 'default' CHECK (id = 'default'),
    content    TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
-- Which version of it the agent CLI's own session was told, or NULL for none.
ALTER TABLE sessions ADD COLUMN cli_shared_memory_at TEXT;
