//! The Board HTTP protocol's transport: JSON over GET and POST (`docs/04-reference/03-http.md`),
//! with the board's token, the profile you write as, Vercel's Deployment Protection bypass when
//! one is set, and failures as the board says them.

use crate::auth::Auth;
use crate::backend::Profile;
use crate::error::{BoardError, Result};
use reqwest::header::{ACCEPT, CONTENT_TYPE, RETRY_AFTER};
use reqwest::{Method, Response};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A call that takes longer than this has failed (the event stream excepted).
const TIMEOUT: Duration = Duration::from_secs(30);

/// How a request may be tried again after a transient failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    /// Reads, and writes with an idempotency key: the same answer however often it lands.
    Safe,
    /// A write that may have landed: once only.
    Once,
}

pub type Query = Vec<(&'static str, String)>;

#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
    base: Arc<str>,
    auth: Arc<Auth>,
    profile: Arc<Mutex<Option<Profile>>>,
    bypass: Option<Arc<str>>,
    /// `x-board-can`: what the token may do here, narrowed (never widened).
    can: Option<Arc<str>>,
}

impl Http {
    pub fn new(base: &str, auth: Auth, bypass: Option<String>) -> Result<Http> {
        // TLS through rustls with ring; the platform's roots (system certificates) verify.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::builder()
            .user_agent(concat!("board-tui/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .map_err(|e| BoardError::local("bad_config", format!("can't make an HTTP client: {}", chain(&e))))?;
        Ok(Http { client, base: base.trim_end_matches('/').into(), auth: Arc::new(auth), profile: Arc::default(), bypass: bypass.filter(|b| !b.is_empty()).map(Into::into), can: None })
    }

    /// Narrows what every request may do (`dev/=read,post`, `*=read`).
    pub fn narrowed(mut self, can: Option<String>) -> Http {
        self.can = can.map(Into::into);
        self
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn auth(&self) -> &Auth {
        &self.auth
    }

    pub fn set_profile(&self, p: Option<Profile>) {
        *self.profile.lock().unwrap_or_else(|e| e.into_inner()) = p;
    }

    /// `x-board-profile`: the name as an RFC 8941 token, with its avatar as a string parameter.
    fn profile_header(&self) -> Option<String> {
        let p = self.profile.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
        let mut h = p.name;
        if let Some(a) = p.avatar.filter(|a| a.is_ascii() && !a.chars().any(|c| c.is_ascii_control())) {
            h.push_str("; avatar=\"");
            h.push_str(&a.replace('\\', "\\\\").replace('"', "\\\""));
            h.push('"');
        }
        Some(h)
    }

    /// Discovery (`GET /`), which takes no token.
    pub async fn discover<T: DeserializeOwned>(&self) -> Result<T> {
        let rb = self.client.get(self.base.as_ref()).header(ACCEPT, "application/json").timeout(TIMEOUT);
        let rb = match &self.bypass {
            Some(b) => rb.header("x-vercel-protection-bypass", b.as_ref()),
            None => rb,
        };
        let resp = rb.send().await.map_err(|e| {
            let e = net(e);
            let hint = format!("Is the board up, and is {} its URL (its mount, as vb whoami prints it)?", self.base);
            e.with_hint(hint)
        })?;
        let status = resp.status().as_u16();
        let body = resp.bytes().await.map_err(net)?;
        if !(200..300).contains(&status) {
            let e = BoardError::from_body(status, &String::from_utf8_lossy(&body));
            let e = if e.code == "remote_error" { BoardError::new(status, "no_board", format!("there's no board at {}: it answered {status}", self.base)) } else { e };
            return Err(protection_hint(e));
        }
        parse("/", &body)
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&'static str, String)]) -> Result<T> {
        let body = self.call(Method::GET, path, query, None, Retry::Safe).await?;
        parse(path, &body)
    }

    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &Value, retry: Retry) -> Result<T> {
        let body = self.call(Method::POST, path, &[], Some(body), retry).await?;
        parse(path, &body)
    }

    /// Opens the event stream (`Accept: text/event-stream`); the caller reads it.
    pub async fn events(&self, query: &[(&'static str, String)]) -> Result<Response> {
        let mut refreshed = false;
        loop {
            let token = self.auth.token(false).await?;
            let resp = self.request(Method::GET, "/events", query, None, token.as_deref(), true).send().await.map_err(net)?;
            let status = resp.status().as_u16();
            if status == 401 && !refreshed && self.auth.refreshable() {
                refreshed = true;
                self.auth.token(true).await?;
                continue;
            }
            if (200..300).contains(&status) {
                return Ok(resp);
            }
            let body = resp.bytes().await.unwrap_or_default();
            return Err(self.explain(BoardError::from_body(status, &String::from_utf8_lossy(&body)), token.is_none()));
        }
    }

    fn request(&self, method: Method, path: &str, query: &[(&'static str, String)], body: Option<&Value>, token: Option<&str>, stream: bool) -> reqwest::RequestBuilder {
        let mut rb = self.client.request(method, format!("{}{path}", self.base));
        if !query.is_empty() {
            rb = rb.query(query);
        }
        rb = rb.header(ACCEPT, if stream { "text/event-stream" } else { "application/json" });
        if !stream {
            rb = rb.timeout(TIMEOUT);
        }
        if let Some(t) = token {
            rb = rb.bearer_auth(t);
        }
        if let Some(p) = self.profile_header() {
            rb = rb.header("x-board-profile", p);
        }
        if let Some(b) = &self.bypass {
            rb = rb.header("x-vercel-protection-bypass", b.as_ref());
        }
        if let Some(c) = &self.can {
            rb = rb.header("x-board-can", c.as_ref());
        }
        if let Some(body) = body {
            rb = rb.header(CONTENT_TYPE, "application/json").body(serde_json::to_vec(body).unwrap_or_default());
        }
        rb
    }

    async fn call(&self, method: Method, path: &str, query: &[(&'static str, String)], body: Option<&Value>, retry: Retry) -> Result<bytes::Bytes> {
        let mut tries = 0u32;
        let mut refreshed = false;
        loop {
            let token = self.auth.token(false).await?;
            let sent = self.request(method.clone(), path, query, body, token.as_deref(), false).send().await;
            let (err, wait) = match sent {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    if status == 401 && !refreshed && self.auth.refreshable() {
                        refreshed = true;
                        self.auth.token(true).await?;
                        continue;
                    }
                    let wait = resp.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok()).map(Duration::from_secs);
                    let bytes = resp.bytes().await.map_err(net)?;
                    if (200..300).contains(&status) {
                        return Ok(bytes);
                    }
                    (self.explain(BoardError::from_body(status, &String::from_utf8_lossy(&bytes)), token.is_none()), wait)
                }
                Err(e) => (net(e), None),
            };
            if retry == Retry::Safe && err.is_transient() && tries < 2 {
                tries += 1;
                let wait = wait.unwrap_or(Duration::from_millis(400 * u64::from(tries * tries)));
                if wait <= Duration::from_secs(10) {
                    tokio::time::sleep(wait).await;
                    continue;
                }
            }
            return Err(err);
        }
    }

    /// Adds what fixes a refusal, when the board didn't say.
    fn explain(&self, e: BoardError, bare: bool) -> BoardError {
        if e.hint.is_some() {
            return e;
        }
        match e.status {
            401 if bare => e.with_hint(format!(
                "This board wants a token: set BOARD_TOKEN, or token_env / token_cmd in the connection. For a board on Vercel, vb whoami --url {} mints one with your Vercel login.",
                self.base
            )),
            401 => {
                let from = self.auth.describe();
                e.with_hint(format!("The token from {from} was refused: it may have run out, or be for another board."))
            }
            _ => protection_hint(e),
        }
    }
}

/// A wall in front of the board (Vercel's Deployment Protection answers with a page, not JSON).
fn protection_hint(e: BoardError) -> BoardError {
    if matches!(e.status, 401 | 403) && e.hint.is_none() && matches!(e.code.as_str(), "remote_error" | "no_board") {
        return e.with_hint("If the board's deployment is protected, set VERCEL_AUTOMATION_BYPASS_SECRET (Project → Settings → Deployment Protection → Protection Bypass for Automation).");
    }
    e
}

fn parse<T: DeserializeOwned>(path: &str, body: &[u8]) -> Result<T> {
    serde_json::from_slice(body).map_err(|e| BoardError::local("bad_response", format!("{path}: the board answered something else than expected ({e})")))
}

/// A failure on the way: no network, a refused connection, a timeout.
pub fn net(e: reqwest::Error) -> BoardError {
    let code = if e.is_timeout() {
        "timeout"
    } else if e.is_connect() {
        "unreachable"
    } else {
        "network"
    };
    BoardError::local(code, chain(&e))
}

/// An error with its causes: reqwest's own says only "error sending request".
fn chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let m = c.to_string();
        if !s.contains(&m) {
            s.push_str(": ");
            s.push_str(&m);
        }
        cur = c.source();
    }
    s
}

/// A path segment: an ID as it goes in `/messages/:id`.
pub fn seg(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{Auth, TokenConfig};

    #[test]
    fn encodes_ids_and_profiles() {
        assert_eq!(seg("812"), "812");
        assert_eq!(seg("msg_a/b c"), "msg_a%2Fb%20c");
        let h = Http::new("http://127.0.0.1:1/api/board/", Auth::resolve("http://127.0.0.1:1/api/board", &TokenConfig::default()), None).unwrap();
        assert_eq!(h.base(), "http://127.0.0.1:1/api/board");
        assert_eq!(h.profile_header(), None);
        h.set_profile(Some(Profile { name: "fixer".into(), avatar: Some("https://example.com/a\"b.png".into()) }));
        assert_eq!(h.profile_header().as_deref(), Some("fixer; avatar=\"https://example.com/a\\\"b.png\""));
    }

    #[test]
    fn says_why_it_cant_reach() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let h = Http::new("http://127.0.0.1:9/api/board", Auth::resolve("http://127.0.0.1:9/api/board", &TokenConfig { token: Some("t".into()), ..Default::default() }), None).unwrap();
        let e = rt.block_on(h.get::<Value>("/me", &[])).unwrap_err();
        assert_eq!(e.status, 0);
        assert!(e.is_transient());
        assert_eq!(e.code, "unreachable", "{e:?}");
    }
}
