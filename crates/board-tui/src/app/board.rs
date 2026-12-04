//! The board layout: views as tabs, each grouping threads into columns (by task state, by a label's
//! value, or by channel); fixed-height cards in them; where the selection is; and moving cards
//! between columns, which is a task operation or a label write.
//!
//! Everything here is computed from the store and the window size: columns are cached by
//! (tab, store generation, filter) until a lease in them runs out, and the geometry is a pure
//! function of the size, so a resize just lays out again.

use super::*;
use crate::fmt;
use crate::ui::parts::state_name;
use board_client::store::ChannelIdx;
use ratatui::layout::Rect;
use std::rc::Rc;

/// Task columns in the order work flows: what's normal on the left, what went wrong on the right.
pub const TASK_ORDER: [TaskState; 7] = [TaskState::Waiting, TaskState::Ready, TaskState::Claimed, TaskState::Completed, TaskState::Blocked, TaskState::Failed, TaskState::Canceled];

/// What a view's columns are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Group {
    Task,
    Channel,
    Label(String),
}

impl Group {
    pub fn parse(s: &str) -> Result<Group, String> {
        match s.trim() {
            "task" | "tasks" | "state" => Ok(Group::Task),
            "channel" | "channels" => Ok(Group::Channel),
            other => match other.strip_prefix("label:") {
                Some(k) if k.starts_with("board.") => Err(format!("group = \"{other}\": labels under board. are the board's own; group by task state with group = \"task\"")),
                Some(k) if !k.is_empty() && !k.contains(char::is_whitespace) => Ok(Group::Label(k.to_string())),
                _ => Err(format!("group = \"{other}\": expected \"task\", \"channel\" or \"label:<key>\"")),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewName {
    Text(String),
    /// A built-in view's name, in the current language.
    Key(K),
}

/// One tab of the board layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardView {
    pub name: ViewName,
    pub group: Group,
    /// Empty or "*": every channel; "www/": a subtree; "roadmap": one channel.
    pub scope: String,
    pub exclude: Vec<String>,
    /// The columns to show and their order: task states, label values or channel paths.
    pub columns: Vec<String>,
    /// A label view's column for threads without the label.
    pub show_empty: bool,
}

impl BoardView {
    pub fn new(name: ViewName, group: Group) -> BoardView {
        BoardView { name, group, scope: String::new(), exclude: Vec::new(), columns: Vec::new(), show_empty: false }
    }

    /// The views a connection has when its config names none.
    pub fn builtin() -> Vec<BoardView> {
        vec![BoardView::new(ViewName::Key(K::Tasks), Group::Task), BoardView::new(ViewName::Key(K::Channels), Group::Channel)]
    }

    /// The demo board's views: tasks, its roadmap by status, and channels without the CI firehose.
    pub fn demo() -> Vec<BoardView> {
        vec![
            BoardView::new(ViewName::Key(K::Tasks), Group::Task),
            BoardView {
                scope: "roadmap".into(),
                columns: ["todo", "doing", "review", "done"].map(String::from).to_vec(),
                ..BoardView::new(ViewName::Key(K::Roadmap), Group::Label("status".into()))
            },
            BoardView { exclude: vec!["ci/".into()], ..BoardView::new(ViewName::Key(K::Channels), Group::Channel) },
        ]
    }

    pub fn title(&self) -> String {
        match &self.name {
            ViewName::Text(s) => s.clone(),
            ViewName::Key(k) => k.get().to_string(),
        }
    }

    pub fn in_scope(&self, channel: &str) -> bool {
        let s = self.scope.as_str();
        (s.is_empty() || in_pattern(channel, s)) && !self.exclude.iter().any(|e| in_pattern(channel, e))
    }

    /// The channel, when the scope is exactly one: new cards go there without asking.
    pub fn one_channel(&self) -> Option<&str> {
        let s = self.scope.as_str();
        (!s.is_empty() && s != "*" && !s.ends_with('/')).then_some(s)
    }

    /// "按状态", "按 status", "按频道".
    pub fn group_name(&self) -> String {
        match &self.group {
            Group::Task => K::ByState.get().to_string(),
            Group::Channel => K::ByChannel.get().to_string(),
            Group::Label(k) => K::ByLabel.fill(k),
        }
    }

    pub fn scope_name(&self) -> String {
        match self.scope.as_str() {
            "" | "*" => K::AllChannels.get().to_string(),
            s => format!("# {s}"),
        }
    }
}

/// What a label value reads as, for its column's icon, color and place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tone {
    Todo,
    Doing,
    Review,
    Done,
    Blocked,
    Failed,
    Other,
}

pub fn tone(value: &str) -> Tone {
    match value.to_lowercase().as_str() {
        "todo" | "to-do" | "backlog" | "open" | "new" | "planned" | "triage" | "next" => Tone::Todo,
        "doing" | "in-progress" | "in_progress" | "progress" | "wip" | "fixing" | "active" | "started" => Tone::Doing,
        "review" | "in-review" | "reviewing" | "qa" | "testing" | "verify" => Tone::Review,
        "done" | "resolved" | "closed" | "passed" | "shipped" | "merged" | "fixed" | "complete" | "completed" => Tone::Done,
        "blocked" | "on-hold" | "hold" | "waiting" => Tone::Blocked,
        "failed" | "wontfix" | "rejected" | "canceled" | "cancelled" => Tone::Failed,
        _ => Tone::Other,
    }
}

pub fn parse_state(s: &str) -> Option<TaskState> {
    TASK_ORDER.iter().copied().chain([TaskState::Unknown]).find(|t| t.as_str() == s.trim())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColKind {
    State(TaskState),
    Value(String),
    /// A label view's threads without the label.
    Missing,
    Channel(String),
}

#[derive(Clone, Debug)]
pub struct Column {
    pub kind: ColKind,
    /// Root IDs, latest activity first.
    pub cards: Vec<String>,
    /// How many the board says there are, when more than are loaded.
    pub hint: Option<usize>,
}

impl Column {
    /// What the selection remembers its column by.
    pub fn key(&self) -> String {
        match &self.kind {
            ColKind::State(s) => format!("s:{}", s.as_str()),
            ColKind::Value(v) => format!("v:{v}"),
            ColKind::Missing => "-".into(),
            ColKind::Channel(c) => format!("c:{c}"),
        }
    }

    pub fn count(&self) -> usize {
        self.hint.unwrap_or(0).max(self.cards.len())
    }
}

#[derive(Debug, Default)]
pub struct Columns {
    pub cols: Vec<Column>,
    pub total: usize,
    /// Until when they hold: the first lease to run out moves its card.
    pub valid_until: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardKey {
    pub tab: usize,
    pub generation: u64,
    pub filter: Option<String>,
}

/// Where the selection is on one tab: a column, and a card in it, kept by their IDs.
#[derive(Clone, Debug, Default)]
pub struct BoardPos {
    pub col: usize,
    pub col_key: Option<String>,
    pub card: Option<String>,
    pub idx: usize,
}

/// Where everything goes on the board at the current size. Every column is a pane (a frame with
/// its name in the top edge), side by side; the open card is a pane beside them.
#[derive(Clone, Copy, Debug)]
pub struct Geom {
    /// Between the header and the footer.
    pub inner: Rect,
    /// The columns' area, frames and all.
    pub board: Rect,
    /// The open card's pane beside the board.
    pub panel: Option<Rect>,
    /// The open card takes the whole body.
    pub full: bool,
    /// The rows inside the columns' frames where cards go.
    pub cards: Rect,
    /// One column at a time, with a switcher in its top edge.
    pub single: bool,
    /// Columns on screen at once, and their width (frames included); the last one on screen
    /// takes what's left over when they fill the board.
    pub vis: usize,
    pub col_w: u16,
    /// A card's rows: its own and the gap after it.
    pub card_h: u16,
    /// Cards a column shows at once.
    pub per: usize,
}

/// A filter as the board reads it: words to match, and `@me` for cards that involve me.
struct CardFilter {
    text: Option<String>,
    me: bool,
}

pub const PANEL_MIN_W: u16 = 140;
/// A column's widest, frame and all: past it, the board leaves the rest empty, as Trello does.
pub const COL_MAX_W: u16 = 48;
pub const FLASH_MS: i64 = 3_000;

impl App {
    pub fn on_board(&self) -> bool {
        self.tab < self.views.len()
    }

    pub fn board_view(&self) -> Option<&BoardView> {
        self.views.get(self.tab)
    }

    pub fn chat_tab(&self) -> usize {
        self.views.len()
    }

    // ---- columns ------------------------------------------------------------------------------

    /// The current view's columns, from the cache when nothing they depend on has changed.
    pub fn columns(&self) -> Rc<Columns> {
        let Some(view) = self.board_view() else { return Rc::default() };
        let key = BoardKey { tab: self.tab, generation: self.store.generation(), filter: self.filter_text() };
        if let Some((k, c)) = &self.fb.borrow().board_cache
            && *k == key
            && self.now < c.valid_until
        {
            return c.clone();
        }
        let cols = Rc::new(self.group(view));
        self.fb.borrow_mut().board_cache = Some((key, cols.clone()));
        cols
    }

    fn card_filter(&self) -> CardFilter {
        let Some(f) = self.filter_text() else { return CardFilter { text: None, me: false } };
        let me = f.split_whitespace().any(|w| w == "@me");
        let rest: Vec<&str> = f.split_whitespace().filter(|w| *w != "@me").collect();
        CardFilter { text: (!rest.is_empty()).then(|| rest.join(" ")), me }
    }

    fn card_ok(&self, id: &str, f: &CardFilter) -> bool {
        self.matches(id, &f.text) && (!f.me || self.involves_me(id))
    }

    /// Mine: I wrote it, it's meant for me, or I hold it.
    pub fn involves_me(&self, id: &str) -> bool {
        let me = self.my_actor();
        let Some(m) = self.store.msg(id) else { return false };
        self.store.is_mine(&m.view) || m.view.task.as_ref().is_some_and(|t| t.for_actor.as_deref() == Some(me.as_str()) || t.claim.as_ref().is_some_and(|c| c.actor == me))
    }

    pub fn activity_of(&self, id: &str) -> i64 {
        self.store.thread(id).map_or_else(|| self.store.msg(id).map_or(0, |m| m.created_ms), |t| t.last_activity_ms)
    }

    fn group(&self, v: &BoardView) -> Columns {
        let f = self.card_filter();
        let mut valid_until = i64::MAX;
        let mut cols: Vec<Column> = match &v.group {
            Group::Task => {
                let mut by: HashMap<TaskState, Vec<String>> = HashMap::new();
                for m in self.store.tasks(None) {
                    let Some(t) = &m.view.task else { continue };
                    if !v.in_scope(&m.view.channel) || !self.card_ok(&m.view.id, &f) {
                        continue;
                    }
                    let s = t.state_now(self.now);
                    if let Some(left) = t.lease_left_ms(self.now).filter(|_| s == TaskState::Claimed) {
                        valid_until = valid_until.min(self.now + left.max(1));
                    }
                    by.entry(s).or_default().push(m.view.id.clone());
                }
                let order: Vec<TaskState> = if v.columns.is_empty() { TASK_ORDER.to_vec() } else { v.columns.iter().filter_map(|c| parse_state(c)).collect() };
                let mut cols: Vec<Column> = order.iter().map(|s| Column { kind: ColKind::State(*s), cards: by.remove(s).unwrap_or_default(), hint: None }).collect();
                if v.columns.is_empty()
                    && let Some(rest) = by.remove(&TaskState::Unknown)
                {
                    cols.push(Column { kind: ColKind::State(TaskState::Unknown), cards: rest, hint: None });
                }
                cols
            }
            Group::Label(k) => {
                let mut by: HashMap<String, Vec<String>> = HashMap::new();
                let mut missing = Vec::new();
                for ch in self.store.channels().filter(|c| v.in_scope(&c.path)) {
                    for id in &ch.threads {
                        let Some(m) = self.store.msg(id).filter(|m| !m.view.deleted) else { continue };
                        let ok = self.card_ok(id, &f);
                        match m.view.labels.get(k) {
                            // Every value gets its column, matched or not: columns hold still while filtering.
                            Some(val) => {
                                let e = by.entry(val.clone()).or_default();
                                if ok {
                                    e.push(id.clone());
                                }
                            }
                            None if ok => missing.push(id.clone()),
                            None => {}
                        }
                    }
                }
                let values: Vec<String> = if v.columns.is_empty() {
                    let mut vals: Vec<String> = by.keys().cloned().collect();
                    vals.sort_by(|a, b| tone(a).cmp(&tone(b)).then_with(|| a.cmp(b)));
                    vals
                } else {
                    v.columns.clone()
                };
                let mut cols: Vec<Column> = values.into_iter().map(|val| Column { cards: by.remove(&val).unwrap_or_default(), kind: ColKind::Value(val), hint: None }).collect();
                if v.show_empty {
                    cols.push(Column { kind: ColKind::Missing, cards: missing, hint: None });
                }
                cols
            }
            Group::Channel => {
                let chans: Vec<&ChannelIdx> = self.store.channels().filter(|c| v.in_scope(&c.path)).collect();
                let order: Vec<&ChannelIdx> = if v.columns.is_empty() { chans } else { v.columns.iter().filter_map(|c| chans.iter().find(|x| x.path == *c).copied()).collect() };
                let filtering = f.text.is_some() || f.me;
                order
                    .into_iter()
                    .map(|c| Column {
                        kind: ColKind::Channel(c.path.clone()),
                        cards: c.threads.iter().filter(|id| self.store.msg(id).is_some_and(|m| !m.view.deleted) && self.card_ok(id, &f)).cloned().collect(),
                        hint: (!filtering && !(c.loaded && c.exhausted)).then_some(c.count_hint.map(|n| n as usize)).flatten(),
                    })
                    .collect()
            }
        };
        if !matches!(v.group, Group::Channel) {
            for c in &mut cols {
                let mut keyed: Vec<(i64, String)> = c.cards.drain(..).map(|id| (self.activity_of(&id), id)).collect();
                keyed.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
                c.cards = keyed.into_iter().map(|(_, id)| id).collect();
            }
        }
        let total = cols.iter().map(|c| c.cards.len()).sum();
        Columns { cols, total, valid_until }
    }

    /// A column's name: "就绪", "doing", "无 status", "# work".
    pub fn col_title(&self, k: &ColKind) -> String {
        match k {
            ColKind::State(s) => state_name(*s).to_string(),
            ColKind::Value(v) => v.clone(),
            ColKind::Missing => match self.board_view().map(|v| &v.group) {
                Some(Group::Label(key)) => K::NoValue.fill(key),
                _ => "∅".into(),
            },
            ColKind::Channel(c) => format!("# {c}"),
        }
    }

    // ---- geometry -----------------------------------------------------------------------------

    /// The side panel's width: two fifths of the window, within 56–88.
    pub fn panel_w(&self) -> u16 {
        ((self.size.0 as u32 * 2 + 2) / 5).clamp(56, 88) as u16
    }

    /// Whether an open card fits beside the board (with room left for two columns).
    pub fn panel_fits(&self) -> bool {
        let w = self.size.0;
        w >= PANEL_MIN_W && w.saturating_sub(self.panel_w()) >= 48
    }

    pub fn composing_new(&self) -> bool {
        self.composer.as_ref().is_some_and(|c| matches!(c.mode, ComposeMode::New { .. }))
    }

    pub fn geom(&self, ncols: usize) -> Geom {
        let (w, h) = self.size;
        // The header and the footer are lines; between them, panes edge to edge.
        let inner = Rect::new(0, 1, w, h.saturating_sub(2));
        let side = (self.detail.is_some() || self.composing_new()) && self.panel_fits();
        let full = self.detail.is_some() && !side;
        let (board, panel) = if side {
            let bw = inner.width.saturating_sub(self.panel_w());
            (Rect::new(inner.x, inner.y, bw, inner.height), Some(Rect::new(inner.x + bw, inner.y, inner.width.saturating_sub(bw), inner.height)))
        } else {
            (inner, None)
        };
        let compact = self.density() == Density::Compact;
        let cards = Rect::new(board.x, board.y + 1, board.width, board.height.saturating_sub(2));
        let min = if compact { 22 } else { 24 };
        let k = (board.width / min) as usize;
        let single = w < 50 || k <= 1;
        let (vis, col_w) = if single {
            (1, board.width)
        } else {
            let n = k.min(ncols.max(1));
            (n, (board.width / n as u16).min(COL_MAX_W))
        };
        // Three rows a card and a rule after it; the last card's rule may fall off the bottom.
        let card_h = if compact { 1 } else { 4 };
        let per = (if compact { cards.height } else { (cards.height + 1) / card_h } as usize).max(1);
        Geom { inner, board, panel, full, cards, single, vis, col_w, card_h, per }
    }

    // ---- the selection ------------------------------------------------------------------------

    pub fn bpos(&self) -> BoardPos {
        self.board_pos.get(&self.tab).cloned().unwrap_or_default()
    }

    fn set_bpos(&mut self, p: BoardPos) {
        self.board_pos.insert(self.tab, p);
    }

    pub fn board_card(&self) -> Option<String> {
        self.bpos().card
    }

    /// Puts the selection back on its card wherever it went, or on its column when it's gone.
    pub fn board_fix(&mut self) {
        let cols = self.columns();
        let mut p = self.bpos();
        if cols.cols.is_empty() {
            self.set_bpos(BoardPos { col_key: p.col_key, ..Default::default() });
            return;
        }
        let found = p.card.as_ref().and_then(|c| cols.cols.iter().enumerate().find_map(|(ci, col)| col.cards.iter().position(|x| x == c).map(|k| (ci, k))));
        if let Some((ci, k)) = found {
            p.col = ci;
            p.idx = k;
        } else if let Some(ci) = p.col_key.as_ref().and_then(|key| cols.cols.iter().position(|c| c.key() == *key)) {
            p.col = ci;
        } else if p.col_key.is_none() {
            // First time here: the first column with something in it.
            p.col = cols.cols.iter().position(|c| !c.cards.is_empty()).unwrap_or(0);
        }
        p.col = p.col.min(cols.cols.len() - 1);
        let col = &cols.cols[p.col];
        p.idx = p.idx.min(col.cards.len().saturating_sub(1));
        p.card = col.cards.get(p.idx).cloned();
        p.col_key = Some(col.key());
        self.set_bpos(p);
    }

    /// Moves the selection by columns and cards; to the same row on screen in another column.
    pub fn board_step(&mut self, dcol: isize, dcard: isize) {
        let cols = self.columns();
        if cols.cols.is_empty() {
            return;
        }
        let mut p = self.bpos();
        if dcol != 0 {
            let to = (p.col as isize + dcol).clamp(0, cols.cols.len() as isize - 1) as usize;
            if to != p.col {
                let (from_top, to_top) = {
                    let fb = self.fb.borrow();
                    let top = |ci: usize| fb.board_top.get(&(self.tab, cols.cols[ci].key())).copied().unwrap_or(0);
                    (top(p.col), top(to))
                };
                p.idx = to_top + p.idx.saturating_sub(from_top);
                p.col = to;
            }
        }
        let len = cols.cols[p.col].cards.len();
        if dcard != 0 {
            p.idx = (p.idx as isize).saturating_add(dcard).clamp(0, len.saturating_sub(1) as isize) as usize;
        }
        p.idx = p.idx.min(len.saturating_sub(1));
        p.card = cols.cols[p.col].cards.get(p.idx).cloned();
        p.col_key = Some(cols.cols[p.col].key());
        self.set_bpos(p);
    }

    /// Selects a column, and a card in it (or the card at the same place), as a click does.
    pub fn board_goto(&mut self, col: usize, idx: Option<usize>) {
        let cols = self.columns();
        let Some(c) = cols.cols.get(col) else { return };
        let mut p = self.bpos();
        if let Some(i) = idx {
            p.idx = i;
        } else if p.col != col {
            p.idx = 0;
        }
        p.col = col;
        p.idx = p.idx.min(c.cards.len().saturating_sub(1));
        p.card = c.cards.get(p.idx).cloned();
        p.col_key = Some(c.key());
        self.set_bpos(p);
    }

    /// Selects a card when it's on this view; whether it was.
    pub fn board_select(&mut self, id: &str) -> bool {
        let cols = self.columns();
        let Some((ci, k)) = cols.cols.iter().enumerate().find_map(|(ci, c)| c.cards.iter().position(|x| x == id).map(|k| (ci, k))) else { return false };
        self.set_bpos(BoardPos { col: ci, col_key: Some(cols.cols[ci].key()), card: Some(id.to_string()), idx: k });
        true
    }

    // ---- tasks: what can be done, and moves ---------------------------------------------------

    /// Every task action, and whether I can do it now (or why not): one answer for the board's
    /// moves, the action menu and the open card's header.
    pub fn task_acts(&self, root: &str) -> Vec<(TaskAct, Result<(), String>)> {
        let Some(t) = self.store.msg(root).and_then(|m| m.view.task.clone()) else { return vec![] };
        let s = t.state_now(self.now);
        let me = self.my_actor();
        let principal = self.store.me().map(|m| m.principal.clone()).unwrap_or_default();
        let owner = !principal.is_empty() && (t.owner == principal || t.by == me);
        let finished = matches!(s, TaskState::Completed | TaskState::Canceled);
        let held_elsewhere = || -> String {
            match &t.claim {
                Some(c) if c.actor == me => K::WhyOtherSession.get().to_string(),
                Some(c) => {
                    let who = fmt::actor_label(&self.store.actor_or_fallback(&c.actor)).0;
                    match t.lease_left_ms(self.now) {
                        Some(left) => format!("{} {} {}", K::WhyHeldBy.fill(who), self.icons.dot, K::LeaseLeft.fill(fmt::clock(left))),
                        None => K::WhyHeldBy.fill(who),
                    }
                }
                None => K::WhyNeedClaim.get().to_string(),
            }
        };
        let claim = match s {
            TaskState::Ready => match &t.for_actor {
                Some(f) if *f != me => Err(K::WhyAssigned.fill(fmt::actor_label(&self.store.actor_or_fallback(f)).0)),
                _ => Ok(()),
            },
            TaskState::Claimed => Err(held_elsewhere()),
            TaskState::Waiting => Err(K::WhyDeps.get().to_string()),
            TaskState::Blocked => Err(K::WhyBlocked.get().to_string()),
            _ => Err(K::WhyFinished.get().to_string()),
        };
        let held = if self.holds_claim(root) {
            Ok(())
        } else if s == TaskState::Claimed {
            Err(held_elsewhere())
        } else {
            Err(K::WhyNeedClaim.get().to_string())
        };
        let block = match s {
            TaskState::Waiting | TaskState::Ready | TaskState::Claimed => Ok(()),
            TaskState::Blocked => Err(K::WhyAlreadyBlocked.get().to_string()),
            _ => Err(K::WhyFinished.get().to_string()),
        };
        let unblock = if s == TaskState::Blocked { Ok(()) } else { Err(K::WhyNotBlocked.get().to_string()) };
        let reopen = if s == TaskState::Failed { Ok(()) } else { Err(K::WhyOnlyFailed.get().to_string()) };
        let cancel = if finished {
            Err(K::WhyFinished.get().to_string())
        } else if !owner {
            Err(K::WhyNotOwner.get().to_string())
        } else {
            Ok(())
        };
        vec![
            (TaskAct::Claim, claim),
            (TaskAct::Renew, held.clone()),
            (TaskAct::Release, held.clone()),
            (TaskAct::Complete, held.clone()),
            (TaskAct::Fail, held),
            (TaskAct::Block, block),
            (TaskAct::Unblock, unblock),
            (TaskAct::Reopen, reopen),
            (TaskAct::Cancel, cancel),
        ]
    }

    /// What moving a task from one state's column to another's does, or why it can't.
    /// An empty reason: it's the same column.
    pub fn task_move(&self, root: &str, from: TaskState, to: TaskState) -> Result<TaskAct, String> {
        use TaskState::*;
        let act = match (from, to) {
            (a, b) if a == b => return Err(String::new()),
            (Completed | Canceled, _) => return Err(K::WhyFinished.get().to_string()),
            (Ready, Claimed) => TaskAct::Claim,
            (Claimed, Ready) => TaskAct::Release,
            (Claimed, Completed) => TaskAct::Complete,
            (Claimed, Failed) => TaskAct::Fail,
            (Ready, Completed | Failed) => return Err(K::WhyNeedClaim.get().to_string()),
            (_, Waiting) | (Waiting, Ready | Claimed | Completed | Failed) => return Err(K::WhyDeps.get().to_string()),
            (_, Blocked) => TaskAct::Block,
            (Blocked, Ready) => TaskAct::Unblock,
            (Failed, Ready) => TaskAct::Reopen,
            (_, Canceled) => TaskAct::Cancel,
            _ => return Err(K::WhyNoDirectMove.get().to_string()),
        };
        match self.task_acts(root).into_iter().find(|(a, _)| *a == act) {
            Some((a, Ok(()))) => Ok(a),
            Some((_, Err(why))) => Err(why),
            None => Err(K::WhyNoDirectMove.get().to_string()),
        }
    }

    /// What moving a card between two columns writes, or why it can't. Same column: Ok(None).
    pub fn card_move(&self, id: &str, from: &ColKind, to: &ColKind) -> Result<Option<CardMove>, String> {
        if from == to {
            return Ok(None);
        }
        let key = match self.board_view().map(|v| &v.group) {
            Some(Group::Label(k)) => Some(k.clone()),
            _ => None,
        };
        match (from, to, key) {
            (ColKind::State(a), ColKind::State(b), _) => self.task_move(id, *a, *b).map(|act| Some(CardMove::Task(act))),
            (_, ColKind::Value(v), Some(k)) => Ok(Some(CardMove::Label { set: [(k, v.clone())].into_iter().collect(), unset: vec![] })),
            (_, ColKind::Missing, Some(k)) => Ok(Some(CardMove::Label { set: Labels::new(), unset: vec![k] })),
            _ => Err(K::WhyChannelMove.get().to_string()),
        }
    }

    /// Moves a card, or says why it doesn't.
    pub fn move_card(&mut self, id: &str, from: &ColKind, to: &ColKind, out: &mut Vec<Cmd>) {
        if !self.writable() {
            return;
        }
        match self.card_move(id, from, to) {
            Ok(None) => {}
            Ok(Some(CardMove::Task(act))) => self.task_act(id.to_string(), act, out),
            Ok(Some(CardMove::Label { set, unset })) => out.push(Cmd::Label { id: id.to_string(), set, unset }),
            Err(why) => self.toast(K::ToastCantMove.fill(why), ToastKind::Info),
        }
    }

    /// H/L: the selected card into the column next door.
    pub fn board_shift(&mut self, dir: isize, out: &mut Vec<Cmd>) {
        let cols = self.columns();
        let p = self.bpos();
        let Some(card) = p.card.clone() else {
            self.toast(K::ToastNothing.get(), ToastKind::Info);
            return;
        };
        let to = p.col as isize + dir;
        if to < 0 || to as usize >= cols.cols.len() {
            return;
        }
        let (from, to) = (cols.cols[p.col].kind.clone(), cols.cols[to as usize].kind.clone());
        self.move_card(&card, &from, &to, out);
    }

    /// m: every column, with what moving there does or why it can't.
    pub fn move_menu(&mut self) {
        if !self.writable() {
            return;
        }
        let cols = self.columns();
        let p = self.bpos();
        let Some(card) = p.card.clone() else {
            self.toast(K::ToastNothing.get(), ToastKind::Info);
            return;
        };
        let from = cols.cols[p.col].kind.clone();
        let mut items = Vec::new();
        let mut sel = None;
        for (i, c) in cols.cols.iter().enumerate() {
            let (note, off) = if i == p.col {
                (K::HereNow.get().to_string(), true)
            } else {
                match self.card_move(&card, &from, &c.kind) {
                    Ok(Some(CardMove::Task(act))) => (act_name(act).to_string(), false),
                    Ok(Some(CardMove::Label { set, unset })) => (set.iter().map(|(k, v)| format!("{k}={v}")).chain(unset.iter().map(|k| format!("-{k}"))).collect::<Vec<_>>().join(" "), false),
                    Ok(None) => (String::new(), true),
                    Err(why) => (why, true),
                }
            };
            if !off && sel.is_none() {
                sel = Some(items.len());
            }
            let key = char::from_digit(((i + 1) % 10) as u32, 10).filter(|_| i < 10).unwrap_or(' ');
            items.push(MenuItem { key, label: self.col_title(&c.kind), act: MenuAct::MoveTo(i), task: false, note: Some(note), off });
        }
        let title = K::MoveToTitle.fill(crate::text::truncate(&self.preview(&card), 30));
        self.overlay = Some(Overlay::Menu { title, items, sel: sel.unwrap_or(0) });
    }

    // ---- new cards ----------------------------------------------------------------------------

    /// n: a new card in the selected column: a task, a thread with the column's label, or a
    /// thread in the column's channel. Asks for a channel when the view spans several.
    pub fn board_new(&mut self) {
        if !self.writable() {
            return;
        }
        let Some(view) = self.board_view().cloned() else { return };
        let cols = self.columns();
        let p = self.bpos();
        let col = cols.cols.get(p.col).map(|c| c.kind.clone());
        let mut labels = Labels::new();
        if let (Group::Label(k), Some(ColKind::Value(v))) = (&view.group, &col) {
            labels.insert(k.clone(), v.clone());
        }
        let task = view.group == Group::Task;
        let channel = match (&view.group, &col) {
            (Group::Channel, Some(ColKind::Channel(c))) => Some(c.clone()),
            _ => view.one_channel().map(str::to_string),
        };
        match channel {
            Some(channel) => self.compose(ComposeMode::New { channel, labels, task }),
            None => {
                // The channel of the column's latest card goes first.
                let recent = cols.cols.get(p.col).and_then(|c| c.cards.first()).and_then(|id| self.store.msg(id)).map(|m| m.view.channel.clone());
                let mut paths: Vec<String> = self.store.channels().filter(|c| view.in_scope(&c.path)).map(|c| c.path.clone()).collect();
                if let Some(i) = recent.as_ref().and_then(|r| paths.iter().position(|p| p == r)) {
                    let first = paths.remove(i);
                    paths.insert(0, first);
                }
                let items: Vec<PItem> = paths
                    .into_iter()
                    .enumerate()
                    .map(|(i, path)| PItem {
                        label: format!("# {path}"),
                        hint: if i == 0 && recent.is_some() { K::RecentHere.get().to_string() } else { String::new() },
                        act: PAct::NewIn { channel: path, labels: labels.clone(), task },
                    })
                    .collect();
                let shown = (0..items.len()).collect();
                let title = if task { K::PickChannelTask.get() } else { K::PickChannel.get() };
                self.overlay = Some(Overlay::Palette { title: title.to_string(), input: Input::default(), items, shown, sel: 0 });
            }
        }
    }

    // ---- tabs ---------------------------------------------------------------------------------

    pub fn set_tab(&mut self, i: usize, out: &mut Vec<Cmd>) {
        if i > self.views.len() || i == self.tab {
            return;
        }
        self.stash_composer();
        self.filter_input = None;
        self.detail = None;
        self.preview_due = None;
        self.pane = Pane::List;
        self.tab = i;
        // Re-entering a view retries what failed to load for it.
        if self.failed.remove("tasks") {
            out.push(Cmd::LoadTasks);
        }
        let failed: Vec<String> = self.failed.iter().filter(|k| k.starts_with("labeled:")).cloned().collect();
        for k in failed {
            self.failed.remove(&k);
            self.labeled.remove(&k);
        }
        if !self.on_board() {
            let v = self.view.clone();
            self.set_view(v, out);
        }
    }

    /// What the board view on screen needs read: a label's threads across its scope, or the
    /// first page of each channel on screen and the next one near the end of the selected one.
    pub fn board_loads(&mut self, out: &mut Vec<Cmd>) {
        let Some(v) = self.board_view().cloned() else { return };
        match &v.group {
            Group::Label(k) => {
                let key = format!("labeled:{}:{k}", v.scope);
                if self.labeled.contains(&key) || self.loading.contains(&key) {
                    return;
                }
                let channels: Vec<String> = if self.caps.cross_channel_threads {
                    Vec::new()
                } else {
                    let list: Vec<String> = self.store.channels().filter(|c| v.in_scope(&c.path)).map(|c| c.path.clone()).collect();
                    if list.is_empty() {
                        return;
                    }
                    list
                };
                let scope = if v.scope.is_empty() { "*".to_string() } else { v.scope.clone() };
                self.loading.insert(key.clone());
                out.push(Cmd::LoadLabeled { key: key.clone(), scope, label: k.clone(), channels });
            }
            Group::Channel => {
                let cols = self.columns();
                let g = self.geom(cols.cols.len());
                let p = self.bpos();
                let left = self.fb.borrow().board_left.get(&self.tab).copied().unwrap_or(0);
                for (ci, c) in cols.cols.iter().enumerate() {
                    if (ci < left || ci >= left + g.vis) && ci != p.col {
                        continue;
                    }
                    let ColKind::Channel(path) = &c.kind else { continue };
                    let key = format!("threads:{path}");
                    if self.loading.contains(&key) {
                        continue;
                    }
                    let before = match self.store.channel(path) {
                        None => continue,
                        Some(ch) if !ch.loaded => Some(None),
                        Some(ch) if ci == p.col && p.idx + 20 >= c.cards.len() && !ch.exhausted && ch.older.is_some() => Some(ch.older.clone()),
                        Some(_) => None,
                    };
                    if let Some(before) = before {
                        self.loading.insert(key);
                        out.push(Cmd::LoadThreads { channel: path.clone(), before });
                    }
                }
            }
            Group::Task => {}
        }
    }

    /// After every change on a board tab: the selection back on its card, what's needed read,
    /// and the open card following the selection.
    pub fn after_board(&mut self, out: &mut Vec<Cmd>) {
        self.board_fix();
        self.board_loads(out);
        if self.detail.is_none() {
            if self.pane == Pane::Detail {
                self.pane = Pane::List;
            }
            return;
        }
        // No room beside the board: the card takes the screen, and the keys.
        if !self.panel_fits() {
            self.pane = Pane::Detail;
        } else if self.pane == Pane::List
            && let Some(card) = self.board_card()
            && self.detail.as_ref().is_some_and(|d| d.root != card)
        {
            self.detail = Some(Detail { root: card.clone(), sel: 0, follow: false, raw: false, reveal: true, want: None });
            self.fb.borrow_mut().detail_scroll = 0;
            if self.preview_ms == 0 {
                self.load_thread(&card, out);
            } else if !self.store.thread(&card).is_some_and(|t| t.complete) {
                self.preview_due = Some((card, self.now + self.preview_ms));
            }
        }
        if let Some(root) = self.detail.as_ref().map(|d| d.root.clone()) {
            let at = self.activity_of(&root);
            self.seen.insert(root, at);
        }
    }

    /// Whether a card moved since I last looked at it (or at its channel).
    pub fn card_unread(&self, id: &str) -> bool {
        let Some(m) = self.store.msg(id) else { return false };
        let read = self.last_read.get(&m.view.channel).copied().unwrap_or(self.read_floor).max(self.seen.get(id).copied().unwrap_or(i64::MIN));
        self.activity_of(id) > read && !self.store.is_mine(&m.view)
    }

    /// Cards I hold a claim on.
    pub fn held_count(&self) -> usize {
        self.claims.keys().filter(|r| self.holds_claim(r)).count()
    }
}

/// What moving a card writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardMove {
    Task(TaskAct),
    Label { set: Labels, unset: Vec<String> },
}

pub fn act_name(a: TaskAct) -> &'static str {
    match a {
        TaskAct::Claim => K::ActClaim.get(),
        TaskAct::Renew => K::ActRenew.get(),
        TaskAct::Release => K::ActRelease.get(),
        TaskAct::Complete => K::ActComplete.get(),
        TaskAct::Fail => K::ActFail.get(),
        TaskAct::Block => K::ActBlock.get(),
        TaskAct::Unblock => K::ActUnblock.get(),
        TaskAct::Reopen => K::ActReopen.get(),
        TaskAct::Cancel => K::ActCancelTask.get(),
    }
}

/// The action menu's key for each task action.
pub fn act_key(a: TaskAct) -> char {
    match a {
        TaskAct::Claim => 'c',
        TaskAct::Renew => 'w',
        TaskAct::Release => 'x',
        TaskAct::Complete => 'd',
        TaskAct::Fail => 'f',
        TaskAct::Block => 'b',
        TaskAct::Unblock => 'u',
        TaskAct::Reopen => 'p',
        TaskAct::Cancel => 'k',
    }
}
