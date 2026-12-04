//! A board that speaks the Board HTTP protocol: `vb serve`, a board mounted in your own app
//! (`app/api/board/[[...path]]/route.ts`), or one behind a proxy. Every route is the protocol's
//! (`docs/04-reference/03-http.md`); the live feed is its SSE stream, resumed from the last cursor.

use crate::auth::{Auth, TokenConfig};
use crate::backend::*;
use crate::caps::Capabilities;
use crate::error::{BoardError, Result};
use crate::http::{net, seg, Http, Query, Retry};
use crate::live::{Backoff, LiveItem, LiveState};
use crate::model::*;
use crate::sse;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// What a connection to a custom board says.
#[derive(Clone, Debug, Default)]
pub struct CustomConfig {
    /// The board's URL: its mount, as discovery names it (`https://www.example.com/api/board`).
    pub url: String,
    /// The connection's name, for the header.
    pub name: Option<String>,
    pub token: TokenConfig,
    /// Vercel's Deployment Protection bypass; `VERCEL_AUTOMATION_BYPASS_SECRET` when None.
    pub bypass: Option<String>,
    /// Ask for read access alone (`x-board-can: *=read`): the board refuses every write.
    pub readonly: bool,
}

#[derive(Clone)]
pub struct CustomBackend {
    http: Http,
    info: BackendInfo,
    discovery: std::sync::Arc<Discovery>,
}

/// No byte on the stream for this long (the board pings every 15 s): it's gone, connect again.
const IDLE: Duration = Duration::from_secs(45);

