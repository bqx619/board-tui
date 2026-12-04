//! Message text to styled, wrapped lines: CommonMark with GFM tables, strikethrough and task
//! lists; mentions shown by handle (mine stand out); data blocks as cards.

use crate::icons::Icons;
use crate::text::card::card;
use crate::text::{fit, width, wrap, wrap_chars};
use crate::theme::Theme;
use board_client::blocks::parse_info;
use board_client::mentions::{find_mentions, MeTerms, MentionKind};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

pub struct Ctx<'a> {
    pub theme: &'a Theme,
    pub icons: &'a Icons,
    /// An actor ID's handle, for `@[id]` mentions.
    pub handle_of: &'a dyn Fn(&str) -> Option<String>,
    pub me: &'a MeTerms,
    /// Show data blocks as their JSON, not as cards.
    pub raw_blocks: bool,
}

/// The part of an actor ID that reads as a name, for one the board hasn't described.
pub fn short_id(id: &str) -> &str {
    id.rsplit(':').next().unwrap_or(id)
}

/// The text with each `@[id]` written as `@handle`, and the handles (lowercase) that mean me.
pub fn substitute(text: &str, handle_of: &dyn Fn(&str) -> Option<String>, me: &MeTerms) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let mut mine = Vec::new();
    let mut last = 0;
    for m in find_mentions(text) {
        let is_me = me.matches(&m);
        match &m.kind {
            MentionKind::Id(id) => {
                let h = handle_of(id).unwrap_or_else(|| short_id(id).to_string());
                out.push_str(&text[last..m.range.start]);
                out.push('@');
                out.push_str(&h);
                if is_me {
                    mine.push(h.to_lowercase());
                }
            }
            MentionKind::Handle(h) => {
                out.push_str(&text[last..m.range.end]);
                if is_me {
                    mine.push(h.to_lowercase());
                }
            }
        }
        last = m.range.end;
    }
    out.push_str(&text[last..]);
    (out, mine)
}

/// One line that says what a message is about: its first line of prose, Markdown marks taken off.
pub fn preview(text: &str, handle_of: &dyn Fn(&str) -> Option<String>, me: &MeTerms) -> String {
    let (text, _) = substitute(text, handle_of, me);
    let mut fence = false;
    let mut first_code: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("\x60\x60\x60") || t.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if fence {
            if first_code.is_none() && !t.is_empty() {
                first_code = Some(t.to_string());
            }
            continue;
        }
        if t.is_empty() || t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
            continue;
        }
        let t = t.trim_start_matches('#').trim_start_matches('>').trim_start();
        let t = ["- [ ] ", "- [x] ", "- ", "* ", "+ "].iter().find_map(|p| t.strip_prefix(p)).unwrap_or(t);
        let t = match t.split_once(". ") {
            Some((n, rest)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => rest,
            _ => t,
        };
        return strip_inline(t);
    }
    first_code.unwrap_or_default()
}

