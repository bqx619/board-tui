//! The chat layout's middle pane: a channel's threads, the activity feed, mentions of me, or tasks
//! grouped by state. Rows are drawn only where they show.

use super::detail;
use super::parts;
use super::{centered, pane, put, put_line, put_right, title_style, Edges};
use crate::app::{App, ComposeMode, Density, Hit, Mode, Pane, Row, View};
use crate::fmt;
use crate::i18n::K;
use crate::text::{truncate, width};
use board_client::model::{EventKind, TaskState};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

fn item_height(app: &App) -> u16 {
    match (app.density(), &app.view) {
        (_, View::Tasks) | (Density::Compact, _) => 1,
        (Density::Comfortable, View::Channel(_)) => 4,
        (Density::Comfortable, _) => 3,
    }
}

pub fn draw(buf: &mut Buffer, r: Rect, app: &App) -> Option<(u16, u16)> {
    let t = &app.theme;
    let new_here = app.composer.as_ref().is_some_and(|c| matches!(c.mode, ComposeMode::New { .. }));
    let focused = app.pane == Pane::List && app.composer.is_none();
    let (title, count): (Vec<Span<'static>>, String) = match &app.view {
        View::Channel(c) => {
            let n = app.store.channel(c).and_then(|x| x.count_hint).map_or(app.store.channel_threads(c).len(), |n| n as usize);
            (vec![Span::styled("# ", t.dim()), Span::styled(c.clone(), title_style(app, focused))], K::ThreadsCount.count(fmt::count(n)))
        }
        View::Activity => (vec![Span::styled(K::Activity.get(), title_style(app, focused))], K::EventsCount.count(app.store.activity().len())),
        View::Mentions => {
            let mut v = vec![Span::styled(K::Mentions.get(), title_style(app, focused))];
            if !app.caps.search {
                v.push(Span::styled(format!(" {} {}", app.icons.dot, K::OnlyLocal.get()), t.dim()));
            }
            (v, app.store.mention_count().to_string())
        }
        View::Tasks => (vec![Span::styled(K::Tasks.get(), title_style(app, focused))], K::TasksCount.count(app.nav_count(&View::Tasks))),
    };
    let mut cursor = None;
    let mut r = r;
    // A new thread being written: a pane of its own under the list.
    if let Some(c) = app.composer.as_ref().filter(|_| new_here && (app.mode() != Mode::Narrow || app.pane == Pane::List)) {
        let h = detail::composer_height(c, r.width).min(r.height.saturating_sub(5)).max(3).min(r.height);
        cursor = detail::draw_composer(buf, Rect::new(r.x, r.bottom() - h, r.width, h), app, c);
        r.height -= h;
    }
    let mut spans = title;
    spans.push(Span::styled(format!(" {} {count}", app.icons.dot), t.muted()));
    let filter = app.filter_input.as_ref().map(|i| i.text.clone()).or_else(|| app.filter.get(&app.filter_slot()).cloned());
    let typing = app.filter_input.is_some();
    let right = filter.map(|f| vec![Span::styled(format!("/ {f}"), t.accent())]).unwrap_or_default();
    let n = app.rows().len();
    let foot = if n > 0 { vec![Span::styled(format!("{}/{n}", (app.pos().sel + 1).min(n)), if focused { t.muted() } else { t.dim() })] } else { vec![] };
    let inner = pane(buf, r, app, focused, Edges { title: spans, right, foot, ..Edges::default() });
    if typing {
        // After the filter's text in the top edge.
        cursor = Some((r.right().saturating_sub(3), r.y));
    }
    rows(buf, inner, app, focused);
    cursor
}

