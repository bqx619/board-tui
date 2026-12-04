//! The board on screen: every column a pane, its name, count and scroll marks in its frame, the one
//! with the selection framed in the accent; cards inside, three rows each, a faint rule between
//! them, the selected one filled. Columns scroll sideways and each column scrolls on its own; the
//! open card is a pane beside the board, or over it when there's no room. Only the cards on screen
//! are laid out. What's where is left behind for the mouse.

use super::{clear, detail, line_width, parts, put, put_line, put_right, Edges};
use crate::app::board::{act_key, act_name, tone, BoardPos, ColKind, Column, Columns, Geom, Group, Tone, COL_MAX_W};
use crate::app::{App, ComposeMode, Hit, Pane};
use crate::fmt;
use crate::i18n::K;
use crate::text::{truncate, width};
use board_client::model::{MessageView, TaskState};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

pub fn draw(buf: &mut Buffer, _area: Rect, app: &App) -> Option<(u16, u16)> {
    let cols = app.columns();
    let g = app.geom(cols.cols.len());
    let new_card = app.composer.as_ref().filter(|c| matches!(c.mode, ComposeMode::New { .. }));
    if g.full {
        app.hit(g.inner, Hit::Detail);
        let mut cursor = full_detail(buf, g.inner, app, &cols);
        if let Some(c) = new_card {
            cursor = bottom_composer(buf, g.inner, app, c);
        }
        return cursor;
    }
    let left = scroll_x(app, &g, cols.cols.len());
    columns(buf, &g, app, &cols, left);
    if let Some(p) = g.panel {
        app.hit(p, Hit::Detail);
        return panel(buf, p, app);
    }
    new_card.and_then(|c| bottom_composer(buf, g.board, app, c))
}

/// The first column on screen: moved only when the selected one would be off it.
fn scroll_x(app: &App, g: &Geom, n: usize) -> usize {
    let p = app.bpos();
    let mut fb = app.fb.borrow_mut();
    let left = fb.board_left.entry(app.tab).or_insert(0);
    if g.single {
        *left = p.col;
    } else {
        if p.col < *left {
            *left = p.col;
        }
        if p.col >= *left + g.vis {
            *left = p.col + 1 - g.vis;
        }
        *left = (*left).min(n.saturating_sub(g.vis));
    }
    *left
}

fn load_error(app: &App) -> Option<&'static str> {
    let v = app.board_view()?;
    match &v.group {
        Group::Task if app.failed.contains("tasks") => Some(K::LoadFailedTasks.get()),
        Group::Label(k) if app.failed.contains(&format!("labeled:{}:{k}", v.scope)) => Some(K::LoadFailed.get()),
        _ => None,
    }
}

/// The footer's account of the board, longest first: what failed or the filter, then the view
/// ("任务 · 按状态 · 全部频道 · 19 张 · 你持有 1"), shorter, shortest.
pub fn status(app: &App) -> Vec<Vec<Span<'static>>> {
    let t = &app.theme;
    let raise = Style::new();
    let dot = || Span::styled(format!(" {} ", app.icons.dot), t.dim().patch(raise));
    let mut lead: Vec<Span<'static>> = Vec::new();
    if let Some(e) = load_error(app) {
        lead.push(Span::styled(format!("✗ {e}"), t.bad().patch(raise)));
    }
    if let Some(f) = app.filter.get(&app.filter_slot()).filter(|f| !f.is_empty()) {
        if !lead.is_empty() {
            lead.push(dot());
        }
        lead.push(Span::styled(format!("/ {f}"), t.accent().patch(raise)));
    }
    let total = app.columns().total;
    let held = app.held_count();
    let counts = |long: bool| {
        let mut v = vec![Span::styled(if long { K::CardsCount.count(total) } else { total.to_string() }, t.muted().patch(raise))];
        if held > 0 {
            v.push(dot());
            v.push(Span::styled(if long { K::HeldCount.fill(held) } else { format!("◆{held}") }, t.warn().patch(raise)));
        }
        if app.readonly && long {
            v.push(dot());
            v.push(Span::styled(K::ReadonlyMark.get(), t.warn().patch(raise)));
        }
        v
    };
    let with = |mut rest: Vec<Span<'static>>| {
        let mut v = lead.clone();
        if !v.is_empty() && !rest.is_empty() {
            v.push(dot());
        }
        v.append(&mut rest);
        v
    };
    let mut full = Vec::new();
    if let Some(v) = app.board_view() {
        full.push(Span::styled(v.title(), t.strong().patch(raise)));
        full.push(dot());
        full.push(Span::styled(v.group_name(), t.muted().patch(raise)));
        full.push(dot());
        full.push(Span::styled(v.scope_name(), t.muted().patch(raise)));
        full.push(dot());
    }
    full.extend(counts(true));
    vec![with(full), with(counts(true)), with(counts(false)), with(vec![])]
}

