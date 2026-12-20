-- What was said and done in live voice calls, to look back on.
CREATE TABLE live_calls (
    id TEXT PRIMARY KEY,
    backend TEXT NOT NULL,
    model TEXT NOT NULL,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    end_reason TEXT
);
CREATE INDEX live_calls_started ON live_calls(started_at DESC);

CREATE TABLE live_call_entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    call_id TEXT NOT NULL REFERENCES live_calls(id) ON DELETE CASCADE,
    -- `transcript` or `tool`.
    kind TEXT NOT NULL,
    role TEXT,
    tool_name TEXT,
    text TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX live_call_entries_call ON live_call_entries(call_id, id);
