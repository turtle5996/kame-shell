//! Desktop-local snapshots. Never reassign an old ID to a different control.
use super::*;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use ComputerUseAction::*;

const TTL: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Cache {
    next: u64,
    captured: Option<Instant>,
    app: String,
    elements: HashMap<String, UiElement>,
}

// Cover the whole frame: a small change may touch only a few encoded bytes.
fn screen_hash(shot: &kame_protocol::Screenshot) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(shot.width.to_le_bytes());
    hash.update(shot.height.to_le_bytes());
    hash.update(shot.data_base64.as_bytes());
    format!("{:x}", hash.finalize())[..16].to_owned()
}

impl Cache {
    fn install(&mut self, observation: &mut ScreenObservation) {
        self.captured = Some(Instant::now());
        self.app.clone_from(&observation.app);
        self.elements.clear();
        observation.elements.retain(|e| e.width > 0 && e.height > 0);
        observation.elements.truncate(500);
        for e in &mut observation.elements {
            self.next += 1;
            e.id = format!("e{}", self.next);
            self.elements.insert(e.id.clone(), e.clone());
        }
    }

    pub async fn observe(
        &mut self,
        driver: &dyn ComputerUseDriver,
        include_screenshot: bool,
        include_ocr: bool,
    ) -> Result<ComputerUseResult> {
        let mut obs = driver.observe(include_screenshot, include_ocr).await?;
        if let Some(shot) = &obs.screenshot {
            obs.screen_hash = screen_hash(shot);
        }
        if !include_screenshot {
            obs.screenshot = None;
        }
        self.install(&mut obs);
        Ok(ComputerUseResult::Observation(obs))
    }

    fn fresh(&self) -> bool {
        self.captured.is_some_and(|t| t.elapsed() < TTL)
    }

    fn resolve(&self, id: &str) -> Result<&UiElement> {
        let e = self.elements.get(id).filter(|_| self.fresh()).ok_or_else(|| {
            NodeError::Invalid(format!("unknown or expired element {id}; observe again"))
        })?;
        if !e.enabled {
            return Err(NodeError::Invalid("element disabled".into()));
        }
        Ok(e)
    }

    #[cfg(test)]
    pub fn expire(&mut self) {
        self.captured = Some(Instant::now() - TTL);
    }

