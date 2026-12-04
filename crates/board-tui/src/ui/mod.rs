//! Drawing. Everything is written straight into the frame's buffer; only what's on screen is laid
//! out, and message bodies are cached by (id, version, width).

pub mod board;
pub mod detail;
pub mod list;
pub mod overlay;
pub mod parts;
pub mod side;

use crate::app::{App, Hit, Mode, Pane, ToastKind, View, SIDEBAR_W};
use crate::fmt;
use crate::i18n::K;
use crate::icons::IconSet;
use crate::keymap::{self, Action};
use crate::text::{truncate, width};
use board_client::caps::BackendKind;
use board_client::live::LiveState;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;
use std::time::Instant;

/// How many cells from (x, y) can be written: none off the buffer (ratatui indexes, and panics).
fn room(buf: &Buffer, x: u16, y: u16, max: u16) -> u16 {
    let a = buf.area;
    if y < a.y || y >= a.bottom() || x < a.x || x >= a.right() {
        return 0;
    }
    max.min(a.right() - x)
}

/// Writes `s` at (x, y) in at most `max` cells; where it ended.
pub fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, style: Style, max: u16) -> u16 {
    let max = room(buf, x, y, max);
    if max == 0 {
        return x;
    }
    buf.set_stringn(x, y, s, max as usize, style).0
}

pub fn put_line(buf: &mut Buffer, x: u16, y: u16, line: &Line<'_>, max: u16) -> u16 {
    let max = room(buf, x, y, max);
    if max == 0 {
        return x;
    }
    buf.set_line(x, y, line, max).0
}

/// Writes `s` so it ends at `right` (exclusive); where it starts.
pub fn put_right(buf: &mut Buffer, right: u16, y: u16, s: &str, style: Style) -> u16 {
    let w = width(s) as u16;
    let x = right.saturating_sub(w).max(buf.area.x);
    let max = room(buf, x, y, right.saturating_sub(x));
    if max > 0 {
        buf.set_stringn(x, y, s, max as usize, style);
    }
    x
}

pub fn line_width(spans: &[Span<'_>]) -> usize {
    spans.iter().map(|s| width(&s.content)).sum()
}

/// Blanks an area, keeping the background.
pub fn clear(buf: &mut Buffer, r: Rect, style: Style) {
    for y in r.top()..r.bottom() {
        for x in r.left()..r.right() {
            if let Some(c) = buf.cell_mut((x, y)) {
                c.reset();
                c.set_style(style);
            }
        }
    }
}

/// What a frame says in its edges: a title at the left of the top edge and something at its
/// right; something at either end of the bottom edge (keys, where the list is).
#[derive(Default)]
pub struct Edges {
    pub title: Vec<Span<'static>>,
    pub right: Vec<Span<'static>>,
    pub foot_left: Vec<Span<'static>>,
    pub foot: Vec<Span<'static>>,
}

impl Edges {
    pub fn titled(title: Vec<Span<'static>>) -> Edges {
        Edges { title, ..Edges::default() }
    }
}

/// A pane, as lazygit and btop draw them: a rounded frame, in the accent where the focus is, with
/// its title in the top edge. The inside.
pub fn pane(buf: &mut Buffer, r: Rect, app: &App, focused: bool, e: Edges) -> Rect {
    frame(buf, r, app, app.theme.frame(focused), Style::new(), focused, e);
    inside(r)
}

/// A frame's inside.
pub fn inside(r: Rect) -> Rect {
    Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), r.height.saturating_sub(2))
}

/// The screen's own background: the theme's where it paints one, else the terminal's.
pub fn base(app: &App) -> Style {
    if app.paint_bg { Style::new().bg(app.theme.bg()) } else { Style::new() }
}

/// How a pane's title reads: the accent where the focus is.
pub fn title_style(app: &App, focused: bool) -> Style {
    if focused { app.theme.accent().add_modifier(Modifier::BOLD) } else { app.theme.text() }
}

