//! A board in this process, for `--demo`: seeded channels, people, agents, deployments, tasks in
//! every state, data blocks and CJK text, a 10k-message channel, and a script that keeps it live.
//! It takes writes like a real board (posts, edits, reactions, labels, task claims) and answers
//! them through the same feed.

use crate::backend::*;
use crate::blocks::blocks_in;
use crate::caps::Capabilities;
use crate::error::{BoardError, Result};
use crate::live::{LiveItem, LiveState};
use crate::mentions::{find_mentions, MentionKind};
use crate::model::*;
use crate::store::in_pattern;
use crate::{iso_from_ms, now_ms};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

pub const ME: &str = "vercel:user:u_julian";
pub const CLAUDE: &str = "vercel:user:u_julian+claude";
pub const ADA: &str = "vercel:user:u_ada";
pub const LILEI: &str = "vercel:user:u_lilei";
pub const HMM: &str = "vercel:user:u_hmm";
pub const CODEX: &str = "vercel:user:u_hmm+codex";
pub const WWW: &str = "vercel:project:prj_www:production";
pub const CI: &str = "github:repo:98765";
pub const MALTE: &str = "vercel:project:prj_support:production+slack:user:U0456";

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;
const LEASE_MS: i64 = 300_000;
const FENCE: &str = "\x60\x60\x60";

#[derive(Clone)]
pub struct DemoBackend {
    inner: Arc<Mutex<State>>,
    /// Simulated round trip for writes, so pending posts show for a moment.
    latency: Duration,
}

struct State {
    msgs: Vec<MessageView>,
    created: Vec<i64>,
    index: HashMap<String, usize>,
    replies: HashMap<String, Vec<usize>>,
    activity: HashMap<String, i64>,
    channels: Vec<String>,
    actors: HashMap<String, ActorView>,
    log: Vec<BoardEvent>,
    next_id: u64,
    version: u64,
    rng: u64,
    profile: Option<Profile>,
    subs: Vec<UnboundedSender<LiveItem>>,
    claims: HashMap<String, TaskClaim>,
    /// Idempotency keys of posts made here → the message each made.
    posts: HashMap<String, String>,
    step: u64,
    build_no: u64,
    incident: String,
    progress: usize,
    /// Tasks the live script has opened so far.
    made: usize,
}

fn actor(id: &str, kind: ActorKind, handle: &str, name: &str, via: Option<(&str, Option<&str>)>, platform: Option<&str>) -> ActorView {
    ActorView {
        id: id.into(),
        kind,
        handle: handle.into(),
        name: name.into(),
        avatar: None,
        via: via.map(|(n, e)| Via { name: n.into(), environment: e.map(Into::into) }),
        platform: platform.map(Into::into),
        verified: Some(true),
    }
}

fn by(actor: &str) -> By {
    let (principal, profile) = actor.split_once('+').map_or((actor, None), |(p, prof)| (p, Some(prof.to_string())));
    By { actor: actor.into(), principal: principal.into(), profile }
}

fn err(status: u16, code: &str, message: impl Into<String>) -> BoardError {
    BoardError::new(status, code, message)
}

impl State {
    fn rand(&mut self) -> u64 {
        // xorshift64*: deterministic, so a demo looks the same each run.
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let i = (self.rand() % items.len() as u64) as usize;
        &items[i]
    }

    fn bump(&mut self) -> u64 {
        self.version += 1;
        self.version
    }

    fn get(&self, id: &str) -> Option<&MessageView> {
        self.index.get(id).map(|&i| &self.msgs[i])
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut MessageView> {
        self.index.get(id).copied().map(move |i| &mut self.msgs[i])
    }

    /// Writes a message as `actor` at `at`: a root in `channel`, or a reply to `re`.
    fn add(&mut self, channel: &str, re: Option<&str>, actor: &str, text: &str, at: i64) -> String {
        self.next_id += 1;
        let id = self.next_id.to_string();
        let (root, reply_to) = match re.and_then(|r| self.get(r)) {
            Some(target) => {
                let root = target.root_id().to_string();
                let reply_to = (target.id != root).then(|| target.id.clone());
                (Some(root), reply_to)
            }
            None => (None, None),
        };
        let channel = match root.as_deref().and_then(|r| self.get(r)) {
            Some(r) => r.channel.clone(),
            None => channel.to_string(),
        };
        if !self.channels.contains(&channel) {
            self.channels.push(channel.clone());
        }
        let version = self.bump();
        let view = MessageView {
            id: id.clone(),
            channel,
            text: text.to_string(),
            thread: Some(root.clone().unwrap_or_else(|| id.clone())),
            re: root.clone(),
            reply_to,
            by: by(actor),
            created_at: iso_from_ms(at),
            version,
            revision: 1,
            author: self.actors.get(actor).cloned().map(|mut a| {
                a.id.clear();
                a
            }),
            blocks: blocks_in(text),
            ..Default::default()
        };
        let index = self.msgs.len();
        self.msgs.push(view);
        self.created.push(at);
        self.index.insert(id.clone(), index);
        let root_id = root.unwrap_or_else(|| id.clone());
        if root_id != id {
            self.replies.entry(root_id.clone()).or_default().push(index);
        }
        let last = self.activity.entry(root_id).or_insert(at);
        *last = (*last).max(at);
        id
    }

    fn set(&mut self, id: &str, change: impl FnOnce(&mut MessageView)) {
        if let Some(m) = self.get_mut(id) {
            change(m);
        }
    }

    fn task(&mut self, id: &str, owner: &str, state: TaskState, change: impl FnOnce(&mut TaskView)) {
        self.set(id, |m| {
            let mut t = TaskView { state, owner: by(owner).principal, by: owner.into(), ..Default::default() };
            change(&mut t);
            m.labels.insert("board.task".into(), t.state.as_str().into());
            m.task = Some(t);
        });
    }

    /// Appends an event about `id` (as it is now) and tells every subscriber.
    fn emit(&mut self, kind: &str, at: i64, actor_id: &str, payload: serde_json::Value, id: Option<&str>) {
        let cursor = (self.log.len() + 1).to_string();
        let message = id.and_then(|id| self.get(id)).cloned();
        let actor = (!actor_id.is_empty()).then(|| self.actors.get(actor_id).cloned()).flatten();
        let ev = BoardEvent { cursor, kind: kind.into(), created_at: iso_from_ms(at), payload, message, actor };
        self.subs.retain(|tx| tx.send(LiveItem::Event(Box::new(ev.clone()))).is_ok());
        self.log.push(ev);
    }

    fn posted(&mut self, id: &str, at: i64) {
        let m = self.get(id).cloned().unwrap_or_default();
        let payload = json!({ "channel": m.channel, "text": m.text, "re": m.re, "id": m.id, "by": m.by });
        self.emit("message.posted", at, &m.by.actor, payload, Some(id));
    }

    fn writer(&self) -> String {
        match &self.profile {
            Some(p) => format!("{ME}+{}", p.name.to_lowercase()),
            None => ME.to_string(),
        }
    }

    fn summary(&self, root: &MessageView) -> ThreadSummary {
        let replies: Vec<&MessageView> = self.replies.get(&root.id).map(|v| v.iter().map(|&i| &self.msgs[i]).filter(|m| !m.deleted).collect()).unwrap_or_default();
        ThreadSummary { message: root.clone(), replies: replies.len() as u32, last: replies.last().map(|m| (*m).clone()) }
    }

    fn settle_mentions(&self, text: &str) -> (String, Vec<MentionResult>) {
        let mut out = String::with_capacity(text.len());
        let mut results = Vec::new();
        let mut last = 0;
        for m in find_mentions(text) {
            let MentionKind::Handle(handle) = &m.kind else { continue };
            let found: Vec<&ActorView> = self.actors.values().filter(|a| a.handle.eq_ignore_ascii_case(handle)).collect();
            let actor = (found.len() == 1).then(|| MentionedActor { id: found[0].id.clone(), handle: found[0].handle.clone(), name: found[0].name.clone() });
            out.push_str(&text[last..m.range.start]);
            match &actor {
                Some(a) => out.push_str(&format!("@[{}]", a.id)),
                None => out.push_str(&text[m.range.clone()]),
            }
            last = m.range.end;
            results.push(MentionResult { written: format!("@{handle}"), actor, candidates: vec![] });
        }
        out.push_str(&text[last..]);
        (out, results)
    }

    fn can_change(&self, m: &MessageView) -> bool {
        let writer = self.writer();
        if writer == ME { m.by.principal == ME } else { m.by.actor == writer }
    }

    /// Readies every waiting task whose needs have all completed.
    fn ready_dependents(&mut self, at: i64) {
        let waiting: Vec<String> = self.msgs.iter().filter(|m| m.task.as_ref().is_some_and(|t| t.state == TaskState::Waiting)).map(|m| m.id.clone()).collect();
        for id in waiting {
            let needs = self.get(&id).and_then(|m| m.task.as_ref()).map(|t| t.needs.clone()).unwrap_or_default();
            let done = needs.iter().all(|n| self.get(n).and_then(|m| m.task.as_ref()).is_some_and(|t| t.state == TaskState::Completed));
            if done {
                let v = self.bump();
                self.set(&id, |m| {
                    m.version = v;
                    if let Some(t) = &mut m.task {
                        t.state = TaskState::Ready;
                    }
                    m.labels.insert("board.task".into(), "ready".into());
                });
                self.emit("task.ready", at, "", json!({ "id": id }), Some(&id));
            }
        }
    }
}

impl DemoBackend {
    /// A demo board seeded around the wall clock.
    pub fn new() -> Self {
        Self::with_clock(now_ms())
    }