/// A column's icon, name and color.
pub fn col_look(app: &App, k: &ColKind) -> (String, String, Style) {
    let t = &app.theme;
    match k {
        ColKind::State(s) => (app.icons.task(*s).to_string(), parts::state_name(*s).to_string(), t.task(*s)),
        ColKind::Value(v) => {
            let (icon, style) = match tone(v) {
                Tone::Todo => ("○", t.accent()),
                Tone::Doing => ("◐", t.warn()),
                Tone::Review => ("◎", t.agent()),
                Tone::Done => ("✓", t.good()),
                Tone::Blocked => ("⊘", t.pink()),
                Tone::Failed => ("✗", t.bad()),
                Tone::Other => ("•", t.muted()),
            };
            (icon.to_string(), v.clone(), style)
        }
        ColKind::Missing => ("∅".into(), app.col_title(k), t.dim()),
        ColKind::Channel(c) => ("#".into(), c.clone(), t.accent()),
    }
}

fn columns(buf: &mut Buffer, g: &Geom, app: &App, cols: &Columns, left: usize) {
    let t = &app.theme;
    if cols.cols.is_empty() {
        let msg = if app.me_loaded { K::NoColumns.get() } else { K::Loading.get() };
        let title = app.board_view().map(|v| vec![Span::styled(v.title(), t.text())]).unwrap_or_default();
        let inner = super::pane(buf, g.board, app, false, Edges::titled(title));
        put(buf, inner.x + 1, inner.y, msg, t.dim(), inner.width.saturating_sub(2));
        return;
    }
    let p = app.bpos();
    let focus = app.pane == Pane::List && app.composer.is_none();
    let n = cols.cols.len();
    if g.single {
        let e = switcher(app, cols, &p, g.board);
        column(buf, g, app, &cols.cols[p.col], p.col, g.board, &p, focus, e);
    } else {
        let end = (left + g.vis).min(n);
        // Columns that fill the board share what's left over: the last one takes it.
        let fills = g.board.width / g.vis as u16 <= COL_MAX_W;
        for (j, ci) in (left..end).enumerate() {
            let x = g.board.x + j as u16 * g.col_w;
            let w = if fills && ci + 1 == end { g.board.right().saturating_sub(x) } else { g.col_w };
            let r = Rect::new(x, g.board.y, w, g.board.height);
            let more = (if j == 0 { left } else { 0 }, if ci + 1 == end { n - end } else { 0 });
            let e = edges(app, &cols.cols[ci], ci == p.col, more, g);
            app.hit(Rect::new(r.x, r.y, r.width, 1), Hit::Head(ci));
            column(buf, g, app, &cols.cols[ci], ci, r, &p, focus, e);
        }
    }
    if cols.total == 0 && app.filter_text().is_some() {
        let msg = K::NoMatchClear.get();
        let w = width(msg) as u16;
        let x = g.board.x + g.board.width.saturating_sub(w) / 2;
        let y = g.cards.y + g.cards.height / 3;
        clear(buf, Rect::new(x.saturating_sub(2), y, w + 4, 1), t.text());
        put(buf, x, y, msg, t.muted(), w);
    }
}

/// The first card a column shows: moved only to keep the selection on screen.
fn column_top(app: &App, g: &Geom, col: &Column, here: bool, p: &BoardPos) -> usize {
    let n = col.cards.len();
    let mut fb = app.fb.borrow_mut();
    let top = fb.board_top.entry((app.tab, col.key())).or_insert(0);
    if here {
        if p.idx < *top {
            *top = p.idx;
        }
        if p.idx >= *top + g.per {
            *top = p.idx + 1 - g.per;
        }
    }
    *top = (*top).min(n.saturating_sub(g.per));
    *top
}

