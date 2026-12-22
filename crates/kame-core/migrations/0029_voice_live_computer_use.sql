-- Default AI profile/provider and model used by live voice computer-use tasks.
ALTER TABLE voice_settings ADD COLUMN live_computer_use_ai TEXT;
ALTER TABLE voice_settings ADD COLUMN live_computer_use_model TEXT;
