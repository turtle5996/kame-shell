//! Drives a real browser. Skipped where none is installed.

use kame_browser::{find_browser, Browser, BrowserError, ViewportChange, IDLE_TIMEOUT};
use kame_protocol::{BrowserAction, BrowserState};
use serde_json::json;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::{sleep, timeout, Instant},
};

const SAME: ViewportChange = ViewportChange { width: None, height: None, mobile: None };

fn size(width: u32, height: u32) -> ViewportChange {
    ViewportChange { width: Some(width), height: Some(height), mobile: None }
}

const PAGE: &str = r##"<!doctype html><meta charset="utf-8"><title>테스트</title>
<body style="margin:0;height:3000px">
<input id="name" value="안"><input id="mail" type="email" value="a@"><textarea id="area"></textarea>
<div id="rich" contenteditable>x</div><input id="off" disabled><input id="check" type="checkbox">
<button id="late" hidden onclick="count++; console.log('clicked', {count}); alert('확인')">late</button>
<button id="under" style="position:absolute;top:500px;left:0">under</button>
<div class="cover" style="position:absolute;top:490px;left:0;width:300px;height:60px"></div>
<a id="far" href="/next" style="position:absolute;top:2500px">next</a>
<a id="none" href="/none" style="position:absolute;top:2600px">none</a>
<script>let count = 0; setTimeout(() => { late.hidden = false }, 300);
setTimeout(() => { throw new TypeError("oops") });</script>"##;

const TABS: &str = r##"<!doctype html><title>Tabs</title><body style="margin:0">
<a id="link" target="_blank" href="/next" style="position:absolute;top:0;left:0"><b>link</b></a>
<a id="kept" target="_blank" href="/next" onclick="event.preventDefault()">kept</a>
<a id="framed" target="inner" href="/missing">framed</a><iframe name="inner"></iframe>
<form target="_blank" action="/next"><button id="send">send</button></form>
<button id="open" onclick="window.open('next', '_blank', 'noopener')">open</button>
<button id="late" onclick="const w = window.open(); w.location = '/next'">late</button>
<button id="detached" onclick="const a = document.createElement('a');
a.href = '/next'; a.target = '_blank'; a.click()">detached</button>"##;

/// A web server that is slow to answer `/next`, and never finishes `/stuck`.
async fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut request = [0; 4096];
                let read = stream.read(&mut request).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                let path = request.split(' ').nth(1).unwrap_or_default();
                let (status, body) = match path {
                    "/" => ("200 OK", PAGE),
                    "/next" => {
                        sleep(Duration::from_millis(600)).await;
                        ("200 OK", "<title>Next</title>next")
                    }
                    "/redirect" => ("200 OK", "<script>location = '/next'</script>"),
                    "/tabs" => ("200 OK", TABS),
                    "/none" => ("204 No Content", ""),
                    _ => ("404 Not Found", "<title>Missing</title>"),
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    address
}

type Updates = Arc<Mutex<Vec<BrowserState>>>;

fn browser(idle: Duration) -> Option<(Browser, Updates)> {
    if let Err(error) = find_browser() {
        eprintln!("skipped: {error}");
        return None;
    }
    let updates = Updates::default();
    let record = updates.clone();
    let on_update = move |state| record.lock().unwrap().push(state);
    Some((Browser::with(find_browser, idle, on_update), updates))
}

