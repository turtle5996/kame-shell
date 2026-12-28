//! AI profile, provider settings, session, message, and usage persistence.

use super::*;

impl Store {
    // ---- AI profiles ----

    pub async fn profiles(&self) -> Result<Vec<AiProfile>> {
        let query = sqlx::query("SELECT * FROM ai_profiles ORDER BY name");
        Ok(query.try_map(profile).fetch_all(&self.db).await?)
    }

    pub async fn profile(&self, id: &str) -> Result<AiProfile> {
        sqlx::query("SELECT * FROM ai_profiles WHERE id = ?")
            .bind(id)
            .try_map(profile)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("profile", id))
    }

    pub async fn create_profile(&self, new: CreateProfile) -> Result<AiProfile> {
        required(&new.name, "name")?;
        // The id becomes a directory name, hence always a slug.
        let id = match slugify(new.id.as_deref().unwrap_or(&new.name)) {
            id if id.is_empty() => new_id(),
            id => id,
        };
        let created = AiProfile {
            home_dir: Some(self.data_dir.join("profiles").join(&id).to_string_lossy().into_owned()),
            id,
            name: new.name,
            color: color(new.color, "#94a3b8")?,
            backend_type: new.provider.backend_type(),
            provider: new.provider,
            model: new.model,
            default_node_id: non_empty(new.default_node_id),
            voice_id: non_empty(new.voice_id),
            base_url: non_empty(new.base_url),
            role_title: None,
        };
        sqlx::query(
            "INSERT INTO ai_profiles (name, color, backend_type, provider, model,
                default_node_id, voice_id, base_url, home_dir, id)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&created.name)
        .bind(&created.color)
        .bind(created.backend_type.as_str())
        .bind(created.provider.as_str())
        .bind(&created.model)
        .bind(&created.default_node_id)
        .bind(&created.voice_id)
        .bind(&created.base_url)
        .bind(&created.home_dir)
        .bind(&created.id)
        .execute(&self.db)
        .await?;
        Ok(created)
    }

    /// Adds a profile unless its id is taken. Returns whether it was added.
    pub(crate) async fn attach_profile(&self, new: CreateProfile) -> Result<bool> {
        match self.create_profile(new).await {
            Ok(_) => Ok(true),
            Err(error) if error.status == StatusCode::CONFLICT => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Gives the profiles without a node to this machine, where they were made.
    /// Returns whether there were any.
    pub(crate) async fn adopt_profiles(&self, local_node_id: &str) -> Result<bool> {
        let result = sqlx::query(
            "UPDATE ai_profiles SET default_node_id = ?1
             WHERE default_node_id IS NULL AND instr(id, ?2) = 0",
        )
        .bind(local_node_id)
        .bind(SYNCED_SEPARATOR.to_string())
        .execute(&self.db)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Returns whether the profile was deleted, which it is only if nothing but
    /// a node's main AI setting refers to it.
    pub(crate) async fn delete_unused_profile(&self, id: &str) -> Result<bool> {
        let result = sqlx::query(
            "DELETE FROM ai_profiles WHERE id = ?1 AND messenger_bindings = '[]'
                AND NOT EXISTS (SELECT 1 FROM sessions WHERE ai_profile_id = ?1)
                AND NOT EXISTS (SELECT 1 FROM tasks WHERE ai_profile_id = ?1)
                AND NOT EXISTS (SELECT 1 FROM automations WHERE ai_profile_id = ?1)
                AND NOT EXISTS (SELECT 1 FROM projects WHERE default_ai_profile_id = ?1)",
        )
        .bind(id)
        .execute(&self.db)
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// An empty string clears an optional field.
    pub async fn update_profile(&self, id: &str, change: UpdateProfile) -> Result<AiProfile> {
        let mut p = self.profile(id).await?;
        if let Some(name) = change.name {
            required(&name, "name")?;
            p.name = name;
        }
        if change.color.is_some() {
            p.color = color(change.color, &p.color)?;
        }
        if let Some(provider) = change.provider {
            p.provider = provider;
            p.backend_type = provider.backend_type();
        }
        if let Some(model) = change.model {
            p.model = model;
        }
        for (slot, value) in [
            (&mut p.default_node_id, change.default_node_id),
            (&mut p.voice_id, change.voice_id),
            (&mut p.base_url, change.base_url),
        ] {
            if value.is_some() {
                *slot = non_empty(value);
            }
        }
        sqlx::query(
            "UPDATE ai_profiles SET name = ?, color = ?, backend_type = ?, provider = ?, model = ?,
                default_node_id = ?, voice_id = ?, base_url = ? WHERE id = ?",
        )
        .bind(&p.name)
        .bind(&p.color)
        .bind(p.backend_type.as_str())
        .bind(p.provider.as_str())
        .bind(&p.model)
        .bind(&p.default_node_id)
        .bind(&p.voice_id)
        .bind(&p.base_url)
        .bind(&p.id)
        .execute(&self.db)
        .await?;
        Ok(p)
    }

    /// The profile's role title and description.
    pub(crate) async fn profile_role(&self, id: &str) -> Result<(Option<String>, Option<String>)> {
        sqlx::query_as("SELECT role_title, role_description FROM ai_profiles WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("profile", id))
    }

    /// `None` leaves a field unchanged; an empty string clears it.
    pub(crate) async fn set_profile_role(
        &self,
        id: &str,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE ai_profiles SET role_title = nullif(coalesce(?1, role_title), ''),
                role_description = nullif(coalesce(?2, role_description), '') WHERE id = ?3",
        )
        .bind(title)
        .bind(description)
        .bind(id)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// `None` when the profile follows the server's setting.
    pub(crate) async fn permission_mode(&self, id: &str) -> Result<Option<PermissionMode>> {
        let mode: Option<Option<String>> =
            sqlx::query_scalar("SELECT permission_mode FROM ai_profiles WHERE id = ?")
                .bind(id)
                .fetch_optional(&self.db)
                .await?;
        // Something unknown must not grant more than the server does.
        Ok(mode.flatten().map(|mode| PermissionMode::parse(&mode).unwrap_or_default()))
    }

    pub(crate) async fn set_permission_mode(
        &self,
        id: &str,
        mode: Option<PermissionMode>,
    ) -> Result<()> {
        sqlx::query("UPDATE ai_profiles SET permission_mode = ? WHERE id = ?")
            .bind(mode.map(PermissionMode::as_str))
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    // ---- provider settings ----

    /// Empty settings when nothing was saved for the provider.
    pub async fn provider_settings(&self, provider: Provider) -> Result<ProviderSettings> {
        let saved = sqlx::query("SELECT * FROM provider_configs WHERE provider = ?")
            .bind(provider.as_str())
            .try_map(|r: SqliteRow| {
                Ok(ProviderSettings {
                    api_key: r.try_get("api_key")?,
                    base_url: r.try_get("base_url")?,
                    cli_path: r.try_get("cli_path")?,
                    default_model: r.try_get("default_model")?,
                    ..Default::default()
                })
            })
            .fetch_optional(&self.db)
            .await?;
        Ok(saved.unwrap_or_default())
    }

    pub async fn save_provider_settings(
        &self,
        provider: Provider,
        settings: &ProviderSettings,
    ) -> Result<()> {
        sqlx::query(
            "INSERT OR REPLACE INTO provider_configs
                (provider, api_key, base_url, cli_path, default_model, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(provider.as_str())
        .bind(&settings.api_key)
        .bind(&settings.base_url)
        .bind(&settings.cli_path)
        .bind(&settings.default_model)
        .bind(now())
        .execute(&self.db)
        .await?;
        Ok(())
    }

    // ---- sessions and messages ----

    /// Most recent first, optionally limited to one project or profile.
    pub async fn sessions(
        &self,
        project: Option<&str>,
        profile: Option<&str>,
    ) -> Result<Vec<Session>> {
        Ok(sqlx::query(
            "SELECT * FROM sessions
             WHERE (?1 IS NULL OR project_id = ?1) AND (?2 IS NULL OR ai_profile_id = ?2)
             ORDER BY updated_at DESC LIMIT 200",
        )
        .bind(project)
        .bind(profile)
        .try_map(session)
        .fetch_all(&self.db)
        .await?)
    }

    pub async fn session(&self, id: &str) -> Result<Session> {
        sqlx::query("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .try_map(session)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| AppError::not_found("session", id))
    }

    /// Also finds the session that is continued by `id` on its node's own server.
    pub(crate) async fn find_by_id_or_remote(&self, id: &str) -> Result<Option<Session>> {
        Ok(sqlx::query(
            "SELECT * FROM sessions WHERE id = ?1 OR remote_session_id = ?1
             ORDER BY id = ?1 DESC LIMIT 1",
        )
        .bind(id)
        .try_map(session)
        .fetch_optional(&self.db)
        .await?)
    }

    pub async fn create_session(&self, new: CreateSession) -> Result<Session> {
        let profile = self.profile(&new.ai_profile_id).await?;
        let project = match non_empty(new.project_id) {
            Some(id) => Some(self.project(&id).await?),
            None => None,
        };
        let worktree_id = match (non_empty(new.worktree_id), &project) {
            (Some(id), Some(project)) => Some(worktrees::find(self, project, &id).await?.id),
            (Some(_), None) => {
                return Err(AppError::bad_request("워크트리를 사용하려면 프로젝트가 필요합니다."));
            }
            (None, _) => None,
        };
        let node_id = match (non_empty(new.node_id), &project, profile.default_node_id) {
            (Some(id), Some(p), _) if id != p.node_id => {
                return Err(AppError::bad_request("the project is on a different node"));
            }
            (Some(id), _, _) => self.node(&id).await?.id,
            (None, Some(p), _) => p.node_id.clone(),
            (None, None, Some(id)) => id,
            (None, None, None) => self.main_host_id().await?,
        };
        let at = now();
        Ok(sqlx::query(
            "INSERT INTO sessions (id, ai_profile_id, node_id, project_id, worktree_id, source,
                created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(new_id())
        .bind(profile.id)
        .bind(node_id)
        .bind(project.map(|p| p.id))
        .bind(worktree_id)
        .bind(non_empty(new.source).unwrap_or_else(|| "ui".into()))
        .bind(&at)
        .bind(&at)
        .try_map(session)
        .fetch_one(&self.db)
        .await?)
    }

    /// The chat that continues a thread of another service, started on first use.
    pub(crate) async fn thread_session(
        &self,
        source: &str,
        thread_id: &str,
        node_id: &str,
        ai_profile_id: &str,
    ) -> Result<Session> {
        self.thread_session_in_project(source, thread_id, node_id, ai_profile_id, None).await
    }

    /// Like `thread_session`, optionally attached to a project so its UI shows the thread there.
    pub(crate) async fn thread_session_in_project(
        &self,
        source: &str,
        thread_id: &str,
        node_id: &str,
        ai_profile_id: &str,
        project_id: Option<&str>,
    ) -> Result<Session> {
        let known = match project_id {
            Some(project_id) => sqlx::query(
                "SELECT * FROM sessions WHERE external_thread_id = ? AND source = ? AND node_id = ?
                    AND ai_profile_id = ? AND project_id = ? ORDER BY updated_at DESC LIMIT 1",
            )
            .bind(thread_id)
            .bind(source)
            .bind(node_id)
            .bind(ai_profile_id)
            .bind(project_id)
            .try_map(session)
            .fetch_optional(&self.db)
            .await?,
            None => sqlx::query(
                "SELECT * FROM sessions WHERE external_thread_id = ? AND source = ? AND node_id = ?
                    AND ai_profile_id = ? AND project_id IS NULL ORDER BY updated_at DESC LIMIT 1",
            )
            .bind(thread_id)
            .bind(source)
            .bind(node_id)
            .bind(ai_profile_id)
            .try_map(session)
            .fetch_optional(&self.db)
            .await?,
        };
        if let Some(known) = known {
            return Ok(known);
        }
        let new = CreateSession {
            ai_profile_id: ai_profile_id.to_owned(),
            node_id: Some(node_id.to_owned()),
            source: Some(source.to_owned()),
            project_id: project_id.map(str::to_owned),
            worktree_id: None,
        };
        let created = self.create_session(new).await?;
        sqlx::query("UPDATE sessions SET external_thread_id = ? WHERE id = ?")
            .bind(thread_id)
            .bind(&created.id)
            .execute(&self.db)
            .await?;
        Ok(created)
    }

    /// The outside thread that a session belongs to, if any.
    pub(crate) async fn thread_id(&self, session_id: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT external_thread_id FROM sessions WHERE id = ?")
            .bind(session_id)
            .fetch_optional(&self.db)
            .await?
            .flatten())
    }

    /// Sets or clears a session's model override.
    pub(crate) async fn set_session_model(&self, id: &str, model: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE sessions SET model = ? WHERE id = ?")
            .bind(model)
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Sets or clears a session's reasoning effort override.
    pub(crate) async fn set_session_effort(&self, id: &str, effort: Option<&str>) -> Result<()> {
        let effort = non_empty(effort_level(effort.map(str::to_owned))?);
        sqlx::query("UPDATE sessions SET effort = ? WHERE id = ?")
            .bind(effort)
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// The session on the node's own server that continues this one there.
    pub(crate) async fn remote_session_id(&self, id: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT remote_session_id FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&self.db)
            .await?)
    }

    /// Ignored if the session has moved to another node meanwhile.
    pub(crate) async fn set_remote_session_id(
        &self,
        session: &Session,
        remote_id: &str,
    ) -> Result<()> {
        sqlx::query("UPDATE sessions SET remote_session_id = ? WHERE id = ? AND node_id = ?")
            .bind(remote_id)
            .bind(&session.id)
            .bind(&session.node_id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// The session of the agent CLI that has the conversation of this one.
    pub(crate) async fn cli_session_id(&self, id: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT cli_session_id FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&self.db)
            .await?)
    }

    /// Ignored if the session was switched to another AI meanwhile.
    pub(crate) async fn set_cli_session_id(
        &self,
        session: &Session,
        cli_session_id: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE sessions SET cli_session_id = ? WHERE id = ? AND ai_profile_id = ?
                AND node_id = ?",
        )
        .bind(cli_session_id)
        .bind(&session.id)
        .bind(&session.ai_profile_id)
        .bind(&session.node_id)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Outside a project, the session moves to the node of a synced profile, and
    /// back when it is switched to one that is not.
    pub async fn switch_model(&self, id: &str, change: SwitchModel) -> Result<Session> {
        let new_effort = effort_level(change.effort)?;
        let current = self.session(id).await?;
        let mut node_id = current.node_id.clone();
        let (profile_id, inherited, inherited_effort) = match non_empty(change.ai_profile_id) {
            Some(new) if new != current.ai_profile_id => {
                let new = self.profile(&new).await?;
                let moves = is_synced(&new.id) || is_synced(&current.ai_profile_id);
                if moves && current.project_id.is_none() {
                    node_id = match new.default_node_id {
                        Some(id) => id,
                        None => self.main_host_id().await?,
                    };
                }
                (new.id, None, None)
            }
            _ => (current.ai_profile_id, current.model, current.effort),
        };
        let model = if change.model.is_some() { non_empty(change.model) } else { inherited };
        let effort = if new_effort.is_some() { non_empty(new_effort) } else { inherited_effort };
        Ok(sqlx::query(
            // Handed to another AI, it is the latest conversation of that one.
            "UPDATE sessions SET ai_profile_id = ?1, model = ?2, node_id = ?3, effort = ?5,
                updated_at = iif(ai_profile_id = ?1, updated_at, ?6),
                remote_session_id = iif(node_id = ?3, remote_session_id, NULL),
                cli_session_id =
                    iif(ai_profile_id = ?1 AND node_id = ?3, cli_session_id, NULL)
             WHERE id = ?4 RETURNING *",
        )
        .bind(profile_id)
        .bind(model)
        .bind(node_id)
        .bind(id)
        .bind(effort)
        .bind(now())
        .try_map(session)
        .fetch_one(&self.db)
        .await?)
    }

    /// The latest `limit` messages, oldest first.
    pub async fn messages(&self, session_id: &str, limit: i64) -> Result<Vec<Message>> {
        // rowid keeps insertion order even when timestamps collide.
        Ok(sqlx::query(
            "SELECT * FROM (SELECT rowid AS seq, * FROM messages WHERE session_id = ?
             ORDER BY rowid DESC LIMIT ?) ORDER BY seq",
        )
        .bind(session_id)
        .bind(limit)
        .try_map(message)
        .fetch_all(&self.db)
        .await?)
    }

    /// The latest `limit` messages, oldest first, after the summary of those that
    /// were compacted, which may be older.
    pub(crate) async fn history(&self, session_id: &str, limit: i64) -> Result<Vec<Message>> {
        let mut messages = self.messages(session_id, limit).await?;
        if messages.iter().any(|m| m.role == Role::System) {
            return Ok(messages);
        }
        let summary = sqlx::query(
            "SELECT * FROM messages WHERE session_id = ? AND role = 'system'
             ORDER BY rowid DESC LIMIT 1",
        )
        .bind(session_id)
        .try_map(message)
        .fetch_optional(&self.db)
        .await?;
        messages.splice(..0, summary);
        Ok(messages)
    }

    pub async fn add_message(
        &self,
        id: &str,
        session_id: &str,
        role: Role,
        content: &str,
    ) -> Result<Message> {
        self.add_message_with(id, session_id, role, content, &[]).await
    }

    pub(crate) async fn add_message_with(
        &self,
        id: &str,
        session_id: &str,
        role: Role,
        content: &str,
        attachments: &[Attachment],
    ) -> Result<Message> {
        let at = now();
        let mut tx = self.db.begin().await?;
        let saved = sqlx::query(
            "INSERT INTO messages (id, session_id, role, content, attachments_json, created_at)
             VALUES (?, ?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(id)
        .bind(session_id)
        .bind(role.as_str())
        .bind(content)
        .bind(attachments_json(attachments))
        .bind(&at)
        .try_map(message)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE sessions SET updated_at = ? WHERE id = ?")
            .bind(&at)
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(saved)
    }

    pub(crate) async fn delete_message(&self, id: &str) -> Result<()> {
        sqlx::query("DELETE FROM messages WHERE id = ?").bind(id).execute(&self.db).await?;
        Ok(())
    }

    pub async fn delete_session(&self, id: &str) -> Result<()> {
        let deleted =
            sqlx::query("DELETE FROM sessions WHERE id = ?").bind(id).execute(&self.db).await?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::not_found("session", id));
        }
        Ok(())
    }

    pub async fn delete_session_message(&self, session_id: &str, id: &str) -> Result<()> {
        let deleted = sqlx::query("DELETE FROM messages WHERE session_id = ? AND id = ?")
            .bind(session_id)
            .bind(id)
            .execute(&self.db)
            .await?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::not_found("message", id));
        }
        Ok(())
    }

    // ---- usage ----

    pub async fn record_usage(&self, session: &Session, usage: &TokenUsageRecord) -> Result<()> {
        sqlx::query(
            "INSERT INTO token_usage (id, ai_profile_id, node_id, session_id, backend_type, provider,
                model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                estimated_cost_usd, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(&session.ai_profile_id)
        .bind(&session.node_id)
        .bind(&session.id)
        .bind(usage.backend_type.as_str())
        .bind(usage.provider.as_str())
        .bind(&usage.model)
        .bind(usage.input_tokens)
        .bind(usage.output_tokens)
        .bind(usage.cache_read_tokens)
        .bind(usage.cache_write_tokens)
        .bind(usage.estimated_cost_usd)
        .bind(now())
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// What each provider has cost on a node since `from`, by the provider's name.
    pub async fn costs_since(
        &self,
        node_id: &str,
        from: DateTime<Utc>,
    ) -> Result<HashMap<String, f64>> {
        let costs: Vec<(String, f64)> = sqlx::query_as(
            "SELECT provider, SUM(estimated_cost_usd) FROM token_usage
             WHERE node_id = ? AND created_at >= ? GROUP BY provider",
        )
        .bind(node_id)
        .bind(timestamp(from))
        .fetch_all(&self.db)
        .await?;
        Ok(costs.into_iter().collect())
    }

    /// Keeps what a provider told about its limits, unless something newer is known.
    pub async fn save_quotas(&self, provider: Provider, readings: &[QuotaReading]) -> Result<()> {
        for QuotaReading { bucket, seen_at } in readings {
            sqlx::query(
                r#"INSERT INTO quota_snapshots
                       (provider, bucket_id, label, "window", remaining_percent, reset_at, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?)
                   ON CONFLICT (provider, bucket_id) DO UPDATE SET
                       label = excluded.label, "window" = excluded."window",
                       remaining_percent = excluded.remaining_percent,
                       reset_at = excluded.reset_at, updated_at = excluded.updated_at
                   WHERE excluded.updated_at >= quota_snapshots.updated_at"#,
            )
            .bind(provider.as_str())
            .bind(&bucket.id)
            .bind(&bucket.label)
            .bind(&bucket.window)
            .bind(bucket.remaining_percent)
            .bind(&bucket.reset_at)
            .bind(timestamp(*seen_at))
            .execute(&self.db)
            .await?;
        }
        Ok(())
    }

    /// The last known limits of a provider, including those that were reset since.
    pub async fn quotas(&self, provider: Provider) -> Result<Vec<QuotaReading>> {
        let rows = sqlx::query("SELECT * FROM quota_snapshots WHERE provider = ?")
            .bind(provider.as_str())
            .try_map(|r: SqliteRow| {
                let remaining_percent: f64 = r.try_get("remaining_percent")?;
                let bucket = QuotaBucket {
                    id: r.try_get("bucket_id")?,
                    label: r.try_get("label")?,
                    window: r.try_get("window")?,
                    used_percent: 100.0 - remaining_percent,
                    remaining_percent,
                    reset_at: r.try_get("reset_at")?,
                };
                Ok(QuotaReading { bucket, seen_at: parsed(&r, "updated_at")? })
            })
            .fetch_all(&self.db)
            .await?;
        Ok(rows)
    }

    pub async fn delete_quota(&self, provider: Provider, reading: &QuotaReading) -> Result<()> {
        // Not if it was replaced in the meantime.
        sqlx::query(
            "DELETE FROM quota_snapshots WHERE provider = ? AND bucket_id = ? AND updated_at = ?",
        )
        .bind(provider.as_str())
        .bind(&reading.bucket.id)
        .bind(timestamp(reading.seen_at))
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Totals for `from <= created_at < to`, also split by `group_by`. Days
    /// are those of a zone that is `offset` minutes ahead of UTC.
    pub async fn usage_summary(
        &self,
        from: Option<DateTime<Utc>>,
        to: Option<DateTime<Utc>>,
        group_by: &str,
        offset: i32,
    ) -> Result<UsageSummary> {
        let day = format!("date(created_at, '{offset:+} minutes')");
        // Only these literals and a number ever reach the SQL text.
        let key = match group_by {
            "model" => "model",
            "profile" => "ai_profile_id",
            "backend" => "backend_type",
            "day" => day.as_str(),
            _ => {
                return Err(AppError::bad_request(
                    "group_by must be model, profile, backend or day",
                ))
            }
        };
        let sql = format!(
            "SELECT {key} AS key, COUNT(*) AS requests,
                SUM(input_tokens) AS input_tokens, SUM(output_tokens) AS output_tokens,
                SUM(cache_read_tokens) AS cache_read_tokens,
                SUM(cache_write_tokens) AS cache_write_tokens,
                SUM(estimated_cost_usd) AS estimated_cost_usd
             FROM token_usage
             WHERE (?1 IS NULL OR created_at >= ?1) AND (?2 IS NULL OR created_at < ?2)
             GROUP BY 1 ORDER BY 1"
        );
        let groups = sqlx::query(&sql)
            .bind(from.map(timestamp))
            .bind(to.map(timestamp))
            .try_map(|r: SqliteRow| Ok(UsageGroup { key: r.try_get("key")?, totals: totals(&r)? }))
            .fetch_all(&self.db)
            .await?;
        let totals = groups.iter().fold(UsageTotals::default(), |sum, g| UsageTotals {
            requests: sum.requests + g.totals.requests,
            input_tokens: sum.input_tokens + g.totals.input_tokens,
            output_tokens: sum.output_tokens + g.totals.output_tokens,
            cache_read_tokens: sum.cache_read_tokens + g.totals.cache_read_tokens,
            cache_write_tokens: sum.cache_write_tokens + g.totals.cache_write_tokens,
            estimated_cost_usd: sum.estimated_cost_usd + g.totals.estimated_cost_usd,
        });
        Ok(UsageSummary { group_by: group_by.to_owned(), totals, groups })
    }
}
