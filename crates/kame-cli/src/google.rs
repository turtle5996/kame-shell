use crate::client::{send, Client};
use anyhow::Result;
use clap::{Args, Subcommand};
use kame_protocol::{GoogleEventChange, GoogleReply, GoogleRequest};
use reqwest::Method;

/// Times are like 2026-01-31T09:00 in the time zone of the calendar, or dates
/// for whole days.
#[derive(Subcommand)]
pub enum Google {
    /// Today's events, unread mail and recent files at a glance.
    Brief {
        /// How many days of events, starting today.
        #[arg(long)]
        days: Option<u32>,
    },
    /// List events, by default those of the next 7 days.
    Events {
        #[arg(long)]
        from: Option<String>,
        /// The last day, or a time.
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        query: Option<String>,
    },
    /// Add an event to the main calendar.
    #[command(mut_arg("title", |a| a.required(true)), mut_arg("start", |a| a.required(true)))]
    Add(Change),
    /// Change an event; what is left out stays. Moving the start keeps its length.
    Update {
        id: String,
        /// The calendar of the event, if not the main one.
        #[arg(long)]
        calendar: Option<String>,
        #[command(flatten)]
        change: Change,
    },
    /// Delete an event.
    Delete {
        id: String,
        /// The calendar of the event, if not the main one.
        #[arg(long)]
        calendar: Option<String>,
    },
    /// Find mail with the search terms of Gmail, by default what is unread.
    Mail {
        query: Vec<String>,
        #[arg(long)]
        limit: Option<u32>,
    },
    /// Print a mail.
    ReadMail { id: String },
    /// Star/unstar, mark read/unread, archive/unarchive, or trash/untrash mails.
    ModifyMail {
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long)]
        starred: Option<bool>,
        #[arg(long)]
        unread: Option<bool>,
        #[arg(long)]
        archive: Option<bool>,
        #[arg(long)]
        trash: Option<bool>,
    },
    /// Permanently delete all mail in Trash.
    EmptyMailTrash,
    /// Find files by name or content, by default the latest.
    Drive {
        query: Vec<String>,
        #[arg(long)]
        limit: Option<u32>,
    },
    /// Print the text of a file.
    ReadFile { id: String },
    /// Move files and folders, or trash/untrash them.
    ModifyDrive {
        #[arg(required = true)]
        ids: Vec<String>,
        /// The ID of a folder, or `root`.
        #[arg(long)]
        move_to: Option<String>,
        #[arg(long)]
        trash: Option<bool>,
    },
    /// Permanently delete all files in the Drive trash.
    EmptyDriveTrash,
}

#[derive(Args)]
pub struct Change {
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    start: Option<String>,
    /// The last day, or a time. Defaults to an hour, or to one day.
    #[arg(long)]
    end: Option<String>,
    #[arg(long)]
    location: Option<String>,
    #[arg(long)]
    description: Option<String>,
}

impl From<Change> for GoogleEventChange {
    fn from(change: Change) -> Self {
        let Change { title, start, end, location, description } = change;
        Self { title, start, end, location, description }
    }
}

impl From<Google> for GoogleRequest {
    fn from(command: Google) -> Self {
        let words = |query: Vec<String>| (!query.is_empty()).then(|| query.join(" "));
        match command {
            Google::Brief { days } => Self::Brief { days },
            Google::Events { from, to, query } => Self::Events { from, to, query },
            Google::Add(change) => Self::CreateEvent(change.into()),
            Google::Update { id, calendar, change } => {
                Self::UpdateEvent { id, calendar, change: change.into() }
            }
            Google::Delete { id, calendar } => Self::DeleteEvent { id, calendar },
            Google::Mail { query, limit } => Self::Mail { query: words(query), limit },
            Google::ReadMail { id } => Self::ReadMail { id },
            Google::ModifyMail { ids, starred, unread, archive, trash } => {
                Self::ModifyMail { id: String::new(), ids, starred, unread, archive, trash }
            }
            Google::EmptyMailTrash => Self::EmptyMailTrash,
            Google::ModifyDrive { ids, move_to, trash } => Self::ModifyDrive { ids, move_to, trash },
            Google::EmptyDriveTrash => Self::EmptyDriveTrash,
            Google::Drive { query, limit } => Self::Drive {
                query: words(query),
                limit,
                folder_id: None,
                page_token: None,
            },
            Google::ReadFile { id } => Self::ReadFile { id },
        }
    }
}

pub async fn run(client: &Client, command: Google, json: bool) -> Result<()> {
    let request = client.request(Method::POST, "/google").json(&GoogleRequest::from(command));
    let reply: GoogleReply = send(request).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&reply)?);
    } else {
        println!("{}", reply.text);
    }
    Ok(())
}