impl CustomBackend {
    /// Finds the board at the URL (discovery needs no token) and where its token comes from.
    pub async fn connect(cfg: CustomConfig) -> Result<CustomBackend> {
        let url = cfg.url.trim().trim_end_matches('/').to_string();
        let parsed = reqwest::Url::parse(&url).map_err(|e| BoardError::local("bad_config", format!("url {url:?}: {e}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(BoardError::local("bad_config", format!("url {url:?}: a board's URL is http:// or https://")));
        }
        let auth = Auth::resolve(&url, &cfg.token);
        let bypass = cfg.bypass.or_else(|| std::env::var("VERCEL_AUTOMATION_BYPASS_SECRET").ok());
        let http = Http::new(&url, auth, bypass)?.narrowed(cfg.readonly.then(|| "*=read".to_string()));
        let discovery: Discovery = http.discover().await?;
        // Tokens are for the URL the board says is its own: one for another URL isn't taken.
        let audience = discovery.audience.trim_end_matches('/');
        if !audience.is_empty() && audience != url {
            let shown = if audience.starts_with("http://") || audience.starts_with("https://") { audience.to_string() } else { "another one".into() };
            return Err(BoardError::local("wrong_audience", format!("the board at {url} says its URL is {shown}")).with_hint(format!("Use {shown}.")));
        }
        let host = match parsed.port() {
            Some(p) => format!("{}:{p}", parsed.host_str().unwrap_or_default()),
            None => parsed.host_str().unwrap_or_default().to_string(),
        };
        let board = cfg.name.filter(|n| !n.is_empty()).unwrap_or_else(|| "board".into());
        let info = BackendInfo { team: host, board, location: url };
        Ok(CustomBackend { http, info, discovery: std::sync::Arc::new(discovery) })
    }

    pub fn caps(&self) -> Capabilities {
        Capabilities::CUSTOM
    }

    pub fn info(&self) -> BackendInfo {
        self.info.clone()
    }

    pub fn discovery(&self) -> &Discovery {
        &self.discovery
    }

    /// Where the token comes from, in words.
    pub fn token_source(&self) -> String {
        self.http.auth().describe()
    }

    pub fn set_profile(&self, profile: Option<Profile>) {
        self.http.set_profile(profile);
    }

    pub async fn me(&self) -> Result<Me> {
        self.http.get("/me", &[]).await
    }

    pub async fn channels(&self) -> Result<Vec<ChannelView>> {
        let mut out = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..40 {
            let mut q: Query = vec![("limit", "500".into())];
            if let Some(a) = &after {
                q.push(("after", a.clone()));
            }
            let page: ChannelsPage = self.http.get("/channels", &q).await?;
            out.extend(page.channels);
            match page.next {
                Some(n) if !n.is_empty() && after.as_ref() != Some(&n) => after = Some(n),
                _ => break,
            }
        }
        Ok(out)
    }

    pub async fn threads(&self, q: ThreadsQuery) -> Result<ThreadsPage> {
        let mut query: Query = Vec::new();
        if !q.channel.is_empty() {
            query.push(("channel", q.channel));
        }
        if let Some(b) = q.before {
            query.push(("before", b));
        }
        if q.limit > 0 {
            query.push(("limit", q.limit.min(500).to_string()));
        }
        for l in q.label {
            query.push(("label", l));
        }
        if let Some(t) = q.text.filter(|t| !t.is_empty()) {
            query.push(("text", t));
        }
        self.http.get("/threads", &query).await
    }

    /// The whole thread around any message: the newest 500 replies in one read, and for a longer
    /// thread the rest from its start, a page at a time.
    pub async fn thread(&self, id: String) -> Result<ThreadView> {
        const PAGE: usize = 500;
        let path = format!("/messages/{}", seg(&id));
        let mut t: ThreadView = self.http.get(&path, &[("limit", PAGE.to_string())]).await?;
        if t.replies.len() < PAGE {
            return Ok(t);
        }
        let newest: HashSet<String> = t.replies.iter().map(|m| m.id.clone()).collect();
        let mut older = Vec::new();
        let mut after = t.message.id.clone();
        for _ in 0..20 {
            let page: ThreadView = self.http.get(&path, &[("after", after.clone()), ("limit", PAGE.to_string())]).await?;
            let n = page.replies.len();
            let mut met = false;
            for m in page.replies {
                if newest.contains(&m.id) {
                    met = true;
                    break;
                }
                after = m.id.clone();
                older.push(m);
            }
            if met || n < PAGE {
                break;
            }
        }
        older.append(&mut t.replies);
        t.replies = older;
        Ok(t)
    }

    pub async fn tasks(&self, q: TasksQuery) -> Result<TasksPage> {
        let mut query: Query = Vec::new();
        if let Some(c) = q.channel {
            query.push(("channel", c));
        }
        if let Some(s) = q.state {
            query.push(("state", s));
        }
        if let Some(a) = q.after {
            query.push(("after", a));
        }
        if q.limit > 0 {
            query.push(("limit", q.limit.min(500).to_string()));
        }
        if q.latest {
            query.push(("latest", "true".into()));
        }
        self.http.get("/tasks", &query).await
    }

    pub async fn actors(&self, ids: Vec<String>) -> Result<Vec<ActorView>> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Page {
            actors: Vec<ActorView>,
        }
        if ids.is_empty() {
            return Ok(self.http.get::<Page>("/actors", &[]).await?.actors);
        }
        let mut out = Vec::new();
        for chunk in ids.chunks(100) {
            let q: Query = chunk.iter().map(|id| ("id", id.clone())).collect();
            out.extend(self.http.get::<Page>("/actors", &q).await?.actors);
        }
        Ok(out)
    }

    pub async fn recent(&self, last: u32) -> Result<EventsPage> {
        match self.http.get("/events", &[("last", last.clamp(1, 100).to_string())]).await {
            // A board that can't read its newest events back still says where the feed's end is.
            Err(e) if e.status == 501 => self.http.get("/events", &[("wait", "0".into())]).await,
            r => r,
        }
    }

    /// Follows the feed over SSE from `after` (or from now), and again from where it stopped
    /// whenever the stream ends: the board closes it every few minutes, networks drop it.
    pub fn live(&self, after: Option<String>) -> UnboundedReceiver<LiveItem> {
        let (tx, rx) = unbounded_channel();
        tokio::spawn(follow(self.http.clone(), after, tx));
        rx
    }

    pub async fn post(&self, req: PostReq) -> Result<Posted> {
        let mut body = Map::new();
        match &req.to {
            PostTo::Channel(c) => body.insert("channel".into(), json!(c)),
            PostTo::Reply(re) => body.insert("re".into(), json!(re)),
        };
        body.insert("text".into(), json!(req.text));
        if !req.labels.is_empty() {
            body.insert("labels".into(), json!(req.labels));
        }
        if req.no_sync {
            body.insert("noSync".into(), json!(true));
        }
        body.insert("id".into(), json!(req.id));
        let body = Value::Object(body);
        match self.http.post::<Posted>("/messages", &body, Retry::Safe).await {
            // The answer was lost on the way: the post may have landed all the same.
            Err(e) if e.is_transient() => match self.http.get::<Posted>(&format!("/posts/{}", seg(&req.id)), &[]).await {
                Ok(p) => Ok(p),
                Err(_) => Err(e),
            },
            r => r,
        }
    }

    pub async fn edit(&self, id: String, text: String, revision: Option<u64>) -> Result<()> {
        let mut body = json!({ "text": text });
        if let Some(r) = revision {
            body["revision"] = json!(r);
        }
        self.write(&format!("/messages/{}/edit", seg(&id)), body).await
    }

    pub async fn delete(&self, id: String, revision: Option<u64>) -> Result<()> {
        let body = match revision {
            Some(r) => json!({ "revision": r }),
            None => json!({}),
        };
        self.write(&format!("/messages/{}/delete", seg(&id)), body).await
    }

    pub async fn react(&self, id: String, emoji: String, remove: bool) -> Result<()> {
        let mut body = json!({ "emoji": emoji });
        if remove {
            body["remove"] = json!(true);
        }
        self.write(&format!("/messages/{}/reactions", seg(&id)), body).await
    }

    pub async fn label(&self, id: String, set: Labels, unset: Vec<String>) -> Result<()> {
        let mut body = Map::new();
        if !set.is_empty() {
            body.insert("set".into(), json!(set));
        }
        if !unset.is_empty() {
            body.insert("unset".into(), json!(unset));
        }
        self.write(&format!("/messages/{}/labels", seg(&id)), Value::Object(body)).await
    }

    async fn write(&self, path: &str, body: Value) -> Result<()> {
        self.http.post::<Value>(path, &body, Retry::Once).await.map(|_| ())
    }

    pub async fn task(&self, id: String, op: TaskOp) -> Result<TaskOutcome> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Answer {
            task: Option<MessageView>,
            claim: Option<TaskClaim>,
            until: Option<String>,
        }
        let fence = |c: &TaskClaim| json!({ "epoch": c.epoch, "token": c.token });
        let (body, held) = match &op {
            TaskOp::Claim { token, lease_s } => {
                // The claim's token is ours (32 random bytes): it's known even if the answer is lost.
                let mut b = json!({ "token": token });
                if let Some(l) = lease_s {
                    b["lease"] = json!(l);
                }
                (b, None)
            }
            TaskOp::Renew { claim } => (fence(claim), Some(claim.clone())),
            TaskOp::Release { claim } => (fence(claim), None),
            TaskOp::Complete { claim, result } => {
                let mut b = fence(claim);
                if let Some(r) = result.as_ref().filter(|r| !r.is_empty()) {
                    b["result"] = json!(r);
                }
                (b, None)
            }
            TaskOp::Fail { claim, reason } => {
                let mut b = fence(claim);
                b["reason"] = json!(reason);
                (b, None)
            }
            TaskOp::Block { reason, claim } => {
                let mut b = claim.as_ref().map(fence).unwrap_or_else(|| json!({}));
                b["reason"] = json!(reason);
                (b, None)
            }
            TaskOp::Unblock | TaskOp::Reopen => (json!({}), None),
            TaskOp::Cancel { reason } => (json!({ "reason": reason }), None),
        };
        let path = format!("/tasks/{}/{}", seg(&id), op.name());
        let a: Answer = self.http.post(&path, &body, Retry::Once).await?;
        let claim = match (op, a.claim, held, a.until) {
            (TaskOp::Claim { token, .. }, Some(mut c), _, _) => {
                if c.token.is_empty() {
                    c.token = token;
                }
                Some(c)
            }
            (_, _, Some(mut c), Some(until)) => {
                c.until = until;
                Some(c)
            }
            _ => None,
        };
        Ok(TaskOutcome { task: a.task, claim })
    }

