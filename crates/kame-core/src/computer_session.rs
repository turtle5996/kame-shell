//! The computer tasks this server is running, one for each node, which the user
//! can redirect, stop or answer while they run.

use crate::{
    error::{AppError, Result},
    AppState, Core,
};
use kame_protocol::{ClientEvent, ComputerControl};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::{mpsc, oneshot, watch};

#[derive(Default)]
pub(crate) struct ComputerSessions {
    active: Mutex<HashMap<String, Arc<Session>>>,
    next_task: AtomicU64,
}

struct Session {
    task_id: u64,
    quick: bool,
    cancel: watch::Sender<bool>,
    steer: mpsc::UnboundedSender<String>,
    pending_confirm: Mutex<Option<PendingConfirm>>,
}

struct PendingConfirm {
    reply: oneshot::Sender<bool>,
}

/// The running task's end of its session.
pub(crate) struct SessionHandle {
    session: Arc<Session>,
    cancel: watch::Receiver<bool>,
    steer: mpsc::UnboundedReceiver<String>,
    /// Instructions received but not yet acted on.
    instructions: Vec<String>,
}

/// Ends the session when dropped, however its task ends.
pub(crate) struct SessionGuard {
    core: AppState,
    node_id: String,
    task_id: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Interrupt {
    Abort,
    Steer,
}

/// A `computer.status` event to be filled in.
#[derive(Default)]
pub(crate) struct Status {
    pub text: Option<String>,
    /// Screen points and a label for them.
    pub highlight: Option<(i32, i32, String)>,
    pub confirm_prompt: Option<String>,
}

/// Tells the clients where a task stands. A task that was stopped no longer says
/// that it is running, which would leave that on the screen for good.
pub(crate) fn emit_status(core: &Core, node_id: &str, state: &str, status: Status) {
    // Held while sending, so that nothing overtakes `aborted`.
    let active = core.computer_sessions.active.lock().unwrap();
    let stopped = active.get(node_id).is_some_and(|s| *s.cancel.borrow());
    if stopped && matches!(state, "running" | "confirming") {
        return;
    }
    let (highlight_x, highlight_y, highlight_label) = match status.highlight {
        Some((x, y, label)) => (Some(x), Some(y), Some(label)),
        None => (None, None, None),
    };
    core.emit(ClientEvent::ComputerStatus {
        node_id: node_id.to_owned(),
        state: state.to_owned(),
        status_text: status.text,
        highlight_x,
        highlight_y,
        highlight_label,
        confirm_prompt: status.confirm_prompt,
    });
}

impl ComputerSessions {
    /// Opens the session of a task on a node, stopping one that is still there.
    pub(crate) fn start(
        core: &AppState,
        node_id: &str,
        goal: &str,
    ) -> (SessionHandle, SessionGuard) {
        Self::begin(core, node_id, Some(goal)).expect("a background task can replace any session")
    }

    /// A live input is interruptible but has only a transient pointer, no task badge.
    pub(crate) fn quick(core: &AppState, node_id: &str) -> Result<(SessionHandle, SessionGuard)> {
        Self::begin(core, node_id, None)
    }

    fn begin(
        core: &AppState,
        node_id: &str,
        goal: Option<&str>,
    ) -> Result<(SessionHandle, SessionGuard)> {
        let sessions = &core.computer_sessions;
        let quick = goal.is_none();
        let task_id = sessions.next_task.fetch_add(1, Ordering::Relaxed);
        let (cancel, canceled) = watch::channel(false);
        let (steer, steered) = mpsc::unbounded_channel();
        let session =
            Arc::new(Session { task_id, quick, cancel, steer, pending_confirm: Mutex::default() });
        let mut active = sessions.active.lock().unwrap();
        if quick && active.contains_key(node_id) {
            return Err(AppError::conflict("이미 조작 중입니다. 결과를 기다리세요."));
        }
        let old = active.insert(node_id.to_owned(), session.clone());
        drop(active);
        if let Some(old) = old {
            old.cancel.send_replace(true);
        }
        if let Some(goal) = goal {
            let text = Some(crate::discord::shorten(goal, 80));
            emit_status(core, node_id, "running", Status { text, ..Default::default() });
        }
        Ok((
            SessionHandle { session, cancel: canceled, steer: steered, instructions: Vec::new() },
            SessionGuard { core: core.clone(), node_id: node_id.to_owned(), task_id },
        ))
    }

