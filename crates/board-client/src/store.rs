//! A normalized cache of what's been read and what the feed brought, which a UI renders from.
//!
//! Snapshots and events arrive in any order; every view of a message goes through [`Store::upsert`],
//! which keeps the one with the higher `version` (build-a-ui guide, "Stay live").

use crate::mentions::MeTerms;
use crate::model::*;
use crate::time_ms;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

pub const ACTIVITY_MAX: usize = 1000;
pub const MENTIONS_MAX: usize = 500;

#[derive(Clone, Debug)]
pub struct Msg {
    pub view: MessageView,
    pub created_ms: i64,
}

#[derive(Clone, Debug, Default)]
pub struct ThreadIdx {
    pub root: String,
    pub channel: String,
    /// Known replies, oldest first.
    pub replies: Vec<String>,
    /// The board's reply count, when a summary gave one (deleted replies don't count).
    pub reply_count: u32,
    pub last_activity_ms: i64,
    /// Whether every reply has been read (a thread read), not just a summary.
    pub complete: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ChannelIdx {
    pub path: String,
    /// Root IDs, latest activity first.
    pub threads: Vec<String>,
    pub last_activity_ms: i64,
    /// The `before` for the next older page of threads.
    pub older: Option<String>,
    /// No older page is left to read.
    pub exhausted: bool,
    /// Its first page of threads has been read.
    pub loaded: bool,
    pub count_hint: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct ActivityItem {
    pub cursor: String,
    pub kind: EventKind,
    pub message_id: Option<String>,
    pub channel: Option<String>,
    pub actor_id: Option<String>,
    pub created_ms: i64,
    /// What changed, in short: an emoji, labels, a task's result or reason.
    pub detail: Option<String>,
}

/// A post on its way: shown at once, dropped when the board's copy lands.
#[derive(Clone, Debug)]
pub struct Pending {
    pub local_id: String,
    /// The actor it's posted as: the principal, or `principal+profile`.
    pub actor: String,
    pub channel: String,
    pub re: Option<String>,
    pub text: String,
    pub created_ms: i64,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Upsert {
    pub inserted: bool,
    pub changed: bool,
    /// New, not by me, and mentions me as a person.
    pub mentions_me: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StoreStats {
    pub messages: usize,
    pub threads: usize,
    pub channels: usize,
    pub actors: usize,
    pub activity: usize,
}

#[derive(Default)]
pub struct Store {
    msgs: HashMap<String, Msg>,
    threads: HashMap<String, ThreadIdx>,
    channels: BTreeMap<String, ChannelIdx>,
    actors: HashMap<String, ActorView>,
    activity: VecDeque<ActivityItem>,
    mentions: VecDeque<String>,
    mention_set: HashSet<String>,
    pending: Vec<Pending>,
    me: Option<Me>,
    me_terms: MeTerms,
    /// The feed's latest cursor: where a reconnect reads on from.
    pub cursor: Option<String>,
    generation: u64,
}

/// A text with each mention as a bare `@`: the board writes a typed `@ada` that names one actor as
/// `@[their-id]`, so a pending post and its landed copy compare equal this way.
pub fn unmentioned(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c != '@' {
            continue;
        }
        if chars.peek() == Some(&'[') {
            let rest: String = chars.clone().collect();
            if let Some(close) = rest.find(']')
                && !rest[..close].chars().any(char::is_whitespace) {
                    for _ in rest[..=close].chars() {
                        chars.next();
                    }
                }
            continue;
        }
        while chars.peek().is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '/' | '-')) {
            chars.next();
        }
    }
    out
}

impl Store {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bumps whenever anything changes: a cheap "is the view stale" check.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn stats(&self) -> StoreStats {
        StoreStats {
            messages: self.msgs.len(),
            threads: self.threads.len(),
            channels: self.channels.len(),
            actors: self.actors.len(),
            activity: self.activity.len(),
        }
    }

    // ---- who I am -------------------------------------------------------------------------------

    pub fn set_me(&mut self, me: Me) {
        // A person's handle, whichever profile they post as: "julian" for "julian/claude".
        let person = me.handle.split('/').next().unwrap_or_default().to_string();
        self.me_terms = MeTerms { principal: me.principal.clone(), handle: person };
        self.actors.entry(me.actor.clone()).or_insert_with(|| ActorView {
            id: me.actor.clone(),
            kind: me.kind,
            handle: me.handle.clone(),
            name: me.name.clone(),
            avatar: me.avatar.clone(),
            via: me.via.clone(),
            platform: None,
            verified: Some(true),
        });
        self.me = Some(me);
        self.generation += 1;
    }

