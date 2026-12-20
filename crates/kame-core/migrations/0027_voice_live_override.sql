-- Live voice settings come from the Main Host unless a node overrides them.
ALTER TABLE voice_settings ADD COLUMN live_override INTEGER NOT NULL DEFAULT 0;
UPDATE voice_settings SET live_override = 1
WHERE live_backend != 'off' OR live_google_api_key IS NOT NULL OR live_openai_api_key IS NOT NULL;
