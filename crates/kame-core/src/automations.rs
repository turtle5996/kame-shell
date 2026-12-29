//! Prompts that run by themselves: on a schedule, once, or when a webhook is called.

use crate::{
    chat, discord,
    error::{AppError, Result},
    failover, mesh, ping,
    remote::{known, Remote},
    settings::trimmed,
    store::{is_synced, new_id, now, parsed, required, timestamp},
    workers, AppState, Core, Store,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Datelike, Days, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use kame_protocol::*;
use reqwest::{Method, RequestBuilder};
use serde::Serialize;
use serde_json::Value;
use sqlx::{sqlite::SqliteRow, Row};
use tokio::{task::JoinSet, time::MissedTickBehavior};

const TICK: std::time::Duration = std::time::Duration::from_secs(30);
/// After this, a run counts as failed, so that a hanging AI does not stop an
/// automation forever.
const MAX_RUN: std::time::Duration = std::time::Duration::from_secs(60 * 60);
const MAX_SUMMARY_CHARS: usize = 4000;

// ---- schedules ----

/// When an automation of type `cron` runs.
#[derive(Debug, PartialEq)]
enum Schedule {
    Every(Duration),
    Cron(Box<Cron>),
}

/// The values each of the five fields allows, as bit sets.
#[derive(Debug, PartialEq)]
struct Cron {
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    /// Sunday is 0.
    weekdays: u64,
    /// As usual for cron, a day may match either field when both are restricted.
    either_day: bool,
}

impl Schedule {
    /// `@every 30m` (also `every 30m` or `30m`), `@daily` and the like, or a
    /// cron expression.
    fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim().to_ascii_lowercase();
        let interval = text.strip_prefix("@every").or_else(|| text.strip_prefix("every"));
        if let Some(interval) = interval {
            return interval_of(interval.trim()).map(Self::Every);
        }
        let cron = match text.as_str() {
            "@hourly" => "0 * * * *",
            "@daily" | "@midnight" => "0 0 * * *",
            "@weekly" => "0 0 * * 0",
            "@monthly" => "0 0 1 * *",
            "@yearly" | "@annually" => "0 0 1 1 *",
            other if !other.contains(char::is_whitespace) => {
                return interval_of(other).map(Self::Every);
            }
            other => other,
        };
        Cron::parse(cron).map(|cron| Self::Cron(Box::new(cron)))
    }

    /// The first time after `after`, if there is one. Times the clock skips
    /// when daylight saving starts are left out, and those it repeats when it
    /// ends count once.
    fn next<Tz: TimeZone>(&self, after: DateTime<Tz>) -> Option<DateTime<Utc>> {
        match self {
            Self::Every(interval) => after.to_utc().checked_add_signed(*interval),
            Self::Cron(cron) => {
                let zone = after.timezone();
                // Eight years always include a February 29.
                let first = after.date_naive();
                (0..8 * 366).find_map(|n| {
                    let day = first.checked_add_days(Days::new(n))?;
                    cron.times_on(day)
                        .filter_map(|time| zone.from_local_datetime(&time).earliest())
                        .map(|time| time.to_utc())
                        .find(|time| *time > after)
                })
            }
        }
    }
}

/// Whole minutes, hours or days, like `15m`.
fn interval_of(text: &str) -> Result<Duration, String> {
    let invalid = || {
        format!(
            "`{text}` is not a schedule: use five cron fields like `0 9 * * 1-5`, or `@every 30m`"
        )
    };
    let unit = text.chars().last().ok_or_else(invalid)?;
    let minutes = match unit {
        'm' => 1,
        'h' => 60,
        'd' => 24 * 60,
        _ => return Err(invalid()),
    };
    let count: u32 = text[..text.len() - 1].trim().parse().map_err(|_| invalid())?;
    let minutes = i64::from(count) * minutes;
    if !(1..=366 * 24 * 60).contains(&minutes) {
        return Err("the interval must be between one minute and a year".into());
    }
    Ok(Duration::minutes(minutes))
}

impl Cron {
    fn parse(text: &str) -> Result<Self, String> {
        let fields: Vec<&str> = text.split_whitespace().collect();
        let [minutes, hours, days, months, weekdays] = fields[..] else {
            return Err(format!("a cron expression has five fields, not {}", fields.len()));
        };
        const MONTHS: &str = "jan feb mar apr may jun jul aug sep oct nov dec";
        const WEEKDAYS: &str = "sun mon tue wed thu fri sat";
        let sundays = cron_field(weekdays, 0, 7, WEEKDAYS)?;
        let cron = Self {
            minutes: cron_field(minutes, 0, 59, "")?,
            hours: cron_field(hours, 0, 23, "")?,
            days: cron_field(days, 1, 31, "")?,
            months: cron_field(months, 1, 12, MONTHS)?,
            // Both 0 and 7 are Sunday.
            weekdays: (sundays | sundays >> 7) & 0x7f,
            either_day: !days.starts_with('*') && !weekdays.starts_with('*'),
        };
        Ok(cron)
    }