    pub async fn create_task(&self, req: CreateTaskReq) -> Result<Posted> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Answer {
            task: MessageView,
            mentions: Vec<MentionResult>,
        }
        let mut body = json!({ "channel": req.channel, "text": req.text, "id": req.id });
        if !req.labels.is_empty() {
            body["labels"] = json!(req.labels);
        }
        if !req.needs.is_empty() {
            body["needs"] = json!(req.needs);
        }
        if let Some(f) = req.for_actor {
            body["for"] = json!(f);
        }
        let a: Answer = self.http.post("/tasks", &body, Retry::Safe).await?;
        Ok(Posted { message: a.task, mentions: a.mentions })
    }
}

/// The live feed's loop: connect, read frames, and connect again from the last cursor.
async fn follow(http: Http, mut cursor: Option<String>, tx: UnboundedSender<LiveItem>) {
    let mut backoff = Backoff::default();
    let mut live = false;
    let send = |item: LiveItem| tx.send(item).is_ok();
    if !send(LiveItem::State(LiveState::Connecting)) {
        return;
    }
    loop {
        let mut q: Query = Vec::new();
        if let Some(c) = &cursor {
            q.push(("after", c.clone()));
        }
        let opened = tokio::select! {
            r = http.events(&q) => r,
            _ = tx.closed() => return,
        };
        let reason = match opened {
            Ok(mut resp) => {
                let since = Instant::now();
                let mut parser = sse::Parser::default();
                let mut frames = Vec::new();
                loop {
                    let chunk = tokio::select! {
                        c = tokio::time::timeout(IDLE, resp.chunk()) => c,
                        _ = tx.closed() => return,
                    };
                    let bytes = match chunk {
                        Err(_) => break "the stream went quiet".to_string(),
                        Ok(Err(e)) => break net(e).message,
                        // The board ends the stream every few minutes: straight back, unless it
                        // ended at once, which would only spin.
                        Ok(Ok(None)) if since.elapsed() > Duration::from_secs(5) => break String::new(),
                        Ok(Ok(None)) => break "the board ended the stream".to_string(),
                        Ok(Ok(Some(b))) => b,
                    };
                    if !live {
                        live = true;
                        backoff.reset();
                        if !send(LiveItem::State(LiveState::Live)) {
                            return;
                        }
                    }
                    parser.feed(&bytes, &mut frames);
                    for f in frames.drain(..) {
                        if let Some(id) = &f.id {
                            cursor = Some(id.clone());
                        }
                        let item = match (f.event.as_deref(), f.data) {
                            (None | Some("board"), Some(data)) => match serde_json::from_str::<BoardEvent>(&data) {
                                Ok(ev) => LiveItem::Event(Box::new(ev)),
                                Err(_) => continue,
                            },
                            _ => match f.id {
                                Some(id) => LiveItem::Cursor(id),
                                None => continue,
                            },
                        };
                        if !send(item) {
                            return;
                        }
                    }
                }
            }
            // Refused (an expired token, no access): trying again won't change that.
            Err(e) if matches!(e.status, 400 | 401 | 403 | 404 | 501) || e.code == "no_token" => {
                let mut s = format!("{}: {}", e.code, e.message);
                if let Some(h) = e.hint {
                    s.push_str(" — ");
                    s.push_str(&h);
                }
                let _ = send(LiveItem::State(LiveState::Offline(s)));
                return;
            }
            Err(e) => e.message,
        };
        if reason.is_empty() {
            continue;
        }
        live = false;
        let delay = backoff.next_delay();
        if !send(LiveItem::State(LiveState::Retrying { attempt: backoff.attempt(), in_ms: delay.as_millis() as u64, reason })) {
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = tx.closed() => return,
        }
    }
}
