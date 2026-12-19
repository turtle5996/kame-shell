//! A headless browser for testing web apps, driven over the Chrome DevTools
//! Protocol. It uses a Chromium-based browser that is already installed, starts
//! it when a page is opened and stops it when nobody has used it for a while.

mod cdp;
mod console;
mod discovery;
mod keyboard;
mod process;

pub use discovery::{find_browser, PATH_VARIABLE};

use base64::{prelude::BASE64_STANDARD, Engine};
use cdp::{Answer, Cdp};
use console::Console;
use kame_protocol::*;
use keyboard::Key;
use process::Process;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex as StdMutex, MutexGuard, PoisonError, Weak,
    },
    time::Duration,
};
use tokio::{
    sync::{watch, Mutex},
    time::{sleep, timeout, Instant},
};

/// How long the browser stays open without being used.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Limit for the PNG of a screenshot.
pub const MAX_SCREENSHOT_BYTES: usize = 16 * 1024 * 1024;

const DEFAULT_VIEWPORT: Viewport = Viewport { width: 1280, height: 800, mobile: false };
const SIZE_RANGE: std::ops::RangeInclusive<u32> = 100..=4096;
/// Chromium cannot draw taller images.
const MAX_PAGE_HEIGHT: f64 = 16384.0;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// How long to wait for an element that a script may still be rendering.
const ELEMENT_TIMEOUT: Duration = Duration::from_secs(3);
/// How long input gets to start a navigation or re-render the page.
const SETTLE: Duration = Duration::from_millis(150);
/// The same for input by a person who is watching, and wants to see the effect soon.
const CLICK_SETTLE: Duration = Duration::from_millis(200);
const SCROLL_SETTLE: Duration = Duration::from_millis(120);
const KEY_SETTLE: Duration = Duration::from_millis(150);
/// How long such input waits for the page it leads to. Longer loads go on
/// afterwards, with `loading` set.
const FOLLOW_TIMEOUT: Duration = Duration::from_secs(3);

const PAGE_JS: &str = include_str!("page.js");
const NEW_TABS_JS: &str = include_str!("new_tabs.js");
/// Of the pictures streamed while the page is open.
const FRAME_QUALITY: u32 = 70;

#[derive(Debug, thiserror::Error)]
pub enum BrowserError {
    #[error("no Chrome, Chromium, Brave or Edge is installed; install one or set {PATH_VARIABLE}")]
    NotInstalled,
    #[error("{PATH_VARIABLE} is not a program: {0}")]
    BadPath(String),
    #[error("cannot start the browser: {0}")]
    Launch(String),
    #[error("no page is open in the browser; open one first (`kame browser open <url>`)")]
    NotOpen,
    #[error("{0}")]
    Invalid(String),
    #[error("cannot use `{selector}`: {reason}")]
    Element { selector: String, reason: String },
    #[error("cannot open {url}: {reason}")]
    Navigation { url: String, reason: String },
    #[error("{0}")]
    Script(String),
    #[error("the screenshot is larger than {} MB", MAX_SCREENSHOT_BYTES / 1024 / 1024)]
    TooLarge,
    #[error("the page did not respond within {} s", .0.as_secs())]
    Timeout(Duration),
    #[error("the browser closed unexpectedly")]
    Gone,
    #[error("the browser refused: {0}")]
    Protocol(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = BrowserError> = std::result::Result<T, E>;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Viewport {
    width: u32,
    height: u32,
    mobile: bool,
}

impl Viewport {
    fn check_point(&self, x: f64, y: f64) -> Result<()> {
        let Self { width, height, .. } = *self;
        if (0.0..=width.into()).contains(&x) && (0.0..=height.into()).contains(&y) {
            return Ok(());
        }
        let message = format!("({x}, {y}) is outside of the {width}x{height} viewport");
        Err(BrowserError::Invalid(message))
    }
}

#[derive(Debug, Clone, Copy)]
enum MouseButton {
    Left,
    Right,
}

/// The parts of a viewport to change.
#[derive(Debug, Clone, Copy, Default)]
pub struct ViewportChange {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub mobile: Option<bool>,
}

impl ViewportChange {
    fn check(&self) -> Result<()> {
        if [self.width, self.height].iter().flatten().all(|size| SIZE_RANGE.contains(size)) {
            return Ok(());
        }
        let (min, max) = SIZE_RANGE.into_inner();
        let message = format!("width and height must be between {min} and {max}");
        Err(BrowserError::Invalid(message))
    }

    fn apply(&self, to: Viewport) -> Viewport {
        Viewport {
            width: self.width.unwrap_or(to.width),
            height: self.height.unwrap_or(to.height),
            mobile: self.mobile.unwrap_or(to.mobile),
        }
    }
}

/// A picture of the viewport, streamed while the page is open.
pub struct BrowserFrame {
    pub jpeg: Vec<u8>,
    /// The size of the viewport in CSS pixels.
    pub width: u32,
    pub height: u32,
}

/// The newest frame, or `None` while the browser is not running.
type Frames = watch::Sender<Option<Arc<BrowserFrame>>>;

/// One browser with one page. Operations on it run one after another.
pub struct Browser(Arc<Inner>);

struct Inner {
    program: Box<dyn Fn() -> Result<PathBuf> + Send + Sync>,
    idle_timeout: Duration,
    on_update: Box<dyn Fn(BrowserState) + Send + Sync>,
    session: Mutex<Option<Session>>,
    state: StdMutex<BrowserState>,
    console: Arc<Console>,
    frames: Arc<Frames>,
}

impl Browser {
    /// `on_update` is called after everything that changes or shows the page,
    /// and when the browser shuts down by itself.
    pub fn new(on_update: impl Fn(BrowserState) + Send + Sync + 'static) -> Self {
        Self::with(find_browser, IDLE_TIMEOUT, on_update)
    }

    /// Like [`Browser::new`], for a given program and idle timeout.
    pub fn with(
        program: impl Fn() -> Result<PathBuf> + Send + Sync + 'static,
        idle_timeout: Duration,
        on_update: impl Fn(BrowserState) + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Inner {
            program: Box::new(program),
            idle_timeout,
            on_update: Box::new(on_update),
            session: Mutex::default(),
            state: StdMutex::default(),
            console: Arc::default(),
            frames: Arc::new(watch::channel(None).0),
        }))
    }

