-- How each node posts to Discord. The secrets are never part of an API response.
CREATE TABLE discord_bindings (
    node_id     TEXT PRIMARY KEY REFERENCES nodes (id) ON DELETE CASCADE,
    mode        TEXT NOT NULL CHECK (mode IN ('webhook', 'bot_token')),
    webhook_url TEXT,
    bot_token   TEXT,
    channel_id  TEXT,
    enabled     INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    updated_at  TEXT NOT NULL
);

-- `schedule` is a cron expression or interval (`cron`) or a time (`once`).
-- `next_run_at` is only set while an enabled automation waits for a time.
CREATE TABLE automations (
    id             TEXT PRIMARY KEY,
    name           TEXT NOT NULL,
    node_id        TEXT NOT NULL REFERENCES nodes (id),
    ai_profile_id  TEXT NOT NULL REFERENCES ai_profiles (id),
    enabled        INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    trigger_type   TEXT NOT NULL CHECK (trigger_type IN ('cron', 'once', 'webhook')),
    schedule       TEXT,
    prompt         TEXT NOT NULL,
    notify_discord INTEGER NOT NULL DEFAULT 0 CHECK (notify_discord IN (0, 1)),
    last_run_at    TEXT,
    next_run_at    TEXT,
    created_at     TEXT NOT NULL
);
CREATE INDEX automations_due ON automations (next_run_at) WHERE next_run_at IS NOT NULL;

CREATE TABLE automation_runs (
    id             TEXT PRIMARY KEY,
    automation_id  TEXT NOT NULL REFERENCES automations (id) ON DELETE CASCADE,
    status         TEXT NOT NULL CHECK (status IN ('running', 'completed', 'failed')),
    output_summary TEXT,
    started_at     TEXT NOT NULL,
    finished_at    TEXT
);
CREATE INDEX automation_runs_recent ON automation_runs (automation_id, started_at);
-- An automation never overlaps with itself.
CREATE UNIQUE INDEX automation_runs_single ON automation_runs (automation_id)
    WHERE status = 'running';
