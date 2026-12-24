-- Optional character name and personality prompt for live voice calls.
ALTER TABLE voice_settings ADD COLUMN live_character_name TEXT;
ALTER TABLE voice_settings ADD COLUMN live_character_persona TEXT;
