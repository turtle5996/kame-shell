//! The computer tasks this server is running, one for each node, which the user
//! can redirect, stop or answer while they run.

use crate::{
    error::{AppError, Result},
    AppState, Core,
};
use kame_protocol::{
    ClientEvent, ComputerControl, ComputerFenceRequest, ComputerLeaseRequest,
    ComputerLeaseResponse, FenceReason, SteerKind,
};
use std::time::Duration;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{sleep_until, timeout, timeout_at, Instant};
use uuid::Uuid;

const LEASE_TTL_MS: u64 = 6000;
const LEASE_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub(crate) struct ComputerSessions {
    active: Mutex<HashMap<String, Arc<Session>>>,
    aborted_at: Mutex<HashMap<String, Instant>>,
}

struct Session {
    task_id: String,
    epoch: AtomicU64,
    seq: AtomicU32,
    core: std::sync::Weak<Core>,
    node_id: String,
    visible: AtomicBool,
    quick: bool,
    cancel: watch::Sender<bool>,
    steer: mpsc::UnboundedSender<String>,
    status: Mutex<SessionStatus>,
}

#[derive(Default)]
struct SessionStatus {
    latest: Option<ClientEvent>,
    pending: Option<PendingConfirm>,
}

impl SessionStatus {
    fn take_confirm(&mut self) -> Option<PendingConfirm> {
        if matches!(&self.latest, Some(ClientEvent::ComputerStatus { approval_id: Some(_), .. })) {
            self.latest = None;
        }
        self.pending.take()
    }
}

pub(crate) type QuickOutcome = Result<(String, Option<kame_protocol::Screenshot>)>;
type Completion = oneshot::Receiver<QuickOutcome>;

struct PendingConfirm {
    legacy: bool,
    created: std::time::Instant,
    completion: Option<Completion>,
    id: String,
    epoch: u64,
    reply: oneshot::Sender<bool>,
}

/// The running task's end of its session.
pub(crate) struct SessionHandle {
    session: Arc<Session>,
    leased: watch::Receiver<Option<bool>>,
    cancel: watch::Receiver<bool>,
    steer: mpsc::UnboundedReceiver<String>,
    /// Instructions received but not yet acted on.
    instructions: Vec<String>,
}