/// `[text](url)` → text; drops `**`, `__`, backticks.
fn strip_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        match after.find("](").and_then(|close| after[close + 2..].find(')').map(|end| (close, close + 2 + end))) {
            Some((close, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('\x60', "")
}

struct Table {
    rows: Vec<Vec<String>>,
    head: usize,
    row: Vec<String>,
    cell: String,
}

struct R<'a, 'c> {
    c: &'a Ctx<'c>,
    width: usize,
    mine: Vec<String>,
    out: Vec<Line<'static>>,
    spans: Vec<Span<'static>>,
    styles: Vec<Style>,
    quote: usize,
    /// Each open list: its next number (ordered) and its items' indent.
    lists: Vec<(Option<u64>, usize)>,
    marker: Option<String>,
    code: Option<(String, String)>,
    table: Option<Table>,
    gap: bool,
    soft: bool,
}

impl R<'_, '_> {
    fn style(&self) -> Style {
        self.styles.iter().fold(self.c.theme.text(), |acc, s| acc.patch(*s))
    }

    fn quote_prefix(&self) -> Vec<Span<'static>> {
        (0..self.quote).map(|_| Span::styled(self.c.icons.quote, self.c.theme.dim())).collect()
    }

    fn prefixes(&mut self) -> (Vec<Span<'static>>, Vec<Span<'static>>) {
        let base = self.quote_prefix();
        let outer: usize = self.lists.iter().rev().skip(1).map(|(_, w)| *w).sum();
        let inner = self.lists.last().map_or(0, |(_, w)| *w);
        let mut first = base.clone();
        let mut rest = base;
        if outer > 0 {
            first.push(Span::raw(" ".repeat(outer)));
            rest.push(Span::raw(" ".repeat(outer)));
        }
        match self.marker.take() {
            Some(m) => first.push(Span::styled(fit(&m, inner), self.c.theme.muted())),
            None if inner > 0 => first.push(Span::raw(" ".repeat(inner))),
            None => {}
        }
        if inner > 0 {
            rest.push(Span::raw(" ".repeat(inner)));
        }
        (first, rest)
    }

    fn open_gap(&mut self) {
        if self.gap && !self.out.is_empty() {
            let p = self.quote_prefix();
            self.out.push(Line::from(p));
        }
        self.gap = false;
    }

    fn flush(&mut self) {
        if self.spans.is_empty() && self.marker.is_none() {
            return;
        }
        self.open_gap();
        let (first, rest) = self.prefixes();
        let spans = std::mem::take(&mut self.spans);
        let lines = wrap(&spans, self.width, &first, &rest);
        self.out.extend(lines);
        self.soft = false;
    }

    fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let style = self.style();
        if self.soft {
            self.soft = false;
            let prev_wide = self.spans.last().and_then(|s| s.content.chars().last()).is_some_and(|c| width(c.encode_utf8(&mut [0; 4])) >= 2);
            let next_wide = text.chars().next().is_some_and(|c| width(c.encode_utf8(&mut [0; 4])) >= 2);
            // Chinese and Japanese join lines without a space.
            if !(prev_wide && next_wide) {
                self.spans.push(Span::styled(" ", style));
            }
        }
        let mut last = 0;
        for m in find_mentions(text) {
            if m.range.start > last {
                self.spans.push(Span::styled(text[last..m.range.start].to_string(), style));
            }
            let is_me = match &m.kind {
                MentionKind::Handle(h) => self.mine.iter().any(|x| x == &h.to_lowercase()),
                MentionKind::Id(_) => self.c.me.matches(&m),
            };
            self.spans.push(Span::styled(text[m.range.clone()].to_string(), self.c.theme.mention(is_me)));
            last = m.range.end;
        }
        if last < text.len() {
            self.spans.push(Span::styled(text[last..].to_string(), style));
        }
    }

    fn end_code(&mut self, info: String, body: String) {
        self.open_gap();
        let base = self.quote_prefix();
        let indent: usize = self.lists.iter().map(|(_, w)| *w).sum();
        let mut base = base;
        if indent > 0 {
            base.push(Span::raw(" ".repeat(indent)));
        }
        let base_w: usize = base.iter().map(|s| width(&s.content)).sum();
        let avail = self.width.saturating_sub(base_w);
        if !self.c.raw_blocks
            && let Some((schema, version)) = parse_info(&info)
                && let Ok(serde_json::Value::Object(data)) = serde_json::from_str::<serde_json::Value>(&body) {
                    for l in card(&schema, version, &data, avail, self.c.theme, self.c.icons) {
                        let mut spans = base.clone();
                        spans.extend(l.spans);
                        self.out.push(Line::from(spans));
                    }
                    self.gap = true;
                    return;
                }
        let bar = Span::styled(self.c.icons.code, self.c.theme.dim());
        let code_w = avail.saturating_sub(width(self.c.icons.code)).max(4);
        let body = body.strip_suffix('\n').unwrap_or(&body);
        for line in body.split('\n') {
            for piece in wrap_chars(line, code_w) {
                let mut spans = base.clone();
                spans.push(bar.clone());
                spans.push(Span::styled(piece, self.c.theme.code_block()));
                self.out.push(Line::from(spans));
            }
        }
        self.gap = true;
    }

    fn end_table(&mut self, t: Table) {
        self.open_gap();
        let base = self.quote_prefix();
        let base_w: usize = base.iter().map(|s| width(&s.content)).sum();
        let avail = self.width.saturating_sub(base_w);
        let cols = t.rows.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            return;
        }
        let mut widths = vec![0usize; cols];
        for r in &t.rows {
            for (i, c) in r.iter().enumerate() {
                widths[i] = widths[i].max(width(c));
            }
        }
        let sep = 2;
        while widths.iter().sum::<usize>() + sep * (cols - 1) > avail {
            let (i, w) = widths.iter().enumerate().max_by_key(|(_, w)| **w).map(|(i, w)| (i, *w)).unwrap_or((0, 0));
            if w <= 3 {
                break;
            }
            widths[i] -= 1;
        }
        for (ri, r) in t.rows.iter().enumerate() {
            let mut spans = base.clone();
            let style = if ri < t.head { self.c.theme.strong() } else { self.c.theme.text() };
            for (i, w) in widths.iter().enumerate() {
                let cell = r.get(i).map_or("", String::as_str);
                spans.push(Span::styled(fit(cell, *w), style));
                if i + 1 < cols {
                    spans.push(Span::raw(" ".repeat(sep)));
                }
            }
            self.out.push(Line::from(spans));
            if ri + 1 == t.head {
                let mut spans = base.clone();
                let rule: Vec<String> = widths.iter().map(|w| self.c.icons.hline.repeat(*w)).collect();
                spans.push(Span::styled(rule.join(&" ".repeat(sep)), self.c.theme.border()));
                self.out.push(Line::from(spans));
            }
        }
        self.gap = true;
    }
}

