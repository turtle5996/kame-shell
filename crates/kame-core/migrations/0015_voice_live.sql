-- Who talks in real time: `off`, `gemini_live` or `openai_realtime`.
ALTER TABLE voice_settings ADD COLUMN live_backend TEXT NOT NULL DEFAULT 'off';
-- NULL is the default model of the backend.
ALTER TABLE voice_settings ADD COLUMN live_model TEXT;