/// Ends the session when dropped, however its task ends.
pub(crate) struct SessionGuard {
    pub(crate) outcome: Option<String>,
    core: AppState,
    node_id: String,
    session: Arc<Session>,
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
fn emit_status(core: &Core, session: &Session, state: &str, status: Status) {
    let node_id = &session.node_id;
    // Held while sending, so that nothing overtakes `aborted`.
    let active = core.computer_sessions.active.lock().unwrap();
    let Some(current) = active.get(node_id) else { return };
    if current.task_id == session.task_id {
        publish(core, node_id, state, status, current);
    }
}

fn publish(core: &Core, node_id: &str, state: &str, status: Status, session: &Session) {
    let mut current = session.status.lock().unwrap();
    let approval_id = if state == "confirming" {
        let Some(pending) = &current.pending else { return };
        Some(pending.id.clone())
    } else {
        None
    };
    let stopped = *session.cancel.borrow();
    if stopped && matches!(state, "running" | "confirming") {
        return;
    }
    let (highlight_x, highlight_y, highlight_label) = match status.highlight {
        Some((x, y, label)) => (Some(x), Some(y), Some(label)),
        None => (None, None, None),
    };
    let event = ClientEvent::ComputerStatus {
        node_id: node_id.to_owned(),
        task_id: Some(session.task_id.clone()),
        epoch: Some(session.epoch.load(Ordering::SeqCst)),
        approval_id,
        state: state.to_owned(),
        status_text: status.text,
        highlight_x,
        highlight_y,
        highlight_label,
        confirm_prompt: status.confirm_prompt,
    };
    current.latest = matches!(state, "running" | "confirming").then(|| event.clone());
    core.emit(event);
}

/// Returns only on lease loss. Cancellation drops the in-flight RPC or sleep.
async fn maintain_lease<F: std::future::Future<Output = Result<ComputerLeaseResponse>>>(
    remote: bool,
    ready: &watch::Sender<Option<bool>>,
    mut request: impl FnMut() -> F,
) {
    // A previous guard's remote release may still be in flight.
    let mut backoff = [200, 400, 800].into_iter();
    let mut expires = None;
    loop {
        let started = Instant::now();
        if expires.is_some_and(|end| started >= end) {
            return;
        }
        let deadline = started + LEASE_TIMEOUT;
        let reply = timeout_at(deadline.min(expires.unwrap_or(deadline)), request()).await;
        let now = Instant::now();
        if expires.is_some_and(|end| now >= end) {
            return;
        }
        let delay = match reply {
            Ok(Ok(reply)) if reply.granted => {
                // Count the round trip against the TTL. A delayed reply must
                // never extend ownership beyond the node's deadline.
                let ttl = Duration::from_millis(reply.expires_in_ms.min(LEASE_TTL_MS));
                let end = started + ttl;
                if now >= end {
                    return;
                }
                if expires.is_none() {
                    ready.send_replace(Some(true));
                }
                expires = Some(end);
                ttl / 3
            }
            Ok(Ok(_)) if expires.is_some() => return,
            Ok(Err(e))
                if !e.status.is_server_error() && !matches!(e.status.as_u16(), 408 | 429) =>
            {
                return;
            }
            // Transport failures don't revoke an already granted lease.
            _ if expires.is_some() => Duration::from_millis(400),
            _ if remote => {
                let Some(ms) = backoff.next() else { return };
                Duration::from_millis(ms)
            }
            _ => return,
        };
        let next = now + delay;
        sleep_until(next.min(expires.unwrap_or(next))).await;
    }
}

impl Session {
    fn invalidate(&self, reason: FenceReason) {
        let mut status = self.status.lock().unwrap();
        let epoch = self.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        status.take_confirm();
        if reason != FenceReason::Steer {
            self.cancel.send_replace(true);
        } else if let Some(ClientEvent::ComputerStatus { epoch: current, .. }) = &mut status.latest
        {
            *current = Some(epoch);
        }
        drop(status);
        let Some(core) = self.core.upgrade() else { return };
        let id = self.node_id.clone();
        let req = ComputerFenceRequest {
            task_id: Some(self.task_id.clone()),
            min_epoch: (reason == FenceReason::Steer).then_some(epoch),
            reason,
        };
        if id == core.local_node_id {
            core.computer_gate.fence(req);
            return;
        }
        // Fence legacy forwarding synchronously, before the last heartbeat can renew.
        crate::routes::desktop_gate(&core, &id).fence(req.clone());
        tokio::spawn(async move {
            if let Err(e) = crate::routes::computer_fence(&core, &id, req).await {
                tracing::warn!(%id,%e,"computer fence failed");
            }
        });
    }

    fn lease(&self, release: bool) -> ComputerLeaseRequest {
        ComputerLeaseRequest { task_id: self.task_id.clone(), ttl_ms: LEASE_TTL_MS, release }
    }

    async fn heartbeat(self: Arc<Self>, core: AppState, ready: watch::Sender<Option<bool>>) {
        let mut cancel = self.cancel.subscribe();
        let remote = self.node_id != core.local_node_id;
        tokio::select! {
            biased;
            _ = cancel.wait_for(|stopped| *stopped) => {}
            _ = maintain_lease(remote, &ready, || {
                crate::routes::computer_lease(&core, &self.node_id, self.lease(false))
            }) => {
                let text = Some("기기의 조작 권한을 확보하거나 유지할 수 없습니다.".into());
                self.abort(&core, FenceReason::Disconnect, Status { text, ..Default::default() });
                ready.send_replace(Some(false));
            }
        }
        let release = crate::routes::computer_lease(&core, &self.node_id, self.lease(true));
        let _ = timeout(LEASE_TIMEOUT, release).await;
    }

    fn abort(&self, core: &Core, reason: FenceReason, status: Status) {
        let active = core.computer_sessions.active.lock().unwrap();
        if active.get(&self.node_id).is_none_or(|s| s.task_id != self.task_id)
            || *self.cancel.borrow()
        {
            return;
        }
        core.computer_sessions
            .aborted_at
            .lock()
            .unwrap()
            .insert(self.node_id.clone(), Instant::now());
        self.invalidate(reason);
        if self.visible.load(Ordering::SeqCst) {
            publish(core, &self.node_id, "aborted", status, self);
        }
    }

