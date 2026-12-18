-- The voice of the TTS backend; NULL is its default.
ALTER TABLE voice_settings ADD COLUMN voice_id TEXT;
-- Nothing could change or use this row until now. It is created again with the
-- defaults for the platform.
DELETE FROM voice_settings WHERE id = 'default';
