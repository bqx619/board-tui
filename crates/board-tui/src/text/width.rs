//! Display widths, truncation and padding, by grapheme.

use std::cell::Cell;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

thread_local! {
    static ASCII: Cell<bool> = const { Cell::new(false) };
}

/// In ASCII mode (a terminal drawing ambiguous-width characters two cells wide), cut text ends
/// with `...` instead of `…`.
pub fn set_ascii(on: bool) {
    ASCII.with(|a| a.set(on));
}

pub fn ascii() -> bool {
    ASCII.with(Cell::get)
}

pub fn ellipsis() -> &'static str {
    if ascii() { "..." } else { "…" }
}

/// Cells `s` takes.
pub fn width(s: &str) -> usize {
    s.width()
}

/// `s` cut to fit `max` cells, ending in an ellipsis when it was cut.
pub fn truncate(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    let ell = ellipsis();
    let ew = ell.width();
    if max <= ew {
        return ".".repeat(max);
    }
    let mut out = String::with_capacity(max + 3);
    let mut used = 0;
    for g in s.graphemes(true) {
        let gw = g.width();
        if used + gw > max - ew {
            break;
        }
        out.push_str(g);
        used += gw;
    }
    out.push_str(ell);
    out
}

/// `s` cut or padded with spaces to exactly `cells` wide.
pub fn fit(s: &str, cells: usize) -> String {
    let t = truncate(s, cells);
    let w = t.width();
    if w < cells { format!("{t}{}", " ".repeat(cells - w)) } else { t }
}

/// The first line of `s` that has something on it.
pub fn first_line(s: &str) -> &str {
    s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn truncates_by_cells() {
        assert_eq!(truncate("hello", 10), "hello");
        assert_eq!(truncate("hello world", 8), "hello w…");
        assert_eq!(truncate("中文标题很长", 7), "中文标…");
        assert_eq!(width(&truncate("中文标题很长", 6)), 5, "a wide character never splits");
        assert_eq!(fit("ab", 4), "ab  ");
        assert_eq!(width(&fit("中文", 3)), 3);
    }
}
