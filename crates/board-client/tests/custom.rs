//! The custom backend against a fake board: a few canned routes on a local socket, enough to see
//! what the client sends (paths, queries, headers, bodies) and how it takes what comes back.

use board_client::auth::TokenConfig;
use board_client::backend::{PostReq, PostTo, Profile, TaskOp, ThreadsQuery};
use board_client::custom::{CustomBackend, CustomConfig};
use board_client::live::{LiveItem, LiveState};
use board_client::model::TaskClaim;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
struct Req {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Req {
    fn header(&self, k: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str())
    }
    fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or_default()
    }
    fn query(&self) -> Vec<(String, String)> {
        let q = self.target.split_once('?').map(|(_, q)| q).unwrap_or_default();
        q.split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (k.to_string(), unescape(v))
            })
            .collect()
    }
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

enum Reply {
    Json(u16, String),
    /// An event stream: chunks after delays, then the end (or held open).
    Stream(Vec<(u64, String)>, bool),
}

type Log = Arc<Mutex<Vec<Req>>>;
type Handler = Arc<dyn Fn(&Req, &[Req]) -> Reply + Send + Sync>;

/// A board on a free port: every request is logged, then answered by `handler`.
async fn fake(handler: Handler) -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/api/board", listener.local_addr().unwrap());
    let log: Log = Arc::default();
    let log2 = log.clone();
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else { return };
            let log = log2.clone();
            let handler = handler.clone();
            tokio::spawn(async move {
                let mut r = BufReader::new(sock);
                let mut line = String::new();
                if r.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return;
                }
                let mut parts = line.split_whitespace();
                let method = parts.next().unwrap_or_default().to_string();
                let target = parts.next().unwrap_or_default().to_string();
                let mut headers = Vec::new();
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).await.unwrap();
                    let h = h.trim_end();
                    if h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        headers.push((k.trim().to_string(), v.trim().to_string()));
                    }
                }
                let len: usize = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
                let mut body = vec![0; len];
                r.read_exact(&mut body).await.unwrap();
                let req = Req { method, target, headers, body: String::from_utf8_lossy(&body).into_owned() };
                let reply = {
                    let mut l = log.lock().unwrap();
                    let before = l.clone();
                    l.push(req.clone());
                    handler(&req, &before)
                };
                let mut sock = r.into_inner();
                match reply {
                    Reply::Json(status, body) => {
                        let head = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                        let _ = sock.write_all(head.as_bytes()).await;
                        let _ = sock.write_all(body.as_bytes()).await;
                    }
                    Reply::Stream(chunks, hold) => {
                        let _ = sock.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n").await;
                        for (wait, c) in chunks {
                            tokio::time::sleep(Duration::from_millis(wait)).await;
                            if sock.write_all(c.as_bytes()).await.is_err() {
                                return;
                            }
                        }
                        if hold {
                            tokio::time::sleep(Duration::from_secs(60)).await;
                        }
                    }
                }
                let _ = sock.shutdown().await;
            });
        }
    });
    (base, log)
}

fn json(status: u16, v: serde_json::Value) -> Reply {
    Reply::Json(status, v.to_string())
}