/// What a column's frame says: its icon, name and count on top, cards hidden above at the right;
/// at the bottom, where the selection is in the column it's in, or how many are hidden below.
/// Columns off screen are counted at the board's ends.
fn edges(app: &App, c: &Column, here: bool, (off_left, off_right): (usize, usize), g: &Geom) -> Edges {
    let t = &app.theme;
    let (icon, name, style) = col_look(app, &c.kind);
    let title = vec![Span::styled(format!("{icon} "), style), Span::styled(name, style), Span::styled(format!(" {}", c.count()), t.muted())];
    let p = app.bpos();
    let top = column_top(app, g, c, here, &p);
    let below = c.cards.len().saturating_sub(top + g.per);
    let mut right = Vec::new();
    if top > 0 {
        right.push(Span::styled(format!("↑{top}"), t.dim()));
    }
    if off_right > 0 {
        if !right.is_empty() {
            right.push(Span::raw(" "));
        }
        right.push(Span::styled(format!("{off_right} ›"), t.accent()));
    }
    let foot = if here && !c.cards.is_empty() {
        let mut v = vec![Span::styled(format!("{}/{}", p.idx + 1, c.cards.len()), t.muted())];
        if below > 0 {
            v.push(Span::styled(" ↓", t.dim()));
        }
        v
    } else if below > 0 {
        vec![Span::styled(format!("↓{below}"), t.dim())]
    } else {
        vec![]
    };
    let foot_left = if off_left > 0 { vec![Span::styled(format!("‹ {off_left}"), t.accent())] } else { vec![] };
    Edges { title, right, foot_left, foot }
}

