//! The mouse, for those who reach for it: a click selects what's under it (a tab, a column, a
//! card, a row, a message), a second click or a double click opens it, the wheel moves through
//! what's under the pointer, hints in the footer are buttons. Drawing leaves behind where things
//! are (Feedback::hits); this finds the topmost and does what its key would.

use crate::app::{App, Cmd, Hit, Overlay, Pane};
use crate::keymap::Action;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

/// Two clicks on the same thing within this long are a double click.
const DOUBLE_MS: i64 = 450;

impl App {
    pub(super) fn on_mouse(&mut self, m: MouseEvent, out: &mut Vec<Cmd>) {
        let hit = self.hit_at(m.column, m.row);
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => self.click(hit, out),
            MouseEventKind::ScrollDown => self.wheel(hit, 1, out),
            MouseEventKind::ScrollUp => self.wheel(hit, -1, out),
            _ => return,
        }
        self.dirty = true;
    }

    fn press(&mut self, code: KeyCode, out: &mut Vec<Cmd>) {
        self.on_key(KeyEvent::new(code, KeyModifiers::NONE), out);
    }

    fn click(&mut self, hit: Option<Hit>, out: &mut Vec<Cmd>) {
        let double = hit.as_ref().is_some_and(|h| self.last_click.as_ref().is_some_and(|(l, at)| l == h && self.now - at <= DOUBLE_MS));
        self.last_click = if double { None } else { hit.clone().map(|h| (h, self.now)) };
        // An overlay first: an entry is picked, a click outside closes it.
        if self.overlay.is_some() {
            match hit {
                Some(Hit::Entry(i)) => self.pick(i, out),
                Some(Hit::Overlay) => {}
                _ => self.press(KeyCode::Esc, out),
            }
            return;
        }
        // While typing, the keyboard has it.
        if self.composer.is_some() || self.filter_input.is_some() {
            return;
        }
        let Some(hit) = hit else { return };
        match hit {
            Hit::Tab(i) => self.act(Action::Tab((i + 1).min(9) as u8), out),
            Hit::Key(a) => self.act(a, out),
            Hit::Toast(i) => {
                if i < self.toasts.len() {
                    self.toasts.remove(i);
                }
            }
            Hit::Head(col) => {
                self.pane = Pane::List;
                self.board_goto(col, None);
                self.after(out);
            }
            Hit::Card { col, idx } => {
                let p = self.bpos();
                let again = self.pane == Pane::List && p.col == col && p.idx == idx;
                self.pane = Pane::List;
                self.board_goto(col, Some(idx));
                let open = self.board_card().is_some_and(|c| self.detail.as_ref().is_some_and(|d| d.root == c));
                if (again || double) && !open {
                    self.act(Action::Open, out);
                } else {
                    self.after(out);
                }
            }
            Hit::Detail => {
                if self.detail.is_some() {
                    self.pane = Pane::Detail;
                }
            }
            Hit::Item(i) => {
                if let Some(d) = &mut self.detail {
                    d.sel = i;
                    d.reveal = true;
                    self.pane = Pane::Detail;
                    if double {
                        self.act(Action::Reply, out);
                    }
                }
            }
            Hit::Back => self.act(Action::Back, out),
            Hit::Side(i) => {
                self.pane = Pane::Sidebar;
                self.sidebar_sel = i;
                self.act(Action::Open, out);
            }
            Hit::Row(i) => {
                let again = self.pane == Pane::List && self.pos().sel == i;
                self.pane = Pane::List;
                let rows = self.rows();
                let mut pos = self.pos();
                pos.sel = i.min(rows.len().saturating_sub(1));
                pos.anchor = rows.get(pos.sel).map(|r| self.row_key(r));
                self.positions.insert(self.view.clone(), pos);
                if again || double {
                    self.act(Action::Open, out);
                } else {
                    self.after(out);
                }
            }
            Hit::Overlay | Hit::Entry(_) => {}
        }
    }

    /// An overlay's entry, picked: selected, then Enter.
    fn pick(&mut self, i: usize, out: &mut Vec<Cmd>) {
        match &mut self.overlay {
            Some(Overlay::Menu { sel, .. }) | Some(Overlay::Palette { sel, .. }) | Some(Overlay::Emoji { sel, .. }) => *sel = i,
            Some(Overlay::Confirm { .. }) => {
                return self.press(KeyCode::Char(if i == 0 { 'y' } else { 'n' }), out);
            }
            _ => {}
        }
        self.press(KeyCode::Enter, out);
    }

    fn wheel(&mut self, hit: Option<Hit>, dir: isize, out: &mut Vec<Cmd>) {
        let step = if dir > 0 { KeyCode::Down } else { KeyCode::Up };
        if self.overlay.is_some() {
            if matches!(hit, Some(Hit::Overlay | Hit::Entry(_))) {
                self.press(step, out);
            }
            return;
        }
        match hit {
            // The column under the pointer, a card at a time.
            Some(Hit::Card { col, .. } | Hit::Head(col)) => {
                self.pane = Pane::List;
                if self.bpos().col != col {
                    self.board_goto(col, None);
                }
                self.board_step(0, dir);
                self.after(out);
            }
            // The open thread scrolls by lines, the selection staying where it was.
            Some(Hit::Detail | Hit::Item(_)) => {
                let mut fb = self.fb.borrow_mut();
                let max = fb.detail_total.saturating_sub(fb.detail_view_h);
                fb.detail_scroll = (fb.detail_scroll as isize + dir * 3).clamp(0, max as isize) as usize;
                drop(fb);
                if let Some(d) = &mut self.detail {
                    d.reveal = false;
                }
            }
            Some(Hit::Side(_)) => {
                self.pane = Pane::Sidebar;
                self.act(if dir > 0 { Action::Down } else { Action::Up }, out);
            }
            Some(Hit::Row(_)) => {
                self.pane = Pane::List;
                self.act(if dir > 0 { Action::Down } else { Action::Up }, out);
            }
            _ => {}
        }
    }
}