/// A frame in `border`, its edges' words on `fill` (bold where the focus is). The right ends go
/// first, and only when the title keeps some room; the title gets what's left.
pub fn frame(buf: &mut Buffer, r: Rect, app: &App, border: Style, fill: Style, bold: bool, e: Edges) {
    if r.width < 2 || r.height < 2 {
        return;
    }
    let b = &app.icons.frame;
    let bs = fill.patch(border);
    let (x0, x1, y0, y1) = (r.left(), r.right() - 1, r.top(), r.bottom() - 1);
    for x in x0 + 1..x1 {
        put(buf, x, y0, b.horizontal_top, bs, 1);
        put(buf, x, y1, b.horizontal_bottom, bs, 1);
    }
    for y in y0 + 1..y1 {
        put(buf, x0, y, b.vertical_left, bs, 1);
        put(buf, x1, y, b.vertical_right, bs, 1);
    }
    put(buf, x0, y0, b.top_left, bs, 1);
    put(buf, x1, y0, b.top_right, bs, 1);
    put(buf, x0, y1, b.bottom_left, bs, 1);
    put(buf, x1, y1, b.bottom_right, bs, 1);
    let words = |spans: Vec<Span<'static>>| {
        let mut v = vec![Span::styled(" ", fill)];
        v.extend(spans.into_iter().map(|s| {
            let st = fill.patch(s.style);
            Span::styled(s.content, if bold { st.add_modifier(Modifier::BOLD) } else { st })
        }));
        v.push(Span::styled(" ", fill));
        Line::from(v)
    };
    let room = r.width.saturating_sub(4);
    for (y, left, right) in [(y0, e.title, e.right), (y1, e.foot_left, e.foot)] {
        let mut left_max = room;
        if !right.is_empty() {
            let line = words(right);
            let w = line.width() as u16;
            if w + if left.is_empty() { 0 } else { 8 } <= room {
                let x = x1 - 1 - w;
                put_line(buf, x, y, &line, w);
                left_max = x.saturating_sub(x0 + 3);
            }
        }
        if !left.is_empty() && left_max > 2 {
            put_line(buf, x0 + 2, y, &words(left), left_max);
        }
    }
}

/// A rule across a pane at row `y`, meeting its frame.
pub fn rule(buf: &mut Buffer, r: Rect, y: u16, app: &App, style: Style) {
    if r.width < 2 {
        return;
    }
    for x in r.x + 1..r.right() - 1 {
        put(buf, x, y, app.icons.hline, style, 1);
    }
    put(buf, r.x, y, app.icons.tee_left, style, 1);
    put(buf, r.right() - 1, y, app.icons.tee_right, style, 1);
}

/// A floating panel (overlays, popups): framed and filled, its title in the top edge. The inside,
/// a cell in from the sides.
pub fn panel(buf: &mut Buffer, r: Rect, title: &str, app: &App, accent: bool) -> Rect {
    let t = &app.theme;
    let fill = t.panel();
    clear(buf, r, fill);
    let title = if title.is_empty() { vec![] } else { vec![Span::styled(title.to_string(), if accent { t.accent() } else { t.strong() })] };
    frame(buf, r, app, t.frame(accent), fill, accent, Edges::titled(title));
    Rect::new(r.x + 2, r.y + 1, r.width.saturating_sub(4), r.height.saturating_sub(2))
}

pub fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

/// The panes' places, frames and all: sidebar, list, detail (each when shown), side by side.
pub struct Panes {
    pub side: Option<Rect>,
    pub list: Option<Rect>,
    pub detail: Option<Rect>,
}

pub fn panes(app: &App, inner: Rect) -> Panes {
    let shown = app.panes();
    let mut p = Panes { side: None, list: None, detail: None };
    if app.mode() == Mode::Narrow {
        match shown[0] {
            Pane::Sidebar => p.side = Some(inner),
            Pane::List => p.list = Some(inner),
            Pane::Detail => p.detail = Some(inner),
        }
        return p;
    }
    let mut x = inner.x;
    let mut w = inner.width;
    if shown.contains(&Pane::Sidebar) {
        let sw = SIDEBAR_W + 2;
        p.side = Some(Rect::new(x, inner.y, sw, inner.height));
        x += sw;
        w = w.saturating_sub(sw);
    }
    if shown.contains(&Pane::Detail) {
        let list_w = if app.view == View::Tasks { (w * 2 / 5).clamp(32, 58) } else { (w * 9 / 20).clamp(36, 66) };
        let list_w = list_w.min(w.saturating_sub(32));
        p.list = Some(Rect::new(x, inner.y, list_w, inner.height));
        p.detail = Some(Rect::new(x + list_w, inner.y, w.saturating_sub(list_w), inner.height));
    } else {
        p.list = Some(Rect::new(x, inner.y, w, inner.height));
    }
    p
}

