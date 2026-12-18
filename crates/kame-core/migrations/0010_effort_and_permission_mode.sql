-- How hard the AI of a session thinks; NULL is the CLI's own default.
ALTER TABLE sessions ADD COLUMN effort TEXT;
-- What a profile's agent CLI may do; NULL follows `KAME_PERMISSION_MODE`.
ALTER TABLE ai_profiles ADD COLUMN permission_mode TEXT;
