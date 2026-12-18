-- `has_gui` of the local node is detected again on every boot. Computer Use is
-- opt-in, so it starts disabled everywhere.
ALTER TABLE nodes ADD COLUMN has_gui INTEGER NOT NULL DEFAULT 0 CHECK (has_gui IN (0, 1));
ALTER TABLE nodes ADD COLUMN computer_use_enabled INTEGER NOT NULL DEFAULT 0
    CHECK (computer_use_enabled IN (0, 1));
ALTER TABLE projects ADD COLUMN default_ai_profile_id TEXT
    REFERENCES ai_profiles (id) ON DELETE SET NULL;
