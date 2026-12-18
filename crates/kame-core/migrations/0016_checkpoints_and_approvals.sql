-- States of a project's files to return to. `refs/kame-checkpoints/<id>` in the
-- repository keeps `git_ref` from being pruned.
CREATE TABLE checkpoints (
    id            TEXT PRIMARY KEY,
    project_id    TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    label         TEXT NOT NULL,
    git_ref       TEXT NOT NULL, -- a commit made by `git stash create`, or `head_sha`
    head_sha      TEXT NOT NULL,
    changed_files INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL
);
CREATE INDEX checkpoints_project ON checkpoints (project_id, created_at);

-- Tools that an agent CLI was refused, for the user to decide about.
CREATE TABLE permission_requests (
    id            TEXT PRIMARY KEY,
    session_id    TEXT NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    node_id       TEXT NOT NULL,
    ai_profile_id TEXT NOT NULL,
    tool_name     TEXT NOT NULL,
    prompt        TEXT NOT NULL,
    status        TEXT NOT NULL
                  CHECK (status IN ('pending', 'allowed', 'always_allowed', 'denied')),
    created_at    TEXT NOT NULL,
    decided_at    TEXT
);
CREATE INDEX permission_requests_session ON permission_requests (session_id, created_at);

CREATE TABLE permission_allowlist (
    ai_profile_id TEXT NOT NULL,
    tool_name     TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    PRIMARY KEY (ai_profile_id, tool_name)
);