pub fn draw(f: &mut Frame, app: &App) {
    let t0 = Instant::now();
    let area = f.area();
    let cursor = {
        let buf = f.buffer_mut();
        draw_all(buf, area, app)
    };
    if let Some((x, y)) = cursor {
        f.set_cursor_position((x, y));
    }
    let mut fb = app.fb.borrow_mut();
    let us = t0.elapsed().as_micros() as u64;
    fb.frame_us = us;
    fb.frame_max_us = fb.frame_max_us.max(us);
    fb.frames += 1;
}

pub fn draw_all(buf: &mut Buffer, area: Rect, app: &App) -> Option<(u16, u16)> {
    let t = &app.theme;
    {
        let mut fb = app.fb.borrow_mut();
        fb.second_tick = false;
        fb.hits.clear();
    }
    if app.paint_bg {
        buf.set_style(area, Style::new().bg(t.bg()));
    }
    if area.width < 40 || area.height < 10 {
        let msg = K::TooSmall.get();
        let r = centered(area, width(msg) as u16, 1);
        put(buf, r.x, r.y, msg, t.warn(), r.width);
        return None;
    }
    header(buf, Rect::new(area.x, area.y, area.width, 1), app);
    let typing = footer(buf, Rect::new(area.x, area.bottom() - 1, area.width, 1), app);
    let mut cursor = if app.on_board() { board::draw(buf, area, app) } else { chat(buf, area, app) };
    if app.on_board() {
        cursor = cursor.or(typing);
    }
    toasts(buf, Rect::new(area.x, area.y + 1, area.width, area.height - 2), app);
    if app.debug {
        overlay::debug(buf, area, app);
    }
    if app.overlay.is_some() {
        cursor = overlay::draw(buf, area, app);
    }
    if app.icons.set == IconSet::Ascii {
        asciify(buf, area);
    }
    cursor
}

/// The chat layout: sidebar, list and thread, as many as fit, each in its frame.
fn chat(buf: &mut Buffer, area: Rect, app: &App) -> Option<(u16, u16)> {
    let inner = Rect::new(area.x, area.y + 1, area.width, area.height - 2);
    let p = panes(app, inner);
    let mut cursor = None;
    if let Some(r) = p.side {
        side::draw(buf, r, app);
    }
    if let Some(r) = p.list {
        cursor = list::draw(buf, r, app).or(cursor);
    }
    if let Some(r) = p.detail {
        app.hit(r, Hit::Detail);
        cursor = detail::draw(buf, r, app, false, vec![]).or(cursor);
    }
    cursor
}

pub fn live_label(app: &App) -> (String, Style) {
    let t = &app.theme;
    let i = &app.icons;
    match &app.live {
        LiveState::Live => (format!("{} {}", i.live, K::Live.get()), t.good()),
        LiveState::Connecting => (format!("{} {}", i.retry, K::Connecting.get()), t.muted()),
        LiveState::Retrying { in_ms, .. } => (format!("{} {} {}s", i.retry, K::Retrying.get(), in_ms.div_ceil(1000)), t.warn()),
        LiveState::Offline(_) => (format!("{} {}", i.off, K::Offline.get()), t.bad()),
    }
}

/// The top bar: board, tabs, live state, who I am, hints. When it doesn't fit, pieces go in this
/// order: the hints, the backend kind, the team, "as julian" (to @julian), the board's name, the
/// other tabs' names (to their numbers), the live state's word (to its dot), then who I am. The
/// read-only mark and the unread-mentions count on the chat tab always stay.
fn header(buf: &mut Buffer, r: Rect, app: &App) {
    for level in 0..=9u8 {
        let (left, tabs, right) = header_parts(app, level);
        let lw = line_width(&left) as u16;
        let rw: u16 = right.iter().map(|(s, _, _)| width(s) as u16 + 2).sum::<u16>() + 1;
        if lw + rw < r.width || level == 9 {
            let end = put_line(buf, r.x, r.y, &Line::from(left.clone()), r.width);
            let mut x = r.x;
            for (span, tab) in left.iter().zip(tabs) {
                let w = (width(&span.content) as u16).min(end.saturating_sub(x));
                if let Some(k) = tab {
                    app.hit(Rect::new(x, r.y, w, 1), Hit::Tab(k));
                }
                x += w;
            }
            let mut x = r.right().saturating_sub(1);
            for (s, st, hit) in right.iter().rev() {
                if x < end + width(s) as u16 + 1 {
                    break;
                }
                let start = put_right(buf, x, r.y, s, *st);
                if let Some(h) = hit {
                    app.hit(Rect::new(start, r.y, x - start, 1), h.clone());
                }
                x = start.saturating_sub(2);
            }
            return;
        }
    }
}

