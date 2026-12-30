use serde::{Deserialize, Serialize};

/// The connected Google account. Never contains a whole secret.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GoogleAccount {
    pub client_id: Option<String>,
    pub has_client_secret: bool,
    pub connected: bool,
    pub email: Option<String>,
    /// What the user consented to, as each can be left out.
    pub calendar: bool,
    pub mail: bool,
    #[serde(default)]
    pub mail_modify: bool,
    #[serde(default)]
    pub mail_delete: bool,
    pub drive: bool,
    /// Whether files can be moved and trashed.
    #[serde(default)]
    pub drive_modify: bool,
}

/// Fields left out are unchanged. Not `Debug`, as it carries a secret.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct UpdateGoogleAccount {
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
}

/// Where the user gives consent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoogleConsent {
    pub url: String,
}

/// The address the browser was sent to after consent. Not `Debug`, as it
/// contains a code that gives access.
#[derive(Clone, Serialize, Deserialize)]
pub struct GoogleCallback {
    pub url: String,
}

/// Something to look up or change. Times are RFC 3339, or `YYYY-MM-DDTHH:MM` in
/// the time zone of the calendar; a date alone means the whole day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum GoogleRequest {
    /// Coming events, unread mail and recent files at a glance.
    Brief {
        #[serde(default)]
        days: Option<u32>,
    },
    Events {
        /// Defaults to today.
        #[serde(default)]
        from: Option<String>,
        /// Defaults to a week after `from`. A date is included.
        #[serde(default)]
        to: Option<String>,
        #[serde(default)]
        query: Option<String>,
    },
    CreateEvent(GoogleEventChange),
    UpdateEvent {
        id: String,
        #[serde(default)]
        calendar: Option<String>,
        #[serde(flatten)]
        change: GoogleEventChange,
    },
    DeleteEvent {
        id: String,
        #[serde(default)]
        calendar: Option<String>,
    },
    /// Finds mail with the search terms of Gmail; unread mail by default.
    Mail {
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
    },
    ReadMail {
        id: String,
    },
    /// Star/unstar, mark read/unread, archive/unarchive, or trash/untrash mails,
    /// given by `id`, `ids` or both.
    ModifyMail {
        #[serde(default)]
        id: String,
        #[serde(default)]
        ids: Vec<String>,
        #[serde(default)]
        starred: Option<bool>,
        #[serde(default)]
        unread: Option<bool>,
        #[serde(default)]
        archive: Option<bool>,
        #[serde(default)]
        trash: Option<bool>,
    },
    /// Permanently delete all mail in Trash.
    EmptyMailTrash,
    /// Finds files by name or content; the latest ones by default.
    Drive {
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
        /// Lists this folder instead, unless there is a `query`. Also `root`,
        /// `sharedWithMe` or `trash`.
        #[serde(default)]
        folder_id: Option<String>,
        /// The `next_page_token` of the page before.
        #[serde(default)]
        page_token: Option<String>,
    },
    ReadFile {
        id: String,
    },
    /// Move files and folders, or trash/untrash them.
    ModifyDrive {
        ids: Vec<String>,
        /// The ID of the folder to move them into, or `root`.
        #[serde(default)]
        move_to: Option<String>,
        #[serde(default)]
        trash: Option<bool>,
    },
    /// Permanently delete all files in the Drive trash.
    EmptyDriveTrash,
}

/// Fields left out are unchanged, or empty in a new event, which needs at least
/// a title and a start.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GoogleEventChange {
    pub title: Option<String>,
    pub start: Option<String>,
    /// A date is the last day of the event. Defaults to an hour, or to one day.
    pub end: Option<String>,
    pub location: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GoogleReply {
    /// The whole answer for people and AIs.
    pub text: String,
    #[serde(default)]
    pub events: Vec<GoogleEvent>,
    #[serde(default)]
    pub mails: Vec<GoogleMail>,
    #[serde(default)]
    pub files: Vec<GoogleFile>,
    /// Given when there are more files.
    #[serde(default)]
    pub next_page_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoogleEvent {
    pub id: String,
    pub calendar: String,
    pub calendar_name: String,
    /// Whether events of its calendar can be changed.
    pub writable: bool,
    pub title: String,
    pub all_day: bool,
    /// RFC 3339, or a date when it is `all_day`.
    pub start: String,
    /// Like `start`; the last day when it is `all_day`.
    pub end: String,
    pub location: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoogleMail {
    pub id: String,
    pub from: String,
    pub subject: String,
    pub date: String,
    pub snippet: String,
    pub unread: bool,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub in_inbox: bool,
    #[serde(default)]
    pub trashed: bool,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub attachments: Vec<String>,
    /// The page as it was sent, with its inline images in it. Not sanitized.
    #[serde(default)]
    pub html_body: Option<String>,
    #[serde(default)]
    pub attachment_items: Vec<GoogleMailAttachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoogleMailAttachment {
    pub id: String,
    /// Empty when the sender gave none.
    pub filename: String,
    pub mime_type: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub content_id: Option<String>,
    /// Whether it is meant to be shown within the mail.
    #[serde(default)]
    pub inline: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoogleFile {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub modified_at: String,
    pub link: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    /// In bytes; folders and Google's own formats have none.
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub parents: Vec<String>,
}