    /// The session of a node, unless it has been told to stop.
    fn get(&self, node_id: &str) -> Option<Arc<Session>> {
        let session = self.active.lock().unwrap().get(node_id).cloned();
        session.filter(|s| !*s.cancel.borrow())
    }

    pub(crate) fn is_active(&self, node_id: &str) -> bool {
        self.get(node_id).is_some()
    }

    /// The nodes with a running task.
    pub(crate) fn nodes(&self) -> Vec<String> {
        let active = self.active.lock().unwrap();
        active.iter().filter(|(_, s)| !*s.cancel.borrow()).map(|(id, _)| id.clone()).collect()
    }

    /// Hands a new instruction to the task of a node; `false` if there is none.
    pub(crate) fn steer(&self, node_id: &str, instruction: &str) -> bool {
        self.get(node_id).is_some_and(|s| !s.quick && s.steer.send(instruction.to_owned()).is_ok())
    }

    /// Does what the user said, and tells what that was.
    pub(crate) fn control(
        &self,
        core: &Core,
        node_id: &str,
        control: ComputerControl,
    ) -> Result<&'static str> {
        let none = || AppError::conflict("진행 중인 컴퓨터 작업이 없습니다.");
        match control {
            ComputerControl::Abort => {
                let session = self.get(node_id).ok_or_else(none)?;
                session.cancel.send_replace(true);
                if !session.quick {
                    emit_status(core, node_id, "aborted", Status::default());
                }
                Ok("작업을 중단했습니다.")
            }
            ComputerControl::Steer { instruction } => {
                let instruction = instruction.trim();
                if instruction.is_empty() {
                    return Err(AppError::bad_request("instruction is required"));
                }
                self.steer(node_id, instruction)
                    .then_some("진행 중인 작업에 새 지시를 바로 반영했습니다.")
                    .ok_or_else(none)
            }
            ComputerControl::Approve | ComputerControl::Reject => {
                let approve = control == ComputerControl::Approve;
                let session = self.get(node_id).ok_or_else(none)?;
                let pending = session.pending_confirm.lock().unwrap().take();
                let pending = pending
                    .ok_or_else(|| AppError::conflict("확인을 기다리는 동작이 없습니다."))?;
                let _ = pending.reply.send(approve);
                Ok(if approve { "승인했습니다." } else { "거절했습니다." })
            }
        }
    }
}

impl SessionHandle {
    pub(crate) fn is_aborted(&self) -> bool {
        *self.cancel.borrow()
    }

    /// Waits until the user stops or redirects the task. Cancel safe.
    pub(crate) async fn interrupted(&mut self) -> Interrupt {
        if !self.instructions.is_empty() && !self.is_aborted() {
            return Interrupt::Steer;
        }
        let cancel = &mut self.cancel;
        tokio::select! {
            biased;
            // The session holds the sender, so it cannot be gone.
            () = async { let _ = cancel.wait_for(|canceled| *canceled).await; } => Interrupt::Abort,
            Some(instruction) = self.steer.recv() => {
                self.instructions.push(instruction);
                Interrupt::Steer
            }
        }
    }

    /// Whether there are instructions to act on.
    pub(crate) fn is_steered(&mut self) -> bool {
        while let Ok(instruction) = self.steer.try_recv() {
            self.instructions.push(instruction);
        }
        !self.instructions.is_empty()
    }

    pub(crate) fn take_instructions(&mut self) -> Vec<String> {
        self.is_steered();
        std::mem::take(&mut self.instructions)
    }

    /// Where the user's answer arrives, until [`Self::forget_confirm`].
    pub(crate) fn await_confirm(&self) -> oneshot::Receiver<bool> {
        let (reply, answer) = oneshot::channel();
        *self.session.pending_confirm.lock().unwrap() = Some(PendingConfirm { reply });
        answer
    }