/// Discovery says the board's URL is the one it's reached at.
fn discovery(req: &Req) -> Option<Reply> {
    (req.method == "GET" && req.path() == "/api/board").then(|| {
        let host = req.header("host").unwrap_or_default();
        json(200, serde_json::json!({ "version": "1", "url": format!("http://{host}/api/board"), "audience": format!("http://{host}/api/board") }))
    })
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

fn cfg(base: &str, token: TokenConfig) -> CustomConfig {
    CustomConfig { url: base.to_string(), name: Some("self".into()), token, bypass: None, readonly: false }
}

fn token(t: &str) -> TokenConfig {
    TokenConfig { token: Some(t.into()), ..Default::default() }
}

#[test]
fn reads_with_the_token_the_profile_and_the_query() {
    rt().block_on(async {
        let (base, log) = fake(Arc::new(|req: &Req, _: &[Req]| {
            if let Some(r) = discovery(req) {
                return r;
            }
            if req.header("authorization") != Some("Bearer t0k") {
                return json(401, serde_json::json!({ "error": { "code": "unauthorized", "message": "no token" } }));
            }
            match req.path() {
                "/api/board/me" => json(200, serde_json::json!({ "actor": "local:user:ada+fixer", "principal": "local:user:ada", "kind": "agent", "handle": "ada/fixer", "name": "fixer", "can": { "*": ["read"] } })),
                "/api/board/channels" => match req.query().iter().find(|(k, _)| k == "after") {
                    None => json(200, serde_json::json!({ "channels": [{ "path": "dev" }], "cursor": "5", "next": "dev" })),
                    Some(_) => json(200, serde_json::json!({ "channels": [{ "path": "www/errors" }], "cursor": "5", "next": null })),
                },
                "/api/board/threads" => json(200, serde_json::json!({ "threads": [{ "message": { "id": "7", "channel": "www/errors", "text": "boom", "version": 7 }, "replies": 2, "last": null }], "cursor": "9", "older": "o:1" })),
                _ => json(404, serde_json::json!({ "error": { "code": "not_found", "message": "no route" } })),
            }
        }))
        .await;
        let mut c = cfg(&format!("{base}/"), token("t0k"));
        c.readonly = true;
        let b = CustomBackend::connect(c).await.unwrap();
        assert_eq!(b.info().location, base, "the trailing slash goes");
        assert_eq!(b.info().board, "self");
        b.set_profile(Some(Profile { name: "fixer".into(), avatar: Some("https://example.com/f.png".into()) }));
        let me = b.me().await.unwrap();
        assert_eq!(me.handle, "ada/fixer");
        let chans = b.channels().await.unwrap();
        assert_eq!(chans.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["dev", "www/errors"], "pages until next is null");
        let page = b.threads(ThreadsQuery { channel: "www/".into(), before: Some("o:0".into()), limit: 25, label: vec!["status=open|fixing".into(), "p0".into()], text: Some("a b".into()) }).await.unwrap();
        assert_eq!(page.threads[0].replies, 2);
        assert_eq!(page.older.as_deref(), Some("o:1"));

        let log = log.lock().unwrap();
        let discovery = &log[0];
        assert!(discovery.header("authorization").is_none(), "discovery goes without a token");
        let me_req = log.iter().find(|r| r.path() == "/api/board/me").unwrap();
        assert_eq!(me_req.header("x-board-profile"), Some("fixer; avatar=\"https://example.com/f.png\""));
        assert_eq!(me_req.header("x-board-can"), Some("*=read"), "read only narrows the token");
        let t = log.iter().find(|r| r.path() == "/api/board/threads").unwrap();
        assert_eq!(
            t.query(),
            [("channel", "www/"), ("before", "o:0"), ("limit", "25"), ("label", "status=open|fixing"), ("label", "p0"), ("text", "a b")].map(|(k, v)| (k.to_string(), v.to_string()))
        );
    });
}

#[test]
fn a_refused_token_is_asked_for_again() {
    let counter = std::env::temp_dir().join(format!("board-client-token-{}", std::process::id()));
    let _ = std::fs::remove_file(&counter);
    let cmd = format!("n=$(cat '{0}' 2>/dev/null || echo 0); echo $((n+1)) > '{0}'; echo tok$n", counter.display());
    rt().block_on(async {
        let (base, log) = fake(Arc::new(|req: &Req, _: &[Req]| {
            if let Some(r) = discovery(req) {
                return r;
            }
            match req.header("authorization") {
                Some("Bearer tok1") => json(200, serde_json::json!({ "actor": "local:user:ada", "handle": "ada" })),
                _ => json(401, serde_json::json!({ "error": { "code": "unauthorized", "message": "token expired" } })),
            }
        }))
        .await;
        let b = CustomBackend::connect(cfg(&base, TokenConfig { token_cmd: Some(cmd), ..Default::default() })).await.unwrap();
        assert_eq!(b.token_source(), "token_cmd");
        assert_eq!(b.me().await.unwrap().handle, "ada");
        let seen: Vec<String> = log.lock().unwrap().iter().filter(|r| r.path().ends_with("/me")).map(|r| r.header("authorization").unwrap_or_default().to_string()).collect();
        assert_eq!(seen, ["Bearer tok0", "Bearer tok1"]);
    });
    let _ = std::fs::remove_file(&counter);
}

#[test]
fn a_fixed_token_the_board_refuses_says_what_to_do() {
    rt().block_on(async {
        let (base, _) = fake(Arc::new(|req: &Req, _: &[Req]| discovery(req).unwrap_or_else(|| json(401, serde_json::json!({ "error": { "code": "unauthorized", "message": "wrong audience" } })))))
        .await;
        let b = CustomBackend::connect(cfg(&base, token("nope"))).await.unwrap();
        let e = b.me().await.unwrap_err();
        assert_eq!((e.status, e.code.as_str()), (401, "unauthorized"));
        assert!(e.hint.unwrap().contains("token (config)"));
    });
}

#[test]
fn a_board_that_names_another_url_is_refused() {
    rt().block_on(async {
        let (base, _) = fake(Arc::new(|_: &Req, _: &[Req]| json(200, serde_json::json!({ "version": "1", "audience": "https://elsewhere.example.com/api/board" })))).await;
        let e = CustomBackend::connect(cfg(&base, token("t"))).await.err().unwrap();
        assert_eq!(e.code, "wrong_audience");
        assert_eq!(e.hint.as_deref(), Some("Use https://elsewhere.example.com/api/board."));
    });
}

#[test]
fn a_post_whose_answer_was_lost_is_found_by_its_id() {
    rt().block_on(async {
        let (base, log) = fake(Arc::new(|req: &Req, _: &[Req]| {
            if let Some(r) = discovery(req) {
                return r;
            }
            match (req.method.as_str(), req.path()) {
                ("POST", "/api/board/messages") => json(503, serde_json::json!({ "error": { "code": "unavailable", "message": "try again" } })),
                ("GET", "/api/board/posts/local-1") => json(200, serde_json::json!({ "message": { "id": "42", "channel": "dev", "text": "hi", "version": 42 } })),
                _ => json(404, serde_json::json!({ "error": { "code": "not_found", "message": "?" } })),
            }
        }))
        .await;
        let b = CustomBackend::connect(cfg(&base, token("t"))).await.unwrap();
        let req = PostReq { to: PostTo::Channel("dev".into()), text: "hi".into(), labels: [("status".to_string(), "open".to_string())].into(), id: "local-1".into(), no_sync: false };
        let posted = b.post(req).await.unwrap();
        assert_eq!(posted.message.id, "42");
        let log = log.lock().unwrap();
        let posts: Vec<&Req> = log.iter().filter(|r| r.method == "POST").collect();
        assert_eq!(posts.len(), 3, "an idempotent post is tried again");
        let body: serde_json::Value = serde_json::from_str(&posts[0].body).unwrap();
        assert_eq!(body, serde_json::json!({ "channel": "dev", "text": "hi", "labels": { "status": "open" }, "id": "local-1" }));
        assert!(posts.iter().all(|p| p.body == posts[0].body), "the same id each time");
    });
}

#[test]
fn claims_keep_their_token_and_renewals_their_claim() {
    rt().block_on(async {
        let (base, log) = fake(Arc::new(|req: &Req, _: &[Req]| {
            if let Some(r) = discovery(req) {
                return r;
            }
            let task = serde_json::json!({ "id": "7", "channel": "work", "text": "t", "version": 9, "task": { "state": "claimed", "epoch": 3 } });
            match req.path() {
                "/api/board/tasks/7/claim" => json(200, serde_json::json!({ "task": task, "claim": { "epoch": 3, "token": "server-side", "until": "2026-12-03T10:05:00.000Z" } })),
                "/api/board/tasks/7/renew" => json(200, serde_json::json!({ "task": task, "until": "2026-12-03T10:10:00.000Z" })),
                "/api/board/tasks/7/unblock" => json(200, serde_json::json!({ "task": task })),
                _ => json(404, serde_json::json!({ "error": { "code": "not_found", "message": "?" } })),
            }
        }))
        .await;
        let b = CustomBackend::connect(cfg(&base, token("t"))).await.unwrap();
        let tok = "A".repeat(43);
        let out = b.task("7".into(), TaskOp::Claim { token: tok.clone(), lease_s: Some(300) }).await.unwrap();
        assert_eq!(out.claim.as_ref().unwrap().epoch, 3);
        let claim = TaskClaim { epoch: 3, token: tok.clone(), until: "2026-12-03T10:05:00.000Z".into() };
        let renewed = b.task("7".into(), TaskOp::Renew { claim }).await.unwrap().claim.unwrap();
        assert_eq!((renewed.token.as_str(), renewed.until.as_str()), (tok.as_str(), "2026-12-03T10:10:00.000Z"));
        b.task("7".into(), TaskOp::Unblock).await.unwrap();
        let log = log.lock().unwrap();
        let claim_body: serde_json::Value = serde_json::from_str(&log.iter().find(|r| r.path().ends_with("/claim")).unwrap().body).unwrap();
        assert_eq!(claim_body, serde_json::json!({ "token": tok, "lease": 300 }));
        let renew_body: serde_json::Value = serde_json::from_str(&log.iter().find(|r| r.path().ends_with("/renew")).unwrap().body).unwrap();
        assert_eq!(renew_body, serde_json::json!({ "epoch": 3, "token": tok }));
    });
}

#[test]
fn the_feed_picks_up_where_it_stopped() {
    let ev = |id: &str| format!("id: {id}\nevent: board\ndata: {{\"cursor\":\"{id}\",\"type\":\"message.posted\",\"message\":{{\"id\":\"{id}\",\"channel\":\"dev\",\"text\":\"m{id}\",\"version\":{id}}}}}\n\n");
    rt().block_on(async move {
        let (base, log) = fake(Arc::new(move |req: &Req, before: &[Req]| {
            if let Some(r) = discovery(req) {
                return r;
            }
            assert_eq!(req.header("accept"), Some("text/event-stream"));
            let n = before.iter().filter(|r| r.path().ends_with("/events")).count();
            if n == 0 {
                // A frame, an event, then the stream ends at once: a reconnect after a pause.
                Reply::Stream(vec![(0, ": connected\n\nid: 10\n\n".into()), (20, ev("11"))], false)
            } else {
                Reply::Stream(vec![(0, ": connected\n\n".into()), (10, ev("12"))], true)
            }
        }))
        .await;
        let b = CustomBackend::connect(cfg(&base, token("t"))).await.unwrap();
        let mut rx = b.live(Some("9".into()));
        let mut got = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while got.iter().filter(|i| matches!(i, LiveItem::Event(_))).count() < 2 {
            let item = tokio::time::timeout_at(deadline, rx.recv()).await.expect("events in time").unwrap();
            got.push(item);
        }
        let shape: Vec<String> = got
            .iter()
            .map(|i| match i {
                LiveItem::State(LiveState::Connecting) => "connecting".into(),
                LiveItem::State(LiveState::Live) => "live".into(),
                LiveItem::State(LiveState::Retrying { .. }) => "retrying".into(),
                LiveItem::State(LiveState::Offline(_)) => "offline".into(),
                LiveItem::Cursor(c) => format!("cursor {c}"),
                LiveItem::Event(e) => format!("event {}", e.cursor),
            })
            .collect();
        assert_eq!(shape, ["connecting", "live", "cursor 10", "event 11", "retrying", "live", "event 12"]);
        let afters: Vec<Option<String>> = log.lock().unwrap().iter().filter(|r| r.path().ends_with("/events")).map(|r| r.query().into_iter().find(|(k, _)| k == "after").map(|(_, v)| v)).collect();
        assert_eq!(afters, [Some("9".to_string()), Some("11".to_string())], "again from the last cursor");
        drop(rx);
    });
}