    /// `approved` is the target the user has confirmed for this same action. It
    /// replaces the observation, which may be gone, but not the live checks.
    pub async fn prepare(
        &self,
        driver: &dyn ComputerUseDriver,
        action: &ComputerUseAction,
        approved: Option<&Target>,
    ) -> Result<Target> {
        let (x, y, cached) = match action {
            InvokeElement { element_id } | SetElementValue { element_id, .. } => {
                let e = match approved.and_then(|t| t.requested.as_ref()) {
                    Some(e) => e,
                    None => self.resolve(element_id)?,
                };
                if let SetElementValue { value, .. } = action {
                    if value.chars().count() > MAX_TEXT_CHARS {
                        return Err(NodeError::Invalid("element value too long".into()));
                    }
                    // Recognized text is not a field. Clicking it may leave the
                    // focus in another one, whose content would be replaced.
                    if e.source == "ocr" {
                        return Err(NodeError::Invalid(
                            "recognized text has no value to set; click the field and type".into(),
                        ));
                    }
                }
                (e.x.saturating_add(e.width / 2), e.y.saturating_add(e.height / 2), Some(e))
            }
            Click { x, y }
            | ClickVerified { x, y, .. }
            | DoubleClick { x, y }
            | RightClick { x, y } => (*x, *y, None),
            Hotkey { .. } | TypeText { .. } => {
                let mut target = Target::default();
                if let Hotkey { keys } = action {
                    let has = |name: &str| keys.iter().any(|k| k.trim().eq_ignore_ascii_case(name));
                    let delete = has("delete") || has("del") || has("backspace");
                    if has("enter") || has("return") || has("space") || delete {
                        if let Ok((app, elements)) = driver.keyboard_focus().await {
                            target.app = app;
                            for e in elements.iter().filter(|e| {
                                e.enabled
                                    && (e.focused || e.role.eq_ignore_ascii_case("default button"))
                            }) {
                                target.labels.push(describe(e));
                                target.labeled |= e.focused && !e.label.trim().is_empty();
                            }
                        }
                        if target.app.is_empty() {
                            target.app = driver.frontmost().await;
                        }
                        target.labels.sort();
                        let app = target.app.to_lowercase();
                        let submit = (has("enter") || has("return"))
                            && ["cmd", "command", "meta", "ctrl", "control"]
                                .iter()
                                .any(|key| has(key));
                        target.risky_key = submit
                            || !target.labeled
                            || app.is_empty()
                            || [
                                "terminal",
                                "iterm",
                                "wezterm",
                                "konsole",
                                "powershell",
                                "cmd",
                                "windowsterminal",
                                "alacritty",
                                "kitty",
                                "ghostty",
                                "slack",
                                "discord",
                                "messages",
                                "messenger",
                                "telegram",
                                "whatsapp",
                                "kakao",
                                "teams",
                                "signal",
                                "카카오톡",
                                "메시지",
                                "터미널",
                            ]
                            .iter()
                            .any(|s| app.contains(s))
                            || (delete
                                && ["finder", "explorer", "files", "nautilus", "dolphin", "파일"]
                                    .iter()
                                    .any(|s| app.contains(s)));
                        return Ok(target);
                    }
                }
                target.app = driver.frontmost().await;
                return Ok(target);
            }
            _ => return Ok(Target::default()),
        };
        let (mut app, hit) = driver.hit_test(x, y).await?;
        let mut target = Target {
            point: (x, y),
            requested: cached.cloned(),
            element: cached.cloned(),
            ..Default::default()
        };
        let contains = |e: &UiElement| {
            x >= e.x
                && y >= e.y
                && x < e.x.saturating_add(e.width)
                && y < e.y.saturating_add(e.height)
        };
        if let Some(approved) = approved {
            target.observed.clone_from(&approved.observed);
        } else if self.fresh() && (app.is_empty() || app == self.app) {
            target.observed =
                self.elements.values().filter(|e| contains(e)).map(describe).collect();
            target.observed.sort();
        }
        let mut expected = (None, None, None);
        if let ClickVerified { expected_label, expected_role, expected_app, .. } = action {
            expected =
                (expected_label.as_deref(), expected_role.as_deref(), expected_app.as_deref());
        }
        if let Some(e) = cached {
            let app = approved.map_or(&self.app, |t| &t.app);
            expected = (Some(&e.label), Some(&e.role), (!app.is_empty()).then_some(app.as_str()));
        }
        let (label, role, expected_app) = expected;
        let matches = |e: &UiElement| {
            contains(e)
                && label.is_none_or(|l| same(l, &e.label))
                && role.is_none_or(|r| same(r, &e.role))
        };
        target.labeled = hit.iter().any(|e| !e.label.trim().is_empty() && contains(e));
        target.labels.extend(hit.iter().map(describe));
        if needs_click_label(action) && !target.labeled {
            if let Ok(live) = driver.observe(false, true).await {
                if !live.app.is_empty() {
                    app = live.app;
                }
                for e in live
                    .elements
                    .iter()
                    .filter(|e| e.source == "ocr" && contains(e) && !e.label.trim().is_empty())
                {
                    target.labels.push(describe(e));
                    target.labeled = true;
                }
            }
            target.unverified = !target.labeled;
        }
        // OCR targets can be inside a canvas. Re-read the text at the point
        // instead of trusting stale coordinates or a generic container role.
        let ocr = cached.is_some_and(|e| e.source == "ocr");
        if ocr || (hit.is_empty() && (label.is_some() || role.is_some())) {
            let live = driver.observe(false, true).await?;
            if !live.app.is_empty() {
                app = live.app;
            }
            let mut found = false;
            for e in live.elements.iter().filter(|e| contains(e)) {
                target.labels.push(describe(e));
                target.labeled |= !e.label.trim().is_empty();
                found |= e.enabled && matches(e);
            }
            if !found {
                return Err(mismatch("element"));
            }
        } else if let Some(control) = hit.last() {
            let Some(at) = hit.iter().position(matches).filter(|_| control.enabled) else {
                return Err(mismatch("element"));
            };
            // An icon or text inside a control stands for that control.
            if cached.is_some() && at + 1 < hit.len() {
                target.element = Some(control.clone());
            }
        }
        if expected_app.is_some_and(|a| !same(a, &app)) {
            return Err(mismatch("active app"));
        }
        target.app = app;
        Ok(target)
    }
}