    pub(crate) fn forget_confirm(&self) {
        self.session.pending_confirm.lock().unwrap().take();
    }
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        let mut active = self.core.computer_sessions.active.lock().unwrap();
        if active.get(&self.node_id).is_none_or(|s| s.task_id != self.task_id) {
            return;
        }
        let silent = active.remove(&self.node_id).is_some_and(|s| s.quick || *s.cancel.borrow());
        drop(active);
        if !silent {
            emit_status(&self.core, &self.node_id, "idle", Status::default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn core() -> (AppState, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let factory = Box::new(crate::ai_config(dir.path()).unwrap());
        (Core::open(dir.path(), "t".into(), factory).await.unwrap(), dir)
    }

    fn states(events: &mut tokio::sync::broadcast::Receiver<ClientEvent>) -> Vec<String> {
        std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| match event {
                ClientEvent::ComputerStatus { state, .. } => Some(state),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn steering_and_aborting_reach_the_task() {
        let (core, _dir) = core().await;
        let mut events = core.events.subscribe();
        let sessions = &core.computer_sessions;
        assert!(!sessions.steer("n", "x"));
        let (mut handle, guard) = ComputerSessions::start(&core, "n", "goal");
        assert!(sessions.steer("n", "a") && sessions.steer("n", "b"));
        assert_eq!(handle.interrupted().await, Interrupt::Steer);
        assert_eq!(handle.take_instructions(), ["a", "b"]);
        sessions.control(&core, "n", ComputerControl::Abort).unwrap();
        assert_eq!(handle.interrupted().await, Interrupt::Abort);
        assert!(!sessions.is_active("n") && !sessions.steer("n", "c"));
        emit_status(&core, "n", "running", Status::default());
        drop(guard);
        assert_eq!(states(&mut events), ["running", "aborted"]);
    }

    #[tokio::test]
    async fn a_newer_task_takes_over_the_node() {
        let (core, _dir) = core().await;
        let mut events = core.events.subscribe();
        let (old, old_guard) = ComputerSessions::start(&core, "n", "one");
        let (_new, new_guard) = ComputerSessions::start(&core, "n", "two");
        assert!(old.is_aborted());
        drop(old_guard);
        assert!(core.computer_sessions.is_active("n"));
        drop(new_guard);
        assert!(!core.computer_sessions.is_active("n"));
        assert_eq!(states(&mut events), ["running", "running", "idle"]);
    }

    #[tokio::test]
    async fn confirmations_are_answered_once() {
        let (core, _dir) = core().await;
        let (handle, _guard) = ComputerSessions::start(&core, "n", "goal");
        let answer = |control| core.computer_sessions.control(&core, "n", control);
        assert!(answer(ComputerControl::Approve).is_err());
        for (control, approved) in
            [(ComputerControl::Approve, true), (ComputerControl::Reject, false)]
        {
            let reply = handle.await_confirm();
            answer(control.clone()).unwrap();
            assert_eq!(reply.await, Ok(approved));
            assert!(answer(control).is_err());
        }
    }

    #[tokio::test]
    async fn the_control_route_reaches_the_session() {
        let (core, _dir) = core().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = crate::router(core.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let post = |body: serde_json::Value| {
            let request = reqwest::Client::new()
                .post(format!("http://{address}/api/v1/nodes/n/computer/control"))
                .bearer_auth("t")
                .json(&body)
                .send();
            async { request.await.unwrap().status().as_u16() }
        };
        assert_eq!(post(serde_json::json!({"action": "abort"})).await, 409);
        let (mut handle, _guard) = ComputerSessions::start(&core, "n", "goal");
        let steer = serde_json::json!({"action": "steer", "instruction": "아래"});
        assert_eq!(post(steer).await, 204);
        assert_eq!(handle.take_instructions(), ["아래"]);
        let reply = handle.await_confirm();
        assert_eq!(post(serde_json::json!({"action": "approve"})).await, 204);
        assert_eq!(reply.await, Ok(true));
        assert_eq!(post(serde_json::json!({"action": "reject"})).await, 409);
        assert_eq!(post(serde_json::json!({"action": "abort"})).await, 204);
        assert!(handle.is_aborted());
    }
}