    pub fn me(&self) -> Option<&Me> {
        self.me.as_ref()
    }

    pub fn me_terms(&self) -> &MeTerms {
        &self.me_terms
    }

    /// Whether `m` was written by my principal (as myself or any of my profiles).
    pub fn is_mine(&self, m: &MessageView) -> bool {
        self.me.as_ref().is_some_and(|me| !me.principal.is_empty() && m.by.principal == me.principal)
    }

    // ---- reads ----------------------------------------------------------------------------------

    pub fn msg(&self, id: &str) -> Option<&Msg> {
        self.msgs.get(id)
    }

    pub fn thread(&self, root: &str) -> Option<&ThreadIdx> {
        self.threads.get(root)
    }

    pub fn channel(&self, path: &str) -> Option<&ChannelIdx> {
        self.channels.get(path)
    }

    pub fn channels(&self) -> impl Iterator<Item = &ChannelIdx> {
        self.channels.values()
    }

    pub fn actor(&self, id: &str) -> Option<&ActorView> {
        self.actors.get(id)
    }

    pub fn actors(&self) -> impl Iterator<Item = &ActorView> {
        self.actors.values()
    }

    pub fn channel_threads(&self, path: &str) -> &[String] {
        self.channels.get(path).map_or(&[], |c| c.threads.as_slice())
    }

    /// The thread's replies that are known, oldest first.
    pub fn replies(&self, root: &str) -> impl Iterator<Item = &Msg> {
        self.threads.get(root).into_iter().flat_map(|t| t.replies.iter()).filter_map(|id| self.msgs.get(id))
    }

    /// How many replies a thread has: the board's count, or what's known when that's more.
    pub fn reply_count(&self, root: &str) -> u32 {
        let Some(t) = self.threads.get(root) else { return 0 };
        let known = t.replies.iter().filter(|id| self.msgs.get(*id).is_some_and(|m| !m.view.deleted)).count() as u32;
        if t.complete { known } else { t.reply_count.max(known) }
    }

    pub fn last_reply(&self, root: &str) -> Option<&Msg> {
        let t = self.threads.get(root)?;
        t.replies.iter().rev().filter_map(|id| self.msgs.get(id)).find(|m| !m.view.deleted)
    }

    /// Task roots, oldest first (the order a queue works them in), optionally in one channel or subtree.
    /// A deleted root's task is over (deleting it cancels it), and has nothing left to show.
    pub fn tasks(&self, channel: Option<&str>) -> Vec<&Msg> {
        let mut out: Vec<&Msg> = self
            .threads
            .keys()
            .filter_map(|root| self.msgs.get(root))
            .filter(|m| m.view.task.is_some() && !m.view.deleted && channel.is_none_or(|c| in_pattern(&m.view.channel, c)))
            .collect();
        out.sort_by(|a, b| a.created_ms.cmp(&b.created_ms).then_with(|| a.view.id.cmp(&b.view.id)));
        out
    }

    /// The feed's recent events, oldest first.
    pub fn activity(&self) -> &VecDeque<ActivityItem> {
        &self.activity
    }

    /// Messages that mention me, newest first.
    pub fn mentions(&self) -> impl Iterator<Item = &Msg> {
        self.mentions.iter().rev().filter_map(|id| self.msgs.get(id))
    }

    pub fn mention_count(&self) -> usize {
        self.mentions.len()
    }

    pub fn pending(&self) -> &[Pending] {
        &self.pending
    }

    /// Who wrote `m`, as well as it's known: its author, the actors list, or its ID alone.
    pub fn author_of(&self, m: &MessageView) -> ActorView {
        if let Some(a) = &m.author {
            let mut a = a.clone();
            if a.id.is_empty() {
                a.id = m.by.actor.clone();
            }
            return a;
        }
        if let Some(a) = self.actors.get(&m.by.actor) {
            return a.clone();
        }
        fallback_actor(&m.by.actor)
    }

    pub fn actor_or_fallback(&self, id: &str) -> ActorView {
        self.actors.get(id).cloned().unwrap_or_else(|| fallback_actor(id))
    }

    // ---- writes ---------------------------------------------------------------------------------