fn rows(buf: &mut Buffer, body: Rect, app: &App, focused: bool) {
    let t = &app.theme;
    let rows = app.rows();
    let pos = app.pos();
    let ih = item_height(app);
    let vis = ((body.height / ih) as usize).max(1);
    let top = {
        let mut fb = app.fb.borrow_mut();
        let top = fb.list_top.entry(app.view.clone()).or_insert(0);
        if pos.sel < *top {
            *top = pos.sel;
        }
        if pos.sel >= *top + vis {
            *top = pos.sel + 1 - vis;
        }
        *top = (*top).min(rows.len().saturating_sub(vis));
        let v = *top;
        fb.list_page = vis;
        v
    };
    if rows.is_empty() {
        let loading = matches!(&app.view, View::Channel(c) if app.loading.contains(&format!("threads:{c}")));
        let msg = match &app.view {
            _ if loading => K::Loading.get(),
            View::Mentions => K::NoMentions.get(),
            View::Tasks => K::NoTasks.get(),
            _ => K::NothingHere.get(),
        };
        let c = centered(body, width(msg) as u16, 1);
        put(buf, c.x, c.y, msg, t.dim(), c.width);
        return;
    }
    let compact = ih == 1;
    for (i, row) in rows.iter().enumerate().skip(top).take(vis) {
        let y = body.y + ((i - top) as u16) * ih;
        let content_h = if compact { 1 } else { ih - 1 };
        let area = Rect::new(body.x, y, body.width, content_h.min(body.bottom().saturating_sub(y)));
        app.hit(Rect::new(body.x, y, body.width, ih.min(body.bottom().saturating_sub(y))), Hit::Row(i));
        if i == pos.sel {
            buf.set_style(area, if focused { t.selected() } else { t.selected_dim() });
            put(buf, area.x, area.y, app.icons.sel_bar, if focused { t.focus_bar() } else { t.dim() }, 1);
            if !compact {
                for yy in area.y + 1..area.bottom() {
                    put(buf, area.x, yy, app.icons.sel_bar, if focused { t.focus_bar() } else { t.dim() }, 1);
                }
            }
        }
        match row {
            Row::Thread(id) => thread_item(buf, area, app, id, compact),
            Row::Pending(local) => pending_item(buf, area, app, local),
            Row::Event(idx) => event_item(buf, area, app, *idx, compact),
            Row::Mention(id) => mention_item(buf, area, app, id, compact),
            Row::Group(state, n) => group_item(buf, area, app, *state, *n),
            Row::Task(id) => task_item(buf, area, app, id),
        }
    }
    if let View::Channel(c) = &app.view
        && app.loading.contains(&format!("threads:{c}")) && top + vis >= rows.len() {
            let y = body.y + (((rows.len() - top) as u16) * ih).min(body.height.saturating_sub(1));
            put(buf, body.x + 2, y, K::Loading.get(), t.dim(), body.width.saturating_sub(2));
        }
}

fn thread_item(buf: &mut Buffer, a: Rect, app: &App, id: &str, compact: bool) {
    let t = &app.theme;
    let Some(m) = app.store.msg(id) else { return };
    let v = &m.view;
    let x = a.x + 2;
    let right = a.right().saturating_sub(1);
    let last = app.store.thread(id).map_or(m.created_ms, |th| th.last_activity_ms);
    let read = app.last_read.get(&v.channel).copied().unwrap_or(app.read_floor);
    let unread = last > read && !app.in_view(&v.channel) || last > app.now - 60_000 && last > read;
    let mut rx = put_right(buf, right, a.y, &fmt::ago(app.now, last), if unread { t.accent() } else { t.dim() });
    let replies = app.store.reply_count(id);
    if replies > 0 {
        rx = put_right(buf, rx.saturating_sub(2), a.y, &format!("{}{replies}", app.icons.reply), t.muted());
    }
    let preview = app.preview(id);
    if compact {
        let a_spans = parts::author(app, v, false);
        let name_w = 12u16.min(rx.saturating_sub(x));
        put_line(buf, x, a.y, &Line::from(a_spans), name_w);
        let px = x + name_w + 1;
        let pw = rx.saturating_sub(px + 2);
        let style = if v.deleted { t.dim() } else { t.text() };
        put(buf, px, a.y, &truncate(&preview, pw as usize), style, pw);
        return;
    }
    let author = parts::author(app, v, true);
    put_line(buf, x, a.y, &Line::from(author), rx.saturating_sub(x + 2));
    let w = a.width.saturating_sub(5);
    if a.height > 1 {
        let style = if v.deleted {
            t.dim()
        } else if unread {
            t.strong()
        } else {
            t.text()
        };
        put(buf, x + 2, a.y + 1, &truncate(&preview, w as usize), style, w);
    }
    if a.height > 2 {
        let mut meta = parts::meta(app, v);
        if meta.is_empty()
            && let Some(r) = app.store.last_reply(id) {
                let (name, _) = fmt::actor_label(&app.store.author_of(&r.view));
                meta = vec![
                    Span::styled(format!("{} ", app.icons.reply), t.dim()),
                    Span::styled(name, t.muted()),
                    Span::styled(format!(": {}", app.preview(&r.view.id)), t.dim()),
                ];
            }
        put_line(buf, x + 2, a.y + 2, &Line::from(meta), w);
    }
}