    /// As of the last operation. Never starts the browser or keeps it alive.
    pub fn state(&self) -> BrowserState {
        let state = self.0.state().clone();
        BrowserState { error_count: self.0.console.errors(), ..state }
    }

    /// What the page looks like, whenever it is repainted. New receivers see
    /// the last frame first.
    pub fn frames(&self) -> watch::Receiver<Option<Arc<BrowserFrame>>> {
        self.0.frames.subscribe()
    }

    /// The last entries, oldest first. Kept until the browser is started again.
    pub fn console_logs(&self) -> Vec<BrowserConsoleEntry> {
        self.0.console.entries()
    }

    /// Opens a page and waits until it is loaded, starting the browser if needed.
    /// A page that takes too long is returned with `loading` set.
    pub async fn open(&self, url: &str, viewport: ViewportChange) -> Result<BrowserState> {
        let url = normalize_url(url)?;
        viewport.check()?;
        let mut slot = self.0.session.lock().await;
        let running = slot.take().filter(|s| !s.is_gone());
        let session = match running {
            Some(session) => slot.insert(session),
            None => {
                let program = (self.0.program)()?;
                self.0.console.clear();
                let (console, frames) = (self.0.console.clone(), self.0.frames.clone());
                let session = Session::start(&program, console, frames).await?;
                tokio::spawn(supervise(Arc::downgrade(&self.0), session.page.clone()));
                slot.insert(session)
            }
        };
        session.last_used = Instant::now();
        let viewport = viewport.apply(session.viewport);
        let result = match session.resize(viewport).await {
            Ok(()) => session.navigate(&url).await,
            Err(error) => Err(error),
        };
        if result.is_err() {
            // The page that was there before is gone, or no longer what was asked for.
            *self.0.state() = BrowserState { url, ..Default::default() };
        }
        let state = self.0.finish(session, BrowserAction::Open, result.is_ok()).await;
        result.map(|()| state)
    }

    /// Captures the viewport, or the whole page. A changed viewport is only for
    /// this picture.
    pub async fn screenshot(
        &self,
        full_page: bool,
        viewport: ViewportChange,
    ) -> Result<BrowserScreenshotResponse> {
        viewport.check()?;
        let mut slot = self.0.session.lock().await;
        let session = active(&mut slot)?;
        let result = session.screenshot_in(viewport.apply(session.viewport), full_page).await;
        self.0.finish(session, BrowserAction::Screenshot, true).await;
        result
    }

    /// Clicks the middle of an element with the mouse, scrolling to it first.
    pub async fn click(&self, selector: &str) -> Result<BrowserState> {
        let mut slot = self.0.session.lock().await;
        let session = active(&mut slot)?;
        let result = session.click(selector).await;
        let state = self.0.finish(session, BrowserAction::Click, true).await;
        result.map(|()| state)
    }