    fn stop(&self, core: &Core) {
        if !*self.cancel.borrow() {
            self.invalidate(FenceReason::Disconnect);
        }
        if self.node_id == core.local_node_id {
            core.computer_gate.handle_lease(self.lease(true));
        }
    }
}

impl ComputerSessions {
    /// Opens the session of a task on a node, stopping one that is still there.
    pub(crate) fn start(
        core: &AppState,
        node_id: &str,
        goal: &str,
    ) -> (SessionHandle, SessionGuard) {
        Self::begin(core, node_id, Some(goal), None)
            .expect("a background task can replace any session")
    }

    /// A live input is interruptible but has only a transient pointer, no task badge.
    pub(crate) fn quick(core: &AppState, node_id: &str) -> Result<(SessionHandle, SessionGuard)> {
        Self::begin(core, node_id, None, None)
    }

    pub(crate) fn cli(
        core: &AppState,
        node_id: &str,
        task: String,
    ) -> Result<(SessionHandle, SessionGuard)> {
        Self::begin(core, node_id, None, Some(task))
    }

    fn begin(
        core: &AppState,
        node_id: &str,
        goal: Option<&str>,
        task: Option<String>,
    ) -> Result<(SessionHandle, SessionGuard)> {
        let sessions = &core.computer_sessions;
        let quick = goal.is_none();
        let task_id = task.unwrap_or_else(|| Uuid::new_v4().to_string());
        let (cancel, canceled) = watch::channel(false);
        let (steer, steered) = mpsc::unbounded_channel();
        let session = Arc::new(Session {
            task_id,
            epoch: AtomicU64::new(1),
            seq: AtomicU32::new(0),
            core: Arc::downgrade(core),
            node_id: node_id.to_owned(),
            visible: AtomicBool::new(!quick),
            quick,
            cancel,
            steer,
            status: Mutex::default(),
        });
        let mut active = sessions.active.lock().unwrap();
        if quick && active.contains_key(node_id) {
            return Err(AppError::conflict("이미 조작 중입니다. 결과를 기다리세요."));
        }
        let old = active.insert(node_id.to_owned(), session.clone());
        drop(active);
        sessions.aborted_at.lock().unwrap().remove(node_id);
        if let Some(old) = old {
            old.stop(core);
        }
        let (ready, leased) = watch::channel(None);
        tokio::spawn(session.clone().heartbeat(core.clone(), ready));
        if let Some(goal) = goal {
            let text = Some(crate::discord::shorten(goal, 80));
            emit_status(core, &session, "running", Status { text, ..Default::default() });
        }
        Ok((
            SessionHandle {
                session: session.clone(),
                leased,
                cancel: canceled,
                steer: steered,
                instructions: Vec::new(),
            },
            SessionGuard {
                outcome: None,
                core: core.clone(),
                node_id: node_id.to_owned(),
                session,
            },
        ))
    }

    /// The session of a node, unless it has been told to stop.
    fn get(&self, node_id: &str) -> Option<Arc<Session>> {
        let session = self.active.lock().unwrap().get(node_id).cloned();
        session.filter(|s| !*s.cancel.borrow())
    }

    pub(crate) fn pending(&self, node: &str) -> Option<(String, std::time::Instant, bool)> {
        let session = self.get(node)?;
        let status = session.status.lock().unwrap();
        let p = status.pending.as_ref()?;
        Some((p.id.clone(), p.created, p.completion.is_some()))
    }

    pub(crate) fn is_active(&self, node_id: &str) -> bool {
        self.get(node_id).is_some()
    }

    pub(crate) fn recently_aborted(&self, node_id: &str, within: Duration) -> bool {
        self.aborted_at
            .lock()
            .unwrap()
            .get(node_id)
            .is_some_and(|at| at.elapsed() < within)
    }

    /// The nodes with a running task.
    pub(crate) fn nodes(&self) -> Vec<String> {
        let active = self.active.lock().unwrap();
        active.iter().filter(|(_, s)| !*s.cancel.borrow()).map(|(id, _)| id.clone()).collect()
    }

    /// Replay visible tasks to a newly connected WebSocket client.
    pub(crate) fn snapshot(&self) -> Vec<ClientEvent> {
        let active = self.active.lock().unwrap();
        active
            .values()
            .filter_map(|session| {
                let status = session.status.lock().unwrap();
                if *session.cancel.borrow() {
                    return None;
                }
                status.latest.clone()
            })
            .collect()
    }