fn needs_click_label(action: &ComputerUseAction) -> bool {
    matches!(
        action,
        Click { .. }
            | DoubleClick { .. }
            | RightClick { .. }
            | ClickVerified { expected_label: None, expected_role: None, .. }
    )
}

fn describe(e: &UiElement) -> String {
    format!("{} {}", e.role, e.label)
}

fn mismatch(field: &str) -> NodeError {
    NodeError::Conflict(format!("verified click: {field} mismatch; observe again"))
}
fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

#[derive(Clone, Default)]
pub(super) struct Target {
    pub(super) app: String,
    pub(super) labeled: bool,
    unverified: bool,
    risky_key: bool,
    /// What is at the point now, as opposed to when it was last observed.
    labels: Vec<String>,
    observed: Vec<String>,
    point: (i32, i32),
    requested: Option<UiElement>,
    /// The control that `requested` belongs to, often itself.
    element: Option<UiElement>,
}

impl Target {
    // A legacy desktop cannot attest to the focused control or read a click label.
    pub fn legacy(action: &ComputerUseAction) -> Self {
        let risky_key = matches!(action, Hotkey{keys} if keys.iter().any(|k|matches!(k.trim().to_ascii_lowercase().as_str(),"enter"|"return"|"space"|"delete"|"del"|"backspace")));
        Self { risky_key, unverified: needs_click_label(action), ..Self::default() }
    }
    pub fn needs_approval(&self, action: &ComputerUseAction) -> Option<String> {
        self.observed
            .iter()
            .chain(&self.labels)
            .find_map(|l| needs_approval(action, Some(l)))
            .or_else(|| {
                if self.unverified {
                    return Some("대상 문구를 확인할 수 없는 위치를 클릭할까요?".into());
                }
                if let Hotkey { keys } = action {
                    if self.risky_key {
                        return Some(format!("{} 키를 누를까요?", keys.join("+")));
                    }
                }
                None
            })
    }

    /// Whether an element is to be used that does not say what it does. The role
    /// alone does not tell, nor does anything guessed from a picture of it.
    pub fn is_unlabeled(&self) -> bool {
        let blank = |e: &Option<UiElement>| e.as_ref().is_some_and(|e| e.label.trim().is_empty());
        blank(&self.element) && blank(&self.requested)
    }

    /// Leaves out `observed`, which depends on the age of the observation.
    pub fn same_as(&self, other: &Self) -> bool {
        (&self.app, &self.labels, self.point, &self.requested)
            == (&other.app, &other.labels, other.point, &other.requested)
    }

