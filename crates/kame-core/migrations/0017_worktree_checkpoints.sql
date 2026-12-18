-- The worktree whose files a checkpoint has, or NULL for the project's own checkout.
ALTER TABLE checkpoints ADD COLUMN worktree_id TEXT REFERENCES worktrees (id) ON DELETE CASCADE;
