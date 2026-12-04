//! Line wrapping by display width, for mixed Latin and CJK text.
//!
//! Latin text breaks at spaces; CJK text breaks between any two characters, as Chinese and
//! Japanese typesetting does. Line-start and line-end rules (kinsoku) keep closing punctuation
//! off the start of a line and opening punctuation off its end. A word longer than a line breaks
//! where it must. Spaces at a soft break are dropped; a `\n` always breaks.

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

struct G<'a> {
    s: &'a str,
    w: usize,
    style: Style,
}

fn is_space(s: &str) -> bool {
    s == " " || s == "\t"
}

fn is_newline(s: &str) -> bool {
    s == "\n" || s == "\r\n"
}

/// Closing punctuation and small kana: never the first thing on a line.
fn no_break_before(s: &str) -> bool {
    const CLOSE: &str = "，。、；：？！）」』】》〉〕］｝〗〙〛…‥・ー々〻ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶ,.;:?!)]}’”%％";
    s.chars().next().is_some_and(|c| CLOSE.contains(c))
}

/// Opening punctuation: never the last thing on a line.
fn no_break_after(s: &str) -> bool {
    const OPEN: &str = "（「『【《〈〔［｛〖〘〚([{‘“";
    s.chars().next().is_some_and(|c| OPEN.contains(c))
}

/// Whether a line may start at `gs[j]` (a soft break between `j-1` and `j`).
fn can_break_before(gs: &[G<'_>], j: usize) -> bool {
    let (prev, cur) = (&gs[j - 1], &gs[j]);
    if is_space(cur.s) || is_newline(cur.s) {
        return false;
    }
    if is_space(prev.s) {
        return true;
    }
    if no_break_before(cur.s) || no_break_after(prev.s) {
        return false;
    }
    prev.w >= 2 || cur.w >= 2
}

/// Wraps styled text to `width` cells. The first line starts with `first`, the rest with `rest`
/// (a list bullet and its hanging indent, a quote bar, …). An empty text gives one line, the prefix.
pub fn wrap(spans: &[Span<'_>], width: usize, first: &[Span<'static>], rest: &[Span<'static>]) -> Vec<Line<'static>> {
    let gs: Vec<G<'_>> = spans
        .iter()
        .flat_map(|sp| sp.content.graphemes(true).map(move |g| G { s: g, w: if g == "\t" { 1 } else { g.width() }, style: sp.style }))
        .collect();
    let prefix_w = |p: &[Span<'static>]| p.iter().map(|s| s.content.width()).sum::<usize>();
    let (w1, w2) = (prefix_w(first), prefix_w(rest));
    let mut out = Vec::new();
    let n = gs.len();
    let mut i = 0;
    let mut skip_spaces = false;
    loop {
        if skip_spaces {
            while i < n && is_space(gs[i].s) {
                i += 1;
            }
        }
        let is_first = out.is_empty();
        let prefix = if is_first { first } else { rest };
        let avail = width.saturating_sub(if is_first { w1 } else { w2 }).max(1);
        if i >= n {
            if is_first || !skip_spaces {
                out.push(Line::from(prefix.to_vec()));
            }
            break;
        }
        let start = i;
        let mut used = 0;
        let mut last_break: Option<usize> = None;
        let mut j = i;
        // Where this line ends, where the next starts, and whether it was a soft break.
        let (end, next, soft) = loop {
            if j >= n {
                break (n, n, false);
            }
            let g = &gs[j];
            if is_newline(g.s) {
                break (j, j + 1, false);
            }
            if j > start && can_break_before(&gs, j) {
                last_break = Some(j);
            }
            if used + g.w > avail {
                if is_space(g.s) {
                    break (j, j, true);
                }
                match last_break {
                    Some(b) if b > start => break (b, b, true),
                    _ => {
                        let b = j.max(start + 1);
                        break (b, b, true);
                    }
                }
            }
            used += g.w;
            j += 1;
        };
        let mut stop = end;
        if soft {
            while stop > start && is_space(gs[stop - 1].s) {
                stop -= 1;
            }
        }
        out.push(build(prefix, &gs[start..stop]));
        let done = next >= n && !(next == n && end < n && is_newline(gs[end].s));
        i = next;
        skip_spaces = soft;
        if done && i >= n {
            // A text ending in "\n" ends with an empty line; one that just ran out doesn't.
            break;
        }
    }
    out
}

fn build(prefix: &[Span<'static>], gs: &[G<'_>]) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = prefix.to_vec();
    let mut cur = String::new();
    let mut style: Option<Style> = None;
    for g in gs {
        if style != Some(g.style) {
            if let Some(s) = style
                && !cur.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut cur), s));
                }
            style = Some(g.style);
        }
        if g.s == "\t" { cur.push(' ') } else { cur.push_str(g.s) }
    }
    if let Some(s) = style
        && !cur.is_empty() {
            spans.push(Span::styled(cur, s));
        }
    Line::from(spans)
}

/// Plain text wrapped in one style.
pub fn wrap_plain(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    wrap(&[Span::styled(text.to_string(), style)], width, &[], &[])
}

/// Hard-wraps by cells, no word rules: for code, where every character counts.
pub fn wrap_chars(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut used = 0;
    for g in text.graphemes(true) {
        let gw = if g == "\t" { 4 } else { g.width() };
        if used + gw > width && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
            used = 0;
        }
        if g == "\t" { cur.push_str("    ") } else { cur.push_str(g) }
        used += gw;
    }
    out.push(cur);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str, width: usize) -> Vec<String> {
        wrap_plain(text, width, Style::new()).iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect()
    }

    #[test]
    fn latin_breaks_at_spaces() {
        assert_eq!(plain("the quick brown fox jumps", 10), ["the quick", "brown fox", "jumps"]);
        assert_eq!(plain("supercalifragilistic", 8), ["supercal", "ifragili", "stic"]);
    }

    #[test]
    fn cjk_breaks_anywhere_but_not_before_closing_punctuation() {
        assert_eq!(plain("这个改动要同步到分支吗", 8), ["这个改动", "要同步到", "分支吗"]);
        // "，" can't start a line: the character before it comes down with it.
        assert_eq!(plain("一二三，四五六", 6), ["一二", "三，四", "五六"]);
        // "「" can't end a line.
        assert_eq!(plain("一二「三四」", 6), ["一二", "「三", "四」"]);
    }

    #[test]
    fn mixed_text_and_no_width_overflow() {
        let lines = plain("修复 \x60BUILD_ID\x60 在缓存恢复后被覆盖的问题 and more words here", 12);
        for l in &lines {
            assert!(l.width() <= 12, "{l:?}");
        }
        assert_eq!(lines.concat().replace(' ', ""), "修复\x60BUILD_ID\x60在缓存恢复后被覆盖的问题andmorewordshere");
    }

    #[test]
    fn newlines_and_prefixes() {
        let lines = wrap(&[Span::raw("a\nb")], 10, &[Span::raw("• ")], &[Span::raw("  ")]);
        let text: Vec<String> = lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect();
        assert_eq!(text, ["• a", "  b"]);
        assert_eq!(plain("", 5), [""]);
        assert_eq!(plain("x\n", 5), ["x", ""]);
    }

    #[test]
    fn code_wraps_by_cells() {
        assert_eq!(wrap_chars("abcdef", 4), ["abcd", "ef"]);
        assert_eq!(wrap_chars("中文中文", 5), ["中文", "中文"]);
    }
}