    pub fn add_actor(&mut self, a: ActorView) {
        if a.id.is_empty() {
            return;
        }
        if self.actors.get(&a.id) != Some(&a) {
            self.actors.insert(a.id.clone(), a);
            self.generation += 1;
        }
    }

    fn ensure_channel(&mut self, path: &str) -> &mut ChannelIdx {
        self.channels.entry(path.to_string()).or_insert_with(|| ChannelIdx { path: path.to_string(), ..Default::default() })
    }

    /// The board's channel list: makes each one known, keeping what's been read of it.
    pub fn set_channels(&mut self, list: Vec<ChannelView>) {
        for c in list {
            let idx = self.ensure_channel(&c.path);
            if c.threads.is_some() {
                idx.count_hint = c.threads;
            }
        }
        self.generation += 1;
    }

    /// Takes in a view of a message, keeping the newer of what's known and this.
    pub fn upsert(&mut self, mut view: MessageView) -> Upsert {
        if view.id.is_empty() {
            return Upsert::default();
        }
        let inserted;
        if let Some(old) = self.msgs.get(&view.id) {
            if old.view.version > view.version || (old.view.version == view.version && old.view.version != 0) {
                return Upsert::default();
            }
            if view.author.is_none() {
                view.author = old.view.author.clone();
            }
            inserted = false;
        } else {
            inserted = true;
        }
        let created_ms = time_ms(&view.created_at).unwrap_or_else(|| self.msgs.get(&view.id).map_or(0, |m| m.created_ms));
        if let Some(a) = view.author.clone()
            && !view.by.actor.is_empty() && !self.actors.contains_key(&view.by.actor) {
                self.actors.insert(view.by.actor.clone(), ActorView { id: view.by.actor.clone(), ..a });
            }
        let mentions_me = inserted && !view.deleted && !self.is_mine(&view) && self.me_terms.mentioned_in(&view.text);
        if mentions_me && self.mention_set.insert(view.id.clone()) {
            self.mentions.push_back(view.id.clone());
            if self.mentions.len() > MENTIONS_MAX
                && let Some(old) = self.mentions.pop_front() {
                    self.mention_set.remove(&old);
                }
        }
        if inserted && self.is_mine(&view) {
            self.resolve_pending(&view);
        }
        let id = view.id.clone();
        let root = view.root_id().to_string();
        let channel = view.channel.clone();
        let is_reply = view.re.is_some();
        self.msgs.insert(id.clone(), Msg { view, created_ms });
        self.index(&id, &root, &channel, is_reply, created_ms);
        self.generation += 1;
        Upsert { inserted, changed: true, mentions_me }
    }

    fn index(&mut self, id: &str, root: &str, channel: &str, is_reply: bool, created_ms: i64) {
        let thread = self.threads.entry(root.to_string()).or_insert_with(|| ThreadIdx {
            root: root.to_string(),
            channel: channel.to_string(),
            ..Default::default()
        });
        if thread.channel.is_empty() {
            thread.channel = channel.to_string();
        }
        if is_reply && !thread.replies.iter().any(|r| r == id) {
            let msgs = &self.msgs;
            let key = |rid: &String| msgs.get(rid).map_or((i64::MIN, rid.clone()), |m| (m.created_ms, rid.clone()));
            let me = (created_ms, id.to_string());
            let at = thread.replies.partition_point(|r| key(r) < me);
            thread.replies.insert(at, id.to_string());
        }
        let before = thread.last_activity_ms;
        thread.last_activity_ms = thread.last_activity_ms.max(created_ms);
        let activity = thread.last_activity_ms;
        let thread_channel = thread.channel.clone();
        if thread_channel.is_empty() {
            return;
        }
        let ch = self.ensure_channel(&thread_channel);
        ch.last_activity_ms = ch.last_activity_ms.max(activity);
        let present = ch.threads.iter().position(|r| r == root);
        if present.is_some() && before == activity {
            return;
        }
        if let Some(at) = present {
            ch.threads.remove(at);
        }
        let threads = &self.threads;
        let channel_idx = self.channels.get_mut(&thread_channel).expect("ensured above");
        let key = |rid: &String| threads.get(rid).map_or(i64::MIN, |t| t.last_activity_ms);
        let at = channel_idx.threads.partition_point(|r| key(r) > activity || (key(r) == activity && r.as_str() > root));
        channel_idx.threads.insert(at, root.to_string());
    }

