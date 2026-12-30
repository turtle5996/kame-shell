//! The Google account over real HTTP, with a stand-in for Google.

use async_trait::async_trait;
use axum::{
    extract::{Request, State},
    http::StatusCode as Status,
    routing::any,
    Json, Router,
};
use kame_ai::{AiProvider, ProviderFactory, ProviderSettings};
use kame_core::Core;
use kame_node::{ComputerUseDriver, Machine};
use kame_protocol::*;
use reqwest::{Method, StatusCode, Url};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::net::TcpListener;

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
}

async fn stand_in(State(google): State<Arc<Google>>, request: Request) -> (Status, Json<Value>) {
    let what = format!("{} {}", request.method(), request.uri().path());
    let query = request.uri().query().unwrap_or_default().to_owned();
    let auth = request.headers().get("authorization").map(|v| v.to_str().unwrap().to_owned());
    let body = axum::body::to_bytes(request.into_body(), 1 << 20).await.unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    google.seen.lock().unwrap().push((what.clone(), query, body.clone()));
    if what == "POST /token" {
        if *google.withdrawn.lock().unwrap() {
            return (Status::BAD_REQUEST, Json(json!({"error": "invalid_grant"})));
        }
        let mut tokens = google.tokens.lock().unwrap();
        *tokens += 1;
        let scope = "openid https://www.googleapis.com/auth/calendar.events \
                     https://www.googleapis.com/auth/calendar.calendarlist.readonly \
                     https://www.googleapis.com/auth/gmail.readonly";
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
        "GET /mail/messages" => json!({"messages": [{"id": "m1"}]}),
        "GET /mail/messages/m1" => json!({
            "id": "m1", "snippet": "A &amp; B", "labelIds": ["UNREAD"],
            "payload": {"mimeType": "multipart/mixed", "headers": [
                {"name": "from", "value": "Kim <kim@example.com>"},
                {"name": "to", "value": "Me <me@example.com>"},
                {"name": "Subject", "value": "보고서"},
            ], "parts": [
                {"mimeType": "text/html", "body": {"data": "PHA-7JWI64WVPC9wPg=="}},
                {"mimeType": "application/pdf", "filename": "a.pdf", "body": {"attachmentId": "x"}},
            ]}}),
        _ => return (Status::NOT_FOUND, Json(json!({"error": {"message": "Not Found"}}))),
    };
    (Status::OK, Json(reply))
}

struct Server {
    address: String,
    google: Arc<Google>,
    client: reqwest::Client,
    _dir: tempfile::TempDir,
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
        tokio::spawn(kame_core::serve(listener, core));
        Self { address, google, client: reqwest::Client::new(), _dir: dir }
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let url = format!("http://{}/api/v1{path}", self.address);
        let request = self.client.request(method, url).bearer_auth(TOKEN).json(&body);
        let response = request.send().await.unwrap();
        (response.status(), response.json().await.unwrap_or_default())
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
               "email": "me@example.com", "calendar": true, "mail": true, "drive": false})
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
    assert!(listed.contains("timeMin=2026-01-31T00%3A00%3A00%2B09%3A00"), "{listed}");
    assert!(listed.contains("timeMax=2026-02-01T00%3A00%3A00%2B09%3A00"), "{listed}");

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
    assert_eq!(mail["mails"][0]["attachments"], json!(["a.pdf"]));
    assert_eq!(mail["mails"][0]["body"], "안녕");

    let (status, _) = server.ask(json!({"action": "drive"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, brief) = server.ask(json!({"action": "brief"})).await;
    assert_eq!(status, StatusCode::OK, "{brief}");
    let text = brief["text"].as_str().unwrap();
    assert!(text.contains("## 오늘 일정") && text.contains("보고서 (안 읽음)"), "{text}");
    assert!(text.contains("A & B") && text.contains("## 최근 파일\n접근이 허용되지"), "{text}");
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
