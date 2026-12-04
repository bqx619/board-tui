//! How the app changes: terminal input, backend results and the live feed come in as `Msg`;
//! state changes, and `Cmd`s go out.

mod mouse;

use super::*;
use crate::fmt;
use crate::i18n::{self, Lang};
use crate::icons::EMOJI;
use crate::keymap::{self, Action};
use super::board::{act_key, act_name, FLASH_MS};
use board_client::backend::{CreateTaskReq, PostReq, PostTo, Profile, TaskOp};
use board_client::ids;
use board_client::live::LiveItem;
use board_client::store::Pending;
use board_client::{time_ms, BoardError};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    /// The emoji picker's columns: eight, or fewer on a narrow screen.
    pub fn emoji_cols(&self) -> usize {
        (self.size.0.saturating_sub(8) / 5).clamp(1, 8) as usize
    }

    /// What to ask for first.
    /// Who I am comes first, so every message read after it knows whether it mentions me.
    pub fn start(&mut self) -> Vec<Cmd> {
        vec![Cmd::LoadMe]
    }

    fn first_reads(&mut self, out: &mut Vec<Cmd>) {
        out.extend([Cmd::LoadChannels, Cmd::LoadTasks, Cmd::LoadRecent]);
        if let View::Channel(c) = &self.view {
            self.loading.insert(format!("threads:{c}"));
            out.push(Cmd::LoadThreads { channel: c.clone(), before: None });
        }
    }

    pub fn on_msg(&mut self, msg: Msg) -> Vec<Cmd> {
        let mut out = Vec::new();
        match msg {
            Msg::Term(ev) => self.on_term(ev, &mut out),
            Msg::TermBg(c) => {
                // The terminal's background changed (or answered again): the theme follows it.
                let changed = self.term_bg != Some(c);
                self.term_bg = Some(c);
                self.term_light = crate::theme::is_light(c);
                if changed && self.theme_pref.follows() {
                    self.apply_theme();
                }
            }
            Msg::Live(item) => self.on_live(item, &mut out),
            Msg::Me(r) => {
                match r {
                    Ok(me) => self.store.set_me(me),
                    Err(e) => self.error(&e),
                }
                if !self.me_loaded {
                    self.me_loaded = true;
                    self.first_reads(&mut out);
                }
            }
            Msg::Channels(r) => match r {
                Ok(list) => self.store.set_channels(list),
                Err(e) => self.error(&e),
            },
            Msg::Threads { channel, r, .. } => {
                self.loading.remove(&format!("threads:{channel}"));
                match r {
                    Ok(page) => self.store.ingest_threads_page(&channel, page),
                    Err(e) => self.error(&e),
                }
            }
            Msg::Thread { id, r } => {
                self.loading.remove(&format!("thread:{id}"));
                match r {
                    Ok(t) => self.store.ingest_thread(t),
                    Err(e) => self.error(&e),
                }
            }
            Msg::Tasks(r) => match r {
                Ok(p) => {
                    self.failed.remove("tasks");
                    self.store.ingest_tasks(p);
                }
                Err(e) => {
                    self.failed.insert("tasks".into());
                    self.error(&e);
                }
            },
            Msg::Labeled { key, r } => {
                self.loading.remove(&key);
                self.labeled.insert(key.clone());
                match r {
                    Ok(list) => self.store.ingest_summaries(list),
                    Err(e) => {
                        self.failed.insert(key);
                        self.error(&e);
                    }
                }
            }
            Msg::Recent(r) => match r {
                Ok(page) => {
                    for e in &page.events {
                        self.store.apply_event(e);
                    }
                    out.push(Cmd::StartLive(Some(page.cursor)));
                }
                Err(e) => {
                    self.error(&e);
                    out.push(Cmd::StartLive(None));
                }
            },
            Msg::Actors(r) => {
                if let Ok(list) = r {
                    for a in list {
                        self.store.add_actor(a);
                    }
                }
            }
            Msg::Posted { local_id, r } => self.on_posted(local_id, r),
            Msg::Done { what, id, r } => {
                self.working.remove(&id);
                // A moved card changes column when the message comes back changed: read it now,
                // not only when the live feed says so (it may be down, or behind).
                if r.is_ok() && what == "label" {
                    let root = self.store.msg(&id).and_then(|m| m.view.thread.clone()).unwrap_or_else(|| id.clone());
                    out.push(Cmd::LoadThread(root));
                }
                if let Err(e) = r {
                    // Which card it was about: the write may have been for one off screen by now.
                    let about = crate::text::truncate(&self.preview(&id), 24);
                    let mut s = format!("{about} {} {}: {}", self.icons.dot, e.code, e.message);
                    if let Some(h) = &e.hint {
                        s.push_str(" — ");
                        s.push_str(h);
                    }
                    self.toast(s, ToastKind::Error);
                }
            }
            Msg::Task { root, op, r } => self.on_task(root, op, r),
            Msg::ProfileSet => out.push(Cmd::LoadMe),
            Msg::SaveFailed(e) => self.toast(K::ToastSaveFailed.fill(e), ToastKind::Error),
        }
        self.after(&mut out);
        self.dirty = true;
        out
    }

    fn error(&mut self, e: &BoardError) {
        let mut s = format!("{}: {}", e.code, e.message);
        if let Some(h) = &e.hint {
            s.push_str(" — ");
            s.push_str(h);
        }
        self.toast(s, ToastKind::Error);
    }

    fn on_posted(&mut self, local_id: String, r: board_client::Result<Posted>) {
        let pending = self.store.pending().iter().find(|p| p.local_id == local_id).cloned();
        self.store.remove_pending(&local_id);
        match r {
            Ok(p) => {
                let id = p.message.id.clone();
                let root = p.message.re.is_none();
                self.store.upsert(p.message);
                for m in &p.mentions {
                    if m.actor.is_none() {
                        self.toast(K::ToastUnresolved.fill(&m.written), ToastKind::Info);
                    }
                }
                if root && self.on_board() {
                    // The new card gets the selection, wherever its column is.
                    let mut p = self.bpos();
                    p.card = Some(id.clone());
                    self.board_pos.insert(self.tab, p);
                } else if root && self.view == View::Channel(pending.as_ref().map(|p| p.channel.clone()).unwrap_or_default()) {
                    let mut pos = self.pos();
                    pos.anchor = Some(id.clone());
                    self.positions.insert(self.view.clone(), pos);
                    self.open_thread(&id, false, None, &mut Vec::new());
                }
            }
            Err(e) => {
                // Keep what was written: the composer's draft for that place, for another try.
                if let Some(p) = pending {
                    let key = match &p.re {
                        Some(root) => format!("re:{root}"),
                        None => format!("new:{}", p.channel),
                    };
                    let open = self.composer.as_mut().filter(|c| c.mode.draft_key() == key && c.input.text.is_empty());
                    match open {
                        Some(c) => c.input = Input::new(&p.text),
                        None => {
                            self.drafts.insert(key, p.text.clone());
                        }
                    }
                }
                self.toast(K::ToastDraftKept.fill(format!("{}: {}", e.code, e.message)), ToastKind::Error);
            }
        }
    }

    fn on_task(&mut self, root: String, op: &'static str, r: board_client::Result<board_client::backend::TaskOutcome>) {
        self.renewing.remove(&root);
        self.working.remove(&root);
        match r {
            Ok(o) => {
                if let Some(t) = o.task {
                    self.store.upsert(t);
                }
                match op {
                    "claim" => {
                        if let Some(c) = o.claim {
                            let left = time_ms(&c.until).map_or(0, |u| u - self.now);
                            self.claims.insert(root, c);
                            self.toast(K::ToastClaimed.fill(fmt::clock(left)), ToastKind::Ok);
                        }
                    }
                    "renew" => {
                        if let Some(c) = o.claim {
                            self.claims.insert(root, c);
                        }
                    }
                    "release" | "complete" | "fail" | "block" | "cancel" => {
                        self.claims.remove(&root);
                        if self.quit_at.is_none() {
                            self.toast(K::ToastDone.get(), ToastKind::Ok);
                        }
                    }
                    _ => self.toast(K::ToastDone.get(), ToastKind::Ok),
                }
            }
            Err(e) => {
                if op != "claim" && e.status == 409 {
                    self.claims.remove(&root);
                }
                self.error(&e);
            }
        }
        if self.quit_at.is_some() && self.claims.is_empty() {
            self.quit = true;
        }
    }

    fn on_live(&mut self, item: LiveItem, out: &mut Vec<Cmd>) {
        match item {
            LiveItem::Event(ev) => {
                let up = self.store.apply_event(&ev);
                if let Some(m) = &ev.message {
                    self.flash.insert(m.root_id().to_string(), self.now + FLASH_MS);
                }
                if up.mentions_me
                    && let Some(m) = &ev.message {
                        let (name, _) = fmt::actor_label(&self.store.author_of(m));
                        let text = K::ToastMentioned.fill(&name);
                        self.toast(text.clone(), ToastKind::Mention);
                        if !self.focused {
                            out.push(Cmd::Notify { title: text, body: self.preview(&m.id) });
                        }
                    }
            }
            LiveItem::Cursor(c) => self.store.cursor = Some(c),
            LiveItem::State(s) => self.live = s,
        }
    }

    /// Timers: toasts going, the preview's read, claims to renew, relative times to redraw.
    pub fn tick(&mut self) -> Vec<Cmd> {
        let mut out = Vec::new();
        let now = self.now;
        self.toasts.retain(|t| t.until > now);
        self.flash.retain(|_, until| *until > now);
        if let Some((root, at)) = self.preview_due.clone()
            && self.now >= at {
                self.preview_due = None;
                if self.detail.as_ref().is_some_and(|d| d.root == root) {
                    self.load_thread(&root, &mut out);
                }
            }
        let due: Vec<(String, TaskClaim)> = self
            .claims
            .iter()
            .filter(|(root, c)| !self.renewing.contains(*root) && time_ms(&c.until).is_some_and(|u| u - self.now < RENEW_BEFORE_MS))
            .map(|(r, c)| (r.clone(), c.clone()))
            .collect();
        for (root, claim) in due {
            self.renewing.insert(root.clone());
            out.push(Cmd::Task { root, op: TaskOp::Renew { claim } });
        }
        if self.quit_at.is_some_and(|q| self.now >= q) {
            self.quit = true;
        }
        self.dirty = true;
        out
    }

    /// When `tick` next has something to do.
    pub fn next_deadline(&self) -> i64 {
        let mut d = self.now + 30_000;
        if self.fb.borrow().second_tick {
            d = d.min(self.now + 1000 - self.now.rem_euclid(1000));
        }
        for t in &self.toasts {
            d = d.min(t.until);
        }
        for u in self.flash.values() {
            d = d.min(*u);
        }
        // A lease running out moves its card, on screen or not.
        if let Some((_, c)) = &self.fb.borrow().board_cache
            && c.valid_until < i64::MAX
        {
            d = d.min(c.valid_until);
        }
        if let Some((_, at)) = &self.preview_due {
            d = d.min(*at);
        }
        for c in self.claims.values() {
            if let Some(u) = time_ms(&c.until) {
                d = d.min(u - RENEW_BEFORE_MS);
            }
        }
        if let Some(q) = self.quit_at {
            d = d.min(q);
        }
        d.max(self.now + 1)
    }

    // ---- input --------------------------------------------------------------------------------

    fn on_term(&mut self, ev: Event, out: &mut Vec<Cmd>) {
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.on_key(k, out),
            Event::Paste(s) => self.on_paste(&s),
            Event::Resize(w, h) => {
                // The layout follows the size: the open card goes full screen (focused) or back
                // beside the board, newly visible columns load.
                self.size = (w, h);
                self.after(out);
            }
            Event::FocusGained => {
                self.focused = true;
                // Back from elsewhere: the terminal may have switched light and dark meanwhile.
                if self.theme_pref.follows() && self.term_bg.is_some() {
                    out.push(Cmd::AskBg);
                }
            }
            Event::Mouse(m) => self.on_mouse(m, out),
            Event::FocusLost => self.focused = false,
            _ => {}
        }
    }

    fn on_paste(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        if let Some(c) = &mut self.composer {
            c.input.insert(&s);
            return;
        }
        let line = s.lines().next().unwrap_or_default();
        if let Some(i) = &mut self.filter_input {
            i.insert(line);
        }
        match &mut self.overlay {
            Some(Overlay::Palette { input, .. }) | Some(Overlay::Labels { input, .. }) | Some(Overlay::Prompt { input, .. }) => input.insert(line),
            _ => {}
        }
        if matches!(self.overlay, Some(Overlay::Palette { .. })) {
            self.filter_palette();
        }
    }

    pub fn on_key(&mut self, key: KeyEvent, out: &mut Vec<Cmd>) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.request_quit();
            return;
        }
        if self.overlay.is_some() {
            self.overlay_key(key, out);
            return;
        }
        if self.filter_input.is_some() {
            self.filter_key(key);
            return;
        }
        if self.composer.is_some() {
            self.composer_key(key, out);
            return;
        }
        if let Some(a) = keymap::action(&key) {
            self.act(a, out);
        }
    }

    pub fn act(&mut self, a: Action, out: &mut Vec<Cmd>) {
        if !(self.on_board() && self.board_act(a, out)) {
            self.common_act(a, out);
        }
        self.after(out);
        self.dirty = true;
    }

    /// Keys that mean something else on the board; false: they do what they do everywhere.
    fn board_act(&mut self, a: Action, out: &mut Vec<Cmd>) -> bool {
        let list = self.pane == Pane::List;
        match a {
            Action::Up if list => self.board_step(0, -1),
            Action::Down if list => self.board_step(0, 1),
            Action::Top if list => self.board_step(0, isize::MIN / 2),
            Action::Bottom if list => self.board_step(0, isize::MAX / 2),
            Action::PageUp | Action::PageDown if list => {
                let n = self.geom(self.columns().cols.len()).per as isize;
                self.board_step(0, if a == Action::PageUp { -n } else { n });
            }
            Action::Left if list => self.board_step(-1, 0),
            Action::Right if list => self.board_step(1, 0),
            Action::Left => self.board_back(),
            Action::Right => {}
            Action::FocusNext | Action::FocusPrev => {
                if self.detail.is_some() && self.panel_fits() {
                    self.pane = if list { Pane::Detail } else { Pane::List };
                }
            }
            Action::Open if list => match self.board_card() {
                Some(card) if self.detail.as_ref().is_some_and(|d| d.root == card) => self.detail = None,
                Some(card) => {
                    let focus = !self.panel_fits();
                    self.open_thread(&card, focus, None, out);
                }
                None => self.toast(K::ToastNothing.get(), ToastKind::Info),
            },
            Action::Back => self.board_back(),
            Action::NewThread => self.board_new(),
            Action::ToggleSidebar => {}
            _ => return false,
        }
        true
    }

    /// Esc on the board: out of the open card, then closing it, then the filter.
    fn board_back(&mut self) {
        if self.pane == Pane::Detail {
            self.pane = Pane::List;
            if !self.panel_fits() {
                self.detail = None;
            }
        } else if self.detail.is_some() {
            self.detail = None;
        } else {
            self.filter.remove(&self.filter_slot());
        }
    }

    fn common_act(&mut self, a: Action, out: &mut Vec<Cmd>) {
        match a {
            Action::Up => self.move_by(-1),
            Action::Down => self.move_by(1),
            Action::Top => self.move_by(isize::MIN / 2),
            Action::Bottom => self.move_by(isize::MAX / 2),
            Action::PageUp => self.page(-1),
            Action::PageDown => self.page(1),
            Action::FocusNext => self.cycle(1),
            Action::FocusPrev => self.cycle(-1),
            Action::Left => self.left(out),
            Action::Right => self.right(out),
            Action::Open => self.open(out),
            Action::Back => self.back(),
            Action::Tab(n) => self.set_tab(n as usize - 1, out),
            Action::ViewNext | Action::ViewPrev => {
                let n = self.views.len() + 1;
                let to = if a == Action::ViewNext { (self.tab + 1) % n } else { (self.tab + n - 1) % n };
                self.set_tab(to, out);
            }
            Action::MoveLeft | Action::MoveRight | Action::MoveTo if !self.on_board() => self.toast(K::ToastBoardOnly.get(), ToastKind::Info),
            Action::MoveLeft => self.board_shift(-1, out),
            Action::MoveRight => self.board_shift(1, out),
            Action::MoveTo => self.move_menu(),
            Action::ToggleSidebar => self.toggle_sidebar(),
            Action::NewThread => self.new_thread(),
            Action::Reply => self.reply(out),
            Action::Edit => self.edit_target(),
            Action::Delete => self.delete_target(),
            Action::React => {
                if let Some(id) = self.writable_target() {
                    self.overlay = Some(Overlay::Emoji { target: id, sel: 0 });
                }
            }
            Action::Labels => {
                if let Some(id) = self.writable_target() {
                    self.overlay = Some(Overlay::Labels { target: id, input: Input::default() });
                }
            }
            Action::Filter => {
                let cur = self.filter.get(&self.filter_slot()).cloned().unwrap_or_default();
                self.filter_input = Some(Input::new(&cur));
            }
            Action::Menu => self.open_menu(),
            Action::Copy => match self.target() {
                Some(id) => {
                    out.push(Cmd::Copy(id));
                    self.toast(K::ToastCopied.get(), ToastKind::Ok);
                }
                None => self.toast(K::ToastNothing.get(), ToastKind::Info),
            },
            Action::OpenLink => match self.target().and_then(|id| self.link_of(&id)) {
                Some(url) => out.push(Cmd::OpenUrl(url)),
                None => self.toast(K::ToastNoLink.get(), ToastKind::Info),
            },
            Action::Raw => self.show_raw(),
            Action::Palette => self.open_palette(),
            Action::Help => self.overlay = Some(Overlay::Help { scroll: 0 }),
            Action::Quit => self.request_quit(),
            Action::Debug => self.debug = !self.debug,
        }
    }

    // ---- moving -------------------------------------------------------------------------------

    fn move_by(&mut self, delta: isize) {
        let step = |sel: usize, len: usize| -> usize {
            if len == 0 {
                return 0;
            }
            (sel as isize).saturating_add(delta).clamp(0, len as isize - 1) as usize
        };
        match self.pane {
            Pane::Sidebar => {
                let items = self.side_items();
                let mut sel = step(self.sidebar_sel, items.len());
                if items.get(sel) == Some(&Side::Header) {
                    sel = if delta > 0 { (sel + 1).min(items.len() - 1) } else { sel.saturating_sub(1) };
                }
                self.sidebar_sel = sel;
            }
            Pane::List => {
                let rows = self.rows();
                let mut pos = self.pos();
                pos.sel = step(pos.sel, rows.len());
                pos.anchor = rows.get(pos.sel).map(|r| self.row_key(r));
                self.positions.insert(self.view.clone(), pos);
            }
            Pane::Detail => {
                let Some(root) = self.detail.as_ref().map(|d| d.root.clone()) else { return };
                let len = self.detail_items(&root).len();
                if let Some(d) = &mut self.detail {
                    d.sel = step(d.sel, len);
                    d.follow = d.sel + 1 == len;
                    d.reveal = true;
                }
            }
        }
    }

    fn page(&mut self, dir: isize) {
        match self.pane {
            Pane::Detail => {
                let (spans, view_h, scroll) = {
                    let fb = self.fb.borrow();
                    (fb.detail_spans.clone(), fb.detail_view_h.max(1), fb.detail_scroll)
                };
                let total = spans.last().map_or(0, |(s, h)| s + h);
                let top = if dir > 0 { (scroll + view_h).min(total.saturating_sub(view_h)) } else { scroll.saturating_sub(view_h) };
                self.fb.borrow_mut().detail_scroll = top;
                let at = spans.iter().position(|(s, h)| s + h > top).unwrap_or(0);
                if let Some(d) = &mut self.detail {
                    d.sel = at;
                    d.follow = at + 1 == spans.len();
                    d.reveal = false;
                }
            }
            _ => {
                let page = self.fb.borrow().list_page.max(1) as isize;
                self.move_by(dir * page);
            }
        }
    }

    fn cycle_panes(&self) -> Vec<Pane> {
        if self.mode() == Mode::Narrow {
            let mut v = vec![Pane::Sidebar, Pane::List];
            if self.detail.is_some() {
                v.push(Pane::Detail);
            }
            v
        } else {
            self.panes()
        }
    }

    fn cycle(&mut self, dir: isize) {
        let panes = self.cycle_panes();
        let i = panes.iter().position(|p| *p == self.pane).unwrap_or(0) as isize;
        let n = panes.len() as isize;
        self.pane = panes[((i + dir).rem_euclid(n)) as usize];
    }

    fn left(&mut self, out: &mut Vec<Cmd>) {
        match self.mode() {
            Mode::Narrow => self.back(),
            Mode::Medium if self.pane == Pane::List && !self.sidebar_shown => {
                self.sidebar_shown = true;
                self.pane = Pane::Sidebar;
            }
            _ => {
                let panes = self.panes();
                if let Some(i) = panes.iter().position(|p| *p == self.pane) {
                    self.pane = panes[i.saturating_sub(1)];
                }
            }
        }
        let _ = out;
    }

    fn right(&mut self, out: &mut Vec<Cmd>) {
        match self.mode() {
            Mode::Narrow => self.open(out),
            _ => {
                let panes = self.panes();
                if let Some(i) = panes.iter().position(|p| *p == self.pane) {
                    self.pane = panes[(i + 1).min(panes.len() - 1)];
                }
            }
        }
    }

    fn toggle_sidebar(&mut self) {
        match self.mode() {
            Mode::Wide => self.pane = if self.pane == Pane::Sidebar { Pane::List } else { Pane::Sidebar },
            Mode::Medium => {
                self.sidebar_shown = !self.sidebar_shown;
                self.pane = if self.sidebar_shown { Pane::Sidebar } else { Pane::List };
            }
            Mode::Narrow => self.pane = if self.pane == Pane::Sidebar { Pane::List } else { Pane::Sidebar },
        }
    }

    fn open(&mut self, out: &mut Vec<Cmd>) {
        match self.pane {
            Pane::Sidebar => {
                let items = self.side_items();
                match items.get(self.sidebar_sel).cloned() {
                    Some(Side::Nav(v)) => self.set_view(v, out),
                    Some(Side::Group { name, channel, open }) => {
                        if channel && !open {
                            self.set_view(View::Channel(name.clone()), out);
                        }
                        if !self.collapsed.remove(&name) {
                            self.collapsed.insert(name);
                        }
                    }
                    Some(Side::Channel { path, .. }) => self.set_view(View::Channel(path), out),
                    _ => {}
                }
            }
            Pane::List => match self.selected_row() {
                Some(Row::Group(state, _)) => {
                    if let Some(i) = self.task_collapsed.iter().position(|s| *s == state) {
                        self.task_collapsed.remove(i);
                    } else {
                        self.task_collapsed.push(state);
                    }
                }
                Some(row) => {
                    if let Some(id) = self.row_message(&row) {
                        let root = self.store.msg(&id).map_or(id.clone(), |m| m.view.root_id().to_string());
                        let want = (id != root).then_some(id);
                        self.open_thread(&root, true, want, out);
                    }
                }
                None => {}
            },
            Pane::Detail => self.reply(out),
        }
    }

    fn back(&mut self) {
        match self.pane {
            Pane::Detail => self.pane = Pane::List,
            Pane::List => {
                if self.filter.remove(&self.filter_slot()).is_some() {
                    return;
                }
                match self.mode() {
                    Mode::Narrow => self.pane = Pane::Sidebar,
                    Mode::Medium if self.sidebar_shown => self.sidebar_shown = false,
                    _ => {}
                }
            }
            Pane::Sidebar => {
                self.pane = Pane::List;
                if self.mode() == Mode::Medium {
                    self.sidebar_shown = false;
                }
            }
        }
    }

    pub fn set_view(&mut self, v: View, out: &mut Vec<Cmd>) {
        if self.view != v {
            self.view = v.clone();
        }
        if let Some(i) = self.side_items().iter().position(|s| match (s, &v) {
            (Side::Nav(n), _) => *n == v,
            (Side::Channel { path, .. }, View::Channel(c)) => path == c,
            (Side::Group { name, channel: true, .. }, View::Channel(c)) => name == c,
            _ => false,
        }) {
            self.sidebar_sel = i;
        }
        self.pane = Pane::List;
        if self.mode() == Mode::Medium {
            self.sidebar_shown = false;
        }
        if let View::Channel(c) = &v {
            let key = format!("threads:{c}");
            if !self.store.channel(c).is_some_and(|x| x.loaded) && !self.loading.contains(&key) {
                self.loading.insert(key);
                out.push(Cmd::LoadThreads { channel: c.clone(), before: None });
            }
        }
    }

    pub fn open_thread(&mut self, root: &str, focus: bool, want: Option<String>, out: &mut Vec<Cmd>) {
        if self.detail.as_ref().map(|d| d.root.as_str()) != Some(root) {
            self.detail = Some(Detail { root: root.to_string(), sel: 0, follow: false, raw: false, reveal: true, want });
            self.fb.borrow_mut().detail_scroll = 0;
        } else if let Some(d) = &mut self.detail
            && want.is_some() {
                d.want = want;
            }
        if focus {
            self.pane = Pane::Detail;
        }
        self.load_thread(root, out);
    }

    pub(crate) fn load_thread(&mut self, root: &str, out: &mut Vec<Cmd>) {
        let key = format!("thread:{root}");
        if self.store.thread(root).is_some_and(|t| t.complete) || self.loading.contains(&key) {
            return;
        }
        self.loading.insert(key);
        out.push(Cmd::LoadThread(root.to_string()));
    }

    // ---- writing ------------------------------------------------------------------------------

    pub(crate) fn writable(&mut self) -> bool {
        if self.readonly {
            self.toast(K::ToastReadonly.get(), ToastKind::Info);
        }
        !self.readonly
    }

    fn writable_target(&mut self) -> Option<String> {
        if !self.writable() {
            return None;
        }
        let t = self.target();
        if t.is_none() {
            self.toast(K::ToastNothing.get(), ToastKind::Info);
        }
        t
    }

    pub(crate) fn compose(&mut self, mode: ComposeMode) {
        if !self.writable() {
            return;
        }
        self.stash_composer();
        let text = match &mode {
            ComposeMode::Edit { id, .. } => self.store.msg(id).map(|m| m.view.text.clone()).unwrap_or_default(),
            m => self.drafts.remove(&m.draft_key()).unwrap_or_default(),
        };
        self.composer = Some(Composer { mode, input: Input::new(&text), comp: None });
    }

    /// Closes the composer, keeping what's in it as the draft for its place.
    pub(crate) fn stash_composer(&mut self) {
        if let Some(c) = self.composer.take()
            && !matches!(c.mode, ComposeMode::Edit { .. }) && !c.input.is_empty() {
                self.drafts.insert(c.mode.draft_key(), c.input.text);
            }
    }

    fn new_thread(&mut self) {
        match self.current_channel() {
            Some(channel) => self.compose(ComposeMode::New { channel, labels: Labels::new(), task: false }),
            None => self.toast(K::ToastPickChannel.get(), ToastKind::Info),
        }
    }

    fn reply(&mut self, out: &mut Vec<Cmd>) {
        let Some(id) = self.target() else {
            self.toast(K::ToastNothing.get(), ToastKind::Info);
            return;
        };
        let root = self.store.msg(&id).map_or(id.clone(), |m| m.view.root_id().to_string());
        let to = (id != root).then(|| id.clone());
        if self.detail.as_ref().map(|d| d.root.as_str()) != Some(root.as_str()) {
            self.open_thread(&root, false, Some(id), out);
        }
        if self.mode() == Mode::Narrow && !self.on_board() {
            self.pane = Pane::Detail;
        }
        self.compose(ComposeMode::Reply { root, to });
    }

    fn edit_target(&mut self) {
        let Some(id) = self.writable_target() else { return };
        match self.store.msg(&id) {
            Some(m) if self.store.is_mine(&m.view) && !m.view.deleted => {
                let revision = m.view.revision;
                self.compose(ComposeMode::Edit { id, revision });
            }
            _ => self.toast(K::ToastNotYours.get(), ToastKind::Info),
        }
    }

    fn delete_target(&mut self) {
        let Some(id) = self.writable_target() else { return };
        match self.store.msg(&id) {
            Some(m) if self.store.is_mine(&m.view) && !m.view.deleted => {
                let revision = m.view.revision;
                self.overlay = Some(Overlay::Confirm { text: K::ConfirmDelete.get().to_string(), then: Then::Delete { id, revision } });
            }
            _ => self.toast(K::ToastNotYours.get(), ToastKind::Info),
        }
    }

    fn composer_key(&mut self, key: KeyEvent, out: &mut Vec<Cmd>) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let Some(c) = self.composer.as_mut() else { return };
        if let Some(comp) = &mut c.comp {
            let n = comp.items.len();
            match key.code {
                KeyCode::Tab | KeyCode::Enter if !shift && !alt => {
                    let (ins, _) = comp.items[comp.sel].clone();
                    let start = comp.start;
                    c.input.replace_word(start, &format!("{ins} "));
                    c.comp = None;
                    return;
                }
                KeyCode::Up => {
                    comp.sel = (comp.sel + n - 1) % n;
                    return;
                }
                KeyCode::Down => {
                    comp.sel = (comp.sel + 1) % n;
                    return;
                }
                KeyCode::Esc => {
                    c.comp = None;
                    return;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Esc => {
                self.stash_composer();
                return;
            }
            KeyCode::Enter if shift || alt => c.input.insert("\n"),
            KeyCode::Char('j') if ctrl => c.input.insert("\n"),
            KeyCode::Enter => {
                self.submit(out);
                return;
            }
            KeyCode::Up if c.input.text.is_empty() => {
                if let ComposeMode::Reply { root, .. } = c.mode.clone() {
                    let mine = self.detail_items(&root).into_iter().rev().find_map(|i| match i {
                        DItem::Msg(id) if self.store.msg(&id).is_some_and(|m| self.store.is_mine(&m.view) && !m.view.deleted) => Some(id),
                        _ => None,
                    });
                    if let Some(id) = mine {
                        let revision = self.store.msg(&id).map_or(0, |m| m.view.revision);
                        self.compose(ComposeMode::Edit { id, revision });
                    }
                }
                return;
            }
            _ => {
                c.input.handle(&key, true);
            }
        }
        self.complete();
    }

    /// Offers `@handle` and `:emoji` completions for the word at the cursor.
    fn complete(&mut self) {
        let Some(c) = self.composer.as_ref() else { return };
        let (start, word) = c.input.word();
        let mut items: Vec<(String, String)> = Vec::new();
        if let Some(q) = word.strip_prefix('@') {
            let q = q.to_lowercase();
            let mut actors: Vec<&ActorView> = self.store.actors().filter(|a| !a.handle.is_empty() && (a.handle.to_lowercase().starts_with(&q) || a.name.to_lowercase().contains(&q))).collect();
            actors.sort_by(|a, b| a.handle.cmp(&b.handle));
            items = actors.into_iter().take(6).map(|a| (format!("@{}", a.handle), format!("@{}  {}", a.handle, a.name))).collect();
        } else if let Some(q) = word.strip_prefix(':').filter(|q| !q.is_empty()) {
            items = EMOJI.iter().filter(|(n, _)| n.contains(q)).take(6).map(|(n, g)| (g.to_string(), format!("{g}  :{n}:"))).collect();
        }
        let comp = (!items.is_empty()).then_some(Completion { start, items, sel: 0 });
        if let Some(c) = self.composer.as_mut() {
            c.comp = comp;
        }
    }

    fn submit(&mut self, out: &mut Vec<Cmd>) {
        let Some(c) = self.composer.as_mut() else { return };
        let text = c.input.text.trim_end().to_string();
        if text.trim().is_empty() {
            return;
        }
        let actor = self.store.me().map(|m| m.actor.clone()).unwrap_or_default();
        match c.mode.clone() {
            ComposeMode::New { channel, labels, task } => {
                let local = ids::post_id();
                self.composer = None;
                self.store.add_pending(Pending { local_id: local.clone(), actor, channel: channel.clone(), re: None, text: text.clone(), created_ms: self.now, error: None });
                if task {
                    out.push(Cmd::CreateTask { local_id: local.clone(), req: CreateTaskReq { channel, text, labels, for_actor: None, needs: Vec::new(), id: local } });
                } else {
                    out.push(Cmd::Post { local_id: local.clone(), req: PostReq { to: PostTo::Channel(channel), text, labels, id: local, no_sync: false } });
                }
            }
            ComposeMode::Reply { root, to } => {
                let local = ids::post_id();
                c.input.clear();
                c.mode = ComposeMode::Reply { root: root.clone(), to: None };
                let channel = self.store.msg(&root).map(|m| m.view.channel.clone()).unwrap_or_default();
                let target = to.unwrap_or_else(|| root.clone());
                self.store.add_pending(Pending { local_id: local.clone(), actor, channel, re: Some(root), text: text.clone(), created_ms: self.now, error: None });
                out.push(Cmd::Post { local_id: local.clone(), req: PostReq { to: PostTo::Reply(target), text, labels: Default::default(), id: local, no_sync: false } });
                if let Some(d) = &mut self.detail {
                    d.follow = true;
                }
            }
            ComposeMode::Edit { id, revision } => {
                self.composer = None;
                out.push(Cmd::Edit { id, text, revision: Some(revision) });
            }
        }
    }

    fn filter_key(&mut self, key: KeyEvent) {
        let Some(input) = self.filter_input.as_mut() else { return };
        match key.code {
            KeyCode::Enter => {
                let text = input.text.trim().to_string();
                self.filter_input = None;
                let slot = self.filter_slot();
                if text.is_empty() {
                    self.filter.remove(&slot);
                } else {
                    self.filter.insert(slot, text);
                }
            }
            KeyCode::Esc => self.filter_input = None,
            _ => {
                input.handle(&key, false);
            }
        }
        if self.on_board() {
            return;
        }
        let mut pos = self.pos();
        pos.sel = 0;
        pos.anchor = None;
        self.positions.insert(self.view.clone(), pos);
    }

    // ---- the menu, tasks ----------------------------------------------------------------------

    fn open_menu(&mut self) {
        let Some(id) = self.target() else {
            self.toast(K::ToastNothing.get(), ToastKind::Info);
            return;
        };
        let Some(m) = self.store.msg(&id).map(|m| m.view.clone()) else { return };
        let root = m.root_id().to_string();
        // Task actions: only what I can do now (the board's move menu says why the rest can't).
        let mut items: Vec<MenuItem> = self
            .task_acts(&root)
            .into_iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(a, _)| MenuItem { key: act_key(a), label: act_name(a).to_string(), act: MenuAct::Task(a), task: true, note: None, off: false })
            .collect();
        let mut add = |key: char, k: K, act: MenuAct, task: bool| items.push(MenuItem { key, label: k.get().to_string(), act, task, note: None, off: false });
        let mine = self.store.is_mine(&m) && !m.deleted;
        add('r', K::ActReply, MenuAct::Reply, false);
        if !m.deleted {
            add('a', K::ActReact, MenuAct::React, false);
            add('#', K::ActLabels, MenuAct::Labels, false);
        }
        if mine {
            add('e', K::ActEdit, MenuAct::Edit, false);
            add('D', K::ActDelete, MenuAct::Delete, false);
        }
        add('y', K::ActCopy, MenuAct::Copy, false);
        if self.link_of(&id).is_some() {
            add('o', K::ActOpenLink, MenuAct::OpenLink, false);
        }
        add('J', K::ActRaw, MenuAct::Raw, false);
        let title = crate::text::truncate(&self.preview(&root), 40);
        self.overlay = Some(Overlay::Menu { title, items, sel: 0 });
    }

    fn run_menu(&mut self, act: MenuAct, out: &mut Vec<Cmd>) {
        self.overlay = None;
        match act {
            MenuAct::Reply => self.act(Action::Reply, out),
            MenuAct::React => self.act(Action::React, out),
            MenuAct::Labels => self.act(Action::Labels, out),
            MenuAct::Edit => self.act(Action::Edit, out),
            MenuAct::Delete => self.act(Action::Delete, out),
            MenuAct::Copy => self.act(Action::Copy, out),
            MenuAct::OpenLink => self.act(Action::OpenLink, out),
            MenuAct::Raw => self.act(Action::Raw, out),
            MenuAct::Task(a) => {
                if let Some(root) = self.target().and_then(|id| self.store.msg(&id).map(|m| m.view.root_id().to_string())) {
                    self.task_act(root, a, out);
                }
            }
            MenuAct::MoveTo(i) => {
                let cols = self.columns();
                let p = self.bpos();
                if let (Some(card), Some(from), Some(to)) = (p.card, cols.cols.get(p.col), cols.cols.get(i)) {
                    let (from, to) = (from.kind.clone(), to.kind.clone());
                    self.move_card(&card, &from, &to, out);
                }
            }
        }
    }

    pub(crate) fn task_act(&mut self, root: String, act: TaskAct, out: &mut Vec<Cmd>) {
        if !self.writable() {
            return;
        }
        let claim = self.claims.get(&root).cloned();
        let prompt = |title: K, required: bool| Overlay::Prompt { title: title.get().to_string(), input: Input::default(), then: Then::Task { root: root.clone(), act }, required };
        match act {
            TaskAct::Claim => out.push(Cmd::Task { root, op: TaskOp::Claim { token: ids::claim_token(), lease_s: None } }),
            TaskAct::Renew | TaskAct::Release => match claim {
                Some(claim) => {
                    let op = if act == TaskAct::Renew { TaskOp::Renew { claim } } else { TaskOp::Release { claim } };
                    out.push(Cmd::Task { root, op });
                }
                None => self.toast(K::ToastNoClaim.get(), ToastKind::Info),
            },
            TaskAct::Complete => self.overlay = Some(prompt(K::PromptResult, false)),
            TaskAct::Fail | TaskAct::Block => self.overlay = Some(prompt(K::PromptReason, true)),
            TaskAct::Cancel => self.overlay = Some(prompt(K::PromptCancel, false)),
            TaskAct::Unblock => out.push(Cmd::Task { root, op: TaskOp::Unblock }),
            TaskAct::Reopen => out.push(Cmd::Task { root, op: TaskOp::Reopen }),
        }
    }

    fn then(&mut self, then: Then, text: String, out: &mut Vec<Cmd>) {
        match then {
            Then::Task { root, act } => {
                let claim = self.claims.get(&root).cloned();
                let op = match (act, claim) {
                    (TaskAct::Complete, Some(claim)) => TaskOp::Complete { claim, result: (!text.is_empty()).then_some(text) },
                    (TaskAct::Fail, Some(claim)) => TaskOp::Fail { claim, reason: text },
                    (TaskAct::Block, claim) => TaskOp::Block { reason: text, claim },
                    (TaskAct::Cancel, _) => TaskOp::Cancel { reason: text },
                    _ => {
                        self.toast(K::ToastNoClaim.get(), ToastKind::Info);
                        return;
                    }
                };
                out.push(Cmd::Task { root, op });
            }
            Then::Delete { id, revision } => out.push(Cmd::Delete { id, revision: Some(revision) }),
            Then::QuitRelease => {
                for (root, claim) in self.claims.clone() {
                    out.push(Cmd::Task { root, op: TaskOp::Release { claim } });
                }
                self.quit_at = Some(self.now + 2_000);
            }
        }
    }

    fn request_quit(&mut self) {
        if self.claims.is_empty() || matches!(self.overlay, Some(Overlay::Confirm { then: Then::QuitRelease, .. })) {
            self.quit = true;
        } else {
            self.overlay = Some(Overlay::Confirm { text: K::ConfirmRelease.fill(self.claims.len()), then: Then::QuitRelease });
        }
    }

    // ---- overlays -----------------------------------------------------------------------------

    fn overlay_key(&mut self, key: KeyEvent, out: &mut Vec<Cmd>) {
        let Some(ov) = self.overlay.take() else { return };
        let nav = keymap::action(&key);
        let ch = match keymap::normalize(&key).0 {
            KeyCode::Char(c) => Some(c),
            _ => None,
        };
        let keep = match ov {
            Overlay::Help { scroll } => match nav {
                Some(Action::Down) => Some(Overlay::Help { scroll: scroll + 1 }),
                Some(Action::Up) => Some(Overlay::Help { scroll: scroll.saturating_sub(1) }),
                Some(Action::Back | Action::Help | Action::Quit | Action::Open) => None,
                _ => Some(Overlay::Help { scroll }),
            },
            Overlay::Raw { title, lines, scroll } => match nav {
                Some(Action::Down) => Some(Overlay::Raw { title, lines, scroll: scroll + 1 }),
                Some(Action::Up) => Some(Overlay::Raw { title, lines, scroll: scroll.saturating_sub(1) }),
                Some(Action::PageDown) => Some(Overlay::Raw { title, lines, scroll: scroll + 10 }),
                Some(Action::PageUp) => Some(Overlay::Raw { title, lines, scroll: scroll.saturating_sub(10) }),
                Some(Action::Back | Action::Quit | Action::Raw | Action::Open) => None,
                _ => Some(Overlay::Raw { title, lines, scroll }),
            },
            Overlay::Menu { title, items, sel } => {
                let picked = match ch.and_then(|c| items.iter().position(|i| i.key == c)) {
                    Some(i) => Some(i),
                    None if nav == Some(Action::Open) => Some(sel),
                    None => None,
                };
                match picked.and_then(|i| items.get(i).cloned().map(|it| (i, it))) {
                    // Shown so you know it's there; picking it says why it isn't possible.
                    Some((i, item)) if item.off => {
                        if let Some(n) = item.note.filter(|n| !n.is_empty()) {
                            self.toast(n, ToastKind::Info);
                        }
                        Some(Overlay::Menu { title, items, sel: i })
                    }
                    Some((_, item)) => {
                        self.run_menu(item.act, out);
                        return;
                    }
                    None => match nav {
                        Some(Action::Down) => Some(Overlay::Menu { sel: (sel + 1).min(items.len().saturating_sub(1)), title, items }),
                        Some(Action::Up) => Some(Overlay::Menu { sel: sel.saturating_sub(1), title, items }),
                        Some(Action::Back | Action::Menu | Action::MoveTo) => None,
                        _ => Some(Overlay::Menu { title, items, sel }),
                    },
                }
            }
            Overlay::Confirm { text, then } => match (key.code, ch) {
                (KeyCode::Enter, _) | (_, Some('y')) => {
                    self.then(then, String::new(), out);
                    None
                }
                (_, Some('n')) if then == Then::QuitRelease => {
                    self.quit = true;
                    None
                }
                (KeyCode::Esc, _) | (_, Some('n')) => None,
                _ => Some(Overlay::Confirm { text, then }),
            },
            Overlay::Emoji { target, sel } => {
                let n = EMOJI.len();
                let cols = self.emoji_cols() as isize;
                let mv = |d: isize| ((sel as isize + d).rem_euclid(n as isize)) as usize;
                match nav {
                    Some(Action::Right) => Some(Overlay::Emoji { target, sel: mv(1) }),
                    Some(Action::Left) => Some(Overlay::Emoji { target, sel: mv(-1) }),
                    Some(Action::Down) => Some(Overlay::Emoji { target, sel: mv(cols) }),
                    Some(Action::Up) => Some(Overlay::Emoji { target, sel: mv(-cols) }),
                    Some(Action::Open | Action::Menu) => {
                        let name = EMOJI[sel].0.to_string();
                        let me = self.my_actor();
                        let remove = self.store.msg(&target).is_some_and(|m| m.view.reactions.get(&name).is_some_and(|who| who.contains(&me)));
                        out.push(Cmd::React { id: target, emoji: name, remove });
                        None
                    }
                    Some(Action::Back | Action::React) => None,
                    _ => Some(Overlay::Emoji { target, sel }),
                }
            }
            Overlay::Labels { target, mut input } => match key.code {
                KeyCode::Enter => {
                    let mut set = Labels::new();
                    let mut unset = Vec::new();
                    for tok in input.text.split_whitespace() {
                        if let Some(k) = tok.strip_prefix('-') {
                            unset.push(k.to_string());
                        } else if let Some((k, v)) = tok.split_once('=') {
                            set.insert(k.to_string(), v.to_string());
                        }
                    }
                    if !set.is_empty() || !unset.is_empty() {
                        out.push(Cmd::Label { id: target, set, unset });
                    }
                    None
                }
                KeyCode::Esc => None,
                _ => {
                    input.handle(&key, false);
                    Some(Overlay::Labels { target, input })
                }
            },
            Overlay::Prompt { title, mut input, then, required } => match key.code {
                KeyCode::Enter => {
                    let text = input.text.trim().to_string();
                    if required && text.is_empty() {
                        Some(Overlay::Prompt { title, input, then, required })
                    } else {
                        self.then(then, text, out);
                        None
                    }
                }
                KeyCode::Esc => None,
                _ => {
                    input.handle(&key, false);
                    Some(Overlay::Prompt { title, input, then, required })
                }
            },
            Overlay::Palette { title, mut input, items, shown, sel } => match key.code {
                KeyCode::Esc => None,
                KeyCode::Enter => {
                    if let Some(item) = shown.get(sel).and_then(|i| items.get(*i)).cloned() {
                        self.run_palette(item.act, out);
                    }
                    return;
                }
                KeyCode::Up => Some(Overlay::Palette { title, input, items, shown, sel: sel.saturating_sub(1) }),
                KeyCode::Down => Some(Overlay::Palette { sel: (sel + 1).min(shown.len().saturating_sub(1)), title, input, items, shown }),
                KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(Overlay::Palette { title, input, items, shown, sel: sel.saturating_sub(1) }),
                KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(Overlay::Palette { sel: (sel + 1).min(shown.len().saturating_sub(1)), title, input, items, shown }),
                _ => {
                    input.handle(&key, false);
                    self.overlay = Some(Overlay::Palette { title, input, items, shown, sel: 0 });
                    self.filter_palette();
                    return;
                }
            },
        };
        if self.overlay.is_none() {
            self.overlay = keep;
        }
    }

    fn open_palette(&mut self) {
        let mut items = Vec::new();
        let mut add = |label: String, hint: String, act: PAct| items.push(PItem { label, hint, act });
        // Tabs, then what the board does (so a Chinese IME, which keeps letters, can do it all here).
        for (i, v) in self.views.iter().enumerate() {
            add(K::CmdView.fill(v.title()), (i + 1).to_string(), PAct::Tab(i));
        }
        add(K::CmdView.fill(K::ChatTab.get()), (self.views.len() + 1).to_string(), PAct::Tab(self.views.len()));
        add(K::CmdNextView.get().to_string(), "]".into(), PAct::Act(Action::ViewNext));
        add(K::CmdPrevView.get().to_string(), "[".into(), PAct::Act(Action::ViewPrev));
        if self.on_board() {
            add(K::CmdNewCard.get().to_string(), "n".into(), PAct::Act(Action::NewThread));
            add(K::CmdMoveTo.get().to_string(), "m".into(), PAct::Act(Action::MoveTo));
            add(K::CmdMoveLeft.get().to_string(), "H".into(), PAct::Act(Action::MoveLeft));
            add(K::CmdMoveRight.get().to_string(), "L".into(), PAct::Act(Action::MoveRight));
        }
        add(K::Activity.get().to_string(), K::ChatTab.get().into(), PAct::View(View::Activity));
        add(K::Mentions.get().to_string(), K::ChatTab.get().into(), PAct::View(View::Mentions));
        add(K::TaskList.get().to_string(), K::ChatTab.get().into(), PAct::View(View::Tasks));
        for c in self.store.channels() {
            add(format!("# {}", c.path), K::Channels.get().to_string(), PAct::View(View::Channel(c.path.clone())));
        }
        add(K::CmdLang.get().to_string(), String::new(), PAct::Lang);
        add(K::CmdTheme.get().to_string(), String::new(), PAct::Theme);
        add(K::CmdDensity.get().to_string(), String::new(), PAct::Density);
        add(K::CmdIcons.get().to_string(), String::new(), PAct::Icons);
        let profile = self.store.me().and_then(|m| m.profile.clone());
        match profile {
            Some(_) => add(K::CmdAsMe.get().to_string(), String::new(), PAct::Profile(None)),
            None => add(K::CmdAsProfile.fill("claude"), String::new(), PAct::Profile(Some("claude".into()))),
        }
        add(K::CmdDebug.get().to_string(), "F12".into(), PAct::Debug);
        add(K::HelpTitle.get().to_string(), "?".into(), PAct::Help);
        add(K::CmdQuit.get().to_string(), "q".into(), PAct::Quit);
        let mut roots: Vec<(i64, String, String)> = self
            .store
            .channels()
            .flat_map(|c| c.threads.iter().take(100).map(move |r| (r, c.path.clone())))
            .filter_map(|(r, ch)| self.store.thread(r).map(|t| (t.last_activity_ms, r.clone(), ch)))
            .collect();
        roots.sort_by_key(|r| std::cmp::Reverse(r.0));
        for (_, r, ch) in roots.into_iter().take(300) {
            let label = self.preview(&r);
            items.push(PItem { label, hint: format!("# {ch}"), act: PAct::Thread(r) });
        }
        let shown = (0..items.len()).collect();
        self.overlay = Some(Overlay::Palette { title: K::PaletteTitle.get().to_string(), input: Input::default(), items, shown, sel: 0 });
    }

    /// Every theme: auto, each family following the terminal, each variant on its own.
    fn open_themes(&mut self) {
        use crate::theme::{families, family_name, ThemePref, PALETTES};
        let now = self.theme_pref;
        let mark = |p: ThemePref, hint: String| if p == now { format!("✓ {}", K::ThemeNow.get()) } else { hint };
        let mut items = vec![PItem { label: K::ThemeAuto.get().to_string(), hint: mark(ThemePref::Auto, "auto".into()), act: PAct::SetTheme(ThemePref::Auto) }];
        for f in families() {
            if PALETTES.iter().filter(|p| p.family == f).count() > 1 {
                let p = ThemePref::Family(f);
                items.push(PItem { label: K::ThemeFamily.fill(family_name(f)), hint: mark(p, f.to_string()), act: PAct::SetTheme(p) });
            }
        }
        for pal in PALETTES {
            let p = ThemePref::parse(pal.id).unwrap_or(ThemePref::Auto);
            let tone = if pal.dark { K::ThemeDark.get() } else { K::ThemeLight.get() };
            items.push(PItem { label: pal.name.to_string(), hint: mark(p, format!("{tone} {} {}", self.icons.dot, pal.id)), act: PAct::SetTheme(p) });
        }
        let sel = items.iter().position(|i| i.act == PAct::SetTheme(now)).unwrap_or(0);
        let shown = (0..items.len()).collect();
        self.overlay = Some(Overlay::Palette { title: K::ThemeTitle.get().to_string(), input: Input::default(), items, shown, sel });
    }

    fn filter_palette(&mut self) {
        let Some(Overlay::Palette { input, items, shown, sel, .. }) = &mut self.overlay else { return };
        *sel = 0;
        if input.text.trim().is_empty() {
            *shown = (0..items.len()).collect();
            return;
        }
        let pattern = Pattern::parse(&input.text, CaseMatching::Ignore, Normalization::Smart);
        let mut matcher = Matcher::new(Config::DEFAULT);
        let mut buf = Vec::new();
        let mut scored: Vec<(u32, usize)> = items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                let hay = format!("{} {}", it.label, it.hint);
                pattern.score(Utf32Str::new(&hay, &mut buf), &mut matcher).map(|s| (s, i))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        *shown = scored.into_iter().map(|(_, i)| i).collect();
    }

    fn run_palette(&mut self, act: PAct, out: &mut Vec<Cmd>) {
        self.overlay = None;
        match act {
            PAct::View(v) => {
                let chat = self.chat_tab();
                self.set_tab(chat, out);
                self.set_view(v, out);
            }
            PAct::Tab(i) => self.set_tab(i, out),
            PAct::Act(a) => self.act(a, out),
            PAct::NewIn { channel, labels, task } => self.compose(ComposeMode::New { channel, labels, task }),
            PAct::Thread(id) if self.on_board() && self.board_select(&id) => {
                let focus = !self.panel_fits();
                self.open_thread(&id, focus, None, out);
            }
            PAct::Thread(id) => {
                let chat = self.chat_tab();
                self.set_tab(chat, out);
                if let Some(ch) = self.store.msg(&id).map(|m| m.view.channel.clone()) {
                    self.set_view(View::Channel(ch), out);
                }
                let mut pos = self.pos();
                pos.anchor = Some(id.clone());
                self.positions.insert(self.view.clone(), pos);
                self.open_thread(&id, true, None, out);
            }
            // Settings: changed now, and kept in the config file for the next run.
            PAct::Lang => {
                let lang = if i18n::lang() == Lang::Zh { Lang::En } else { Lang::Zh };
                i18n::set_lang(lang);
                self.fb.borrow_mut().cache.clear();
                out.push(Cmd::SaveSetting { key: "lang", value: lang.id().into() });
            }
            PAct::Theme => self.open_themes(),
            PAct::SetTheme(p) => {
                self.theme_pref = p;
                self.apply_theme();
                self.toast(K::ToastTheme.fill(self.theme.name), ToastKind::Ok);
                out.push(Cmd::SaveSetting { key: "theme", value: p.id().into() });
            }
            PAct::Density => {
                let (pref, id) = match self.density() {
                    Density::Comfortable => (DensityPref::Compact, "compact"),
                    Density::Compact => (DensityPref::Comfortable, "comfortable"),
                };
                self.density_pref = pref;
                out.push(Cmd::SaveSetting { key: "density", value: id.into() });
            }
            PAct::Icons => {
                let ascii = self.icons.set != IconSet::Ascii;
                self.icons = Icons::new(if ascii { IconSet::Ascii } else { IconSet::Unicode });
                crate::text::set_ascii(ascii);
                self.fb.borrow_mut().cache.clear();
                out.push(Cmd::SaveSetting { key: "icons", value: if ascii { "ascii" } else { "unicode" }.into() });
            }
            PAct::Profile(p) => out.push(Cmd::SetProfile(p.map(|name| Profile { name, avatar: None }))),
            PAct::Debug => self.debug = !self.debug,
            PAct::Help => self.overlay = Some(Overlay::Help { scroll: 0 }),
            PAct::Quit => self.request_quit(),
        }
        self.after(out);
    }

    fn show_raw(&mut self) {
        let Some(id) = self.target() else { return };
        let Some(m) = self.store.msg(&id) else { return };
        let json = serde_json::to_string_pretty(&m.view).unwrap_or_default();
        self.overlay = Some(Overlay::Raw { title: id, lines: json.lines().map(str::to_string).collect(), scroll: 0 });
    }

    /// A message's first link: one the board saw, or a URL in its text.
    pub fn link_of(&self, id: &str) -> Option<String> {
        let m = self.store.msg(id)?;
        if let Some(l) = m.view.links.first() {
            return Some(l.url.clone());
        }
        let t = &m.view.text;
        let start = t.find("https://").or_else(|| t.find("http://"))?;
        let url: String = t[start..].chars().take_while(|c| !c.is_whitespace() && !matches!(c, ')' | ']' | '>' | '"' | '\'')).collect();
        Some(url)
    }

    // ---- after every change -------------------------------------------------------------------

    /// Keeps selections on their rows, reads what comes into view, marks what's been seen.
    pub fn after(&mut self, out: &mut Vec<Cmd>) {
        // Writes on their way: their cards show it until the answer comes.
        for c in out.iter() {
            match c {
                Cmd::Task { root, op } if !matches!(op, TaskOp::Renew { .. }) => {
                    self.working.insert(root.clone());
                }
                Cmd::Label { id, .. } => {
                    self.working.insert(id.clone());
                }
                _ => {}
            }
        }
        if self.on_board() {
            self.after_board(out);
        } else {
            self.after_chat(out);
        }
        self.after_detail(out);
    }

    fn after_chat(&mut self, out: &mut Vec<Cmd>) {
        {
            let rows = self.rows();
            let mut pos = self.pos();
            if let Some(a) = &pos.anchor
                && let Some(i) = rows.iter().position(|r| &self.row_key(r) == a) {
                    pos.sel = i;
                }
            pos.sel = pos.sel.min(rows.len().saturating_sub(1));
            pos.anchor = rows.get(pos.sel).map(|r| self.row_key(r));
            let near_end = pos.sel + 20 >= rows.len();
            self.positions.insert(self.view.clone(), pos);
            if let View::Channel(c) = self.view.clone() {
                let key = format!("threads:{c}");
                if !self.loading.contains(&key)
                    && let Some(ch) = self.store.channel(&c) {
                        let before = if !ch.loaded {
                            Some(None)
                        } else if near_end && !ch.exhausted && ch.older.is_some() {
                            Some(ch.older.clone())
                        } else {
                            None
                        };
                        if let Some(before) = before {
                            self.loading.insert(key);
                            out.push(Cmd::LoadThreads { channel: c.clone(), before });
                        }
                    }
            }
        }
        match &self.view {
            View::Channel(c) => {
                let last = self.store.channel(c).map_or(0, |x| x.last_activity_ms);
                let e = self.last_read.entry(c.clone()).or_insert(self.read_floor);
                *e = (*e).max(last);
            }
            View::Activity => {
                if let Some(a) = self.store.activity().back() {
                    self.activity_seen = self.activity_seen.max(a.created_ms);
                }
            }
            View::Mentions => self.mentions_seen = self.store.mention_count(),
            View::Tasks => {}
        }
        // The thread beside the list follows the selection.
        if self.pane == Pane::List && self.mode() != Mode::Narrow
            && let Some(id) = self.selected_row().and_then(|r| self.row_message(&r)) {
                let root = self.store.msg(&id).map_or(id.clone(), |m| m.view.root_id().to_string());
                if self.detail.as_ref().map(|d| d.root.as_str()) != Some(root.as_str()) {
                    let want = (id != root).then_some(id);
                    self.detail = Some(Detail { root: root.clone(), sel: 0, follow: false, raw: false, reveal: true, want });
                    self.fb.borrow_mut().detail_scroll = 0;
                    if self.preview_ms == 0 {
                        self.load_thread(&root, out);
                    } else if !self.store.thread(&root).is_some_and(|t| t.complete) {
                        self.preview_due = Some((root, self.now + self.preview_ms));
                    }
                }
            }
    }

    /// The open thread's selection, and names for authors the board didn't describe.
    fn after_detail(&mut self, out: &mut Vec<Cmd>) {
        if let Some(root) = self.detail.as_ref().map(|d| d.root.clone()) {
            let items = self.detail_items(&root);
            let n = items.len();
            if let Some(d) = &mut self.detail {
                if let Some(w) = d.want.clone()
                    && let Some(i) = items.iter().position(|x| *x == DItem::Msg(w.clone())) {
                        d.sel = i;
                        d.want = None;
                        d.reveal = true;
                    }
                if d.follow && n > 0 && d.sel + 1 != n {
                    d.sel = n - 1;
                    d.reveal = true;
                }
                d.sel = d.sel.min(n.saturating_sub(1));
            }
        }
        // Names for authors the board didn't describe.
        let mut missing: Vec<String> = Vec::new();
        let mut check = |id: &str, app: &App| {
            if let Some(m) = app.store.msg(id) {
                let a = &m.view.by.actor;
                if m.view.author.is_none() && app.store.actor(a).is_none() && !app.asked_actors.contains(a) && !missing.contains(a) {
                    missing.push(a.clone());
                }
            }
        };
        if self.on_board() {
            let cols = self.columns();
            if let Some(c) = cols.cols.get(self.bpos().col) {
                for r in c.cards.iter().take(60) {
                    check(r, self);
                }
            }
        } else if let View::Channel(c) = &self.view {
            for r in self.store.channel_threads(c).iter().take(60) {
                check(r, self);
            }
        }
        if let Some(d) = &self.detail {
            for i in self.detail_items(&d.root) {
                if let DItem::Msg(id) = i {
                    check(&id, self);
                }
            }
        }
        if !missing.is_empty() {
            missing.truncate(100);
            self.asked_actors.extend(missing.iter().cloned());
            out.push(Cmd::LoadActors(missing));
        }
    }
}

/// Renew a held claim when less than this is left (two thirds of the 300 s lease).
pub const RENEW_BEFORE_MS: i64 = 200_000;
