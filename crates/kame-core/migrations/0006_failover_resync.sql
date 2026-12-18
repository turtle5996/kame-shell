-- `messages.synced_at` already exists since 0001. It is set once the upstream
-- Main Host has a message; this keeps finding the others cheap.
CREATE INDEX messages_unsynced ON messages (session_id) WHERE synced_at IS NULL;

-- The upstream Main Host when this instance runs as a secondary node.
CREATE TABLE failover_config (
    id                      TEXT PRIMARY KEY CHECK (id = 'default'),
    main_host_url           TEXT,
    main_host_token         TEXT, -- never part of an API response
    heartbeat_interval_secs INTEGER NOT NULL DEFAULT 3,
    heartbeat_timeout_secs  INTEGER NOT NULL DEFAULT 10,
    auto_standalone         INTEGER NOT NULL DEFAULT 1 CHECK (auto_standalone IN (0, 1)),
    updated_at              TEXT NOT NULL
);
INSERT INTO failover_config (id, updated_at)
VALUES ('default', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
