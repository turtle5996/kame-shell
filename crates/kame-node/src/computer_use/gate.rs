//! One execution gate per desktop, shared by all callers.

use super::observe::{Cache, Target};
use super::{
    authorize, execute_authorized, ComputerUseAction, ComputerUseDriver, ComputerUseResult,
    InputCheck, Node, NodeError, Result,
};
use kame_protocol::{
    ComputerActRequest, ComputerActResponse, ComputerActStatus, ComputerFenceRequest,
    ComputerLeaseRequest, ComputerLeaseResponse,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const REPLAY_LIMIT: usize = 64;
const APPROVAL_LIMIT: usize = 1024;
const APPROVAL_TTL: Duration = Duration::from_secs(75);
const TASK_LIMIT: usize = 1024;
const MAX_LEASE_MS: u64 = 30_000;
const EMERGENCY_STOP: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct ExecutionGate {
    // Fences and lease changes must not wait for an OS operation to return.
    control: Arc<Mutex<Control>>,
    execution: Arc<tokio::sync::Mutex<History>>,
    approvals: Mutex<VecDeque<Challenge>>,
}

#[derive(Default)]
struct Control {
    lease: Option<Lease>,
    generation: u64,
    tasks: VecDeque<Task>,
    revoked: bool,
    terminal: HashSet<String>,
    emergency: Option<Instant>,
}

#[derive(Default)]
struct Task {
    id: String,
    min_epoch: u64,
    high_water: Option<(u64, u32)>,
}

struct Lease {
    owner: String,
    started: Instant,
    ttl_ms: u64,
}

impl Lease {
    fn remaining_ms(&self) -> u64 {
        self.ttl_ms.saturating_sub(self.started.elapsed().as_millis() as u64)
    }
}

impl Control {
    fn local_aborted(&self) -> bool {
        self.emergency.is_some_and(|start| start.elapsed() < EMERGENCY_STOP)
    }

    fn owner(&self) -> Option<&str> {
        self.lease.as_ref().filter(|l| l.remaining_ms() > 0).map(|l| l.owner.as_str())
    }

    // Keep the active owner's fence and replay watermark even under churn.
    fn task(&mut self, id: &str) -> &mut Task {
        if let Some(i) = self.tasks.iter().position(|t| t.id == id) {
            return &mut self.tasks[i];
        }
        if self.tasks.len() == TASK_LIMIT {
            let i = usize::from(self.owner() == Some(self.tasks[0].id.as_str()));
            self.tasks.remove(i);
        }
        self.tasks.push_back(Task { id: id.to_owned(), ..Default::default() });
        self.tasks.back_mut().unwrap()
    }

    fn is_fenced(&self, task_id: &str, epoch: u64) -> bool {
        self.revoked
            || self.terminal.contains(task_id)
            || self.local_aborted()
            || self
                .tasks
                .iter()
                .any(|t| t.id == task_id && (t.min_epoch == u64::MAX || epoch < t.min_epoch))
    }
}

impl ExecutionGate {
    pub fn set_consent(&self, enabled: bool) {
        let mut c = self.control.lock().unwrap();
        c.revoked = !enabled;
        if !enabled {
            if let Some(lease) = c.lease.take() {
                c.terminal.insert(lease.owner);
            }
            c.generation = c.generation.wrapping_add(1);
            self.approvals.lock().unwrap().clear();
        }
    }

    pub fn acquire_or_renew(&self, task_id: &str, ttl_ms: u64) -> ComputerLeaseResponse {
        self.update_lease(task_id, Some(ttl_ms))
    }

    pub fn release(&self, task_id: &str) -> bool {
        self.update_lease(task_id, None).granted
    }

    pub fn handle_lease(&self, req: ComputerLeaseRequest) -> ComputerLeaseResponse {
        if req.release {
            self.update_lease(&req.task_id, None)
        } else {
            self.acquire_or_renew(&req.task_id, req.ttl_ms)
        }
    }

    fn update_lease(&self, task_id: &str, ttl_ms: Option<u64>) -> ComputerLeaseResponse {
        let mut control = self.control.lock().unwrap();
        if control.owner().is_none() {
            control.lease = None;
        }
        let granted = ttl_ms != Some(0)
            && control.owner().is_none_or(|owner| owner == task_id)
            && (ttl_ms.is_none() || !control.is_fenced(task_id, u64::MAX));
        if granted {
            if control.lease.is_none() || ttl_ms.is_none() {
                control.generation = control.generation.wrapping_add(1);
            }
            control.lease = ttl_ms.map(|ttl_ms| Lease {
                owner: task_id.to_owned(),
                started: Instant::now(),
                ttl_ms: ttl_ms.min(MAX_LEASE_MS),
            });
        }
        let lease = &control.lease;
        ComputerLeaseResponse {
            granted,
            owner_task_id: lease.as_ref().map(|l| l.owner.clone()),
            expires_in_ms: lease.as_ref().map_or(0, Lease::remaining_ms),
        }
    }

    pub fn fence(&self, req: ComputerFenceRequest) {
        let mut control = self.control.lock().unwrap();
        if let Some(task_id) = req.task_id {
            if req.reason != kame_protocol::FenceReason::Steer || req.min_epoch.is_none() {
                control.terminal.insert(task_id.clone());
                if control.owner() == Some(&task_id) {
                    control.lease = None;
                    control.generation = control.generation.wrapping_add(1);
                }
                return;
            }
            let min = &mut control.task(&task_id).min_epoch;
            *min = (*min).max(req.min_epoch.unwrap_or(u64::MAX));
        } else {
            // The desktop pause expires. The interrupted task must never resume.
            if let Some(owner) = control.owner().map(str::to_owned) {
                control.terminal.insert(owner);
            }
            control.lease = None;
            control.generation = control.generation.wrapping_add(1);
            control.emergency = Some(Instant::now());
        }
    }

    pub fn is_fenced(&self, task_id: &str, epoch: u64) -> bool {
        self.control.lock().unwrap().is_fenced(task_id, epoch)
    }

    pub fn local_aborted(&self) -> bool {
        self.control.lock().unwrap().local_aborted()
    }

    /// Legacy callers have no task identity. Reads are also used by the lease holder.
    pub async fn execute_v1(
        &self,
        driver: Arc<dyn ComputerUseDriver>,
        node: &Node,
        action: ComputerUseAction,
    ) -> Result<Option<ComputerUseResult>> {
        authorize(node)?;
        match &action {
            ComputerUseAction::Observe { include_screenshot, include_ocr } => {
                return self
                    .execution
                    .lock()
                    .await
                    .cache
                    .observe(driver.as_ref(), *include_screenshot, *include_ocr)
                    .await
                    .map(Some)
            }
            ComputerUseAction::ClickVerified { .. }
            | ComputerUseAction::InvokeElement { .. }
            | ComputerUseAction::SetElementValue { .. } => {
                return Err(NodeError::Invalid("use computer-use/act with a lease".into()))
            }
            _ => {}
        }
        if matches!(
            action,
            ComputerUseAction::Screenshot
                | ComputerUseAction::FindText { .. }
                | ComputerUseAction::ListWindows
        ) {
            return execute_authorized(driver.as_ref(), action, Arc::new(|| true)).await.map(Some);
        }
        let control = self.control.clone();
        let generation = control.lock().unwrap().generation;
        let check: InputCheck = Arc::new(move || {
            let c = control.lock().unwrap();
            !c.revoked && !c.local_aborted() && c.generation == generation && c.owner().is_none()
        });
        if !check() {
            return Ok(None);
        }
        let guard = self.execution.clone().lock_owned().await;
        // Dropping a requester must not unlock the desktop mid-input.
        tokio::spawn(async move {
            let _guard = guard;
            if !check() {
                return Ok(None);
            }
            let target = _guard.cache.prepare(driver.as_ref(), &action, None).await?;
            if let Some(summary) = target
                .needs_approval(&action)
                .or_else(|| needs_approval(&action, None).filter(|_| !target.labeled))
            {
                return Err(NodeError::PermissionDenied(format!(
                    "approval required via computer-use/act: {summary}"
                )));
            }
            let result = target.dispatch(driver.as_ref(), action, check.clone()).await;
            if check() {
                result.map(Some)
            } else {
                Ok(None)
            }
        })
        .await
        .map_err(driver_error)?
    }

    /// Shared by the local gate and the hub when forwarding to a legacy node.
    /// A retry must echo the node's single-use challenge for this exact input.
    pub fn check_approval(&self, req: &ComputerActRequest) -> Option<ComputerActResponse> {
        self.check_approval_for(None, req)
    }

    pub fn check_approval_for(
        &self,
        destination: Option<&str>,
        req: &ComputerActRequest,
    ) -> Option<ComputerActResponse> {
        self.check_target(destination, req, &Target::default())
    }

    /// What the user was asked about, so that the answer may take longer than the
    /// observation lives. The retry still verifies it against the screen.
    fn approved_target(&self, req: &ComputerActRequest) -> Option<Target> {
        let id = req.approval_id.as_ref()?;
        let digest = digest(None, req);
        let pending = self.approvals.lock().unwrap();
        let challenge = pending.iter().find(|c| &c.id == id && c.is_for(req, &digest))?;
        (!challenge.expired()).then(|| challenge.target.clone())
    }

    #[cfg(test)]
    pub(super) async fn expire_observation(&self) {
        self.execution.lock().await.cache.expire();
    }

    fn check_target(
        &self,
        destination: Option<&str>,
        req: &ComputerActRequest,
        target: &Target,
    ) -> Option<ComputerActResponse> {
        let digest = digest(destination, req);
        let mut pending = self.approvals.lock().unwrap();
        while pending.front().is_some_and(Challenge::expired) {
            pending.pop_front();
        }
        let matches = |c: &Challenge| c.is_for(req, &digest) && c.target.same_as(target);
        if let Some(i) =
            pending.iter().position(|c| req.approval_id.as_ref() == Some(&c.id) && matches(c))
        {
            pending.remove(i);
            return None;
        }
        if req.approval_id.is_some() {
            return Some(response(req.seq, ComputerActStatus::RejectedStale));
        }
        let said = req.target_label.as_deref();
        let summary = target
            .needs_approval(&req.action)
            .or_else(|| {
                if target.labeled && said.is_none_or(|s| s.trim().is_empty()) {
                    None
                } else {
                    needs_approval(&req.action, said)
                }
            })
            .or_else(|| {
                let invoke = matches!(req.action, ComputerUseAction::InvokeElement { .. });
                (invoke && target.is_unlabeled()).then(|| match said.map(str::trim) {
                    Some(said) if !said.is_empty() => {
                        format!("표시된 문구가 없는 요소(‘{said}’로 추정)를 실행할까요?")
                    }
                    _ => "표시된 문구가 없는 요소를 실행할까요?".into(),
                })
            })?;
        let summary =
            if let Some(label) = said.filter(|s| !s.trim().is_empty() && !summary.contains(*s)) {
                format!("{summary} (요청 대상: {label})")
            } else {
                summary
            };
        let summary =
            if target.app.is_empty() { summary } else { format!("[{}] {summary}", target.app) };
        // A transport replay of the same unapproved request gets the original challenge.
        let id = if let Some(c) = pending.iter().find(|c| c.seq == req.seq && matches(c)) {
            c.id.clone()
        } else {
            if pending.len() == APPROVAL_LIMIT {
                pending.pop_front();
            }
            let id = uuid::Uuid::new_v4().to_string();
            pending.push_back(Challenge {
                id: id.clone(),
                created: Instant::now(),
                task_id: req.task_id.clone(),
                epoch: req.epoch,
                seq: req.seq,
                digest,
                target: target.clone(),
            });
            id
        };
        Some(ComputerActResponse {
            approval_id: Some(id),
            approval_summary: Some(summary),
            ..response(req.seq, ComputerActStatus::NeedsApproval)
        })
    }
}

struct Challenge {
    id: String,
    created: Instant,
    task_id: String,
    epoch: u64,
    seq: u32,
    /// Of the request alone. `target` is compared on its own.
    digest: [u8; 32],
    target: Target,
}

impl Challenge {
    fn expired(&self) -> bool {
        self.created.elapsed() >= APPROVAL_TTL
    }

    fn is_for(&self, req: &ComputerActRequest, digest: &[u8; 32]) -> bool {
        self.seq == req.seq
            && self.task_id == req.task_id
            && self.epoch == req.epoch
            && &self.digest == digest
    }
}

fn digest(destination: Option<&str>, req: &ComputerActRequest) -> [u8; 32] {
    let request = serde_json::to_vec(&(destination, &req.action, &req.target_label));
    Sha256::digest(request.expect("computer actions serialize to JSON")).into()
}

// Compose modern Hangul's algorithmic NFC pairs (L + V, then LV + T).
fn compose_hangul(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    for ch in label.chars() {
        let next = ch as u32;
        if let Some(prev) = out.chars().next_back().map(u32::from) {
            let syllable = match (prev, next) {
                (0x1100..=0x1112, 0x1161..=0x1175) => {
                    Some(0xac00 + ((prev - 0x1100) * 21 + next - 0x1161) * 28)
                }
                (0xac00..=0xd7a3, 0x11a8..=0x11c2) if (prev - 0xac00) % 28 == 0 => {
                    Some(prev + next - 0x11a7)
                }
                _ => None,
            };
            if let Some(code) = syllable {
                out.pop();
                out.push(char::from_u32(code).unwrap());
                continue;
            }
        }
        out.push(ch);
    }
    out
}

/// The label is supplied separately so typing or searching for a word alone is safe.
pub fn needs_approval(action: &ComputerUseAction, target_label: Option<&str>) -> Option<String> {
    use ComputerUseAction::*;
    let expected = match action {
        ClickVerified { expected_label, .. } => expected_label.as_deref(),
        _ => None,
    };
    let label = target_label.or(expected).unwrap_or_default().trim();
    if let Some(expected) = expected {
        if let Some(reason) = needs_approval(&Click { x: 0, y: 0 }, Some(expected)) {
            return Some(reason);
        }
    }
    match action {
        Observe { .. } | Open { .. } | Screenshot | FindText { .. } | ListWindows => return None,
        ClickVerified { .. } | Click { .. } | DoubleClick { .. } | RightClick { .. }
            if label.is_empty() =>
        {
            return Some("대상 문구가 없는 위치를 클릭할까요?".into())
        }
        Hotkey { keys } => {
            let has = |names: &[&str]| {
                keys.iter()
                    .any(|key| names.iter().any(|name| key.trim().eq_ignore_ascii_case(name)))
            };
            let delete = has(&["del", "delete"]);
            if (has(&["cmd", "command", "meta"]) && (has(&["q", "backspace"]) || delete))
                || (has(&["shift"]) && delete)
                || (has(&["alt", "option"]) && has(&["f4"]))
                || (has(&["ctrl", "control"]) && has(&["alt", "option"]) && delete)
            {
                return Some(format!("{} 단축키를 누를까요?", keys.join("+")));
            }
        }
        _ => {}
    }
    const KOREAN: &[&str] = &[
        "삭제",
        "초기화",
        "결제",
        "구매",
        "송금",
        "이체",
        "전송",
        "보내기",
        "제거",
        "휴지통 비우기",
        "휴지통비우기",
        "탈퇴",
        "주문",
        "재시동",
        "로그아웃",
        "게시",
    ];
    const ENGLISH: &[&str] = &[
        "delete",
        "erase",
        "format",
        "purchase",
        "pay",
        "transfer",
        "send",
        "shutdown",
        "quit",
        "shut down",
        "remove",
        "empty trash",
        "restart",
        "reset",
        "uninstall",
        "buy",
        "place order",
        "submit",
        "post",
    ];
    let normalized =
        compose_hangul(label).split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let risky = KOREAN.iter().any(|k| normalized.contains(k))
        || normalized
            .match_indices("종료")
            .any(|(i, k)| !normalized[i + k.len()..].starts_with('일'))
        || ENGLISH.iter().any(|k| {
            normalized.match_indices(k).any(|(i, found)| {
                !normalized[..i].chars().next_back().is_some_and(word)
                    && !normalized[i + found.len()..].chars().next().is_some_and(word)
            })
        });
    risky.then(|| format!("‘{label}’ 동작을 실행할까요?"))
}

#[derive(Default)]
struct History {
    cache: Cache,
    replay: VecDeque<Replay>,
}
struct Replay {
    key: (String, u64, u32),
    fingerprint: [u8; 32],
    result: Result<ComputerActResponse>,
}

fn response(seq: u32, status: ComputerActStatus) -> ComputerActResponse {
    ComputerActResponse {
        seq,
        status,
        result: None,
        approval_summary: None,
        approval_id: None,
        error: None,
    }
}

// NodeError also wraps non-cloneable I/O errors. Preserve the driver's
// classification on retries without dispatching the same input twice.
fn replay_error(error: &NodeError) -> NodeError {
    match error {
        NodeError::PermissionDenied(m) => NodeError::PermissionDenied(m.clone()),
        NodeError::Unsupported(m) => NodeError::Unsupported(m.clone()),
        NodeError::Invalid(m) => NodeError::Invalid(m.clone()),
        NodeError::Conflict(m) => NodeError::Conflict(m.clone()),
        NodeError::ComputerUse(m) => NodeError::ComputerUse(m.clone()),
        NodeError::Io(e) => NodeError::Io(std::io::Error::new(e.kind(), e.to_string())),
        other => NodeError::Conflict(other.to_string()),
    }
}

fn driver_error(e: tokio::task::JoinError) -> NodeError {
    NodeError::ComputerUse(format!("desktop driver failed: {e}"))
}

/// Serialize desktop operations, including the replay check and publishing the result.
pub async fn execute_gated(
    gate: &ExecutionGate,
    driver: Arc<dyn ComputerUseDriver>,
    node: &Node,
    req: ComputerActRequest,
) -> Result<ComputerActResponse> {
    run_gated(gate, Backend::Local(driver), node, req).await
}

type Forward =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<ComputerUseResult>> + Send>>;
enum Backend {
    Local(Arc<dyn ComputerUseDriver>),
    Legacy(Forward),
}

/// The forwarding future is first polled after the sequence is reserved.
pub async fn execute_legacy(
    gate: &ExecutionGate,
    node: &Node,
    req: ComputerActRequest,
    forward: Forward,
) -> Result<ComputerActResponse> {
    run_gated(gate, Backend::Legacy(forward), node, req).await
}

fn is_self(name: &str) -> bool {
    let base = match name.rsplit_once('.') {
        Some((base, suffix))
            if suffix.eq_ignore_ascii_case("exe") || suffix.eq_ignore_ascii_case("app") =>
        {
            base
        }
        _ => name,
    };
    base.eq_ignore_ascii_case("kame-shell") || base.eq_ignore_ascii_case("kame-desktop")
}

async fn run_gated(
    gate: &ExecutionGate,
    backend: Backend,
    node: &Node,
    req: ComputerActRequest,
) -> Result<ComputerActResponse> {
    authorize(node)?;
    use ComputerActStatus::*;
    let mut history = gate.execution.clone().lock_owned().await;
    let key = (req.task_id.clone(), req.epoch, req.seq);
    let fingerprint = digest(None, &req);
    if let Some(entry) = history.replay.iter().find(|r| r.key == key) {
        if fingerprint != entry.fingerprint {
            return Err(NodeError::Conflict("sequence reused for different input".into()));
        }
        return match &entry.result {
            Ok(reply) => Ok(reply.clone()),
            Err(error) => Err(replay_error(error)),
        };
    }

    let control = gate.control.clone();
    let generation = {
        let mut c = control.lock().unwrap();
        if c.is_fenced(&req.task_id, req.epoch) {
            return Ok(response(req.seq, RejectedStale));
        }
        if c.owner() != Some(&req.task_id) {
            return Ok(response(req.seq, LeaseConflict));
        }
        let position = (req.epoch, req.seq);
        if c.task(&req.task_id).high_water.is_some_and(|last| position <= last) {
            return Ok(response(req.seq, RejectedStale));
        }
        c.generation
    };
    if gate.approvals.lock().unwrap().iter().any(|c| {
        !c.expired()
            && c.task_id == req.task_id
            && c.epoch == req.epoch
            && c.seq == req.seq
            && c.digest != fingerprint
    }) {
        return Err(NodeError::Conflict("sequence reused for different input".into()));
    }
    let approved = gate.approved_target(&req);
    if req.approval_id.is_some() && approved.is_none() {
        return Ok(response(req.seq, RejectedStale));
    }
    let input_control = control.clone();
    let (task_id, epoch) = (req.task_id.clone(), req.epoch);
    let check: InputCheck = Arc::new(move || {
        let c = input_control.lock().unwrap();
        c.generation == generation && c.owner() == Some(&task_id) && !c.is_fenced(&task_id, epoch)
    });
    let target = if let Backend::Local(d) = &backend {
        if let Some(t) = &approved {
            if !t.app.is_empty() && !is_self(&t.app) && is_self(&d.frontmost().await) {
                if !check() {
                    return Ok(response(req.seq, Canceled));
                }
                let _ = d.activate(&t.app, check.clone()).await;
                if !check() {
                    return Ok(response(req.seq, Canceled));
                }
                for _ in 0..3 {
                    if d.frontmost().await.eq_ignore_ascii_case(&t.app) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
        let target = history.cache.prepare(d.as_ref(), &req.action, approved.as_ref()).await?;
        if let Some(original) = &approved {
            let keyboard = matches!(
                req.action,
                ComputerUseAction::Hotkey { .. } | ComputerUseAction::TypeText { .. }
            );
            if !original.same_as(&target)
                || (keyboard && target.app.trim().is_empty())
                || (!target.app.is_empty()
                    && !d.frontmost().await.eq_ignore_ascii_case(&target.app))
            {
                return Ok(response(req.seq, RejectedStale));
            }
        }
        target
    } else {
        Target::legacy(&req.action)
    };
    {
        let mut c = control.lock().unwrap();
        if c.generation != generation
            || c.owner() != Some(&req.task_id)
            || c.is_fenced(&req.task_id, req.epoch)
        {
            return Ok(response(req.seq, Canceled));
        }
        if let Some(challenge) = gate.check_target(None, &req, &target) {
            return Ok(challenge);
        }
        c.task(&req.task_id).high_water = Some((req.epoch, req.seq));
    }

    // Reserve before dispatch. A panic leaves a canceled replay.
    if history.replay.len() == REPLAY_LIMIT {
        history.replay.pop_front();
    }
    history.replay.push_back(Replay { key, fingerprint, result: Ok(response(req.seq, Canceled)) });
    tokio::spawn(async move {
        if check() {
            let result = match backend {
                Backend::Legacy(remote) => remote.await,
                Backend::Local(driver) => match req.action {
                    ComputerUseAction::Observe { include_screenshot, include_ocr } => {
                        history
                            .cache
                            .observe(driver.as_ref(), include_screenshot, include_ocr)
                            .await
                    }
                    action => target.dispatch(driver.as_ref(), action, check.clone()).await,
                },
            };
            let cached = &mut history.replay.back_mut().unwrap().result;
            let current = check();
            match result {
                Err(NodeError::Conflict(_)) if !current => {}
                Err(error) => {
                    *cached = Err(replay_error(&error));
                    return Err(error);
                }
                Ok(output) if current => {
                    let mut reply = response(req.seq, Done);
                    reply.result = Some(output);
                    *cached = Ok(reply.clone());
                    return Ok(reply);
                }
                Ok(_) => {}
            }
        }
        Ok(response(req.seq, Canceled))
    })
    .await
    .map_err(driver_error)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{computer_use::tests::node, NodeError};
    use kame_protocol::{ComputerActStatus::*, ComputerUseResult, FenceReason};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Clicks(AtomicUsize);

    #[async_trait::async_trait]
    impl ComputerUseDriver for Clicks {
        async fn hit_test(
            &self,
            _: i32,
            _: i32,
        ) -> Result<(String, Vec<kame_protocol::UiElement>)> {
            Ok(benign())
        }
        async fn list_windows(&self) -> Result<Vec<kame_protocol::WindowInfo>> {
            Ok(vec![])
        }

        async fn click(&self, _: i32, _: i32) -> Result<()> {
            self.0.fetch_add(1, Ordering::SeqCst);
            tokio::task::yield_now().await;
            Ok(())
        }
    }

    #[derive(Default)]
    struct Paused {
        started: tokio::sync::Notify,
        resume: tokio::sync::Notify,
    }

    #[async_trait::async_trait]
    impl ComputerUseDriver for Paused {
        async fn hit_test(
            &self,
            _: i32,
            _: i32,
        ) -> Result<(String, Vec<kame_protocol::UiElement>)> {
            Ok(benign())
        }
        async fn click(&self, _: i32, _: i32) -> Result<()> {
            self.started.notify_one();
            self.resume.notified().await;
            Ok(())
        }

        async fn type_text_checked(&self, _: &str, check: InputCheck) -> Result<()> {
            assert!(check());
            self.started.notify_one();
            self.resume.notified().await;
            assert!(!check(), "the old input must not inherit a new lease");
            Err(NodeError::Conflict("typing canceled".into()))
        }
    }

    fn benign() -> (String, Vec<kame_protocol::UiElement>) {
        (
            "Editor".into(),
            vec![kame_protocol::UiElement {
                id: String::new(),
                role: "button".into(),
                label: "Next".into(),
                source: "ax".into(),
                x: 0,
                y: 0,
                width: 100,
                height: 100,
                enabled: true,
                focused: false,
                value: None,
            }],
        )
    }
    fn click(seq: u32) -> ComputerActRequest {
        ComputerActRequest {
            task_id: "a".into(),
            epoch: 1,
            seq,
            action: ComputerUseAction::Click { x: 10, y: 20 },
            target_label: Some("Next".into()),
            approval_id: None,
        }
    }

    #[tokio::test]
    async fn approved_keyboard_input_only_returns_to_the_recorded_app() {
        struct Apps(Mutex<String>, AtomicUsize);
        #[async_trait::async_trait]
        impl ComputerUseDriver for Apps {
            async fn frontmost(&self) -> String {
                self.0.lock().unwrap().clone()
            }
            async fn activate(&self, app: &str, check: InputCheck) -> Result<()> {
                super::super::ensure_input(&check)?;
                *self.0.lock().unwrap() = app.into();
                Ok(())
            }
            async fn hotkey(&self, _: &[String]) -> Result<()> {
                self.1.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
            async fn type_text(&self, _: &str) -> Result<()> {
                self.1.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }
        for (host, action) in [
            (
                "KAME-Desktop.EXE",
                ComputerUseAction::Hotkey { keys: vec!["cmd".into(), "q".into()] },
            ),
            ("kame-shell.app", ComputerUseAction::TypeText { text: "hello".into() }),
            ("kame-desktop", ComputerUseAction::TypeText { text: "hello".into() }),
        ] {
            let gate = ExecutionGate::default();
            let driver = Arc::new(Apps(Mutex::new("Editor".into()), AtomicUsize::new(0)));
            let desktop = node(true, true);
            gate.acquire_or_renew("a", 30000);
            let run = |req| execute_gated(&gate, driver.clone(), &desktop, req);
            let mut req =
                ComputerActRequest { action, target_label: Some("Delete".into()), ..click(1) };
            let ask = run(req.clone()).await.unwrap();
            assert!(ask.approval_summary.unwrap().contains("[Editor]"));
            req.approval_id = ask.approval_id;
            *driver.0.lock().unwrap() = "Mail".into();
            assert_eq!(run(req.clone()).await.unwrap().status, RejectedStale);
            assert_eq!(driver.1.load(Ordering::SeqCst), 0);
            *driver.0.lock().unwrap() = host.into();
            assert_eq!(run(req).await.unwrap().status, Done);
            assert_eq!(driver.1.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn revoke_during_hit_test_cancels_even_after_reenable() {
        #[derive(Default)]
        struct Preparing(Paused);
        #[async_trait::async_trait]
        impl ComputerUseDriver for Preparing {
            async fn hit_test(
                &self,
                _: i32,
                _: i32,
            ) -> Result<(String, Vec<kame_protocol::UiElement>)> {
                self.0.started.notify_one();
                self.0.resume.notified().await;
                Ok(benign())
            }
            async fn click(&self, _: i32, _: i32) -> Result<()> {
                panic!("revoked click")
            }
        }
        let driver = Arc::new(Preparing::default());
        let desktop = node(true, true);
        let gate = ExecutionGate::default();
        gate.acquire_or_renew("a", 30000);
        let (reply, ()) =
            tokio::join!(execute_gated(&gate, driver.clone(), &desktop, click(1)), async {
                driver.0.started.notified().await;
                gate.set_consent(false);
                assert!(!gate.acquire_or_renew("b", 30000).granted);
                gate.set_consent(true);
                driver.0.resume.notify_one();
            });
        assert_eq!(reply.unwrap().status, Canceled);
        assert!(!gate.acquire_or_renew("a", 30000).granted);
    }

    #[tokio::test]
    async fn v1_requires_approval_for_unverified_click_and_destructive_chords() {
        struct Unknown;
        #[async_trait::async_trait]
        impl ComputerUseDriver for Unknown {}
        for action in [
            click(1).action,
            ComputerUseAction::Hotkey { keys: vec!["cmd".into(), "q".into()] },
            ComputerUseAction::Hotkey { keys: vec!["cmd".into(), "delete".into()] },
        ] {
            assert!(matches!(
                ExecutionGate::default()
                    .execute_v1(Arc::new(Unknown), &node(true, true), action)
                    .await,
                Err(NodeError::PermissionDenied(_))
            ));
        }
    }

    #[test]
    fn terminal_task_cannot_renew_after_task_churn() {
        let gate = ExecutionGate::default();
        gate.acquire_or_renew("a", 10000);
        gate.fence(ComputerFenceRequest {
            task_id: Some("a".into()),
            reason: FenceReason::Abort,
            min_epoch: Some(2),
        });
        for i in 0..=TASK_LIMIT {
            gate.fence(ComputerFenceRequest {
                task_id: Some(i.to_string()),
                reason: FenceReason::Steer,
                min_epoch: Some(2),
            });
        }
        assert!(!gate.acquire_or_renew("a", 10000).granted);
        assert!(gate.acquire_or_renew("b", 10000).granted);
    }

    #[tokio::test]
    async fn concurrent_retries_share_one_input_and_replay_still_needs_consent() {
        let gate = ExecutionGate::default();
        let driver = Arc::new(Clicks::default());
        let desktop = node(true, true);
        let run = || execute_gated(&gate, driver.clone(), &desktop, click(1));
        assert_eq!(run().await.unwrap().status, LeaseConflict);
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        let (first, second) = tokio::join!(run(), run());
        let first = first.unwrap();
        assert_eq!(first.status, Done);
        assert_eq!(first.result, Some(ComputerUseResult::Done));
        assert_eq!(second.unwrap(), first);
        let changed = ComputerActRequest { target_label: None, ..click(1) };
        assert!(matches!(
            execute_gated(&gate, driver.clone(), &desktop, changed).await,
            Err(NodeError::Conflict(_))
        ));
        gate.release("a");
        assert!(gate.acquire_or_renew("b", 30_000).granted);
        assert_eq!(run().await.unwrap(), first);
        assert!(matches!(
            execute_gated(&gate, driver.clone(), &node(true, false), click(1)).await,
            Err(NodeError::ComputerUseDisabled(_))
        ));
        assert_eq!(driver.0.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn dropping_the_caller_keeps_the_lock_and_publishes_the_result() {
        let gate = ExecutionGate::default();
        let driver = Arc::new(Paused::default());
        let desktop = node(true, true);
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        tokio::select! {
            _ = execute_gated(&gate, driver.clone(), &desktop, click(1)) => panic!(),
            _ = driver.started.notified() => {}
        }
        assert!(gate.execution.try_lock().is_err());
        driver.resume.notify_one();
        let retry = Arc::new(Clicks::default());
        let reply = execute_gated(&gate, retry.clone(), &desktop, click(1)).await.unwrap();
        assert_eq!(reply.status, Done);
        assert_eq!(retry.0.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn v1_serializes_with_gated_input_even_after_caller_cancellation() {
        let gate = ExecutionGate::default();
        let driver = Arc::new(Paused::default());
        let desktop = node(true, true);
        tokio::select! {
            _ = gate.execute_v1(driver.clone(), &desktop, click(1).action) => panic!(),
            _ = driver.started.notified() => {}
        }
        assert!(gate.execution.try_lock().is_err());
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        let next = Arc::new(Clicks::default());
        assert_eq!(gate.execute_v1(next.clone(), &desktop, click(1).action).await.unwrap(), None);
        let gated = execute_gated(&gate, next.clone(), &desktop, click(1));
        tokio::pin!(gated);
        tokio::select! {
            biased;
            _ = &mut gated => panic!(),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(next.0.load(Ordering::SeqCst), 0);
        driver.resume.notify_one();
        assert_eq!(gated.await.unwrap().status, Done);
        assert_eq!(next.0.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn v1_checks_consent_lease_and_local_stop() {
        let gate = ExecutionGate::default();
        let driver = Arc::new(Clicks::default());
        let desktop = node(true, true);
        let run = || gate.execute_v1(driver.clone(), &desktop, click(1).action);
        assert!(matches!(
            gate.execute_v1(driver.clone(), &node(true, false), click(1).action).await,
            Err(NodeError::ComputerUseDisabled(_))
        ));
        assert_eq!(run().await.unwrap(), Some(ComputerUseResult::Done));
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        assert_eq!(run().await.unwrap(), None);
        let _busy = gate.execution.try_lock().unwrap();
        assert_eq!(
            gate.execute_v1(driver.clone(), &desktop, ComputerUseAction::ListWindows)
                .await
                .unwrap(),
            Some(ComputerUseResult::Windows { windows: vec![] })
        );
        gate.release("a");
        gate.fence(ComputerFenceRequest {
            task_id: None,
            min_epoch: None,
            reason: FenceReason::LocalEsc,
        });
        assert_eq!(run().await.unwrap(), None);
        assert_eq!(driver.0.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn approval_can_retry_the_same_sequence_but_cannot_authorize_another() {
        let gate = ExecutionGate::default();
        let driver = Arc::new(Clicks::default());
        let desktop = node(true, true);
        let run = async |seq, id: Option<&str>| {
            let req = ComputerActRequest {
                target_label: Some("삭제".into()),
                approval_id: id.map(str::to_owned),
                ..click(seq)
            };
            execute_gated(&gate, driver.clone(), &desktop, req).await.unwrap()
        };
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        let challenge = run(1, None).await;
        assert_eq!(challenge.status, NeedsApproval);
        assert!(challenge.approval_summary.as_ref().unwrap().contains("삭제"));
        let id = challenge.approval_id.as_deref().unwrap();
        assert!(!id.is_empty());
        for invalid in [" ", "ok"] {
            assert_eq!(run(1, Some(invalid)).await.status, RejectedStale);
        }
        assert_eq!(run(1, Some(id)).await.status, Done);
        assert_eq!(run(1, Some(id)).await.status, Done);
        assert_eq!(run(2, Some(id)).await.status, RejectedStale);
        assert_eq!(driver.0.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_fence_during_input_cancels_the_result_and_replay() {
        let gate = ExecutionGate::default();
        let driver = Arc::new(Paused::default());
        let desktop = node(true, true);
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        let run = |req| execute_gated(&gate, driver.clone(), &desktop, req);
        let (reply, ()) = tokio::join!(run(click(1)), async {
            driver.started.notified().await;
            gate.fence(ComputerFenceRequest {
                task_id: Some("a".into()),
                min_epoch: Some(2),
                reason: FenceReason::Steer,
            });
            driver.resume.notify_one();
        });
        let reply = reply.unwrap();
        assert_eq!(reply.status, Canceled);
        assert_eq!(reply.result, None);
        assert_eq!(run(click(1)).await.unwrap(), reply);
        assert_eq!(run(click(2)).await.unwrap().status, RejectedStale);
        let fresh = ComputerActRequest { epoch: 2, ..click(1) };
        driver.resume.notify_one();
        assert_eq!(run(fresh).await.unwrap().status, Done);
    }

    #[tokio::test]
    async fn release_and_reacquire_during_paste_cancels_the_old_input() {
        let gate = ExecutionGate::default();
        let driver = Arc::new(Paused::default());
        let desktop = node(true, true);
        let req = ComputerActRequest {
            action: ComputerUseAction::TypeText { text: "text".into() },
            ..click(1)
        };
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        let run = || execute_gated(&gate, driver.clone(), &desktop, req.clone());
        let (result, ()) = tokio::join!(run(), async {
            driver.started.notified().await;
            assert!(gate.release("a"));
            assert!(gate.acquire_or_renew("a", 30_000).granted);
            driver.resume.notify_one();
        });
        assert_eq!(result.unwrap().status, Canceled);
        assert_eq!(run().await.unwrap().status, Canceled);
    }

    #[tokio::test]
    async fn driver_error_reserves_the_sequence_and_rejects_older_epochs() {
        let gate = ExecutionGate::default();
        let desktop = node(true, true);
        let driver = Arc::new(Clicks::default());
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        let run = |req| execute_gated(&gate, driver.clone(), &desktop, req);
        let failed = ComputerActRequest {
            action: ComputerUseAction::DoubleClick { x: 1, y: 2 },
            epoch: 2,
            ..click(0)
        };
        assert!(matches!(run(failed.clone()).await, Err(NodeError::Unsupported(_))));
        assert!(
            matches!(run(failed).await, Err(NodeError::Unsupported(m)) if m.contains("double_click"))
        );
        assert_eq!(run(click(u32::MAX)).await.unwrap().status, RejectedStale);
        assert_eq!(driver.0.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn replay_is_fifo_and_scoped_to_the_task() {
        let gate = ExecutionGate::default();
        let driver = Arc::new(Clicks::default());
        let desktop = node(true, true);
        let run = |req| execute_gated(&gate, driver.clone(), &desktop, req);
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        for i in 0..REPLAY_LIMIT {
            run(click(i as u32)).await.unwrap();
        }
        run(click(0)).await.unwrap();
        run(click(REPLAY_LIMIT as u32)).await.unwrap();
        run(click(1)).await.unwrap();
        assert_eq!(run(click(0)).await.unwrap().status, RejectedStale);
        assert_eq!(run(click(999)).await.unwrap().status, Done);
        assert_eq!(run(click(998)).await.unwrap().status, RejectedStale);
        assert_eq!(driver.0.load(Ordering::SeqCst), REPLAY_LIMIT + 2);
        gate.release("a");
        assert!(gate.acquire_or_renew("b", 30_000).granted);
        run(ComputerActRequest { task_id: "b".into(), ..click(0) }).await.unwrap();
        assert_eq!(driver.0.load(Ordering::SeqCst), REPLAY_LIMIT + 3);
    }

    #[test]
    fn only_the_owner_can_renew_or_release_until_expiry() {
        let gate = ExecutionGate::default();
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        assert!(!gate.acquire_or_renew("a", 0).granted);
        let renewal = gate.acquire_or_renew("a", u64::MAX);
        assert!(renewal.granted);
        assert!((29_000..=30_000).contains(&renewal.expires_in_ms));
        let ask = |release| {
            gate.handle_lease(ComputerLeaseRequest { task_id: "b".into(), ttl_ms: 30_000, release })
        };
        for reply in [ask(false), ask(true)] {
            assert!(!reply.granted);
            assert_eq!(reply.owner_task_id.as_deref(), Some("a"));
            assert!(reply.expires_in_ms <= 30_000);
        }
        gate.control.lock().unwrap().lease.as_mut().unwrap().started -= Duration::from_secs(61);
        assert!(ask(false).granted);
        assert!(!gate.release("a"));
        assert_eq!(
            ask(true),
            ComputerLeaseResponse { granted: true, owner_task_id: None, expires_in_ms: 0 }
        );
    }

    #[test]
    fn task_fences_only_move_forward_and_survive_the_global_stop() {
        let gate = ExecutionGate::default();
        for min_epoch in [4, 2] {
            gate.fence(ComputerFenceRequest {
                task_id: Some("a".into()),
                min_epoch: Some(min_epoch),
                reason: FenceReason::Steer,
            });
        }
        assert!(gate.is_fenced("a", 3));
        assert!(!gate.is_fenced("a", 4));
        assert!(!gate.is_fenced("b", 1));
        assert!(gate.acquire_or_renew("a", 30_000).granted);
        gate.fence(ComputerFenceRequest {
            task_id: None,
            min_epoch: None,
            reason: FenceReason::LocalEsc,
        });
        assert!(gate.local_aborted());
        assert!(gate.is_fenced("a", 4));
        assert!(gate.is_fenced("b", 1));
        *gate.control.lock().unwrap().emergency.as_mut().unwrap() -= Duration::from_secs(5);
        assert!(!gate.local_aborted());
        assert!(gate.is_fenced("a", u64::MAX));
        assert!(gate.control.lock().unwrap().lease.is_none());
        assert!(!gate.acquire_or_renew("a", 30_000).granted);
        assert!(gate.acquire_or_renew("b", 30_000).granted);
        assert!(!gate.is_fenced("b", 1));
        assert!(gate.is_fenced("a", 3));
    }

    #[test]
    fn risky_chords_and_labels_require_approval() {
        let hotkey = |keys: &str| ComputerUseAction::Hotkey {
            keys: keys.split('+').map(str::to_owned).collect(),
        };
        for keys in [
            "cmd+q",
            "ALT+F4",
            "Command+Shift+Q",
            "ctrl+alt+del",
            "Delete+Option+Control",
            "CMD+backspace",
            "Command+Delete",
            "Delete+Shift",
            "shift+del",
        ] {
            assert!(needs_approval(&hotkey(keys), None).is_some(), "{keys}");
        }
        assert!(needs_approval(&hotkey("cmd+c"), None).is_none());
        let click = ComputerUseAction::Click { x: 0, y: 0 };
        for label in [
            "영구 삭제하기",
            "공장 초기화",
            "결제",
            "구매",
            "송금",
            "이체",
            "전송",
            "보내기",
            "종료",
            "Delete account",
            "ERASE",
            "format",
            "purchase",
            "Pay now",
            "Transfer",
            "send",
            "shutdown",
            "Quit",
            "Shut Down",
            "Remove...",
            "Empty Trash",
            "Restart",
            "Reset",
            "Uninstall",
            "Buy now",
            "PLACE  ORDER",
            "Submit",
            "Post!",
            "제거",
            "휴지통 비우기",
            "탈퇴",
            "주문",
            "재시동",
            "로그아웃",
            "게시",
            "종료일 이후 종료",
            "휴지통 비우기",
            "제거",
        ] {
            assert!(needs_approval(&click, Some(label)).unwrap().contains(label));
        }
        assert!(needs_approval(&click, Some("닫기")).is_none());
        assert!(
            needs_approval(&ComputerUseAction::TypeText { text: "delete".into() }, None).is_none()
        );
    }

    #[test]
    fn avoid_partial_words_dates_and_open_targets() {
        for label in [
            "information",
            "settings resettable",
            "poster",
            "sender",
            "payload",
            "buyer",
            "repost",
            "acquittal",
            "quit2",
            "delete_key",
            "종료일",
            "종료일 변경",
            "종료일",
        ] {
            assert!(needs_approval(&click(1).action, Some(label)).is_none(), "{label}");
        }
        assert!(needs_approval(
            &ComputerUseAction::Open { target: "https://example.org/delete".into() },
            Some("Delete")
        )
        .is_none());
    }

    #[test]
    fn all_unlabeled_clicks_require_confirmation() {
        for action in [
            click(1).action,
            ComputerUseAction::DoubleClick { x: 1, y: 2 },
            ComputerUseAction::RightClick { x: 1, y: 2 },
        ] {
            for label in [None, Some(""), Some("  \t")] {
                assert!(needs_approval(&action, label).is_some());
            }
        }
    }

    #[test]
    fn hub_challenges_are_bound_and_single_use_without_a_lease() {
        let gate = ExecutionGate::default();
        let mut req = ComputerActRequest { target_label: Some("Delete".into()), ..click(1) };
        req.approval_id = gate.check_approval(&req).unwrap().approval_id;
        for destination in ["first", "second"] {
            assert_ne!(
                gate.check_approval_for(Some(destination), &req).unwrap().approval_id,
                req.approval_id
            );
        }
        for changed in [
            ComputerActRequest { task_id: "b".into(), ..req.clone() },
            ComputerActRequest { epoch: 2, ..req.clone() },
            ComputerActRequest { action: ComputerUseAction::Click { x: 11, y: 20 }, ..req.clone() },
            ComputerActRequest { target_label: Some("Remove".into()), ..req.clone() },
        ] {
            assert_ne!(gate.check_approval(&changed).unwrap().approval_id, req.approval_id);
        }
        assert!(gate.check_approval(&ComputerActRequest { seq: 2, ..req.clone() }).is_some());
        assert!(gate.check_approval(&req).is_none());
        assert_ne!(gate.check_approval(&req).unwrap().approval_id, req.approval_id);
        assert!(gate.check_approval(&click(1)).is_none());
    }

    #[test]
    fn pending_challenges_expire_and_are_bounded() {
        let gate = ExecutionGate::default();
        let mut req = ComputerActRequest { target_label: None, ..click(0) };
        req.approval_id = gate.check_approval(&req).unwrap().approval_id;
        gate.approvals.lock().unwrap()[0].created -= APPROVAL_TTL;
        let new = gate.check_approval(&req).unwrap();
        assert_ne!(new.approval_id, req.approval_id);
        req.approval_id = new.approval_id;
        for i in 1..=APPROVAL_LIMIT {
            let other = ComputerActRequest { target_label: None, ..click(i as u32) };
            assert_eq!(gate.check_approval(&other).unwrap().status, NeedsApproval);
        }
        assert_eq!(gate.approvals.lock().unwrap().len(), APPROVAL_LIMIT);
        assert_ne!(gate.check_approval(&req).unwrap().approval_id, req.approval_id);
    }

    #[test]
    fn bounded_fences_preserve_the_lease_owner() {
        let gate = ExecutionGate::default();
        gate.acquire_or_renew("a", 30_000);
        for task in std::iter::once("a".into()).chain((0..=TASK_LIMIT).map(|i| i.to_string())) {
            gate.fence(ComputerFenceRequest {
                task_id: Some(task),
                min_epoch: Some(5),
                reason: FenceReason::Steer,
            });
        }
        assert_eq!(gate.control.lock().unwrap().tasks.len(), TASK_LIMIT);
        assert!(gate.is_fenced("a", 4));
        assert!(gate.is_fenced(&TASK_LIMIT.to_string(), 4));
    }
}