    fn times_on(&self, day: NaiveDate) -> impl Iterator<Item = NaiveDateTime> + '_ {
        let has = |set: u64, value: u32| set >> value & 1 == 1;
        let by_day = has(self.days, day.day());
        let by_weekday = has(self.weekdays, day.weekday().num_days_from_sunday());
        let matches = has(self.months, day.month())
            && if self.either_day { by_day || by_weekday } else { by_day && by_weekday };
        (0..if matches { 24 } else { 0 }).filter(move |hour| has(self.hours, *hour)).flat_map(
            move |hour| {
                (0..60)
                    .filter(move |minute| has(self.minutes, *minute))
                    .filter_map(move |minute| day.and_hms_opt(hour, minute, 0))
            },
        )
    }
}

/// `*`, `5`, `1-5`, `*/15`, `1-30/2` or a list of those. `names` stand for the
/// numbers from `min` on.
fn cron_field(text: &str, min: u32, max: u32, names: &str) -> Result<u64, String> {
    let invalid = || format!("`{text}` is not a valid cron field ({min}-{max})");
    let value = |text: &str| {
        let named = names.split(' ').zip(min..).find(|(name, _)| !name.is_empty() && *name == text);
        let value = named.map(|(_, n)| n).or_else(|| text.parse().ok());
        value.filter(|n| (min..=max).contains(n)).ok_or_else(invalid)
    };
    let mut set = 0;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, Some(step.parse().map_err(|_| invalid())?)),
            None => (part, None),
        };
        let (from, to) = match range.split_once('-') {
            _ if range == "*" => (min, max),
            Some((from, to)) => (value(from)?, value(to)?),
            // `5/10` means from 5 on.
            None if step.is_some() => (value(range)?, max),
            None => (value(range)?, value(range)?),
        };
        let step: usize = step.unwrap_or(1);
        if step == 0 || from > to {
            return Err(invalid());
        }
        (from..=to).step_by(step).for_each(|n| set |= 1 << n);
    }
    Ok(set)
}

/// RFC 3339, or a time without an offset as `datetime-local` inputs give it,
/// which is in the server's time zone.
fn parse_once(text: &str) -> Result<DateTime<Utc>, String> {
    let text = text.trim();
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Ok(time.to_utc());
    }
    ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
        .and_then(|time| Local.from_local_datetime(&time).earliest())
        .map(|time| time.to_utc())
        .ok_or_else(|| format!("`{text}` is not a time like 2026-01-31T09:00:00Z"))
}

/// The zone of this server, by its IANA name.
fn local_zone() -> Option<String> {
    iana_time_zone::get_timezone().ok().filter(|zone| zone.parse::<Tz>().is_ok())
}

/// When a cron schedule is next due, read in `zone` or else the server's.
fn next_due(schedule: &Schedule, zone: Option<&str>) -> Result<Option<DateTime<Utc>>> {
    match zone {
        Some(zone) => {
            let zone: Tz = zone.parse().map_err(|_| {
                AppError::bad_request(format!("`{zone}` is not a time zone like Asia/Seoul"))
            })?;
            Ok(schedule.next(Utc::now().with_timezone(&zone)))
        }
        None => Ok(schedule.next(Local::now())),
    }
}

/// Checks the schedule and returns when it is next due.
fn first_run(
    trigger: AutomationTrigger,
    schedule: Option<&str>,
    zone: Option<&str>,
) -> Result<Option<DateTime<Utc>>> {
    let missing = || AppError::bad_request(format!("schedule is required for `{trigger}`"));
    match trigger {
        AutomationTrigger::Webhook => Ok(None),
        AutomationTrigger::Cron => {
            let schedule = Schedule::parse(schedule.ok_or_else(missing)?);
            match next_due(&schedule.map_err(AppError::bad_request)?, zone)? {
                Some(time) => Ok(Some(time)),
                None => Err(AppError::bad_request("the schedule never comes due")),
            }
        }
        AutomationTrigger::Once => {
            parse_once(schedule.ok_or_else(missing)?).map(Some).map_err(AppError::bad_request)
        }
    }
}

// ---- storage ----

fn automation(r: SqliteRow) -> sqlx::Result<Automation> {
    Ok(Automation {
        id: r.try_get("id")?,
        name: r.try_get("name")?,
        node_id: r.try_get("node_id")?,
        ai_profile_id: r.try_get("ai_profile_id")?,
        enabled: r.try_get("enabled")?,
        trigger_type: parsed(&r, "trigger_type")?,
        schedule: r.try_get("schedule")?,
        prompt: r.try_get("prompt")?,
        notify_discord: r.try_get("notify_discord")?,
        timezone: r.try_get("timezone")?,
        last_run_at: r.try_get("last_run_at")?,
        next_run_at: r.try_get("next_run_at")?,
        created_at: r.try_get("created_at")?,
    })
}

