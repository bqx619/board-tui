//! What floats over the panes: help, the action menu, the command palette, the emoji picker,
//! labels, prompts, confirmations, raw JSON, and the debug panel.

use super::{centered, clear, panel, put, put_line, put_right};
use crate::app::{App, Hit, Overlay};
use crate::i18n::K;
use crate::icons::EMOJI;
use crate::keymap::BINDINGS;
use crate::text::{truncate, width};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

/// Where an overlay of (w, h) goes: centered, no bigger than the screen allows; on a very small
/// screen it takes the whole body.
fn place(area: Rect, w: u16, h: u16) -> Rect {
    if area.width < 50 || area.height < 14 {
        return Rect::new(area.x, area.y + 1, area.width, area.height.saturating_sub(2));
    }
    centered(area, w.min(area.width.saturating_sub(4)), h.min(area.height.saturating_sub(2)))
}

/// An overlay's frame: clicks inside it stay in it.
fn frame(buf: &mut Buffer, r: Rect, title: &str, app: &App, accent: bool) -> Rect {
    app.hit(r, Hit::Overlay);
    panel(buf, r, title, app, accent)
}

pub fn draw(buf: &mut Buffer, area: Rect, app: &App) -> Option<(u16, u16)> {
    let t = &app.theme;
    let fill = t.panel();
    match app.overlay.as_ref()? {
        Overlay::Help { scroll } => {
            // The key column: 12–22 wide, as the screen allows.
            let kw = (area.width.saturating_sub(8) / 3).clamp(12, 22) as usize;
            let mut rows: Vec<Line<'static>> = Vec::new();
            let mut group = None;
            for b in BINDINGS.iter().filter(|b| !b.show.is_empty()) {
                if group != Some(b.group) {
                    if group.is_some() {
                        rows.push(Line::default());
                    }
                    rows.push(Line::styled(b.group.get(), t.accent().add_modifier(Modifier::BOLD)));
                    group = Some(b.group);
                }
                rows.push(Line::from(vec![Span::styled(format!("  {:<kw$} ", truncate(b.show, kw)), t.strong()), Span::styled(b.desc.get(), t.muted())]));
            }
            rows.push(Line::default());
            rows.push(Line::styled(K::Reply.get(), t.accent().add_modifier(Modifier::BOLD)));
            rows.push(Line::styled(format!("  {}", K::DescComposer.get()), t.muted()));
            let inner = frame(buf, place(area, 76, rows.len() as u16 + 2), K::HelpTitle.get(), app, false);
            let skip = (*scroll).min(rows.len().saturating_sub(inner.height as usize));
            for (k, l) in rows.iter().skip(skip).take(inner.height as usize).enumerate() {
                put_line(buf, inner.x, inner.y + k as u16, l, inner.width);
            }
            None
        }
        Overlay::Menu { title, items, sel } => {
            // Rows: the items, with a rule between the task's and the message's.
            let mut rows: Vec<Option<usize>> = Vec::new();
            for (k, item) in items.iter().enumerate() {
                if k > 0 && items[k - 1].task && !item.task {
                    rows.push(None);
                }
                rows.push(Some(k));
            }
            let note_w = items.iter().filter_map(|i| i.note.as_ref()).map(|n| width(n) + 2).max().unwrap_or(0);
            let w = (items.iter().map(|i| width(&i.label)).max().unwrap_or(10) + note_w).max(width(title)) as u16 + 10;
            let inner = frame(buf, place(area, w, rows.len() as u16 + 2), title, app, true);
            // Only what fits, the selection always on screen.
            let vis = (inner.height as usize).max(1);
            let at = rows.iter().position(|r| *r == Some(*sel)).unwrap_or(0);
            let top = at.saturating_sub(vis - 1).min(rows.len().saturating_sub(vis));
            for (n, row) in rows.iter().enumerate().skip(top).take(vis) {
                let y = inner.y + (n - top) as u16;
                let Some(k) = row else {
                    put(buf, inner.x, y, &app.icons.hline.repeat(inner.width as usize), t.border().patch(fill), inner.width);
                    continue;
                };
                let item = &items[*k];
                app.hit(Rect::new(inner.x.saturating_sub(1), y, inner.width + 2, 1), Hit::Entry(*k));
                if *k == *sel {
                    buf.set_style(Rect::new(inner.x.saturating_sub(1), y, inner.width + 2, 1), t.selected());
                }
                let key_style = if item.off { t.dim() } else if item.task { t.warn() } else { t.accent() };
                put(buf, inner.x, y, &item.key.to_string(), key_style.add_modifier(Modifier::BOLD), 1);
                let mut right = inner.right();
                if let Some(note) = item.note.as_ref().filter(|n| !n.is_empty()) {
                    let note = truncate(note, (inner.width / 2) as usize);
                    let style = if item.off { t.dim() } else { t.muted() };
                    right = put_right(buf, inner.right(), y, &note, style).saturating_sub(2);
                }
                put(buf, inner.x + 3, y, &item.label, if item.off { t.dim() } else { t.text() }, right.saturating_sub(inner.x + 3));
            }
            None
        }
        Overlay::Palette { title, input, items, shown, sel } => {
            // Up to 12 rows, fewer on a short screen; a sixth of the way down, never off the bottom.
            let w = 72.min(area.width.saturating_sub(4)).max(20.min(area.width));
            let list_h = (shown.len() as u16).clamp(1, 12).min(area.height.saturating_sub(8).max(1));
            let h = (list_h + 4).min(area.height.saturating_sub(2));
            let y = (area.y + (area.height / 6).max(1)).min(area.bottom().saturating_sub(h + 1)).max(area.y + 1);
            let r = Rect::new(area.x + (area.width - w) / 2, y, w, h);
            let list_h = h.saturating_sub(4).max(1);
            let inner = frame(buf, r, title, app, true);
            put(buf, inner.x, inner.y, app.icons.chevron, t.accent(), 1);
            let shown_text = if input.text.is_empty() { K::SearchPlaceholder.get().to_string() } else { input.text.clone() };
            put(buf, inner.x + 2, inner.y, &shown_text, if input.text.is_empty() { t.dim() } else { t.text() }, inner.width.saturating_sub(2));
            super::rule(buf, r, inner.y + 1, app, t.frame(true).patch(fill));
            let top = sel.saturating_sub(list_h as usize - 1);
            if shown.is_empty() {
                put(buf, inner.x, inner.y + 2, K::NoMatches.get(), t.dim(), inner.width);
            }
            for (k, idx) in shown.iter().enumerate().skip(top).take(list_h as usize) {
                let y = inner.y + 2 + (k - top) as u16;
                let item = &items[*idx];
                app.hit(Rect::new(inner.x - 1, y, inner.width + 2, 1), Hit::Entry(k));
                if k == *sel {
                    buf.set_style(Rect::new(inner.x - 1, y, inner.width + 2, 1), t.selected());
                }
                // The hint column goes when there's no room for it.
                let hx = if inner.width >= 46 { put_right(buf, inner.right(), y, &truncate(&item.hint, 20), t.dim()) } else { inner.right() };
                let lw = hx.saturating_sub(inner.x + 2);
                put(buf, inner.x, y, &truncate(&item.label, lw as usize), if k == *sel { t.strong() } else { t.text() }, lw);
            }
            let cx = inner.x + 2 + width(&input.text[..input.cursor]) as u16;
            Some((cx.min(inner.right()), inner.y))
        }
        Overlay::Emoji { target, sel } => {
            let cols = app.emoji_cols();
            let rows = EMOJI.len().div_ceil(cols);
            let inner = frame(buf, place(area, cols as u16 * 5 + 4, rows as u16 + 4), K::EmojiTitle.get(), app, true);
            // Rows that fit, scrolled to the selection's.
            let vis = (inner.height.saturating_sub(2) as usize).max(1);
            let top = (*sel / cols).saturating_sub(vis - 1);
            let me = app.my_actor();
            let mine = |name: &str| app.store.msg(target).is_some_and(|m| m.view.reactions.get(name).is_some_and(|w| w.contains(&me)));
            for (k, (name, glyph)) in EMOJI.iter().enumerate() {
                let row = k / cols;
                if row < top || row >= top + vis {
                    continue;
                }
                let x = inner.x + (k % cols) as u16 * 5;
                let y = inner.y + (row - top) as u16;
                app.hit(Rect::new(x, y, 4, 1), Hit::Entry(k));
                if k == *sel {
                    buf.set_style(Rect::new(x, y, 4, 1), t.selected());
                    put(buf, x, y, "[", t.accent(), 1);
                    put(buf, x + 3, y, "]", t.accent(), 1);
                } else if mine(name) {
                    put(buf, x, y, "·", t.accent(), 1);
                }
                put(buf, x + 1, y, glyph, t.text(), 2);
            }
            let name = EMOJI[*sel].0;
            let label = format!(":{name}:{}", if mine(name) { " ✓" } else { "" });
            put(buf, inner.x, inner.bottom() - 1, &label, t.muted(), inner.width);
            None
        }
        Overlay::Labels { target, input } => {
            let inner = frame(buf, place(area, 60, 6), K::LabelsTitle.get(), app, true);
            let current = app.store.msg(target).map(|m| super::parts::labels(app, &m.view)).unwrap_or_default();
            if current.is_empty() {
                put(buf, inner.x, inner.y, K::LabelsNone.get(), t.dim(), inner.width);
            } else {
                put_line(buf, inner.x, inner.y, &Line::from(current), inner.width);
            }
            put(buf, inner.x, inner.y + 1, app.icons.chevron, t.accent(), 1);
            put(buf, inner.x + 2, inner.y + 1, &input.text, t.text(), inner.width.saturating_sub(2));
            put(buf, inner.x, inner.y + 3, K::LabelsHint.get(), t.dim(), inner.width);
            Some((inner.x + 2 + width(&input.text[..input.cursor]) as u16, inner.y + 1))
        }
        Overlay::Prompt { title, input, required, .. } => {
            let inner = frame(buf, place(area, 56, 4), title, app, true);
            put(buf, inner.x, inner.y, app.icons.chevron, if *required && input.text.trim().is_empty() { t.warn() } else { t.accent() }, 1);
            put(buf, inner.x + 2, inner.y, &input.text, t.text(), inner.width.saturating_sub(2));
            put(buf, inner.x, inner.y + 1, &format!("Enter {}  Esc {}", K::Yes.get(), K::No.get()), t.dim(), inner.width);
            Some((inner.x + 2 + width(&input.text[..input.cursor]) as u16, inner.y))
        }
        Overlay::Confirm { text, .. } => {
            let inner = frame(buf, place(area, (width(text) as u16 + 8).max(30), 5), "", app, true);
            put(buf, inner.x, inner.y, text, t.strong(), inner.width);
            let no = inner.x + 2 + width(K::Yes.get()) as u16 + 4;
            app.hit(Rect::new(inner.x, inner.y + 2, no.saturating_sub(inner.x + 1), 1), Hit::Entry(0));
            app.hit(Rect::new(no, inner.y + 2, 2 + width(K::No.get()) as u16, 1), Hit::Entry(1));
            let line = Line::from(vec![
                Span::styled("y ", t.accent().add_modifier(Modifier::BOLD)),
                Span::styled(K::Yes.get(), t.text()),
                Span::raw("    "),
                Span::styled("n ", t.muted().add_modifier(Modifier::BOLD)),
                Span::styled(K::No.get(), t.muted()),
            ]);
            put_line(buf, inner.x, inner.y + 2, &line, inner.width);
            None
        }
        Overlay::Raw { title, lines, scroll } => {
            let inner = frame(buf, place(area, 100, area.height.saturating_sub(4)), title, app, false);
            let skip = (*scroll).min(lines.len().saturating_sub(inner.height as usize));
            for (k, l) in lines.iter().skip(skip).take(inner.height as usize).enumerate() {
                put(buf, inner.x, inner.y + k as u16, l, t.code_block(), inner.width);
            }
            None
        }
    }
}

