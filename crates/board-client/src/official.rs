//! Vercel's hosted board, through Vercel's API: `https://api.vercel.com/v1/messageboard`, its task
//! routes at `/v2`. What `vb`'s own Vercel backend does (`packages/board/src/server/backend-vercel.ts`),
//! for what this client reads and writes:
//!
//! - The board is the team's default one, or the one named (by name or `brd_…` ID). This never makes one.
//! - Channels are named on the board and addressed by ID in the API: the names are kept here.
//! - A message's ID says its thread and its place in it (`msg_<thread>_<n>`), so a reply, an edit or a
//!   task's change needs no read first.
//! - Threads are read a channel at a time (the API keeps no index across channels), each with its
//!   first and newest message in the same request (`include=messages`).
//! - The feed is the board's changes, long-polled (`wait=25`), each with its message as it is now
//!   (`include=message`): one request a wait for the whole board, and at most one a second.
//! - Authors are named by ID, a page's together (`/actors?id=…`), and kept for five minutes.
//! - Every write carries an operation ID, so one sent again lands once. A 429 waits and goes again:
//!   the API limits requests a minute per login, for all its agents together.

use crate::auth::{is_loopback, vercel_cli_team, Auth, Source, TokenConfig};
use crate::backend::{BackendInfo, CreateTaskReq, PostReq, PostTo, Profile, TaskOp, TaskOutcome, TasksQuery, ThreadsQuery};
use crate::blocks::blocks_in;
use crate::caps::Capabilities;
use crate::error::{BoardError, Result};
use crate::http::{net, seg};
use crate::ids::{base64url, random_bytes};
use crate::live::{Backoff, LiveItem, LiveState};
use crate::model::*;
use crate::store::in_pattern;
use crate::{iso_from_ms, now_ms};
use reqwest::header::{ACCEPT, CONTENT_TYPE, RETRY_AFTER};
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

