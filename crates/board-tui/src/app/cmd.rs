//! What the app asks the outside world for (`Cmd`), and what comes back (`Msg`). Backend calls
//! run as tasks; their results come back to `update` as messages.

use board_client::backend::*;
use board_client::live::LiveItem;
use board_client::model::*;
use board_client::{Backend, Result};
use ratatui::crossterm::event::Event as TermEvent;

#[derive(Debug)]
pub enum Cmd {
    LoadMe,
    LoadChannels,
    LoadThreads { channel: String, before: Option<String> },
    LoadThread(String),
    LoadTasks,
    /// Threads with a label across a scope (a label view): one read where the backend reads across
    /// channels, else one per channel.
    LoadLabeled { key: String, scope: String, label: String, channels: Vec<String> },
    LoadRecent,
    LoadActors(Vec<String>),
    StartLive(Option<String>),
    Post { local_id: String, req: PostReq },
    CreateTask { local_id: String, req: CreateTaskReq },
    Edit { id: String, text: String, revision: Option<u64> },
    Delete { id: String, revision: Option<u64> },
    React { id: String, emoji: String, remove: bool },
    Label { id: String, set: Labels, unset: Vec<String> },
    Task { root: String, op: TaskOp },
    SetProfile(Option<Profile>),
    /// Terminal side effects: the clipboard (OSC 52), a browser, a desktop notification.
    Copy(String),
    OpenUrl(String),
    Notify { title: String, body: String },
    /// Ask the terminal its background again (the answer comes as `Msg::TermBg`).
    AskBg,
    /// A setting changed in the app, for the config file: `lang`, `theme`, `density`, `icons`.
    SaveSetting { key: &'static str, value: String },
}

#[derive(Debug)]
pub enum Msg {
    Term(TermEvent),
    /// The terminal's background, as it answered.
    TermBg(u32),
    Live(LiveItem),
    Me(Result<Me>),
    Channels(Result<Vec<ChannelView>>),
    Threads {
        channel: String,
        #[allow(dead_code)]
        more: bool,
        r: Result<ThreadsPage>,
    },
    Thread { id: String, r: Result<ThreadView> },
    Tasks(Result<TasksPage>),
    Labeled { key: String, r: Result<Vec<ThreadSummary>> },
    Recent(Result<EventsPage>),
    Actors(Result<Vec<ActorView>>),
    Posted { local_id: String, r: Result<Posted> },
    Done {
        what: &'static str,
        /// The message it was about.
        id: String,
        r: Result<()>,
    },
    Task { root: String, op: &'static str, r: Result<TaskOutcome> },
    ProfileSet,
    /// The config file couldn't take a setting: why.
    SaveFailed(String),
}

impl Cmd {
    /// Whether the backend runs this one (the loop does the rest).
    pub fn is_backend(&self) -> bool {
        !matches!(self, Cmd::StartLive(_) | Cmd::Copy(_) | Cmd::OpenUrl(_) | Cmd::Notify { .. } | Cmd::AskBg | Cmd::SaveSetting { .. })
    }
}

/// Runs one backend command to its message.
pub async fn run(b: Backend, cmd: Cmd) -> Option<Msg> {
    Some(match cmd {
        Cmd::LoadMe => Msg::Me(b.me().await),
        Cmd::LoadChannels => Msg::Channels(b.channels().await),
        Cmd::LoadThreads { channel, before } => {
            let more = before.is_some();
            let r = b.threads(ThreadsQuery { channel: channel.clone(), before, limit: 50, ..Default::default() }).await;
            Msg::Threads { channel, more, r }
        }
        Cmd::LoadThread(id) => {
            let r = b.thread(id.clone()).await;
            Msg::Thread { id, r }
        }
        Cmd::LoadTasks => {
            // Every open task, a page at a time, then the latest finished ones ("all" alone would
            // bring the oldest).
            let mut page = TasksPage::default();
            let mut after = None;
            for _ in 0..8 {
                let q = TasksQuery { state: Some("open".into()), after: after.clone(), limit: 500, ..Default::default() };
                let p = match b.tasks(q).await {
                    Ok(p) => p,
                    Err(e) if page.tasks.is_empty() => return Some(Msg::Tasks(Err(e))),
                    Err(_) => break,
                };
                let full = p.tasks.len() >= 500;
                page.tasks.extend(p.tasks);
                if !full || p.cursor.is_empty() || after.as_ref() == Some(&p.cursor) {
                    page.cursor = p.cursor;
                    break;
                }
                after = Some(p.cursor);
            }
            for state in ["completed", "failed", "canceled"] {
                if let Ok(done) = b.tasks(TasksQuery { state: Some(state.into()), limit: 100, latest: true, ..Default::default() }).await {
                    page.tasks.extend(done.tasks);
                }
            }
            Msg::Tasks(Ok(page))
        }
        Cmd::LoadLabeled { key, scope, label, channels } => {
            let q = |channel: String| ThreadsQuery { channel, label: vec![label.clone()], limit: 200, ..Default::default() };
            let r = if channels.is_empty() {
                b.threads(q(scope)).await.map(|p| p.threads)
            } else {
                let mut all = Vec::new();
                let mut err = None;
                for c in channels {
                    match b.threads(q(c)).await {
                        Ok(p) => all.extend(p.threads),
                        Err(e) => err = Some(e),
                    }
                }
                match err {
                    Some(e) if all.is_empty() => Err(e),
                    _ => Ok(all),
                }
            };
            Msg::Labeled { key, r }
        }
        Cmd::LoadRecent => Msg::Recent(b.recent(100).await),
        Cmd::LoadActors(ids) => Msg::Actors(b.actors(ids).await),
        Cmd::Post { local_id, req } => Msg::Posted { local_id, r: b.post(req).await },
        Cmd::CreateTask { local_id, req } => Msg::Posted { local_id, r: b.create_task(req).await },
        Cmd::Edit { id, text, revision } => Msg::Done { what: "edit", r: b.edit(id.clone(), text, revision).await, id },
        Cmd::Delete { id, revision } => Msg::Done { what: "delete", r: b.delete(id.clone(), revision).await, id },
        Cmd::React { id, emoji, remove } => Msg::Done { what: "react", r: b.react(id.clone(), emoji, remove).await, id },
        Cmd::Label { id, set, unset } => Msg::Done { what: "label", r: b.label(id.clone(), set, unset).await, id },
        Cmd::Task { root, op } => {
            let name = op.name();
            let r = b.task(root.clone(), op).await;
            Msg::Task { root, op: name, r }
        }
        Cmd::SetProfile(p) => {
            b.set_profile(p);
            Msg::ProfileSet
        }
        Cmd::StartLive(_) | Cmd::Copy(_) | Cmd::OpenUrl(_) | Cmd::Notify { .. } | Cmd::AskBg | Cmd::SaveSetting { .. } => return None,
    })
}
