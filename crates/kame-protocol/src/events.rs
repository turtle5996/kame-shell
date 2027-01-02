use crate::{
    BrowserState, FileTransfer, Message, Node, NodeUpdateStatus, PermissionDecision, TaskItem,
    TokenUsageRecord, TransferStatus, WorkerInfo,
};
use serde::{Deserialize, Serialize};

/// Server → client events on `/ws/client`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum ClientEvent {
    #[serde(rename = "node.status")]
    NodeStatus(Node),
    #[serde(rename = "node.deleted")]
    NodeDeleted { node_id: String },
    /// The profiles of a node were added, changed or removed: fetch them again.
    #[serde(rename = "profiles.updated")]
    ProfilesUpdated { node_id: String },
    /// A project was added, changed or removed: fetch them again. The braces
    /// make the payload an empty object.
    #[serde(rename = "projects.updated")]
    ProjectsUpdated {},
    /// The worktrees of a project were added, merged or removed.
    #[serde(rename = "worktrees.updated")]
    WorktreesUpdated { project_id: String },
    /// An automation was added, changed or removed; runs have their own event.
    #[serde(rename = "automations.updated")]
    AutomationsUpdated {},
    #[serde(rename = "main_host.changed")]
    MainHostChanged { node_id: String },
    #[serde(rename = "message.delta")]
    MessageDelta { session_id: String, message_id: String, text: String },
    #[serde(rename = "message.done")]
    MessageDone(Message),
    #[serde(rename = "message.failed")]
    MessageFailed { session_id: String, message_id: String, error: String },
    /// A session became busy or free, with `busy` of the session changing along.
    #[serde(rename = "turn.state")]
    TurnState {
        session_id: String,
        project_id: Option<String>,
        worktree_id: Option<String>,
        /// `running`, then `done` or `error`.
        status: String,
        started_at: Option<String>,
        error: Option<String>,
    },
    #[serde(rename = "usage.recorded")]
    UsageRecorded { session_id: String, usage: TokenUsageRecord },
    /// Work sent from one node to another started (`active`) or finished.
    /// Both ids are equal when the Main Host itself does the work.
    #[serde(rename = "node.activity")]
    NodeActivity {
        from_node_id: String,
        to_node_id: String,
        /// `chat` or `computer_use`.
        kind: String,
        active: bool,
    },
    /// The headless browser did something or shut down; `last_action` says which.
    #[serde(rename = "browser.updated")]
    BrowserUpdated(BrowserState),
    #[serde(rename = "transfer.progress")]
    TransferProgress { id: String, status: TransferStatus, bytes_sent: u64, total_bytes: u64 },
    #[serde(rename = "transfer.done")]
    TransferDone(FileTransfer),
    #[serde(rename = "transfer.failed")]
    TransferFailed { id: String, error: String },
    /// A run of an automation started (`running`) or ended (`completed` or `failed`).
    #[serde(rename = "automation.triggered")]
    AutomationTriggered { automation_id: String, run_id: String, status: String },
    /// A task of the board was added or changed.
    #[serde(rename = "task.status")]
    TaskStatus(TaskItem),
    /// A worker started (`running`) or ended (`done`, `failed` or `canceled`).
    #[serde(rename = "worker.updated")]
    WorkerUpdated(WorkerInfo),
    /// An agent CLI was refused a tool, which the user may allow.
    #[serde(rename = "permission.requested")]
    PermissionRequested {
        id: String,
        session_id: String,
        node_id: String,
        ai_profile_id: String,
        tool_name: String,
        prompt: String,
        created_at: String,
    },
    #[serde(rename = "permission.decided")]
    PermissionDecided {
        id: String,
        session_id: String,
        tool_name: String,
        decision: PermissionDecision,
    },
    /// An update of the server itself started, finished or failed.
    #[serde(rename = "update.status")]
    UpdateStatus(NodeUpdateStatus),
    /// The AI clicked, typed or pressed keys on a node's screen; the desktop app on
    /// that machine draws a virtual cursor from it.
    #[serde(rename = "computer.pointer")]
    ComputerPointer {
        node_id: String,
        /// `click`, `double_click`, `right_click`, `scroll`, `type`, `hotkey` or `open`.
        action: String,
        /// Screen points of a click or scroll; none for keys, which leave the cursor where it is.
        x: Option<i32>,
        y: Option<i32>,
        /// The typed text (cut short) or the keys joined by `+`.
        text_preview: Option<String>,
    },
    /// Where a computer task that this server runs stands; the desktop app on
    /// that machine shows it on screen and lets the user stop it with `Esc` twice.
    #[serde(rename = "computer.status")]
    ComputerStatus {
        node_id: String,
        /// `running`, `confirming`, `aborted` or `idle`.
        state: String,
        status_text: Option<String>,
        /// Screen points of what is about to be clicked or scrolled.
        highlight_x: Option<i32>,
        highlight_y: Option<i32>,
        highlight_label: Option<String>,
        /// What the user is asked to approve while `confirming`.
        confirm_prompt: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        epoch: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval_id: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_use_dotted_type_names() {
        let json = serde_json::to_value(ClientEvent::MessageDelta {
            session_id: "s".into(),
            message_id: "m".into(),
            text: "hi".into(),
        })
        .unwrap();
        assert_eq!(json["type"], "message.delta");
        assert_eq!(json["data"]["text"], "hi");
    }

    #[test]
    fn updates_of_lists_wire_format() {
        for (event, expected) in [
            (
                ClientEvent::ProjectsUpdated {},
                serde_json::json!({"type": "projects.updated", "data": {}}),
            ),
            (
                ClientEvent::WorktreesUpdated { project_id: "p".into() },
                serde_json::json!({"type": "worktrees.updated", "data": {"project_id": "p"}}),
            ),
            (
                ClientEvent::AutomationsUpdated {},
                serde_json::json!({"type": "automations.updated", "data": {}}),
            ),
        ] {
            assert_eq!(serde_json::to_value(&event).unwrap(), expected);
            assert_eq!(serde_json::from_value::<ClientEvent>(expected).unwrap(), event);
        }
    }

    #[test]
    fn browser_updates_carry_the_state() {
        let event = ClientEvent::BrowserUpdated(BrowserState::default());
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["type"], "browser.updated");
        assert_eq!(json["data"]["active"], false);
        assert_eq!(serde_json::from_value::<ClientEvent>(json).unwrap(), event);
    }

    #[test]
    fn permission_decisions_wire_format() {
        let event = ClientEvent::PermissionDecided {
            id: "p".into(),
            session_id: "s".into(),
            tool_name: "Bash".into(),
            decision: PermissionDecision::AlwaysAllow,
        };
        let expected = serde_json::json!({
            "type": "permission.decided",
            "data": {"id": "p", "session_id": "s", "tool_name": "Bash", "decision": "always_allow"},
        });
        assert_eq!(serde_json::to_value(&event).unwrap(), expected);
    }

    #[test]
    fn turn_state_wire_format() {
        let event = ClientEvent::TurnState {
            session_id: "s".into(),
            project_id: Some("p".into()),
            worktree_id: None,
            status: "running".into(),
            started_at: Some("2026-01-01T00:00:00.000Z".into()),
            error: None,
        };
        let expected = serde_json::json!({
            "type": "turn.state",
            "data": {
                "session_id": "s", "project_id": "p", "worktree_id": null, "status": "running",
                "started_at": "2026-01-01T00:00:00.000Z", "error": null,
            },
        });
        assert_eq!(serde_json::to_value(&event).unwrap(), expected);
        assert_eq!(serde_json::from_value::<ClientEvent>(expected).unwrap(), event);
    }

    #[test]
    fn node_activity_wire_format() {
        let event = ClientEvent::NodeActivity {
            from_node_id: "hub".into(),
            to_node_id: "mac".into(),
            kind: "computer_use".into(),
            active: true,
        };
        let json = serde_json::to_value(&event).unwrap();
        let expected = serde_json::json!({
            "type": "node.activity",
            "data": {
                "from_node_id": "hub", "to_node_id": "mac",
                "kind": "computer_use", "active": true,
            },
        });
        assert_eq!(json, expected);
        assert_eq!(serde_json::from_value::<ClientEvent>(json).unwrap(), event);
    }
}
