-- Projects of other nodes that were deleted here, so that a node resyncing
-- its own copy does not bring them back.
CREATE TABLE deleted_projects (
    node_id TEXT NOT NULL,
    root_path TEXT NOT NULL,
    deleted_at TEXT NOT NULL,
    PRIMARY KEY (node_id, root_path)
);