fn automation_run(r: SqliteRow) -> sqlx::Result<AutomationRun> {
    Ok(AutomationRun {
        id: r.try_get("id")?,
        automation_id: r.try_get("automation_id")?,
        status: parsed(&r, "status")?,
        output_summary: r.try_get("output_summary")?,
        started_at: r.try_get("started_at")?,
        finished_at: r.try_get("finished_at")?,
    })
}

async fn find(store: &Store, id: &str) -> Result<Automation> {
    sqlx::query("SELECT * FROM automations WHERE id = ?")
        .bind(id)
        .try_map(automation)
        .fetch_optional(&store.db)
        .await?
        .ok_or_else(|| AppError::not_found("automation", id))
}

async fn check(store: &Store, automation: &Automation) -> Result<()> {
    required(&automation.name, "name")?;
    required(&automation.prompt, "prompt")?;
    store.node(&automation.node_id).await?;
    let profile = store.profile(&automation.ai_profile_id).await?;
    if is_synced(&profile.id) && profile.default_node_id.as_ref() != Some(&automation.node_id) {
        return Err(AppError::bad_request("the AI profile belongs to a different node"));
    }
    Ok(())
}

pub(crate) async fn create(core: &Core, new: CreateAutomation) -> Result<Automation> {
    let store = &core.store;
    let node_id = trimmed(new.node_id.as_deref());
    let profile = match trimmed(new.ai_profile_id.as_deref()) {
        Some(id) => store.profile(&id).await?,
        None => main_ai(store, node_id.as_ref().unwrap_or(&core.local_node_id)).await?,
    };
    let node_id = node_id.or(profile.default_node_id).unwrap_or_else(|| core.local_node_id.clone());
    let schedule = trimmed(new.schedule.as_deref());
    let timezone = trimmed(new.timezone.as_deref()).or_else(local_zone);
    let next = first_run(new.trigger_type, schedule.as_deref(), timezone.as_deref())?;
    let enabled = new.enabled.unwrap_or(true);
    let created = Automation {
        id: new_id(),
        name: new.name.trim().to_owned(),
        node_id,
        ai_profile_id: profile.id,
        enabled,
        trigger_type: new.trigger_type,
        schedule: schedule.filter(|_| new.trigger_type != AutomationTrigger::Webhook),
        prompt: new.prompt,
        notify_discord: new.notify_discord,
        timezone,
        last_run_at: None,
        next_run_at: next.filter(|_| enabled).map(timestamp),
        created_at: now(),
    };
    if enabled {
        refuse_past(created.trigger_type, next)?;
    }
    check(store, &created).await?;
    sqlx::query(
        "INSERT INTO automations (id, name, node_id, ai_profile_id, enabled, trigger_type,
            schedule, prompt, notify_discord, timezone, next_run_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&created.id)
    .bind(&created.name)
    .bind(&created.node_id)
    .bind(&created.ai_profile_id)
    .bind(created.enabled)
    .bind(created.trigger_type.as_str())
    .bind(&created.schedule)
    .bind(&created.prompt)
    .bind(created.notify_discord)
    .bind(&created.timezone)
    .bind(&created.next_run_at)
    .bind(&created.created_at)
    .execute(&store.db)
    .await?;
    Ok(created)
}

async fn main_ai(store: &Store, node_id: &str) -> Result<AiProfile> {
    let node = store.node(node_id).await?;
    Ok(workers::pick_ai(&node, &store.profiles().await?, None)?.clone())
}

/// Inputs without seconds may give the minute that has just begun.
fn refuse_past(trigger: AutomationTrigger, time: Option<DateTime<Utc>>) -> Result<()> {
    let past = time.is_some_and(|time| time < Utc::now() - Duration::minutes(1));
    if trigger == AutomationTrigger::Once && past {
        return Err(AppError::bad_request("the scheduled time is in the past"));
    }
    Ok(())
}

