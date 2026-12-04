//! The open thread: its root, a divider, the replies; each message with its author, body, files,
//! labels and reactions. Bodies are laid out once per (id, version, width) and cached; only the
//! messages on screen are drawn. The composer sits at the bottom.

use super::parts;
use super::{centered, panel, pane, put, put_line, put_right, rule, title_style, Edges};
use crate::app::{App, CacheKey, ComposeMode, Composer, DItem, Hit, Pane};
use crate::fmt;
use crate::i18n::K;
use crate::text::markdown::{self, Ctx};
use crate::text::{truncate, width, wrap_plain};
use board_client::model::MessageView;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::rc::Rc;

const CACHE_MAX: usize = 6000;

/// A message's body lines at `w` cells: reply-to line, text, files, links, labels, reactions.
pub fn body(app: &App, m: &MessageView, w: u16, raw: bool) -> Rc<Vec<Line<'static>>> {
    let key = CacheKey { id: m.id.clone(), version: m.version, width: w, names: app.store.stats().actors, raw };
    if let Some(v) = app.fb.borrow().cache.get(&key) {
        return v.clone();
    }
    let t = &app.theme;
    let i = &app.icons;
    let mut lines: Vec<Line<'static>> = Vec::new();
    if let Some(to) = m.reply_to.as_deref().filter(|to| Some(*to) != m.re.as_deref()) {
        let who = app.store.msg(to).map(|r| fmt::actor_label(&app.store.author_of(&r.view)).0).unwrap_or_default();
        let text = format!("↪ {} {who}: {}", K::ReplyingTo.get(), app.preview(to));
        lines.push(Line::styled(truncate(&text, w as usize), t.dim()));
    }
    if m.deleted {
        lines.push(Line::styled(K::Deleted.get(), t.dim().add_modifier(Modifier::ITALIC)));
    } else {
        let h = |id: &str| app.handle_of(id);
        let ctx = Ctx { theme: t, icons: i, handle_of: &h, me: app.store.me_terms(), raw_blocks: raw };
        lines.extend(markdown::render(&m.text, w as usize, &ctx));
    }
    for a in &m.attachments {
        let s = format!("{} {} {} {}", i.attach, a.name, i.dot, fmt::bytes(a.size));
        lines.push(Line::styled(truncate(&s, w as usize), t.muted()));
    }
    for l in &m.links {
        lines.push(Line::styled(truncate(&format!("{} {}", i.link, l.url), w as usize), t.link()));
    }
    let labels = parts::labels(app, m);
    let reactions = parts::reactions(app, m);
    if !labels.is_empty() || !reactions.is_empty() {
        let mut v = labels;
        if !v.is_empty() && !reactions.is_empty() {
            v.push(Span::raw("   "));
        }
        v.extend(reactions);
        lines.push(Line::from(v));
    }
    let rc = Rc::new(lines);
    let mut fb = app.fb.borrow_mut();
    if fb.cache.len() > CACHE_MAX {
        fb.cache.clear();
    }
    fb.cache.insert(key, rc.clone());
    rc
}

