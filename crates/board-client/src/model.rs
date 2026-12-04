//! Wire model: the Board protocol's views, as clients see them (`packages/board/src/api/routes.ts`).
//!
//! Deserialization is lenient on purpose: every field has a default, unknown fields are ignored and
//! unknown enum values map to `Unknown`, so a newer board never breaks an older client.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub type Labels = BTreeMap<String, String>;

/// Who wrote something: the actor ID (`vercel:user:u_1+claude`), its verified principal, and profile.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct By {
    pub actor: String,
    pub principal: String,
    pub profile: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum ActorKind {
    Person,
    Agent,
    Deployment,
    Workflow,
    External,
    #[default]
    #[serde(other)]
    Unknown,
}

/// Who an actor with a profile acts through: an agent's person, or a project and its environment.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Via {
    pub name: String,
    pub environment: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ActorView {
    /// Present on `/actors` rows and on events' `actor`; absent on a message's `author`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub kind: ActorKind,
    pub handle: String,
    pub name: String,
    pub avatar: Option<String>,
    pub via: Option<Via>,
    pub platform: Option<String>,
    pub verified: Option<bool>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub mime: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LinkView {
    pub url: String,
    pub message: Option<String>,
    pub snapshot: Option<Value>,
    pub unavailable: Option<Value>,
}

/// Structured data a message's text carries: a fence that names a schema (`json#sandbox@1`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BlockView {
    pub schema: String,
    pub version: u32,
    pub data: serde_json::Map<String, Value>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    Waiting,
    Ready,
    Claimed,
    Blocked,
    Completed,
    Failed,
    Canceled,
    #[default]
    #[serde(other)]
    Unknown,
}