async fn update(store: &Store, id: &str, change: UpdateAutomation) -> Result<Automation> {
    let old = find(store, id).await?;
    let mut new = old.clone();
    if let Some(name) = change.name {
        new.name = name.trim().to_owned();
    }
    for (slot, value) in [
        (&mut new.node_id, change.node_id),
        (&mut new.ai_profile_id, change.ai_profile_id),
        (&mut new.prompt, change.prompt),
    ] {
        if let Some(value) = value {
            *slot = value;
        }
    }
    new.enabled = change.enabled.unwrap_or(old.enabled);
    new.trigger_type = change.trigger_type.unwrap_or(old.trigger_type);
    new.notify_discord = change.notify_discord.unwrap_or(old.notify_discord);
    if let Some(schedule) = change.schedule {
        new.schedule = trimmed(Some(&schedule));
    }
    if let Some(zone) = change.timezone {
        new.timezone = trimmed(Some(&zone));
    }
    if new.trigger_type == AutomationTrigger::Webhook {
        new.schedule = None;
    }
    // Other changes must not put off the next run.
    let timing =
        |a: &Automation| (a.enabled, a.trigger_type, a.schedule.clone(), a.timezone.clone());
    if timing(&new) != timing(&old) {
        let next = first_run(new.trigger_type, new.schedule.as_deref(), new.timezone.as_deref())?;
        if new.enabled {
            refuse_past(new.trigger_type, next)?;
        }
        new.next_run_at = next.filter(|_| new.enabled).map(timestamp);
    }
    check(store, &new).await?;
    // The scheduler may have moved on meanwhile, so `next_run_at` is only
    // written when it was changed here.
    let reschedule = new.next_run_at != old.next_run_at || timing(&new) != timing(&old);
    sqlx::query(
        "UPDATE automations SET name = ?2, node_id = ?3, ai_profile_id = ?4, prompt = ?5,
            notify_discord = ?6, enabled = iif(?7, ?8, enabled), trigger_type = ?9,
            schedule = ?10, next_run_at = iif(?7, ?11, next_run_at), timezone = ?12
         WHERE id = ?1 RETURNING *",
    )
    .bind(id)
    .bind(&new.name)
    .bind(&new.node_id)
    .bind(&new.ai_profile_id)
    .bind(&new.prompt)
    .bind(new.notify_discord)
    .bind(reschedule)
    .bind(new.enabled)
    .bind(new.trigger_type.as_str())
    .bind(&new.schedule)
    .bind(&new.next_run_at)
    .bind(&new.timezone)
    .try_map(automation)
    .fetch_optional(&store.db)
    .await?
    .ok_or_else(|| AppError::not_found("automation", id))
}

/// Runs cannot survive the process they ran in.
pub(crate) async fn fail_interrupted(store: &Store) -> Result<()> {
    sqlx::query(
        "UPDATE automation_runs SET status = 'failed', finished_at = ?,
            output_summary = 'interrupted, as kame-core was stopped' WHERE status = 'running'",
    )
    .bind(now())
    .execute(&store.db)
    .await?;
    Ok(())
}

// ---- runs ----

/// Records a new run and carries it out in the background. Refused while the
/// previous one is still in progress.
async fn start(core: &AppState, automation: Automation, delete_once: bool) -> Result<AutomationRun> {
    let mut tx = core.store.db.begin().await?;
    let at = now();
    let run = sqlx::query(
        "INSERT INTO automation_runs (id, automation_id, status, started_at)
         VALUES (?, ?, 'running', ?) RETURNING *",
    )
    .bind(new_id())
    .bind(&automation.id)
    .bind(&at)
    .try_map(automation_run)
    .fetch_one(&mut *tx)
    .await
    .map_err(|error| match error.as_database_error() {
        Some(e) if e.is_unique_violation() => {
            AppError::conflict("the automation is already running")
        }
        Some(e) if e.is_foreign_key_violation() => {
            AppError::not_found("automation", &automation.id)
        }
        _ => error.into(),
    })?;
    sqlx::query("UPDATE automations SET last_run_at = ? WHERE id = ?")
        .bind(&at)
        .bind(&automation.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    announce(core, &run);
    tokio::spawn(carry_out(core.clone(), automation, run.id.clone(), delete_once));
    Ok(run)
}

fn announce(core: &AppState, run: &AutomationRun) {
    core.emit(ClientEvent::AutomationTriggered {
        automation_id: run.automation_id.clone(),
        run_id: run.id.clone(),
        status: run.status.to_string(),
    });
}

async fn carry_out(core: AppState, automation: Automation, run_id: String, delete_once: bool) {
    let reply = match tokio::time::timeout(MAX_RUN, ask(&core, &automation)).await {
        Ok(reply) => reply.map_err(|e| e.message),
        Err(_) => Err("no reply within an hour".to_owned()),
    };
    let (status, text) = match reply {
        Ok(text) => (AutomationStatus::Completed, text),
        Err(error) => (AutomationStatus::Failed, error),
    };
    let summary = discord::shorten(text.trim(), MAX_SUMMARY_CHARS);
    let finished = sqlx::query(
        "UPDATE automation_runs SET status = ?, output_summary = ?, finished_at = ?
         WHERE id = ? RETURNING *",
    )
    .bind(status.as_str())
    .bind(&summary)
    .bind(now())
    .bind(&run_id)
    .try_map(automation_run)
    .fetch_optional(&core.store.db)
    .await;
    match finished {
        Ok(Some(run)) => announce(&core, &run),
        // Deleted meanwhile, so nobody wants to hear about it.
        Ok(None) => return,
        Err(error) => tracing::error!(%error, run_id, "cannot record the end of a run"),
    }
    if automation.notify_discord {
        let title = format!("{} ({status})", automation.name);
        discord::notify(&core, &automation.node_id, title, summary).await;
    }
    if delete_once {
        // Skip deletion if the user edited the trigger or set a new schedule while running.
        let deleted = sqlx::query(
            "DELETE FROM automations
             WHERE id = ?1 AND trigger_type = 'once' AND (next_run_at IS NULL OR next_run_at IS ?2)",
        )
        .bind(&automation.id)
        .bind(&automation.next_run_at)
        .execute(&core.store.db)
        .await;
        match deleted {
            Ok(result) if result.rows_affected() > 0 => {
                core.emit(ClientEvent::AutomationsUpdated {});
            }
            Ok(_) => {}
            Err(error) => {
                tracing::error!(%error, id = automation.id, "cannot delete one-time automation");
            }
        }
    }
}

/// Every run is a chat of its own, so it can be read and continued later.
async fn ask(core: &AppState, automation: &Automation) -> Result<String> {
    let new = CreateSession {
        ai_profile_id: automation.ai_profile_id.clone(),
        node_id: Some(automation.node_id.clone()),
        source: Some("automation".into()),
        project_id: None,
        worktree_id: None,
    };
    let session = core.store.create_session(new).await?;
    let reply = chat::send(core.clone(), session.id, automation.prompt.clone(), Vec::new()).await?;
    Ok(reply.assistant_message.content)
}

// ---- scheduler ----

/// Starts what is due every 30 seconds, until the returned task is dropped.
/// What came due while the server was off runs once when it is back.
pub(crate) fn spawn_automation_scheduler(core: AppState) -> JoinSet<()> {
    let mut task = JoinSet::new();
    task.spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if let Err(error) = run_due(&core).await {
                tracing::warn!(%error, "cannot look for due automations");
            }
        }
    });
    task
}