/// The header's pieces at a level of shortening: the left side's spans (and the tab each one
/// is, if it is one), and the right side's.
pub fn header_parts(app: &App, level: u8) -> (Vec<Span<'static>>, Vec<Option<usize>>, Vec<(String, Style, Option<Hit>)>) {
    let t = &app.theme;
    let i = &app.icons;
    let kind = match app.caps.kind {
        BackendKind::Demo => K::BackendDemo,
        BackendKind::Official => K::BackendOfficial,
        BackendKind::Custom => K::BackendCustom,
    };
    let mut left = vec![Span::styled(format!(" {} ", i.logo), t.strong())];
    if level < 6 {
        if level < 4 {
            left.push(Span::styled(app.info.team.clone(), t.muted()));
            left.push(Span::styled("/", t.dim()));
        }
        left.push(Span::styled(app.info.board.clone(), t.strong()));
        if level < 3 {
            left.push(Span::styled(format!(" {} ", i.dot), t.dim()));
            left.push(Span::styled(kind.get(), t.muted()));
        }
    }
    left.push(Span::raw("  "));
    let mut tabs: Vec<Option<usize>> = vec![None; left.len()];
    let mentions = app.store.mention_count().saturating_sub(app.mentions_seen);
    for k in 0..=app.views.len() {
        let cur = k == app.tab;
        let name = app.views.get(k).map_or_else(|| K::ChatTab.get().to_string(), |v| v.title());
        let label = if cur || level < 7 { format!(" {} {name} ", k + 1) } else { format!(" {} ", k + 1) };
        left.push(Span::styled(label, if cur { t.on_accent() } else { t.muted() }));
        tabs.push(Some(k));
        if k == app.views.len() && mentions > 0 {
            left.push(Span::styled(format!("{}{mentions}", i.mention), t.warn().add_modifier(Modifier::BOLD)));
            tabs.push(Some(k));
        }
    }
    if !app.on_board() && app.mode() == Mode::Narrow && level < 6 {
        let crumb = match &app.view {
            View::Channel(c) => format!("# {c}"),
            View::Activity => K::Activity.get().to_string(),
            View::Mentions => K::Mentions.get().to_string(),
            View::Tasks => K::TaskList.get().to_string(),
        };
        left.push(Span::styled(format!(" {} ", i.chevron), t.dim()));
        left.push(Span::styled(crumb, t.text()));
        tabs.extend([None, None]);
    }
    let mut right: Vec<(String, Style, Option<Hit>)> = Vec::new();
    if app.readonly {
        right.push((K::ReadonlyMark.get().to_string(), t.warn().add_modifier(Modifier::BOLD), None));
    }
    let (live, live_style) = live_label(app);
    let live = if level >= 8 { live.split(' ').next().unwrap_or_default().to_string() } else { live };
    right.push((live, live_style, None));
    let who = app.store.me().map(|m| m.handle.clone()).unwrap_or_default();
    if !who.is_empty() && level < 9 {
        let s = if app.store.me().is_some_and(|m| m.profile.is_some()) { t.agent() } else { t.muted() };
        right.push((if level < 5 { K::AsWho.fill(&who) } else { format!("@{who}") }, s, None));
    }
    if level < 1 {
        right.push((K::CommandsHint.get().to_string(), t.dim(), Some(Hit::Key(Action::Palette))));
    }
    if level < 2 {
        right.push((K::HelpHint.get().to_string(), t.dim(), Some(Hit::Key(Action::Help))));
    }
    (left, tabs, right)
}

/// Where the keys go now, as the footer's chip says it: the board, a card, the chat, typing, a
/// filter, a menu.
fn mode_chip(app: &App) -> (&'static str, Style) {
    let t = &app.theme;
    if app.overlay.is_some() {
        (K::ModeMenu.get(), t.on(t.muted()))
    } else if app.composer.is_some() {
        (K::ModeInsert.get(), t.on(t.warn()))
    } else if app.filter_input.is_some() {
        (K::ModeFilter.get(), t.on(t.good()))
    } else if !app.on_board() {
        (K::ModeChat.get(), t.on(t.teal()))
    } else if app.pane == Pane::Detail {
        (K::ModeCard.get(), t.on(t.agent()))
    } else {
        (K::ModeBoard.get(), t.on_accent())
    }
}

