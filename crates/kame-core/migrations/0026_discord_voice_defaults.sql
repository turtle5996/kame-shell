ALTER TABLE discord_bindings ADD COLUMN voice_guild_id TEXT;
ALTER TABLE discord_bindings ADD COLUMN voice_channel_id TEXT;
ALTER TABLE discord_bindings ADD COLUMN voice_auto_follow INTEGER NOT NULL DEFAULT 0;
