//! Project, worktree, and file transfer persistence.

use super::*;

impl Store {
    // ---- projects ----

    pub async fn projects(&self) -> Result<Vec<Project>> {
        let query = sqlx::query("SELECT * FROM projects ORDER BY name");
        Ok(query.try_map(project).fetch_all(&self.db).await?)
    }

    pub async fn project(&self, id: &str) -> Result<Project> {
        sqlx::query("SELECT * FROM projects WHERE id = ?")
            .bind(id)
            .try_map(project)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("project", id))
    }

    /// Without a `node_id` the project is assigned to the Main Host.
    pub async fn create_project(&self, new: CreateProject, local_node_id: &str) -> Result<Project> {
        required(&new.name, "name")?;
        required(&new.root_path, "root_path")?;
        let node_id = match non_empty(new.node_id) {
            Some(id) => self.node(&id).await?.id,
            None => self.main_host_id().await?,
        };
        let default_ai_profile_id = match non_empty(new.default_ai_profile_id) {
            Some(id) => Some(self.profile(&id).await?.id),
            None => None,
        };
        let (mut root_path, mut kind, mut branch) =
            (new.root_path, new.kind, non_empty(new.default_branch));
        // Paths on other machines cannot be checked from here.
        if node_id == local_node_id {
            root_path = expand_home(root_path.trim());
            if new.create_dir {
                browse::create_dir(&root_path).await?;
            }
            let root = ProjectRoot::open(&root_path)?;
            if new.init_git {
                browse::init_git(&root).await?;
            }
            root_path = root.path().to_string();
            let detected = if root.is_git() { ProjectKind::Git } else { ProjectKind::Folder };
            if *kind.get_or_insert(detected) == ProjectKind::Git && branch.is_none() {
                branch = root.current_branch().await;
            }
        }

        let mut tx = self.db.begin().await?;
        let created = sqlx::query(
            "INSERT INTO projects (id, node_id, name, root_path, kind, default_branch,
                default_ai_profile_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(new_id())
        .bind(node_id)
        .bind(new.name.trim())
        .bind(root_path)
        .bind(kind.unwrap_or(ProjectKind::Folder).as_str())
        .bind(branch)
        .bind(default_ai_profile_id)
        .bind(now())
        .try_map(project)
        .fetch_one(&mut *tx)
        .await?;
        // The main checkout counts as the project's first worktree.
        if let Some(branch) = &created.default_branch {
            sqlx::query(
                "INSERT INTO worktrees (id, project_id, branch, path, created_at)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(new_id())
            .bind(&created.id)
            .bind(branch)
            .bind(&created.root_path)
            .bind(&created.created_at)
            .execute(&mut *tx)
            .await?;
        }
        // Registering it again ends its deletion.
        let node_id = created.node_id.clone();
        for path in Self::deleted_paths_in(&mut *tx, &node_id).await? {
            if same_path(&path, &created.root_path) {
                sqlx::query("DELETE FROM deleted_projects WHERE node_id = ? AND root_path = ?")
                    .bind(&node_id)
                    .bind(path)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(created)
    }

    async fn deleted_paths_in(tx: &mut SqliteConnection, node_id: &str) -> Result<Vec<String>> {
        let query = sqlx::query_scalar("SELECT root_path FROM deleted_projects WHERE node_id = ?");
        Ok(query.bind(node_id).fetch_all(tx).await?)
    }

    /// Paths of the projects of a node that were deleted here.
    pub async fn deleted_projects(&self, node_id: &str) -> Result<Vec<String>> {
        let mut conn = self.db.acquire().await?;
        Self::deleted_paths_in(&mut conn, node_id).await
    }

    /// Remembers that a project of another node was deleted here.
    pub(crate) async fn record_deleted_project(
        &self,
        node_id: &str,
        root_path: &str,
    ) -> Result<()> {
        sqlx::query("INSERT OR REPLACE INTO deleted_projects VALUES (?, ?, ?)")
            .bind(node_id)
            .bind(root_path)
            .bind(now())
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// When a project of a node was deleted here, if it was and not registered since.
    pub(crate) async fn deleted_project_at(
        &self,
        node_id: &str,
        root_path: &str,
    ) -> Result<Option<(String, String)>> {
        let query =
            sqlx::query_as("SELECT root_path, deleted_at FROM deleted_projects WHERE node_id = ?");
        let all: Vec<(String, String)> = query.bind(node_id).fetch_all(&self.db).await?;
        Ok(all.into_iter().find(|(path, _)| same_path(path, root_path)))
    }

    pub(crate) async fn forget_deleted_project(
        &self,
        node_id: &str,
        root_path: &str,
    ) -> Result<()> {
        sqlx::query("DELETE FROM deleted_projects WHERE node_id = ? AND root_path = ?")
            .bind(node_id)
            .bind(root_path)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Corrects the path of a project on another machine. Keeps the old one if
    /// the project is registered twice.
    pub(crate) async fn set_project_root(&self, id: &str, root_path: &str) -> Result<()> {
        let mut tx = self.db.begin().await?;
        // Its own checkout is found among the worktrees by the same path.
        sqlx::query(
            "UPDATE worktrees SET path = ?1 WHERE project_id = ?2
                AND path = (SELECT root_path FROM projects WHERE id = ?2)
                AND NOT EXISTS (SELECT 1 FROM projects other JOIN projects this USING (node_id)
                    WHERE this.id = ?2 AND other.id <> ?2 AND other.root_path = ?1)",
        )
        .bind(root_path)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE OR IGNORE projects SET root_path = ? WHERE id = ?")
            .bind(root_path)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        Ok(tx.commit().await?)
    }

    /// Unregisters the project; files on disk are untouched.
    pub async fn delete_project(&self, id: &str) -> Result<()> {
        let result =
            sqlx::query("DELETE FROM projects WHERE id = ?").bind(id).execute(&self.db).await?;
        if result.rows_affected() == 0 {
            return Err(AppError::not_found("project", id));
        }
        Ok(())
    }

    pub async fn worktrees(&self, project_id: &str) -> Result<Vec<Worktree>> {
        self.project(project_id).await?;
        let query = sqlx::query("SELECT * FROM worktrees WHERE project_id = ? ORDER BY created_at");
        Ok(query.bind(project_id).try_map(worktree).fetch_all(&self.db).await?)
    }

    pub(crate) async fn worktree(&self, id: &str) -> Result<Worktree> {
        sqlx::query("SELECT * FROM worktrees WHERE id = ?")
            .bind(id)
            .try_map(worktree)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("worktree", id))
    }

    pub(crate) async fn worktree_session_ids(&self, id: &str) -> Result<Vec<String>> {
        let query = sqlx::query_scalar("SELECT id FROM sessions WHERE worktree_id = ?");
        Ok(query.bind(id).fetch_all(&self.db).await?)
    }

    /// Forgets a worktree with its checkpoints and sessions, which would go on in
    /// the project's own checkout otherwise.
    pub(crate) async fn delete_worktree(&self, id: &str) -> Result<()> {
        let mut tx = self.db.begin().await?;
        for query in
            ["DELETE FROM sessions WHERE worktree_id = ?", "DELETE FROM worktrees WHERE id = ?"]
        {
            sqlx::query(query).bind(id).execute(&mut *tx).await?;
        }
        Ok(tx.commit().await?)
    }

    /// Returns the entry of the worktree at `path`, adding it on first use.
    pub(crate) async fn register_worktree(
        &self,
        project_id: &str,
        path: &str,
        branch: &str,
    ) -> Result<Worktree> {
        if let Some(known) = self.worktrees(project_id).await?.into_iter().find(|w| w.path == path)
        {
            // Another branch can be there by now.
            let query = sqlx::query("UPDATE worktrees SET branch = ? WHERE id = ? RETURNING *");
            let query = query.bind(branch).bind(known.id).try_map(worktree);
            return Ok(query.fetch_one(&self.db).await?);
        }
        Ok(sqlx::query(
            "INSERT INTO worktrees (id, project_id, branch, path, created_at)
             VALUES (?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(new_id())
        .bind(project_id)
        .bind(branch)
        .bind(path)
        .bind(now())
        .try_map(worktree)
        .fetch_one(&self.db)
        .await?)
    }

    // ---- file transfers ----

    /// The most recent ones, newest first.
    pub async fn transfers(&self) -> Result<Vec<FileTransfer>> {
        let query = sqlx::query("SELECT * FROM file_transfers ORDER BY rowid DESC LIMIT 100");
        Ok(query.try_map(transfer).fetch_all(&self.db).await?)
    }

    /// Adds a transfer, or updates what becomes known about it later.
    pub(crate) async fn save_transfer(&self, t: &FileTransfer) -> Result<()> {
        sqlx::query(
            "INSERT INTO file_transfers (id, source_node_id, target_node_id, source_path,
                target_path, size_bytes, sha256, status, triggered_by, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET target_path = excluded.target_path,
                size_bytes = excluded.size_bytes, sha256 = excluded.sha256,
                status = excluded.status",
        )
        .bind(&t.id)
        .bind(&t.source_node_id)
        .bind(&t.target_node_id)
        .bind(&t.source_path)
        .bind(&t.target_path)
        .bind(t.size_bytes.map(|size| size as i64))
        .bind(&t.sha256)
        .bind(t.status.as_str())
        .bind(&t.triggered_by)
        .bind(&t.created_at)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Transfers do not survive the process that runs them.
    pub(crate) async fn fail_interrupted_transfers(&self) -> Result<()> {
        sqlx::query(
            "UPDATE file_transfers SET status = 'failed'
             WHERE status IN ('queued', 'transferring')",
        )
        .execute(&self.db)
        .await?;
        Ok(())
    }

}
