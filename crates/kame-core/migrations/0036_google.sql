-- The Google account whose calendar, mail and files the AIs may use. Only on the
-- Main Host. The secrets are never part of an API response.
CREATE TABLE google_account (
    id            TEXT PRIMARY KEY CHECK (id = 'default'),
    client_id     TEXT NOT NULL,
    client_secret TEXT NOT NULL,
    -- Set once the user has given consent.
    refresh_token TEXT,
    email         TEXT,
    -- What was consented to, separated by spaces.
    scopes        TEXT NOT NULL DEFAULT '',
    updated_at    TEXT NOT NULL
);