    /// Hands a new instruction to the task of a node; `false` if there is none.
    pub(crate) fn steer(&self, node_id: &str, instruction: &str) -> bool {
        self.get(node_id).is_some_and(|s| {
            if s.quick {
                return false;
            }
            s.invalidate(FenceReason::Steer);
            s.steer.send(instruction.to_owned()).is_ok()
        })
    }

    /// Does what the user said, and tells what that was.
    pub(crate) fn control(
        &self,
        core: &Core,
        node_id: &str,
        control: ComputerControl,
    ) -> Result<&'static str> {
        self.control_with_completion(core, node_id, control, &mut None)
    }

    pub(crate) fn control_with_completion(
        &self,
        core: &Core,
        node_id: &str,
        control: ComputerControl,
        completion: &mut Option<Completion>,
    ) -> Result<&'static str> {
        let none = || AppError::conflict("진행 중인 컴퓨터 작업이 없습니다.");
        let approve = matches!(control, ComputerControl::Approve { .. });
        match control {
            ComputerControl::Abort => {
                let session = self.get(node_id).ok_or_else(none)?;
                session.abort(core, FenceReason::Abort, Status::default());
                Ok("작업을 중단했습니다.")
            }
            ComputerControl::Steer { instruction, kind, approval_id } => {
                match kind {
                    Some(SteerKind::Cancel) => {
                        return self.control(core, node_id, ComputerControl::Abort)
                    }
                    Some(SteerKind::Approve | SteerKind::Deny) => {
                        let id = approval_id
                            .filter(|id| !id.is_empty())
                            .ok_or_else(|| AppError::bad_request("approval_id is required"))?;
                        let control = if kind == Some(SteerKind::Approve) {
                            ComputerControl::Approve { approval_id: Some(id) }
                        } else {
                            ComputerControl::Reject { approval_id: Some(id) }
                        };
                        return self.control_with_completion(core, node_id, control, completion);
                    }
                    Some(SteerKind::Comment) => return Ok("진행 중인 작업을 유지합니다."),
                    _ => {}
                }
                let instruction = instruction.trim();
                if instruction.is_empty() {
                    return Err(AppError::bad_request("instruction is required"));
                }
                let instruction = match kind.unwrap_or_default() {
                    SteerKind::Append => {
                        format!("기존 목표를 유지하고 다음 작업도 추가하세요. {instruction}")
                    }
                    SteerKind::Constrain => {
                        format!("기존 목표에 다음 제약을 적용하세요. {instruction}")
                    }
                    _ => instruction.to_owned(),
                };
                self.steer(node_id, &instruction)
                    .then_some("진행 중인 작업에 새 지시를 바로 반영했습니다.")
                    .ok_or_else(none)
            }
            ComputerControl::Approve { approval_id } | ComputerControl::Reject { approval_id } => {
                let expired = || AppError::conflict("만료되었거나 일치하지 않는 승인 요청입니다.");
                let session = self.get(node_id).ok_or_else(|| {
                    if approval_id.is_some() {
                        expired()
                    } else {
                        none()
                    }
                })?;
                let mut status = session.status.lock().unwrap();
                if status.pending.as_ref().is_none_or(|p| {
                    p.epoch != session.epoch.load(Ordering::SeqCst)
                        || approval_id.as_ref().map_or(!p.legacy, |id| id != &p.id)
                }) {
                    return Err(expired());
                }
                let pending = status
                    .take_confirm()
                    .ok_or_else(|| AppError::conflict("확인을 기다리는 동작이 없습니다."))?;
                pending.reply.send(approve).map_err(|_| expired())?;
                if approve {
                    *completion = pending.completion;
                }
                Ok(if approve { "승인했습니다." } else { "거절했습니다." })
            }
        }
    }
}

impl SessionHandle {
    pub(crate) fn emit_status(&self, core: &Core, state: &str, status: Status) {
        emit_status(core, &self.session, state, status);
    }

