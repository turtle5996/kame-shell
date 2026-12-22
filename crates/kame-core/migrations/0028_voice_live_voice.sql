-- Built-in voice name for the live backend (`gemini_live` or `openai_realtime`).
-- NULL uses the backend's default voice.
ALTER TABLE voice_settings ADD COLUMN live_voice TEXT;
