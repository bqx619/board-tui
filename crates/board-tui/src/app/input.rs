//! A text field: single-line for prompts and filters, multi-line for the composer. The cursor
//! moves by grapheme, so a CJK character or an emoji is one step; readline keys work.

use crate::text::width;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Input {
    pub text: String,
    /// Byte offset, always on a grapheme boundary.
    pub cursor: usize,
}

fn prev(text: &str, i: usize) -> usize {
    text[..i].grapheme_indices(true).next_back().map_or(0, |(p, _)| p)
}

fn next(text: &str, i: usize) -> usize {
    text[i..].graphemes(true).next().map_or(i, |g| i + g.len())
}

impl Input {
    pub fn new(s: &str) -> Input {
        Input { text: s.to_string(), cursor: s.len() }
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    pub fn insert(&mut self, s: &str) {
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    pub fn backspace(&mut self) {
        let p = prev(&self.text, self.cursor);
        self.text.replace_range(p..self.cursor, "");
        self.cursor = p;
    }

    pub fn delete(&mut self) {
        let n = next(&self.text, self.cursor);
        self.text.replace_range(self.cursor..n, "");
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..].find('\n').map_or(self.text.len(), |i| self.cursor + i)
    }

    /// Deletes back to the start of the previous word (and the spaces after it).
    pub fn kill_word(&mut self) {
        let before = &self.text[..self.cursor];
        let trimmed = before.trim_end_matches([' ', '\t']);
        let start = trimmed.rfind([' ', '\t', '\n']).map_or(0, |i| i + 1);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// Moves to the line above or below, at about the same column.
    fn vertical(&mut self, down: bool) -> bool {
        let start = self.line_start();
        let col = width(&self.text[start..self.cursor]);
        let (from, to) = if down {
            let end = self.line_end();
            if end >= self.text.len() {
                return false;
            }
            let s = end + 1;
            (s, self.text[s..].find('\n').map_or(self.text.len(), |i| s + i))
        } else {
            if start == 0 {
                return false;
            }
            let e = start - 1;
            (self.text[..e].rfind('\n').map_or(0, |i| i + 1), e)
        };
        let mut at = from;
        let mut used = 0;
        for (i, g) in self.text[from..to].grapheme_indices(true) {
            if used + width(g) > col {
                break;
            }
            used += width(g);
            at = from + i + g.len();
        }
        self.cursor = at;
        true
    }

    /// The common editing keys; whether `key` was one. Up and Down move between lines (multi-line
    /// only) and report false at the first and last line.
    pub fn handle(&mut self, key: &KeyEvent, multiline: bool) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('a') if ctrl => self.cursor = self.line_start(),
            KeyCode::Char('e') if ctrl => self.cursor = self.line_end(),
            KeyCode::Char('b') if ctrl => self.cursor = prev(&self.text, self.cursor),
            KeyCode::Char('f') if ctrl => self.cursor = next(&self.text, self.cursor),
            KeyCode::Char('k') if ctrl => {
                let end = self.line_end();
                let end = if end == self.cursor && end < self.text.len() { end + 1 } else { end };
                self.text.replace_range(self.cursor..end, "");
            }
            KeyCode::Char('u') if ctrl => {
                let start = self.line_start();
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            KeyCode::Char('w') if ctrl => self.kill_word(),
            KeyCode::Backspace if alt || ctrl => self.kill_word(),
            KeyCode::Char('h') if ctrl => self.backspace(),
            KeyCode::Char('d') if ctrl => self.delete(),
            KeyCode::Char(c) if !ctrl => {
                let mut buf = [0u8; 4];
                self.insert(c.encode_utf8(&mut buf));
            }
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete(),
            KeyCode::Left => self.cursor = prev(&self.text, self.cursor),
            KeyCode::Right => self.cursor = next(&self.text, self.cursor),
            KeyCode::Home => self.cursor = self.line_start(),
            KeyCode::End => self.cursor = self.line_end(),
            KeyCode::Up if multiline => return self.vertical(false),
            KeyCode::Down if multiline => return self.vertical(true),
            _ => return false,
        }
        true
    }

    /// The word the cursor ends, and where it starts: for completing `@handle` and `:emoji`.
    pub fn word(&self) -> (usize, &str) {
        let before = &self.text[..self.cursor];
        let start = before.rfind(|c: char| c.is_whitespace()).map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8));
        (start, &before[start..])
    }

    pub fn replace_word(&mut self, start: usize, with: &str) {
        self.text.replace_range(start..self.cursor, with);
        self.cursor = start + with.len();
    }

    /// The text hard-wrapped to `cols` cells, and the cursor's row and column in it.
    pub fn layout(&self, cols: usize) -> (Vec<String>, (usize, usize)) {
        let cols = cols.max(2);
        let mut lines = vec![String::new()];
        let mut used = 0;
        let mut cur = (0, 0);
        let mut found = false;
        for (i, g) in self.text.grapheme_indices(true) {
            if i == self.cursor {
                cur = (lines.len() - 1, used);
                found = true;
            }
            if g == "\n" || g == "\r\n" {
                lines.push(String::new());
                used = 0;
                continue;
            }
            let w = width(g);
            if used + w > cols {
                lines.push(String::new());
                used = 0;
                if i == self.cursor {
                    cur = (lines.len() - 1, 0);
                }
            }
            if let Some(l) = lines.last_mut() { l.push_str(g) }
            used += w;
        }
        if !found {
            if used >= cols {
                lines.push(String::new());
                used = 0;
            }
            cur = (lines.len() - 1, used);
        }
        (lines, cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn edits_by_grapheme() {
        let mut i = Input::new("你好👋");
        i.handle(&key(KeyCode::Backspace), false);
        assert_eq!(i.text, "你好");
        i.handle(&key(KeyCode::Left), false);
        i.handle(&key(KeyCode::Char('x')), false);
        assert_eq!(i.text, "你x好");
        i.handle(&KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL), false);
        assert_eq!(i.text, "好");
    }

    #[test]
    fn words_and_layout() {
        let i = Input::new("hi @ad");
        assert_eq!(i.word(), (3, "@ad"));
        let i = Input { text: "abcdef\ngh".into(), cursor: 9 };
        let (lines, cur) = i.layout(4);
        assert_eq!(lines, ["abcd", "ef", "gh"]);
        assert_eq!(cur, (2, 2));
        let mut v = Input { text: "abc\nde".into(), cursor: 6 };
        assert!(v.handle(&key(KeyCode::Up), true));
        assert_eq!(v.cursor, 2);
    }
}
