mod automation;
mod browser;
mod client;
mod computer;
mod google;
mod project;
mod status;
mod transfer;
mod worker;
mod worktree;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use client::{send, Client};
use computer::Computer;
use futures::StreamExt;
use kame_protocol::*;
use reqwest::Method;
use serde_json::json;
use std::io::{Read, Write};

/// Control a kame-shell Main Host from the terminal.
#[derive(Parser)]
#[command(name = "kame", version)]
struct Args {
    /// Address of kame-core. Defaults to KAME_SERVER, then to this machine.
    #[arg(long, global = true, env = "KAME_URL")]
    server: Option<String>,
    /// API token. Defaults to the one kame-core saved on this machine.
    #[arg(long, global = true, env = "KAME_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// Print raw JSON instead of tables.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show what is running and waiting across all servers and projects.
    Status(status::Status),
    /// List and register servers.
    Nodes {
        #[command(subcommand)]
        command: Option<Nodes>,
    },
    /// List, register and remove projects.
    Projects {
        #[command(subcommand)]
        command: Option<Projects>,
    },
    /// Create projects, which appear in the UI at once.
    Project {
        #[command(subcommand)]
        command: project::ProjectCommand,
    },
    /// Create, merge and delete the branch workspaces (git worktrees) of a project.
    Worktree {
        #[command(subcommand)]
        command: worktree::WorktreeCommand,
    },
    /// List AI profiles.
    Profiles,
    /// Send a message to an AI and stream its reply.
    Chat {
        /// AI profile id (see `kame profiles`).
        #[arg(short, long, default_value = "claude")]
        profile: String,
        /// Run inside a project (name or id).
        #[arg(long)]
        project: Option<String>,
        /// Continue an earlier session.
        #[arg(short, long, conflicts_with = "project")]
        session: Option<String>,
        /// The message; read from stdin when omitted.
        message: Vec<String>,
    },
    /// Post a notice to a chat, such as that a background command has ended.
    Notify {
        /// The chat to tell. Defaults to KAME_SESSION_ID, the one an AI works in.
        #[arg(short, long)]
        session: Option<String>,
        /// The message; read from stdin when omitted.
        message: Vec<String>,
    },
    /// Ask the AI of another server and print its answer.
    Ask {
        /// Name or id of the server (see `kame nodes`).
        node: String,
        /// The message; read from stdin when omitted.
        message: Vec<String>,
        /// Which of the server's AIs to ask, instead of its main AI.
        #[arg(long)]
        ai: Option<String>,
        /// Start over instead of continuing the last conversation.
        #[arg(long)]
        new: bool,
    },
    /// See and control the desktop of a server that has Computer Use enabled.
    Computer {
        /// Name or id of the server, instead of the one this talks to.
        #[arg(long, global = true)]
        node: Option<String>,
        #[command(subcommand)]
        command: Computer,
    },
    /// Print the code with which another server connects to this one. It
    /// contains the API token, so share it like a password.
    Pair,
    /// Tell every server about all others, which pairing does by itself. Useful
    /// when one of them was offline at the time.
    MeshSync,
    /// Browse and edit project files.
    Files {
        #[command(subcommand)]
        command: Files,
    },
    /// Test web apps in a headless browser on the machine of kame-core.
    Browser {
        #[command(subcommand)]
        command: browser::Browser,
    },
    /// Have AIs work on tasks in the background, several at a time.
    Worker {
        #[command(subcommand)]
        command: worker::Worker,
    },
    /// Have AIs work on a schedule, once, or on request of other services.
    Automation {
        #[command(subcommand)]
        command: automation::AutomationCommand,
    },
    /// Use the calendar, mail and files of the connected Google account.
    Google {
        #[command(subcommand)]
        command: google::Google,
    },
    /// Copy a file to another server, into its inbox unless --to is given.
    Send {
        /// Name or id of the server (see `kame nodes`).
        node: String,
        /// A file in a registered project or in the inbox of this machine.
        path: String,
        /// Where to save it there: a path in one of its projects or its inbox.
        #[arg(long)]
        to: Option<String>,
        /// Project (name or id) that `path` is relative to.
        #[arg(long)]
        project: Option<String>,
    },
    /// Copy a file from another server, into the inbox unless --to is given.
    Pull {
        /// Name or id of the server (see `kame nodes`).
        node: String,
        /// A file in one of its projects or its inbox.
        path: String,
        /// Where to save it here: a path in a registered project or the inbox.
        #[arg(long)]
        to: Option<String>,
    },
    /// Show token usage and estimated cost.
    Usage {
        #[arg(long, default_value = "model", value_parser = ["model", "profile", "backend", "day"])]
        group_by: String,
        /// Start date (YYYY-MM-DD, UTC) or RFC 3339 time.
        #[arg(long)]
        from: Option<String>,
        /// End, inclusive when it is a date.
        #[arg(long)]
        to: Option<String>,
    },
}