/// A message's text as lines at most `width` cells wide.
pub fn render(text: &str, width_cells: usize, c: &Ctx<'_>) -> Vec<Line<'static>> {
    let (text, mine) = substitute(text, c.handle_of, c.me);
    let mut r = R {
        c,
        width: width_cells.max(8),
        mine,
        out: Vec::new(),
        spans: Vec::new(),
        styles: Vec::new(),
        quote: 0,
        lists: Vec::new(),
        marker: None,
        code: None,
        table: None,
        gap: false,
        soft: false,
    };
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let t = c.theme;
    for ev in Parser::new_ext(&text, opts) {
        if let Some((_, body)) = &mut r.code {
            match ev {
                Event::Text(s) => body.push_str(&s),
                Event::End(TagEnd::CodeBlock) => {
                    let (info, body) = r.code.take().unwrap_or_default();
                    r.end_code(info, body);
                }
                _ => {}
            }
            continue;
        }
        if let Some(table) = &mut r.table {
            match ev {
                Event::Text(s) | Event::Code(s) => table.cell.push_str(&s),
                Event::End(TagEnd::TableCell) => {
                    let cell = std::mem::take(&mut table.cell);
                    table.row.push(cell);
                }
                Event::End(TagEnd::TableHead) => {
                    let row = std::mem::take(&mut table.row);
                    table.rows.push(row);
                    table.head = table.rows.len();
                }
                Event::End(TagEnd::TableRow) => {
                    let row = std::mem::take(&mut table.row);
                    table.rows.push(row);
                }
                Event::End(TagEnd::Table) => {
                    if let Some(table) = r.table.take() {
                        r.end_table(table);
                    }
                }
                _ => {}
            }
            continue;
        }
        match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph => r.flush(),
                Tag::Heading { level, .. } => {
                    r.flush();
                    let s = match level {
                        HeadingLevel::H1 | HeadingLevel::H2 => t.accent().add_modifier(Modifier::BOLD),
                        _ => Style::new().add_modifier(Modifier::BOLD),
                    };
                    r.styles.push(s);
                }
                Tag::BlockQuote(_) => {
                    r.flush();
                    r.open_gap();
                    r.quote += 1;
                    r.styles.push(t.muted());
                }
                Tag::CodeBlock(kind) => {
                    r.flush();
                    let info = match kind {
                        CodeBlockKind::Fenced(i) => i.to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    r.code = Some((info, String::new()));
                }
                Tag::List(start) => {
                    r.flush();
                    if r.lists.is_empty() {
                        r.open_gap();
                    }
                    let w = match start {
                        Some(n) => format!("{n}. ").len().max(3),
                        None => 2,
                    };
                    r.lists.push((start, w));
                }
                Tag::Item => {
                    r.flush();
                    let marker = match r.lists.last_mut() {
                        Some((Some(n), _)) => {
                            let m = format!("{n}. ");
                            *n += 1;
                            m
                        }
                        _ => c.icons.bullet.to_string(),
                    };
                    r.marker = Some(marker);
                }
                Tag::Table(_) => {
                    r.flush();
                    r.table = Some(Table { rows: Vec::new(), head: 0, row: Vec::new(), cell: String::new() });
                }
                Tag::Emphasis => r.styles.push(Style::new().add_modifier(Modifier::ITALIC)),
                Tag::Strong => r.styles.push(Style::new().add_modifier(Modifier::BOLD)),
                Tag::Strikethrough => r.styles.push(Style::new().add_modifier(Modifier::CROSSED_OUT)),
                Tag::Link { .. } => r.styles.push(t.link()),
                Tag::Image { .. } => {
                    let s = r.style();
                    r.spans.push(Span::styled(format!("{} ", c.icons.attach), s));
                    r.styles.push(t.muted());
                }
                Tag::Superscript | Tag::Subscript => r.styles.push(Style::new()),
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    r.flush();
                    r.gap = true;
                }
                TagEnd::Heading(_) => {
                    r.flush();
                    r.styles.pop();
                    r.gap = true;
                }
                TagEnd::BlockQuote(_) => {
                    r.flush();
                    r.quote = r.quote.saturating_sub(1);
                    r.styles.pop();
                    r.gap = true;
                }
                TagEnd::List(_) => {
                    r.flush();
                    r.lists.pop();
                    if r.lists.is_empty() {
                        r.gap = true;
                    }
                }
                // Tight items don't separate; a loose item's paragraph asked for a gap already.
                TagEnd::Item => r.flush(),
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image | TagEnd::Superscript | TagEnd::Subscript => {
                    r.styles.pop();
                }
                _ => {}
            },
            Event::Text(s) => r.push_text(&s),
            Event::Code(s) => {
                r.soft_space();
                r.spans.push(Span::styled(s.to_string(), t.code()));
            }
            Event::InlineMath(s) | Event::DisplayMath(s) => r.push_text(&s),
            Event::Html(s) | Event::InlineHtml(s) => {
                let s = s.trim_end_matches('\n').to_string();
                r.push_text(&s);
            }
            Event::FootnoteReference(s) => r.push_text(&format!("[^{s}]")),
            Event::SoftBreak => r.soft = true,
            Event::HardBreak => {
                let s = r.style();
                r.spans.push(Span::styled("\n", s));
            }
            Event::Rule => {
                r.flush();
                r.open_gap();
                let mut spans = r.quote_prefix();
                let w = r.width.saturating_sub(spans.len() * 2);
                spans.push(Span::styled(c.icons.hline.repeat(w), t.border()));
                r.out.push(Line::from(spans));
                r.gap = true;
            }
            Event::TaskListMarker(done) => {
                let s = if done { t.good() } else { t.muted() };
                r.spans.push(Span::styled(if done { "[x] " } else { "[ ] " }, s));
            }
        }
    }
    r.flush();
    if let Some((info, body)) = r.code.take() {
        r.end_code(info, body);
    }
    r.out
}