    /// Adds text to the end of a field.
    pub async fn type_text(&self, selector: &str, text: &str) -> Result<BrowserState> {
        let mut slot = self.0.session.lock().await;
        let session = active(&mut slot)?;
        let result = session.type_text(selector, text).await;
        let state = self.0.finish(session, BrowserAction::Type, true).await;
        result.map(|()| state)
    }

    /// Clicks a point of the viewport with the `left` (default) or `right` button.
    /// The page may still be loading when this returns.
    pub async fn click_at(&self, x: f64, y: f64, button: Option<&str>) -> Result<BrowserState> {
        let button = match button {
            None | Some("left") => MouseButton::Left,
            Some("right") => MouseButton::Right,
            Some(other) => {
                let message = format!("the button must be left or right, not `{other}`");
                return Err(BrowserError::Invalid(message));
            }
        };
        let mut slot = self.0.session.lock().await;
        let session = active(&mut slot)?;
        session.viewport.check_point(x, y)?;
        let result = session.click_at(x, y, button).await;
        let state = self.0.finish(session, BrowserAction::Click, true).await;
        result.map(|()| state)
    }

    /// Turns the mouse wheel over a point of the viewport; positive is right and down.
    pub async fn scroll(&self, x: f64, y: f64, delta_x: f64, delta_y: f64) -> Result<BrowserState> {
        if !delta_x.is_finite() || !delta_y.is_finite() {
            return Err(BrowserError::Invalid("the distance to scroll must be finite".into()));
        }
        let mut slot = self.0.session.lock().await;
        let session = active(&mut slot)?;
        session.viewport.check_point(x, y)?;
        let result = session.scroll(x, y, delta_x, delta_y).await;
        let state = self.0.finish(session, BrowserAction::Scroll, true).await;
        result.map(|()| state)
    }

    /// Inserts `text` where the focus is, then presses `key`.
    pub async fn send_key(&self, key: Option<&str>, text: Option<&str>) -> Result<BrowserState> {
        let text = text.filter(|text| !text.is_empty());
        let key = match key.filter(|key| !key.is_empty()) {
            Some(name) => Some(
                Key::named(name)
                    .ok_or_else(|| BrowserError::Invalid(format!("unknown key `{name}`")))?,
            ),
            None if text.is_none() => {
                return Err(BrowserError::Invalid("either a key or a text is needed".into()))
            }
            None => None,
        };
        let mut slot = self.0.session.lock().await;
        let session = active(&mut slot)?;
        let result = session.send_key(key, text).await;
        let state = self.0.finish(session, BrowserAction::Key, true).await;
        result.map(|()| state)
    }

    /// Evaluates JavaScript, awaiting promises. `undefined` becomes `null`.
    pub async fn eval(&self, js: &str) -> Result<Value> {
        let mut slot = self.0.session.lock().await;
        let session = active(&mut slot)?;
        let result = session.evaluate(js, LOAD_TIMEOUT).await;
        self.0.refresh(session, BrowserAction::Eval, true).await;
        session.last_used = Instant::now();
        result
    }

    /// Shuts the browser down. Does nothing if it is not running.
    pub async fn close(&self) -> BrowserState {
        let mut slot = self.0.session.lock().await;
        self.0.shut_down(&mut slot, BrowserAction::Close).await
    }
}

fn active(slot: &mut Option<Session>) -> Result<&mut Session> {
    let session = slot.as_mut().filter(|s| !s.is_gone()).ok_or(BrowserError::NotOpen)?;
    session.last_used = Instant::now();
    Ok(session)
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, BrowserState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records where the page is now. `query` is false if it has nothing to say.
    async fn refresh(&self, session: &Session, action: BrowserAction, query: bool) -> BrowserState {
        let place = match query {
            true => session.place().await,
            false => None,
        };
        let mut state = self.state();
        state.active = !session.is_gone();
        state.error_count = self.console.errors();
        state.last_action = Some(action);
        let Viewport { width, height, mobile } = session.viewport;
        (state.width, state.height, state.mobile) = (width, height, mobile);
        if let Some((url, title)) = place {
            let page = session.page.borrow();
            (state.url, state.title) = (url, title);
            state.status = page.status.as_ref().map(|(_, status)| *status);
            state.loading = !page.is_settled();
        }
        state.clone()
    }

    async fn finish(
        &self,
        session: &mut Session,
        action: BrowserAction,
        query: bool,
    ) -> BrowserState {
        let state = self.refresh(session, action, query).await;
        session.last_used = Instant::now();
        (self.on_update)(state.clone());
        state
    }

    async fn shut_down(&self, slot: &mut Option<Session>, action: BrowserAction) -> BrowserState {
        let session = slot.take();
        let error_count = self.console.errors();
        let state = BrowserState { last_action: Some(action), error_count, ..Default::default() };
        *self.state() = state.clone();
        if let Some(session) = session {
            session.close().await;
        }
        // Nothing changes for viewers if it was not running.
        self.frames.send_if_modified(|frame| frame.take().is_some());
        (self.on_update)(state.clone());
        state
    }
}

