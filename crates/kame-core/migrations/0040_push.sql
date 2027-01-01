-- Phones that get push notifications. Every server has a copy; the newest row of
-- a device wins whenever two servers talk.
CREATE TABLE push_devices (
    device_id   TEXT PRIMARY KEY,
    -- Of Firebase Cloud Messaging; empty once `deleted`.
    token       TEXT NOT NULL,
    platform    TEXT NOT NULL,
    device_name TEXT,
    -- JSON: which events it wants to hear of.
    prefs       TEXT NOT NULL DEFAULT '{}',
    updated_at  TEXT NOT NULL,
    -- Kept, so that syncing does not bring it back.
    deleted     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX push_devices_token ON push_devices (token);