    pub fn ingest_summary(&mut self, s: ThreadSummary) {
        let root = s.message.id.clone();
        self.upsert(s.message);
        if let Some(last) = s.last {
            self.upsert(last);
        }
        if let Some(t) = self.threads.get_mut(&root)
            && !t.complete {
                t.reply_count = s.replies;
            }
    }

    /// Threads read outside a channel's own paging (a label query across channels): known from now
    /// on, without touching any channel's `loaded`, `older` or `exhausted`.
    pub fn ingest_summaries(&mut self, list: Vec<ThreadSummary>) {
        for s in list {
            self.ingest_summary(s);
        }
        self.generation += 1;
    }

    /// A page of a channel's threads: `older` pages back from it.
    pub fn ingest_threads_page(&mut self, channel: &str, page: ThreadsPage) {
        for s in page.threads {
            self.ingest_summary(s);
        }
        let ch = self.ensure_channel(channel);
        ch.loaded = true;
        ch.exhausted = page.older.is_none();
        ch.older = page.older;
        self.generation += 1;
    }

    /// A whole thread: its root and every reply.
    pub fn ingest_thread(&mut self, t: ThreadView) {
        let root = t.message.id.clone();
        self.upsert(t.message);
        for r in t.replies {
            self.upsert(r);
        }
        if let Some(idx) = self.threads.get_mut(&root) {
            idx.complete = true;
        }
        self.generation += 1;
    }

    pub fn ingest_tasks(&mut self, page: TasksPage) {
        for s in page.tasks {
            self.ingest_summary(s);
        }
    }

    /// One event of the feed: its message as it is now, who did it, and an activity row.
    pub fn apply_event(&mut self, ev: &BoardEvent) -> Upsert {
        let kind = ev.event_kind();
        if let Some(a) = &ev.actor {
            self.add_actor(a.clone());
        }
        if kind == EventKind::ActorSeen
            && let Ok(mut a) = serde_json::from_value::<ActorView>(ev.payload.clone()) {
                if let Some(id) = ev.payload_str("actor") {
                    a.id = id.to_string();
                }
                self.add_actor(a);
            }
        let up = ev.message.clone().map(|m| self.upsert(m)).unwrap_or_default();
        if !matches!(kind, EventKind::ActorSeen | EventKind::Other) {
            let detail = match kind {
                EventKind::ReactionAdded | EventKind::ReactionRemoved => ev.payload_str("emoji").map(str::to_string),
                EventKind::LabelsChanged => Some(label_change(&ev.payload)),
                EventKind::TaskCompleted => ev.payload_str("result").map(str::to_string),
                EventKind::TaskFailed | EventKind::TaskBlocked | EventKind::TaskCanceled => ev.payload_str("reason").map(str::to_string),
                _ => None,
            };
            let channel = ev.message.as_ref().map(|m| m.channel.clone()).or_else(|| ev.payload_str("channel").map(str::to_string));
            let message_id = ev.message.as_ref().map(|m| m.id.clone()).or_else(|| ev.payload_str("id").map(str::to_string));
            let actor_id = ev.actor.as_ref().map(|a| a.id.clone()).filter(|s| !s.is_empty()).or_else(|| {
                ev.payload.get("by").and_then(|b| b.get("actor")).and_then(|a| a.as_str()).map(str::to_string)
            });
            self.activity.push_back(ActivityItem {
                cursor: ev.cursor.clone(),
                kind,
                message_id,
                channel,
                actor_id,
                created_ms: time_ms(&ev.created_at).unwrap_or_else(crate::now_ms),
                detail,
            });
            while self.activity.len() > ACTIVITY_MAX {
                self.activity.pop_front();
            }
        }
        if !ev.cursor.is_empty() {
            self.cursor = Some(ev.cursor.clone());
        }
        self.generation += 1;
        up
    }

    pub fn add_pending(&mut self, p: Pending) {
        self.pending.push(p);
        self.generation += 1;
    }

    pub fn fail_pending(&mut self, local_id: &str, error: String) {
        if let Some(p) = self.pending.iter_mut().find(|p| p.local_id == local_id) {
            p.error = Some(error);
            self.generation += 1;
        }
    }

    pub fn remove_pending(&mut self, local_id: &str) {
        let before = self.pending.len();
        self.pending.retain(|p| p.local_id != local_id);
        if self.pending.len() != before {
            self.generation += 1;
        }
    }