/// Shuts the browser down once it is idle, and notices when it dies.
async fn supervise(browser: Weak<Inner>, mut page: watch::Receiver<Page>) {
    let mut wake = Instant::now();
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(wake) => {}
            // Fails when the connection is gone, which is all this waits for.
            _ = page.wait_for(|_| false) => {}
        }
        let Some(browser) = browser.upgrade() else { return };
        let mut slot = browser.session.lock().await;
        // Another browser may have been started since.
        let Some(session) = slot.as_ref().filter(|s| s.page.same_channel(&page)) else { return };
        wake = session.last_used + browser.idle_timeout;
        let action = if session.is_gone() {
            BrowserAction::Crash
        } else if wake <= Instant::now() {
            BrowserAction::IdleClose
        } else {
            continue;
        };
        tracing::info!(?action, "headless browser stopped");
        browser.shut_down(&mut slot, action).await;
        return;
    }
}

/// What the browser has reported about the page. The sender is dropped when the
/// connection ends.
#[derive(Debug, Default)]
struct Page {
    /// The id of the main frame, which is also that of the tab.
    frame: String,
    /// A navigation that was started but has not replaced the document yet.
    pending: Option<String>,
    /// The current document.
    loader: Option<String>,
    loaded: bool,
    /// Which document had which HTTP status.
    status: Option<(String, u16)>,
}

impl Page {
    fn is_settled(&self) -> bool {
        self.pending.is_none() && self.loaded
    }

    fn update(&mut self, method: &str, params: &Value) {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        if method == "Target.attachedToTarget" {
            self.frame = text(&params["targetInfo"]["targetId"]).unwrap_or_default();
            return;
        }
        if method == "Network.loadingFailed" {
            if self.pending.is_some() && params["requestId"].as_str() == self.pending.as_deref() {
                self.pending = None;
            }
            return;
        }
        if params["frameId"] != self.frame.as_str() {
            return;
        }
        let loader = text(&params["loaderId"]);
        match (method, params["name"].as_str()) {
            ("Network.requestWillBeSent", _) if params["type"] == "Document" => {
                self.pending = loader;
            }
            ("Network.responseReceived", _) if params["type"] == "Document" => {
                let status = params["response"]["status"].as_u64().unwrap_or(0) as u16;
                self.status = loader.filter(|_| status != 0).map(|loader| (loader, status));
            }
            ("Page.lifecycleEvent", Some("init")) => {
                if self.pending == loader {
                    self.pending = None;
                }
                // Documents such as `about:blank` have none.
                self.status.take_if(|(of, _)| Some(&*of) != loader.as_ref());
                self.loader = loader;
                self.loaded = false;
            }
            ("Page.lifecycleEvent", Some("load")) if self.loader == loader => self.loaded = true,
            _ => {}
        }
    }
}

struct Session {
    cdp: Cdp,
    /// Identifies the page in the CDP connection.
    id: String,
    process: Process,
    page: watch::Receiver<Page>,
    viewport: Viewport,
    last_used: Instant,
    /// Cleared when it shuts down, after which its frames are not shown.
    live: Arc<AtomicBool>,
}