#[derive(Subcommand)]
enum Nodes {
    List,
    /// Register another machine.
    Add {
        id: String,
        name: String,
        #[arg(long, value_parser = parse_os)]
        os: Os,
        #[arg(long)]
        address: Option<String>,
        /// API token of the machine's kame-core, which lets its AIs be synced.
        #[arg(long, env = "KAME_NODE_API_TOKEN", hide_env_values = true)]
        api_token: Option<String>,
        /// The machine has a desktop session (allows Computer Use to be enabled).
        #[arg(long)]
        gui: bool,
    },
    /// Make an online node the Main Host.
    SetMain {
        id: String,
    },
}

#[derive(Subcommand)]
enum Projects {
    List,
    /// Register a directory. It goes to the Main Host unless --node is given.
    Add {
        path: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        node: Option<String>,
    },
    /// Unregister a project. Its files are kept.
    Remove {
        project: String,
    },
}

#[derive(Subcommand)]
enum Files {
    Tree {
        project: String,
        #[arg(default_value = "")]
        path: String,
    },
    Read {
        project: String,
        path: String,
    },
    /// Replace a file with the contents of stdin.
    Write {
        project: String,
        path: String,
    },
    Diff {
        project: String,
        #[arg(default_value = "")]
        path: String,
    },
}

