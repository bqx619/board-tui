//! The sidebar, as two stacked panes: the overview (activity, mentions, tasks), then the channels as
//! a tree with unread marks. The pane with the selection is framed in the accent when the sidebar
//! has the focus. Too short for two, it's one pane with everything.

use super::{pane, put, put_right, title_style, Edges};
use crate::app::{App, Hit, Pane, Side, View};
use crate::fmt;
use crate::i18n::K;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::Span;

pub fn draw(buf: &mut Buffer, r: Rect, app: &App) {
    let focused = app.pane == Pane::Sidebar;
    let items = app.side_items();
    let split = items.iter().position(|s| *s == Side::Header);
    match split {
        Some(k) if r.height >= k as u16 + 2 + 5 => {
            let nav = Rect::new(r.x, r.y, r.width, k as u16 + 2);
            let chans = Rect::new(r.x, nav.bottom(), r.width, r.height - nav.height);
            let in_nav = app.sidebar_sel < k;
            let title = |key: K, on: bool| Edges::titled(vec![Span::styled(key.get(), title_style(app, on))]);
            let inner = pane(buf, nav, app, focused && in_nav, title(K::PaneOverview, focused && in_nav));
            rows(buf, inner, app, &items, 0, k, focused);
            let n = app.store.channels().count();
            let mut e = title(K::Channels, focused && !in_nav);
            e.right = vec![Span::styled(fmt::count(n), app.theme.dim())];
            let inner = pane(buf, chans, app, focused && !in_nav, e);
            rows(buf, inner, app, &items, k + 1, items.len(), focused);
        }
        _ => {
            let inner = pane(buf, r, app, focused, Edges::titled(vec![Span::styled(K::PaneOverview.get(), title_style(app, focused))]));
            rows(buf, inner, app, &items, 0, items.len(), focused);
        }
    }
}

/// Items `from..to` in `r`, scrolled so the selection shows when it's among them.
fn rows(buf: &mut Buffer, r: Rect, app: &App, items: &[Side], from: usize, to: usize, focused: bool) {
    let t = &app.theme;
    let i = &app.icons;
    if r.height == 0 || r.width < 4 || from >= to {
        return;
    }
    let h = |s: &Side| if *s == Side::Header { 2u16 } else { 1 };
    let sel = app.sidebar_sel;
    // Only the pane with the selection scrolls (and keeps where it is); the other shows its start.
    let mut top = from;
    if (from..to).contains(&sel) {
        top = app.fb.borrow().side_top.clamp(from, sel);
        while top < sel && items[top..=sel].iter().map(h).sum::<u16>() > r.height {
            top += 1;
        }
        app.fb.borrow_mut().side_top = top;
    }
    let mut y = r.y;
    for (idx, item) in items.iter().enumerate().take(to).skip(top) {
        let ih = h(item);
        if y + ih > r.bottom() {
            break;
        }
        let row = y + ih - 1;
        if *item != Side::Header {
            app.hit(Rect::new(r.x, row, r.width, 1), Hit::Side(idx));
        }
        let current = match item {
            Side::Nav(v) => app.view == *v,
            Side::Channel { path, .. } => app.view == View::Channel(path.clone()),
            Side::Group { name, channel: true, .. } => app.view == View::Channel(name.clone()),
            _ => false,
        };
        if idx == sel && focused {
            buf.set_style(Rect::new(r.x, row, r.width, 1), t.selected());
        }
        if current {
            put(buf, r.x, row, i.sel_bar, if focused { t.focus_bar() } else { t.dim() }, 1);
        }
        let name_style = |unread: bool| {
            if current {
                t.strong()
            } else if unread {
                t.text().add_modifier(Modifier::BOLD)
            } else {
                t.muted()
            }
        };
        let right = r.right().saturating_sub(1);
        match item {
            Side::Nav(v) => {
                let (key, label, icon) = match v {
                    View::Activity => ("1", K::Activity.get(), i.activity),
                    View::Mentions => ("2", K::Mentions.get(), i.mention),
                    _ => ("3", K::Tasks.get(), i.tasks),
                };
                put(buf, r.x + 2, row, key, t.dim(), 1);
                put(buf, r.x + 4, row, icon, if current { t.accent() } else { t.muted() }, 1);
                put(buf, r.x + 6, row, label, name_style(false), r.width.saturating_sub(10));
                let n = app.nav_count(v);
                if n > 0 {
                    let style = if *v == View::Mentions { t.warn().add_modifier(Modifier::BOLD) } else { t.muted() };
                    put_right(buf, right, row, &fmt::count(n), style);
                }
            }
            Side::Header => {
                put(buf, r.x + 2, row, K::Channels.get(), t.dim(), r.width.saturating_sub(2));
            }
            Side::Group { name, open, .. } => {
                let arrow = if *open { i.expanded } else { i.collapsed };
                put(buf, r.x + 2, row, arrow, t.dim(), 1);
                let unread = app.store.channels().any(|c| c.path.starts_with(&format!("{name}/")) && app.channel_unread(&c.path)) || app.channel_unread(name);
                put(buf, r.x + 4, row, name, name_style(unread), r.width.saturating_sub(7));
                if unread && !*open {
                    put_right(buf, right, row, i.unread, t.accent());
                }
            }
            Side::Channel { path, label, depth } => {
                let x = r.x + 2 + (*depth as u16) * 2;
                let unread = app.channel_unread(path);
                if unread {
                    put(buf, x, row, i.unread, t.accent(), 1);
                }
                put(buf, x + 2, row, label, name_style(unread), r.right().saturating_sub(x + 6));
                let n = if unread { app.channel_unread_count(path) } else { 0 };
                if n > 0 {
                    put_right(buf, right, row, &fmt::count(n), t.muted());
                }
            }
        }
        y += ih;
    }
}