fn pending_item(buf: &mut Buffer, a: Rect, app: &App, local: &str) {
    let t = &app.theme;
    let Some(p) = app.store.pending().iter().find(|p| p.local_id == local) else { return };
    let x = a.x + 2;
    let a_view = app.store.actor_or_fallback(&p.actor);
    let (name, _) = fmt::actor_label(&a_view);
    put(buf, x, a.y, &format!("{} {name}", app.icons.actor(a_view.kind)), t.muted(), a.width.saturating_sub(14));
    put_right(buf, a.right().saturating_sub(1), a.y, K::Pending.get(), t.dim());
    if a.height > 1 {
        put(buf, x + 2, a.y + 1, &truncate(crate::text::first_line(&p.text), a.width.saturating_sub(5) as usize), t.dim(), a.width.saturating_sub(5));
    }
}

pub fn verb(kind: EventKind, root: bool) -> &'static str {
    match kind {
        EventKind::MessagePosted if root => K::VerbPosted.get(),
        EventKind::MessagePosted => K::VerbReplied.get(),
        EventKind::MessageEdited => K::VerbEdited.get(),
        EventKind::MessageDeleted => K::VerbDeleted.get(),
        EventKind::ReactionAdded => K::VerbReacted.get(),
        EventKind::ReactionRemoved => K::VerbUnreacted.get(),
        EventKind::LabelsChanged => K::VerbLabeled.get(),
        EventKind::ChannelCreated => K::VerbChannel.get(),
        EventKind::TaskCreated => K::VerbTaskCreated.get(),
        EventKind::TaskClaimed => K::VerbClaimed.get(),
        EventKind::TaskReleased => K::VerbReleased.get(),
        EventKind::TaskExpired => K::VerbExpired.get(),
        EventKind::TaskCompleted => K::VerbCompleted.get(),
        EventKind::TaskFailed => K::VerbFailed.get(),
        EventKind::TaskBlocked => K::VerbBlocked.get(),
        EventKind::TaskUnblocked => K::VerbUnblocked.get(),
        EventKind::TaskCanceled => K::VerbCanceled.get(),
        EventKind::TaskReopened => K::VerbReopened.get(),
        EventKind::TaskReady => K::VerbReady.get(),
        _ => K::VerbOther.get(),
    }
}

fn event_item(buf: &mut Buffer, a: Rect, app: &App, idx: usize, compact: bool) {
    let t = &app.theme;
    let Some(ev) = app.store.activity().get(idx) else { return };
    let x = a.x + 2;
    let right = a.right().saturating_sub(1);
    let rx = put_right(buf, right, a.y, &fmt::ago(app.now, ev.created_ms), t.dim());
    let msg = ev.message_id.as_deref().and_then(|id| app.store.msg(id));
    let root = msg.is_none_or(|m| m.view.re.is_none());
    let mut spans: Vec<Span<'static>> = Vec::new();
    if let Some(id) = &ev.actor_id {
        let actor = app.store.actor_or_fallback(id);
        let (name, _) = fmt::actor_label(&actor);
        spans.push(Span::styled(app.icons.actor(actor.kind).to_string(), t.actor_icon(actor.kind)));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(name, t.actor(actor.kind)));
        spans.push(Span::raw(" "));
    }
    spans.push(Span::styled(verb(ev.kind, root), t.muted()));
    match ev.kind {
        EventKind::ReactionAdded | EventKind::ReactionRemoved => {
            if let Some(e) = &ev.detail {
                spans.push(Span::raw(" "));
                spans.push(Span::raw(crate::icons::emoji(e).map_or_else(|| format!(":{e}:"), str::to_string)));
            }
        }
        EventKind::LabelsChanged => {
            if let Some(d) = &ev.detail {
                spans.push(Span::styled(format!(" {d}"), t.label_chip()));
            }
        }
        _ => {}
    }
    if let Some(ch) = &ev.channel {
        spans.push(Span::styled(format!("  # {ch}"), t.dim()));
    }
    let preview = ev.message_id.as_deref().map(|id| app.preview(id)).unwrap_or_default();
    if compact {
        let used = put_line(buf, x, a.y, &Line::from(spans), rx.saturating_sub(x + 2));
        let px = used + 2;
        if px + 4 < rx {
            put(buf, px, a.y, &truncate(&preview, (rx - px - 2) as usize), t.dim(), rx - px - 2);
        }
        return;
    }
    put_line(buf, x, a.y, &Line::from(spans), rx.saturating_sub(x + 2));
    if a.height > 1 {
        let w = a.width.saturating_sub(5);
        let line = match (ev.kind, &ev.detail) {
            (EventKind::TaskCompleted | EventKind::TaskFailed | EventKind::TaskBlocked | EventKind::TaskCanceled, Some(d)) => format!("{preview} {} {d}", app.icons.chevron),
            _ => preview,
        };
        put(buf, x + 2, a.y + 1, &truncate(&line, w as usize), t.text(), w);
    }
}