#[tokio::test]
async fn tests_a_web_app() {
    let Some((browser, updates)) = browser(IDLE_TIMEOUT) else { return };
    let address = serve().await;

    let state = browser.open(&address, size(800, 600)).await.unwrap();
    assert_eq!(state.url, format!("http://{address}/"));
    assert_eq!((state.title.as_str(), state.status), ("테스트", Some(200)));
    assert!(state.active && !state.loading);

    let image = browser.screenshot(false, SAME).await.unwrap();
    assert_eq!((image.width, image.height, image.truncated), (800, 600, false));
    let image = browser.screenshot(true, SAME).await.unwrap();
    assert_eq!((image.width, image.height), (800, 3000));

    // Another viewport is for one picture only.
    let image = browser.screenshot(false, size(390, 844)).await.unwrap();
    assert_eq!((image.width, image.height), (390, 844));
    assert_eq!(browser.eval("[innerWidth, innerHeight]").await.unwrap(), json!([800, 600]));

    // Text goes after what is there, and the page sees `input` events.
    browser
        .eval(
            "window.inputs = new Set(); addEventListener('input', (e) => inputs.add(e.target.id))",
        )
        .await
        .unwrap();
    for (selector, text) in
        [("#name", "녕하세요 👋"), ("#mail", "b.c"), ("#area", "한\n글"), ("#rich", "y")]
    {
        browser.type_text(selector, text).await.unwrap();
    }
    let values = browser
        .eval("[document.querySelector('#name').value, mail.value, area.value, rich.innerText, inputs.size]")
        .await
        .unwrap();
    assert_eq!(values, json!(["안녕하세요 👋", "a@b.c", "한\n글", "xy", 4]));

    // It appears late, and opens a dialog.
    browser.click("#late").await.unwrap();
    browser.click("#check").await.unwrap();
    assert_eq!(browser.eval("[count, check.checked]").await.unwrap(), json!([1, true]));
    let logs = browser.console_logs();
    assert!(browser.state().error_count >= 1);
    for (source, text) in
        [("console", "clicked {count: 1}"), ("dialog", "확인"), ("exception", "TypeError: oops")]
    {
        let found = logs.iter().any(|e| e.source == source && e.text.contains(text));
        assert!(found, "{text} not in {logs:?}");
    }

    for (selector, reason) in [
        ("#nothing", "nothing matches"),
        ("#under", "covered by <div.cover>"),
        ("#check[", "not a valid selector"),
    ] {
        let error = browser.click(selector).await.unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
    }
    for (selector, reason) in [("#off", "disabled"), ("#check", "not a text field")] {
        let error = browser.type_text(selector, "x").await.unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
    }

    assert_eq!(browser.eval("Promise.resolve({a: [1]})").await.unwrap(), json!({"a": [1]}));
    assert_eq!(browser.eval("undefined").await.unwrap(), json!(null));
    assert_eq!(browser.eval("0 / 0").await.unwrap(), json!("NaN"));
    let error = browser.eval("nope.x").await.unwrap_err();
    assert!(matches!(&error, BrowserError::Script(m) if m.contains("nope is not defined")));

    // Links: one without content, one to a slow page.
    let started = Instant::now();
    let state = browser.click("#none").await.unwrap();
    assert_eq!((state.title.as_str(), state.loading), ("테스트", false));
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    let state = browser.click("#far").await.unwrap();
    assert_eq!((state.url, state.title.as_str()), (format!("http://{address}/next"), "Next"));

    let state = browser.open(&format!("{address}/missing"), SAME).await.unwrap();
    assert_eq!((state.title.as_str(), state.status), ("Missing", Some(404)));
    assert_eq!((state.width, state.height), (800, 600));
    let state = browser.open(&format!("{address}/missing#x"), SAME).await.unwrap();
    assert_eq!((state.title.as_str(), state.status), ("Missing", Some(404)));
    let state = browser.open("about:blank", SAME).await.unwrap();
    assert_eq!((state.url.as_str(), state.status), ("about:blank", None));
    let error = browser.open("127.0.0.1:1", SAME).await.unwrap_err().to_string();
    assert!(error.contains("ERR_"), "{error}");
    assert_eq!(browser.state().url, "http://127.0.0.1:1");
    assert!(browser.state().active);

    assert!(!browser.close().await.active);
    assert!(matches!(browser.screenshot(false, SAME).await, Err(BrowserError::NotOpen)));
    assert!(!browser.console_logs().is_empty());
    let updates = updates.lock().unwrap();
    let actions: Vec<_> = updates.iter().map(|s| s.last_action.unwrap()).collect();
    assert_eq!(
        actions[..5],
        [
            BrowserAction::Open,
            BrowserAction::Screenshot,
            BrowserAction::Screenshot,
            BrowserAction::Screenshot,
            BrowserAction::Type
        ]
    );
    assert_eq!(actions.last(), Some(&BrowserAction::Close));
}