/// What a thread item shows: its lines, and whether its last line is blank.
fn block(app: &App, item: &DItem, w: u16, raw: bool, is_root: bool, replies: usize) -> Vec<Line<'static>> {
    let t = &app.theme;
    let bw = w.saturating_sub(4);
    let mut out = Vec::new();
    match item {
        DItem::Msg(id) => {
            let Some(m) = app.store.msg(id) else { return out };
            let v = &m.view;
            let mut head = parts::author(app, v, true);
            head.extend(parts::badges(app, v));
            let time = fmt::ago_long(app.now, m.created_ms);
            let used = super::line_width(&head);
            let pad = (bw as usize).saturating_sub(used + width(&time));
            if pad >= 2 {
                head.push(Span::raw(" ".repeat(pad)));
                head.push(Span::styled(time, t.dim()));
            }
            out.push(Line::from(head));
            for l in body(app, v, bw, raw).iter() {
                let mut spans = vec![Span::raw("  ")];
                spans.extend(l.spans.iter().cloned());
                out.push(Line::from(spans).style(l.style));
            }
            if is_root && v.task.is_some() {
                let mut spans = vec![Span::raw("  ")];
                spans.extend(parts::task(app, id, true));
                out.push(Line::from(spans));
            }
            out.push(Line::default());
            if is_root {
                let label = if replies == 0 { K::NoReplies.get().to_string() } else { K::ThreadReplies.count(replies) };
                let lw = width(&label) + 2;
                let left = (bw as usize).saturating_sub(lw) / 2;
                let right = (bw as usize).saturating_sub(lw + left);
                let h = app.icons.hline;
                out.push(Line::styled(format!("{} {label} {}", h.repeat(left), h.repeat(right)), t.dim()));
                out.push(Line::default());
            }
        }
        DItem::Pending(local) => {
            let Some(p) = app.store.pending().iter().find(|p| p.local_id == *local) else { return out };
            let a = app.store.actor_or_fallback(&p.actor);
            let (name, _) = fmt::actor_label(&a);
            let label = K::Pending.get();
            let left = format!("{} {name}", app.icons.actor(a.kind));
            let pad = (bw as usize).saturating_sub(width(&left) + width(label));
            out.push(Line::from(vec![Span::styled(left, t.muted()), Span::raw(" ".repeat(pad)), Span::styled(label, t.dim())]));
            for l in wrap_plain(&p.text, bw as usize, t.dim()) {
                let mut spans = vec![Span::raw("  ")];
                spans.extend(l.spans);
                out.push(Line::from(spans));
            }
            out.push(Line::default());
        }
    }
    out
}

/// Lines a thread item takes, without building it.
fn height(app: &App, item: &DItem, w: u16, raw: bool, is_root: bool) -> usize {
    let bw = w.saturating_sub(4);
    match item {
        DItem::Msg(id) => {
            let Some(m) = app.store.msg(id) else { return 0 };
            let task = usize::from(is_root && m.view.task.is_some());
            1 + body(app, &m.view, bw, raw).len() + task + 1 + if is_root { 2 } else { 0 }
        }
        DItem::Pending(local) => {
            let text = app.store.pending().iter().find(|p| p.local_id == *local).map(|p| p.text.clone()).unwrap_or_default();
            1 + wrap_plain(&text, bw as usize, Style::new()).len() + 1
        }
    }
}