fn parse_os(text: &str) -> Result<Os, UnknownVariant> {
    text.parse()
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();
    let token = match non_empty(args.token) {
        Some(token) => token,
        None => kame_node::paths::read_token(&kame_node::paths::data_dir()?)
            .context("no API token found; start kame-core once, or set KAME_TOKEN")?,
    };
    let server = non_empty(args.server)
        .or_else(|| non_empty(std::env::var("KAME_SERVER").ok()))
        .unwrap_or_else(|| format!("http://127.0.0.1:{DEFAULT_PORT}"));
    let client = Client::new(&server, token);
    let json = args.json;
    match args.command {
        Command::Status(wanted) => status::run(&client, wanted, json).await,
        Command::Nodes { command } => nodes(&client, command.unwrap_or(Nodes::List), json).await,
        Command::Projects { command } => {
            projects(&client, command.unwrap_or(Projects::List), json).await
        }
        Command::Project { command } => project::run(&client, command, json).await,
        Command::Worktree { command } => worktree::run(&client, command, json).await,
        Command::Profiles => {
            let profiles: Vec<AiProfile> = client.get("/profiles", &[]).await?;
            print(json, &profiles, |p| {
                format!(
                    "{:<16} {:<6} {:<12} {:<24} {}",
                    p.id, p.backend_type, p.provider, p.model, p.name
                )
            })
        }
        Command::Chat { profile, project, session, message } => {
            let message = if message.is_empty() { read_stdin()? } else { message.join(" ") };
            chat(&client, profile, project, session, message, json).await
        }
        Command::Notify { session, message } => {
            let session = notify_target(session, std::env::var("KAME_SESSION_ID").ok())?;
            let content = if message.is_empty() { read_stdin()? } else { message.join(" ") };
            let path = format!("/sessions/{session}/notify");
            let body = NotifySessionRequest { content };
            let saved: Message = send(client.request(Method::POST, &path).json(&body)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&saved)?);
            }
            Ok(())
        }
        Command::Ask { node, message, ai, new } => {
            let message = if message.is_empty() { read_stdin()? } else { message.join(" ") };
            ask(&client, &node, message, ai.as_deref(), new, json).await
        }
        Command::Computer { node, command } => {
            computer::run(&client, node.as_deref(), command, json).await
        }
        Command::Pair => {
            let info: PairingInfo = client.get("/pair", &[]).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&info)?);
            } else {
                println!("{}", info.pairing_code);
            }
            if info.loopback_only {
                eprintln!(
                    "warning: kame-core only listens on this machine, so others cannot connect; \
                     start it with KAME_BIND set to a private-network address or 0.0.0.0:{DEFAULT_PORT}"
                );
            }
            Ok(())
        }
        Command::MeshSync => {
            let request = client.request(Method::POST, "/nodes/mesh-broadcast");
            let result: MeshBroadcastResult = send(request).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
                return Ok(());
            }
            println!("synced {} of {} servers", result.synced_nodes.len(), result.total_peers);
            for id in &result.synced_nodes {
                println!("  ok      {id}");
            }
            for failure in &result.failed_nodes {
                println!("  failed  {}: {}", failure.node_id, failure.error);
            }
            Ok(())
        }
        Command::Files { command } => files(&client, command, json).await,
        Command::Browser { command } => browser::run(&client, command, json).await,
        Command::Worker { command } => worker::run(&client, command, json).await,
        Command::Automation { command } => automation::run(&client, command, json).await,
        Command::Google { command } => google::run(&client, command, json).await,
        Command::Send { node, path, to, project } => {
            transfer::send_file(&client, &node, path, to, project.as_deref(), json).await
        }
        Command::Pull { node, path, to } => {
            transfer::pull_file(&client, &node, path, to, json).await
        }
        Command::Usage { group_by, from, to } => {
            let mut query = vec![("group_by", group_by.as_str())];
            query.extend(from.as_deref().map(|v| ("from", v)));
            query.extend(to.as_deref().map(|v| ("to", v)));
            let summary: UsageSummary = client.get("/usage/summary", &query).await?;
            usage(&summary, json)
        }
    }
}

async fn nodes(client: &Client, command: Nodes, json: bool) -> Result<()> {
    let nodes: Vec<Node> = match command {
        Nodes::List => client.get("/nodes", &[]).await?,
        Nodes::Add { id, name, os, address, api_token, gui } => {
            let body = CreateNodeRequest {
                id: Some(id),
                name,
                os,
                address: address.unwrap_or_default(),
                accent_color: None,
                has_gui: Some(gui),
                api_token,
            };
            vec![send(client.request(Method::POST, "/nodes").json(&body)).await?]
        }
        Nodes::SetMain { id } => {
            vec![send(client.request(Method::POST, &format!("/nodes/{id}/set-main"))).await?]
        }
    };
    print(json, &nodes, |n| {
        let marker = if n.is_main_host { '*' } else { ' ' };
        format!("{marker} {:<24} {:<11} {:<8} {}", n.id, n.mode, n.os, n.name)
    })
}