/// One column at a time: its frame names it, its neighbours by icon and count, and says where it
/// is. The neighbours are clickable.
fn switcher(app: &App, cols: &Columns, p: &BoardPos, r: Rect) -> Edges {
    let t = &app.theme;
    let n = cols.cols.len();
    let small = |c: &Column| {
        let (icon, _, style) = col_look(app, &c.kind);
        Span::styled(format!("{icon} {}", c.count()), style)
    };
    let mut pieces: Vec<(Vec<Span<'static>>, Option<usize>)> = Vec::new();
    if p.col > 0 {
        pieces.push((vec![Span::styled("‹ ", t.accent()), small(&cols.cols[p.col - 1])], Some(p.col - 1)));
        pieces.push((vec![Span::raw("  ")], None));
    }
    let cur = &cols.cols[p.col];
    let (icon, name, style) = col_look(app, &cur.kind);
    pieces.push((vec![Span::styled(format!("{icon} {name}"), style.add_modifier(Modifier::BOLD)), Span::styled(format!(" {}", cur.count()), t.muted())], Some(p.col)));
    if p.col + 1 < n {
        pieces.push((vec![Span::raw("  ")], None));
        pieces.push((vec![small(&cols.cols[p.col + 1]), Span::styled(" ›", t.accent())], Some(p.col + 1)));
    }
    // The title starts three cells in: the corner, a dash, a space.
    let mut x = r.x + 3;
    let mut title = Vec::new();
    for (spans, hit) in pieces {
        let w = spans.iter().map(|s| width(&s.content) as u16).sum::<u16>();
        if let Some(ci) = hit {
            let w = w.min(r.right().saturating_sub(x + 2));
            app.hit(Rect::new(x, r.y, w, 1), Hit::Head(ci));
        }
        x += w;
        title.extend(spans);
    }
    Edges { title, right: vec![Span::styled(format!("{}/{n}", p.col + 1), t.dim())], ..Edges::default() }
}

/// A column: its frame, then its cards on screen, a faint rule after each but the last.
#[allow(clippy::too_many_arguments)]
fn column(buf: &mut Buffer, g: &Geom, app: &App, col: &Column, ci: usize, r: Rect, p: &BoardPos, focus: bool, e: Edges) {
    let t = &app.theme;
    let here = ci == p.col;
    let inner = super::pane(buf, r, app, here && focus, e);
    let n = col.cards.len();
    let top = column_top(app, g, col, here, p);
    if n == 0 {
        empty(buf, inner, app, col);
        return;
    }
    let end = (top + g.per).min(n);
    let rows = if g.card_h == 1 { 1 } else { 3 };
    // Off the task board, a card that's a task says its state by its title.
    let marks = !matches!(app.board_view().map(|v| &v.group), Some(Group::Task));
    for (j, id) in col.cards[top..end].iter().enumerate() {
        let y = g.cards.y + (j as u16) * g.card_h;
        if y >= inner.bottom() {
            break;
        }
        let cr = Rect::new(inner.x, y, inner.width, rows.min(inner.bottom() - y));
        let selected = here && top + j == p.idx;
        app.hit(cr, Hit::Card { col: ci, idx: top + j });
        if rows == 1 {
            compact_card(buf, cr, app, id, selected, focus);
        } else {
            card(buf, cr, app, id, selected, focus, marks);
            let ry = y + rows;
            if top + j + 1 < end && ry < inner.bottom() && inner.width > 2 {
                let w = inner.width - 2;
                put(buf, inner.x + 1, ry, &app.icons.dash.repeat(w as usize), t.rule(), w);
            }
        }
    }
}

/// An empty column: still loading, or where n puts a new card.
fn empty(buf: &mut Buffer, r: Rect, app: &App, col: &Column) {
    let t = &app.theme;
    let loading = !app.me_loaded
        || match &col.kind {
            ColKind::Channel(c) => app.store.channel(c).is_none_or(|x| !x.loaded),
            _ => app.board_view().is_some_and(|v| matches!(&v.group, Group::Label(k) if app.loading.contains(&format!("labeled:{}:{k}", v.scope)))),
        };
    let creatable = match &col.kind {
        ColKind::State(s) => *s == TaskState::Ready,
        ColKind::Missing => false,
        _ => true,
    };
    let msg = if loading {
        K::Loading.get().to_string()
    } else if creatable && !app.readonly && app.filter_text().is_none() {
        format!("+ {}", K::NewHere.get())
    } else {
        return;
    };
    put(buf, r.x + 1, r.y, &msg, t.dim(), r.width.saturating_sub(2));
}

/// A card: its title (two rows when there's nothing for the second), where it is and its labels,
/// who and when. The selected one is filled; one the feed just changed glows for a moment.
fn card(buf: &mut Buffer, r: Rect, app: &App, id: &str, selected: bool, focus: bool, mark_state: bool) {
    let t = &app.theme;
    let i = &app.icons;
    let Some(m) = app.store.msg(id) else { return };
    let v = &m.view;
    if r.width < 6 || r.height == 0 {
        return;
    }
    let flash = app.flash.get(id).is_some_and(|u| *u > app.now);
    let working = app.working.contains(id);
    if selected {
        buf.set_style(r, if focus { t.selected() } else { t.selected_dim() });
    } else if flash {
        buf.set_style(r, t.raise());
    }
    let x = r.x + 1;
    let tw = r.width.saturating_sub(2);
    let state = v.task.as_ref().map(|tk| tk.state_now(app.now));
    let style = if working || v.deleted {
        t.dim()
    } else if state == Some(TaskState::Canceled) {
        t.task(TaskState::Canceled)
    } else if selected {
        t.strong()
    } else {
        t.text().add_modifier(Modifier::BOLD)
    };
    // The task's state before the title (where the column doesn't say it), and a mark at the
    // right: a write on its way, or news since I looked.
    let mut tx = x;
    if let Some(s) = state.filter(|_| mark_state) {
        put(buf, x, r.y, i.task(s), t.task(s).remove_modifier(Modifier::CROSSED_OUT), 1);
        tx += 2;
    }
    let lead = tx - x;
    let mark = if working {
        Some((i.retry, t.muted()))
    } else if app.card_unread(id) {
        Some((i.unread, t.accent()))
    } else {
        None
    };
    let ttw = tw.saturating_sub(lead + if mark.is_some() { 2 } else { 0 });
    if let Some((g, s)) = mark {
        put(buf, x + tw - 1, r.y, g, s, 1);
    }
    // Nothing to say on the second row (a board of channels, no labels): the title takes it.
    let ctx = context(app, id, v, tw);
    let title = app.preview(id);
    if ctx.is_empty() && r.height > 1 && width(&title) > ttw as usize {
        let lines = crate::text::wrap_plain(&title, ttw as usize, style);
        for (k, l) in lines.iter().take(2).enumerate() {
            let mut s: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
            if k == 1 && lines.len() > 2 {
                s.push_str(crate::text::ellipsis());
            }
            let w = if k == 0 { ttw } else { tw.saturating_sub(lead) };
            put(buf, tx, r.y + k as u16, &truncate(&s, w as usize), style, w);
        }
    } else {
        put(buf, tx, r.y, &truncate(&title, ttw as usize), style, ttw);
        if r.height > 1 {
            put_line(buf, x, r.y + 1, &Line::from(ctx), tw);
        }
    }
    if r.height > 2 {
        bottom(buf, x, r.y + 2, tw, app, id, v);
    }
}

/// "#work p1 test": where it is (who wrote it, on a board of channels) and up to two labels.
fn context(app: &App, id: &str, v: &MessageView, w: u16) -> Vec<Span<'static>> {
    let t = &app.theme;
    let group = app.board_view().map(|b| b.group.clone());
    // On a board of channels the column says where; the author goes here when the bottom row
    // is taken by the task, else the labels have the row.
    let mut spans = match group {
        Some(Group::Channel) if !bottom_shows_author(app, id, v) => parts::author(app, v, false),
        Some(Group::Channel) => vec![],
        _ => vec![Span::styled(format!("#{}", v.channel), t.dim())],
    };
    let skip = match &group {
        Some(Group::Label(k)) => Some(k.clone()),
        _ => None,
    };
    let chips: Vec<(&String, &String)> = v.labels.iter().filter(|(k, _)| !k.starts_with("board.") && Some(*k) != skip.as_ref()).collect();
    let mut used = line_width(&spans);
    for (n, (k, val)) in chips.iter().enumerate() {
        let rest = chips.len() - n;
        let more = if rest > 1 { 4 } else { 0 };
        if n == 2 || used + 1 + width(val) + more > w as usize {
            spans.push(Span::styled(format!(" +{rest}"), t.dim()));
            break;
        }
        if !spans.is_empty() {
            spans.push(Span::raw(" "));
            used += 1;
        }
        used += width(val);
        spans.push(Span::styled((*val).clone(), label_style(app, k, val)));
    }
    spans
}

