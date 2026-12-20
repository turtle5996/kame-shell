-- A live call with nothing said for this many minutes is ended; 0 never ends it.
ALTER TABLE voice_settings ADD COLUMN live_idle_minutes INTEGER NOT NULL DEFAULT 10;