async fn run_due(core: &AppState) -> Result<()> {
    let due = sqlx::query(
        "SELECT * FROM automations WHERE enabled = 1 AND next_run_at <= ? ORDER BY next_run_at",
    )
    .bind(now())
    .try_map(automation)
    .fetch_all(&core.store.db)
    .await?;
    for automation in due {
        // One broken automation must not keep the others from running.
        if let Err(error) = run_scheduled(core, &automation).await {
            tracing::warn!(%error, automation = automation.id, "cannot run an automation");
        }
    }
    Ok(())
}

async fn run_scheduled(core: &AppState, automation: &Automation) -> Result<()> {
    let once = automation.trigger_type == AutomationTrigger::Once;
    match start(core, automation.clone(), once).await {
        Ok(_) => {}
        // A single time waits for the run in progress; others skip this one.
        Err(error) if error.status == StatusCode::CONFLICT => {
            if once {
                return Ok(());
            }
        }
        Err(error) => return Err(error),
    }
    let next = if once {
        None
    } else {
        let schedule = Schedule::parse(automation.schedule.as_deref().unwrap_or_default());
        let zone = automation.timezone.as_deref();
        schedule.ok().and_then(|schedule| next_due(&schedule, zone).ok().flatten())
    };
    // Unless the user has changed it just now. Without a next time it is done.
    sqlx::query(
        "UPDATE automations SET next_run_at = ?1, enabled = ?1 IS NOT NULL
         WHERE id = ?2 AND next_run_at = ?3",
    )
    .bind(next.map(timestamp))
    .bind(&automation.id)
    .bind(&automation.next_run_at)
    .execute(&core.store.db)
    .await?;
    Ok(())
}

// ---- forwarding to the Main Host ----

/// Marks a request from a server that follows the one it is sent to, which has
/// to be answered there. Otherwise two that follow each other would never stop.
const FORWARDED: &str = "x-kame-forwarded";

/// The Main Host, unless this server is it or the request came from a follower.
async fn followed(core: &Core, headers: &HeaderMap) -> Result<Option<Remote>> {
    if headers.contains_key(FORWARDED) {
        return Ok(None);
    }
    failover::followed(core).await
}

/// The Main Host when it is the one to ask about an automation: those created
/// while it was away stay here.
async fn keeper(core: &Core, headers: &HeaderMap, id: &str) -> Result<Option<Remote>> {
    // It becomes part of a URL.
    let is_id = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !is_id || find(&core.store, id).await.is_ok() {
        return Ok(None);
    }
    followed(core, headers).await
}

fn forwarded(host: &Remote, method: Method, path: &str) -> RequestBuilder {
    host.request(method, path).header(FORWARDED, "1")
}

/// The Main Host and the servers it knows, by the ids they have there.
struct Hub<'a> {
    host: &'a Remote,
    own_id: String,
    nodes: Vec<Node>,
}