/// The open thread as a pane in `r`: its channel and title in the frame (after `crumb`, a way
/// back); with `fields`, the card's fixed fields under the top edge and a rule (the board). A
/// reply being written is a pane of its own under it.
pub fn draw(buf: &mut Buffer, r: Rect, app: &App, fields: bool, crumb: Vec<Span<'static>>) -> Option<(u16, u16)> {
    let t = &app.theme;
    let mut r = r;
    let mut cursor = None;
    if app.detail.is_some()
        && let Some(c) = app.composer.as_ref().filter(|c| !matches!(c.mode, ComposeMode::New { .. }))
    {
        let h = composer_height(c, r.width).min(r.height.saturating_sub(5)).max(3).min(r.height);
        cursor = draw_composer(buf, Rect::new(r.x, r.bottom() - h, r.width, h), app, c);
        r.height -= h;
    }
    let focused = app.pane == Pane::Detail && app.composer.is_none();
    let back = !crumb.is_empty();
    let right = if back { vec![Span::styled(format!("Esc {}", K::HintBoard.get()), t.dim())] } else { vec![] };
    let Some(d) = &app.detail else {
        let mut title = crumb;
        title.push(Span::styled(K::PaneThread.get(), title_style(app, focused)));
        let inner = pane(buf, r, app, focused, Edges { title, right, ..Edges::default() });
        let a = K::SelectThread.get();
        let b = K::PressReply.get();
        let c = centered(inner, width(a).max(width(b)) as u16, 2);
        put(buf, inner.x + (inner.width.saturating_sub(width(a) as u16)) / 2, c.y, a, t.dim(), inner.width);
        put(buf, inner.x + (inner.width.saturating_sub(width(b) as u16)) / 2, c.y + 1, b, t.dim(), inner.width);
        return cursor;
    };
    let root = app.store.msg(&d.root);
    let channel = root.map(|m| m.view.channel.clone()).unwrap_or_default();
    let replies = app.store.reply_count(&d.root) as usize;
    let mut title = crumb;
    title.push(Span::styled(format!("# {channel}"), t.muted()));
    title.push(Span::styled(format!(" {} ", app.icons.chevron), t.dim()));
    title.push(Span::styled(app.preview(&d.root), title_style(app, focused)));
    let inner = pane(buf, r, app, focused, Edges { title, right, ..Edges::default() });
    if inner.height == 0 || inner.width < 4 {
        return cursor;
    }
    let mut top = inner.y;
    if fields {
        let max = match inner.height {
            h if h >= 32 => 4,
            h if h >= 24 => 3,
            h if h >= 16 => 2,
            _ => 1,
        };
        top += super::board::fields(buf, Rect::new(inner.x + 1, inner.y, inner.width.saturating_sub(2), max), app, &d.root, max);
        if top > inner.y && inner.bottom() > top + 2 {
            rule(buf, r, top, app, t.frame(focused));
            top += 1;
        }
    }
    let body_r = Rect::new(inner.x, top, inner.width, inner.bottom().saturating_sub(top));
    if root.is_none() {
        put(buf, body_r.x + 2, body_r.y, K::Loading.get(), t.dim(), body_r.width.saturating_sub(2));
        return cursor;
    }
    let items = app.detail_items(&d.root);
    let w = body_r.width;
    let spans: Vec<(usize, usize)> = {
        let mut at = 0;
        items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let h = height(app, it, w, d.raw, i == 0);
                let s = (at, h);
                at += h;
                s
            })
            .collect()
    };
    let total = spans.last().map_or(0, |(s, h)| s + h);
    let view_h = body_r.height as usize;
    let mut scroll = app.fb.borrow().detail_scroll;
    if d.reveal
        && let Some(&(s, h)) = spans.get(d.sel) {
            if s < scroll {
                scroll = s;
            } else if s + h > scroll + view_h {
                scroll = if h > view_h { s } else { s + h - view_h };
            }
        }
    scroll = scroll.min(total.saturating_sub(view_h));
    {
        let mut fb = app.fb.borrow_mut();
        fb.detail_scroll = scroll;
        fb.detail_spans = spans.clone();
        fb.detail_view_h = view_h;
        fb.detail_total = total;
    }
    let bar_style = if focused { t.focus_bar() } else { t.border() };
    for (i, it) in items.iter().enumerate() {
        let (s, h) = spans[i];
        if s + h <= scroll {
            continue;
        }
        if s >= scroll + view_h {
            break;
        }
        let lines = block(app, it, w, d.raw, i == 0, replies);
        let (y0, y1) = (s.max(scroll) - scroll, (s + h).min(scroll + view_h) - scroll);
        app.hit(Rect::new(body_r.x, body_r.y + y0 as u16, w, (y1 - y0) as u16), Hit::Item(i));
        let selected = i == d.sel && app.pane == Pane::Detail;
        let content = lines.len().saturating_sub(if i == 0 { 3 } else { 1 });
        for (k, line) in lines.iter().enumerate() {
            let row = s + k;
            if row < scroll || row >= scroll + view_h {
                continue;
            }
            let y = body_r.y + (row - scroll) as u16;
            if selected && k < content {
                put(buf, body_r.x, y, app.icons.focus_bar, bar_style, 1);
            }
            put_line(buf, body_r.x + 2, y, line, w.saturating_sub(3));
        }
    }
    let loading = app.loading.contains(&format!("thread:{}", d.root));
    if loading && total < scroll + view_h {
        let y = body_r.y + (total - scroll) as u16;
        put(buf, body_r.x + 2, y, K::Loading.get(), t.dim(), w.saturating_sub(2));
    }
    // Where the scroll is, in the bottom edge, when there's more than fits.
    if total > view_h && r.width > 12 {
        let pct = scroll * 100 / (total - view_h);
        put_right(buf, r.right().saturating_sub(2), r.bottom() - 1, &format!(" {pct}% "), t.dim());
    }
    cursor
}

