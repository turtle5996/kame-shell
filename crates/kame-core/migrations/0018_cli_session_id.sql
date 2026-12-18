-- The agent CLI's own session that continues this one on this machine, or NULL to
-- start a new one from the stored messages.
ALTER TABLE sessions ADD COLUMN cli_session_id TEXT;