async fn projects(client: &Client, command: Projects, json: bool) -> Result<()> {
    let projects: Vec<Project> = match command {
        Projects::List => client.get("/projects", &[]).await?,
        Projects::Add { path, name, node } => {
            // Only a local path can be made absolute from here.
            let root_path = match std::path::absolute(&path) {
                Ok(absolute) if node.is_none() => absolute.to_string_lossy().into_owned(),
                _ => path,
            };
            let name = name.unwrap_or_else(|| project::folder_name(&root_path).to_owned());
            let body = CreateProject { name, root_path, node_id: node, ..Default::default() };
            vec![send(client.request(Method::POST, "/projects").json(&body)).await?]
        }
        Projects::Remove { project } => return project::delete(client, &project).await,
    };
    print(json, &projects, |p| {
        format!("{}  {:<20} {:<16} {}", p.id, p.name, p.node_id, p.root_path)
    })
}

async fn chat(
    client: &Client,
    profile: String,
    project: Option<String>,
    session: Option<String>,
    content: String,
    as_json: bool,
) -> Result<()> {
    let session_id = match session {
        Some(id) => id,
        None => {
            let project_id = match project {
                Some(wanted) => Some(client.project(&wanted).await?.id),
                None => None,
            };
            let body = CreateSession { ai_profile_id: profile, project_id, ..Default::default() };
            send::<Session>(client.request(Method::POST, "/sessions").json(&body)).await?.id
        }
    };
    // Connected before sending, so the first words are not missed.
    let (mut events, _) = tokio_tungstenite::connect_async(client.events_url())
        .await
        .map_err(|_| anyhow::anyhow!("cannot open the event stream"))?;
    let path = format!("/sessions/{session_id}/messages");
    let reply = send::<PostMessageResponse>(
        client.request(Method::POST, &path).json(&PostMessage { content, attachments: Vec::new() }),
    );
    tokio::pin!(reply);

    let mut printed = String::new();
    let mut connected = true;
    let response = loop {
        tokio::select! {
            biased;
            frame = events.next(), if connected => match frame {
                Some(Ok(frame)) => {
                    let event = frame.to_text().ok().and_then(|t| serde_json::from_str(t).ok());
                    if let Some(ClientEvent::MessageDelta { session_id: id, text, .. }) = event {
                        if id == session_id && !as_json {
                            print!("{text}");
                            std::io::stdout().flush()?;
                            printed.push_str(&text);
                        }
                    }
                }
                _ => connected = false,
            },
            result = &mut reply => break result?,
        }
    };
    if as_json {
        println!("{}", serde_json::to_string_pretty(&response)?);
        return Ok(());
    }
    // The response is authoritative; print whatever the stream did not deliver.
    match response.assistant_message.content.strip_prefix(&printed) {
        Some(rest) => println!("{rest}"),
        None => println!("\n---\n{}", response.assistant_message.content),
    }
    let u = &response.usage;
    eprintln!(
        "\n[{} · {} · {} in / {} out · ${:.4}] session {session_id}",
        u.backend_type, u.model, u.input_tokens, u.output_tokens, u.estimated_cost_usd
    );
    Ok(())
}

/// Marks the conversations of `kame ask`, so that it never continues another one.
const ASK_SOURCE: &str = "ask";

async fn ask(
    client: &Client,
    node: &str,
    content: String,
    ai: Option<&str>,
    new: bool,
    as_json: bool,
) -> Result<()> {
    let node = client.node(node).await?;
    let profiles: Vec<AiProfile> = client.get("/profiles", &[]).await?;
    let ai_profile_id = pick_ai(&node, &profiles, ai)?.id.clone();
    let sessions: Vec<Session> =
        client.get("/sessions", &[("ai_profile_id", &ai_profile_id)]).await?;
    // The most recent comes first.
    let previous = sessions
        .into_iter()
        .find(|s| !new && s.source == ASK_SOURCE && s.node_id == node.id && s.project_id.is_none());
    let session = match previous {
        Some(session) => session,
        None => {
            let body = CreateSession {
                ai_profile_id,
                project_id: None,
                worktree_id: None,
                node_id: Some(node.id),
                source: Some(ASK_SOURCE.into()),
            };
            send(client.request(Method::POST, "/sessions").json(&body)).await?
        }
    };
    let path = format!("/sessions/{}/messages", session.id);
    let request =
        client.request(Method::POST, &path).json(&PostMessage { content, attachments: Vec::new() });
    let response: PostMessageResponse = send(request).await?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&response)?);
    } else {
        println!("{}", response.assistant_message.content.trim_end());
    }
    Ok(())
}