/// The composer's height, its frame included, at `w` (its frame's width).
pub fn composer_height(c: &Composer, w: u16) -> u16 {
    let (lines, _) = c.input.layout(w.saturating_sub(4) as usize);
    lines.len().clamp(1, 6) as u16 + 2
}

/// The composer: a pane with the focus, what's being written and as whom in its top edge, how to
/// send in its bottom edge.
pub fn draw_composer(buf: &mut Buffer, r: Rect, app: &App, c: &Composer) -> Option<(u16, u16)> {
    let t = &app.theme;
    let who = K::AsWho.fill(app.my_handle());
    let dot = app.icons.dot;
    let title = match &c.mode {
        ComposeMode::New { channel, labels, task } => {
            let what = if *task { K::NewTask.get() } else { K::NewThread.get() };
            let labels: String = labels.iter().map(|(k, v)| format!(" {dot} {k}={v}")).collect();
            format!("{what} {dot} # {channel}{labels} {dot} {who}")
        }
        ComposeMode::Reply { to: Some(to), .. } => {
            let name = app.store.msg(to).map(|m| fmt::actor_label(&app.store.author_of(&m.view)).0).unwrap_or_default();
            format!("{} {name} {dot} {who}", K::ReplyingTo.get())
        }
        ComposeMode::Reply { .. } => format!("{} {dot} {who}", K::Reply.get()),
        ComposeMode::Edit { .. } => K::EditMessage.get().to_string(),
    };
    let hint = format!("Enter {} {dot} Ctrl-J {} {dot} Esc {}", K::HintSend.get(), K::HintNewline.get(), K::HintStash.get());
    let foot_left = if width(&hint) as u16 + 6 < r.width { vec![Span::styled(hint, t.dim())] } else { vec![] };
    super::clear(buf, r, super::base(app));
    let inner = pane(buf, r, app, true, Edges { title: vec![Span::styled(title, t.accent())], foot_left, ..Edges::default() });
    let text = Rect::new(inner.x + 1, inner.y, inner.width.saturating_sub(2), inner.height);
    if text.height == 0 || text.width == 0 {
        return None;
    }
    let (lines, (row, col)) = c.input.layout(text.width as usize);
    let off = (row + 1).saturating_sub(text.height as usize);
    for (k, l) in lines.iter().enumerate().skip(off).take(text.height as usize) {
        put(buf, text.x, text.y + (k - off) as u16, l, t.text(), text.width);
    }
    if c.input.text.is_empty() {
        put(buf, text.x, text.y, K::ComposerPlaceholder.get(), t.dim(), text.width);
    }
    if let Some(comp) = &c.comp {
        let h = comp.items.len() as u16 + 2;
        let w = comp.items.iter().map(|(_, l)| width(l)).max().unwrap_or(10) as u16 + 6;
        if r.y >= h {
            let pr = Rect::new(r.x + 2, r.y - h, w.min(r.width.saturating_sub(2)), h);
            let pin = panel(buf, pr, "", app, false);
            for (k, (_, label)) in comp.items.iter().enumerate() {
                let y = pin.y + k as u16;
                let style = if k == comp.sel { t.strong().patch(t.selected()) } else { t.text().patch(t.panel()) };
                if k == comp.sel {
                    buf.set_style(Rect::new(pin.x - 1, y, pin.width + 2, 1), t.selected());
                }
                put(buf, pin.x, y, label, style, pin.width);
            }
        }
    }
    Some((text.x + col as u16, text.y + (row - off) as u16))
}
