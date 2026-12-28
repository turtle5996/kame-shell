-- What this server last took from its Main Host for live calls, for while that is away.
CREATE TABLE live_sync_cache (
    id        TEXT PRIMARY KEY DEFAULT 'default' CHECK (id = 'default'),
    -- JSON; neither API keys nor what belongs to one machine.
    settings  TEXT NOT NULL,
    synced_at TEXT NOT NULL
);
-- Calls that were deleted here, so that syncing does not bring them back.
CREATE TABLE deleted_live_calls (
    id         TEXT PRIMARY KEY,
    deleted_at TEXT NOT NULL
);