#[tokio::test]
async fn follows_redirects_by_scripts() {
    let Some((browser, _)) = browser(IDLE_TIMEOUT) else { return };
    let address = serve().await;
    browser.open(&format!("{address}/redirect"), SAME).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while browser.eval("document.title").await.unwrap() != "Next" {
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn new_tabs_replace_the_page() {
    let Some((browser, _)) = browser(IDLE_TIMEOUT) else { return };
    let address = serve().await;
    let (tabs, next) = (format!("{address}/tabs"), format!("http://{address}/next"));
    browser.open(&tabs, SAME).await.unwrap();
    let state = browser.click_at(5.0, 8.0, None).await.unwrap();
    assert_eq!((state.url, state.title.as_str()), (next.clone(), "Next"));
    for button in ["#send", "#open", "#late", "#detached"] {
        browser.open(&tabs, SAME).await.unwrap();
        let url = browser.click(button).await.unwrap().url;
        // A form adds its (empty) query.
        assert_eq!(url.trim_end_matches('?'), next, "{button}");
    }

    // What stays on the page still does.
    browser.open(&tabs, SAME).await.unwrap();
    for link in ["#kept", "#framed"] {
        assert_eq!(browser.click(link).await.unwrap().title, "Tabs", "{link}");
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while browser.eval("frames.inner.document.title").await.unwrap() != "Missing" {
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn stops_when_idle_and_starts_again() {
    let Some((browser, updates)) = browser(Duration::from_secs(2)) else { return };
    let start = browser.open("data:text/html,<title>a</title>", SAME).await.unwrap();
    assert_eq!((start.title.as_str(), start.width), ("a", 1280));
    // Using it postpones the shutdown.
    for _ in 0..5 {
        sleep(Duration::from_millis(600)).await;
        browser.eval("1").await.unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while browser.state().active {
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(browser.state().last_action, Some(BrowserAction::IdleClose));
    assert!(matches!(browser.eval("1").await, Err(BrowserError::NotOpen)));
    assert!(!updates.lock().unwrap().last().unwrap().active);
    assert!(browser.open("about:blank", SAME).await.unwrap().active);
}

const INTERACTIVE: &str = r##"data:text/html,<!doctype html><title>i</title>
<body style="margin:0;height:3000px"><script>log = []</script>
<form onsubmit="log.push('submit'); return false">
<input id="a" style="position:absolute;top:0;left:0;width:200px;height:40px">
<input id="b" style="position:absolute;top:50px;left:0;width:200px;height:40px"><button hidden></button></form>
<div id="box" style="position:absolute;top:100px;left:0;width:200px;height:100px"
 onclick="log.push('left')" oncontextmenu="log.push('right')"></div>
<div id="wide" style="position:absolute;top:210px;left:0;width:200px;height:50px;overflow:auto">
<div style="width:900px;height:10px"></div></div>
<script>addEventListener('keydown', (e) => { if (e.key == 'Escape') log.push(e.code) })</script>"##;

#[tokio::test]
async fn is_used_by_hand() {
    let Some((browser, updates)) = browser(IDLE_TIMEOUT) else { return };
    let page = INTERACTIVE.replace('\n', " ");
    browser.open(&page, size(800, 600)).await.unwrap();

    browser.click_at(50.0, 150.0, None).await.unwrap();
    let state = browser.click_at(50.0, 150.0, Some("right")).await.unwrap();
    assert_eq!((state.title.as_str(), state.last_action), ("i", Some(BrowserAction::Click)));
    assert_eq!(browser.eval("log.splice(0)").await.unwrap(), json!(["left", "right"]));
    for (x, y) in [(801.0, 5.0), (5.0, -1.0)] {
        let error = browser.click_at(x, y, None).await.unwrap_err();
        assert!(matches!(error, BrowserError::Invalid(_)), "{error}");
    }

    // Text and keys go where the focus is.
    browser.click_at(50.0, 20.0, None).await.unwrap();
    browser.send_key(None, Some("거북이x")).await.unwrap();
    browser.send_key(Some("Backspace"), None).await.unwrap();
    browser.send_key(Some("ArrowLeft"), None).await.unwrap();
    browser.send_key(Some("q"), None).await.unwrap();
    browser.send_key(Some("Tab"), None).await.unwrap();
    browser.send_key(Some("Enter"), Some("b c")).await.unwrap();
    let state = browser.send_key(Some("Escape"), None).await.unwrap();
    assert_eq!(state.last_action, Some(BrowserAction::Key));
    let values = browser.eval("[a.value, b.value, log.splice(0)]").await.unwrap();
    assert_eq!(values, json!(["거북q이", "b c", ["submit", "Escape"]]));

    let state = browser.scroll(400.0, 300.0, 0.0, 500.0).await.unwrap();
    assert_eq!(state.last_action, Some(BrowserAction::Scroll));
    browser.scroll(50.0, 100.0, 0.0, -450.0).await.unwrap();
    // The page is at 50 now, so this is over `#wide`.
    browser.scroll(50.0, 180.0, 70.0, 0.0).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while browser.eval("[scrollY, wide.scrollLeft]").await.unwrap() != json!([50, 70]) {
        assert!(
            Instant::now() < deadline,
            "{:?}",
            browser.eval("[scrollY, wide.scrollLeft]").await
        );
        sleep(Duration::from_millis(50)).await;
    }

    // Each of them is announced once.
    let count =
        |action| updates.lock().unwrap().iter().filter(|s| s.last_action == Some(action)).count();
    assert_eq!(count(BrowserAction::Click), 3);
    assert_eq!(count(BrowserAction::Key), 7);
    assert_eq!(count(BrowserAction::Scroll), 3);

    // A click that leads to a slow page waits for it.
    let address = serve().await;
    browser.open(&address, SAME).await.unwrap();
    let js = "far.style.top = '300px'; [far.offsetLeft + 5, 305]";
    let point = browser.eval(js).await.unwrap();
    let (x, y) = (point[0].as_f64().unwrap(), point[1].as_f64().unwrap());
    let state = browser.click_at(x, y, None).await.unwrap();
    assert_eq!((state.title.as_str(), state.loading), ("Next", false));
    browser.close().await;
}

#[tokio::test]
async fn streams_the_viewport() {
    let Some((browser, _)) = browser(IDLE_TIMEOUT) else { return };
    let mut frames = browser.frames();
    assert!(frames.borrow().is_none());
    let mut next = async |width| {
        let wait = frames.wait_for(|f| f.as_ref().is_some_and(|f| f.width == width));
        let frame = timeout(Duration::from_secs(5), wait).await.expect("frame in time");
        frame.unwrap().clone().unwrap()
    };
    // A page that never changes still shows up.
    browser.open("data:text/html,<body style='background:red'>a", size(400, 300)).await.unwrap();
    let frame = next(400).await;
    assert_eq!(frame.height, 300);
    assert!(frame.jpeg.starts_with(b"\xff\xd8"));

    browser.open("data:text/html,b", size(500, 200)).await.unwrap();
    assert_eq!(next(500).await.height, 200);
    // A new viewer gets the last one first.
    assert_eq!(browser.frames().borrow().as_ref().unwrap().width, 500);
    // Each repaint is another frame, as each one is acknowledged.
    for color in ["red", "blue", "green"] {
        frames.borrow_and_update();
        browser.eval(&format!("document.body.style.background = '{color}'")).await.unwrap();
        timeout(Duration::from_secs(5), frames.changed()).await.expect("frame in time").unwrap();
    }

    browser.close().await;
    assert!(browser.frames().borrow().is_none());
}