impl R<'_, '_> {
    fn soft_space(&mut self) {
        if self.soft {
            self.soft = false;
            let s = self.style();
            self.spans.push(Span::styled(" ", s));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::IconSet;
    use crate::theme::ColorDepth;

    fn plain(lines: &[Line<'_>]) -> Vec<String> {
        lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>().trim_end().to_string()).collect()
    }

    fn ctx_render(text: &str, w: usize) -> (Vec<Line<'static>>, Theme) {
        let theme = Theme::geist_dark(ColorDepth::True);
        let icons = Icons::new(IconSet::Unicode);
        let me = MeTerms { principal: "vercel:user:u_julian".into(), handle: "julian".into() };
        let handle_of = |id: &str| match id {
            "vercel:user:u_ada" => Some("ada".to_string()),
            "vercel:user:u_julian" => Some("julian".to_string()),
            _ => None,
        };
        let c = Ctx { theme: &theme, icons: &icons, handle_of: &handle_of, me: &me, raw_blocks: false };
        (render(text, w, &c), theme.clone())
    }

    #[test]
    fn paragraphs_lists_and_quotes() {
        let (lines, _) = ctx_render("本周发布计划\n\n1. **v2.3** 灰度\n2. 迁移缓存键\n\n> 有问题直接回复", 40);
        assert_eq!(plain(&lines), ["本周发布计划", "", "1. v2.3 灰度", "2. 迁移缓存键", "", "│ 有问题直接回复"]);
    }

    #[test]
    fn cjk_soft_breaks_join_without_space() {
        let (lines, _) = ctx_render("第一行\n第二行\nand\nthen", 40);
        assert_eq!(plain(&lines), ["第一行第二行 and then"]);
    }

    #[test]
    fn mentions_resolve_and_mine_stand_out() {
        let (lines, theme) = ctx_render("@[vercel:user:u_ada] 和 @[vercel:user:u_julian] 看看", 40);
        assert_eq!(plain(&lines), ["@ada 和 @julian 看看"]);
        let me = lines[0].spans.iter().find(|s| s.content == "@julian").unwrap();
        assert_eq!(me.style, theme.mention(true));
        let ada = lines[0].spans.iter().find(|s| s.content == "@ada").unwrap();
        assert_eq!(ada.style, theme.mention(false));
    }

    #[test]
    fn code_and_cards() {
        let (lines, _) = ctx_render("x\n\n\x60\x60\x60\nlet a = 1;\n\x60\x60\x60", 40);
        assert_eq!(plain(&lines), ["x", "", "┃ let a = 1;"]);
        let (lines, _) = ctx_render("\x60\x60\x60json#git-commit@1\n{\"sha\":\"a1b2c3d4e5\",\"title\":\"fix it\"}\n\x60\x60\x60", 60);
        let text = plain(&lines);
        assert_eq!(text.len(), 3);
        assert!(text[0].starts_with("┌"));
        assert!(text[1].contains("a1b2c3d") && text[1].contains("fix it"));
    }

    #[test]
    fn tables() {
        let (lines, _) = ctx_render("| a | b |\n|---|---|\n| 1 | 22 |", 40);
        assert_eq!(plain(&lines), ["a  b", "─  ──", "1  22"]);
    }

    #[test]
    fn previews() {
        let me = MeTerms::default();
        let h = |_: &str| None;
        assert_eq!(preview("## 性能基线\n\n| x |", &h, &me), "性能基线");
        assert_eq!(preview("- [Figma](https://x) **now**", &h, &me), "Figma now");
        assert_eq!(preview("\x60\x60\x60\nError: boom\n\x60\x60\x60", &h, &me), "Error: boom");
    }
}