    /// Drops the pending post `m` stands for: mine, as the same actor, in the same place, saying the
    /// same, its mentions aside. Whichever of the post's answer and the feed comes first does this.
    fn resolve_pending(&mut self, m: &MessageView) {
        let said = unmentioned(&m.text);
        if let Some(at) = self.pending.iter().position(|p| {
            p.error.is_none() && p.actor == m.by.actor && p.channel == m.channel && p.re.as_deref() == m.re.as_deref() && unmentioned(&p.text) == said
        }) {
            self.pending.remove(at);
        }
    }

    /// Forgets a channel's messages (not its tasks or mentions), to bound memory; it reads again when opened.
    pub fn evict_channel(&mut self, path: &str) {
        let Some(ch) = self.channels.get_mut(path) else { return };
        let roots = std::mem::take(&mut ch.threads);
        ch.loaded = false;
        ch.older = None;
        ch.exhausted = false;
        for root in roots {
            let keep = self.msgs.get(&root).is_some_and(|m| m.view.task.is_some()) || self.mention_set.contains(&root);
            if keep {
                self.channels.get_mut(path).expect("present").threads.push(root);
                continue;
            }
            if let Some(t) = self.threads.remove(&root) {
                for r in t.replies {
                    if !self.mention_set.contains(&r) {
                        self.msgs.remove(&r);
                    }
                }
            }
            self.msgs.remove(&root);
        }
        self.generation += 1;
    }
}

/// Whether `channel` is `pattern`, or under it when the pattern ends in `/`.
pub fn in_pattern(channel: &str, pattern: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    match pattern.strip_suffix('/') {
        Some(prefix) => channel == prefix || channel.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/')),
        None => channel == pattern,
    }
}

fn label_change(payload: &serde_json::Value) -> String {
    let mut parts = Vec::new();
    if let Some(set) = payload.get("set").and_then(|v| v.as_object()) {
        for (k, v) in set {
            parts.push(format!("{k}={}", v.as_str().unwrap_or_default()));
        }
    }
    if let Some(unset) = payload.get("unset").and_then(|v| v.as_array()) {
        for k in unset.iter().filter_map(|v| v.as_str()) {
            parts.push(format!("-{k}"));
        }
    }
    parts.join(" ")
}

/// An actor known by its ID alone: a short form of it to show until its name arrives.
pub fn fallback_actor(id: &str) -> ActorView {
    let (principal, profile) = id.split_once('+').map_or((id, None), |(p, prof)| (p, Some(prof)));
    let short = principal.rsplit(':').next().unwrap_or(principal);
    let kind = if principal.starts_with("vercel:project:") {
        ActorKind::Deployment
    } else if principal.starts_with("github:") || principal.starts_with("oidc:") {
        ActorKind::Workflow
    } else if profile.is_some() {
        ActorKind::Agent
    } else {
        ActorKind::Person
    };
    let name = profile.map_or_else(|| short.to_string(), |p| p.rsplit(':').next().unwrap_or(p).to_string());
    ActorView {
        id: id.to_string(),
        kind,
        handle: profile.map_or_else(|| short.to_string(), |p| format!("{short}/{p}")),
        via: profile.map(|_| Via { name: short.to_string(), environment: None }),
        name,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: &str, channel: &str, re: Option<&str>, version: u64, at: &str, text: &str) -> MessageView {
        MessageView {
            id: id.into(),
            channel: channel.into(),
            re: re.map(Into::into),
            version,
            created_at: at.into(),
            text: text.into(),
            by: By { actor: "vercel:user:u_ada".into(), principal: "vercel:user:u_ada".into(), profile: None },
            ..Default::default()
        }
    }

    #[test]
    fn newer_version_wins_in_any_order() {
        let a = msg("1", "dev", None, 1, "2026-01-01T00:00:00Z", "first");
        let b = msg("1", "dev", None, 3, "2026-01-01T00:00:00Z", "edited");
        let mut s1 = Store::new();
        s1.upsert(a.clone());
        s1.upsert(b.clone());
        let mut s2 = Store::new();
        s2.upsert(b);
        assert_eq!(s2.upsert(a), Upsert::default());
        assert_eq!(s1.msg("1").unwrap().view.text, "edited");
        assert_eq!(s2.msg("1").unwrap().view.text, "edited");
    }

    #[test]
    fn threads_and_channels_order_by_activity() {
        let mut s = Store::new();
        s.upsert(msg("1", "dev", None, 1, "2026-01-01T00:00:00Z", "old root"));
        s.upsert(msg("2", "dev", None, 1, "2026-01-02T00:00:00Z", "new root"));
        assert_eq!(s.channel_threads("dev"), ["2", "1"]);
        // A reply makes its thread the most recent.
        s.upsert(msg("3", "dev", Some("1"), 1, "2026-01-03T00:00:00Z", "reply"));
        assert_eq!(s.channel_threads("dev"), ["1", "2"]);
        assert_eq!(s.reply_count("1"), 1);
        assert_eq!(s.last_reply("1").unwrap().view.id, "3");
        // An earlier reply arriving late is placed before it.
        s.upsert(msg("4", "dev", Some("1"), 1, "2026-01-02T12:00:00Z", "late"));
        let order: Vec<_> = s.replies("1").map(|m| m.view.id.clone()).collect();
        assert_eq!(order, ["4", "3"]);
    }

    #[test]
    fn summary_counts_until_the_thread_is_read() {
        let mut s = Store::new();
        s.ingest_summary(ThreadSummary { message: msg("1", "dev", None, 1, "2026-01-01T00:00:00Z", "r"), replies: 7, last: None });
        assert_eq!(s.reply_count("1"), 7);
        s.ingest_thread(ThreadView { message: msg("1", "dev", None, 1, "2026-01-01T00:00:00Z", "r"), replies: vec![msg("2", "dev", Some("1"), 1, "2026-01-01T01:00:00Z", "x")], cursor: "2".into() });
        assert_eq!(s.reply_count("1"), 1);
    }

    #[test]
    fn pending_is_dropped_when_its_copy_lands() {
        let mut s = Store::new();
        s.set_me(Me { actor: "vercel:user:u_ada".into(), principal: "vercel:user:u_ada".into(), handle: "ada".into(), ..Default::default() });
        s.add_pending(Pending { local_id: "p1".into(), actor: "vercel:user:u_ada".into(), channel: "dev".into(), re: None, text: "hi @bob".into(), created_ms: 0, error: None });
        s.upsert(msg("9", "dev", None, 1, "2026-01-01T00:00:00Z", "hi @[vercel:user:u_bob]"));
        assert!(s.pending().is_empty());
    }

    #[test]
    fn mentions_of_me_are_collected() {
        let mut s = Store::new();
        s.set_me(Me { actor: "vercel:user:u_julian".into(), principal: "vercel:user:u_julian".into(), handle: "julian".into(), ..Default::default() });
        s.upsert(msg("1", "dev", None, 1, "2026-01-01T00:00:00Z", "@julian 看一下"));
        s.upsert(msg("2", "dev", None, 1, "2026-01-01T00:00:00Z", "@julian/claude 看一下"));
        assert_eq!(s.mentions().map(|m| m.view.id.as_str()).collect::<Vec<_>>(), ["1"]);
    }

    #[test]
    fn events_feed_activity_and_cursor() {
        let mut s = Store::new();
        let ev = BoardEvent {
            cursor: "10".into(),
            kind: "reaction.added".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            payload: serde_json::json!({ "id": "1", "emoji": "eyes" }),
            message: Some(msg("1", "dev", None, 2, "2026-01-01T00:00:00Z", "x")),
            actor: Some(ActorView { id: "vercel:user:u_bob".into(), kind: ActorKind::Person, handle: "bob".into(), name: "Bob".into(), ..Default::default() }),
        };
        s.apply_event(&ev);
        assert_eq!(s.cursor.as_deref(), Some("10"));
        let item = s.activity().back().unwrap();
        assert_eq!(item.kind, EventKind::ReactionAdded);
        assert_eq!(item.detail.as_deref(), Some("eyes"));
        assert_eq!(s.actor("vercel:user:u_bob").unwrap().name, "Bob");
    }

    #[test]
    fn patterns() {
        assert!(in_pattern("www/errors", "www/"));
        assert!(in_pattern("www", "www/"));
        assert!(!in_pattern("wwwx", "www/"));
        assert!(in_pattern("dev", "dev"));
        assert!(in_pattern("anything", "*"));
    }

    #[test]
    fn unmentioned_strips_handles_and_ids() {
        assert_eq!(unmentioned("hi @bob and @[vercel:user:u_x+claude]!"), "hi @ and @!");
    }

    #[test]
    fn fallback_names() {
        let a = fallback_actor("vercel:user:u_julian+claude");
        assert_eq!(a.kind, ActorKind::Agent);
        assert_eq!(a.name, "claude");
        assert_eq!(fallback_actor("vercel:project:prj_x:production").kind, ActorKind::Deployment);
    }
}
