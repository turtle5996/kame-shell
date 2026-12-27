use crate::client::Client;
use anyhow::Result;
use chrono::{DateTime, Utc};
use clap::Args;
use kame_protocol::{OverviewResponse, OverviewWorker};

#[derive(Args)]
pub struct Status {
    /// Only this server: its id, its name or a part of the name.
    #[arg(long)]
    pub node: Option<String>,
    /// Only this project: its id, its name or a part of the name.
    #[arg(long)]
    pub project: Option<String>,
    /// Without it: what is running and the open tasks, plus the workers that have
    /// finished if nothing is running.
    #[arg(long, value_parser = ["running", "all", "todo", "review", "done", "failed"])]
    pub status: Option<String>,
    /// How many of each kind to show at most.
    #[arg(long)]
    pub limit: Option<usize>,
}

pub async fn run(client: &Client, wanted: Status, json: bool) -> Result<()> {
    let limit = wanted.limit.map(|limit| limit.to_string());
    let query: Vec<_> = [
        ("node", &wanted.node),
        ("project", &wanted.project),
        ("status", &wanted.status),
        ("limit", &limit),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some((name, value.as_deref()?)))
    .collect();
    let overview: OverviewResponse = client.get("/overview", &query).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&overview)?);
    } else {
        println!("{}", format(&overview, Utc::now()));
    }
    Ok(())
}

fn format(overview: &OverviewResponse, now: DateTime<Utc>) -> String {
    let about = |node: &str, project: &Option<String>, ai: Option<&str>, time: Option<String>| {
        let place = match project {
            Some(project) => format!("{node}/{project}"),
            None => node.to_owned(),
        };
        [Some(place), ai.map(str::to_owned), time].into_iter().flatten().collect::<Vec<_>>().join("  ")
    };
    let worker = |w: &&OverviewWorker| {
        let time = elapsed(Some(&w.started_at), w.finished_at.as_deref(), now);
        let about = about(&w.node_name, &w.project_name, Some(&w.ai_name), time);
        format!("{:<8}  {}  {about}  {}", w.status, w.id, w.title)
    };
    let (running, finished): (Vec<_>, Vec<_>) =
        overview.workers.iter().partition(|w| w.status == "running");
    let nodes = overview.nodes.iter().map(|n| {
        let main = if n.is_main_host { "  (main host)" } else { "" };
        format!("{:<10}  {}{main}", n.status, n.name)
    });
    let sessions = overview.active_sessions.iter().map(|s| {
        let ai = [Some(s.ai_name.as_str()), s.model.as_deref()];
        let ai = ai.into_iter().flatten().collect::<Vec<_>>().join(" ");
        let time = elapsed(s.started_at.as_deref(), None, now);
        let about = about(&s.node_name, &s.project_name, Some(&ai), time);
        format!("{:<8}  {}  {about}", s.source, s.id)
    });
    // A worker's card says nothing more than the worker.
    let tasks = overview.tasks.iter().filter(|t| overview.workers.iter().all(|w| w.id != t.id));
    let tasks = tasks.map(|t| {
        let time = elapsed(t.started_at.as_deref(), t.finished_at.as_deref(), now);
        let about = about(&t.node_name, &t.project_name, t.ai_name.as_deref(), time);
        format!("{:<8}  {}  {about}  {}", t.status, t.id, t.title)
    });

    let sections = [
        ("NODES", nodes.collect::<Vec<_>>()),
        ("ACTIVE SESSIONS", sessions.collect()),
        ("RUNNING WORKERS", running.iter().map(worker).collect()),
        ("TASKS", tasks.collect()),
        ("FINISHED WORKERS", finished.iter().map(worker).collect()),
    ];
    let idle = sections[1..].iter().all(|(_, rows)| rows.is_empty());
    let mut blocks: Vec<_> = sections
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(title, rows)| format!("{title} ({})\n  {}", rows.len(), rows.join("\n  ")))
        .collect();
    if idle {
        blocks.push("Nothing to show.".into());
    }
    blocks.join("\n\n")
}

/// How long something has run, or ran until `finished_at`.
fn elapsed(
    started_at: Option<&str>,
    finished_at: Option<&str>,
    now: DateTime<Utc>,
) -> Option<String> {
    let parse = |at: &str| DateTime::parse_from_rfc3339(at).ok().map(|t| t.with_timezone(&Utc));
    let end = finished_at.map_or(Some(now), parse)?;
    let seconds = (end - parse(started_at?)?).num_seconds().max(0);
    Some(match (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, minutes) => format!("{minutes}m"),
        (0, hours, minutes) => format!("{hours}h{minutes}m"),
        (days, hours, _) => format!("{days}d{hours}h"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kame_protocol::{OverviewNode, OverviewSession, OverviewTask};

    #[test]
    fn everything_is_listed_once() {
        let worker = |id: &str, status: &str, finished_at: Option<&str>| OverviewWorker {
            id: id.into(),
            title: format!("title {id}"),
            status: status.into(),
            node_name: "nas".into(),
            project_name: Some("app".into()),
            ai_name: "Claude".into(),
            started_at: "2026-01-01T00:00:00Z".into(),
            finished_at: finished_at.map(Into::into),
            ..Default::default()
        };
        let task = |id: &str, status: &str| OverviewTask {
            id: id.into(),
            title: format!("card {id}"),
            status: status.into(),
            node_name: "nas".into(),
            ..Default::default()
        };
        let overview = OverviewResponse {
            nodes: vec![OverviewNode {
                name: "nas".into(),
                status: "hub".into(),
                is_main_host: true,
                ..Default::default()
            }],
            active_sessions: vec![OverviewSession {
                id: "s".into(),
                node_name: "nas".into(),
                ai_name: "Claude".into(),
                model: Some("opus".into()),
                source: "ui".into(),
                ..Default::default()
            }],
            workers: vec![
                worker("w1", "running", None),
                worker("w2", "done", Some("2026-01-01T00:00:42Z")),
            ],
            tasks: vec![task("w1", "running"), task("t", "todo")],
        };
        let now = "2026-01-01T02:05:00Z".parse().unwrap();
        assert_eq!(
            format(&overview, now),
            "NODES (1)\n  hub         nas  (main host)\n\n\
             ACTIVE SESSIONS (1)\n  ui        s  nas  Claude opus\n\n\
             RUNNING WORKERS (1)\n  running   w1  nas/app  Claude  2h5m  title w1\n\n\
             TASKS (1)\n  todo      t  nas  card t\n\n\
             FINISHED WORKERS (1)\n  done      w2  nas/app  Claude  42s  title w2"
        );
        assert_eq!(format(&OverviewResponse::default(), now), "Nothing to show.");
    }
}