/// The bottom bar: the mode, what's here (counts, the filter, what failed), and the keys that
/// matter on the right (clickable). Hints go whole, least useful first; the left side gets
/// shorter, then goes, before the first three hints do. Where a board filter is being typed, the
/// cursor.
fn footer(buf: &mut Buffer, r: Rect, app: &App) -> Option<(u16, u16)> {
    let t = &app.theme;
    let raise = Style::new();
    let (mode, mstyle) = mode_chip(app);
    let x0 = put(buf, r.x, r.y, &format!(" {mode} "), mstyle, r.width) + 1;
    let hints = hints(app);
    let hint_w = |h: &(String, &str, Option<Action>)| width(&h.0) + width(h.1) + 3;
    let fit = |room: usize| {
        let mut used = 0;
        hints.iter().take_while(|h| {
            used += hint_w(h);
            used <= room
        })
        .count()
    };
    let room = r.right().saturating_sub(x0) as usize;
    let mut cursor = None;
    let typing = app.on_board().then_some(app.filter_input.as_ref()).flatten();
    let lw = if let Some(i) = typing {
        let s = format!("/ {}", i.text);
        let w = (width(&s) as u16 + 1).min(r.right().saturating_sub(x0 + 1));
        put(buf, x0, r.y, &s, t.accent().patch(raise), w);
        cursor = Some(((x0 + 2 + width(&i.text[..i.cursor]) as u16).min(r.right().saturating_sub(1)), r.y));
        w as usize
    } else {
        let lefts: Vec<Vec<Span<'static>>> = if app.on_board() {
            board::status(app)
        } else {
            let st = app.store.stats();
            let dot = Span::styled(format!(" {} ", app.icons.dot), t.dim().patch(raise));
            let msgs = Span::styled(format!("{} {}", fmt::count(st.messages), K::DebugMessages.get()), t.muted().patch(raise));
            let threads = Span::styled(K::ThreadsCount.count(fmt::count(st.threads)), t.muted().patch(raise));
            vec![vec![msgs.clone(), dot, threads], vec![Span::styled(fmt::count(st.messages), t.muted().patch(raise))], vec![]]
        };
        let want = hints.len().min(3);
        let n = lefts.len();
        let left = lefts.into_iter().enumerate().find(|(k, l)| *k + 1 == n || fit(room.saturating_sub(line_width(l) + 2)) >= want).map(|(_, l)| l).unwrap_or_default();
        put_line(buf, x0, r.y, &Line::from(left), r.right().saturating_sub(x0)).saturating_sub(x0) as usize
    };
    let shown = fit(room.saturating_sub(lw + 2));
    let mut x = r.right().saturating_sub(1);
    for (k, label, act) in hints.into_iter().take(shown).collect::<Vec<_>>().into_iter().rev() {
        let start = put_right(buf, x, r.y, label, t.muted());
        let start = put_right(buf, start.saturating_sub(1), r.y, &k, t.accent().add_modifier(Modifier::BOLD));
        if let Some(a) = act {
            app.hit(Rect::new(start, r.y, x - start, 1), Hit::Key(a));
        }
        x = start.saturating_sub(2);
    }
    cursor
}