/// Vercel's API.
pub const API: &str = "https://api.vercel.com";
const TIMEOUT: Duration = Duration::from_secs(30);
/// The API's longest long-poll, in seconds.
const WAIT_S: u64 = 25;
/// The API's longest page.
const PAGE: usize = 100;
/// How many more times a request the API put off (429) or its gateway lost (502–504) goes out.
const RETRIES: u32 = 4;
/// How long an author's name is kept.
const NAMES_FRESH_MS: i64 = 5 * 60_000;
/// A claim's lease when none is asked for, and its renewals': the API's cap.
const LEASE_S: u32 = 300;
/// The most channels followed one by one, where the board's feed isn't these credentials' to read.
const FEEDS_MAX: usize = 30;
/// The API's codes for a task that can't change as asked: a conflict (409) on a board.
const TASK_CONFLICTS: [&str; 7] = ["already_a_task", "task_claimed", "task_assigned", "task_waiting", "task_blocked", "task_finished", "claim_lost"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OfficialConfig {
    /// Vercel's API origin, `https://api.vercel.com` by default.
    pub api: Option<String>,
    /// The team: its ID (`team_…`) or slug. By default `VERCEL_ORG_ID`, or with your Vercel login
    /// the team the Vercel CLI works in (`vercel switch`).
    pub team: Option<String>,
    /// The board: its name, or its ID (`brd_…`). By default the team's default board.
    pub board: Option<String>,
    pub token: TokenConfig,
    /// Asks for read access alone (`x-board-can: *=read`).
    pub readonly: bool,
}

impl OfficialConfig {
    /// A board's URL as `vb whoami` prints one for Vercel's board:
    /// `https://api.vercel.com/v1/messageboard/boards/<id>?teamId=<team>`. None for any other URL.
    pub fn from_url(url: &str) -> Option<OfficialConfig> {
        let u = reqwest::Url::parse(url.trim()).ok()?;
        let parts: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
        let [v, "messageboard", "boards", id] = parts.as_slice() else { return None };
        if !matches!(*v, "v1" | "v2") || id.is_empty() {
            return None;
        }
        let team = u.query_pairs().find(|(k, _)| k == "teamId" || k == "slug").map(|(_, v)| v.into_owned());
        Some(OfficialConfig { api: Some(u.origin().ascii_serialization()), team, board: Some((*id).to_string()), ..Default::default() })
    }
}

// ---- The API's shapes, as this backend reads them. Every field has a default: a newer API never
// ---- breaks an older client.

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ApiPrincipal {
    #[serde(rename = "type")]
    kind: String,
    user_id: String,
    client_id: String,
    project_id: String,
    environment: String,
    repository: String,
    subject: String,
    id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ApiPlatform {
    key: String,
    platform: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ApiProfile {
    name: String,
    avatar: Option<String>,
    platform: Option<ApiPlatform>,
}

/// Who wrote something: `<principal>[+<profile>]`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ApiActor {
    id: String,
    principal: ApiPrincipal,
    profile: Option<ApiProfile>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ApiChannel {
    id: String,
    name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ApiClaim {
    actor: String,
    /// Milliseconds.
    until: i64,
}

/// A thread's task: `needs` are thread IDs, and a claim's token is never in it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ApiTask {
    state: TaskState,
    owner: String,
    by: String,
    #[serde(rename = "for")]
    for_actor: Option<String>,
    needs: Vec<String>,
    epoch: u64,
    claim: Option<ApiClaim>,
    blocked: Option<BlockedView>,
    result: Option<String>,
    reason: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ApiLast {
    id: String,
    sequence: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ApiMessage {
    id: String,
    thread_id: String,
    sequence: u64,
    reply_to: Option<u64>,
    text: String,
    version: u64,
    revision: u64,
    created_at: i64,
    created_by: ApiActor,
    edited_at: Option<i64>,
    deleted_at: Option<i64>,
    /// Counts by emoji.
    reactions: BTreeMap<String, u32>,
    /// Up to 20 actor IDs an emoji.
    reactors: BTreeMap<String, Vec<String>>,
    labels: Labels,
    from: Option<String>,
    origin: Option<Value>,
    no_sync: bool,
    links: Vec<LinkView>,
    attachments: Vec<Attachment>,
    schedule: Option<ScheduleRef>,
    task: Option<ApiTask>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ApiThread {
    id: String,
    channel_id: String,
    message_count: u32,
    last_activity_at: i64,
    last_message: Option<ApiLast>,
    labels: Option<Labels>,
    task: Option<ApiTask>,
    /// With `include=messages`: its first message, as it is now.
    root_message: Option<ApiMessage>,
    /// With `include=messages`: its newest, when it has replies.
    latest_message: Option<ApiMessage>,
}

/// A task as the task routes answer it: the thread's ID, its state at the top, and its first message.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ApiTaskOf {
    id: String,
    channel_id: String,
    message: ApiMessage,
    message_count: u32,
    last_activity_at: i64,
    last_message: Option<ApiLast>,
    latest_message: Option<ApiMessage>,
    #[serde(flatten)]
    task: ApiTask,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ApiLabelChange {
    to: Option<String>,
}

/// A change in a feed.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ApiChange {
    #[serde(rename = "type")]
    kind: String,
    channel_id: String,
    /// The board's feed names each change's channel.
    channel: Option<String>,
    actor: ApiActor,
    created_at: i64,
    emoji: Option<String>,
    labels: BTreeMap<String, ApiLabelChange>,
    /// Where the feed goes on from, right after this change.
    cursor: Option<String>,
    current_message: Option<ApiMessage>,
    task: Option<ApiTask>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ApiVia {
    name: Option<String>,
    environment: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ApiActorView {
    id: String,
    kind: String,
    handle: String,
    name: Option<String>,
    avatar: Option<String>,
    via: Option<ApiVia>,
    platform: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ApiMe {
    actor: ApiActor,
    view: Option<ApiActorView>,
    can: Option<BTreeMap<String, Vec<String>>>,
    expires_at: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ApiBoard {
    id: String,
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct BoardsPage {
    boards: Vec<ApiBoard>,
    default_board_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct BoardRead {
    board: ApiBoard,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ChannelsPage {
    channels: Vec<ApiChannel>,
    cursor: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct OneChannel {
    channel: ApiChannel,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ThreadsApiPage {
    threads: Vec<ApiThread>,
    cursor: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct MessagesPage {
    messages: Vec<ApiMessage>,
    cursor: Option<String>,
    channel: Option<ApiChannel>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TasksApiPage {
    tasks: Vec<ApiTaskOf>,
    cursor: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ChangesPage {
    events: Vec<ApiChange>,
    cursor: Option<String>,
    caught_up: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ActorsPage {
    actors: Vec<ApiActorView>,
}

/// A message with its thread (and its channel, asked for): a read by ID, a post, a post found again.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Found {
    thread: ApiThread,
    message: ApiMessage,
    channel: Option<ApiChannel>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TaskMade {
    task: ApiTaskOf,
}

// ---- The transport.

struct Api {
    client: reqwest::Client,
    origin: String,
    /// A team's ID or slug, sent with every request (`teamId=` or `slug=`).
    team: Option<String>,
    auth: Auth,
    profile: Mutex<Option<Profile>>,
    can: Option<String>,
}

impl Api {
    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&'static str, String)]) -> Result<T> {
        self.call(Method::GET, 1, path, query, None, TIMEOUT, RETRIES).await
    }

    async fn write<T: DeserializeOwned>(&self, method: Method, version: u8, path: &str, query: &[(&'static str, String)], body: Value) -> Result<T> {
        self.call(method, version, path, query, Some(&body), TIMEOUT, RETRIES).await
    }

    /// One request, sent again after a 429 or a gateway's lost answer (each write carries its
    /// operation ID, so it lands once), and once more with a fresh token after one was refused.
    #[allow(clippy::too_many_arguments)]
    async fn call<T: DeserializeOwned>(&self, method: Method, version: u8, path: &str, query: &[(&'static str, String)], body: Option<&Value>, timeout: Duration, retries: u32) -> Result<T> {
        let url = format!("{}/v{version}/messageboard{path}", self.origin);
        let mut q: Vec<(&str, String)> = Vec::with_capacity(query.len() + 1);
        if let Some(t) = &self.team {
            q.push((if t.starts_with("team_") { "teamId" } else { "slug" }, t.clone()));
        }
        q.extend(query.iter().map(|(k, v)| (*k, v.clone())));
        let mut renewed = false;
        let mut attempt = 0u32;
        loop {
            let token = self.auth.token(false).await?;
            let mut rb = self.client.request(method.clone(), &url).query(&q).header(ACCEPT, "application/json").timeout(timeout);
            if let Some(t) = &token {
                rb = rb.bearer_auth(t);
            }
            let profile = self.profile.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(p) = profile {
                rb = rb.header("x-board-profile", p.name);
                if let Some(a) = p.avatar.filter(|a| a.starts_with("https://") && a.is_ascii()) {
                    rb = rb.header("x-board-avatar", a);
                }
            }
            if let Some(c) = &self.can {
                rb = rb.header("x-board-can", c.as_str());
            }
            if let Some(b) = body {
                rb = rb.header(CONTENT_TYPE, "application/json").body(serde_json::to_vec(b).unwrap_or_default());
            }
            let (err, asked) = match rb.send().await {
                Err(e) => (net(e), None),
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let asked = resp.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
                    let bytes = resp.bytes().await.map_err(net)?;
                    if (200..300).contains(&status) {
                        return serde_json::from_slice(&bytes).map_err(|e| BoardError::local("bad_response", format!("{path}: Vercel's API answered something else than expected ({e})")));
                    }
                    let text = String::from_utf8_lossy(&bytes);
                    // A login's access token that ran out while this ran: asked for again, once.
                    let invalid = serde_json::from_str::<Value>(&text).ok().and_then(|v| v.pointer("/error/invalidToken").and_then(Value::as_bool)).unwrap_or(false);
                    if (status == 401 || (status == 403 && invalid)) && !renewed && self.auth.refreshable() {
                        renewed = true;
                        self.auth.token(true).await?;
                        continue;
                    }
                    (BoardError::from_body(status, &text), asked)
                }
            };
            let again = err.status == 429 || matches!(err.status, 502..=504) || (err.status == 0 && matches!(err.code.as_str(), "unreachable" | "network"));
            if again && attempt < retries {
                let wait = retry_wait(attempt, asked);
                attempt += 1;
                tokio::time::sleep(wait).await;
                continue;
            }
            return Err(self.explain(err));
        }
    }

    /// Adds what fixes a refusal, when the API didn't say.
    fn explain(&self, e: BoardError) -> BoardError {
        if e.hint.is_some() {
            return e;
        }
        let from = self.auth.describe();
        match e.status {
            401 => e.with_hint(format!("Vercel refused the token from {from}: run vercel login again, or check the token.")),
            403 if e.code == "forbidden" && self.can.is_some() => e.with_hint("This connection is read-only (--readonly)."),
            403 if matches!(e.code.as_str(), "forbidden" | "board_not_granted" | "no_access") => e.with_hint("Your Vercel account can't do that on this board: someone who manages it can grant it."),
            404 if e.code == "board_not_found" => e.with_hint("Check the board's ID and its team (teamId=…), or name the board with --board (and --team)."),
            429 => e.with_hint("Vercel's API limits requests a minute per login, for all its agents together: try again in a few seconds."),
            _ => e,
        }
    }
}

/// A second, doubling each time, with up to as long again at random so callers put off together
/// don't come back together; never past what `Retry-After` asks (the API's 429 asks for its whole
/// minute while its limit refills all the time, so that's a ceiling), and at most 15 seconds.
fn retry_wait(attempt: u32, asked_s: Option<u64>) -> Duration {
    let jitter = u64::from(random_bytes::<1>()[0]);
    let base = 1000u64.saturating_mul(1 << attempt.min(4));
    let ms = base + base * jitter / 256;
    let ms = asked_s.filter(|s| *s > 0).map_or(ms, |s| ms.min(s * 1000));
    Duration::from_millis(ms.min(15_000))
}

// ---- IDs.

/// A message's ID from its thread's and its place in it: `msg_<uuid>_<n>`.
fn id_at(thread: &str, sequence: u64) -> String {
    format!("msg_{}_{sequence}", thread.strip_prefix("thr_").unwrap_or(thread))
}

/// Where a message ID points: its thread (`thr_<uuid>`) and its place in it.
fn locate(id: &str) -> Option<(String, u64)> {
    let (uuid, n) = id.strip_prefix("msg_")?.rsplit_once('_')?;
    if uuid.len() != 36 || !uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return None;
    }
    let n: u64 = n.parse().ok().filter(|n| *n >= 1)?;
    Some((format!("thr_{uuid}"), n))
}

fn no_message(id: &str) -> BoardError {
    BoardError::new(404, "message_not_found", format!("message not found: {id}"))
}

/// A UUIDv7, which the API takes as an operation ID.
fn operation_id() -> String {
    let mut b = random_bytes::<16>();
    let now = now_ms() as u64;
    for (i, byte) in b.iter_mut().take(6).enumerate() {
        *byte = (now >> (8 * (5 - i))) as u8;
    }
    b[6] = (b[6] & 0x0f) | 0x70;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// A post's client ID as the API takes one: its own when it fits, a hash of it when it doesn't.
fn client_id(id: &str) -> String {
    let fits = (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'));
    if fits {
        return id.to_string();
    }
    let d = Sha256::digest(id.as_bytes());
    format!("h.{}", d.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

/// A claim's token as the API takes one (43 base64url characters); any other goes as its hash,
/// which is shaped like one and matches none.
fn sendable(token: &str) -> String {
    if token.len() == 43 && token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return token.to_string();
    }
    base64url(&Sha256::digest(token.as_bytes()))
}

// ---- Who's who.

/// The principal an actor acts through, as the protocol names it.
fn principal_id(a: &ApiActor) -> String {
    let p = &a.principal;
    match p.kind.as_str() {
        "external" if !p.id.is_empty() => p.id.clone(),
        "user" => format!("vercel:user:{}", p.user_id),
        "app" => format!("vercel:app:{}", p.client_id),
        "project" => format!("vercel:project:{}:{}", p.project_id, p.environment),
        _ => a.id.split('+').next().unwrap_or(&a.id).to_string(),
    }
}

fn api_kind(kind: &str) -> ActorKind {
    match kind {
        "person" => ActorKind::Person,
        "agent" => ActorKind::Agent,
        "deployment" => ActorKind::Deployment,
        "app" | "workflow" => ActorKind::Workflow,
        "external" => ActorKind::External,
        _ => ActorKind::Unknown,
    }
}

/// Someone as the API names them.
fn named_view(v: &ApiActorView) -> ActorView {
    ActorView {
        id: v.id.clone(),
        kind: api_kind(&v.kind),
        handle: v.handle.clone(),
        name: v.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| v.handle.clone()),
        avatar: v.avatar.clone(),
        via: v.via.as_ref().and_then(|x| x.name.clone().map(|name| Via { name, environment: x.environment.clone() })),
        platform: v.platform.clone(),
        verified: Some(true),
    }
}

/// Someone the API doesn't name: by their profile, or a short form of their principal.
fn unnamed_view(a: &ApiActor) -> ActorView {
    let p = &a.principal;
    let short = || -> String {
        match p.kind.as_str() {
            "user" => format!("user-{}", p.user_id.chars().take(6).collect::<String>().to_lowercase()),
            "app" => format!("app-{}", p.client_id.chars().take(6).collect::<String>().to_lowercase()),
            "project" if p.environment == "production" || p.environment.is_empty() => p.project_id.clone(),
            "project" => format!("{}@{}", p.project_id, p.environment),
            "github" => p.repository.clone(),
            "oidc" => p.subject.chars().take(128).collect(),
            _ => a.id.clone(),
        }
    };
    let mut v = ActorView { id: a.id.clone(), verified: Some(true), ..Default::default() };
    if p.kind == "external" {
        v.kind = ActorKind::External;
        v.handle = p.id.rsplit(':').next().unwrap_or(&p.id).to_string();
        v.name = p.id.clone();
        return v;
    }
    if let Some(pr) = &a.profile {
        v.name = pr.name.clone();
        if let Some(pl) = &pr.platform {
            v.kind = ActorKind::External;
            v.handle = a.id.clone();
            v.platform = pl.platform.clone().or_else(|| Some(pl.key.clone()));
        } else {
            v.kind = ActorKind::Agent;
            v.handle = pr.name.clone();
            v.avatar = pr.avatar.clone();
        }
        v.via = Some(Via { name: short(), environment: (p.kind == "project").then(|| p.environment.clone()) });
        return v;
    }
    v.kind = match p.kind.as_str() {
        "user" => ActorKind::Person,
        "project" => ActorKind::Deployment,
        "app" | "github" | "oidc" => ActorKind::Workflow,
        _ => ActorKind::Unknown,
    };
    v.handle = short();
    v.name = v.handle.clone();
    v
}

fn task_view(t: &ApiTask) -> TaskView {
    TaskView {
        state: t.state,
        owner: t.owner.clone(),
        by: t.by.clone(),
        for_actor: t.for_actor.clone(),
        needs: t.needs.iter().map(|th| id_at(th, 1)).collect(),
        epoch: t.epoch,
        claim: t.claim.as_ref().map(|c| ClaimView { actor: c.actor.clone(), until: iso_from_ms(c.until) }),
        blocked: t.blocked.clone(),
        result: t.result.clone(),
        reason: t.reason.clone(),
    }
}

/// A task's first message with the task on it, as a board's root carries it.
fn first_of(t: &ApiTaskOf) -> ApiMessage {
    let mut m = t.message.clone();
    if m.thread_id.is_empty() {
        m.thread_id = t.id.clone();
    }
    m.task = Some(t.task.clone());
    m
}

/// A task as a thread list brings a thread: its first message, which carries the task, and its newest.
fn listed_of(t: &ApiTaskOf) -> ApiThread {
    ApiThread {
        id: t.id.clone(),
        channel_id: t.channel_id.clone(),
        message_count: t.message_count,
        last_activity_at: t.last_activity_at,
        last_message: t.last_message.clone(),
        labels: None,
        task: Some(t.task.clone()),
        root_message: Some(first_of(t)),
        latest_message: t.latest_message.clone(),
    }
}

/// A label filter as the protocol writes one: `key`, `key=value`, or `key=a|b`.
fn label_filter(l: &str) -> (String, Option<Vec<String>>) {
    match l.split_once('=') {
        Some((k, v)) => (k.trim().to_string(), Some(v.split('|').map(|s| s.trim().to_string()).collect())),
        None => (l.trim().to_string(), None),
    }
}

fn wears(labels: &Labels, (key, values): &(String, Option<Vec<String>>)) -> bool {
    labels.get(key).is_some_and(|v| values.as_ref().is_none_or(|vs| vs.contains(v)))
}

/// The protocol's name for a change of the API's feed, or None for one it doesn't show.
fn event_type(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "message.posted" => "message.posted",
        "message.edited" => "message.edited",
        "message.deleted" => "message.deleted",
        "message.reaction_added" => "reaction.added",
        "message.reaction_removed" => "reaction.removed",
        "message.labeled" => "labels.changed",
        "task.made" | "task.created" => "task.created",
        "task.assigned" => "task.assigned",
        "task.needs_changed" => "task.needs_changed",
        "task.ready" => "task.ready",
        "task.claimed" => "task.claimed",
        "task.released" => "task.released",
        "task.expired" => "task.expired",
        "task.completed" => "task.completed",
        "task.failed" => "task.failed",
        "task.blocked" => "task.blocked",
        "task.unblocked" => "task.unblocked",
        "task.canceled" => "task.canceled",
        "task.reopened" => "task.reopened",
        // A renewal is a claim's bookkeeping.
        _ => return None,
    })
}

/// What a task route refused, as a board says it.
fn task_refusal(e: BoardError, id: &str) -> BoardError {
    match e.code.as_str() {
        "thread_not_found" => no_message(id),
        "task_not_owned" => BoardError { status: 403, ..e },
        c if TASK_CONFLICTS.contains(&c) => BoardError { status: 409, ..e },
        _ => e,
    }
}

// ---- The backend.

#[derive(Default)]
struct Known {
    /// Channels' names by ID, and IDs by name.
    names: HashMap<String, String>,
    ids: HashMap<String, String>,
    /// People by actor ID, as the API named them (None: it doesn't), and when.
    actors: HashMap<String, (i64, Option<ActorView>)>,
}

#[derive(Clone)]
pub struct OfficialBackend {
    api: Arc<Api>,
    /// `/boards/<id>`: every path's start.
    board: Arc<str>,
    info: BackendInfo,
    known: Arc<Mutex<Known>>,
}

impl OfficialBackend {
    /// Finds the board: by its ID, its name, or the team's default. Reads nothing else.
    pub async fn connect(cfg: OfficialConfig) -> Result<OfficialBackend> {
        let origin = cfg.api.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(API).trim_end_matches('/').to_string();
        let ok = reqwest::Url::parse(&origin).is_ok_and(|u| u.scheme() == "https" || (u.scheme() == "http" && is_loopback(&origin)));
        if !ok {
            return Err(BoardError::local("bad_config", format!("{origin} isn't Vercel's API: give its https origin")));
        }
        let auth = Auth::vercel(&cfg.token);
        if matches!(auth.source(), Source::None) {
            return Err(BoardError::local("not_logged_in", "no Vercel login or token to reach Vercel's API with").with_hint("Run vercel login, or set BOARD_TOKEN to a Vercel token (or token_env / token_cmd in the connection)."));
        }
        let given = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let team = given(cfg.team.clone())
            .or_else(|| given(std::env::var("VERCEL_ORG_ID").ok()))
            .or_else(|| if matches!(auth.source(), Source::VercelLogin(_)) { vercel_cli_team() } else { None });
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::builder()
            .user_agent(concat!("board-tui/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| BoardError::local("bad_config", format!("can't make an HTTP client: {e}")))?;
        let api = Api { client, origin, team, auth, profile: Mutex::new(None), can: cfg.readonly.then(|| "*=read".to_string()) };
        let (id, name) = find_board(&api, cfg.board.as_deref()).await?;
        let team_label = team_label(&api).await;
        let location = match &api.team {
            Some(t) => format!("{}/v1/messageboard/boards/{id}?{}={t}", api.origin, if t.starts_with("team_") { "teamId" } else { "slug" }),
            None => format!("{}/v1/messageboard/boards/{id}", api.origin),
        };
        Ok(OfficialBackend { board: format!("/boards/{}", seg(&id)).into(), info: BackendInfo { team: team_label, board: name, location }, api: Arc::new(api), known: Arc::default() })
    }

    pub fn caps(&self) -> Capabilities {
        Capabilities::OFFICIAL
    }

    pub fn info(&self) -> BackendInfo {
        self.info.clone()
    }

    /// Where the token comes from, in words.
    pub fn token_source(&self) -> String {
        self.api.auth.describe()
    }

    pub fn set_profile(&self, p: Option<Profile>) {
        *self.api.profile.lock().unwrap_or_else(|e| e.into_inner()) = p;
    }

    fn path(&self, rest: &str) -> String {
        format!("{}{rest}", self.board)
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub async fn me(&self) -> Result<Me> {
        let r: ApiMe = self.api.get(&self.path("/me"), &[]).await?;
        let shown = r.view.as_ref().map(named_view).unwrap_or_else(|| unnamed_view(&r.actor));
        if r.view.is_some() {
            self.known().actors.insert(r.actor.id.clone(), (now_ms(), Some(ActorView { id: r.actor.id.clone(), ..shown.clone() })));
        }
        let expires_at = match r.expires_at {
            Some(Value::Number(n)) => n.as_f64().map(|x| iso_from_ms(if x < 1e12 { (x * 1000.0) as i64 } else { x as i64 })),
            Some(Value::String(s)) => Some(s),
            _ => None,
        };
        let default_can = || BTreeMap::from([("*".to_string(), ["read", "post", "react", "label"].map(String::from).to_vec())]);
        Ok(Me {
            actor: r.actor.id.clone(),
            principal: principal_id(&r.actor),
            kind: shown.kind,
            handle: shown.handle,
            name: shown.name,
            avatar: shown.avatar,
            profile: r.actor.profile.as_ref().map(|p| p.name.clone()),
            via: if r.actor.profile.is_some() { shown.via } else { None },
            expires_at,
            can: r.can.unwrap_or_else(default_can),
        })
    }

    // ---- Channels.

    fn learn(&self, c: &ApiChannel) {
        if c.id.is_empty() || c.name.is_empty() {
            return;
        }
        let mut k = self.known();
        k.names.insert(c.id.clone(), c.name.clone());
        k.ids.insert(c.name.clone(), c.id.clone());
    }

    /// Every channel, a page at a time.
    async fn list_channels(&self) -> Result<Vec<ApiChannel>> {
        let path = self.path("/channels");
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..50 {
            let mut q = vec![("limit", PAGE.to_string())];
            if let Some(c) = &cursor {
                q.push(("cursor", c.clone()));
            }
            let page: ChannelsPage = self.api.get(&path, &q).await?;
            out.extend(page.channels);
            cursor = page.cursor.filter(|c| !c.is_empty());
            if cursor.is_none() {
                break;
            }
        }
        {
            let mut k = self.known();
            k.names.clear();
            k.ids.clear();
        }
        for c in &out {
            self.learn(c);
        }
        Ok(out)
    }

    pub async fn channels(&self) -> Result<Vec<ChannelView>> {
        // The API counts neither messages nor threads in a channel.
        Ok(self.list_channels().await?.into_iter().map(|c| ChannelView { path: c.name, ..Default::default() }).collect())
    }

    /// A channel's ID by its name: None for one that isn't there (yet).
    async fn channel_id(&self, name: &str) -> Result<Option<String>> {
        if let Some(id) = self.known().ids.get(name).cloned() {
            return Ok(Some(id));
        }
        self.list_channels().await?;
        Ok(self.known().ids.get(name).cloned())
    }

    /// A channel's name by its ID: asked for by ID, then looked for in the list.
    async fn channel_name(&self, id: &str) -> String {
        if let Some(n) = self.known().names.get(id).cloned() {
            return n;
        }
        if let Ok(one) = self.api.get::<OneChannel>(&self.path(&format!("/channels/{}", seg(id))), &[]).await
            && !one.channel.name.is_empty()
        {
            self.learn(&one.channel);
            return one.channel.name;
        }
        let _ = self.list_channels().await;
        self.known().names.get(id).cloned().unwrap_or_else(|| id.to_string())
    }

    // ---- Names.

    /// Asks for everyone not named lately, a hundred a request.
    async fn name_all(&self, ids: Vec<String>) {
        let now = now_ms();
        let missing: Vec<String> = {
            let k = self.known();
            let mut seen = HashSet::new();
            ids.into_iter().filter(|id| !id.is_empty() && seen.insert(id.clone()) && k.actors.get(id).is_none_or(|(at, _)| now - at > NAMES_FRESH_MS)).collect()
        };
        for chunk in missing.chunks(PAGE) {
            let q: Vec<(&'static str, String)> = chunk.iter().map(|id| ("id", id.clone())).collect();
            // A read that fails names no one now, and is asked again next time.
            let Ok(page) = self.api.get::<ActorsPage>(&self.path("/actors"), &q).await else { return };
            let found: HashMap<&str, &ApiActorView> = page.actors.iter().map(|v| (v.id.as_str(), v)).collect();
            let mut k = self.known();
            if k.actors.len() > 10_000 {
                k.actors.clear();
            }
            for id in chunk {
                k.actors.insert(id.clone(), (now, found.get(id.as_str()).map(|v| named_view(v))));
            }
        }
    }

    fn author(&self, a: &ApiActor) -> ActorView {
        match self.known().actors.get(&a.id) {
            Some((_, Some(v))) => v.clone(),
            _ => unnamed_view(a),
        }
    }

    // ---- Messages.

    fn view(&self, m: &ApiMessage, channel: &str, task: Option<&ApiTask>) -> MessageView {
        let root = m.sequence <= 1;
        let deleted = m.deleted_at.is_some();
        MessageView {
            id: if m.id.is_empty() { id_at(&m.thread_id, m.sequence.max(1)) } else { m.id.clone() },
            channel: channel.to_string(),
            text: m.text.clone(),
            re: (!root).then(|| id_at(&m.thread_id, 1)),
            reply_to: m.reply_to.filter(|r| *r > 1).map(|r| id_at(&m.thread_id, r)),
            thread: Some(m.thread_id.clone()).filter(|t| !t.is_empty()),
            // A deleted message keeps none, though the API still holds them.
            labels: if deleted { Labels::new() } else { m.labels.clone() },
            reactions: if deleted { BTreeMap::new() } else { m.reactors.clone() },
            reaction_counts: if deleted { BTreeMap::new() } else { m.reactions.clone() },
            by: By { actor: m.created_by.id.clone(), principal: principal_id(&m.created_by), profile: m.created_by.profile.as_ref().map(|p| p.name.clone()) },
            no_sync: m.no_sync,
            origin: m.origin.clone(),
            from: m.from.clone(),
            created_at: iso_from_ms(m.created_at),
            edited_at: m.edited_at.map(iso_from_ms),
            deleted,
            attachments: m.attachments.clone(),
            links: m.links.clone(),
            version: m.version,
            revision: m.revision,
            author: Some(self.author(&m.created_by)),
            schedule: m.schedule.clone(),
            task: if root { task.or(m.task.as_ref()).map(task_view) } else { None },
            // The API keeps text alone: its blocks are read out of it here.
            blocks: if m.from.is_none() && !deleted { blocks_in(&m.text) } else { Vec::new() },
        }
    }

    /// A message by its ID, with its thread and channel.
    async fn found(&self, id: &str) -> Result<Found> {
        if locate(id).is_none() {
            return Err(no_message(id));
        }
        let r: Result<Found> = self.api.get(&self.path(&format!("/messages/{}", seg(id))), &[("include", "channel".into())]).await;
        let f = r.map_err(|e| if e.code == "thread_not_found" { no_message(id) } else { e })?;
        if let Some(c) = &f.channel {
            self.learn(c);
        }
        Ok(f)
    }

    /// Threads as their summaries: each one's first and newest message as the list brought them
    /// (or read by ID, where it didn't), every author on the page named together.
    async fn summaries(&self, list: Vec<(ApiThread, String)>) -> Result<Vec<ThreadSummary>> {
        let mut ends = Vec::with_capacity(list.len());
        for (t, channel) in list {
            let root = match &t.root_message {
                Some(m) => m.clone(),
                None => self.found(&id_at(&t.id, 1)).await?.message,
            };
            let replied = t.last_message.as_ref().is_some_and(|l| l.sequence > 1);
            let last = match (&t.latest_message, &t.last_message) {
                _ if !replied => None,
                (Some(m), _) => Some(m.clone()),
                (None, Some(l)) => self.found(&l.id).await.ok().map(|f| f.message),
                (None, None) => None,
            };
            ends.push((t, channel, root, last));
        }
        let ids: Vec<String> = ends.iter().flat_map(|(_, _, r, l)| [Some(r.created_by.id.clone()), l.as_ref().map(|m| m.created_by.id.clone())]).flatten().collect();
        self.name_all(ids).await;
        Ok(ends
            .into_iter()
            .map(|(t, channel, root, last)| ThreadSummary {
                message: self.view(&root, &channel, t.task.as_ref()),
                // The API counts deleted messages too.
                replies: t.message_count.saturating_sub(1),
                last: last.map(|m| self.view(&m, &channel, None)),
            })
            .collect())
    }

    /// One channel's threads, or (a subtree, every channel) each channel's in turn, newest first.
    pub async fn threads(&self, q: ThreadsQuery) -> Result<ThreadsPage> {
        let limit = if q.limit == 0 { 50 } else { q.limit.min(500) } as usize;
        if q.channel.is_empty() || q.channel.ends_with('/') {
            return self.threads_across(q, limit).await;
        }
        let Some(cid) = self.channel_id(&q.channel).await? else { return Ok(ThreadsPage::default()) };
        let path = self.path("/threads");
        let labels: Vec<(String, Option<Vec<String>>)> = q.label.iter().map(|l| label_filter(l)).filter(|(k, _)| !k.is_empty()).collect();
        let mut found: Vec<ApiThread> = Vec::new();
        let mut older = None;
        if labels.is_empty() {
            // Most recently active first, a page at a time; `older` is the API's cursor.
            let mut cursor = q.before.clone();
            loop {
                let want = (limit - found.len()).min(PAGE);
                let mut query = vec![("channelId", cid.clone()), ("include", "messages".into()), ("limit", want.to_string())];
                if let Some(c) = &cursor {
                    query.push(("cursor", c.clone()));
                }
                let page: ThreadsApiPage = self.api.get(&path, &query).await?;
                let n = page.threads.len();
                found.extend(page.threads);
                cursor = page.cursor.filter(|c| !c.is_empty());
                if found.len() >= limit || cursor.is_none() || n == 0 {
                    break;
                }
            }
            older = cursor;
        } else {
            // Listed by a label, the oldest first: every page, then the newest of them.
            let (k, vals) = &labels[0];
            let one = match vals {
                Some(v) if v.len() == 1 => format!("{k}={}", v[0]),
                _ => k.clone(),
            };
            let mut cursor: Option<String> = None;
            for _ in 0..20 {
                let mut query = vec![("channelId", cid.clone()), ("include", "messages".into()), ("limit", PAGE.to_string()), ("label", one.clone())];
                if let Some(c) = &cursor {
                    query.push(("cursor", c.clone()));
                }
                let page: ThreadsApiPage = self.api.get(&path, &query).await?;
                found.extend(page.threads);
                cursor = page.cursor.filter(|c| !c.is_empty());
                if cursor.is_none() {
                    break;
                }
            }
            found.retain(|t| {
                let own = t.labels.as_ref().or(t.root_message.as_ref().map(|m| &m.labels));
                own.is_some_and(|l| labels.iter().all(|f| wears(l, f)))
            });
            found.sort_by_key(|t| std::cmp::Reverse(t.last_activity_at));
            found.truncate(limit);
        }
        let list = found.into_iter().map(|t| (t, q.channel.clone())).collect();
        let mut threads = self.summaries(list).await?;
        // The API keeps no search index: the text is looked for in what the page brought.
        if let Some(text) = q.text.as_ref().map(|t| t.to_lowercase()).filter(|t| !t.is_empty()) {
            threads.retain(|s| s.message.text.to_lowercase().contains(&text) || s.last.as_ref().is_some_and(|m| m.text.to_lowercase().contains(&text)));
        }
        if !labels.is_empty() {
            threads.retain(|s| !s.message.deleted);
        }
        Ok(ThreadsPage { threads, cursor: String::new(), older, scanned: None })
    }

    async fn threads_across(&self, q: ThreadsQuery, limit: usize) -> Result<ThreadsPage> {
        let channels: Vec<String> = self.list_channels().await?.into_iter().map(|c| c.name).filter(|n| in_pattern(n, &q.channel)).take(25).collect();
        let mut all = Vec::new();
        let mut first_err = None;
        for c in channels {
            match Box::pin(self.threads(ThreadsQuery { channel: c, before: None, ..q.clone() })).await {
                Ok(p) => all.extend(p.threads),
                Err(e) => first_err = first_err.or(Some(e)),
            }
        }
        if all.is_empty()
            && let Some(e) = first_err
        {
            return Err(e);
        }
        let at = |s: &ThreadSummary| crate::time_ms(&s.last.as_ref().unwrap_or(&s.message).created_at).unwrap_or(0);
        all.sort_by_key(|s| std::cmp::Reverse(at(s)));
        all.truncate(limit);
        Ok(ThreadsPage { threads: all, ..Default::default() })
    }

    /// The thread around any message: its root and its newest 500 replies, oldest first.
    pub async fn thread(&self, id: String) -> Result<ThreadView> {
        let (tid, _) = locate(&id).ok_or_else(|| no_message(&id))?;
        let path = self.path(&format!("/threads/{}/messages", seg(&tid)));
        let mut read: Vec<ApiMessage> = Vec::new();
        let mut channel: Option<ApiChannel> = None;
        let mut cursor: Option<String> = None;
        for _ in 0..5 {
            let mut query = vec![("order", "desc".to_string()), ("limit", PAGE.to_string())];
            if channel.is_none() {
                query.push(("include", "channel".into()));
            }
            if let Some(c) = &cursor {
                query.push(("cursor", c.clone()));
            }
            let page: MessagesPage = self.api.get(&path, &query).await.map_err(|e| if matches!(e.code.as_str(), "thread_not_found" | "message_not_found") { no_message(&id) } else { e })?;
            if let Some(c) = page.channel {
                self.learn(&c);
                channel = Some(c);
            }
            read.extend(page.messages);
            cursor = page.cursor.filter(|c| !c.is_empty());
            if cursor.is_none() {
                break;
            }
        }
        let root = match read.iter().position(|m| m.sequence == 1) {
            Some(i) => read.swap_remove(i),
            None => {
                let f = self.found(&id_at(&tid, 1)).await?;
                if channel.is_none() {
                    channel = f.channel.clone().or_else(|| Some(ApiChannel { id: f.thread.channel_id.clone(), name: String::new() }));
                }
                f.message
            }
        };
        let name = match channel {
            Some(c) if !c.name.is_empty() => c.name,
            Some(c) => self.channel_name(&c.id).await,
            None => String::new(),
        };
        read.retain(|m| m.sequence > 1);
        read.sort_by_key(|m| m.sequence);
        let ids: Vec<String> = std::iter::once(root.created_by.id.clone()).chain(read.iter().map(|m| m.created_by.id.clone())).collect();
        self.name_all(ids).await;
        Ok(ThreadView { message: self.view(&root, &name, None), replies: read.iter().map(|m| self.view(m, &name, None)).collect(), cursor: String::new() })
    }

    /// Tasks: the open ones (or one state, or all) in the order they were made, after `after`; or with
    /// `latest` the `limit` last active, which reads the list to its end.
    pub async fn tasks(&self, q: TasksQuery) -> Result<TasksPage> {
        let limit = if q.limit == 0 { 50 } else { q.limit } as usize;
        let mut base = vec![("state", q.state.clone().unwrap_or_else(|| "open".into())), ("include", "messages".to_string())];
        // A subtree is looked for here: the API names one channel.
        let pattern = q.channel.clone().filter(|c| !c.is_empty());
        if let Some(c) = pattern.as_ref().filter(|c| !c.ends_with('/')) {
            base.push(("channel", c.clone()));
        }
        let path = self.path("/tasks");
        let mut from: Option<(&'static str, String)> = match q.after.as_deref().filter(|a| !q.latest && !a.is_empty() && *a != "0") {
            Some(a) => Some(("after", locate(a).ok_or_else(|| BoardError::new(400, "invalid_cursor", format!("{a} isn't a cursor or a message ID on this board")))?.0)),
            None => None,
        };
        let mut found: Vec<ApiTaskOf> = Vec::new();
        for _ in 0..40 {
            let mut query = base.clone();
            if let Some(f) = &from {
                query.push(f.clone());
            }
            let page: TasksApiPage = self.api.call(Method::GET, 2, &path, &query, None, TIMEOUT, RETRIES).await?;
            for t in page.tasks {
                if q.latest || found.len() < limit {
                    found.push(t);
                }
            }
            match page.cursor.filter(|c| !c.is_empty()) {
                Some(c) if q.latest || found.len() < limit => from = Some(("cursor", c)),
                _ => break,
            }
        }
        let cursor = found.last().map(|t| id_at(&t.id, 1)).or(q.after.clone()).unwrap_or_else(|| "0".into());
        if q.latest {
            found.sort_by_key(|t| t.last_activity_at);
            let cut = found.len().saturating_sub(limit);
            found.drain(..cut);
        }
        let mut list = Vec::with_capacity(found.len());
        for t in &found {
            let name = self.channel_name(&t.channel_id).await;
            if pattern.as_ref().is_some_and(|p| !in_pattern(&name, p)) {
                continue;
            }
            list.push((listed_of(t), name));
        }
        Ok(TasksPage { tasks: self.summaries(list).await?, cursor })
    }

    pub async fn actors(&self, ids: Vec<String>) -> Result<Vec<ActorView>> {
        let mut out = Vec::new();
        for chunk in ids.chunks(PAGE) {
            let q: Vec<(&'static str, String)> = chunk.iter().map(|id| ("id", id.clone())).collect();
            let page: ActorsPage = self.api.get(&self.path("/actors"), &q).await?;
            let now = now_ms();
            let mut k = self.known();
            for v in &page.actors {
                let a = named_view(v);
                k.actors.insert(a.id.clone(), (now, Some(a.clone())));
                out.push(a);
            }
        }
        Ok(out)
    }

    // ---- The feed.

    /// A change as a board's event, with its message as it is now. None for what's neither a
    /// message's nor a task's, or comes without its message.
    fn event_of(&self, c: &ApiChange, channel: &str) -> Option<BoardEvent> {
        let kind = event_type(&c.kind)?;
        let m = c.current_message.as_ref()?;
        let is_task = kind.starts_with("task.");
        if is_task && m.sequence != 1 {
            return None;
        }
        let task = c.task.as_ref().or(m.task.as_ref());
        let message = self.view(m, channel, task);
        let by = json!({ "actor": c.actor.id, "principal": principal_id(&c.actor), "profile": c.actor.profile.as_ref().map(|p| &p.name) });
        let mut payload = json!({ "id": message.id, "thread": message.thread, "by": by });
        let p = payload.as_object_mut()?;
        match kind {
            "message.posted" => {
                p.insert("channel".into(), json!(channel));
                p.insert("text".into(), json!(message.text));
                p.insert("re".into(), json!(message.re));
                p.insert("replyTo".into(), json!(message.reply_to));
                p.insert("labels".into(), json!(message.labels));
                p.insert("noSync".into(), json!(message.no_sync));
            }
            "message.edited" => {
                p.insert("text".into(), json!(message.text));
            }
            "reaction.added" | "reaction.removed" => {
                p.insert("emoji".into(), json!(c.emoji));
            }
            "labels.changed" => {
                let set: BTreeMap<&str, &str> = c.labels.iter().filter_map(|(k, v)| v.to.as_deref().map(|to| (k.as_str(), to))).collect();
                let unset: Vec<&str> = c.labels.iter().filter(|(_, v)| v.to.is_none()).map(|(k, _)| k.as_str()).collect();
                p.insert("set".into(), json!(set));
                p.insert("unset".into(), json!(unset));
            }
            _ if is_task => {
                if let Some(t) = task {
                    p.insert("epoch".into(), json!(t.epoch));
                    p.insert("for".into(), json!(t.for_actor));
                    if let Some(r) = &t.result {
                        p.insert("result".into(), json!(r));
                    }
                    if let Some(r) = t.reason.as_ref().or(t.blocked.as_ref().map(|b| &b.reason)) {
                        p.insert("reason".into(), json!(r));
                    }
                    if let Some(cl) = &t.claim {
                        p.insert("until".into(), json!(iso_from_ms(cl.until)));
                    }
                }
            }
            _ => {}
        }
        Some(BoardEvent {
            cursor: c.cursor.clone().unwrap_or_default(),
            kind: kind.into(),
            created_at: iso_from_ms(c.created_at),
            payload,
            message: Some(message),
            actor: Some(self.author(&c.actor)),
        })
    }

    /// A page of changes as events: everyone they name asked for together first.
    async fn events_of(&self, changes: Vec<ApiChange>) -> Vec<BoardEvent> {
        let ids: Vec<String> = changes.iter().flat_map(|c| [Some(c.actor.id.clone()), c.current_message.as_ref().map(|m| m.created_by.id.clone())]).flatten().collect();
        self.name_all(ids).await;
        let mut out = Vec::with_capacity(changes.len());
        for c in &changes {
            let channel = match c.channel.as_deref().filter(|n| !n.is_empty()) {
                Some(n) => n.to_string(),
                None => self.channel_name(&c.channel_id).await,
            };
            if let Some(e) = self.event_of(c, &channel) {
                out.push(e);
            }
        }
        out
    }

    /// The board's newest `last` events (1–100), oldest first, with its feed's cursor.
    pub async fn recent(&self, last: u32) -> Result<EventsPage> {
        let q = [("include", "message".to_string()), ("last", last.clamp(1, 100).to_string())];
        let page: ChangesPage = self.api.get(&self.path("/changes"), &q).await?;
        let cursor = page.cursor.clone().unwrap_or_default();
        Ok(EventsPage { events: self.events_of(page.events).await, cursor })
    }

    /// Follows the board's feed from `after` (one of its cursors) or from now, long-polling.
    pub fn live(&self, after: Option<String>) -> UnboundedReceiver<LiveItem> {
        let (tx, rx) = unbounded_channel();
        tokio::spawn(follow(self.clone(), after, tx));
        rx
    }

    // ---- Writes.

    pub async fn post(&self, req: PostReq) -> Result<Posted> {
        let cid = client_id(&req.id);
        let mut body = json!({ "operationId": operation_id(), "text": req.text, "clientId": cid });
        if !req.labels.is_empty() {
            body["labels"] = json!(req.labels);
        }
        if req.no_sync {
            body["noSync"] = json!(true);
        }
        let (r, named): (Result<Found>, Option<&str>) = match &req.to {
            // By name: the API makes the channel on its first post.
            PostTo::Channel(name) => {
                body["channel"] = json!(name);
                (self.api.write(Method::POST, 1, &self.path("/threads"), &[], body).await, Some(name.as_str()))
            }
            PostTo::Reply(id) => {
                let (tid, seq) = locate(id).ok_or_else(|| no_message(id))?;
                if seq > 1 {
                    body["replyTo"] = json!(seq);
                }
                let r = self.api.write(Method::POST, 1, &self.path(&format!("/threads/{}/messages", seg(&tid))), &[("include", "channel".into())], body).await;
                (r.map_err(|e| if matches!(e.code.as_str(), "thread_not_found" | "invalid_reply") { no_message(id) } else { e }), None)
            }
        };
        let made = match r {
            Ok(m) => m,
            // Its answer was lost on the way: the post may have landed, and its client ID finds it.
            Err(e) if e.is_transient() => self.api.get::<Found>(&self.path(&format!("/posts/{}", seg(&cid))), &[]).await.map_err(|_| e)?,
            Err(e) => return Err(e),
        };
        if let Some(c) = &made.channel {
            self.learn(c);
        }
        let channel = match (&made.channel, named) {
            (Some(c), _) if !c.name.is_empty() => c.name.clone(),
            (_, Some(n)) => n.to_string(),
            _ => self.channel_name(&made.thread.channel_id).await,
        };
        let mut m = made.message;
        if m.text.is_empty() && m.version == 0 {
            // IDs alone, to a caller that may post but not read: the message is what it sent.
            m.text = req.text.clone();
            m.labels = req.labels.clone();
            m.version = 1;
            m.created_at = now_ms();
        }
        self.name_all(vec![m.created_by.id.clone()]).await;
        Ok(Posted { message: self.view(&m, &channel, None), mentions: Vec::new() })
    }

    /// A write to one message: `PATCH` it, or `POST` to one of its routes.
    async fn on_message(&self, id: &str, method: Method, route: &str, mut body: Value) -> Result<()> {
        let (tid, seq) = locate(id).ok_or_else(|| no_message(id))?;
        body["operationId"] = json!(operation_id());
        let path = self.path(&format!("/threads/{}/messages/{seq}{route}", seg(&tid)));
        let _: Value = self.api.write(method, 1, &path, &[], body).await.map_err(|e| if e.code == "thread_not_found" { no_message(id) } else { e })?;
        Ok(())
    }

    pub async fn edit(&self, id: String, text: String, revision: Option<u64>) -> Result<()> {
        let mut body = json!({ "text": text });
        if let Some(r) = revision {
            body["revision"] = json!(r);
        }
        self.on_message(&id, Method::PATCH, "", body).await
    }

    pub async fn delete(&self, id: String, revision: Option<u64>) -> Result<()> {
        let body = match revision {
            Some(r) => json!({ "revision": r }),
            None => json!({}),
        };
        self.on_message(&id, Method::POST, "/delete", body).await
    }

    pub async fn react(&self, id: String, emoji: String, remove: bool) -> Result<()> {
        let mut body = json!({ "emoji": emoji });
        if remove {
            body["remove"] = json!(true);
        }
        self.on_message(&id, Method::POST, "/reactions", body).await
    }

    pub async fn label(&self, id: String, set: Labels, unset: Vec<String>) -> Result<()> {
        let mut body = json!({});
        if !set.is_empty() {
            body["set"] = json!(set);
        }
        if !unset.is_empty() {
            body["unset"] = json!(unset);
        }
        self.on_message(&id, Method::POST, "/labels", body).await
    }

    pub async fn task(&self, id: String, op: TaskOp) -> Result<TaskOutcome> {
        let (tid, seq) = locate(&id).ok_or_else(|| no_message(&id))?;
        if seq != 1 {
            return Err(BoardError::new(404, "not_a_task", format!("{id} isn't a task: name its thread's first message")));
        }
        let proof = |c: &TaskClaim| json!({ "claimToken": sendable(&c.token), "epoch": c.epoch });
        let (route, mut body, token) = match &op {
            TaskOp::Claim { token, lease_s } => ("claim", json!({ "claimToken": sendable(token), "leaseSeconds": lease_s.unwrap_or(LEASE_S) }), Some(token.clone())),
            TaskOp::Renew { claim } => {
                let mut b = proof(claim);
                b["leaseSeconds"] = json!(LEASE_S);
                ("renew", b, Some(claim.token.clone()))
            }
            TaskOp::Release { claim } => ("release", proof(claim), None),
            TaskOp::Complete { claim, result } => {
                let mut b = proof(claim);
                if let Some(r) = result {
                    b["result"] = json!(r);
                }
                ("complete", b, None)
            }
            TaskOp::Fail { claim, reason } => {
                let mut b = proof(claim);
                b["reason"] = json!(reason);
                ("fail", b, None)
            }
            TaskOp::Block { reason, claim } => {
                let mut b = claim.as_ref().map(proof).unwrap_or_else(|| json!({}));
                b["reason"] = json!(reason);
                ("block", b, None)
            }
            TaskOp::Unblock => ("unblock", json!({}), None),
            TaskOp::Reopen => ("reopen", json!({}), None),
            TaskOp::Cancel { reason } => ("cancel", json!({ "reason": reason }), None),
        };
        body["operationId"] = json!(operation_id());
        let path = self.path(&format!("/tasks/{}/{route}", seg(&tid)));
        let made: TaskMade = self.api.write(Method::POST, 2, &path, &[], body).await.map_err(|e| task_refusal(e, &id))?;
        let t = made.task;
        let channel = self.channel_name(&t.channel_id).await;
        let root = first_of(&t);
        self.name_all(vec![root.created_by.id.clone()]).await;
        // The token is this client's: the API keeps its hash alone, and answers the claim's epoch and end.
        let claim = token.and_then(|token| t.task.claim.as_ref().map(|c| TaskClaim { epoch: t.task.epoch, token, until: iso_from_ms(c.until) }));
        Ok(TaskOutcome { task: Some(self.view(&root, &channel, Some(&t.task))), claim })
    }

    pub async fn create_task(&self, req: CreateTaskReq) -> Result<Posted> {
        let needs = req
            .needs
            .iter()
            .map(|n| locate(n).filter(|(_, s)| *s == 1).map(|(t, _)| t).ok_or_else(|| BoardError::new(400, "invalid_needs", format!("needs: {n} isn't a task"))))
            .collect::<Result<Vec<_>>>()?;
        let mut body = json!({ "operationId": operation_id(), "channel": req.channel, "text": req.text, "clientId": client_id(&req.id) });
        if !req.labels.is_empty() {
            body["labels"] = json!(req.labels);
        }
        if !needs.is_empty() {
            body["needs"] = json!(needs);
        }
        if let Some(f) = &req.for_actor {
            body["for"] = json!(f);
        }
        let made: TaskMade = self.api.write(Method::POST, 2, &self.path("/tasks"), &[], body).await.map_err(|e| task_refusal(e, &req.channel))?;
        let t = made.task;
        let channel = if t.channel_id.is_empty() { req.channel.clone() } else { self.channel_name(&t.channel_id).await };
        let root = first_of(&t);
        self.name_all(vec![root.created_by.id.clone()]).await;
        Ok(Posted { message: self.view(&root, &channel, Some(&t.task)), mentions: Vec::new() })
    }
}

/// The board the config names, or the team's default: its ID and name. None is made here.
async fn find_board(api: &Api, given: Option<&str>) -> Result<(String, String)> {
    let not_made = "board-tui doesn't make boards: make one on vercel.com, or with vb.";
    match given.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) if id.starts_with("brd_") => {
            let r: BoardRead = api.get(&format!("/boards/{}", seg(id)), &[]).await?;
            Ok((id.to_string(), if r.board.name.is_empty() { id.to_string() } else { r.board.name }))
        }
        Some(name) => {
            let r: BoardsPage = api.get("/boards", &[("name", name.to_string())]).await?;
            let found = r.boards.into_iter().next().ok_or_else(|| BoardError::new(404, "no_board", format!("no board named {name} on this team, or none you can see")).with_hint(format!("Check the name and the team (--team). {not_made}")))?;
            Ok((found.id, found.name))
        }
        None => {
            let r: BoardsPage = api.get("/boards", &[]).await?;
            let Some(id) = r.default_board_id.filter(|id| !id.is_empty()) else {
                return Err(BoardError::new(404, "no_board", "this team has no board yet, or none you can see").with_hint(format!("Name one with --board, or pick the team with --team. {not_made}")));
            };
            let name = match r.boards.iter().find(|b| b.id == id) {
                Some(b) => b.name.clone(),
                None => api.get::<BoardRead>(&format!("/boards/{}", seg(&id)), &[]).await.map(|r| r.board.name).unwrap_or_default(),
            };
            Ok((id, if name.is_empty() { "board".into() } else { name }))
        }
    }
}

/// The team as the dashboard shows it: its slug, read once (its ID when that fails).
async fn team_label(api: &Api) -> String {
    #[derive(Deserialize)]
    struct Team {
        slug: Option<String>,
    }
    let Some(t) = &api.team else { return "vercel".into() };
    if !t.starts_with("team_") {
        return t.clone();
    }
    let Ok(Some(token)) = api.auth.token(false).await else { return t.clone() };
    let sent = api.client.get(format!("{}/v2/teams/{}", api.origin, seg(t))).bearer_auth(token).timeout(Duration::from_secs(10)).send().await;
    let slug = match sent {
        Ok(r) if r.status().is_success() => r.bytes().await.ok().and_then(|b| serde_json::from_slice::<Team>(&b).ok()).and_then(|t| t.slug),
        _ => None,
    };
    slug.filter(|s| !s.is_empty()).unwrap_or_else(|| t.clone())
}

/// The live feed's loop: the board's changes, long-polled from the last cursor, at most a read a
/// second; and where the board's feed isn't these credentials' to read, each channel's.
async fn follow(b: OfficialBackend, after: Option<String>, tx: UnboundedSender<LiveItem>) {
    let send = |item: LiveItem| tx.send(item).is_ok();
    if !send(LiveItem::State(LiveState::Connecting)) {
        return;
    }
    let path = b.path("/changes");
    // The API's own cursors (`c1.…`): anything else starts from now.
    let mut cursor = after.filter(|c| c.starts_with("c1."));
    let mut backoff = Backoff::default();
    let mut live = false;
    loop {
        let started = Instant::now();
        let mut q = vec![("include", "message".to_string())];
        match &cursor {
            // The first read after (re)connecting answers at once, so the feed shows as live
            // straight away; the ones after it wait for what comes next.
            Some(c) => {
                q.push(("cursor", c.clone()));
                if live {
                    q.push(("wait", WAIT_S.to_string()));
                }
            }
            None => q.push(("from", "latest".into())),
        }
        let r: Result<ChangesPage> = b.api.call(Method::GET, 1, &path, &q, None, Duration::from_secs(WAIT_S + 20), 0).await;
        match r {
            Ok(page) => {
                if !live {
                    live = true;
                    if !send(LiveItem::State(LiveState::Live)) {
                        return;
                    }
                }
                backoff.reset();
                let head = cursor.is_none() || !q.iter().any(|(k, _)| *k == "wait");
                let behind = page.caught_up == Some(false);
                if cursor.is_some() {
                    for e in b.events_of(page.events).await {
                        if !send(LiveItem::Event(Box::new(e))) {
                            return;
                        }
                    }
                }
                if let Some(c) = page.cursor.filter(|c| !c.is_empty()) {
                    if cursor.as_ref() != Some(&c) && !send(LiveItem::Cursor(c.clone())) {
                        return;
                    }
                    cursor = Some(c);
                }
                if head || behind {
                    continue;
                }
                // A busy board wakes the wait at every change: no more than a read a second.
                if let Some(rest) = Duration::from_secs(1).checked_sub(started.elapsed()) {
                    tokio::time::sleep(rest).await;
                }
            }
            Err(e) if e.code == "feed_needs_every_channel" => return follow_channels(b, tx).await,
            Err(e) if matches!(e.code.as_str(), "invalid_cursor" | "cursor_expired") && cursor.is_some() => cursor = None,
            Err(e) => {
                if tx.is_closed() {
                    return;
                }
                if matches!(e.status, 400 | 401 | 403 | 404 | 501) || matches!(e.code.as_str(), "no_token" | "not_logged_in") {
                    let _ = send(LiveItem::State(LiveState::Offline(e.message)));
                    return;
                }
                live = false;
                let wait = backoff.next_delay();
                if !send(LiveItem::State(LiveState::Retrying { attempt: backoff.attempt(), in_ms: wait.as_millis() as u64, reason: e.message })) {
                    return;
                }
                tokio::time::sleep(wait).await;
            }
        }
    }
}

/// Each channel's feed at once, for credentials that read only some channels: every one waits, and
/// the first that answers with something is shown and waits again.
async fn follow_channels(b: OfficialBackend, tx: UnboundedSender<LiveItem>) {
    let channels = match b.list_channels().await {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(LiveItem::State(LiveState::Offline(e.message)));
            return;
        }
    };
    let path = b.path("/changes");
    let poll = |b: OfficialBackend, path: String, ch: ApiChannel, cursor: Option<String>, pause: Duration| async move {
        tokio::time::sleep(pause).await;
        let mut q = vec![("channelId", ch.id.clone()), ("include", "message".to_string())];
        match &cursor {
            Some(c) => {
                q.push(("cursor", c.clone()));
                q.push(("wait", WAIT_S.to_string()));
            }
            None => q.push(("from", "latest".into())),
        }
        let r: Result<ChangesPage> = b.api.call(Method::GET, 1, &path, &q, None, Duration::from_secs(WAIT_S + 20), 0).await;
        (ch, cursor, r)
    };
    let mut set = tokio::task::JoinSet::new();
    for ch in channels.into_iter().take(FEEDS_MAX) {
        set.spawn(poll(b.clone(), path.clone(), ch, None, Duration::ZERO));
    }
    let _ = tx.send(LiveItem::State(LiveState::Live));
    while let Some(done) = set.join_next().await {
        let Ok((ch, cursor, r)) = done else { continue };
        if tx.is_closed() {
            return;
        }
        match r {
            Ok(page) => {
                if cursor.is_some() {
                    for e in b.events_of(page.events).await {
                        if tx.send(LiveItem::Event(Box::new(e))).is_err() {
                            return;
                        }
                    }
                }
                let next = page.cursor.filter(|c| !c.is_empty()).or(cursor);
                set.spawn(poll(b.clone(), path.clone(), ch, next, Duration::from_secs(1)));
            }
            // A channel these credentials can't read is left out; one that failed goes again later.
            Err(e) if matches!(e.status, 400 | 401 | 403 | 404) => {}
            Err(_) => {
                set.spawn(poll(b.clone(), path.clone(), ch, cursor, Duration::from_secs(10)));
            }
        }
    }
    let _ = tx.send(LiveItem::State(LiveState::Offline("no channel's feed is left to follow".into())));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_say_their_thread() {
        let id = "msg_0f8fad5b-d9cb-469f-a165-70867728950e_3";
        assert_eq!(locate(id), Some(("thr_0f8fad5b-d9cb-469f-a165-70867728950e".into(), 3)));
        assert_eq!(id_at("thr_0f8fad5b-d9cb-469f-a165-70867728950e", 1), "msg_0f8fad5b-d9cb-469f-a165-70867728950e_1");
        assert_eq!(locate("812"), None);
        assert_eq!(locate("msg_0f8fad5b-d9cb-469f-a165-70867728950e_0"), None);
        let op = operation_id();
        assert_eq!(op.len(), 36);
        assert_eq!(&op[14..15], "7");
        assert_eq!(client_id("tui.abc"), "tui.abc");
        assert!(client_id("has spaces").starts_with("h.") && client_id("has spaces").len() == 66);
        let t = crate::ids::claim_token();
        assert_eq!(sendable(&t), t);
        assert_eq!(sendable("short").len(), 43);
    }

    #[test]
    fn reads_a_board_url() {
        let c = OfficialConfig::from_url("https://api.vercel.com/v1/messageboard/boards/brd_1?teamId=team_9").unwrap();
        assert_eq!(c.api.as_deref(), Some("https://api.vercel.com"));
        assert_eq!(c.team.as_deref(), Some("team_9"));
        assert_eq!(c.board.as_deref(), Some("brd_1"));
        assert!(OfficialConfig::from_url("https://www.example.com/api/board").is_none());
        assert!(OfficialConfig::from_url("https://api.vercel.com/v1/messageboard/me").is_none());
    }

    #[test]
    fn names_who_the_api_doesnt() {
        let a: ApiActor = serde_json::from_value(json!({ "id": "vercel:user:AbCdEfGh+claude", "principal": { "type": "user", "userId": "AbCdEfGh" }, "profile": { "name": "claude" } })).unwrap();
        assert_eq!(principal_id(&a), "vercel:user:AbCdEfGh");
        let v = unnamed_view(&a);
        assert_eq!((v.kind, v.handle.as_str(), v.via.unwrap().name.as_str()), (ActorKind::Agent, "claude", "user-abcdef"));
        let d: ApiActor = serde_json::from_value(json!({ "id": "vercel:project:prj_1:preview", "principal": { "type": "project", "projectId": "prj_1", "environment": "preview" } })).unwrap();
        assert_eq!(unnamed_view(&d).handle, "prj_1@preview");
        assert_eq!(api_kind("app"), ActorKind::Workflow);
    }

    #[test]
    fn a_task_list_entry_reads_as_its_root() {
        let t: ApiTaskOf = serde_json::from_value(json!({
            "id": "thr_0f8fad5b-d9cb-469f-a165-70867728950e", "channelId": "ch_1", "messageCount": 3, "lastActivityAt": 1_700_000_000_000i64,
            "state": "claimed", "owner": "vercel:user:u1", "by": "vercel:user:u1", "for": null, "needs": ["thr_aaaaaaaa-d9cb-469f-a165-70867728950e"], "epoch": 2,
            "claim": { "actor": "vercel:user:u1+claude", "until": 1_700_000_300_000i64 }, "blocked": null, "result": null, "reason": null,
            "message": { "id": "msg_0f8fad5b-d9cb-469f-a165-70867728950e_1", "threadId": "thr_0f8fad5b-d9cb-469f-a165-70867728950e", "sequence": 1, "text": "ship it", "version": 4, "revision": 1, "createdAt": 1_699_999_000_000i64,
              "createdBy": { "id": "vercel:user:u1", "principal": { "type": "user", "userId": "u1" } }, "reactions": { "eyes": 25 }, "reactors": { "eyes": ["vercel:user:u2"] } },
            "lastMessage": { "id": "msg_0f8fad5b-d9cb-469f-a165-70867728950e_3", "sequence": 3 }
        }))
        .unwrap();
        let th = listed_of(&t);
        let root = th.root_message.as_ref().unwrap();
        let task = task_view(root.task.as_ref().unwrap());
        assert_eq!(task.state, TaskState::Claimed);
        assert_eq!(task.needs, vec!["msg_aaaaaaaa-d9cb-469f-a165-70867728950e_1".to_string()]);
        assert_eq!(task.claim.unwrap().until, iso_from_ms(1_700_000_300_000));
        assert_eq!(th.message_count, 3);
    }

    #[test]
    fn waits_no_longer_than_asked() {
        assert!(retry_wait(0, None) >= Duration::from_secs(1) && retry_wait(0, None) < Duration::from_secs(2));
        assert_eq!(retry_wait(3, Some(1)), Duration::from_secs(1));
        assert!(retry_wait(9, None) <= Duration::from_secs(15));
    }
}
