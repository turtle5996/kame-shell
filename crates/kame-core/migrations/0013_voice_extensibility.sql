-- 1.0 is the normal speed of a voice.
ALTER TABLE voice_settings ADD COLUMN speech_rate REAL NOT NULL DEFAULT 1.25;
-- An OpenAI-compatible speech endpoint, for the `custom_http` backend.
ALTER TABLE voice_settings ADD COLUMN custom_tts_url TEXT;
-- A program with arguments, for the `custom_cmd` backend.
ALTER TABLE voice_settings ADD COLUMN custom_tts_cmd TEXT;