impl<'a> Hub<'a> {
    /// Fails soon when the Main Host is away.
    async fn reach(host: &'a Remote) -> Result<Self> {
        let get = |path| host.send(host.request(Method::GET, path).timeout(failover::MAX_PING));
        let (own, nodes) = tokio::try_join!(get("/node"), get("/nodes"))?;
        let own: Node = host.decode(own)?;
        Ok(Self { host, own_id: own.id, nodes: known(&nodes) })
    }

    /// What the Main Host calls a node of ours. The address comes first, as it
    /// may have given the id to another machine.
    fn node_id(&self, core: &Core, node: &Node) -> Option<String> {
        let base = |address: &str| ping::base_url(address).ok();
        let mut urls: Vec<String> = if node.id == core.local_node_id {
            mesh::own_urls(core)
        } else {
            node.address.as_deref().and_then(base).into_iter().collect()
        };
        if node.id != core.local_node_id && urls.iter().any(|url| url == self.host.base()) {
            return Some(self.own_id.clone());
        }
        // To a Main Host on another machine, a loopback address is its own.
        let local = mesh::is_loopback(self.host.base());
        urls.retain(|url| local || !mesh::is_loopback(url));
        let find = |test: &dyn Fn(&Node) -> bool| {
            self.nodes.iter().find(|n| n.id != self.own_id && test(n)).map(|n| n.id.clone())
        };
        find(&|n| n.address.as_deref().and_then(base).is_some_and(|url| urls.contains(&url)))
            .or_else(|| find(&|n| n.id == node.id))
            .or_else(|| find(&|n| n.name.to_lowercase() == node.name.to_lowercase()))
    }

    /// The node and the AI by their ids there, with the defaults of this server.
    /// `None` when the Main Host does not know this server.
    async fn target(
        &self,
        core: &Core,
        node_id: Option<&str>,
        ai_profile_id: Option<&str>,
    ) -> Result<Option<(String, Option<String>)>> {
        let store = &core.store;
        let mut ai = trimmed(ai_profile_id);
        // `node:profile` is how a server calls the AI of another one.
        let mut owner = None;
        if let Some((node, profile)) = ai.as_deref().and_then(|id| id.split_once(':')) {
            (owner, ai) = (Some(node.to_owned()), Some(profile.to_owned()));
        }
        let node = match (trimmed(node_id).or_else(|| owner.clone()), &ai) {
            (Some(id), _) => Some(id),
            (None, Some(ai)) => store.profile(ai).await?.default_node_id,
            (None, None) => None,
        };
        let node = node.unwrap_or_else(|| core.local_node_id.clone());
        if ai.is_none() && node == core.local_node_id {
            ai = Some(main_ai(store, &node).await?.id);
        }

        let nodes = store.nodes().await?;
        let there = |id: &str| match nodes.iter().find(|n| n.id == id) {
            Some(node) => self.node_id(core, node),
            // Taken from what the Main Host told.
            None => Some(id.to_owned()),
        };
        let owner = owner.unwrap_or_else(|| node.clone());
        let (Some(node_there), Some(owner_there)) = (there(&node), there(&owner)) else {
            if node == core.local_node_id {
                return Ok(None);
            }
            return Err(AppError::not_found("node on the Main Host", &node));
        };
        let ai = ai.map(|ai| match owner_there == self.own_id {
            true => ai,
            false => format!("{owner_there}:{ai}"),
        });
        Ok(Some((node_there, ai)))
    }
}

/// Creates it on the Main Host, where every client sees it. `None` when that is
/// away or does not know this server, so that it has to be created here.
async fn create_there(host: &Remote, core: &Core, new: &CreateAutomation) -> Result<Option<Value>> {
    let hub = match Hub::reach(host).await {
        Ok(hub) => hub,
        Err(error) => {
            tracing::warn!(%error, "the Main Host is away, so the automation is created here");
            return Ok(None);
        }
    };
    let target = hub.target(core, new.node_id.as_deref(), new.ai_profile_id.as_deref()).await?;
    let Some((node_id, ai_profile_id)) = target else {
        tracing::warn!("the Main Host does not know this server; the automation is created here");
        return Ok(None);
    };
    let new = CreateAutomation {
        node_id: Some(node_id),
        ai_profile_id,
        schedule: with_offset(new.trigger_type, new.schedule.clone())?,
        // The Main Host may be in another zone, too.
        timezone: trimmed(new.timezone.as_deref()).or_else(local_zone),
        ..new.clone()
    };
    // From here on a failure is final, as it may have been created regardless.
    send_there(core, host, Method::POST, "/automations", &new).await.map(Some)
}

/// The Main Host may be in another time zone, so a time gets its offset here.
fn with_offset(trigger: AutomationTrigger, schedule: Option<String>) -> Result<Option<String>> {
    match trimmed(schedule.as_deref()) {
        Some(time) if trigger == AutomationTrigger::Once => {
            parse_once(&time).map(|time| Some(timestamp(time))).map_err(AppError::bad_request)
        }
        schedule => Ok(schedule),
    }
}