/// The keys that matter where the focus is, most useful first; the action, where a click can
/// do it.
fn hints(app: &App) -> Vec<(String, &'static str, Option<Action>)> {
    let h = |k: &str, v: K| (k.to_string(), v.get(), None);
    let a = |k: &str, v: K, act: Action| (k.to_string(), v.get(), Some(act));
    if app.overlay.is_some() {
        return vec![h("↑↓", K::HintMove), h("Enter", K::HintOpen), a("Esc", K::HintBack, Action::Back)];
    }
    // The composer's own frame says how to send; here go the things it doesn't.
    if let Some(c) = &app.composer {
        if c.comp.is_some() {
            return vec![h("↑↓", K::HintPick), h("Tab", K::HintComplete), h("Esc", K::HintCancel)];
        }
        let mut v = vec![h("@", K::HintMention), h(":", K::HintEmojiCode)];
        if c.input.is_empty() && !matches!(c.mode, crate::app::ComposeMode::Edit { .. } | crate::app::ComposeMode::New { .. }) {
            v.push(h("↑", K::HintEditLast));
        }
        return v;
    }
    if app.filter_input.is_some() {
        return vec![h("Enter", K::HintOpen), h("Esc", K::HintCancel), h("@me", K::HintMine)];
    }
    if app.on_board() {
        return match app.pane {
            Pane::Detail => vec![h("j/k", K::HintMove), a("r", K::HintReply, Action::Reply), a("a", K::HintReact, Action::React), a("Space", K::HintActions, Action::Menu), a("Esc", K::HintBoard, Action::Back)],
            _ => vec![
                h("h/l", K::HintColumn),
                h("j/k", K::HintCard),
                a("Enter", K::HintDetail, Action::Open),
                h("H/L", K::HintMoveCard),
                a("n", K::HintNewCard, Action::NewThread),
                a("Space", K::HintActions, Action::Menu),
                a("m", K::HintMoveTo, Action::MoveTo),
                a("/", K::HintFilter, Action::Filter),
                h("1-9", K::HintTabs),
            ],
        };
    }
    let _ = keymap::BINDINGS;
    match app.pane {
        Pane::Sidebar => vec![h("j/k", K::HintMove), a("Enter", K::HintOpen, Action::Open), h("1-9", K::HintTabs), a(":", K::PaletteTitle, Action::Palette)],
        Pane::List => vec![
            h("j/k", K::HintMove),
            a("Enter", K::HintOpen, Action::Open),
            a("r", K::HintReply, Action::Reply),
            a("n", K::HintNew, Action::NewThread),
            a("a", K::HintReact, Action::React),
            a("#", K::HintLabels, Action::Labels),
            a("/", K::HintFilter, Action::Filter),
            a("Space", K::HintActions, Action::Menu),
        ],
        Pane::Detail => vec![h("j/k", K::HintMove), a("r", K::HintReply, Action::Reply), a("a", K::HintReact, Action::React), a("#", K::HintLabels, Action::Labels), a("Space", K::HintActions, Action::Menu), a("Esc", K::HintBack, Action::Back)],
    }
}

/// Notices at the bottom right, each a line in a frame of its color: as wide as fits (at most
/// 60), as many as the height allows. A click dismisses one.
fn toasts(buf: &mut Buffer, area: Rect, app: &App) {
    let t = &app.theme;
    let max_w = 60.min(area.width.saturating_sub(4));
    let max_n = (area.height / 8).max(1) as usize;
    let mut y = area.bottom();
    for (k, toast) in app.toasts.iter().enumerate().rev().take(max_n) {
        let (icon, style) = match toast.kind {
            ToastKind::Ok => ("✓", t.good()),
            ToastKind::Error => ("✗", t.bad()),
            ToastKind::Mention => (app.icons.mention, t.warn()),
            ToastKind::Info => (app.icons.live, t.accent()),
        };
        let text = truncate(&toast.text, max_w.saturating_sub(7) as usize);
        let w = (width(&text) as u16 + 7).min(max_w);
        if y < area.y + 3 || w + 2 > area.width {
            break;
        }
        y -= 3;
        let r = Rect::new(area.right().saturating_sub(w + 1), y, w, 3);
        clear(buf, r, t.panel());
        frame(buf, r, app, style, t.panel(), false, Edges::default());
        let x = put(buf, r.x + 2, y + 1, icon, style.patch(t.panel()), 2);
        put(buf, x + 1, y + 1, &text, t.text().patch(t.panel()), r.right().saturating_sub(x + 3));
        app.hit(r, Hit::Toast(k));
    }
}

/// Characters a terminal might draw two cells wide (East Asian Ambiguous), as ASCII.
fn asciify(buf: &mut Buffer, area: Rect) {
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let Some(cell) = buf.cell_mut((x, y)) else { continue };
            let rep = match cell.symbol() {
                "·" | "…" => ".",
                "─" | "━" | "┄" => "-",
                "│" | "┃" | "▎" | "▌" => "|",
                "╭" | "╮" | "╰" | "╯" | "┌" | "┐" | "└" | "┘" | "├" | "┤" | "┬" | "┴" | "┼" | "┏" | "┓" | "┗" | "┛" => "+",
                "●" | "◆" | "◇" | "◉" | "•" => "*",
                "◦" => "o",
                "○" | "◌" => "o",
                "▲" | "↑" => "^",
                "▸" | "›" | "→" | "↳" | "↪" | "↗" => ">",
                "▾" | "↓" => "v",
                "←" | "‹" => "<",
                "∅" => "-",
                "✓" => "+",
                "✗" => "x",
                "◐" | "◎" | "⎘" => "@",
                "⊘" => "!",
                "⊖" => "-",
                "⇄" => "=",
                "✎" => "e",
                "◷" => "s",
                "▦" => "#",
                "“" | "”" => "\"",
                "‘" | "’" => "'",
                _ => continue,
            };
            cell.set_symbol(rep);
        }
    }
}