    /// A demo board seeded around `now`: the same board every time, for screenshots and tests.
    pub fn with_clock(now: i64) -> Self {
        let mut st = State {
            msgs: Vec::new(),
            created: Vec::new(),
            index: HashMap::new(),
            replies: HashMap::new(),
            activity: HashMap::new(),
            channels: Vec::new(),
            actors: HashMap::new(),
            log: Vec::new(),
            next_id: 800,
            version: 0,
            rng: 0x5EED_B0A2_D7E1_0001,
            profile: None,
            subs: Vec::new(),
            claims: HashMap::new(),
            posts: HashMap::new(),
            step: 0,
            build_no: 2000,
            incident: String::new(),
            progress: 0,
            made: 0,
        };
        seed(&mut st, now);
        Self { inner: Arc::new(Mutex::new(st)), latency: Duration::from_millis(120) }
    }

    /// No simulated latency: for tests and screenshots.
    pub fn instant(mut self) -> Self {
        self.latency = Duration::ZERO;
        self
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn delay(&self) {
        if !self.latency.is_zero() {
            tokio::time::sleep(self.latency).await;
        }
    }

    pub fn caps(&self) -> Capabilities {
        Capabilities::DEMO
    }

    pub fn info(&self) -> BackendInfo {
        BackendInfo { team: "acme".into(), board: "General".into(), location: "demo".into() }
    }

    pub fn set_profile(&self, profile: Option<Profile>) {
        self.lock().profile = profile;
    }

    pub async fn me(&self) -> Result<Me> {
        let st = self.lock();
        let can = [("*".to_string(), ["read", "post", "react", "label", "sync", "manage"].map(String::from).to_vec())].into_iter().collect();
        Ok(match &st.profile {
            Some(p) => Me {
                actor: st.writer(),
                principal: ME.into(),
                kind: ActorKind::Agent,
                handle: format!("julian/{}", p.name.to_lowercase()),
                name: p.name.to_lowercase(),
                avatar: p.avatar.clone(),
                profile: Some(p.name.to_lowercase()),
                via: Some(Via { name: "julian".into(), environment: None }),
                expires_at: None,
                can,
            },
            None => Me {
                actor: ME.into(),
                principal: ME.into(),
                kind: ActorKind::Person,
                handle: "julian".into(),
                name: "Julian".into(),
                can,
                ..Default::default()
            },
        })
    }

    pub async fn channels(&self) -> Result<Vec<ChannelView>> {
        let st = self.lock();
        let mut list: Vec<ChannelView> = st
            .channels
            .iter()
            .map(|c| {
                let threads = st.msgs.iter().filter(|m| m.re.is_none() && &m.channel == c).count() as u64;
                ChannelView { path: c.clone(), threads: Some(threads), ..Default::default() }
            })
            .collect();
        list.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(list)
    }

    pub async fn threads(&self, q: ThreadsQuery) -> Result<ThreadsPage> {
        let st = self.lock();
        let text = q.text.as_ref().map(|t| t.to_lowercase());
        let mut roots: Vec<&MessageView> = st
            .msgs
            .iter()
            .filter(|m| m.re.is_none() && in_pattern(&m.channel, &q.channel))
            .filter(|m| q.label.iter().all(|l| label_matches(&m.labels, l)))
            .filter(|m| text.as_ref().is_none_or(|t| m.text.to_lowercase().contains(t)))
            .collect();
        roots.sort_by_key(|m| std::cmp::Reverse((st.activity.get(&m.id).copied().unwrap_or(0), m.id.parse::<u64>().unwrap_or(0))));
        let offset: usize = q.before.as_deref().and_then(|b| b.strip_prefix("o:")).and_then(|n| n.parse().ok()).unwrap_or(0);
        let limit = if q.limit == 0 { 50 } else { q.limit.min(500) } as usize;
        let page: Vec<ThreadSummary> = roots.iter().skip(offset).take(limit).map(|r| st.summary(r)).collect();
        let older = (offset + limit < roots.len()).then(|| format!("o:{}", offset + limit));
        Ok(ThreadsPage { threads: page, cursor: st.log.len().to_string(), older, scanned: None })
    }

    pub async fn thread(&self, id: String) -> Result<ThreadView> {
        let st = self.lock();
        let m = st.get(&id).ok_or_else(|| err(404, "message_not_found", format!("message not found: #{id}")))?;
        let root = st.get(m.root_id()).cloned().unwrap_or_else(|| m.clone());
        let replies = st.replies.get(&root.id).map(|v| v.iter().map(|&i| st.msgs[i].clone()).collect()).unwrap_or_default();
        Ok(ThreadView { message: root, replies, cursor: st.log.len().to_string() })
    }

    pub async fn tasks(&self, q: TasksQuery) -> Result<TasksPage> {
        let st = self.lock();
        let now = now_ms();
        let mut tasks: Vec<(i64, ThreadSummary)> = st
            .msgs
            .iter()
            .enumerate()
            .filter(|(_, m)| m.re.is_none() && q.channel.as_ref().is_none_or(|c| in_pattern(&m.channel, c)))
            .filter_map(|(i, m)| m.task.as_ref().map(|t| (i, m, t.state_now(now))))
            .filter(|(_, _, state)| match q.state.as_deref() {
                None | Some("open") => state.is_open(),
                Some("all") => true,
                Some(s) => state.as_str() == s,
            })
            .map(|(i, m, _)| (if q.latest { st.activity.get(&m.id).copied().unwrap_or(st.created[i]) } else { st.created[i] }, st.summary(m)))
            .collect();
        tasks.sort_by_key(|(at, _)| *at);
        if q.latest && q.limit > 0 {
            // The latest active, the latest last.
            let n = tasks.len().saturating_sub(q.limit as usize);
            tasks.drain(..n);
        }
        Ok(TasksPage { tasks: tasks.into_iter().map(|(_, s)| s).collect(), cursor: st.log.len().to_string() })
    }

    pub async fn actors(&self, ids: Vec<String>) -> Result<Vec<ActorView>> {
        let st = self.lock();
        let mut out: Vec<ActorView> = if ids.is_empty() { st.actors.values().cloned().collect() } else { ids.iter().filter_map(|id| st.actors.get(id).cloned()).collect() };
        out.sort_by(|a, b| a.handle.cmp(&b.handle));
        Ok(out)
    }

    pub async fn recent(&self, last: u32) -> Result<EventsPage> {
        let st = self.lock();
        let n = (last.clamp(1, 100) as usize).min(st.log.len());
        let events = st.log[st.log.len() - n..]
            .iter()
            .map(|e| {
                let mut e = e.clone();
                // Each comes with its message as it is now.
                if let Some(m) = &e.message {
                    e.message = st.get(&m.id).cloned();
                }
                e
            })
            .collect();
        Ok(EventsPage { events, cursor: st.log.len().to_string() })
    }

    pub fn live(&self, after: Option<String>) -> UnboundedReceiver<LiveItem> {
        let (tx, rx) = unbounded_channel();
        let _ = tx.send(LiveItem::State(LiveState::Connecting));
        {
            let mut st = self.lock();
            // Replay what came after the cursor, then follow.
            if let Some(from) = after.and_then(|a| a.parse::<usize>().ok()) {
                for e in st.log.iter().skip(from) {
                    let _ = tx.send(LiveItem::Event(Box::new(e.clone())));
                }
            }
            st.subs.push(tx.clone());
        }
        let _ = tx.send(LiveItem::State(LiveState::Live));
        let inner = self.inner.clone();
        tokio::spawn(async move {
            loop {
                let wait = {
                    let mut st = inner.lock().unwrap_or_else(|e| e.into_inner());
                    2_500 + st.rand() % 2_500
                };
                tokio::time::sleep(Duration::from_millis(wait)).await;
                if tx.is_closed() {
                    break;
                }
                let mut st = inner.lock().unwrap_or_else(|e| e.into_inner());
                tick(&mut st, now_ms());
            }
        });
        rx
    }

    pub async fn post(&self, req: PostReq) -> Result<Posted> {
        self.delay().await;
        let mut st = self.lock();
        let text = req.text.trim_end().to_string();
        if text.is_empty() {
            return Err(err(400, "invalid_request", "text: a message needs text"));
        }
        if text.chars().count() > 10_000 {
            return Err(err(400, "text_too_long", "text: at most 10,000 characters"));
        }
        if req.labels.keys().any(|k| k.starts_with("board.")) {
            return Err(err(400, "reserved_label", "labels under board. are the board's own"));
        }
        // The same idempotency key answers the post it made.
        if let Some(m) = st.posts.get(&req.id).and_then(|id| st.get(id)) {
            return Ok(Posted { message: m.clone(), mentions: vec![] });
        }
        let (settled, mentions) = st.settle_mentions(&text);
        let writer = st.writer();
        let at = now_ms();
        let id = match &req.to {
            PostTo::Channel(c) => {
                if !valid_channel(c) {
                    return Err(err(400, "invalid_request", format!("channel: {c} isn't a channel path")));
                }
                st.add(c, None, &writer, &settled, at)
            }
            PostTo::Reply(re) => {
                if st.get(re).is_none() {
                    return Err(err(404, "message_not_found", format!("message not found: #{re}")));
                }
                st.add("", Some(re), &writer, &settled, at)
            }
        };
        st.posts.insert(req.id.clone(), id.clone());
        let labels = req.labels.clone();
        st.set(&id, |m| {
            m.labels = labels;
            m.no_sync = req.no_sync;
        });
        st.posted(&id, at);
        let message = st.get(&id).cloned().unwrap_or_default();
        Ok(Posted { message, mentions })
    }

    pub async fn edit(&self, id: String, text: String, revision: Option<u64>) -> Result<()> {
        self.delay().await;
        let mut st = self.lock();
        let m = st.get(&id).cloned().ok_or_else(|| err(404, "message_not_found", format!("message not found: #{id}")))?;
        if m.deleted {
            return Err(err(400, "message_deleted", "it was deleted"));
        }
        if !st.can_change(&m) {
            return Err(err(403, "forbidden", "only its author edits a message"));
        }
        if revision.is_some_and(|r| r != m.revision) {
            return Err(err(409, "revision_conflict", "it changed since you read it"));
        }
        let (settled, _) = st.settle_mentions(&text);
        let v = st.bump();
        let at = now_ms();
        st.set(&id, |m| {
            m.text = settled.clone();
            m.blocks = blocks_in(&settled);
            m.version = v;
            m.revision += 1;
            m.edited_at = Some(iso_from_ms(at));
        });
        let writer = st.writer();
        st.emit("message.edited", at, &writer, json!({ "id": id, "text": settled }), Some(&id));
        Ok(())
    }

    pub async fn delete(&self, id: String, revision: Option<u64>) -> Result<()> {
        self.delay().await;
        let mut st = self.lock();
        let m = st.get(&id).cloned().ok_or_else(|| err(404, "message_not_found", format!("message not found: #{id}")))?;
        if !st.can_change(&m) {
            return Err(err(403, "forbidden", "only its author deletes a message"));
        }
        if revision.is_some_and(|r| r != m.revision) {
            return Err(err(409, "revision_conflict", "it changed since you read it"));
        }
        let v = st.bump();
        let at = now_ms();
        st.set(&id, |m| {
            m.deleted = true;
            m.text.clear();
            m.blocks.clear();
            m.reactions.clear();
            m.attachments.clear();
            m.links.clear();
            m.labels.retain(|k, _| k.starts_with("board."));
            m.version = v;
            m.revision += 1;
            if let Some(t) = &mut m.task
                && t.state != TaskState::Completed {
                    t.state = TaskState::Canceled;
                    t.reason = Some("deleted".into());
                }
        });
        let writer = st.writer();
        st.emit("message.deleted", at, &writer, json!({ "id": id }), Some(&id));
        Ok(())
    }

    pub async fn react(&self, id: String, emoji: String, remove: bool) -> Result<()> {
        self.delay().await;
        let mut st = self.lock();
        let m = st.get(&id).ok_or_else(|| err(404, "message_not_found", format!("message not found: #{id}")))?;
        if m.deleted {
            return Err(err(400, "message_deleted", "it was deleted"));
        }
        let writer = st.writer();
        react_as(&mut st, &id, &writer, &emoji, remove, now_ms());
        Ok(())
    }

    pub async fn label(&self, id: String, set: Labels, unset: Vec<String>) -> Result<()> {
        self.delay().await;
        let mut st = self.lock();
        if set.keys().chain(unset.iter()).any(|k| k.starts_with("board.")) {
            return Err(err(400, "reserved_label", "labels under board. are the board's own"));
        }
        let m = st.get(&id).ok_or_else(|| err(404, "message_not_found", format!("message not found: #{id}")))?;
        if m.deleted {
            return Err(err(400, "message_deleted", "it was deleted"));
        }
        let writer = st.writer();
        label_as(&mut st, &id, &writer, set, unset, now_ms());
        Ok(())
    }

    pub async fn task(&self, id: String, op: TaskOp) -> Result<TaskOutcome> {
        self.delay().await;
        let mut st = self.lock();
        let now = now_ms();
        let m = st.get(&id).cloned().ok_or_else(|| err(404, "message_not_found", format!("message not found: #{id}")))?;
        let root_id = m.root_id().to_string();
        let task = st.get(&root_id).and_then(|r| r.task.clone()).ok_or_else(|| err(404, "not_a_task", "that thread isn't a task"))?;
        let writer = st.writer();
        let held = |claim: &TaskClaim, st: &State| -> Result<()> {
            let ok = st.claims.get(&root_id).is_some_and(|c| c.epoch == claim.epoch && c.token == claim.token)
                && task.state == TaskState::Claimed
                && task.lease_left_ms(now).is_some_and(|left| left > 0);
            if ok { Ok(()) } else { Err(err(409, "claim_lost", "that claim no longer holds the task")) }
        };
        let mut outcome = TaskOutcome::default();
        let (kind, payload): (&str, serde_json::Value) = match op {
            TaskOp::Claim { token, lease_s } => {
                match task.state_now(now) {
                    TaskState::Ready => {}
                    TaskState::Claimed => return Err(err(409, "task_claimed", "someone holds it")),
                    TaskState::Waiting => return Err(err(409, "task_waiting", "it waits for other tasks")),
                    TaskState::Blocked => return Err(err(409, "task_blocked", "it's held for a person")),
                    _ => return Err(err(409, "task_finished", "it's finished")),
                }
                if task.for_actor.as_ref().is_some_and(|f| f != &writer) {
                    return Err(err(409, "task_assigned", "it's assigned to someone else"));
                }
                let until = iso_from_ms(now + lease_s.map_or(LEASE_MS, |s| (s as i64 * 1000).min(LEASE_MS)));
                let epoch = task.epoch + 1;
                let claim = TaskClaim { epoch, token, until: until.clone() };
                st.claims.insert(root_id.clone(), claim.clone());
                outcome.claim = Some(claim);
                let w = writer.clone();
                st.task_change(&root_id, |t| {
                    t.state = TaskState::Claimed;
                    t.epoch = epoch;
                    t.claim = Some(ClaimView { actor: w, until: until.clone() });
                });
                ("task.claimed", json!({ "id": root_id, "epoch": epoch, "until": until }))
            }
            TaskOp::Renew { claim } => {
                held(&claim, &st)?;
                let until = iso_from_ms(now + LEASE_MS);
                let renewed = TaskClaim { until: until.clone(), ..claim };
                st.claims.insert(root_id.clone(), renewed.clone());
                outcome.claim = Some(renewed);
                st.task_change(&root_id, |t| {
                    if let Some(c) = &mut t.claim {
                        c.until = until.clone();
                    }
                });
                ("task.renewed", json!({ "id": root_id, "until": until }))
            }
            TaskOp::Release { claim } => {
                held(&claim, &st)?;
                st.claims.remove(&root_id);
                st.task_change(&root_id, |t| {
                    t.state = TaskState::Ready;
                    t.claim = None;
                });
                ("task.released", json!({ "id": root_id }))
            }
            TaskOp::Complete { claim, result } => {
                held(&claim, &st)?;
                st.claims.remove(&root_id);
                let r = result.clone();
                st.task_change(&root_id, |t| {
                    t.state = TaskState::Completed;
                    t.claim = None;
                    t.result = r;
                });
                ("task.completed", json!({ "id": root_id, "result": result }))
            }
            TaskOp::Fail { claim, reason } => {
                held(&claim, &st)?;
                st.claims.remove(&root_id);
                let r = reason.clone();
                st.task_change(&root_id, |t| {
                    t.state = TaskState::Failed;
                    t.claim = None;
                    t.reason = Some(r);
                });
                ("task.failed", json!({ "id": root_id, "reason": reason }))
            }
            TaskOp::Block { reason, claim } => {
                if let Some(c) = &claim {
                    held(c, &st)?;
                }
                if !task.state.is_open() {
                    return Err(err(409, "task_finished", "it's finished"));
                }
                st.claims.remove(&root_id);
                let r = reason.clone();
                st.task_change(&root_id, |t| {
                    t.state = TaskState::Blocked;
                    t.claim = None;
                    t.blocked = Some(BlockedView { kind: Some("person".into()), reason: r });
                });
                ("task.blocked", json!({ "id": root_id, "reason": reason }))
            }
            TaskOp::Unblock => {
                st.task_change(&root_id, |t| {
                    if t.state == TaskState::Blocked {
                        t.state = if t.needs.is_empty() { TaskState::Ready } else { TaskState::Waiting };
                        t.blocked = None;
                    }
                });
                ("task.unblocked", json!({ "id": root_id }))
            }
            TaskOp::Reopen => {
                if task.state != TaskState::Failed {
                    return Err(err(409, "task_finished", "only a failed task reopens"));
                }
                st.task_change(&root_id, |t| {
                    t.state = TaskState::Ready;
                    t.reason = None;
                });
                ("task.reopened", json!({ "id": root_id }))
            }
            TaskOp::Cancel { reason } => {
                if matches!(task.state, TaskState::Completed | TaskState::Canceled) {
                    return Err(err(409, "task_finished", "it's finished"));
                }
                st.claims.remove(&root_id);
                let r = reason.clone();
                st.task_change(&root_id, |t| {
                    t.state = TaskState::Canceled;
                    t.claim = None;
                    t.reason = Some(r);
                });
                ("task.canceled", json!({ "id": root_id, "reason": reason }))
            }
        };
        st.emit(kind, now, &writer, payload, Some(&root_id));
        if kind == "task.completed" {
            st.ready_dependents(now);
        }
        outcome.task = st.get(&root_id).cloned();
        Ok(outcome)
    }
}

impl DemoBackend {
    pub async fn create_task(&self, req: CreateTaskReq) -> Result<Posted> {
        self.delay().await;
        let mut st = self.lock();
        let text = req.text.trim_end().to_string();
        if text.is_empty() {
            return Err(err(400, "invalid_request", "text: a task needs text"));
        }
        if text.chars().count() > 10_000 {
            return Err(err(400, "text_too_long", "text: at most 10,000 characters"));
        }
        if req.labels.keys().any(|k| k.starts_with("board.")) {
            return Err(err(400, "reserved_label", "labels under board. are the board's own"));
        }
        if !valid_channel(&req.channel) {
            return Err(err(400, "invalid_request", format!("channel: {} isn't a channel path", req.channel)));
        }
        if let Some(m) = st.posts.get(&req.id).and_then(|id| st.get(id)) {
            return Ok(Posted { message: m.clone(), mentions: vec![] });
        }
        for n in &req.needs {
            if st.get(n).and_then(|m| m.task.as_ref()).is_none() {
                return Err(err(400, "invalid_request", format!("needs: #{n} isn't a task")));
            }
        }
        let (settled, mentions) = st.settle_mentions(&text);
        let writer = st.writer();
        let at = now_ms();
        let id = st.add(&req.channel, None, &writer, &settled, at);
        st.posts.insert(req.id.clone(), id.clone());
        let open = req.needs.iter().any(|n| st.get(n).and_then(|m| m.task.as_ref()).is_none_or(|t| t.state != TaskState::Completed));
        let labels = req.labels.clone();
        st.set(&id, |m| m.labels = labels);
        st.task(&id, &writer, if open { TaskState::Waiting } else { TaskState::Ready }, |t| {
            t.for_actor = req.for_actor.clone();
            t.needs = req.needs.clone();
        });
        st.posted(&id, at);
        st.emit("task.created", at, &writer, json!({ "id": id }), Some(&id));
        let message = st.get(&id).cloned().unwrap_or_default();
        Ok(Posted { message, mentions })
    }
}

impl Default for DemoBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl State {
    fn task_change(&mut self, id: &str, change: impl FnOnce(&mut TaskView)) {
        let v = self.bump();
        self.set(id, |m| {
            m.version = v;
            if let Some(t) = &mut m.task {
                change(t);
                m.labels.insert("board.task".into(), t.state.as_str().into());
            }
        });
    }
}

fn react_as(st: &mut State, id: &str, actor: &str, emoji: &str, remove: bool, at: i64) {
    let v = st.bump();
    let mut changed = false;
    st.set(id, |m| {
        let list = m.reactions.entry(emoji.to_string()).or_default();
        let has = list.iter().any(|a| a == actor);
        if remove && has {
            list.retain(|a| a != actor);
            changed = true;
        } else if !remove && !has {
            list.push(actor.to_string());
            changed = true;
        }
        if list.is_empty() {
            m.reactions.remove(emoji);
        }
        if changed {
            m.version = v;
        }
    });
    if changed {
        let kind = if remove { "reaction.removed" } else { "reaction.added" };
        st.emit(kind, at, actor, json!({ "id": id, "emoji": emoji, "by": by(actor) }), Some(id));
    }
}

fn label_as(st: &mut State, id: &str, actor: &str, set: Labels, unset: Vec<String>, at: i64) {
    let v = st.bump();
    let (s, u) = (set.clone(), unset.clone());
    st.set(id, |m| {
        for (k, val) in s {
            m.labels.insert(k, val);
        }
        for k in &u {
            m.labels.remove(k);
        }
        m.version = v;
    });
    st.emit("labels.changed", at, actor, json!({ "id": id, "set": set, "unset": unset, "by": by(actor) }), Some(id));
}

fn label_matches(labels: &Labels, filter: &str) -> bool {
    match filter.split_once('=') {
        None => labels.contains_key(filter),
        Some((k, vals)) => labels.get(k).is_some_and(|v| vals.split('|').any(|x| x == v)),
    }
}

fn valid_channel(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= 2048
        && c.split('/').all(|seg| {
            seg.chars().next().is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
                && seg.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
        })
}

/// One step of the script that keeps the demo live.
fn tick(st: &mut State, now: i64) {
    st.step += 1;
    match st.step % 10 {
        0 | 4 => {
            const LINES: [&str; 6] = [
                "复现成功：只在 **缓存命中** 时出现，冷构建正常。",
                "根因：\x60.next/cache\x60 恢复后覆盖了 \x60BUILD_ID\x60。已在 #482 修复。",
                "Preview 部署通过，等待 review → @[vercel:user:u_ada]",
                "已合并到 main，正在推送到 production…",
                "Production 恢复正常 ✅ 错误率从 4.2% 降到 0.0%",
                "Postmortem 草稿已写好，周五 retro 讨论。",
            ];
            let line = LINES[st.progress % LINES.len()];
            st.progress += 1;
            let incident = st.incident.clone();
            let id = st.add("", Some(&incident), CLAUDE, line, now);
            st.posted(&id, now);
        }
        1 | 5 => {
            let recent: Vec<String> = st.msgs.iter().rev().filter(|m| !m.deleted && m.channel != "ci/builds").take(12).map(|m| m.id.clone()).collect();
            if recent.is_empty() {
                return;
            }
            let id = st.pick(&recent).clone();
            let who = *st.pick(&[ADA, LILEI, HMM, CODEX, CLAUDE]);
            let emoji = *st.pick(&["eyes", "thumbs_up", "rocket", "tada", "heart", "white_check_mark"]);
            react_as(st, &id, who, emoji, false, now);
        }
        2 => {
            st.build_no += 1;
            let n = st.build_no;
            let failed = n.is_multiple_of(7);
            let secs = 60 + st.rand() % 180;
            let sha = format!("{:07x}", st.rand() & 0xFFF_FFFF);
            let text = if failed {
                format!("build #{n} ✗ failed in {}m{}s on main@{sha}\n\n{FENCE}\nError: 3 tests failed in packages/board/test/sse.test.ts\n{FENCE}", secs / 60, secs % 60)
            } else {
                format!("build #{n} ✓ passed in {}m{}s on main@{sha}", secs / 60, secs % 60)
            };
            let id = st.add("ci/builds", None, CI, &text, now);
            st.set(&id, |m| {
                m.labels.insert("status".into(), if failed { "failed" } else { "passed" }.into());
            });
            st.posted(&id, now);
        }
        3 => {
            // Task progress: an agent finishes what it holds, or takes the oldest ready task.
            let claimed = st.msgs.iter().find(|m| m.task.as_ref().is_some_and(|t| t.state == TaskState::Claimed && t.claim.as_ref().is_some_and(|c| c.actor == CODEX))).map(|m| m.id.clone());
            if let Some(id) = claimed {
                st.task_change(&id, |t| {
                    t.state = TaskState::Completed;
                    t.claim = None;
                    t.result = Some("done — see PR #490".into());
                });
                st.emit("task.completed", now, CODEX, json!({ "id": id, "result": "done — see PR #490" }), Some(&id));
                st.ready_dependents(now);
            } else if let Some(id) = st.msgs.iter().find(|m| m.task.as_ref().is_some_and(|t| t.state_now(now) == TaskState::Ready && t.for_actor.is_none())).map(|m| m.id.clone()) {
                let until = iso_from_ms(now + LEASE_MS);
                st.task_change(&id, |t| {
                    t.state = TaskState::Claimed;
                    t.epoch += 1;
                    t.claim = Some(ClaimView { actor: CODEX.into(), until: until.clone() });
                });
                st.emit("task.claimed", now, CODEX, json!({ "id": id, "until": until }), Some(&id));
            }
        }
        8 => {
            // The roadmap moves: one card a step along todo → doing → review → done.
            let cards: Vec<(String, String)> = st
                .msgs
                .iter()
                .filter(|m| m.channel == "roadmap" && m.re.is_none())
                .filter_map(|m| m.labels.get("status").filter(|s| s.as_str() != "done").map(|s| (m.id.clone(), s.clone())))
                .collect();
            if cards.is_empty() {
                return;
            }
            let (id, status) = st.pick(&cards).clone();
            let next = match status.as_str() {
                "todo" => "doing",
                "doing" => "review",
                _ => "done",
            };
            let who = *st.pick(&[CLAUDE, CODEX, ADA]);
            let set: Labels = [("status".to_string(), next.to_string())].into_iter().collect();
            label_as(st, &id, who, set, vec![], now);
        }
        9 => {
            // Now and then someone opens a task.
            const NEW: [(&str, &str, &str); 4] = [
                (ADA, "work", "Investigate p99 spike on /api/search"),
                (LILEI, "work", "整理 v2.4 的发布清单"),
                (HMM, "security", "Review new OAuth scopes for the Slack app"),
                (ADA, "dev", "Flaky: board-client live reconnect test"),
            ];
            if st.made >= NEW.len() || st.step % 20 != 9 {
                return;
            }
            let (who, channel, text) = NEW[st.made];
            st.made += 1;
            let id = st.add(channel, None, who, text, now);
            st.task(&id, who, TaskState::Ready, |_| {});
            st.set(&id, |m| {
                m.labels.insert("priority".into(), "p2".into());
            });
            st.posted(&id, now);
            st.emit("task.created", now, who, json!({ "id": id }), Some(&id));
        }
        6 => {
            let incident = st.incident.clone();
            let next = match st.get(&incident).and_then(|m| m.labels.get("status")).map(String::as_str) {
                Some("open") => "fixing",
                Some("fixing") => "resolved",
                _ => "open",
            };
            let set: Labels = [("status".to_string(), next.to_string())].into_iter().collect();
            label_as(st, &incident, CLAUDE, set, vec![], now);
        }
        _ => {
            const CHAT: [(&str, &str); 5] = [
                (LILEI, "今天的发布窗口是 16:00–17:00，有阻塞问题请提前说。"),
                (MALTE, "Customer confirms dashboards are fast again — thanks all!"),
                (HMM, "数据库迁移脚本已经准备好，等 DBA 审核。"),
                (ADA, "@[vercel:user:u_julian] 修复已上线，帮忙确认一下 EU 集群？"),
                (CODEX, "Nightly dependency scan: 0 critical, 2 moderate (undici, semver)."),
            ];
            let (who, text) = *st.pick(&CHAT);
            let id = st.add("general", None, who, text, now);
            if who == MALTE {
                st.set(&id, |m| m.from = Some("slack".into()));
            }
            st.posted(&id, now);
        }
    }
}

/// The demo board's starting state, around `now`.
fn seed(st: &mut State, now: i64) {
    let people = [
        actor(ME, ActorKind::Person, "julian", "Julian", None, None),
        actor(CLAUDE, ActorKind::Agent, "julian/claude", "claude", Some(("julian", None)), None),
        actor(ADA, ActorKind::Person, "ada", "Ada", None, None),
        actor(LILEI, ActorKind::Person, "lilei", "李雷", None, None),
        actor(HMM, ActorKind::Person, "hanmeimei", "韩梅梅", None, None),
        actor(CODEX, ActorKind::Agent, "hanmeimei/codex", "codex", Some(("韩梅梅", None)), None),
        actor(WWW, ActorKind::Deployment, "www", "www", Some(("www", Some("production"))), None),
        actor(CI, ActorKind::Workflow, "acme/web", "ci.yml", None, None),
        actor(MALTE, ActorKind::External, "support/malte", "Malte", Some(("support", Some("production"))), Some("slack")),
    ];
    for a in people {
        st.actors.insert(a.id.clone(), a);
    }
    for c in ["general", "dev", "design", "roadmap", "www/errors-www", "www/production", "work", "security", "ci/builds"] {
        st.channels.push(c.into());
    }
    let ago = |ms: i64| now - ms;

    // ci/builds: 2,000 builds with 4 steps each — 10,000 messages for scrolling and memory checks.
    for i in 0..2000i64 {
        let at = ago((2000 - i) * 10 * MIN + 3 * MIN);
        let n = i + 1;
        let failed = n % 17 == 0;
        let text = if failed { format!("build #{n} ✗ failed on main@{:07x}", (n * 2654435761) & 0xFFF_FFFF) } else { format!("build #{n} ✓ passed in {}m{:02}s on main@{:07x}", 1 + n % 4, n % 60, (n * 2654435761) & 0xFFF_FFFF) };
        let root = st.add("ci/builds", None, CI, &text, at);
        st.set(&root, |m| {
            m.labels.insert("status".into(), if failed { "failed" } else { "passed" }.into());
        });
        for (k, step) in ["install ✓ 14s", "lint ✓ 9s", "test ✓ 312 passed", "deploy ✓ preview ready"].iter().enumerate() {
            st.add("", Some(&root), CI, &format!("step {step}"), at + (k as i64 + 1) * 20_000);
        }
    }

    // general
    let plan = st.add("general", None, LILEI, "本周发布计划\n\n1. **v2.3** 灰度 10% → 50% → 100%\n2. 迁移缓存键（见 #work 的任务）\n3. 修复 \x60flaky\x60 测试\n\n> 有问题直接在话题里回复，周五前确认。", ago(3 * DAY));
    st.set(&plan, |m| {
        m.labels.insert("plan".into(), "w49".into());
        m.reactions.insert("thumbs_up".into(), vec![ADA.into(), HMM.into(), CLAUDE.into()]);
        m.reactions.insert("tada".into(), vec![ME.into()]);
    });
    st.add("", Some(&plan), ADA, "v2.3 的 changelog 我来写", ago(3 * DAY - 2 * HOUR));
    let q = st.add("", Some(&plan), HMM, "缓存键迁移需要停写 5 分钟，安排在周四凌晨？", ago(2 * DAY));
    st.add("", Some(&q), LILEI, "@[vercel:user:u_hmm] 可以，周四 02:00。说明：这次发布我们会先在内部环境验证一周，然后再逐步放量。如果发现任何回归，请第一时间在本频道反馈，并附上复现步骤、截图和相关日志，谢谢大家的配合！", ago(2 * DAY - HOUR));
    let eu = st.add("general", None, MALTE, "Hey team — customers on the EU cluster report slow dashboard loads since this morning. Anything on your side?", ago(5 * HOUR));
    st.set(&eu, |m| {
        m.from = Some("slack".into());
        m.links.push(LinkView { url: "https://acme.slack.com/archives/C0123/p1764600000".into(), ..Default::default() });
    });
    st.add("", Some(&eu), ME, "Looking into it — 我们在 www/errors-www 跟进。", ago(4 * HOUR));
    let thanks = st.add("", Some(&eu), MALTE, "Thanks!", ago(4 * HOUR - 5 * MIN));
    st.set(&thanks, |m| m.from = Some("slack".into()));
    let retro = st.add("general", None, ME, "提醒：周五 16:00 retro，议题见 [doc](https://acme.notion.site/retro-w49)。", ago(DAY));
    st.set(&retro, |m| m.schedule = Some(ScheduleRef { id: "s3".into(), n: 2 }));

    // dev
    st.add("dev", None, CI, &format!("main 合并：\n\n{FENCE}json#git-commit@1\n{{\"sha\":\"a1b2c3d4e5f60718293a4b5c6d7e8f9012345678\",\"title\":\"fix(sse): resume from Last-Event-ID after the 280s close\"}}\n{FENCE}"), ago(6 * HOUR));
    let perf = st.add("dev", None, CLAUDE, "## 性能基线\n\n| 指标 | 之前 | 之后 |\n|---|---|---|\n| p50 | 182ms | 96ms |\n| p99 | 1.2s | 410ms |\n\n结论：*SSE 续传* 修复后长尾明显下降。", ago(2 * HOUR));
    st.set(&perf, |m| {
        m.reactions.insert("rocket".into(), vec![ADA.into(), LILEI.into()]);
    });
    st.add("", Some(&perf), ADA, "nice! 能把火焰图附上吗？", ago(HOUR));
    let flame = st.add("", Some(&perf), CLAUDE, "附上了，热点在 JSON 解析。", ago(50 * MIN));
    st.set(&flame, |m| m.attachments.push(Attachment { id: "att_1".into(), name: "flamegraph.svg".into(), mime: "image/svg+xml".into(), size: 48_211 }));
    let wait = st.add("dev", None, ADA, "有人知道 \x60vb tasks claim --wait\x60 在 Vercel 的 board 上最多等多久吗？", ago(30 * MIN));
    let ans = st.add("", Some(&wait), HMM, "25 秒，然后返回 null，客户端需要再问一次（见 http.md）。", ago(20 * MIN));
    st.set(&ans, |m| {
        m.edited_at = Some(iso_from_ms(ago(18 * MIN)));
        m.revision = 2;
    });
    let load = st.add("dev", None, CI, "Load test: 1,000 replies in one thread", ago(7 * DAY));
    for i in 0..1000i64 {
        st.add("", Some(&load), CI, &format!("tick {i}: p50={}ms p99={}ms rps={}", 80 + i % 40, 300 + (i * 7) % 200, 1200 + (i * 13) % 300), ago(7 * DAY) + i * 1000);
    }

    // design
    let spec = st.add("design", None, ADA, "New sidebar spec — [Figma](https://figma.com/file/abc123/sidebar) — feedback welcome.\n\n- density: *compact* / *comfortable*\n- unread dots, not counts, for muted channels", ago(3 * DAY));
    st.add("", Some(&spec), LILEI, "中文界面里「话题」比「线程」更好理解 👍", ago(2 * DAY));

    // www/errors-www: the live incident
    let old = st.add("www/errors-www", None, ADA, "Sentry: TypeError in /api/checkout (12 events)", ago(2 * DAY));
    st.set(&old, |m| {
        m.labels.insert("status".into(), "resolved".into());
    });
    st.add("", Some(&old), HMM, "已修复，见 #471。", ago(2 * DAY - HOUR));
    let gone = st.add("", Some(&old), LILEI, "(deleted)", ago(2 * DAY - 50 * MIN));
    st.set(&gone, |m| {
        m.deleted = true;
        m.text.clear();
    });
    let incident = st.add("www/errors-www", None, ADA, &format!("deploy failed on www@b4c5d6\n\n{FENCE}\nError: ENOENT: no such file or directory, open '/vercel/path0/.next/BUILD_ID'\n    at Object.openSync (node:fs:573:3)\n{FENCE}\n\n@[vercel:user:u_julian] 你能帮忙看看吗？"), ago(40 * MIN));
    st.set(&incident, |m| {
        m.labels.insert("status".into(), "open".into());
        m.labels.insert("severity".into(), "high".into());
        m.reactions.insert("eyes".into(), vec![CLAUDE.into(), LILEI.into()]);
    });
    st.incident = incident.clone();
    st.add("", Some(&incident), CLAUDE, "looking — 先拉一下构建日志", ago(35 * MIN));
    st.add("", Some(&incident), WWW, &format!("Deployment failed\n\n{FENCE}json#vercel-deployment@1\n{{\"url\":\"https://www-b4c5d6-acme.vercel.app\",\"gitSha\":\"b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7\"}}\n{FENCE}"), ago(30 * MIN));
    let cause = st.add("", Some(&incident), CLAUDE, "找到原因：\x60BUILD_ID\x60 在缓存恢复后被覆盖。修复思路：\n\n- 构建前清理 \x60.next/cache\x60\n- 缓存键加入 \x60NEXT_BUILD_ID\x60", ago(12 * MIN));
    st.add("", Some(&cause), LILEI, "这个改动要同步到 v2.3 分支吗？", ago(8 * MIN));

    // www/production
    let promo = st.add("www/production", None, WWW, &format!("Promoted to production\n\n{FENCE}json#vercel-deployment@1\n{{\"url\":\"https://www-acme.vercel.app\",\"gitSha\":\"9f8e7d6c5b4a39281706f5e4d3c2b1a098765432\"}}\n{FENCE}"), ago(HOUR));
    st.add("", Some(&promo), ADA, "Looks good, latency back to normal in US-East.", ago(55 * MIN));

    // security
    let cve = st.add("security", None, HMM, "CVE-2026-1234 影响 \x60undici < 7.1\x60\n\n**处理**：所有项目在本周内升级。", ago(2 * DAY));
    st.set(&cve, |m| {
        m.labels.insert("severity".into(), "critical".into());
        m.labels.insert("status".into(), "open".into());
    });
    st.add("", Some(&cve), CODEX, "已扫描 14 个仓库，3 个受影响：\n\n- acme/web\n- acme/api\n- acme/docs", ago(2 * DAY - 3 * HOUR));

    // work: a task in every state
    let t2 = st.add("work", None, ME, "Fix flaky test in packages/board/test/sse.test.ts", ago(DAY));
    st.task(&t2, ME, TaskState::Ready, |t| t.for_actor = Some(CLAUDE.into()));
    let t1 = st.add("work", None, ME, "迁移缓存键到 v2 格式", ago(DAY - HOUR));
    st.task(&t1, ME, TaskState::Waiting, |t| t.needs = vec![t2.clone()]);
    let t3 = st.add("work", None, LILEI, "Release notes for v2.3", ago(5 * HOUR));
    st.task(&t3, LILEI, TaskState::Claimed, |t| {
        t.epoch = 1;
        t.claim = Some(ClaimView { actor: CLAUDE.into(), until: iso_from_ms(now + 3 * MIN + 12_000) });
    });
    st.add("", Some(&t3), CLAUDE, "claimed — 正在整理 changelog。", ago(4 * HOUR));
    let t4 = st.add("work", None, HMM, "需要人工审核：数据库迁移脚本", ago(3 * HOUR));
    st.task(&t4, HMM, TaskState::Blocked, |t| t.blocked = Some(BlockedView { kind: Some("review".into()), reason: "需要 DBA 审核 DROP COLUMN".into() }));
    let t5 = st.add("work", None, ADA, "升级 next 到 16.2", ago(2 * DAY));
    st.task(&t5, ADA, TaskState::Completed, |t| {
        t.epoch = 1;
        t.result = Some("merged in #480".into());
    });
    let t6 = st.add("work", None, HMM, "e2e: checkout flow on Safari", ago(DAY + 2 * HOUR));
    st.task(&t6, HMM, TaskState::Failed, |t| {
        t.epoch = 2;
        t.reason = Some("timeout after 15m".into());
    });
    let t7 = st.add("work", None, ADA, "旧的监控面板下线", ago(4 * DAY));
    st.task(&t7, ADA, TaskState::Canceled, |t| t.reason = Some("superseded by #482".into()));
    let t8 = st.add("work", None, ME, "Triage EU latency report", ago(4 * HOUR));
    st.task(&t8, ME, TaskState::Ready, |_| {});
    let t9 = st.add("security", None, ADA, "Audit grants for preview deployments", ago(3 * HOUR));
    st.task(&t9, ADA, TaskState::Ready, |_| {});
    let label = |st: &mut State, id: &str, pairs: &[(&str, &str)]| {
        st.set(id, |m| {
            for (k, v) in pairs {
                m.labels.insert((*k).into(), (*v).into());
            }
        });
    };
    label(st, &t2, &[("priority", "p1"), ("area", "test")]);
    label(st, &t8, &[("priority", "p1")]);
    label(st, &t4, &[("priority", "p0")]);

    // More tasks, across channels and states, for the board.
    let undici = st.add("security", None, HMM, "升级 undici 到 7.1（acme/api）", ago(6 * HOUR));
    st.task(&undici, HMM, TaskState::Claimed, |t| {
        t.epoch = 1;
        t.claim = Some(ClaimView { actor: CODEX.into(), until: iso_from_ms(now + 4 * MIN + 48_000) });
    });
    label(st, &undici, &[("priority", "p0")]);
    st.add("", Some(&undici), CODEX, "acme/api 已升级，正在跑集成测试。", ago(20 * MIN));
    let csp = st.add("security", None, ADA, "Add CSP report-only header to www", ago(2 * DAY));
    st.task(&csp, ADA, TaskState::Waiting, |t| t.needs = vec![undici.clone()]);
    let tests = st.add("dev", None, LILEI, "补充 board.task 状态机的单元测试", ago(5 * HOUR));
    st.task(&tests, LILEI, TaskState::Ready, |_| {});
    label(st, &tests, &[("area", "test")]);
    let docs = st.add("dev", None, ME, "Docs: keyboard reference for the board layout", ago(2 * HOUR));
    st.task(&docs, ME, TaskState::Ready, |t| t.for_actor = Some(CODEX.into()));
    let waf = st.add("security", None, HMM, "Enable WAF rule for /api/checkout", ago(DAY + 5 * HOUR));
    st.task(&waf, HMM, TaskState::Blocked, |t| t.blocked = Some(BlockedView { kind: Some("person".into()), reason: "等待安全团队确认规则".into() }));
    for (ch, who, text, result, at) in [
        ("security", CODEX, "Rotate staging keys", "rotated 6 keys", ago(HOUR)),
        ("www/errors-www", HMM, "修复 /api/checkout 的 TypeError", "fixed in #471", ago(2 * DAY - HOUR)),
        ("dev", ADA, "Bump pnpm to 10.4", "merged in #476", ago(3 * DAY)),
        ("www/production", LILEI, "Lighthouse 性能回归排查", "LCP 2.1s → 1.4s", ago(DAY + 3 * HOUR)),
    ] {
        let id = st.add(ch, None, who, text, at);
        st.task(&id, who, TaskState::Completed, |t| {
            t.epoch = 1;
            t.result = Some(result.into());
        });
    }
    let backup = st.add("dev", None, CODEX, "Nightly backup verification", ago(9 * HOUR));
    st.task(&backup, HMM, TaskState::Failed, |t| {
        t.epoch = 1;
        t.reason = Some("checksum mismatch on shard 3".into());
    });

    // roadmap: threads with a workflow label, for a board grouped by `status`.
    let road: [(&str, &str, &str, &str, &str, i64); 14] = [
        ("看板：列折叠（z）", "todo", "p2", "tui", ADA, 5 * DAY),
        ("SSE 断线后的指数退避", "todo", "p1", "client", HMM, 4 * DAY),
        ("官方后端：长轮询 /events", "todo", "p0", "api", ME, 3 * DAY),
        ("导出看板为 Markdown", "todo", "p2", "tui", LILEI, 2 * DAY),
        ("看板布局（GitHub Projects 风格）", "doing", "p0", "tui", ME, 2 * DAY),
        ("自定义后端：token_cmd 鉴权链", "doing", "p1", "client", CLAUDE, DAY),
        ("命令面板模糊搜索话题", "doing", "p2", "tui", CODEX, 20 * HOUR),
        ("Store：只保留可见频道的历史", "review", "p1", "client", CLAUDE, 9 * HOUR),
        ("i18n：英文文案校对", "review", "p2", "docs", ADA, 6 * HOUR),
        ("Board protocol v1.1 draft", "review", "p1", "api", HMM, 30 * HOUR),
        ("M1：demo 后端 + 三栏界面", "done", "p0", "tui", ME, 6 * DAY),
        ("截图导出（SVG）", "done", "p2", "tui", CLAUDE, 5 * DAY),
        ("Markdown 渲染与缓存", "done", "p1", "tui", CLAUDE, 4 * DAY),
        ("实时事件按 version 去重", "done", "p1", "client", HMM, 3 * DAY),
    ];
    for (text, status, p, area, who, age) in road {
        let id = st.add("roadmap", None, who, text, ago(age));
        label(st, &id, &[("status", status), ("priority", p), ("area", area)]);
        if status == "doing" {
            st.add("", Some(&id), CLAUDE, "进行中：拆成了 3 个 PR，第一个已在 review。", ago(age / 2));
        }
    }

    // The feed: every non-bulk message's posting, in time order, so "activity" has a history.
    enum Seeded {
        Post(String),
        Other(&'static str, &'static str, serde_json::Value, String),
    }
    let mut feed: Vec<(i64, Seeded)> = (0..st.msgs.len())
        .filter(|&i| st.msgs[i].channel != "ci/builds" || st.created[i] > now - 2 * HOUR)
        .filter(|&i| !(st.msgs[i].channel == "dev" && st.msgs[i].text.starts_with("tick ")))
        .map(|i| (st.created[i], Seeded::Post(st.msgs[i].id.clone())))
        .collect();
    feed.push((ago(34 * MIN), Seeded::Other("reaction.added", LILEI, json!({ "id": incident, "emoji": "eyes" }), incident.clone())));
    feed.push((ago(4 * HOUR - MIN), Seeded::Other("task.claimed", CLAUDE, json!({ "id": t3 }), t3.clone())));
    feed.push((ago(2 * HOUR), Seeded::Other("task.blocked", HMM, json!({ "id": t4, "reason": "需要 DBA 审核 DROP COLUMN" }), t4.clone())));
    feed.sort_by_key(|(at, _)| *at);
    for (at, item) in feed {
        match item {
            Seeded::Post(id) => st.posted(&id, at),
            Seeded::Other(kind, who, payload, id) => st.emit(kind, at, who, payload, Some(&id)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap()
    }

    #[test]
    fn seeds_a_board() {
        let b = DemoBackend::with_clock(1_764_600_000_000).instant();
        rt().block_on(async {
            let channels = b.channels().await.unwrap();
            assert!(channels.iter().any(|c| c.path == "www/errors-www"));
            let page = b.threads(ThreadsQuery { channel: "ci/builds".into(), limit: 50, ..Default::default() }).await.unwrap();
            assert_eq!(page.threads.len(), 50);
            assert!(page.older.is_some());
            assert_eq!(page.threads[0].replies, 4);
            let tasks = b.tasks(TasksQuery { state: Some("all".into()), ..Default::default() }).await.unwrap();
            let states: std::collections::BTreeSet<_> = tasks.tasks.iter().map(|t| t.message.task.as_ref().unwrap().state).collect();
            assert_eq!(states.len(), 7, "every task state is seeded");
            let recent = b.recent(100).await.unwrap();
            assert!(recent.events.len() >= 90, "a history to show: {}", recent.events.len());
            assert!(recent.events.windows(2).all(|w| w[0].created_at <= w[1].created_at), "in time order");
        });
    }

    #[test]
    fn creates_tasks() {
        let b = DemoBackend::with_clock(now_ms()).instant();
        rt().block_on(async {
            let labels: Labels = [("priority".to_string(), "p1".to_string())].into_iter().collect();
            let req = CreateTaskReq { channel: "work".into(), text: "Ship it".into(), labels, for_actor: None, needs: vec![], id: "k9".into() };
            let p = b.create_task(req.clone()).await.unwrap();
            assert_eq!(p.message.task.as_ref().map(|t| t.state), Some(TaskState::Ready));
            assert_eq!(p.message.labels.get("board.task").map(String::as_str), Some("ready"));
            assert_eq!(p.message.labels.get("priority").map(String::as_str), Some("p1"));
            assert_eq!(b.create_task(req).await.unwrap().message.id, p.message.id, "the same key creates once");
            let doing = b.threads(ThreadsQuery { channel: "*".into(), label: vec!["status=doing".into()], limit: 200, ..Default::default() }).await.unwrap();
            assert!(doing.threads.iter().any(|t| t.message.channel == "roadmap"));
        });
    }

    #[test]
    fn writes_go_through_the_feed() {
        let b = DemoBackend::with_clock(now_ms()).instant();
        rt().block_on(async {
            let mut live = b.live(None);
            let posted = b.post(PostReq { to: PostTo::Channel("dev".into()), text: "hi @ada".into(), labels: Labels::new(), id: "k1".into(), no_sync: false }).await.unwrap();
            assert!(posted.message.text.contains("@[vercel:user:u_ada]"));
            let mut saw = false;
            while let Ok(item) = live.try_recv() {
                if let LiveItem::Event(e) = item {
                    saw |= e.kind == "message.posted" && e.message.as_ref().is_some_and(|m| m.id == posted.message.id);
                }
            }
            assert!(saw);
            // A task: claim, then complete with the claim.
            let tasks = b.tasks(TasksQuery::default()).await.unwrap();
            let ready = tasks.tasks.iter().find(|t| t.message.task.as_ref().unwrap().state == TaskState::Ready && t.message.task.as_ref().unwrap().for_actor.is_none()).unwrap();
            let id = ready.message.id.clone();
            let out = b.task(id.clone(), TaskOp::Claim { token: crate::ids::claim_token(), lease_s: None }).await.unwrap();
            let claim = out.claim.unwrap();
            let bad = TaskClaim { token: "x".into(), ..claim.clone() };
            assert_eq!(b.task(id.clone(), TaskOp::Complete { claim: bad, result: None }).await.unwrap_err().code, "claim_lost");
            let done = b.task(id, TaskOp::Complete { claim, result: Some("ok".into()) }).await.unwrap();
            assert_eq!(done.task.unwrap().task.unwrap().state, TaskState::Completed);
        });
    }

    #[test]
    fn only_authors_edit() {
        let b = DemoBackend::with_clock(now_ms()).instant();
        rt().block_on(async {
            let posted = b.post(PostReq { to: PostTo::Channel("dev".into()), text: "mine".into(), labels: Labels::new(), id: "k2".into(), no_sync: false }).await.unwrap();
            b.edit(posted.message.id.clone(), "mine, edited".into(), Some(1)).await.unwrap();
            assert_eq!(b.edit(posted.message.id.clone(), "again".into(), Some(1)).await.unwrap_err().code, "revision_conflict");
            let theirs = b.threads(ThreadsQuery { channel: "security".into(), ..Default::default() }).await.unwrap();
            let id = theirs.threads[0].message.id.clone();
            assert_eq!(b.edit(id, "nope".into(), None).await.unwrap_err().code, "forbidden");
        });
    }
}