/// Frame time, store size and memory, top right.
pub fn debug(buf: &mut Buffer, area: Rect, app: &App) {
    let t = &app.theme;
    let fb = app.fb.borrow();
    let s = app.store.stats();
    let rss = std::fs::read_to_string("/proc/self/statm").ok().and_then(|v| v.split_whitespace().nth(1).and_then(|p| p.parse::<u64>().ok())).map(|pages| pages * 4096 / 1_048_576);
    let rows = [
        format!("{} {}µs  max {}µs", K::DebugFrame.get(), fb.frame_us, fb.frame_max_us),
        format!("frames {}  cache {}", fb.frames, fb.cache.len()),
        format!("{} {}  {} {}", K::DebugMessages.get(), s.messages, K::DebugThreads.get(), s.threads),
        format!("channels {}  actors {}  events {}", s.channels, s.actors, s.activity),
        rss.map_or_else(|| "rss ?".into(), |m| format!("rss {m} MB")),
    ];
    drop(fb);
    let w = rows.iter().map(|r| width(r)).max().unwrap_or(10) as u16 + 4;
    let r = Rect::new(area.right().saturating_sub(w + 1), area.y + 2, w, rows.len() as u16 + 2);
    clear(buf, r, t.panel());
    let inner = panel(buf, r, "debug", app, false);
    for (k, row) in rows.iter().enumerate() {
        put(buf, inner.x, inner.y + k as u16, row, t.muted().patch(t.panel()), inner.width);
    }
}