    pub(crate) fn task_id(&self) -> &str {
        &self.session.task_id
    }
    pub(crate) fn epoch(&self) -> u64 {
        self.session.epoch.load(Ordering::SeqCst)
    }
    pub(crate) fn next_seq(&self) -> u32 {
        self.session.seq.fetch_add(1, Ordering::Relaxed)
    }
    pub(crate) async fn wait_lease(&mut self) -> Result<()> {
        let granted = tokio::select! {
            biased;
            _=self.cancel.wait_for(|v|*v)=>false,
            ready=self.leased.wait_for(Option::is_some)=>ready.is_ok_and(|v|*v==Some(true)),
        };
        if granted {
            Ok(())
        } else {
            Err(AppError::conflict("기기의 조작 권한을 확보하지 못했습니다."))
        }
    }
    pub(crate) fn cancellation(&self) -> watch::Receiver<bool> {
        self.cancel.clone()
    }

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
    pub(crate) fn await_confirm_with_id(&self) -> (String, oneshot::Receiver<bool>) {
        let id = Uuid::new_v4().to_string();
        let answer = self.register(id.clone(), None, true);
        (id, answer)
    }

    /// Keep the node's challenge ID intact for approval and the subsequent action.
    pub(crate) fn await_node_confirm(&self, id: String) -> oneshot::Receiver<bool> {
        self.register_confirm(id, None)
    }

    pub(crate) fn register_confirm(
        &self,
        id: String,
        completion: Option<Completion>,
    ) -> oneshot::Receiver<bool> {
        self.register(id, completion, false)
    }

    fn register(
        &self,
        id: String,
        completion: Option<Completion>,
        legacy: bool,
    ) -> oneshot::Receiver<bool> {
        let (reply, answer) = oneshot::channel();
        let mut status = self.session.status.lock().unwrap();
        if !self.is_aborted() {
            self.session.visible.store(true, Ordering::SeqCst);
            status.take_confirm();
            status.pending = Some(PendingConfirm {
                legacy,
                created: std::time::Instant::now(),
                completion,
                id,
                epoch: self.epoch(),
                reply,
            });
        }
        answer
    }

    pub(crate) fn forget_confirm(&self) {
        self.session.status.lock().unwrap().take_confirm();
    }
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        let mut active = self.core.computer_sessions.active.lock().unwrap();
        if active.get(&self.node_id).is_none_or(|s| s.task_id != self.session.task_id) {
            return;
        }
        if self.session.visible.load(Ordering::SeqCst) && !*self.session.cancel.borrow() {
            publish(
                &self.core,
                &self.node_id,
                "idle",
                Status { text: self.outcome.take(), ..Default::default() },
                &self.session,
            );
        }
        active.remove(&self.node_id);
        self.session.stop(&self.core);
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

    fn lease_reply(granted: bool, expires_in_ms: u64) -> Result<ComputerLeaseResponse> {
        Ok(ComputerLeaseResponse { granted, owner_task_id: None, expires_in_ms })
    }

    #[tokio::test]
    async fn remote_takeover_has_four_attempts_but_renewal_denial_is_final() {
        let (ready, leased) = watch::channel(None);
        let mut attempts = 0;
        maintain_lease(true, &ready, || {
            attempts += 1;
            std::future::ready(match attempts {
                1..=3 => lease_reply(false, 500),
                4 => lease_reply(true, 600),
                5 => lease_reply(false, 500),
                _ => panic!("retried a denied renewal"),
            })
        })
        .await;
        assert_eq!(attempts, 5);
        assert_eq!(*leased.borrow(), Some(true));
    }

    #[tokio::test]
    async fn takeover_stops_after_four_denials() {
        let (ready, leased) = watch::channel(None);
        let mut attempts = 0;
        maintain_lease(true, &ready, || {
            attempts += 1;
            assert!(attempts <= 4);
            std::future::ready(lease_reply(false, 500))
        })
        .await;
        assert_eq!(attempts, 4);
        assert_eq!(*leased.borrow(), None);
    }

    #[tokio::test]
    async fn timeout_and_transport_failure_preserve_the_lease_until_retry() {
        let (ready, leased) = watch::channel(None);
        let mut attempts = 0;
        maintain_lease(true, &ready, || {
            attempts += 1;
            if attempts > 1 {
                assert_eq!(*leased.borrow(), Some(true));
            }
            let attempt = attempts;
            async move {
                match attempt {
                    1 => lease_reply(true, LEASE_TTL_MS),
                    2 => std::future::pending().await,
                    3 => Err(AppError::new(axum::http::StatusCode::BAD_GATEWAY, "offline")),
                    4 => lease_reply(true, 600),
                    5 => lease_reply(false, 500),
                    _ => panic!("unexpected renewal"),
                }
            }
        })
        .await;
        assert_eq!(attempts, 5);
    }