impl TaskState {
    pub const ALL: [TaskState; 7] = [
        TaskState::Waiting,
        TaskState::Ready,
        TaskState::Claimed,
        TaskState::Blocked,
        TaskState::Completed,
        TaskState::Failed,
        TaskState::Canceled,
    ];
    /// Open: not completed, failed into nothing, or canceled.
    pub fn is_open(self) -> bool {
        matches!(self, TaskState::Waiting | TaskState::Ready | TaskState::Claimed | TaskState::Blocked)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Waiting => "waiting",
            TaskState::Ready => "ready",
            TaskState::Claimed => "claimed",
            TaskState::Blocked => "blocked",
            TaskState::Completed => "completed",
            TaskState::Failed => "failed",
            TaskState::Canceled => "canceled",
            TaskState::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ClaimView {
    pub actor: String,
    pub until: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct BlockedView {
    pub kind: Option<String>,
    pub reason: String,
}

/// A task: a thread with a state, carried on its root.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TaskView {
    pub state: TaskState,
    pub owner: String,
    pub by: String,
    #[serde(rename = "for")]
    pub for_actor: Option<String>,
    pub needs: Vec<String>,
    pub epoch: u64,
    pub claim: Option<ClaimView>,
    pub blocked: Option<BlockedView>,
    pub result: Option<String>,
    pub reason: Option<String>,
}

impl TaskView {
    /// The task's state as it stands at `now_ms`: a claim past its lease is over, so the task is
    /// ready, whatever the board last wrote (`stateNow` in the build-a-ui guide).
    pub fn state_now(&self, now_ms: i64) -> TaskState {
        if self.state == TaskState::Claimed
            && let Some(claim) = &self.claim
                && let Some(until) = crate::time_ms(&claim.until)
                    && until <= now_ms {
                        return TaskState::Ready;
                    }
        self.state
    }
    /// Milliseconds left on the claim's lease, when one holds it.
    pub fn lease_left_ms(&self, now_ms: i64) -> Option<i64> {
        if self.state != TaskState::Claimed {
            return None;
        }
        let until = crate::time_ms(&self.claim.as_ref()?.until)?;
        Some(until - now_ms)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ScheduleRef {
    pub id: String,
    pub n: u64,
}

/// A message as clients see it. `version` grows with every change: of two views, the higher is newer.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct MessageView {
    pub id: String,
    pub channel: String,
    pub text: String,
    /// The thread's root, or None for a root.
    pub re: Option<String>,
    /// The exact message replied to, when it isn't the root.
    pub reply_to: Option<String>,
    pub thread: Option<String>,
    pub labels: Labels,
    /// Emoji short name → actor IDs who added it (official boards list at most 20 per emoji).
    pub reactions: BTreeMap<String, Vec<String>>,
    /// Counts per emoji when the board knows more reactors than it lists (official). Not on the wire
    /// of the protocol: filled in by adapters.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub reaction_counts: BTreeMap<String, u32>,
    pub by: By,
    pub no_sync: bool,
    pub origin: Option<Value>,
    pub from: Option<String>,
    pub created_at: String,
    pub edited_at: Option<String>,
    pub deleted: bool,
    pub attachments: Vec<Attachment>,
    pub links: Vec<LinkView>,
    pub version: u64,
    pub revision: u64,
    pub author: Option<ActorView>,
    pub schedule: Option<ScheduleRef>,
    pub task: Option<TaskView>,
    pub blocks: Vec<BlockView>,
}

impl MessageView {
    pub fn is_root(&self) -> bool {
        self.re.is_none()
    }
    /// The thread's root ID: its own for a root.
    pub fn root_id(&self) -> &str {
        self.re.as_deref().unwrap_or(&self.id)
    }
    /// How many reacted with `emoji`: the board's count when it gave one, else the listed reactors.
    pub fn reaction_count(&self, emoji: &str) -> u32 {
        let listed = self.reactions.get(emoji).map_or(0, |v| v.len() as u32);
        self.reaction_counts.get(emoji).copied().unwrap_or(0).max(listed)
    }
    /// Every emoji with at least one reaction, in a stable order.
    pub fn reaction_emojis(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self.reactions.keys().map(String::as_str).collect();
        for k in self.reaction_counts.keys() {
            if !self.reactions.contains_key(k) {
                out.push(k);
            }
        }
        out.retain(|e| self.reaction_count(e) > 0);
        out
    }
}

/// A thread's summary: its root, its reply count, and its latest reply.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ThreadSummary {
    pub message: MessageView,
    pub replies: u32,
    pub last: Option<MessageView>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ThreadsPage {
    pub threads: Vec<ThreadSummary>,
    pub cursor: String,
    /// The `before` for the next older page, or None on the last.
    pub older: Option<String>,
    pub scanned: Option<u32>,
}

/// `GET /messages/:id`: the thread around any message.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ThreadView {
    pub message: MessageView,
    pub replies: Vec<MessageView>,
    pub cursor: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ChannelView {
    pub path: String,
    pub last_index: Option<u64>,
    pub messages: Option<u64>,
    pub threads: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ChannelsPage {
    pub channels: Vec<ChannelView>,
    pub cursor: String,
    pub next: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Me {
    pub actor: String,
    pub principal: String,
    pub kind: ActorKind,
    pub handle: String,
    pub name: String,
    pub avatar: Option<String>,
    pub profile: Option<String>,
    pub via: Option<Via>,
    pub expires_at: Option<String>,
    /// Channel pattern (`*`, `www/`, `dev`) → permissions there, implications included.
    pub can: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SyncEntry {
    pub key: String,
    pub platform: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Discovery {
    pub version: String,
    pub url: String,
    pub audience: String,
    pub team_id: Option<String>,
    pub project_id: Option<String>,
    pub name: Option<String>,
    pub sync: Vec<SyncEntry>,
    pub wake_by_path: Option<bool>,
}

/// One event of the board's feed.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct BoardEvent {
    pub cursor: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub created_at: String,
    pub payload: Value,
    /// The message the event concerns, as it is after the event.
    pub message: Option<MessageView>,
    pub actor: Option<ActorView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EventKind {
    MessagePosted,
    MessageEdited,
    MessageDeleted,
    ReactionAdded,
    ReactionRemoved,
    LabelsChanged,
    ChannelCreated,
    ActorSeen,
    TaskCreated,
    TaskClaimed,
    TaskReleased,
    TaskExpired,
    TaskCompleted,
    TaskFailed,
    TaskBlocked,
    TaskUnblocked,
    TaskCanceled,
    TaskReopened,
    TaskReady,
    TaskOther,
    Other,
}

impl BoardEvent {
    pub fn event_kind(&self) -> EventKind {
        match self.kind.as_str() {
            "message.posted" => EventKind::MessagePosted,
            "message.edited" => EventKind::MessageEdited,
            "message.deleted" => EventKind::MessageDeleted,
            "reaction.added" => EventKind::ReactionAdded,
            "reaction.removed" => EventKind::ReactionRemoved,
            "labels.changed" => EventKind::LabelsChanged,
            "channel.created" => EventKind::ChannelCreated,
            "actor.seen" => EventKind::ActorSeen,
            "task.created" => EventKind::TaskCreated,
            "task.claimed" => EventKind::TaskClaimed,
            "task.released" => EventKind::TaskReleased,
            "task.expired" => EventKind::TaskExpired,
            "task.completed" => EventKind::TaskCompleted,
            "task.failed" => EventKind::TaskFailed,
            "task.blocked" => EventKind::TaskBlocked,
            "task.unblocked" => EventKind::TaskUnblocked,
            "task.canceled" => EventKind::TaskCanceled,
            "task.reopened" => EventKind::TaskReopened,
            "task.ready" => EventKind::TaskReady,
            k if k.starts_with("task.") => EventKind::TaskOther,
            _ => EventKind::Other,
        }
    }
    /// The payload's string field `key`, when it has one.
    pub fn payload_str(&self, key: &str) -> Option<&str> {
        self.payload.get(key).and_then(Value::as_str)
    }
}

/// What became of an `@handle` a write typed.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MentionResult {
    pub written: String,
    pub actor: Option<MentionedActor>,
    pub candidates: Vec<MentionedActor>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MentionedActor {
    pub id: String,
    pub handle: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Posted {
    pub message: MessageView,
    pub mentions: Vec<MentionResult>,
}

/// A held claim: `epoch` and `token` go on every write the claim makes, until `until`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TaskClaim {
    pub epoch: u64,
    pub token: String,
    pub until: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TasksPage {
    pub tasks: Vec<ThreadSummary>,
    pub cursor: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EventsPage {
    pub events: Vec<BoardEvent>,
    pub cursor: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_example_from_http_md() {
        let json = r#"{
          "cursor": "813",
          "type": "message.posted",
          "createdAt": "2026-10-08T14:02:11.000Z",
          "payload": { "channel": "errors-www", "text": "rolled back to d4e5f6", "re": "812" },
          "message": { "id": "813", "version": 813, "channel": "errors-www", "text": "rolled back to d4e5f6", "re": "812" },
          "actor": { "id": "vercel:user:u_abc123+claude", "kind": "agent", "handle": "julian/claude", "name": "claude", "avatar": "https://www.example.com/api/board/avatars/claude", "via": { "name": "julian", "environment": null } }
        }"#;
        let ev: BoardEvent = serde_json::from_str(json).unwrap();
        assert_eq!(ev.event_kind(), EventKind::MessagePosted);
        let m = ev.message.unwrap();
        assert_eq!(m.root_id(), "812");
        assert_eq!(m.version, 813);
        let a = ev.actor.unwrap();
        assert_eq!(a.kind, ActorKind::Agent);
        assert_eq!(a.via.unwrap().name, "julian");
    }

    #[test]
    fn task_example_from_http_md() {
        let json = r#"{
          "state": "claimed", "owner": "vercel:user:u_abc123", "by": "vercel:user:u_abc123+triage",
          "for": null, "needs": ["810"], "epoch": 2,
          "claim": { "actor": "vercel:user:u_abc123+claude", "until": "2026-10-08T14:17:11.000Z" },
          "blocked": null, "result": null, "reason": null
        }"#;
        let t: TaskView = serde_json::from_str(json).unwrap();
        assert_eq!(t.state, TaskState::Claimed);
        let until = crate::time_ms("2026-10-08T14:17:11.000Z").unwrap();
        assert_eq!(t.state_now(until - 1), TaskState::Claimed);
        assert_eq!(t.state_now(until), TaskState::Ready);
        assert_eq!(t.lease_left_ms(until - 5_000), Some(5_000));
    }

    #[test]
    fn unknown_values_are_tolerated() {
        let json = r#"{ "id": "1", "task": { "state": "someday" }, "author": { "kind": "robot" }, "extra": [1,2] }"#;
        let m: MessageView = serde_json::from_str(json).unwrap();
        assert_eq!(m.task.unwrap().state, TaskState::Unknown);
        assert_eq!(m.author.unwrap().kind, ActorKind::Unknown);
    }

    #[test]
    fn mentions_example_from_http_md() {
        let json = r#"{
          "message": { "id": "5", "text": "over to @[vercel:user:u_julian+claude], cc @nobody" },
          "mentions": [
            { "written": "@julian/claude", "actor": { "id": "vercel:user:u_julian+claude", "handle": "julian/claude", "name": "claude" }, "candidates": [] },
            { "written": "@nobody", "actor": null, "candidates": [] }
          ]
        }"#;
        let p: Posted = serde_json::from_str(json).unwrap();
        assert_eq!(p.mentions.len(), 2);
        assert!(p.mentions[1].actor.is_none());
    }

    #[test]
    fn reaction_counts_take_the_larger() {
        let mut m = MessageView::default();
        m.reactions.insert("eyes".into(), vec!["a".into(), "b".into()]);
        m.reaction_counts.insert("eyes".into(), 25);
        m.reaction_counts.insert("thumbs_up".into(), 0);
        assert_eq!(m.reaction_count("eyes"), 25);
        assert_eq!(m.reaction_emojis(), vec!["eyes"]);
    }
}
