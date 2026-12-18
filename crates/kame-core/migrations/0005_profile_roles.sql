-- The role a profile plays. `SOUL.md` and `MEMORY.md` are files in its directory.
ALTER TABLE ai_profiles ADD COLUMN role_title TEXT;
ALTER TABLE ai_profiles ADD COLUMN role_description TEXT;
