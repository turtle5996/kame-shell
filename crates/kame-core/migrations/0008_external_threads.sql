-- `external_thread_id` used to hold the session on a node's own server. That has
-- its own column now, as a chat with a remote node may also belong to a thread
-- of another service, such as `discord:<node>:<channel>`.
ALTER TABLE sessions ADD COLUMN remote_session_id TEXT;
UPDATE sessions SET remote_session_id = external_thread_id, external_thread_id = NULL;
CREATE INDEX sessions_thread ON sessions (external_thread_id)
    WHERE external_thread_id IS NOT NULL;