fn label_style(app: &App, k: &str, v: &str) -> Style {
    let t = &app.theme;
    match (k, v) {
        (_, "p0" | "critical" | "high" | "failed" | "open") => t.warn(),
        (_, "done" | "resolved" | "passed") => t.good(),
        _ => t.label_chip(),
    }
}

/// Whether the bottom row falls back to the author: no task, or nothing to say about it.
fn bottom_shows_author(app: &App, id: &str, v: &MessageView) -> bool {
    match v.task.as_ref().map(|tk| tk.state_now(app.now)) {
        None => true,
        Some(TaskState::Claimed) => false,
        Some(_) => parts::task(app, id, false).is_empty(),
    }
}

/// Who it's about on the left (holder, assignee, what it waits for, why it stopped, or its author);
/// on the right a lease's countdown, which never gets cut, or replies and when.
fn bottom(buf: &mut Buffer, x: u16, y: u16, w: u16, app: &App, id: &str, v: &MessageView) {
    let t = &app.theme;
    let task = v.task.as_ref();
    let state = task.map(|tk| tk.state_now(app.now));
    let mut rx = x + w;
    let lease = task.and_then(|tk| tk.lease_left_ms(app.now)).filter(|_| state == Some(TaskState::Claimed));
    if let Some(left) = lease {
        rx = put_right(buf, rx, y, &fmt::clock(left), t.warn().add_modifier(Modifier::BOLD)).saturating_sub(1);
        app.fb.borrow_mut().second_tick = true;
    } else {
        rx = put_right(buf, rx, y, &fmt::ago_short(app.now, app.activity_of(id)), t.dim()).saturating_sub(1);
        let n = app.store.reply_count(id);
        if n > 0 && rx > x + 12 {
            rx = put_right(buf, rx, y, &format!("{}{n}", app.icons.reply), t.muted()).saturating_sub(1);
        }
    }
    let left: Vec<Span<'static>> = match (task, state) {
        (Some(tk), Some(TaskState::Claimed)) => {
            if app.holds_claim(id) {
                vec![Span::styled(K::HeldByYou.get(), t.warn().add_modifier(Modifier::BOLD))]
            } else {
                match tk.claim.as_ref().map(|c| app.store.actor_or_fallback(&c.actor)) {
                    Some(a) => vec![Span::styled(format!("{} {}", app.icons.actor(a.kind), fmt::actor_label(&a).0), t.actor(a.kind))],
                    None => vec![],
                }
            }
        }
        (Some(_), Some(_)) => {
            let s = parts::task(app, id, false);
            if s.is_empty() { parts::author(app, v, false) } else { s }
        }
        _ => parts::author(app, v, false),
    };
    put_line(buf, x, y, &Line::from(left), rx.saturating_sub(x + 1));
}