/// The AI of `node` called `wanted` (by id, with or without the node's prefix, or
/// by name), or else its main AI.
fn pick_ai<'a>(
    node: &Node,
    profiles: &'a [AiProfile],
    wanted: Option<&str>,
) -> Result<&'a AiProfile> {
    // Profiles without a node run on the Main Host.
    let own: Vec<_> = profiles
        .iter()
        .filter(|p| p.default_node_id.as_ref().map_or(node.is_main_host, |id| *id == node.id))
        .collect();
    let find = |test: &dyn Fn(&AiProfile) -> bool| own.iter().copied().find(|p| test(p));
    let found = match wanted {
        Some(wanted) => {
            let full_id = format!("{}:{wanted}", node.id);
            find(&|p| p.id == wanted || p.id == full_id)
                .or_else(|| find(&|p| p.name.to_lowercase() == wanted.to_lowercase()))
        }
        None => find(&|p| Some(&p.id) == node.primary_ai_profile_id.as_ref())
            .or_else(|| own.first().copied()),
    };
    found.with_context(|| {
        if own.is_empty() {
            return format!("no AI of `{}` is known; is it paired and online?", node.name);
        }
        let ids: Vec<_> = own.iter().map(|p| p.id.as_str()).collect();
        let wanted = wanted.unwrap_or_default();
        format!("`{}` has no AI `{wanted}`; it has {}", node.name, ids.join(", "))
    })
}

async fn files(client: &Client, command: Files, json: bool) -> Result<()> {
    let (project, path, operation) = match &command {
        Files::Tree { project, path } => (project, path, "files/tree"),
        Files::Read { project, path } | Files::Write { project, path } => {
            (project, path, "files/content")
        }
        Files::Diff { project, path } => (project, path, "git/diff"),
    };
    let project = client.project(project).await?;
    let url = format!("/nodes/{}/{operation}", project.node_id);
    let query = [("project_id", project.id.as_str()), ("path", path.as_str())];
    match command {
        Files::Tree { .. } => {
            let tree: FileTree = client.get(&url, &query).await?;
            print(json, &tree.entries, |e| {
                if e.is_dir {
                    format!("{:>10}  {}/", "", e.path)
                } else {
                    format!("{:>10}  {}", e.size, e.path)
                }
            })?;
        }
        Files::Read { .. } => {
            let file: FileContent = client.get(&url, &query).await?;
            print!("{}", file.content);
        }
        Files::Write { .. } => {
            let body = WriteFile { content: read_stdin()? };
            let request = client.request(Method::PUT, &url).query(&query).json(&body);
            let file: FileContent = send(request).await?;
            eprintln!("wrote {} ({} bytes)", file.path, file.size);
        }
        Files::Diff { .. } => {
            let diff: GitDiff = client.get(&url, &query).await?;
            print!("{}", diff.diff);
            if diff.truncated {
                eprintln!("(diff truncated)");
            }
        }
    }
    Ok(())
}

fn usage(summary: &UsageSummary, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(summary)?);
        return Ok(());
    }
    let line = |key: &str, t: &UsageTotals| {
        println!(
            "{key:<28} {:>8} {:>12} {:>12} {:>12} {:>11.4}",
            t.requests,
            t.input_tokens,
            t.output_tokens,
            t.cache_read_tokens + t.cache_write_tokens,
            t.estimated_cost_usd
        );
    };
    println!(
        "{:<28} {:>8} {:>12} {:>12} {:>12} {:>11}",
        summary.group_by, "requests", "input", "output", "cache", "cost (USD)"
    );
    summary.groups.iter().for_each(|g| line(&g.key, &g.totals));
    line("total", &summary.totals);
    Ok(())
}

