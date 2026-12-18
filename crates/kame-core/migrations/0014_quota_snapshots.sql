-- What the agent CLIs last told about their subscription's limits. `updated_at`
-- is when they told it, not when it was found in their logs.
CREATE TABLE quota_snapshots (
    provider TEXT NOT NULL,
    bucket_id TEXT NOT NULL,
    label TEXT NOT NULL,
    "window" TEXT NOT NULL,
    remaining_percent REAL NOT NULL,
    reset_at TEXT,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (provider, bucket_id)
);