/// A card in one row: the title, one value on the right; filled when selected.
fn compact_card(buf: &mut Buffer, r: Rect, app: &App, id: &str, selected: bool, focus: bool) {
    let t = &app.theme;
    let i = &app.icons;
    let Some(m) = app.store.msg(id) else { return };
    if selected {
        buf.set_style(r, if focus { t.selected() } else { t.selected_dim() });
    } else if app.flash.get(id).is_some_and(|u| *u > app.now) {
        buf.set_style(r, t.raise());
    }
    let mut x = r.x + 1;
    if app.card_unread(id) {
        put(buf, x, r.y, i.unread, t.accent(), 1);
        x += 2;
    }
    let task = m.view.task.as_ref();
    let lease = task.and_then(|tk| tk.lease_left_ms(app.now)).filter(|_| task.is_some_and(|tk| tk.state_now(app.now) == TaskState::Claimed));
    let rx = match lease {
        Some(left) => {
            app.fb.borrow_mut().second_tick = true;
            put_right(buf, r.right().saturating_sub(1), r.y, &fmt::clock(left), t.warn())
        }
        None => {
            let n = app.store.reply_count(id);
            let s = if n > 0 { format!("{}{n}", i.reply) } else { fmt::ago_short(app.now, app.activity_of(id)) };
            put_right(buf, r.right().saturating_sub(1), r.y, &s, t.dim())
        }
    };
    let tw = rx.saturating_sub(x + 1);
    let style = if app.working.contains(id) { t.dim() } else if selected { t.strong() } else { t.text() };
    put(buf, x, r.y, &truncate(&app.preview(id), tw as usize), style, tw);
}

/// The pane beside the board: the open card, or a new card's editor.
fn panel(buf: &mut Buffer, r: Rect, app: &App) -> Option<(u16, u16)> {
    if let Some(c) = app.composer.as_ref().filter(|c| matches!(c.mode, ComposeMode::New { .. })) {
        let h = detail::composer_height(c, r.width).max(5).min(r.height);
        return detail::draw_composer(buf, Rect::new(r.x, r.y, r.width, h), app, c);
    }
    detail::draw(buf, r, app, true, vec![])
}

/// The open card over the whole board: its frame says the way back first.
fn full_detail(buf: &mut Buffer, inner: Rect, app: &App, cols: &Columns) -> Option<(u16, u16)> {
    let t = &app.theme;
    let mut crumb = vec![Span::styled("‹ ", t.accent())];
    if let Some(v) = app.board_view() {
        crumb.push(Span::styled(v.title(), t.muted()));
    }
    if let Some(c) = cols.cols.get(app.bpos().col) {
        let (icon, name, style) = col_look(app, &c.kind);
        crumb.push(Span::styled(format!(" {} ", app.icons.chevron), t.dim()));
        crumb.push(Span::styled(format!("{icon} {name}"), style));
    }
    crumb.push(Span::styled(format!(" {} ", app.icons.chevron), t.dim()));
    let cursor = detail::draw(buf, inner, app, true, crumb);
    // The top edge leads back.
    app.hit(Rect::new(inner.x, inner.y, inner.width, 1), Hit::Back);
    cursor
}