/// Sends a change to the Main Host. Clients of this server hear of it, too.
async fn send_there(
    core: &Core,
    host: &Remote,
    method: Method,
    path: &str,
    body: &impl Serialize,
) -> Result<Value> {
    let reply = host.send(forwarded(host, method, path).json(body)).await?;
    core.emit(ClientEvent::AutomationsUpdated {});
    Ok(reply)
}

// ---- routes ----

/// Relative to `/api/v1`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/automations", get(list_automations).post(create_automation))
        .route("/automations/{id}", patch(update_automation).delete(delete_automation))
        .route("/automations/{id}/runs", get(list_runs))
        .route("/automations/{id}/run", post(run_now))
}

/// Without the API token, as other services cannot send it. The random id of
/// the automation is the secret here.
pub fn public_routes() -> Router<AppState> {
    Router::new().route("/hooks/{automation_id}", post(hook))
}

/// Lists automations on the Main Host (if following one) and this server.
pub(crate) async fn list_all(core: &Core) -> Result<Vec<Automation>> {
    list_with_headers(core, &HeaderMap::new()).await
}

/// Creates an automation on the Main Host when following one, or locally.
pub(crate) async fn create_any(core: &Core, body: CreateAutomation) -> Result<Automation> {
    create_with_headers(core, &HeaderMap::new(), body).await
}

/// Deletes an automation from whichever server keeps it.
pub(crate) async fn delete_any(core: &Core, id: &str) -> Result<()> {
    delete_with_headers(core, &HeaderMap::new(), id).await
}

async fn list_with_headers(core: &Core, headers: &HeaderMap) -> Result<Vec<Automation>> {
    let query = sqlx::query("SELECT * FROM automations ORDER BY created_at, rowid");
    let own = query.try_map(automation).fetch_all(&core.store.db).await?;
    let mut all = Vec::new();
    if let Some(host) = followed(core, headers).await? {
        let request = forwarded(&host, Method::GET, "/automations").timeout(failover::MAX_PING);
        match host.send(request).await {
            Ok(there) => all = known(&there),
            Err(error) => tracing::warn!(%error, "cannot list the automations of the Main Host"),
        }
    }
    all.extend(own);
    Ok(all)
}

async fn create_with_headers(
    core: &Core,
    headers: &HeaderMap,
    body: CreateAutomation,
) -> Result<Automation> {
    if let Some(host) = followed(core, headers).await? {
        if let Some(created) = create_there(&host, core, &body).await? {
            return host.decode(created);
        }
    }
    let created = create(core, body).await?;
    core.emit(ClientEvent::AutomationsUpdated {});
    Ok(created)
}

async fn delete_with_headers(core: &Core, headers: &HeaderMap, id: &str) -> Result<()> {
    if let Some(host) = keeper(core, headers, id).await? {
        let request = forwarded(&host, Method::DELETE, &format!("/automations/{id}"));
        host.fetch(request, 1024).await?;
        core.emit(ClientEvent::AutomationsUpdated {});
        return Ok(());
    }
    let query = sqlx::query("DELETE FROM automations WHERE id = ?");
    if query.bind(id).execute(&core.store.db).await?.rows_affected() == 0 {
        return Err(AppError::not_found("automation", id));
    }
    core.emit(ClientEvent::AutomationsUpdated {});
    Ok(())
}

