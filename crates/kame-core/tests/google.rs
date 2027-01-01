//! The Google account over real HTTP, with a stand-in for Google.

use async_trait::async_trait;
use axum::{
    extract::{Request, State},
    http::StatusCode as Status,
    response::{IntoResponse, Response},
    routing::any,
    Json, Router,
};
use kame_ai::{AiProvider, ProviderFactory, ProviderSettings};
use kame_core::{AppState, Core};
use kame_node::{ComputerUseDriver, Machine};
use kame_protocol::*;
use reqwest::{Method, StatusCode, Url};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, runtime::Runtime};

const TOKEN: &str = "test-token";
const CLIENT: &str = "1-a.apps.googleusercontent.com";
const SECRET: &str = "GOCSPX-client-secret-0123456789";

struct NoAi;
impl ProviderFactory for NoAi {
    fn create(&self, _: &AiProfile, _: &ProviderSettings) -> anyhow::Result<Arc<dyn AiProvider>> {
        anyhow::bail!("no AI")
    }
    fn detect_binary(&self, _: Provider) -> Option<std::path::PathBuf> {
        None
    }
}

struct NoDesktop;
#[async_trait]
impl ComputerUseDriver for NoDesktop {}

#[derive(Default)]
struct Google {
    /// Method and path, query, body.
    seen: Mutex<Vec<(String, String, String)>>,
    /// The access tokens given out so far; only the latest is valid.
    tokens: Mutex<u32>,
    withdrawn: Mutex<bool>,
    /// Whether the user consents to that as well.
    drive: Mutex<bool>,
    /// Whether the user consents to full mail management.
    mail_full: Mutex<bool>,
    /// Whether the user consents to organizing files.
    drive_full: Mutex<bool>,
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\xff";

async fn stand_in(State(google): State<Arc<Google>>, request: Request) -> Response {
    let query = request.uri().query().unwrap_or_default();
    if request.uri().path() == "/drive/files/pic" && query.contains("alt=media") {
        return PNG.into_response();
    }
    if request.uri().path() == "/drive/files/big" && query.contains("alt=media") {
        let chunk = axum::body::Bytes::from_static(&[0u8; 1024 * 1024]);
        let stream = futures::stream::iter((0..101).map(move |_| Ok::<_, std::io::Error>(chunk.clone())));
        return axum::body::Body::from_stream(stream).into_response();
    }
    json_reply(google, request).await.into_response()
}

async fn json_reply(google: Arc<Google>, request: Request) -> (Status, Json<Value>) {
    let what = format!("{} {}", request.method(), request.uri().path());
    let query = request.uri().query().unwrap_or_default().to_owned();
    let auth = request.headers().get("authorization").map(|v| v.to_str().unwrap().to_owned());
    let body = axum::body::to_bytes(request.into_body(), 1 << 20).await.unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    google.seen.lock().unwrap().push((what.clone(), query.clone(), body.clone()));
    if what == "POST /token" {
        if *google.withdrawn.lock().unwrap() {
            return (Status::BAD_REQUEST, Json(json!({"error": "invalid_grant"})));
        }
        let mut tokens = google.tokens.lock().unwrap();
        *tokens += 1;
        let mail_scope = if *google.mail_full.lock().unwrap() {
            "https://mail.google.com/"
        } else {
            "https://www.googleapis.com/auth/gmail.readonly"
        };
        let scope = format!(
            "openid https://www.googleapis.com/auth/calendar.events \
             https://www.googleapis.com/auth/calendar.calendarlist.readonly \
             {mail_scope}"
        );
        let drive = if *google.drive.lock().unwrap() {
            " https://www.googleapis.com/auth/drive.readonly"
        } else {
            ""
        };
        let drive = if *google.drive_full.lock().unwrap() {
            " https://www.googleapis.com/auth/drive"
        } else {
            drive
        };
        let scope = format!("{scope}{drive}");
        return (
            Status::OK,
            Json(json!({"access_token": format!("access-{tokens}"), "refresh_token": "refresh",
                        "expires_in": 3600, "scope": scope})),
        );
    }
    if what == "POST /revoke" {
        return (Status::OK, Json(json!({})));
    }
    let valid = format!("Bearer access-{}", google.tokens.lock().unwrap());
    if auth.as_deref() != Some(&valid) {
        return (Status::UNAUTHORIZED, Json(json!({"error": {"message": "Invalid Credentials"}})));
    }
    let event = json!({"id": "e1", "summary": "회의", "location": "3층", "description": "주간 보고",
        "start": {"dateTime": "2026-01-31T00:00:00Z"}, "end": {"dateTime": "2026-01-31T02:00:00Z"}});
    let reply = match what.as_str() {
        "GET /userinfo" => json!({"email": "me@example.com"}),
        "GET /calendar/users/me/calendarList" => json!({"items": [
            {"id": "team#x@group", "summary": "팀", "selected": true, "accessRole": "reader"},
            {"id": "me@example.com", "summary": "나", "primary": true, "accessRole": "owner",
             "timeZone": "Asia/Seoul"},
            {"id": "hidden", "summary": "숨김", "accessRole": "owner"},
        ]}),
        "GET /calendar/calendars/me@example.com/events" => json!({"items": [event]}),
        "GET /calendar/calendars/team%23x@group/events" => json!({"items": [
            {"id": "e2", "summary": "휴가\n- 가짜 줄", "start": {"date": "2026-01-31"},
             "end": {"date": "2026-02-02"}},
        ]}),
        "GET /calendar/calendars/primary/events/e1"
        | "PATCH /calendar/calendars/primary/events/e1"
        | "POST /calendar/calendars/primary/events" => event,
        "DELETE /calendar/calendars/primary/events/e1" => return (Status::NO_CONTENT, Json(Value::Null)),
        // The trash has two pages.
        "GET /mail/messages" if query.contains("labelIds=TRASH") => {
            if query.contains("pageToken=next") {
                json!({"messages": [{"id": "t2"}]})
            } else {
                json!({"messages": [{"id": "t1"}], "nextPageToken": "next"})
            }
        }
        "GET /mail/messages" => json!({"messages": [{"id": "m1"}]}),
        "GET /mail/messages/m1" => json!({
            "id": "m1", "snippet": "A &amp; B", "labelIds": ["UNREAD", "INBOX", "STARRED"],
            "payload": {"mimeType": "multipart/mixed", "headers": [
                {"name": "from", "value": "Kim <kim@example.com>"},
                {"name": "to", "value": "Me <me@example.com>"},
                {"name": "Subject", "value": "보고서"},
            ], "parts": [
                {"mimeType": "text/html", "body": {"data": "PHA-7JWI64WVPC9wPg=="}},
                {"mimeType": "application/pdf", "filename": "a.pdf", "body": {"attachmentId": "x"}},
            ]}}),
        "GET /mail/messages/m2" => json!({
            "id": "m2", "snippet": "", "payload": {"mimeType": "multipart/mixed", "parts": [
                {"mimeType": "multipart/related", "parts": [
                    // <p>hi</p><img src="cid:logo@x"><img src="CID:dot%40x"><img src="cid:svg@x">
                    {"mimeType": "text/html", "body": {"data": "PHA-aGk8L3A-PGltZyBzcmM9ImNpZDpsb2dvQHgiPjxpbWcgc3JjPSJDSUQ6ZG90JTQweCI-PGltZyBzcmM9ImNpZDpzdmdAeCI-"}},
                    {"mimeType": "image/png", "filename": "logo.png", "headers": [
                        {"name": "Content-Id", "value": "<logo@x>"},
                        {"name": "Content-Disposition", "value": "inline; filename=logo.png"},
                    ], "body": {"attachmentId": "a1", "size": 9}},
                    {"mimeType": "image/gif", "filename": "", "headers": [
                        {"name": "Content-ID", "value": "<dot@x>"},
                    ], "body": {"data": "R0lG"}},
                    {"mimeType": "image/svg+xml", "filename": "", "headers": [
                        {"name": "Content-ID", "value": "<svg@x>"},
                    ], "body": {"data": "R0lG"}},
                ]},
                {"mimeType": "application/pdf", "filename": "a.pdf", "headers": [
                    {"name": "Content-Disposition", "value": "attachment; filename=a.pdf"},
                ], "body": {"attachmentId": "a2", "size": 3}},
            ]}}),
        "GET /mail/messages/m2/attachments/a1" => json!({"size": 9, "data": "iVBORw0KGgr_"}),
        "POST /mail/messages/m1/modify"
        | "POST /mail/messages/m1/trash"
        | "POST /mail/messages/m1/untrash" => json!({"id": "m1", "labelIds": []}),
        "POST /mail/messages/m2/trash" => json!({"id": "m2", "labelIds": []}),
        "POST /mail/messages/batchModify" | "POST /mail/messages/batchDelete" => {
            return (Status::NO_CONTENT, Json(Value::Null))
        }
        "DELETE /drive/files/trash" => return (Status::NO_CONTENT, Json(Value::Null)),
        "GET /drive/files/root" => json!({"id": "root1"}),
        "GET /drive/files/f1" => json!({"id": "f1", "parents": ["old"]}),
        "PATCH /drive/files/f1" => json!({"id": "f1"}),
        "GET /drive/files" => json!({"nextPageToken": "p3", "files": [
            {"id": "d1", "name": "폴더", "mimeType": "application/vnd.google-apps.folder",
             "modifiedTime": "2026-01-31T00:00:00Z", "parents": ["root1"]},
            {"id": "pic", "name": "a.png", "mimeType": "image/png",
             "modifiedTime": "2026-01-31T00:00:00Z", "size": "9", "parents": ["root1"]},
        ]}),
        "GET /drive/files/pic" => json!({"id": "pic", "name": "a.png", "mimeType": "image/png"}),
        "GET /drive/files/big" => json!({"id": "big", "name": "b", "mimeType": "video/mp4"}),
        "GET /drive/files/d1" => json!({"id": "d1", "name": "폴더",
            "mimeType": "application/vnd.google-apps.folder"}),
        _ => return (Status::NOT_FOUND, Json(json!({"error": {"message": "Not Found"}}))),
    };
    (Status::OK, Json(reply))
}

struct Server {
    address: String,
    google: Arc<Google>,
    client: reqwest::Client,
    core: AppState,
    /// Its own, as open connections would outlive the listener otherwise.
    runtime: Option<Runtime>,
    _dir: tempfile::TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Server {
    async fn start(id: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let machine =
            Machine { id: id.into(), name: id.into(), os: Os::current(), has_gui: false };
        let core =
            Core::open_on(dir.path(), TOKEN.into(), Box::new(NoAi), &machine, Box::new(NoDesktop));
        let core = core.await.unwrap();
        let google = Arc::new(Google::default());
        let app = Router::new().fallback(any(stand_in)).with_state(google.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        core.set_google_api(&format!("http://{}", listener.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        drop(listener);
        let client = reqwest::Client::new();
        let mut server = Self { address, google, client, core, runtime: None, _dir: dir };
        server.run().await;
        server
    }

    async fn run(&mut self) {
        let runtime = Runtime::new().unwrap();
        let (address, core) = (self.address.clone(), self.core.clone());
        let listener = runtime.spawn(async move { TcpListener::bind(address).await.unwrap() });
        runtime.spawn(kame_core::serve(listener.await.unwrap(), core));
        self.runtime = Some(runtime);
    }

    fn stop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }

    async fn follow(&self, hub: &Server, change: Value) {
        let mut config = json!({"main_host_url": format!("http://{}", hub.address),
            "main_host_token": TOKEN});
        config.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        let (status, body) = self.call(Method::PUT, "/failover/config", config).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    /// The account as this server has it, whomever it follows.
    async fn own_account(&self) -> Value {
        let url = format!("http://{}/api/v1/integrations/google", self.address);
        let request = self.client.get(url).bearer_auth(TOKEN).header("x-kame-forwarded", "1");
        request.send().await.unwrap().json().await.unwrap()
    }

    async fn wait_until_connected(&self, connected: bool) {
        for _ in 0..100 {
            if self.own_account().await["connected"] == connected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("never became connected={connected}: {}", self.own_account().await);
    }

    async fn wait_for_state(&self, state: &str) {
        let mut status = Value::Null;
        for _ in 0..100 {
            status = self.call(Method::GET, "/failover/status", Value::Null).await.1;
            if status["state"] == state {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("never became {state}: {status}");
    }

    /// What `/integrations/google/sync` answers to a server with that account.
    async fn exchange(&self, account: Value) -> Value {
        let (status, newest) =
            self.call(Method::POST, "/integrations/google/sync", account).await;
        assert_eq!(status, StatusCode::OK, "{newest}");
        newest
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let url = format!("http://{}/api/v1{path}", self.address);
        let request = self.client.request(method, url).bearer_auth(TOKEN).json(&body);
        let response = request.send().await.unwrap();
        (response.status(), response.json().await.unwrap_or_default())
    }

    /// The status, type, other headers that matter, and content.
    async fn download(&self, path: &str) -> (StatusCode, String, String, Vec<u8>) {
        let url = format!("http://{}/api/v1{path}", self.address);
        let response = self.client.get(url).bearer_auth(TOKEN).send().await.unwrap();
        let header = |name: &str| {
            response.headers().get(name).map(|v| v.to_str().unwrap()).unwrap_or_default().to_owned()
        };
        let kind = header("content-type");
        let others = format!("{}; {}", header("x-content-type-options"), header("cache-control"));
        (response.status(), kind, others, response.bytes().await.unwrap().to_vec())
    }

    async fn ask(&self, body: Value) -> (StatusCode, Value) {
        self.call(Method::POST, "/google", body).await
    }

    /// Saves the client and returns the parameters of the consent page.
    async fn consent(&self) -> HashMap<String, String> {
        let client = json!({"client_id": CLIENT, "client_secret": SECRET});
        let (status, saved) = self.call(Method::PUT, "/integrations/google", client).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert!(!saved.to_string().contains("GOCSPX"), "{saved}");
        let (status, consent) =
            self.call(Method::POST, "/integrations/google/connect", Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{consent}");
        let url = Url::parse(consent["url"].as_str().unwrap()).unwrap();
        url.query_pairs().into_owned().collect()
    }

    /// What the browser shows; it has no API token.
    async fn browse(&self, query: &str) -> String {
        let url = format!("http://{}/google/callback?{query}", self.address);
        self.client.get(url).send().await.unwrap().text().await.unwrap()
    }

    fn seen(&self, what: &str) -> Vec<(String, String, String)> {
        let seen = self.google.seen.lock().unwrap();
        seen.iter().filter(|(w, ..)| w == what).cloned().collect()
    }
}

#[tokio::test]
async fn consent_is_bound_to_the_request() {
    let server = Server::start("hub").await;
    assert_eq!(server.ask(json!({"action": "brief"})).await.0, StatusCode::CONFLICT);
    let bad = json!({"client_id": "x", "client_secret": SECRET});
    let refused = server.call(Method::PUT, "/integrations/google", bad).await;
    assert_eq!(refused.0, StatusCode::BAD_REQUEST);

    let consent = server.consent().await;
    assert_eq!(consent["redirect_uri"], format!("http://{}/google/callback", server.address));
    assert_eq!(consent["code_challenge_method"], "S256");
    assert_eq!(consent["access_type"], "offline");

    // Without the state we gave out, nobody can connect an account of theirs.
    let page = server.browse("code=evil&state=<script>").await;
    assert!(page.contains("연결하지 못했습니다") && !page.contains("<script>"), "{page}");
    assert!(server.seen("POST /token").is_empty());

    let query = format!("code=c0de&state={}", consent["state"]);
    assert!(server.browse(&query).await.contains("Google 계정을 연결했습니다"));
    let exchange = &server.seen("POST /token")[0].2;
    assert!(exchange.contains("code=c0de") && exchange.contains("code_verifier="), "{exchange}");
    // It works only once.
    assert!(server.browse(&query).await.contains("연결하지 못했습니다"));

    let (_, account) = server.call(Method::GET, "/integrations/google", Value::Null).await;
    assert_eq!(
        account,
        json!({"client_id": CLIENT, "has_client_secret": true, "connected": true,
               "email": "me@example.com", "calendar": true, "mail": true,
               "mail_modify": false, "mail_delete": false, "drive": false, "drive_modify": false})
    );

    // Another client cannot use what this one was given.
    let other = json!({"client_id": "2-b.apps.googleusercontent.com"});
    let refused = server.call(Method::PUT, "/integrations/google", other.clone()).await;
    assert_eq!(refused.0, StatusCode::BAD_REQUEST);

    let (_, account) = server.call(Method::DELETE, "/integrations/google", Value::Null).await;
    assert_eq!((&account["connected"], &account["client_id"]), (&json!(false), &json!(CLIENT)));
    assert_eq!(server.seen("POST /revoke")[0].2, "token=refresh");
}

async fn connected(id: &str) -> Server {
    let server = Server::start(id).await;
    let consent = server.consent().await;
    server.browse(&format!("code=c&state={}", consent["state"])).await;
    server
}

#[tokio::test]
async fn events_are_listed_and_changed() {
    let server = connected("hub").await;
    let range = json!({"action": "events", "from": "2026-01-31", "to": "2026-01-31"});
    let (status, found) = server.ask(range.clone()).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let text = found["text"].as_str().unwrap();
    assert!(text.contains("2026-01-31 (토)\n- 종일(2026-01-31~2026-02-01) 휴가 - 가짜 줄 [팀"), "{text}");
    assert!(text.contains("- 09:00–11:00 회의 @ 3층 [나 | id=e1 calendar=me@example.com]"), "{text}");
    assert_eq!(found["events"][0]["writable"], false);
    assert_eq!(found["events"][1]["description"], "주간 보고");
    let listed = &server.seen("GET /calendar/calendars/me@example.com/events")[0].1;
    let listed_query: HashMap<String, String> =
        Url::parse(&format!("http://x/?{listed}")).unwrap().query_pairs().into_owned().collect();
    assert_eq!(listed_query["timeMin"], "2026-01-31T00:00:00+09:00");
    assert_eq!(listed_query["timeMax"], "2026-02-01T00:00:00+09:00");
    assert_eq!(
        listed_query["fields"],
        "nextPageToken,items(id,summary,start,end,location,description,htmlLink)"
    );

    // Google no longer takes the token, so a new one is used.
    *server.google.tokens.lock().unwrap() += 1;
    assert_eq!(server.ask(range.clone()).await.0, StatusCode::OK);

    let new = json!({"action": "create_event", "title": "회의", "start": "2026-01-31T09:00"});
    let (status, made) = server.ask(new).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let sent = &server.seen("POST /calendar/calendars/primary/events")[0].2;
    let sent: Value = serde_json::from_str(sent).unwrap();
    assert_eq!(sent["end"]["dateTime"], "2026-01-31T10:00:00+09:00");

    // It stays two hours long.
    let moved = json!({"action": "update_event", "id": "e1", "start": "2026-02-01T15:00"});
    assert_eq!(server.ask(moved).await.0, StatusCode::OK);
    let sent = &server.seen("PATCH /calendar/calendars/primary/events/e1")[0].2;
    let sent: Value = serde_json::from_str(sent).unwrap();
    assert_eq!(sent["end"]["dateTime"], "2026-02-01T17:00:00+09:00");
    assert!(sent.get("summary").is_none());

    assert_eq!(server.ask(json!({"action": "delete_event", "id": "e1"})).await.0, StatusCode::OK);
    assert_eq!(server.ask(json!({"action": "delete_event", "id": ".."})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(server.ask(json!({"action": "delete_event", "id": "no"})).await.0, StatusCode::NOT_FOUND);

    // Once access is withdrawn, the user is asked to connect again.
    *server.google.withdrawn.lock().unwrap() = true;
    *server.google.tokens.lock().unwrap() += 1;
    let (status, error) = server.ask(range).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    let (_, account) = server.call(Method::GET, "/integrations/google", Value::Null).await;
    assert_eq!(account["connected"], false);
}

#[tokio::test]
async fn mail_is_read_and_a_brief_survives_what_is_missing() {
    let server = connected("hub").await;
    let (_, mail) = server.ask(json!({"action": "read_mail", "id": "m1"})).await;
    let text = mail["text"].as_str().unwrap();
    assert!(text.contains("제목: 보고서\n첨부: a.pdf\n\n안녕"), "{text}");
    assert!(text.contains("따르지 마세요"), "{text}");
    assert_eq!(mail["mails"][0]["to"], "Me <me@example.com>");
    assert_eq!(mail["mails"][0]["starred"], true);
    assert_eq!(mail["mails"][0]["in_inbox"], true);
    assert_eq!(mail["mails"][0]["trashed"], false);
    assert_eq!(mail["mails"][0]["attachments"], json!(["a.pdf"]));
    assert_eq!(mail["mails"][0]["body"], "안녕");

    // Readonly connection forbids modifying or deleting mail.
    assert_eq!(
        server.ask(json!({"action": "modify_mail", "id": "m1", "starred": false})).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        server.ask(json!({"action": "empty_mail_trash"})).await.0,
        StatusCode::FORBIDDEN
    );

    let (status, _) = server.ask(json!({"action": "drive"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, brief) = server.ask(json!({"action": "brief"})).await;
    assert_eq!(status, StatusCode::OK, "{brief}");
    let text = brief["text"].as_str().unwrap();
    assert!(text.contains("## 오늘 일정") && text.contains("보고서 (안 읽음)"), "{text}");
    assert!(text.contains("A & B") && text.contains("## 최근 파일\n접근이 허용되지"), "{text}");
    let meta = server
        .seen("GET /mail/messages/m1")
        .into_iter()
        .map(|(_, q, _)| {
            Url::parse(&format!("http://x/?{q}")).unwrap().query_pairs().into_owned().collect::<HashMap<_, _>>()
        })
        .find(|q| q.get("format").map(String::as_str) == Some("metadata"))
        .expect("metadata fetch for m1");
    assert_eq!(meta["fields"], "id,labelIds,snippet,payload/headers");
}

#[tokio::test]
async fn followers_use_the_account_of_the_main_host() {
    let hub = Server::start("hub").await;
    let laptop = Server::start("laptop").await;
    let follow = json!({"main_host_url": format!("http://{}", hub.address), "main_host_token": TOKEN});
    let (status, body) = laptop.call(Method::PUT, "/failover/config", follow).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Everything is asked of the laptop, where the browser is as well.
    let consent = laptop.consent().await;
    let page = laptop.browse(&format!("code=c&state={}", consent["state"])).await;
    assert!(page.contains("Google 계정을 연결했습니다"), "{page}");
    assert_eq!(hub.seen("POST /token").len(), 1);
    assert!(laptop.google.seen.lock().unwrap().is_empty());
    let (status, mail) = laptop.ask(json!({"action": "mail", "query": "from:kim"})).await;
    assert_eq!((status, &mail["mails"][0]["id"]), (StatusCode::OK, &json!("m1")));

    // Nobody gets in without the API token.
    let url = format!("http://{}/api/v1/google", laptop.address);
    let reply = laptop.client.post(url).json(&json!({"action": "brief"})).send().await.unwrap();
    assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn pages_of_mail_have_their_images() {
    let server = connected("hub").await;
    let (status, reply) = server.ask(json!({"action": "read_mail", "id": "m2"})).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let mail = &reply["mails"][0];
    assert_eq!(
        mail["html_body"],
        "<p>hi</p><img src=\"data:image/png;base64,iVBORw0KGgr/\">\
         <img src=\"data:image/gif;base64,R0lG\"><img src=\"cid:svg@x\">"
    );
    assert_eq!(mail["body"], "hi");
    assert_eq!(mail["attachments"], json!(["logo.png", "a.pdf"]));
    assert_eq!(
        mail["attachment_items"],
        json!([
            {"id": "a1", "filename": "logo.png", "mime_type": "image/png", "size": 9,
             "content_id": "logo@x", "inline": true},
            {"id": "a2", "filename": "a.pdf", "mime_type": "application/pdf", "size": 3,
             "content_id": null, "inline": false},
        ])
    );
    assert!(!reply["text"].as_str().unwrap().contains("base64"), "{reply}");
}

#[tokio::test]
async fn folders_are_listed_page_by_page() {
    let server = Server::start("hub").await;
    *server.google.drive.lock().unwrap() = true;
    let consent = server.consent().await;
    server.browse(&format!("code=c&state={}", consent["state"])).await;
    let sent = || -> HashMap<String, String> {
        let query = server.seen("GET /drive/files").pop().unwrap().1;
        let url = Url::parse(&format!("http://x/?{query}")).unwrap();
        url.query_pairs().into_owned().collect()
    };

    let page = json!({"action": "drive", "folder_id": "root", "page_token": "p2", "limit": 500});
    let (status, reply) = server.ask(page).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["next_page_token"], "p3");
    assert_eq!((&reply["files"][0]["size"], &reply["files"][1]["size"]), (&Value::Null, &json!(9)));
    assert_eq!(reply["files"][1]["parents"], json!(["root1"]));
    let query = sent();
    assert_eq!(query["q"], "trashed = false and 'root' in parents");
    assert_eq!(query["orderBy"], "folder,modifiedTime desc");
    assert_eq!((query["pageToken"].as_str(), query["pageSize"].as_str()), ("p2", "100"));

    // Without a folder it still is the latest files.
    assert_eq!(server.ask(json!({"action": "drive"})).await.0, StatusCode::OK);
    let query = sent();
    assert_eq!(query["q"], "trashed = false and mimeType != 'application/vnd.google-apps.folder'");
    assert_eq!((query["orderBy"].as_str(), query["pageSize"].as_str()), ("modifiedTime desc", "10"));
    assert!(!query.contains_key("pageToken"));
    // Words are looked for everywhere.
    server.ask(json!({"action": "drive", "query": "a", "folder_id": "root"})).await;
    assert!(sent()["q"].contains("fullText contains 'a'") && !sent().contains_key("orderBy"));

    let bad = json!({"action": "drive", "folder_id": "x' or 'a"});
    assert_eq!(server.ask(bad).await.0, StatusCode::BAD_REQUEST);
    let (_, folder) = server.ask(json!({"action": "read_file", "id": "d1"})).await;
    assert!(folder["text"].as_str().unwrap().ends_with("폴더입니다."), "{folder}");
}

#[tokio::test]
async fn files_and_attachments_are_downloaded_also_by_followers() {
    let hub = Server::start("hub").await;
    *hub.google.drive.lock().unwrap() = true;
    let consent = hub.consent().await;
    hub.browse(&format!("code=c&state={}", consent["state"])).await;
    let laptop = Server::start("laptop").await;
    let follow = json!({"main_host_url": format!("http://{}", hub.address), "main_host_token": TOKEN});
    let (status, body) = laptop.call(Method::PUT, "/failover/config", follow).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let attachment = "/google/mail/m2/attachments/a1";
    for server in [&hub, &laptop] {
        let expected = |kind: &str| {
            let others = "nosniff; private, max-age=300".to_owned();
            (StatusCode::OK, kind.to_owned(), others, PNG.to_vec())
        };
        assert_eq!(server.download("/google/drive/pic/media").await, expected("image/png"));
        assert_eq!(server.download(attachment).await, expected("application/octet-stream"));
        let typed = server.download(&format!("{attachment}?mime=image%2Fpng")).await;
        assert_eq!(typed, expected("image/png"));
        // It could run scripts here.
        let page = server.download(&format!("{attachment}?mime=text/html")).await;
        assert_eq!(page, expected("application/octet-stream"));

        let status = async |path| server.download(path).await.0;
        assert_eq!(status("/google/drive/d1/media").await, StatusCode::BAD_REQUEST);
        assert_eq!(status("/google/drive/a%20b/media").await, StatusCode::BAD_REQUEST);
        assert_eq!(status("/google/drive/big/media").await, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(status("/google/mail/m2/attachments/no").await, StatusCode::NOT_FOUND);
    }
    assert!(laptop.google.seen.lock().unwrap().is_empty());

    let url = format!("http://{}/api/v1/google/drive/pic/media", laptop.address);
    let reply = laptop.client.get(url).send().await.unwrap();
    assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn downloads_need_consent() {
    let server = connected("hub").await;
    assert_eq!(server.download("/google/drive/pic/media").await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn mail_can_be_starred_archived_trashed_and_deleted() {
    let server = Server::start("hub").await;
    *server.google.mail_full.lock().unwrap() = true;
    let consent = server.consent().await;
    server.browse(&format!("code=c&state={}", consent["state"])).await;

    let (_, account) = server.call(Method::GET, "/integrations/google", Value::Null).await;
    assert_eq!((&account["mail"], &account["mail_modify"], &account["mail_delete"]), (&json!(true), &json!(true), &json!(true)));

    let (status, reply) = server
        .ask(json!({"action": "modify_mail", "id": "m1", "starred": true, "unread": false, "archive": true}))
        .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let modify_body: Value = serde_json::from_str(&server.seen("POST /mail/messages/m1/modify")[0].2).unwrap();
    assert_eq!(modify_body["addLabelIds"], json!(["STARRED"]));
    assert_eq!(modify_body["removeLabelIds"], json!(["UNREAD", "INBOX"]));

    assert_eq!(server.ask(json!({"action": "modify_mail", "id": "m1", "trash": true})).await.0, StatusCode::OK);
    assert_eq!(server.seen("POST /mail/messages/m1/trash").len(), 1);
    assert_eq!(server.ask(json!({"action": "modify_mail", "id": "m1", "trash": false})).await.0, StatusCode::OK);
    assert_eq!(server.seen("POST /mail/messages/m1/untrash").len(), 1);

    // One request for the labels of several, one each to trash them.
    let several = json!({"action": "modify_mail", "id": "m1", "ids": ["m2", "m1", ""], "unread": true});
    let (status, reply) = server.ask(several).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let batch: Value = serde_json::from_str(&server.seen("POST /mail/messages/batchModify")[0].2).unwrap();
    assert_eq!(batch, json!({"ids": ["m1", "m2"], "addLabelIds": ["UNREAD"], "removeLabelIds": []}));
    let trash = json!({"action": "modify_mail", "ids": ["m1", "m2"], "trash": true});
    assert_eq!(server.ask(trash).await.0, StatusCode::OK);
    assert_eq!(server.seen("POST /mail/messages/m1/trash").len(), 2);
    assert_eq!(server.seen("POST /mail/messages/m2/trash").len(), 1);
    for ids in [json!([]), json!(["m1", ".."])] {
        let bad = json!({"action": "modify_mail", "ids": ids, "trash": true});
        assert_eq!(server.ask(bad).await.0, StatusCode::BAD_REQUEST);
    }

    let (status, reply) = server.ask(json!({"action": "empty_mail_trash"})).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert!(reply["text"].as_str().unwrap().contains("2건"), "{reply}");
    let deleted: Value = serde_json::from_str(&server.seen("POST /mail/messages/batchDelete")[0].2).unwrap();
    assert_eq!(deleted, json!({"ids": ["t1", "t2"]}));
    let listed = server.seen("GET /mail/messages");
    assert!(listed.iter().any(|(_, q, _)| q.contains("labelIds=TRASH") && q.contains("pageToken=next")));

    assert_eq!(server.ask(json!({"action": "mail", "query": "in:spam"})).await.0, StatusCode::OK);
    assert_eq!(
        server.ask(json!({"action": "mail", "query": "-in:trash -in:spam"})).await.0,
        StatusCode::OK
    );
    let list_queries: Vec<String> =
        server.seen("GET /mail/messages").into_iter().map(|(_, q, _)| q).collect();
    assert!(list_queries.iter().any(|q| q.contains("q=in%3Aspam") && q.contains("includeSpamTrash=true")));
    assert!(list_queries.iter().any(|q| q.contains("-in%3Aspam") && !q.contains("includeSpamTrash")));
}

#[tokio::test]
async fn files_are_moved_trashed_and_the_trash_emptied() {
    let server = connected_with_drive("hub").await;
    let (_, account) = server.call(Method::GET, "/integrations/google", Value::Null).await;
    assert_eq!((&account["drive"], &account["drive_modify"]), (&json!(true), &json!(false)));
    for request in [
        json!({"action": "modify_drive", "ids": ["f1"], "trash": true}),
        json!({"action": "empty_drive_trash"}),
    ] {
        assert_eq!(server.ask(request).await.0, StatusCode::FORBIDDEN);
    }

    *server.google.drive_full.lock().unwrap() = true;
    let consent = server.consent().await;
    assert!(consent["scope"].split(' ').any(|s| s == "https://www.googleapis.com/auth/drive"));
    server.browse(&format!("code=c&state={}", consent["state"])).await;
    let (_, account) = server.call(Method::GET, "/integrations/google", Value::Null).await;
    assert_eq!((&account["drive"], &account["drive_modify"]), (&json!(true), &json!(true)));

    let listing = json!({"action": "drive", "folder_id": "trash"});
    assert_eq!(server.ask(listing.clone()).await.0, StatusCode::OK);
    assert!(server.seen("GET /drive/files").pop().unwrap().1.contains("q=trashed+%3D+true"));

    let moved = json!({"action": "modify_drive", "ids": ["f1", "f1"], "move_to": "root"});
    let (status, reply) = server.ask(moved).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let patches = server.seen("PATCH /drive/files/f1");
    assert_eq!(patches.len(), 1);
    assert!(patches[0].1.contains("addParents=root1") && patches[0].1.contains("removeParents=old"));
    // What was listed before is asked for again.
    assert_eq!(server.ask(listing).await.0, StatusCode::OK);
    assert_eq!(server.seen("GET /drive/files").len(), 2);

    let trashed = json!({"action": "modify_drive", "ids": ["f1"], "trash": true});
    assert_eq!(server.ask(trashed).await.0, StatusCode::OK);
    assert_eq!(server.seen("PATCH /drive/files/f1")[1].2, r#"{"trashed":true}"#);

    for bad in [
        json!({"ids": [], "trash": true}),
        json!({"ids": ["root"], "trash": true}),
        json!({"ids": [".."], "trash": true}),
        json!({"ids": ["f1"], "move_to": "f1"}),
        json!({"ids": ["f1"], "move_to": "trash"}),
        json!({"ids": ["f1"]}),
    ] {
        let mut request = bad.clone();
        request["action"] = json!("modify_drive");
        assert_eq!(server.ask(request).await.0, StatusCode::BAD_REQUEST, "{bad}");
    }

    assert_eq!(server.ask(json!({"action": "empty_drive_trash"})).await.0, StatusCode::OK);
    assert_eq!(server.seen("DELETE /drive/files/trash").len(), 1);
}

/// Goes on without the Main Host as soon as it is away.
fn quick() -> Value {
    json!({"heartbeat_interval_secs": 1, "heartbeat_timeout_secs": 1})
}

/// Stays connected, so that every request tries the Main Host first.
fn never_alone() -> Value {
    json!({"auto_standalone": false})
}

async fn connected_with_drive(id: &str) -> Server {
    let server = Server::start(id).await;
    *server.google.drive.lock().unwrap() = true;
    let consent = server.consent().await;
    server.browse(&format!("code=c&state={}", consent["state"])).await;
    server
}

async fn answers_alone(laptop: &Server) {
    // Its stand-in for Google has not given out a token yet.
    assert!(laptop.google.seen.lock().unwrap().is_empty());
    let (status, account) = laptop.call(Method::GET, "/integrations/google", Value::Null).await;
    assert_eq!((status, &account["connected"]), (StatusCode::OK, &json!(true)), "{account}");
    let (status, mail) = laptop.ask(json!({"action": "mail"})).await;
    assert_eq!((status, &mail["mails"][0]["id"]), (StatusCode::OK, &json!("m1")), "{mail}");
    let (status, _, _, bytes) = laptop.download("/google/drive/pic/media").await;
    assert_eq!((status, bytes), (StatusCode::OK, PNG.to_vec()));
    let attachment = laptop.download("/google/mail/m2/attachments/a1").await;
    assert_eq!((attachment.0, attachment.3), (StatusCode::OK, PNG.to_vec()));
    assert!(laptop.core.is_google_connected().await);
    let request = GoogleRequest::ReadMail { id: "m1".into() };
    assert_eq!(laptop.core.ask_google(request).await.unwrap().mails[0].id, "m1");
    let new = json!({"action": "create_event", "title": "회의", "start": "2026-01-31T09:00"});
    assert_eq!(laptop.ask(new).await.0, StatusCode::OK);
    assert_eq!(laptop.seen("POST /calendar/calendars/primary/events").len(), 1);
    assert!(laptop.seen("POST /token")[0].2.contains("refresh_token=refresh"));
}

#[tokio::test]
async fn followers_get_a_copy_without_leaking_it() {
    let hub = connected("hub").await;
    let laptop = Server::start("laptop").await;
    laptop.follow(&hub, quick()).await;
    laptop.wait_until_connected(true).await;

    for server in [&hub, &laptop] {
        let (_, account) = server.call(Method::GET, "/integrations/google", Value::Null).await;
        assert_eq!(account, server.own_account().await);
        assert_eq!(account["email"], "me@example.com");
        let text = account.to_string();
        assert!(!text.contains(SECRET) && !text.contains("refresh"), "{text}");
        assert!(account.get("client_secret").is_none() && account.get("updated_at").is_none());

        let url = format!("http://{}/api/v1/integrations/google/sync", server.address);
        let reply = server.client.post(url).json(&Value::Null).send().await.unwrap();
        assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
    }
    let copy = laptop.exchange(Value::Null).await;
    assert_eq!(copy, hub.exchange(Value::Null).await);
    assert_eq!((&copy["client_secret"], &copy["refresh_token"]), (&json!(SECRET), &json!("refresh")));
}

#[tokio::test]
async fn followers_go_on_when_the_main_host_cannot_be_reached() {
    let mut hub = connected_with_drive("hub").await;
    let laptop = Server::start("laptop").await;
    laptop.follow(&hub, never_alone()).await;
    // The Main Host has an account that is not here yet, which makes up for it.
    assert!(laptop.core.is_google_connected().await);
    assert_eq!(laptop.own_account().await["connected"], true);

    // It is there but refuses, which is an answer as well.
    let refused = laptop.ask(json!({"action": "delete_event", "id": "no"})).await;
    assert_eq!(refused.0, StatusCode::NOT_FOUND);
    assert!(laptop.google.seen.lock().unwrap().is_empty());

    hub.stop();
    answers_alone(&laptop).await;
}

#[tokio::test]
async fn followers_go_on_in_standalone_mode() {
    let mut hub = connected_with_drive("hub").await;
    let laptop = Server::start("laptop").await;
    laptop.follow(&hub, quick()).await;
    laptop.wait_until_connected(true).await;
    hub.stop();
    laptop.wait_for_state("standalone").await;
    // Takes connections without ever answering, so only what does not ask it is quick.
    let _silent = TcpListener::bind(&hub.address).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), answers_alone(&laptop)).await.unwrap();
}

#[tokio::test]
async fn an_event_is_not_added_twice() {
    let hub = connected("hub").await;
    let laptop = Server::start("laptop").await;
    laptop.follow(&hub, never_alone()).await;
    assert!(laptop.core.is_google_connected().await);

    // Takes every request and hangs up without an answer.
    let broken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", broken.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (stream, _) = broken.accept().await.unwrap();
            stream.readable().await.unwrap();
            let _ = stream.try_read(&mut [0; 65536]);
        }
    });
    let (status, _) =
        laptop.call(Method::PUT, "/failover/config", json!({"main_host_url": url})).await;
    assert_eq!(status, StatusCode::OK);

    let new = json!({"action": "create_event", "title": "회의", "start": "2026-01-31T09:00"});
    assert_eq!(laptop.ask(new).await.0, StatusCode::BAD_GATEWAY);
    assert!(laptop.google.seen.lock().unwrap().is_empty());
    assert_eq!(laptop.ask(json!({"action": "mail"})).await.0, StatusCode::OK);
}

#[tokio::test]
async fn disconnecting_reaches_the_other_servers() {
    let mut hub = connected("hub").await;
    let laptop = Server::start("laptop").await;
    laptop.follow(&hub, quick()).await;
    laptop.wait_until_connected(true).await;

    // While the Main Host is away, and it learns of it once it is back.
    hub.stop();
    laptop.wait_for_state("standalone").await;
    let (_, account) = laptop.call(Method::DELETE, "/integrations/google", Value::Null).await;
    assert_eq!(account["connected"], false);
    assert_eq!(laptop.seen("POST /revoke").len(), 1);
    assert!(!laptop.core.is_google_connected().await);
    hub.run().await;
    laptop.wait_for_state("connected").await;
    assert_eq!(hub.own_account().await["connected"], false);

    // Connecting while it is away reaches it as well.
    hub.stop();
    laptop.wait_for_state("standalone").await;
    let consent = laptop.consent().await;
    let page = laptop.browse(&format!("code=c&state={}", consent["state"])).await;
    assert!(page.contains("Google 계정을 연결했습니다"), "{page}");
    hub.run().await;
    laptop.wait_for_state("connected").await;
    assert_eq!(hub.own_account().await["connected"], true);
    assert_eq!(hub.ask(json!({"action": "mail"})).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_disconnect_on_the_main_host_clears_the_copy() {
    let hub = connected("hub").await;
    let laptop = Server::start("laptop").await;
    laptop.follow(&hub, never_alone()).await;
    assert!(laptop.core.is_google_connected().await);
    // Fills the caches and the access token of the copy.
    let mail = GoogleRequest::Mail { query: None, limit: None };
    let ask_here = async || {
        let url = format!("http://{}/api/v1/google", laptop.address);
        let request = laptop.client.post(url).bearer_auth(TOKEN).header("x-kame-forwarded", "1");
        request.json(&mail).send().await.unwrap().status()
    };
    assert_eq!(ask_here().await, StatusCode::OK);

    hub.call(Method::DELETE, "/integrations/google", Value::Null).await;
    laptop.exchange(hub.exchange(Value::Null).await).await;
    assert_eq!(laptop.own_account().await["connected"], false);
    assert_eq!(laptop.own_account().await["client_id"], CLIENT);
    assert_eq!(ask_here().await, StatusCode::CONFLICT);
    assert!(laptop.exchange(Value::Null).await["refresh_token"].is_null());

    // Passed on by a follower, changes reach its copy at once.
    let consent = laptop.consent().await;
    laptop.browse(&format!("code=c&state={}", consent["state"])).await;
    assert_eq!(laptop.own_account().await["connected"], true);
    laptop.call(Method::DELETE, "/integrations/google", Value::Null).await;
    assert_eq!(laptop.own_account().await["connected"], false);
}

#[tokio::test]
async fn the_newest_account_wins() {
    let server = connected("hub").await;
    let ours = server.exchange(Value::Null).await;
    let version = |at: &str, token: Value| {
        let mut account = ours.clone();
        account["updated_at"] = json!(at);
        account["refresh_token"] = token;
        account
    };
    assert_eq!(server.exchange(version("2020-01-01T00:00:00Z", Value::Null)).await, ours);
    let bad = version("yesterday", Value::Null);
    let (status, _) = server.call(Method::POST, "/integrations/google/sync", bad).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 15:00 in UTC, from a server whose clock is far ahead.
    let newest = server.exchange(version("2100-01-01T00:00:00+09:00", json!("other"))).await;
    assert_eq!(newest["updated_at"], "2099-12-31T15:00:00.000Z");
    assert_eq!(newest["refresh_token"], "other");
    // What the user does here still comes after it.
    server.call(Method::DELETE, "/integrations/google", Value::Null).await;
    let newest = server.exchange(newest).await;
    assert_eq!(newest["updated_at"], "2099-12-31T15:00:00.001Z");
    assert!(newest["refresh_token"].is_null());
}

#[tokio::test]
async fn an_outdated_copy_does_not_end_newer_access() {
    let laptop = connected("laptop").await;
    let old = laptop.exchange(Value::Null).await;
    *laptop.google.withdrawn.lock().unwrap() = true;
    *laptop.google.tokens.lock().unwrap() += 1;
    assert_eq!(laptop.ask(json!({"action": "mail"})).await.0, StatusCode::CONFLICT);
    let withdrawn = laptop.exchange(Value::Null).await;
    assert!(withdrawn["refresh_token"].is_null());

    // The same access is over everywhere, but not one that was given since.
    let hub = Server::start("hub").await;
    hub.exchange(old.clone()).await;
    assert!(hub.exchange(withdrawn.clone()).await["refresh_token"].is_null());
    let mut renewed = old;
    renewed["refresh_token"] = json!("renewed");
    renewed["updated_at"] = json!(chrono::Utc::now().to_rfc3339());
    hub.exchange(renewed).await;
    assert_eq!(hub.exchange(withdrawn).await["refresh_token"], "renewed");
}