fn bottom_composer(buf: &mut Buffer, area: Rect, app: &App, c: &crate::app::Composer) -> Option<(u16, u16)> {
    let h = detail::composer_height(c, area.width).min(area.height.saturating_sub(2)).max(3);
    let r = Rect::new(area.x, area.bottom().saturating_sub(h), area.width, h);
    detail::draw_composer(buf, r, app, c)
}

/// The open card's fixed fields under its title: state and who, when, labels and needs, and what
/// can be done (the keys). At most `max` lines, the most useful kept; how many it took.
pub fn fields(buf: &mut Buffer, r: Rect, app: &App, root: &str, max: u16) -> u16 {
    let t = &app.theme;
    let Some(m) = app.store.msg(root) else { return 0 };
    let v = &m.view;
    let dot = || Span::styled(format!(" {} ", app.icons.dot), t.dim());
    let key = |k: &str| Span::styled(format!("{k} "), t.dim());
    // 1: the state and who, and where.
    let mut l1: Vec<Span<'static>> = Vec::new();
    if v.task.is_some() {
        l1.extend(parts::task(app, root, true));
        l1.push(dot());
    }
    l1.push(Span::styled(format!("# {}", v.channel), t.accent()));
    // 2: who started it and who came last.
    let mut l2 = vec![key(K::FieldCreated.get())];
    l2.extend(parts::author(app, v, false));
    l2.push(Span::styled(format!(" {} {}", app.icons.dot, fmt::ago_long(app.now, m.created_ms)), t.dim()));
    if let Some(last) = app.store.last_reply(root) {
        l2.push(Span::raw("    "));
        l2.push(key(K::FieldLatest.get()));
        l2.extend(parts::author(app, &last.view, false));
        l2.push(Span::styled(format!(" {} {}", app.icons.dot, fmt::ago_long(app.now, last.created_ms)), t.dim()));
    }
    // 3: labels, and the tasks it needs.
    let mut l3: Vec<Span<'static>> = Vec::new();
    let labels = parts::labels(app, v);
    if !labels.is_empty() {
        l3.push(key(K::FieldLabels.get()));
        l3.extend(labels);
    }
    if let Some(tk) = &v.task
        && !tk.needs.is_empty()
    {
        if !l3.is_empty() {
            l3.push(Span::raw("    "));
        }
        l3.push(key(K::FieldNeeds.get()));
        for (k, n) in tk.needs.iter().enumerate() {
            if k > 0 {
                l3.push(Span::raw("  "));
            }
            match app.task_state(n) {
                Some(s) => {
                    l3.push(Span::styled(format!("{} ", app.icons.task(s)), t.task(s)));
                    l3.push(Span::styled(truncate(&app.preview(n), 20), t.muted()));
                }
                None => l3.push(Span::styled(format!("#{n}"), t.dim())),
            }
        }
    }
    // 4: what I can do now.
    let mut l4: Vec<Span<'static>> = Vec::new();
    if app.readonly {
        l4.push(Span::styled(K::ReadonlyMark.get(), t.warn()));
    } else {
        l4.push(key(K::FieldActions.get()));
        let mut act = |k: String, label: &str| {
            l4.push(Span::styled(k, t.accent().add_modifier(Modifier::BOLD)));
            l4.push(Span::styled(format!(" {label}  "), t.muted()));
        };
        for (a, ok) in app.task_acts(root) {
            if ok.is_ok() {
                act(act_key(a).to_string(), act_name(a));
            }
        }
        act("r".into(), K::HintReply.get());
        act("a".into(), K::HintReact.get());
        act("#".into(), K::HintLabels.get());
    }
    let mut lines: Vec<(u8, Vec<Span<'static>>)> = vec![(0, l1), (2, l2), (3, l3), (1, l4)];
    lines.retain(|(_, l)| !l.is_empty());
    // Keep the most useful when there's no room for all.
    let mut keep: Vec<u8> = lines.iter().map(|(p, _)| *p).collect();
    keep.sort_unstable();
    keep.truncate(max as usize);
    let mut y = r.y;
    for (p, l) in lines.into_iter().filter(|(p, _)| keep.contains(p)) {
        let _ = p;
        put_line(buf, r.x, y, &Line::from(l), r.width);
        y += 1;
    }
    y - r.y
}
