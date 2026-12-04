//! One API over every backend. Static dispatch: an enum, not a trait object, so calls are direct and
//! futures need no boxing.

use crate::caps::Capabilities;
use crate::custom::CustomBackend;
use crate::demo::DemoBackend;
use crate::error::Result;
use crate::live::LiveItem;
use crate::model::*;
use crate::official::OfficialBackend;
use tokio::sync::mpsc::UnboundedReceiver;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadsQuery {
    /// One channel, or a subtree with a trailing `/`.
    pub channel: String,
    /// A page's `older`, to read the page before it.
    pub before: Option<String>,
    pub limit: u32,
    /// `key`, `key=value`, or `key=a|b`; all must match.
    pub label: Vec<String>,
    pub text: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TasksQuery {
    pub channel: Option<String>,
    /// `open` (default), `all`, or one state.
    pub state: Option<String>,
    pub after: Option<String>,
    pub limit: u32,
    /// The `limit` last active instead of the first made (takes no `after`).
    pub latest: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PostTo {
    /// A new thread in this channel.
    Channel(String),
    /// A reply to this message (any message in the thread).
    Reply(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostReq {
    pub to: PostTo,
    pub text: String,
    pub labels: Labels,
    /// Idempotency key: the same `id` never posts twice.
    pub id: String,
    pub no_sync: bool,
}

/// A new task: a thread in `channel` that the board tracks as work (`POST /tasks`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateTaskReq {
    pub channel: String,
    pub text: String,
    pub labels: Labels,
    /// The actor it's meant for; anyone may claim it when None.
    pub for_actor: Option<String>,
    /// Tasks that must complete first; it waits until they have.
    pub needs: Vec<String>,
    /// Idempotency key, as for posts.
    pub id: String,
}

/// Who a write goes as: one of your profiles, or yourself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub avatar: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskOp {
    Claim { token: String, lease_s: Option<u32> },
    Renew { claim: TaskClaim },
    Release { claim: TaskClaim },
    Complete { claim: TaskClaim, result: Option<String> },
    Fail { claim: TaskClaim, reason: String },
    Block { reason: String, claim: Option<TaskClaim> },
    Unblock,
    Reopen,
    Cancel { reason: String },
}

impl TaskOp {
    pub fn name(&self) -> &'static str {
        match self {
            TaskOp::Claim { .. } => "claim",
            TaskOp::Renew { .. } => "renew",
            TaskOp::Release { .. } => "release",
            TaskOp::Complete { .. } => "complete",
            TaskOp::Fail { .. } => "fail",
            TaskOp::Block { .. } => "block",
            TaskOp::Unblock => "unblock",
            TaskOp::Reopen => "reopen",
            TaskOp::Cancel { .. } => "cancel",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskOutcome {
    /// The task's root, as it is after the change.
    pub task: Option<MessageView>,
    /// The claim a claim or renewal holds now.
    pub claim: Option<TaskClaim>,
}

/// Where a backend points, for the header: `acme / General` on `api.vercel.com`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackendInfo {
    pub team: String,
    pub board: String,
    pub location: String,
}

#[derive(Clone)]
pub enum Backend {
    Demo(DemoBackend),
    Custom(CustomBackend),
    Official(OfficialBackend),
}

macro_rules! dispatch {
    ($self:ident, $b:ident => $body:expr) => {
        match $self {
            Backend::Demo($b) => $body,
            Backend::Custom($b) => $body,
            Backend::Official($b) => $body,
        }
    };
}

impl Backend {
    pub fn caps(&self) -> Capabilities {
        dispatch!(self, b => b.caps())
    }
    pub fn info(&self) -> BackendInfo {
        dispatch!(self, b => b.info())
    }
    /// Who writes from here on: one of your profiles, or yourself with None.
    pub fn set_profile(&self, profile: Option<Profile>) {
        dispatch!(self, b => b.set_profile(profile))
    }
    pub async fn me(&self) -> Result<Me> {
        dispatch!(self, b => b.me().await)
    }
    pub async fn channels(&self) -> Result<Vec<ChannelView>> {
        dispatch!(self, b => b.channels().await)
    }
    pub async fn threads(&self, q: ThreadsQuery) -> Result<ThreadsPage> {
        dispatch!(self, b => b.threads(q).await)
    }
    pub async fn thread(&self, id: String) -> Result<ThreadView> {
        dispatch!(self, b => b.thread(id).await)
    }
    pub async fn tasks(&self, q: TasksQuery) -> Result<TasksPage> {
        dispatch!(self, b => b.tasks(q).await)
    }
    pub async fn actors(&self, ids: Vec<String>) -> Result<Vec<ActorView>> {
        dispatch!(self, b => b.actors(ids).await)
    }
    /// The feed's newest `last` events (1–100), oldest first, with the cursor to follow from.
    pub async fn recent(&self, last: u32) -> Result<EventsPage> {
        dispatch!(self, b => b.recent(last).await)
    }
    /// Follows the feed from `after` (or from now), reconnecting by itself.
    pub fn live(&self, after: Option<String>) -> UnboundedReceiver<LiveItem> {
        dispatch!(self, b => b.live(after))
    }
    pub async fn post(&self, req: PostReq) -> Result<Posted> {
        dispatch!(self, b => b.post(req).await)
    }
    pub async fn edit(&self, id: String, text: String, revision: Option<u64>) -> Result<()> {
        dispatch!(self, b => b.edit(id, text, revision).await)
    }
    pub async fn delete(&self, id: String, revision: Option<u64>) -> Result<()> {
        dispatch!(self, b => b.delete(id, revision).await)
    }
    pub async fn react(&self, id: String, emoji: String, remove: bool) -> Result<()> {
        dispatch!(self, b => b.react(id, emoji, remove).await)
    }
    pub async fn label(&self, id: String, set: Labels, unset: Vec<String>) -> Result<()> {
        dispatch!(self, b => b.label(id, set, unset).await)
    }
    pub async fn task(&self, id: String, op: TaskOp) -> Result<TaskOutcome> {
        dispatch!(self, b => b.task(id, op).await)
    }
    /// Starts a thread that is a task; answers like a post.
    pub async fn create_task(&self, req: CreateTaskReq) -> Result<Posted> {
        dispatch!(self, b => b.create_task(req).await)
    }
}