    pub async fn dispatch(
        self,
        driver: &dyn ComputerUseDriver,
        action: ComputerUseAction,
        check: InputCheck,
    ) -> Result<ComputerUseResult> {
        if !check() {
            return Err(NodeError::Conflict("input canceled".into()));
        }
        if let Some(element) = self.element {
            let value = match &action {
                SetElementValue { value, .. } => Some(value.as_str()),
                _ => None,
            };
            if element.source != "ocr"
                && driver.native_action(&element, self.point, value, check.clone()).await?
            {
                return Ok(ComputerUseResult::Done);
            }
            if !check() {
                return Err(NodeError::Conflict("input canceled".into()));
            }
            // Unsupported value patterns on a button must never turn a
            // request to edit a field into a press on that button.
            if value.is_some()
                && !matches!(
                    element.role.to_ascii_lowercase().as_str(),
                    "edit"
                        | "text"
                        | "entry"
                        | "textfield"
                        | "textarea"
                        | "combobox"
                        | "combo box"
                        | "search box"
                        | "password text"
                        | "document"
                        | "spin button"
                )
            {
                return Err(NodeError::Invalid("element is not an editable field".into()));
            }
            let (x, y) = self.point;
            driver.pointer_checked(Click { x, y }, check.clone()).await?;
            if let Some(text) = value {
                for attempt in 0..=3 {
                    if attempt > 0 {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    ensure_input(&check)?;
                    let (app, hit) = driver.hit_test(x, y).await?;
                    let focused = hit.iter().any(|e| {
                        e.focused
                            && e.enabled
                            && same(&element.role, &e.role)
                            && same(&element.label, &e.label)
                    });
                    if !self.app.is_empty() && !same(&self.app, &app) {
                        return Err(mismatch("active app"));
                    }
                    if focused {
                        break;
                    }
                    if attempt == 3 {
                        return Err(mismatch("focused field"));
                    }
                }
                if !check() {
                    return Err(NodeError::Conflict("typing canceled".into()));
                }
                let modifier = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
                driver.hotkey_checked(&[modifier.into(), "a".into()], check.clone()).await?;
                if text.is_empty() {
                    if !check() {
                        return Err(NodeError::Conflict("typing canceled".into()));
                    }
                    driver.hotkey_checked(&["backspace".into()], check.clone()).await?;
                } else {
                    driver.type_text_checked(text, check).await?;
                }
            }
            return Ok(ComputerUseResult::Done);
        }
        let action = match action {
            ClickVerified { x, y, .. } => Click { x, y },
            a => a,
        };
        execute_authorized(driver, action, check).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kame_protocol::{ComputerActRequest, ComputerActStatus};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    /// Shows `elements`, and answers every hit test with `hit`.
    struct Desktop {
        elements: Vec<UiElement>,
        hit: Vec<UiElement>,
        clicks: AtomicUsize,
        /// Whatever reached the focused field.
        keys: Mutex<Vec<String>>,
        /// What the operating system was told to act on.
        native: Option<Mutex<Vec<UiElement>>>,
    }

    impl Desktop {
        fn new(elements: Vec<UiElement>, hit: Vec<UiElement>) -> Self {
            let (clicks, keys) = Default::default();
            Self { elements, hit, clicks, keys, native: None }
        }
    }

    impl Default for Desktop {
        fn default() -> Self {
            Self::new(vec![button()], vec![button()])
        }
    }

    fn element(role: &str, label: &str, size: i32) -> UiElement {
        let (role, label) = (role.into(), label.into());
        UiElement { role, label, width: size, height: size, ..button() }
    }

    fn button() -> UiElement {
        UiElement {
            id: String::new(),
            role: "button".into(),
            label: "삭제".into(),
            enabled: true,
            focused: false,
            x: 0,
            y: 0,
            width: 40,
            height: 30,
            source: "ax".into(),
            value: None,
        }
    }

    #[async_trait]
    impl ComputerUseDriver for Desktop {
        async fn hit_test(&self, _: i32, _: i32) -> Result<(String, Vec<UiElement>)> {
            Ok(("Files".into(), self.hit.clone()))
        }
        async fn native_action(
            &self,
            element: &UiElement,
            _: (i32, i32),
            _: Option<&str>,
            _: InputCheck,
        ) -> Result<bool> {
            let Some(native) = &self.native else { return Ok(false) };
            native.lock().unwrap().push(element.clone());
            Ok(true)
        }
        async fn type_text(&self, text: &str) -> Result<()> {
            self.keys.lock().unwrap().push(text.into());
            Ok(())
        }
        async fn hotkey(&self, keys: &[String]) -> Result<()> {
            self.keys.lock().unwrap().push(keys.join("+"));
            Ok(())
        }
        async fn double_click(&self, x: i32, y: i32) -> Result<()> {
            self.click(x, y).await
        }
        async fn right_click(&self, x: i32, y: i32) -> Result<()> {
            self.click(x, y).await
        }
        async fn click(&self, _: i32, _: i32) -> Result<()> {
            self.clicks.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        async fn observe(&self, _: bool, _: bool) -> Result<ScreenObservation> {
            Ok(ScreenObservation {
                app: "Files".into(),
                window_title: "folder".into(),
                elements: self.elements.clone(),
                capabilities: vec!["ax".into()],
                screen_hash: String::new(),
                screenshot: Some(kame_protocol::Screenshot {
                    width: 40,
                    height: 30,
                    scale: 1.,
                    mime_type: "image/png".into(),
                    data_base64: "YWJj".into(),
                }),
            })
        }
    }

    #[tokio::test]
    async fn snapshot_expiry_and_verified_mismatches() {
        let mut cache = Cache::default();
        let desktop = Desktop::default();
        let mut obs = desktop.observe(true, false).await.unwrap();
        let shot = obs.screenshot.as_mut().unwrap();
        let hash = screen_hash(shot);
        shot.data_base64 = "QUJD".into();
        assert_ne!(hash, screen_hash(shot));
        // A single byte anywhere counts, also in a large frame.
        shot.data_base64 = "A".repeat(300_000);
        let hash = screen_hash(shot);
        for at in [1, 20, 150_001, 299_999] {
            let mut data = "A".repeat(300_000);
            data.replace_range(at..=at, "B");
            let changed = kame_protocol::Screenshot { data_base64: data, ..shot.clone() };
            assert_ne!(hash, screen_hash(&changed), "{at}");
        }
        cache.install(&mut obs);
        assert!(cache.resolve("e1").is_ok());
        cache.install(&mut obs);
        assert!(cache.resolve("e1").is_err());
        cache.expire();
        assert!(cache.resolve("e2").is_err());
        for (label, role, app) in
            [("Next", "button", "Files"), ("삭제", "link", "Files"), ("삭제", "button", "Mail")]
        {
            let action = ClickVerified {
                x: 3,
                y: 2,
                expected_label: Some(label.into()),
                expected_role: Some(role.into()),
                expected_app: Some(app.into()),
            };
            assert!(matches!(
                cache.prepare(&desktop, &action, None).await,
                Err(NodeError::Conflict(_))
            ));
        }
    }

    #[tokio::test]
    async fn os_label_overrides_innocent_planner_label() {
        let gate = ExecutionGate::default();
        let driver = Arc::new(Desktop::default());
        let node = super::super::tests::node(true, true);
        gate.acquire_or_renew("test", 10000);
        let run = |seq, action, approval_id| {
            execute_gated(
                &gate,
                driver.clone(),
                &node,
                ComputerActRequest {
                    task_id: "test".into(),
                    epoch: 1,
                    seq,
                    action,
                    approval_id,
                    target_label: Some("Next".into()),
                },
            )
        };
        let reply =
            run(1, Observe { include_screenshot: false, include_ocr: false }, None).await.unwrap();
        let Some(ComputerUseResult::Observation(obs)) = reply.result else { panic!() };
        assert!(obs.screenshot.is_none() && !obs.screen_hash.is_empty());
        for (seq, action) in [
            (2, Click { x: 5, y: 5 }),
            (3, InvokeElement { element_id: "e1".into() }),
            (4, SetElementValue { element_id: "e1".into(), value: "x".into() }),
        ] {
            let challenge = run(seq, action.clone(), None).await.unwrap();
            assert_eq!(challenge.status, ComputerActStatus::NeedsApproval);
            assert!(challenge.approval_summary.unwrap().contains("삭제"));
            if seq == 3 {
                assert_eq!(
                    run(seq, action, challenge.approval_id).await.unwrap().status,
                    ComputerActStatus::Done
                );
            }
        }
        assert_eq!(driver.clicks.load(Ordering::SeqCst), 1);
    }

    /// One task on a fresh gate that has observed the desktop, so its first element is `e1`.
    struct Task {
        gate: ExecutionGate,
        driver: Arc<Desktop>,
    }

    impl Task {
        async fn observed(desktop: Desktop) -> Self {
            let task = Self { gate: ExecutionGate::default(), driver: Arc::new(desktop) };
            task.gate.acquire_or_renew("test", 30_000);
            task.observe(0).await;
            task
        }

        async fn observe(&self, seq: u32) {
            let action = Observe { include_screenshot: false, include_ocr: true };
            let reply = self.act(seq, &action, None, None).await.unwrap();
            assert_eq!(reply.status, ComputerActStatus::Done);
        }

        async fn act(
            &self,
            seq: u32,
            action: &ComputerUseAction,
            label: Option<&str>,
            approval_id: Option<String>,
        ) -> Result<kame_protocol::ComputerActResponse> {
            let req = ComputerActRequest {
                task_id: "test".into(),
                epoch: 1,
                seq,
                action: action.clone(),
                approval_id,
                target_label: label.map(str::to_owned),
            };
            let node = super::super::tests::node(true, true);
            execute_gated(&self.gate, self.driver.clone(), &node, req).await
        }
    }

    #[tokio::test]
    async fn benign_os_label_suffices_without_model_label() {
        let next = element("button", "Next", 40);
        let task = Task::observed(Desktop::new(vec![], vec![next])).await;
        for (i, action) in [
            ClickVerified {
                x: 5,
                y: 5,
                expected_app: None,
                expected_role: None,
                expected_label: None,
            },
            DoubleClick { x: 5, y: 5 },
            RightClick { x: 5, y: 5 },
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(
                task.act(i as u32 + 1, action, None, None).await.unwrap().status,
                ComputerActStatus::Done
            );
        }
    }

    #[tokio::test]
    async fn unlabeled_clicks_require_live_evidence_even_with_a_model_label() {
        for action in [
            DoubleClick { x: 5, y: 5 },
            RightClick { x: 5, y: 5 },
            ClickVerified {
                x: 5,
                y: 5,
                expected_app: None,
                expected_role: None,
                expected_label: None,
            },
        ] {
            assert!(Target::legacy(&action).needs_approval(&action).is_some());
            for label in ["", "Next"] {
                let ocr = UiElement { source: "ocr".into(), ..element("text", label, 40) };
                let task = Task::observed(Desktop::new(vec![ocr], vec![])).await;
                let reply = task.act(1, &action, Some("Next"), None).await.unwrap();
                assert_eq!(reply.status == ComputerActStatus::NeedsApproval, label.is_empty());
            }
        }
    }

    #[tokio::test]
    async fn submit_shortcuts_require_approval_even_with_benign_focus() {
        for keys in ["cmd+enter", "ctrl+enter", "control+return", "enter"] {
            let field = UiElement { focused: true, ..element("text", "Draft", 40) };
            let task = Task::observed(Desktop::new(vec![field], vec![])).await;
            let action = Hotkey { keys: keys.split('+').map(str::to_owned).collect() };
            let reply = task.act(1, &action, None, None).await.unwrap();
            assert_eq!(reply.status == ComputerActStatus::NeedsApproval, keys != "enter");
        }
    }

    #[tokio::test]
    async fn activation_keys_bind_app_and_check_focus() {
        for keys in ["enter", "cmd+enter", "ctrl+enter", "space", "delete", "backspace"] {
            let action = Hotkey { keys: keys.split('+').map(str::to_owned).collect() };
            for elements in [vec![], vec![UiElement { focused: true, ..button() }]] {
                let task = Task::observed(Desktop::new(elements, vec![])).await;
                let ask = task.act(1, &action, None, None).await.unwrap();
                assert_eq!(ask.status, ComputerActStatus::NeedsApproval);
                assert!(ask.approval_summary.unwrap().contains("[Files]"));
            }
        }
    }

    #[tokio::test]
    async fn plain_click_requires_live_evidence() {
        for (label, expected) in [("", true), ("Delete", true), ("Next", false)] {
            let ocr = UiElement { source: "ocr".into(), ..element("text", label, 40) };
            let task = Task::observed(Desktop::new(vec![ocr], vec![])).await;
            let reply = task.act(1, &Click { x: 5, y: 5 }, Some("Next"), None).await.unwrap();
            assert_eq!(reply.status == ComputerActStatus::NeedsApproval, expected);
        }
    }

    fn invoke() -> ComputerUseAction {
        InvokeElement { element_id: "e1".into() }
    }

    #[tokio::test]
    async fn invoking_an_unlabeled_element_requires_approval() {
        for (label, said, asks) in [
            ("", None, true),
            (" ", Some("Next"), true),
            ("Next", None, false),
            ("Next", Some("Delete"), true),
        ] {
            let e = element("button", label, 40);
            let task = Task::observed(Desktop::new(vec![e.clone()], vec![e])).await;
            let reply = task.act(1, &invoke(), said, None).await.unwrap();
            let needs_approval = reply.status == ComputerActStatus::NeedsApproval;
            assert_eq!(needs_approval, asks, "{label:?} {said:?}");
            assert_eq!(task.driver.clicks.load(Ordering::SeqCst), usize::from(!asks));
            if let Some(said) = said {
                assert!(reply.approval_summary.unwrap().contains(said));
            }
        }
    }

    #[tokio::test]
    async fn approval_outlives_the_observation() {
        let verified = ClickVerified {
            x: 5,
            y: 5,
            expected_label: Some("삭제".into()),
            expected_role: None,
            expected_app: Some("Files".into()),
        };
        for action in [invoke(), Click { x: 5, y: 5 }, verified] {
            for observe_again in [false, true] {
                let task = Task::observed(Desktop::default()).await;
                let asked = task.act(1, &action, None, None).await.unwrap();
                assert_eq!(asked.status, ComputerActStatus::NeedsApproval);
                if observe_again {
                    // Anyone may observe meanwhile, which replaces all element ids.
                    let observe = Observe { include_screenshot: false, include_ocr: false };
                    let node = super::super::tests::node(true, true);
                    task.gate.execute_v1(task.driver.clone(), &node, observe).await.unwrap();
                }
                task.gate.expire_observation().await;
                let done = task.act(1, &action, None, asked.approval_id.clone()).await.unwrap();
                assert_eq!(done.status, ComputerActStatus::Done, "{action:?}");
                // The approval is used up, and does not revive the observation.
                let again = task.act(2, &action, None, asked.approval_id).await;
                assert!(!again.is_ok_and(|r| r.status == ComputerActStatus::Done));
                assert_eq!(task.driver.clicks.load(Ordering::SeqCst), 1);
            }
        }
    }

    #[tokio::test]
    async fn approval_for_a_value_outlives_the_observation() {
        let field = element("edit", "Delete code", 40);
        let mut desktop = Desktop::new(vec![field.clone()], vec![field]);
        desktop.native = Some(Mutex::default());
        let task = Task::observed(desktop).await;
        let action = SetElementValue { element_id: "e1".into(), value: "x".into() };
        let asked = task.act(1, &action, None, None).await.unwrap();
        assert_eq!(asked.status, ComputerActStatus::NeedsApproval);
        task.gate.expire_observation().await;
        let done = task.act(1, &action, None, asked.approval_id).await.unwrap();
        assert_eq!(done.status, ComputerActStatus::Done);
    }

    #[tokio::test]
    async fn approval_does_not_cover_a_target_that_changed() {
        for (action, label) in [(invoke(), "Erase"), (Click { x: 5, y: 5 }, "Allow")] {
            let task = Task::observed(Desktop::default()).await;
            let asked = task.act(1, &action, None, None).await.unwrap();
            let changed = Arc::new(Desktop::new(vec![], vec![element("button", label, 40)]));
            let task = Task { driver: changed, ..task };
            let retry = task.act(1, &action, None, asked.approval_id).await;
            assert!(!retry.is_ok_and(|r| r.status == ComputerActStatus::Done));
            assert_eq!(task.driver.clicks.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn setting_recognized_text_leaves_the_focused_field_alone() {
        let text = UiElement { source: "ocr".into(), ..element("text", "Name", 40) };
        let other = UiElement { focused: true, ..element("edit", "Notes", 40) };
        for hit in [vec![], vec![other]] {
            let task = Task::observed(Desktop::new(vec![text.clone()], hit)).await;
            let action = SetElementValue { element_id: "e1".into(), value: "x".into() };
            let error = task.act(1, &action, None, None).await;
            assert!(matches!(error, Err(NodeError::Invalid(_))));
            assert!(task.driver.keys.lock().unwrap().is_empty());
            assert_eq!(task.driver.clicks.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn replacing_a_value_by_keyboard_needs_the_focus_in_that_field() {
        for focused in [false, true] {
            let field = UiElement { focused, ..element("edit", "Name", 40) };
            let task = Task::observed(Desktop::new(vec![field.clone()], vec![field])).await;
            let action = SetElementValue { element_id: "e1".into(), value: "x".into() };
            let result = task.act(1, &action, None, None).await;
            assert_eq!(result.is_ok(), focused);
            let keys = task.driver.keys.lock().unwrap();
            assert_eq!(keys.len(), if focused { 2 } else { 0 }, "{keys:?}");
        }
    }

    #[tokio::test]
    async fn a_child_stands_for_the_control_it_is_in() {
        let icon = || element("image", "", 20);
        let verified = |role: &str, label: &str| ClickVerified {
            x: 5,
            y: 5,
            expected_label: Some(label.into()),
            expected_role: Some(role.into()),
            expected_app: None,
        };
        for (label, asks) in [("Delete", true), ("", true), ("Next", false)] {
            let control = element("button", label, 40);
            for (observed, action) in [
                (icon(), invoke()),
                (control.clone(), invoke()),
                (control.clone(), verified("button", label)),
            ] {
                let mut desktop = Desktop::new(vec![observed], vec![icon(), control.clone()]);
                desktop.native = Some(Mutex::default());
                let task = Task::observed(desktop).await;
                let mut reply = task.act(1, &action, None, None).await.unwrap();
                let needs_approval = reply.status == ComputerActStatus::NeedsApproval;
                assert_eq!(needs_approval, asks, "{label} {action:?}");
                if asks {
                    let id = reply.approval_id.take();
                    reply = task.act(1, &action, None, id).await.unwrap();
                }
                assert_eq!(reply.status, ComputerActStatus::Done);
                let native = task.driver.native.as_ref().unwrap().lock().unwrap();
                if action == invoke() {
                    assert_eq!(
                        (native[0].role.as_str(), native[0].label.as_str()),
                        ("button", label)
                    );
                } else {
                    assert_eq!(task.driver.clicks.load(Ordering::SeqCst), 1);
                }
            }
        }
        let control = UiElement { enabled: false, ..element("button", "Next", 40) };
        let task = Task::observed(Desktop::new(vec![icon()], vec![icon(), control])).await;
        assert!(matches!(task.act(1, &invoke(), None, None).await, Err(NodeError::Conflict(_))));
    }
}