impl Session {
    async fn start(
        program: &std::path::Path,
        console: Arc<Console>,
        frames: Arc<Frames>,
    ) -> Result<Self> {
        let (process, url) = Process::start(program).await?;
        let (sender, page) = watch::channel(Page::default());
        let live = Arc::new(AtomicBool::new(true));
        let alive = live.clone();
        let on_event = move |method: &str, params: &Value| -> Answer {
            if method == "Page.screencastFrame" {
                if let Some(frame) = frame(params) {
                    // Checked while holding the channel, so it cannot come after `None`.
                    frames.send_if_modified(|newest| {
                        let live = alive.load(Ordering::SeqCst);
                        if live {
                            *newest = Some(Arc::new(frame));
                        }
                        live
                    });
                }
                // The browser sends no more until this one is acknowledged.
                return Some((
                    "Page.screencastFrameAck",
                    json!({"sessionId": params["sessionId"]}),
                ));
            }
            sender.send_modify(|page| page.update(method, params));
            if let Some(entry) = console::entry(method, params) {
                console.push(entry);
            }
            // Scripts stand still until somebody answers.
            (method == "Page.javascriptDialogOpening")
                .then(|| ("Page.handleJavaScriptDialog", json!({"accept": true})))
        };
        let cdp = Cdp::connect(&url, on_event).await?;
        let browser = |method, params| cdp.call(None, method, params, COMMAND_TIMEOUT);
        browser("Browser.setDownloadBehavior", json!({"behavior": "deny"})).await?;
        let target = browser("Target.createTarget", json!({"url": "about:blank"})).await?;
        let params = json!({"targetId": target["targetId"], "flatten": true});
        let attached = browser("Target.attachToTarget", params).await?;
        let id = attached["sessionId"]
            .as_str()
            .ok_or_else(|| BrowserError::Protocol("it gave no session".into()))?
            .to_owned();
        let (viewport, last_used) = (DEFAULT_VIEWPORT, Instant::now());
        let session = Self { cdp, id, process, page, viewport, last_used, live };
        for method in ["Page.enable", "Network.enable", "Runtime.enable", "Log.enable"] {
            session.call(method, json!({})).await?;
        }
        session.call("Page.setLifecycleEventsEnabled", json!({"enabled": true})).await?;
        let script = json!({"source": NEW_TABS_JS});
        session.call("Page.addScriptToEvaluateOnNewDocument", script).await?;
        // Without this nothing can have the focus in a headless window.
        session.call("Emulation.setFocusEmulationEnabled", json!({"enabled": true})).await?;
        Ok(session)
    }

    fn is_gone(&self) -> bool {
        self.page.has_changed().is_err()
    }

    async fn call(&self, method: &'static str, params: Value) -> Result<Value> {
        self.call_within(method, params, COMMAND_TIMEOUT).await
    }

    async fn call_within(
        &self,
        method: &'static str,
        params: Value,
        limit: Duration,
    ) -> Result<Value> {
        self.cdp.call(Some(&self.id), method, params, limit).await
    }

    async fn resize(&mut self, viewport: Viewport) -> Result<()> {
        let Viewport { width, height, mobile } = viewport;
        let params =
            json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": mobile});
        self.call("Emulation.setDeviceMetricsOverride", params).await?;
        self.viewport = viewport;
        // The stream is of the viewport's size; it is only for watching, so it
        // failing is no reason to fail.
        let params = json!({"format": "jpeg", "quality": FRAME_QUALITY,
            "maxWidth": width, "maxHeight": height, "everyNthFrame": 1});
        // Started again without stopping, it often sends nothing more.
        let _ = self.call("Page.stopScreencast", json!({})).await;
        if let Err(error) = self.call("Page.startScreencast", params).await {
            tracing::debug!(%error, "cannot stream the browser");
        }
        Ok(())
    }

    async fn navigate(&self, url: &str) -> Result<()> {
        let deadline = Instant::now() + LOAD_TIMEOUT;
        let failed =
            |reason: &str| BrowserError::Navigation { url: url.into(), reason: reason.into() };
        let before = self.page.borrow().loader.clone();
        // Returns when the new document has replaced the old one.
        let reply = match self.call_within("Page.navigate", json!({"url": url}), LOAD_TIMEOUT).await
        {
            Ok(reply) => reply,
            Err(BrowserError::Timeout(_)) => {
                let _ = self.call("Page.stopLoading", json!({})).await;
                return Err(failed("the server did not respond in time"));
            }
            Err(BrowserError::Protocol(message)) => return Err(failed(&message)),
            Err(error) => return Err(error),
        };
        if let Some(error) = reply["errorText"].as_str().filter(|e| !e.is_empty()) {
            return Err(failed(error));
        }
        // There is no new document when only the `#fragment` changed.
        if reply["loaderId"].is_string() {
            // It may have moved on to yet another document already.
            let done = |page: &Page| page.loader != before && page.is_settled();
            self.wait(done, deadline - Instant::now()).await?;
        }
        Ok(())
    }

    /// Waits for the page; taking too long is not an error.
    async fn wait(&self, done: impl Fn(&Page) -> bool, limit: Duration) -> Result<()> {
        let mut page = self.page.clone();
        let result = timeout(limit, page.wait_for(done)).await;
        match result {
            Ok(Err(_)) => Err(BrowserError::Gone),
            _ => Ok(()),
        }
    }

    /// The URL and title, unless the page is too busy to tell.
    async fn place(&self) -> Option<(String, String)> {
        let js = "[location.href, String(document.title)]";
        let place = self.evaluate(js, Duration::from_secs(3)).await.ok()?;
        Some((place[0].as_str()?.to_owned(), place[1].as_str()?.to_owned()))
    }