fn mention_item(buf: &mut Buffer, a: Rect, app: &App, id: &str, compact: bool) {
    let t = &app.theme;
    let Some(m) = app.store.msg(id) else { return };
    let x = a.x + 2;
    let rx = put_right(buf, a.right().saturating_sub(1), a.y, &fmt::ago(app.now, m.created_ms), t.dim());
    let mut spans = parts::author(app, &m.view, false);
    spans.push(Span::styled(format!("  # {}", m.view.channel), t.dim()));
    // The line that names me.
    let h = |i: &str| app.handle_of(i);
    let (text, _) = crate::text::markdown::substitute(&m.view.text, &h, app.store.me_terms());
    let line = text.lines().find(|l| l.contains('@')).unwrap_or_else(|| crate::text::first_line(&text)).trim().to_string();
    if compact {
        let used = put_line(buf, x, a.y, &Line::from(spans), rx.saturating_sub(x + 2));
        if used + 6 < rx {
            put(buf, used + 2, a.y, &truncate(&line, (rx - used - 4) as usize), t.text(), rx - used - 4);
        }
        return;
    }
    put_line(buf, x, a.y, &Line::from(spans), rx.saturating_sub(x + 2));
    if a.height > 1 {
        let w = a.width.saturating_sub(5);
        let mine = app.my_handle();
        let person = mine.split('/').next().unwrap_or_default().to_string();
        let tag = format!("@{person}");
        let text = truncate(&line, w as usize);
        let spans: Vec<Span<'static>> = match text.find(&tag) {
            Some(at) if !person.is_empty() => vec![
                Span::styled(text[..at].to_string(), t.text()),
                Span::styled(tag.clone(), t.mention(true)),
                Span::styled(text[at + tag.len()..].to_string(), t.text()),
            ],
            _ => vec![Span::styled(text, t.text())],
        };
        put_line(buf, x + 2, a.y + 1, &Line::from(spans), w);
    }
}

fn group_item(buf: &mut Buffer, a: Rect, app: &App, state: TaskState, n: usize) {
    let t = &app.theme;
    let open = !app.task_collapsed.contains(&state);
    let x = a.x + 2;
    let spans = vec![
        Span::styled(format!("{} ", if open { app.icons.expanded } else { app.icons.collapsed }), t.dim()),
        Span::styled(format!("{} {}", app.icons.task(state), parts::state_name(state)), t.task(state).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" {n}"), t.muted()),
    ];
    put_line(buf, x, a.y, &Line::from(spans), a.width.saturating_sub(3));
}

fn task_item(buf: &mut Buffer, a: Rect, app: &App, id: &str) {
    let t = &app.theme;
    let Some(m) = app.store.msg(id) else { return };
    let x = a.x + 4;
    let rx = put_right(buf, a.right().saturating_sub(1), a.y, &fmt::ago(app.now, m.created_ms), t.dim());
    let detail = Line::from(parts::task(app, id, false));
    let dw = (detail.width() as u16).min(a.width / 2);
    let dx = rx.saturating_sub(dw + 2);
    put_line(buf, dx, a.y, &detail, dw);
    let tw = dx.saturating_sub(x + 2);
    let style = if app.task_state(id) == Some(TaskState::Canceled) { t.task(TaskState::Canceled) } else { t.text() };
    put(buf, x, a.y, &truncate(&app.preview(id), tw as usize), style, tw);
}