fn print<T: serde::Serialize>(
    as_json: bool,
    items: &[T],
    row: impl Fn(&T) -> String,
) -> Result<()> {
    if as_json {
        println!("{}", serde_json::to_string_pretty(&json!(items))?);
    } else {
        items.iter().for_each(|item| println!("{}", row(item)));
    }
    Ok(())
}

fn non_empty(text: Option<String>) -> Option<String> {
    text.filter(|t| !t.trim().is_empty())
}

/// The chat that `kame notify` tells.
fn notify_target(flag: Option<String>, env: Option<String>) -> Result<String> {
    non_empty(flag)
        .or_else(|| non_empty(env))
        .context("no chat to notify: give --session <id> or set KAME_SESSION_ID")
}

fn read_stdin() -> Result<String> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_the_right_ai() {
        let node: Node = serde_json::from_value(json!({
            "id": "nas", "name": "MyServer", "os": "linux", "is_main_host": false,
            "mode": "connected", "accent_color": "#fff", "address": null, "last_seen_at": null,
            "primary_ai_profile_id": "nas:codex",
        }))
        .unwrap();
        let profile = |id: &str, name: &str, node: Option<&str>| -> AiProfile {
            serde_json::from_value(json!({
                "id": id, "name": name, "color": "#fff", "backend_type": "cli",
                "provider": "claude-cli", "model": "", "default_node_id": node,
            }))
            .unwrap()
        };
        let profiles = [
            profile("claude", "Claude", None),
            profile("nas:claude", "Claude", Some("nas")),
            profile("nas:codex", "My Codex", Some("nas")),
        ];
        let pick = |ai| pick_ai(&node, &profiles, ai).map(|p| p.id.as_str());
        assert_eq!(pick(None).unwrap(), "nas:codex");
        for ai in ["claude", "nas:claude", "CLAUDE"] {
            assert_eq!(pick(Some(ai)).unwrap(), "nas:claude");
        }
        assert_eq!(pick(Some("my codex")).unwrap(), "nas:codex");
        assert!(pick(Some("gemini")).unwrap_err().to_string().contains("nas:claude, nas:codex"));
        assert!(pick_ai(&node, &profiles[..1], None).is_err());
    }

    #[test]
    fn worker_commands_parse() {
        let parse = |args: &str| Args::try_parse_from(args.split(' ')).map(|args| args.command);
        let spawn = "kame worker spawn --ai claude --project app --worktree a fix it --title T";
        let Ok(Command::Worker { command: worker::Worker::Spawn { ai, worktree, prompt, .. } }) =
            parse(spawn)
        else {
            panic!()
        };
        assert_eq!((ai.as_deref(), worktree.as_deref()), (Some("claude"), Some("a")));
        assert_eq!(prompt, ["fix", "it"]);
        let Ok(Command::Worker { command: worker::Worker::Wait { ids, timeout } }) =
            parse("kame worker wait a b --timeout 5")
        else {
            panic!()
        };
        assert_eq!((ids.len(), timeout), (2, Some(5)));
        assert!(parse("kame worker wait").is_err());
        // The project is the one of the current directory.
        assert!(parse("kame worker spawn --worktree a x").is_ok());
    }

    #[test]
    fn notify_commands_parse() {
        let parse = |args: &str| Args::try_parse_from(args.split(' ')).map(|args| args.command);
        let Ok(Command::Notify { session, message }) = parse("kame notify --session s1 all done")
        else {
            panic!()
        };
        assert_eq!((session.as_deref(), message.join(" ").as_str()), (Some("s1"), "all done"));
        let Ok(Command::Notify { session: None, message }) = parse("kame notify") else { panic!() };
        assert!(message.is_empty());

        let target = |flag: Option<&str>, env: Option<&str>| {
            notify_target(flag.map(Into::into), env.map(Into::into))
        };
        assert_eq!(target(Some("a"), Some("b")).unwrap(), "a");
        assert_eq!(target(None, Some("b")).unwrap(), "b");
        let error = target(None, Some(" ")).unwrap_err().to_string();
        assert!(error.contains("KAME_SESSION_ID"), "{error}");
    }

    #[test]
    fn status_options_parse() {
        let parse = |args: &str| Args::try_parse_from(args.split(' '));
        let args = parse("kame status --node nas --project app --status review --limit 5 --json");
        let Ok(Args { command: Command::Status(wanted), json: true, .. }) = args else { panic!() };
        assert_eq!((wanted.node.as_deref(), wanted.project.as_deref()), (Some("nas"), Some("app")));
        assert_eq!((wanted.status.as_deref(), wanted.limit), (Some("review"), Some(5)));
        assert!(parse("kame status").is_ok());
        assert!(parse("kame status --status nope").is_err());
    }

    #[test]
    fn automation_commands_parse() {
        use automation::AutomationCommand;
        let parse = |args: &[&str]| {
            let args = ["kame", "automation"].iter().chain(args);
            Args::try_parse_from(args).map(|args| args.command)
        };
        let add =
            |more: &[&str]| parse(&[&["add", "--name", "n", "--prompt", "a b"], more].concat());
        let Ok(Command::Automation {
            command: AutomationCommand::Add { name, prompt, cron, node, ai, discord, .. },
        }) = add(&["--cron", "0 9 * * *", "--discord"])
        else {
            panic!()
        };
        assert_eq!((name.as_str(), prompt.as_str()), ("n", "a b"));
        assert_eq!((cron.as_deref(), node, ai, discord), (Some("0 9 * * *"), None, None, true));
        assert!(add(&["--once", "2030-01-01T00:00:00Z", "--node", "nas", "--ai", "claude"]).is_ok());
        assert!(add(&["--webhook"]).is_ok());
        // Exactly one trigger.
        assert!(add(&[]).is_err());
        assert!(add(&["--webhook", "--cron", "@daily"]).is_err());
        for valid in [&["list"][..], &["run", "x"], &["delete", "x"]] {
            assert!(parse(valid).is_ok(), "{valid:?}");
        }
    }

    #[test]
    fn project_and_worktree_commands_parse() {
        use project::ProjectCommand;
        use worktree::WorktreeCommand;
        let parse = |args: &str| Args::try_parse_from(args.split(' ')).map(|args| args.command);
        let Ok(Command::Project { command: ProjectCommand::Add { path, name, node, git } }) =
            parse("kame project add /a/b --name app --git")
        else {
            panic!()
        };
        assert_eq!((path.as_str(), name.as_deref(), node, git), ("/a/b", Some("app"), None, true));
        let Ok(Command::Worktree { command: WorktreeCommand::Create { project, branch, base } }) =
            parse("kame worktree create p feat/a --base main")
        else {
            panic!()
        };
        assert_eq!(
            (project.as_str(), branch.as_str(), base.as_deref()),
            ("p", "feat/a", Some("main"))
        );
        for valid in [
            "kame project list",
            "kame project delete p",
            "kame worktree list p",
            "kame worktree merge p w --target main",
            "kame worktree delete p w --delete-branch",
        ] {
            assert!(parse(valid).is_ok(), "{valid}");
        }
        assert!(parse("kame worktree create p").is_err());
    }

    #[test]
    fn ask_options_may_follow_the_message() {
        let args = Args::parse_from(["kame", "ask", "myserver", "hi", "there", "--ai", "claude"]);
        let Command::Ask { node, message, ai, .. } = args.command else { panic!() };
        assert_eq!((node.as_str(), message.join(" ").as_str()), ("myserver", "hi there"));
        assert_eq!(ai.as_deref(), Some("claude"));
    }
}