    async fn evaluate(&self, js: &str, limit: Duration) -> Result<Value> {
        let params = json!({"expression": js, "returnByValue": true, "awaitPromise": true,
            "userGesture": true});
        let mut reply = match self.call_within("Runtime.evaluate", params, limit).await {
            Err(BrowserError::Timeout(limit)) => {
                // An endless loop would block everything that follows.
                let _ = self.call("Runtime.terminateExecution", json!({})).await;
                return Err(BrowserError::Timeout(limit));
            }
            reply => reply?,
        };
        if let Some(details) = reply.get("exceptionDetails") {
            return Err(BrowserError::Script(console::exception(details)));
        }
        let result = &mut reply["result"];
        Ok(match result.get("unserializableValue") {
            Some(text) => text.clone(),
            None => result["value"].take(),
        })
    }

    /// Runs a function of `page.js` until it can use the element.
    async fn element(&self, function: &str, selector: &str) -> Result<Value> {
        let failed = |reason: String| BrowserError::Element { selector: selector.into(), reason };
        let js = format!("{}.{function}({})", PAGE_JS.trim_end(), Value::from(selector));
        let deadline = Instant::now() + ELEMENT_TIMEOUT;
        loop {
            let reason = match self.evaluate(&js, COMMAND_TIMEOUT).await {
                Ok(found) => match found["error"].as_str() {
                    Some(reason) => reason.to_owned(),
                    None => return Ok(found),
                },
                // It is not a selector, so waiting does not help.
                Err(BrowserError::Script(reason)) => {
                    return Err(failed(reason.lines().next().unwrap_or_default().into()))
                }
                // The page is being replaced by another.
                Err(BrowserError::Protocol(reason)) => reason,
                Err(error) => return Err(error),
            };
            if Instant::now() >= deadline {
                return Err(failed(reason));
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    async fn click(&self, selector: &str) -> Result<()> {
        let point = self.element("click", selector).await?;
        self.press_mouse(&point["x"], &point["y"], MouseButton::Left).await?;
        self.settle().await
    }

    async fn press_mouse(&self, x: &Value, y: &Value, button: MouseButton) -> Result<()> {
        let (name, mask) = match button {
            MouseButton::Left => ("left", 1),
            MouseButton::Right => ("right", 2),
        };
        for (kind, button, buttons) in
            [("mouseMoved", "none", 0), ("mousePressed", name, mask), ("mouseReleased", name, 0)]
        {
            let params = json!({"type": kind, "x": x, "y": y, "button": button,
                "buttons": buttons, "clickCount": 1});
            self.call("Input.dispatchMouseEvent", params).await?;
        }
        Ok(())
    }

    async fn click_at(&self, x: f64, y: f64, button: MouseButton) -> Result<()> {
        let before = self.page.borrow().loader.clone();
        self.press_mouse(&x.into(), &y.into(), button).await?;
        self.follow(before, CLICK_SETTLE).await
    }

    async fn scroll(&self, x: f64, y: f64, delta_x: f64, delta_y: f64) -> Result<()> {
        let params = json!({"type": "mouseWheel", "x": x, "y": y,
            "deltaX": delta_x, "deltaY": delta_y});
        self.call("Input.dispatchMouseEvent", params).await?;
        sleep(SCROLL_SETTLE).await;
        Ok(())
    }

    async fn send_key(&self, key: Option<Key>, text: Option<&str>) -> Result<()> {
        let before = self.page.borrow().loader.clone();
        if let Some(text) = text {
            self.call("Input.insertText", json!({"text": text})).await?;
        }
        if let Some(key) = key {
            for params in key.events() {
                self.call("Input.dispatchKeyEvent", params).await?;
            }
        }
        self.follow(before, KEY_SETTLE).await
    }

    /// Lets the page react. Only if it is going elsewhere than the document
    /// `before`, waits a little for that; a page that was slow anyway is no reason to.
    async fn follow(&self, before: Option<String>, settle: Duration) -> Result<()> {
        sleep(settle).await;
        let moving = {
            let page = self.page.borrow();
            page.pending.is_some() || page.loader != before
        };
        match moving {
            true => self.wait(Page::is_settled, FOLLOW_TIMEOUT).await,
            false => Ok(()),
        }
    }

    async fn type_text(&self, selector: &str, text: &str) -> Result<()> {
        self.element("focus", selector).await?;
        self.call("Input.insertText", json!({"text": text})).await?;
        self.settle().await
    }

    /// Lets the page react, and waits for the next one if it goes there.
    async fn settle(&self) -> Result<()> {
        sleep(SETTLE).await;
        self.wait(Page::is_settled, COMMAND_TIMEOUT).await
    }

    async fn screenshot_in(
        &mut self,
        viewport: Viewport,
        full_page: bool,
    ) -> Result<BrowserScreenshotResponse> {
        let own = self.viewport;
        if viewport == own {
            return self.screenshot(full_page).await;
        }
        self.resize(viewport).await?;
        sleep(SETTLE).await;
        let result = self.screenshot(full_page).await;
        self.resize(own).await?;
        result
    }

    async fn screenshot(&self, full_page: bool) -> Result<BrowserScreenshotResponse> {
        let mut params = json!({"format": "png"});
        let mut truncated = false;
        if full_page {
            let metrics = self.call("Page.getLayoutMetrics", json!({})).await?;
            let size = |key: &str| metrics["cssContentSize"][key].as_f64().unwrap_or(0.0).ceil();
            let (width, height) = (size("width"), size("height"));
            truncated = height > MAX_PAGE_HEIGHT || width > MAX_PAGE_HEIGHT;
            params["captureBeyondViewport"] = true.into();
            params["clip"] = json!({"x": 0, "y": 0, "scale": 1,
                "width": width.clamp(1.0, MAX_PAGE_HEIGHT),
                "height": height.clamp(1.0, MAX_PAGE_HEIGHT)});
        }
        let mut reply = self.call_within("Page.captureScreenshot", params, LOAD_TIMEOUT).await?;
        let Value::String(data_base64) = reply["data"].take() else {
            return Err(BrowserError::Protocol("it gave no image".into()));
        };
        if data_base64.len() / 4 * 3 > MAX_SCREENSHOT_BYTES {
            return Err(BrowserError::TooLarge);
        }
        let (width, height) = png_size(&data_base64)
            .ok_or_else(|| BrowserError::Protocol("it gave no PNG image".into()))?;
        let mime_type = "image/png".into();
        Ok(BrowserScreenshotResponse { mime_type, data_base64, width, height, truncated })
    }

    async fn close(self) {
        self.live.store(false, Ordering::SeqCst);
        let _ = self.cdp.call(None, "Browser.close", json!({}), Duration::from_secs(2)).await;
        self.process.finish().await;
    }
}

/// The picture in a `Page.screencastFrame` event.
fn frame(params: &Value) -> Option<BrowserFrame> {
    let jpeg = BASE64_STANDARD.decode(params["data"].as_str()?).ok()?;
    let size = |key: &str| Some(params["metadata"][key].as_f64()?.round() as u32);
    Some(BrowserFrame { jpeg, width: size("deviceWidth")?, height: size("deviceHeight")? })
}

/// The size in the header of a PNG image.
fn png_size(base64: &str) -> Option<(u32, u32)> {
    let header = BASE64_STANDARD.decode(base64.get(..32)?).ok()?;
    let number = |at: usize| Some(u32::from_be_bytes(header.get(at..at + 4)?.try_into().ok()?));
    header.starts_with(b"\x89PNG").then_some((number(16)?, number(20)?))
}

/// Adds `http://` to addresses such as `localhost:3000`.
fn normalize_url(url: &str) -> Result<String> {
    let url = url.trim();
    if url.is_empty() {
        return Err(BrowserError::Invalid("the URL is empty".into()));
    }
    let lower = url.to_lowercase();
    if ["http://", "https://", "file://", "about:", "data:"].iter().any(|s| lower.starts_with(s)) {
        return Ok(url.to_owned());
    }
    let is_address = !url.contains("://")
        && url
            .split_once(':')
            .is_none_or(|(_, port)| port.starts_with(|c: char| c.is_ascii_digit()))
        || url.starts_with('[');
    match is_address {
        true => Ok(format!("http://{url}")),
        false => Err(BrowserError::Invalid(format!(
            "only http, https, file, about and data URLs can be opened: {url}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        for (given, expected) in [
            ("localhost:3000/a?b=c:d", "http://localhost:3000/a?b=c:d"),
            (" example.com ", "http://example.com"),
            ("[::1]:80", "http://[::1]:80"),
            ("HTTPS://x.y", "HTTPS://x.y"),
            ("about:blank", "about:blank"),
            ("data:text/html,hi", "data:text/html,hi"),
            ("file:///tmp/a.html", "file:///tmp/a.html"),
        ] {
            assert_eq!(normalize_url(given).unwrap(), expected);
        }
        for bad in ["", "javascript:alert(1)", "chrome://version", "ftp://x"] {
            assert!(matches!(normalize_url(bad), Err(BrowserError::Invalid(_))), "{bad}");
        }
    }

    #[test]
    fn follows_the_main_frame() {
        let mut page = Page::default();
        let target = json!({"targetInfo": {"targetId": "F"}});
        page.update("Target.attachedToTarget", &target);
        let lifecycle = |frame: &str, loader: &str, name: &str| json!({"frameId": frame, "loaderId": loader, "name": name});
        let document = |frame: &str, loader: &str| {
            json!({"frameId": frame, "loaderId": loader, "requestId": loader,
            "type": "Document", "response": {"status": 404}})
        };

        page.update("Network.requestWillBeSent", &document("F", "1"));
        assert_eq!(page.pending.as_deref(), Some("1"));
        page.update("Network.responseReceived", &document("F", "1"));
        page.update("Page.lifecycleEvent", &lifecycle("F", "1", "init"));
        assert!(!page.is_settled() && page.pending.is_none());
        // Of an iframe, and of the previous document.
        page.update("Network.requestWillBeSent", &document("other", "9"));
        page.update("Page.lifecycleEvent", &lifecycle("other", "1", "load"));
        page.update("Page.lifecycleEvent", &lifecycle("F", "0", "load"));
        assert!(!page.is_settled());
        page.update("Page.lifecycleEvent", &lifecycle("F", "1", "load"));
        assert!(page.is_settled());
        assert_eq!(page.status, Some(("1".into(), 404)));

        // A download or a 204 keeps the document.
        page.update("Network.requestWillBeSent", &document("F", "2"));
        assert!(!page.is_settled());
        page.update("Network.loadingFailed", &json!({"requestId": "2"}));
        assert!(page.is_settled());
        page.update("Page.lifecycleEvent", &lifecycle("F", "3", "init"));
        assert_eq!(page.status, None);
    }

    #[test]
    fn screencast_frames() {
        let params = json!({"data": BASE64_STANDARD.encode(b"\xff\xd8jpeg"), "sessionId": 3,
            "metadata": {"deviceWidth": 799.6, "deviceHeight": 600, "pageScaleFactor": 1}});
        let frame = frame(&params).unwrap();
        assert_eq!(
            (frame.jpeg.as_slice(), frame.width, frame.height),
            (&b"\xff\xd8jpeg"[..], 800, 600)
        );
        assert!(super::frame(&json!({"data": "!", "metadata": params["metadata"]})).is_none());
        assert!(super::frame(&json!({"data": "", "metadata": {}})).is_none());
    }

    #[test]
    fn png_header() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 5, 0, 0, 0, 3, 32, 8]);
        assert_eq!(png_size(&BASE64_STANDARD.encode(&png)), Some((1280, 800)));
        assert_eq!(png_size(&BASE64_STANDARD.encode([b'x'; 40])), None);
        assert_eq!(png_size("abc"), None);
    }

    #[tokio::test]
    async fn needs_a_browser_and_an_open_page() {
        let browser = Browser::with(|| Err(BrowserError::NotInstalled), IDLE_TIMEOUT, |_| {});
        assert!(matches!(browser.click("a").await, Err(BrowserError::NotOpen)));
        let open = browser.open("about:blank", ViewportChange::default()).await;
        assert!(matches!(open, Err(BrowserError::NotInstalled)));
        let tiny = ViewportChange { width: Some(5), ..Default::default() };
        let open = browser.open("about:blank", tiny).await;
        assert!(matches!(open, Err(BrowserError::Invalid(_))));
        assert!(!browser.close().await.active);
    }

    #[tokio::test]
    async fn checks_interactive_input() {
        let browser = Browser::with(|| Err(BrowserError::NotInstalled), IDLE_TIMEOUT, |_| {});
        for result in [
            browser.click_at(1.0, 1.0, Some("middle")).await,
            browser.scroll(1.0, 1.0, 0.0, f64::NAN).await,
            browser.send_key(None, Some("")).await,
            browser.send_key(Some("Nope"), None).await,
        ] {
            assert!(matches!(result, Err(BrowserError::Invalid(_))), "{result:?}");
        }
        for result in [
            browser.click_at(1.0, 1.0, Some("right")).await,
            browser.scroll(1.0, 1.0, 0.0, 5.0).await,
            browser.send_key(Some("Enter"), None).await,
        ] {
            assert!(matches!(result, Err(BrowserError::NotOpen)), "{result:?}");
        }
        for (x, y, inside) in
            [(0.0, 0.0, true), (1280.0, 800.0, true), (-1.0, 0.0, false), (0.0, f64::NAN, false)]
        {
            assert_eq!(DEFAULT_VIEWPORT.check_point(x, y).is_ok(), inside, "{x} {y}");
        }
    }
}
