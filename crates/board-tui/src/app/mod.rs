//! The app: its state, and the questions the views ask of it. `update` changes it; `ui` draws it.

pub mod board;
pub mod cmd;
pub mod input;
pub mod update;

pub use board::{BoardKey, BoardPos, BoardView, Columns};
pub use cmd::{Cmd, Msg};
pub use input::Input;

use crate::i18n::K;
use crate::icons::{IconSet, Icons};
use crate::keymap::Action;
use crate::text::markdown;
use crate::theme::{Theme, ThemePref};
use board_client::backend::BackendInfo;
use board_client::caps::Capabilities;
use board_client::live::LiveState;
use board_client::model::*;
use board_client::store::{in_pattern, Store};
use ratatui::text::Line;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Activity,
    Mentions,
    Tasks,
    Channel(String),
}

impl View {
    pub fn key(&self) -> String {
        match self {
            View::Activity => "activity".into(),
            View::Mentions => "mentions".into(),
            View::Tasks => "tasks".into(),
            View::Channel(c) => format!("#{c}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Sidebar,
    List,
    Detail,
}

/// How much room there is: three panes, two (sidebar on demand), or one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Wide,
    Medium,
    Narrow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Comfortable,
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DensityPref {
    Auto,
    Comfortable,
    Compact,
}

/// A row of the middle list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Thread(String),
    /// A new thread on its way, by local ID.
    Pending(String),
    /// An index into the store's activity.
    Event(usize),
    Mention(String),
    /// A task group header: its state and how many.
    Group(TaskState, usize),
    Task(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Side {
    Nav(View),
    Header,
    Group { name: String, channel: bool, open: bool },
    Channel { path: String, label: String, depth: usize },
}

#[derive(Clone, Debug, Default)]
pub struct ListPos {
    pub sel: usize,
    /// The selected row's key: the selection stays on it as rows come and go.
    pub anchor: Option<String>,
}

/// A message in the open thread: one the board has, or one on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DItem {
    Msg(String),
    Pending(String),
}

pub struct Detail {
    pub root: String,
    pub sel: usize,
    /// At the last message: new ones move the selection along.
    pub follow: bool,
    /// Data blocks as JSON instead of cards.
    pub raw: bool,
    /// Scroll the selection into view at the next draw.
    pub reveal: bool,
    /// A message to select once the thread has loaded.
    pub want: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposeMode {
    /// A new thread (with labels), or a new task.
    New { channel: String, labels: Labels, task: bool },
    Reply { root: String, to: Option<String> },
    Edit { id: String, revision: u64 },
}

impl ComposeMode {
    pub fn draft_key(&self) -> String {
        match self {
            ComposeMode::New { channel, .. } => format!("new:{channel}"),
            ComposeMode::Reply { root, .. } => format!("re:{root}"),
            ComposeMode::Edit { id, .. } => format!("edit:{id}"),
        }
    }
}

pub struct Completion {
    pub start: usize,
    /// What to insert, and how to show it.
    pub items: Vec<(String, String)>,
    pub sel: usize,
}

pub struct Composer {
    pub mode: ComposeMode,
    pub input: Input,
    pub comp: Option<Completion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskAct {
    Claim,
    Renew,
    Release,
    Complete,
    Fail,
    Block,
    Unblock,
    Reopen,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAct {
    Reply,
    React,
    Labels,
    Edit,
    Delete,
    Copy,
    OpenLink,
    Raw,
    Task(TaskAct),
    /// Into the board's column at this index.
    MoveTo(usize),
}

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub key: char,
    pub label: String,
    pub act: MenuAct,
    pub task: bool,
    /// What it does, or why it can't, on the right.
    pub note: Option<String>,
    /// Shown, but can't be picked.
    pub off: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PAct {
    View(View),
    Tab(usize),
    Act(Action),
    NewIn { channel: String, labels: Labels, task: bool },
    Thread(String),
    Lang,
    /// The theme picker.
    Theme,
    SetTheme(ThemePref),
    Density,
    Icons,
    Profile(Option<String>),
    Debug,
    Help,
    Quit,
}

#[derive(Clone, Debug)]
pub struct PItem {
    pub label: String,
    pub hint: String,
    pub act: PAct,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Then {
    Task { root: String, act: TaskAct },
    Delete { id: String, revision: u64 },
    QuitRelease,
}

pub enum Overlay {
    Help { scroll: usize },
    Menu { title: String, items: Vec<MenuItem>, sel: usize },
    Palette { title: String, input: Input, items: Vec<PItem>, shown: Vec<usize>, sel: usize },
    Emoji { target: String, sel: usize },
    Labels { target: String, input: Input },
    Prompt { title: String, input: Input, then: Then, required: bool },
    Confirm { text: String, then: Then },
    Raw { title: String, lines: Vec<String>, scroll: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Ok,
    Error,
    Mention,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub until: i64,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct CacheKey {
    pub id: String,
    pub version: u64,
    pub width: u16,
    pub names: usize,
    pub raw: bool,
}

/// What's under the mouse: drawing leaves these behind, and a click finds the topmost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    /// A tab in the header, by index.
    Tab(usize),
    /// A board column's head, and a card in it.
    Head(usize),
    Card { col: usize, idx: usize },
    /// The open card or thread (focus it); a message in it, by index.
    Detail,
    Item(usize),
    /// Back to the board from the open card.
    Back,
    /// The chat layout: a sidebar entry, a list row.
    Side(usize),
    Row(usize),
    /// A hint that's a key: does what the key does.
    Key(Action),
    /// Inside an overlay, and one of its entries (menu item, palette row, emoji).
    Overlay,
    Entry(usize),
    Toast(usize),
}

/// What a draw learned that the next update needs: scroll offsets, sizes, rendered text.
#[derive(Default)]
pub struct Feedback {
    /// Where things are on screen, in drawing order.
    pub hits: Vec<(ratatui::layout::Rect, Hit)>,
    pub list_top: HashMap<View, usize>,
    pub list_page: usize,
    pub side_top: usize,
    pub detail_scroll: usize,
    /// Each open-thread item's first line and height.
    pub detail_spans: Vec<(usize, usize)>,
    pub detail_view_h: usize,
    pub detail_total: usize,
    /// The board's columns as last grouped.
    pub board_cache: Option<(BoardKey, Rc<Columns>)>,
    /// Per tab: the first column on screen.
    pub board_left: HashMap<usize, usize>,
    /// Per (tab, column key): the first card on screen.
    pub board_top: HashMap<(usize, String), usize>,
    /// Something on screen counts down by the second (a lease).
    pub second_tick: bool,
    pub cache: HashMap<CacheKey, Rc<Vec<Line<'static>>>>,
    pub frame_us: u64,
    pub frame_max_us: u64,
    pub frames: u64,
}

pub struct Settings {
    pub theme: Theme,
    /// What the theme follows; the terminal's background (light or not, its color when known).
    pub theme_pref: ThemePref,
    pub term_light: bool,
    pub term_bg: Option<u32>,
    pub icons: IconSet,
    pub density: DensityPref,
    pub readonly: bool,
    pub paint_bg: bool,
    pub view: Option<View>,
    /// The board layout's views; the chat layout is the tab after them.
    pub views: Vec<BoardView>,
    /// Start on the chat tab instead of the first view.
    pub chat_first: bool,
    /// Channels count as read up to this moment until opened.
    pub read_floor: i64,
    /// Wait before reading the thread under the selection (0: at once).
    pub preview_ms: i64,
}

pub struct App {
    pub store: Store,
    pub caps: Capabilities,
    pub info: BackendInfo,
    pub theme: Theme,
    pub theme_pref: ThemePref,
    pub term_light: bool,
    pub term_bg: Option<u32>,
    /// The last click: where and when (a second one soon after on the same thing opens it).
    pub last_click: Option<(Hit, i64)>,
    pub icons: Icons,
    pub density_pref: DensityPref,
    pub paint_bg: bool,
    pub readonly: bool,
    /// The chat layout's view.
    pub view: View,
    pub views: Vec<BoardView>,
    /// Which tab: a board view, or the chat (`views.len()`).
    pub tab: usize,
    pub board_pos: HashMap<usize, BoardPos>,
    /// Cards the feed just changed, until when to mark them.
    pub flash: HashMap<String, i64>,
    /// Cards with a write on its way.
    pub working: HashSet<String>,
    /// Threads looked at in the board's panel: root → its activity then.
    pub seen: HashMap<String, i64>,
    /// Label reads done (`labeled:scope:key`), and reads that failed (retried on re-entering).
    pub labeled: HashSet<String>,
    pub failed: HashSet<String>,
    pub pane: Pane,
    pub sidebar_sel: usize,
    pub sidebar_shown: bool,
    pub collapsed: HashSet<String>,
    pub task_collapsed: Vec<TaskState>,
    pub positions: HashMap<View, ListPos>,
    pub detail: Option<Detail>,
    pub composer: Option<Composer>,
    pub drafts: HashMap<String, String>,
    pub overlay: Option<Overlay>,
    /// Per tab or chat view (`filter_slot`).
    pub filter: HashMap<String, String>,
    pub filter_input: Option<Input>,
    pub toasts: Vec<Toast>,
    pub live: LiveState,
    pub claims: HashMap<String, TaskClaim>,
    pub renewing: HashSet<String>,
    pub last_read: HashMap<String, i64>,
    pub read_floor: i64,
    pub activity_seen: i64,
    pub mentions_seen: usize,
    pub loading: HashSet<String>,
    pub asked_actors: HashSet<String>,
    pub preview_due: Option<(String, i64)>,
    pub preview_ms: i64,
    pub me_loaded: bool,
    pub now: i64,
    pub size: (u16, u16),
    pub focused: bool,
    pub dirty: bool,
    pub quit: bool,
    pub quit_at: Option<i64>,
    pub debug: bool,
    pub fb: RefCell<Feedback>,
}

const NAV: [View; 3] = [View::Activity, View::Mentions, View::Tasks];

impl App {
    pub fn new(caps: Capabilities, info: BackendInfo, s: Settings, now: i64) -> App {
        App {
            store: Store::new(),
            caps,
            info,
            theme: s.theme,
            theme_pref: s.theme_pref,
            term_light: s.term_light,
            term_bg: s.term_bg,
            last_click: None,
            icons: Icons::new(s.icons),
            density_pref: s.density,
            paint_bg: s.paint_bg,
            readonly: s.readonly,
            view: s.view.unwrap_or(View::Activity),
            tab: if s.chat_first { s.views.len() } else { 0 },
            views: s.views,
            board_pos: HashMap::new(),
            flash: HashMap::new(),
            working: HashSet::new(),
            seen: HashMap::new(),
            labeled: HashSet::new(),
            failed: HashSet::new(),
            pane: Pane::List,
            sidebar_sel: 0,
            sidebar_shown: false,
            collapsed: HashSet::new(),
            task_collapsed: vec![TaskState::Completed, TaskState::Canceled],
            positions: HashMap::new(),
            detail: None,
            composer: None,
            drafts: HashMap::new(),
            overlay: None,
            filter: HashMap::new(),
            filter_input: None,
            toasts: Vec::new(),
            live: LiveState::Connecting,
            claims: HashMap::new(),
            renewing: HashSet::new(),
            last_read: HashMap::new(),
            read_floor: s.read_floor,
            activity_seen: s.read_floor,
            mentions_seen: 0,
            loading: HashSet::new(),
            asked_actors: HashSet::new(),
            preview_due: None,
            preview_ms: s.preview_ms,
            me_loaded: false,
            now,
            size: (120, 40),
            focused: true,
            dirty: true,
            quit: false,
            quit_at: None,
            debug: false,
            fb: RefCell::new(Feedback::default()),
        }
    }

    // ---- read marks ---------------------------------------------------------------------------

    /// What's kept between runs for the board at `url`.
    pub fn marks(&self, url: &str) -> crate::persist::Marks {
        crate::persist::Marks { url: url.to_string(), at: self.now, last_read: self.last_read.clone(), seen: self.seen.clone(), activity_seen: self.activity_seen }
    }

    /// Takes up the marks the last run left.
    pub fn apply_marks(&mut self, m: crate::persist::Marks) {
        self.last_read = m.last_read;
        self.seen = m.seen;
        self.activity_seen = self.activity_seen.max(m.activity_seen);
    }

    // ---- layout -------------------------------------------------------------------------------

    pub fn mode(&self) -> Mode {
        match self.size.0 {
            w if w >= 140 => Mode::Wide,
            w if w >= 100 => Mode::Medium,
            _ => Mode::Narrow,
        }
    }

    pub fn density(&self) -> Density {
        match self.density_pref {
            DensityPref::Comfortable => Density::Comfortable,
            DensityPref::Compact => Density::Compact,
            DensityPref::Auto if self.size.1 < 30 => Density::Compact,
            DensityPref::Auto => Density::Comfortable,
        }
    }

    /// The theme the preference and the terminal make, now.
    pub fn apply_theme(&mut self) {
        self.theme = self.theme_pref.theme(self.term_light, self.term_bg, self.theme.depth);
        self.paint_bg = self.theme_pref.paints();
        self.fb.borrow_mut().cache.clear();
        self.dirty = true;
    }

    /// Something drawn at `r` answers clicks as `h`.
    pub fn hit(&self, r: ratatui::layout::Rect, h: Hit) {
        if r.width > 0 && r.height > 0 {
            self.fb.borrow_mut().hits.push((r, h));
        }
    }

    /// The topmost thing at (x, y).
    pub fn hit_at(&self, x: u16, y: u16) -> Option<Hit> {
        let p = ratatui::layout::Position::new(x, y);
        self.fb.borrow().hits.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, h)| h.clone())
    }

    pub fn sidebar_visible(&self) -> bool {
        match self.mode() {
            Mode::Wide => true,
            Mode::Medium => self.sidebar_shown,
            Mode::Narrow => self.pane == Pane::Sidebar,
        }
    }

    /// The panes on screen, left to right.
    pub fn panes(&self) -> Vec<Pane> {
        match self.mode() {
            Mode::Narrow => vec![self.pane],
            _ => {
                let mut v = Vec::with_capacity(3);
                if self.sidebar_visible() {
                    v.push(Pane::Sidebar);
                }
                v.push(Pane::List);
                v.push(Pane::Detail);
                v
            }
        }
    }

    // ---- the sidebar --------------------------------------------------------------------------

    pub fn side_items(&self) -> Vec<Side> {
        let mut v: Vec<Side> = NAV.iter().cloned().map(Side::Nav).collect();
        v.push(Side::Header);
        let paths: Vec<&str> = self.store.channels().map(|c| c.path.as_str()).collect();
        let mut i = 0;
        while i < paths.len() {
            let p = paths[i];
            let head = p.split('/').next().unwrap_or(p);
            let kids: Vec<&str> = paths.iter().copied().filter(|q| q.starts_with(head) && q.as_bytes().get(head.len()) == Some(&b'/')).collect();
            if kids.is_empty() {
                v.push(Side::Channel { path: p.to_string(), label: p.to_string(), depth: 0 });
                i += 1;
                continue;
            }
            let open = !self.collapsed.contains(head);
            v.push(Side::Group { name: head.to_string(), channel: paths.contains(&head), open });
            if open {
                for k in &kids {
                    v.push(Side::Channel { path: k.to_string(), label: k[head.len() + 1..].to_string(), depth: 1 });
                }
            }
            i += kids.len() + usize::from(paths.contains(&head));
        }
        v
    }

    pub fn channel_unread(&self, path: &str) -> bool {
        let read = self.last_read.get(path).copied().unwrap_or(self.read_floor);
        self.store.channel(path).is_some_and(|c| c.last_activity_ms > read) && self.view != View::Channel(path.to_string())
    }

    /// How many of a channel's loaded threads moved since it was read.
    pub fn channel_unread_count(&self, path: &str) -> usize {
        let read = self.last_read.get(path).copied().unwrap_or(self.read_floor);
        self.store.channel_threads(path).iter().take_while(|r| self.store.thread(r).is_some_and(|t| t.last_activity_ms > read)).count()
    }

    pub fn nav_count(&self, v: &View) -> usize {
        match v {
            View::Activity => self.store.activity().iter().filter(|a| a.created_ms > self.activity_seen).count(),
            View::Mentions => self.store.mention_count().saturating_sub(self.mentions_seen),
            View::Tasks => self.store.tasks(None).iter().filter(|m| m.view.task.as_ref().is_some_and(|t| t.state_now(self.now).is_open())).count(),
            View::Channel(_) => 0,
        }
    }

    // ---- the list -----------------------------------------------------------------------------

    pub fn pos(&self) -> ListPos {
        self.positions.get(&self.view).cloned().unwrap_or_default()
    }

    /// Where the filter is kept: per board tab, or per chat view.
    pub fn filter_slot(&self) -> String {
        if self.on_board() { format!("tab:{}", self.tab) } else { self.view.key() }
    }

    pub fn filter_text(&self) -> Option<String> {
        let live = self.filter_input.as_ref().map(|i| i.text.clone());
        live.or_else(|| self.filter.get(&self.filter_slot()).cloned()).filter(|f| !f.is_empty()).map(|f| f.to_lowercase())
    }

    fn matches(&self, id: &str, f: &Option<String>) -> bool {
        let Some(f) = f else { return true };
        let Some(m) = self.store.msg(id) else { return false };
        if m.view.text.to_lowercase().contains(f) {
            return true;
        }
        if m.view.labels.iter().any(|(k, v)| format!("{k}={v}").contains(f)) {
            return true;
        }
        let a = self.store.author_of(&m.view);
        a.name.to_lowercase().contains(f) || a.handle.to_lowercase().contains(f)
    }

    pub fn rows(&self) -> Vec<Row> {
        let f = self.filter_text();
        match &self.view {
            View::Channel(p) => {
                let mut v: Vec<Row> = self.store.pending().iter().filter(|x| x.re.is_none() && &x.channel == p).map(|x| Row::Pending(x.local_id.clone())).collect();
                v.extend(self.store.channel_threads(p).iter().filter(|r| self.matches(r, &f)).map(|r| Row::Thread(r.clone())));
                v
            }
            View::Activity => {
                let act = self.store.activity();
                (0..act.len())
                    .rev()
                    .filter(|&i| f.is_none() || act[i].message_id.as_deref().is_some_and(|id| self.matches(id, &f)))
                    .map(Row::Event)
                    .collect()
            }
            View::Mentions => self.store.mentions().filter(|m| self.matches(&m.view.id, &f)).map(|m| Row::Mention(m.view.id.clone())).collect(),
            View::Tasks => {
                let mut v = Vec::new();
                for (state, ids) in self.task_groups(&f) {
                    v.push(Row::Group(state, ids.len()));
                    if !self.task_collapsed.contains(&state) {
                        v.extend(ids.into_iter().map(Row::Task));
                    }
                }
                v
            }
        }
    }

    /// Tasks by state, in the order a list reads them: what's moving first.
    pub fn task_groups(&self, f: &Option<String>) -> Vec<(TaskState, Vec<String>)> {
        const ORDER: [TaskState; 7] = [TaskState::Ready, TaskState::Claimed, TaskState::Waiting, TaskState::Blocked, TaskState::Failed, TaskState::Completed, TaskState::Canceled];
        self.group_tasks(&ORDER, f).into_iter().filter(|(_, ids)| !ids.is_empty()).collect()
    }

    fn group_tasks(&self, order: &[TaskState], f: &Option<String>) -> Vec<(TaskState, Vec<String>)> {
        let tasks = self.store.tasks(None);
        order
            .iter()
            .map(|&s| {
                let ids = tasks
                    .iter()
                    .filter(|m| m.view.task.as_ref().is_some_and(|t| t.state_now(self.now) == s))
                    .filter(|m| self.matches(&m.view.id, f))
                    .map(|m| m.view.id.clone())
                    .collect();
                (s, ids)
            })
            .collect()
    }

    pub fn row_key(&self, r: &Row) -> String {
        match r {
            Row::Thread(id) | Row::Mention(id) | Row::Task(id) => id.clone(),
            Row::Pending(id) => format!("pending:{id}"),
            Row::Event(i) => self.store.activity().get(*i).map_or_else(String::new, |a| format!("ev:{}", a.cursor)),
            Row::Group(s, _) => format!("group:{}", s.as_str()),
        }
    }

    pub fn selected_row(&self) -> Option<Row> {
        if self.on_board() {
            return self.board_card().map(Row::Thread);
        }
        self.rows().get(self.pos().sel).cloned()
    }

    /// The message a list row is about.
    pub fn row_message(&self, r: &Row) -> Option<String> {
        match r {
            Row::Thread(id) | Row::Mention(id) | Row::Task(id) => Some(id.clone()),
            Row::Event(i) => self.store.activity().get(*i).and_then(|a| a.message_id.clone()),
            Row::Pending(_) | Row::Group(..) => None,
        }
    }

    // ---- the open thread ----------------------------------------------------------------------

    pub fn detail_items(&self, root: &str) -> Vec<DItem> {
        let mut v = vec![DItem::Msg(root.to_string())];
        v.extend(self.store.replies(root).map(|m| DItem::Msg(m.view.id.clone())));
        v.extend(
            self.store
                .pending()
                .iter()
                .filter(|p| p.re.as_deref().is_some_and(|re| re == root || self.store.msg(re).is_some_and(|m| m.view.root_id() == root)))
                .map(|p| DItem::Pending(p.local_id.clone())),
        );
        v
    }

    /// The message an action is about: the one selected in the thread, or the list's row.
    pub fn target(&self) -> Option<String> {
        if self.pane == Pane::Detail {
            let d = self.detail.as_ref()?;
            return match self.detail_items(&d.root).get(d.sel)? {
                DItem::Msg(id) => Some(id.clone()),
                DItem::Pending(_) => None,
            };
        }
        self.selected_row().and_then(|r| self.row_message(&r))
    }

    /// The actor I post as now.
    pub fn my_actor(&self) -> String {
        self.store.me().map(|m| m.actor.clone()).unwrap_or_default()
    }

    pub fn my_handle(&self) -> String {
        self.store.me().map(|m| m.handle.clone()).unwrap_or_default()
    }

    pub fn handle_of(&self, id: &str) -> Option<String> {
        self.store.actor(id).map(|a| a.handle.clone()).filter(|h| !h.is_empty())
    }

    /// One line about a message: its first line of prose.
    pub fn preview(&self, id: &str) -> String {
        let Some(m) = self.store.msg(id) else { return String::new() };
        if m.view.deleted {
            return K::Deleted.get().to_string();
        }
        let h = |i: &str| self.handle_of(i);
        markdown::preview(&m.view.text, &h, self.store.me_terms())
    }

    /// The task state as of now, where the message is a task.
    pub fn task_state(&self, id: &str) -> Option<TaskState> {
        self.store.msg(id).and_then(|m| m.view.task.as_ref()).map(|t| t.state_now(self.now))
    }

    pub fn holds_claim(&self, root: &str) -> bool {
        self.claims.contains_key(root) && self.task_state(root) == Some(TaskState::Claimed)
    }

    pub fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        let ms = match kind {
            ToastKind::Error => 8_000,
            ToastKind::Mention => 6_000,
            _ => 3_500,
        };
        self.toasts.push(Toast { text: text.into(), kind, until: self.now + ms });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        self.dirty = true;
    }

    pub fn current_channel(&self) -> Option<String> {
        match &self.view {
            View::Channel(c) if !self.on_board() => Some(c.clone()),
            _ => self.target().and_then(|id| self.store.msg(&id).map(|m| m.view.channel.clone())),
        }
    }

    pub fn in_view(&self, channel: &str) -> bool {
        matches!(&self.view, View::Channel(c) if in_pattern(channel, c))
    }
}

pub const SIDEBAR_W: u16 = 24;
