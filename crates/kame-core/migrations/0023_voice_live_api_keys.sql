-- Keys only for live calls, ahead of those of the AI providers. They are never
-- part of an API response.
ALTER TABLE voice_settings ADD COLUMN live_google_api_key TEXT;
ALTER TABLE voice_settings ADD COLUMN live_openai_api_key TEXT;
