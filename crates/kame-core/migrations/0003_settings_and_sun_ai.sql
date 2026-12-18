-- The node's main AI (the "Sun" of the hub). Bootstrap fills it in for the Main Host.
ALTER TABLE nodes ADD COLUMN primary_ai_profile_id TEXT
    REFERENCES ai_profiles (id) ON DELETE SET NULL;

-- User settings per provider. They win over environment variables.
CREATE TABLE provider_configs (
    provider      TEXT PRIMARY KEY,
    api_key       TEXT,
    base_url      TEXT,
    cli_path      TEXT,
    default_model TEXT,
    updated_at    TEXT NOT NULL
);