/// On a follower, those of the Main Host and the ones that are only here.
async fn list_automations(
    State(core): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<Automation>>> {
    Ok(Json(list_with_headers(&core, &headers).await?))
}

async fn create_automation(
    State(core): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateAutomation>,
) -> Result<(StatusCode, Json<Automation>)> {
    Ok((StatusCode::CREATED, Json(create_with_headers(&core, &headers, body).await?)))
}

async fn update_automation(
    State(core): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(mut body): Json<UpdateAutomation>,
) -> Result<Json<Automation>> {
    if let Some(host) = keeper(&core, &headers, &id).await? {
        if body.node_id.is_some() || body.ai_profile_id.is_some() {
            let hub = Hub::reach(&host).await?;
            let (node_id, ai) = (body.node_id.as_deref(), body.ai_profile_id.as_deref());
            let target = hub.target(&core, node_id, ai).await?;
            let (node_id, ai) =
                target.ok_or_else(|| AppError::not_found("node", &core.local_node_id))?;
            (body.node_id, body.ai_profile_id) = (Some(node_id), ai);
        }
        let path = format!("/automations/{id}");
        let updated = send_there(&core, &host, Method::PATCH, &path, &body).await?;
        return Ok(Json(host.decode(updated)?));
    }
    let updated = update(&core.store, &id, body).await?;
    core.emit(ClientEvent::AutomationsUpdated {});
    Ok(Json(updated))
}

async fn delete_automation(
    State(core): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    delete_with_headers(&core, &headers, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The latest first.
async fn list_runs(
    State(core): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Vec<AutomationRun>>> {
    if let Some(host) = keeper(&core, &headers, &id).await? {
        let request = forwarded(&host, Method::GET, &format!("/automations/{id}/runs"));
        return Ok(Json(host.decode(host.send(request).await?)?));
    }
    find(&core.store, &id).await?;
    let runs = sqlx::query(
        "SELECT * FROM automation_runs WHERE automation_id = ?
         ORDER BY started_at DESC, rowid DESC LIMIT 100",
    )
    .bind(&id)
    .try_map(automation_run)
    .fetch_all(&core.store.db)
    .await?;
    Ok(Json(runs))
}

/// Also works for a disabled automation, to try it out. Answers when the run
/// has started; `automation.triggered` tells when it ends.
async fn run_now(
    State(core): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<AutomationRun>)> {
    if let Some(host) = keeper(&core, &headers, &id).await? {
        let request = forwarded(&host, Method::POST, &format!("/automations/{id}/run"));
        return Ok((StatusCode::ACCEPTED, Json(host.decode(host.send(request).await?)?)));
    }
    let automation = find(&core.store, &id).await?;
    Ok((StatusCode::ACCEPTED, Json(start(&core, automation, false).await?)))
}

/// The body of the request is ignored, as anything in it would reach the AI.
async fn hook(
    State(core): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<AutomationRun>)> {
    let automation = find(&core.store, &id).await?;
    if automation.trigger_type != AutomationTrigger::Webhook {
        return Err(AppError::not_found("automation", &id));
    }
    if !automation.enabled {
        return Err(AppError::new(StatusCode::FORBIDDEN, "the automation is disabled"));
    }
    Ok((StatusCode::ACCEPTED, Json(start(&core, automation, false).await?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(schedule: &str, after: &str) -> String {
        let after = DateTime::parse_from_rfc3339(after).unwrap();
        let next = Schedule::parse(schedule).unwrap().next(after).unwrap();
        next.with_timezone(&after.timezone()).format("%Y-%m-%d %H:%M").to_string()
    }

    #[test]
    fn cron_reads_in_its_zone() {
        let schedule = Schedule::parse("0 0 * * mon").unwrap();
        let next = next_due(&schedule, Some("Asia/Seoul")).unwrap().unwrap();
        let seoul = next.with_timezone(&"Asia/Seoul".parse::<Tz>().unwrap());
        assert_eq!(seoul.format("%a %H:%M").to_string(), "Mon 00:00");
        assert!(next_due(&schedule, Some("Mars/Base")).is_err());
    }

    #[test]
    fn schedules_come_due() {
        // A Wednesday, in Seoul, so that UTC is still on the day before.
        let after = "2026-12-16T08:30:20+09:00";
        for (schedule, expected) in [
            ("* * * * *", "2026-12-16 08:31"),
            ("*/15 * * * *", "2026-12-16 08:45"),
            ("30 8 * * *", "2026-12-17 08:30"),
            ("0 9 * * *", "2026-12-16 09:00"),
            ("0 9 * * mon-fri", "2026-12-16 09:00"),
            ("0 9 * * 6,7", "2026-12-19 09:00"),
            ("0 9 * * 7", "2026-12-20 09:00"),
            ("0 0 1 jan *", "2027-01-01 00:00"),
            ("0 0 29 2 *", "2028-02-29 00:00"),
            // Either of both days.
            ("0 0 25 * fri", "2026-12-18 00:00"),
            ("5/20 10 * * *", "2026-12-16 10:05"),
            ("@hourly", "2026-12-16 09:00"),
            ("@daily", "2026-12-17 00:00"),
            ("@every 90m", "2026-12-16 10:00"),
            ("every 2h", "2026-12-16 10:30"),
            ("1d", "2026-12-17 08:30"),
        ] {
            assert_eq!(next(schedule, after), expected, "{schedule}");
        }
        let never = Schedule::parse("0 0 31 2 *").unwrap();
        assert_eq!(never.next(Utc::now()), None);
    }

    #[test]
    fn bad_schedules_are_refused() {
        for bad in [
            "",
            "soon",
            "* * * *",
            "* * * * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "* * * * 8",
            "*/0 * * * *",
            "5-1 * * * *",
            "a * * * *",
            ", * * * *",
            "@every",
            "@every 0m",
            "@every 30s",
            "@every 99999d",
            "분",
        ] {
            assert!(Schedule::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn single_times() {
        let time = parse_once("2026-12-16T09:00:00+09:00").unwrap();
        assert_eq!(timestamp(time), "2026-12-16T00:00:00.000Z");
        let local = Local.with_ymd_and_hms(2026, 12, 16, 9, 0, 0).unwrap().to_utc();
        assert_eq!(parse_once("2026-12-16T09:00").unwrap(), local);
        assert!(parse_once("tomorrow").is_err());
    }
}