    #[tokio::test]
    async fn a_hanging_renewal_cannot_outlive_the_previous_ttl() {
        let (ready, _) = watch::channel(None);
        let mut attempts = 0;
        let renewal = maintain_lease(true, &ready, || {
            attempts += 1;
            let attempt = attempts;
            async move {
                match attempt {
                    1 => lease_reply(true, 300),
                    2 => std::future::pending().await,
                    _ => panic!("attempted to reacquire an expired lease"),
                }
            }
        });
        timeout(Duration::from_secs(1), renewal).await.unwrap();
        assert_eq!(attempts, 2);
    }

    #[tokio::test]
    async fn lease_loss_aborts_once_and_cancels_pending_approval() {
        let (core, _dir) = core().await;
        let node = &core.local_node_id;
        let mut events = core.events.subscribe();
        let (mut handle, guard) = ComputerSessions::start(&core, node, "goal");
        handle.wait_lease().await.unwrap();
        let reply = handle.await_node_confirm("challenge".into());
        handle.emit_status(&core, "confirming", Status::default());
        assert!(core.computer_gate.release(handle.task_id()));
        assert!(core.computer_gate.acquire_or_renew("other", LEASE_TTL_MS).granted);
        let stop = timeout(Duration::from_secs(4), handle.interrupted()).await.unwrap();
        assert_eq!(stop, Interrupt::Abort);
        assert!(reply.await.is_err());
        assert!(handle.wait_lease().await.is_err());
        assert!(core.computer_sessions.snapshot().is_empty());
        drop(guard);
        assert_eq!(states(&mut events), ["running", "confirming", "aborted"]);
        assert!(!core.computer_gate.acquire_or_renew("third", LEASE_TTL_MS).granted);
    }

    #[tokio::test]
    async fn snapshot_replays_only_live_status_and_the_exact_node_challenge() {
        let (core, _dir) = core().await;
        let node = &core.local_node_id;
        let sessions = &core.computer_sessions;
        let (handle, guard) = ComputerSessions::quick(&core, node).unwrap();
        assert!(sessions.snapshot().is_empty());
        let reply = handle.await_node_confirm("challenge".into());
        let status = Status { confirm_prompt: Some("send?".into()), ..Default::default() };
        handle.emit_status(&core, "confirming", status);
        let approve = |id: &str| {
            sessions.control(
                &core,
                node,
                ComputerControl::Approve { approval_id: Some(id.to_owned()) },
            )
        };
        assert!(approve("old").is_err());
        for action in [
            ComputerControl::Approve { approval_id: None },
            ComputerControl::Reject { approval_id: None },
        ] {
            assert!(sessions.control(&core, node, action).is_err());
        }
        assert!(matches!(sessions.snapshot().as_slice(), [ClientEvent::ComputerStatus {
            approval_id: Some(id), confirm_prompt: Some(prompt), task_id: Some(task), epoch: Some(1), ..
        }] if id == "challenge" && prompt == "send?" && task == handle.task_id()));
        approve("challenge").unwrap();
        assert_eq!(reply.await, Ok(true));
        assert!(sessions.snapshot().is_empty());
        handle.emit_status(&core, "running", Status::default());
        assert!(matches!(sessions.snapshot().as_slice(), [ClientEvent::ComputerStatus {
            state, approval_id: None, ..
        }] if state == "running"));
        drop(guard);
        assert!(sessions.snapshot().is_empty());
    }

    #[tokio::test]
    async fn steering_preserves_append_and_constraint_intent() {
        let (core, _dir) = core().await;
        let node = &core.local_node_id;
        let (mut handle, _guard) = ComputerSessions::start(&core, node, "goal");
        for kind in [SteerKind::Replace, SteerKind::Append, SteerKind::Constrain] {
            let control = ComputerControl::Steer {
                instruction: "x".into(),
                kind: Some(kind),
                approval_id: None,
            };
            core.computer_sessions.control(&core, node, control).unwrap();
        }
        let instructions = handle.take_instructions();
        assert_eq!(instructions[0], "x");
        assert!(instructions[1].contains("추가") && instructions[1].ends_with('x'));
        assert!(instructions[2].contains("제약") && instructions[2].ends_with('x'));
        assert_eq!(handle.epoch(), 4);
    }

    #[tokio::test]
    async fn structured_steering_only_redirects_for_instructions() {
        let (core, _dir) = core().await;
        let node = &core.local_node_id;
        let (mut handle, _guard) = ComputerSessions::start(&core, node, "goal");
        let steer = |kind: &str, id: Option<&str>| {
            let control = serde_json::from_value(serde_json::json!({
                "action":"steer", "kind":kind, "instruction":"x", "approval_id":id
            }))
            .unwrap();
            core.computer_sessions.control(&core, node, control)
        };
        steer("comment", None).unwrap();
        assert_eq!(handle.epoch(), 1);
        for kind in ["redirect", "correct"] {
            steer(kind, None).unwrap();
        }
        assert_eq!(handle.take_instructions(), ["x", "x"]);
        for (kind, expected) in [("approve", true), ("deny", false)] {
            let answer = handle.await_node_confirm("key".into());
            assert!(steer(kind, None).is_err());
            assert!(steer(kind, Some("wrong")).is_err());
            steer(kind, Some("key")).unwrap();
            assert_eq!(answer.await.unwrap(), expected);
        }
        steer("cancel", None).unwrap();
        assert!(handle.is_aborted());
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
        handle.emit_status(&core, "running", Status::default());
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
    async fn approval_is_bound_to_the_current_epoch() {
        let (core, _dir) = core().await;
        let node = &core.local_node_id;
        let (mut handle, guard) = ComputerSessions::start(&core, node, "goal");
        handle.wait_lease().await.unwrap();
        assert_eq!(handle.epoch(), 1);
        let (old, reply) = handle.await_confirm_with_id();
        assert!(core.computer_sessions.steer(node, "new"));
        assert!(reply.await.is_err());
        assert_eq!(handle.epoch(), 2);
        let (id, reply) = handle.await_confirm_with_id();
        let approve = |id| {
            core.computer_sessions.control(
                &core,
                node,
                ComputerControl::Approve { approval_id: Some(id) },
            )
        };
        assert_eq!(approve(old).unwrap_err().status.as_u16(), 409);
        approve(id.clone()).unwrap();
        assert_eq!(reply.await, Ok(true));
        assert!(approve(id).is_err());
        assert!(!core.computer_gate.acquire_or_renew("other", 6000).granted);
        drop(guard);
        assert!(core.computer_gate.acquire_or_renew("other", 6000).granted);
    }

    #[tokio::test]
    async fn confirmations_are_answered_once() {
        let (core, _dir) = core().await;
        let (handle, _guard) = ComputerSessions::start(&core, "n", "goal");
        let answer = |control| core.computer_sessions.control(&core, "n", control);
        assert!(answer(ComputerControl::Approve { approval_id: None }).is_err());
        for (control, approved) in [
            (ComputerControl::Approve { approval_id: None }, true),
            (ComputerControl::Reject { approval_id: None }, false),
        ] {
            let reply = handle.await_confirm_with_id().1;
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
                .post(format!(
                    "http://{address}/api/v1/nodes/{}/computer/control",
                    core.local_node_id
                ))
                .bearer_auth("t")
                .json(&body)
                .send();
            async { request.await.unwrap().status().as_u16() }
        };
        assert_eq!(post(serde_json::json!({"action": "abort"})).await, 409);
        let (mut handle, _guard) = ComputerSessions::start(&core, &core.local_node_id, "goal");
        let steer = serde_json::json!({"action": "steer", "instruction": "아래"});
        assert_eq!(post(steer).await, 204);
        assert_eq!(handle.take_instructions(), ["아래"]);
        let reply = handle.await_confirm_with_id().1;
        assert_eq!(post(serde_json::json!({"action": "approve"})).await, 204);
        assert_eq!(reply.await, Ok(true));
        assert_eq!(post(serde_json::json!({"action": "reject"})).await, 409);
        assert_eq!(post(serde_json::json!({"action": "abort"})).await, 204);
        assert!(handle.is_aborted());
    }
}
