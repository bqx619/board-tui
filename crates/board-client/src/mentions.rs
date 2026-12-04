//! Mentions in a message's text, outside code: a settled `@[actor-id]` or a typed `@handle`.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MentionKind {
    /// `@[vercel:user:u_1+claude]`: what the board stores once a handle names one actor.
    Id(String),
    /// `@ada`, `@julian/claude`: a handle that named no one (or not yet settled).
    Handle(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    /// Byte range of the whole mention, `@` included.
    pub range: std::ops::Range<usize>,
    pub kind: MentionKind,
}

fn handle_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/')
}

/// Byte ranges of code in `text`: fenced blocks and inline code spans.
pub fn code_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut offset = 0;
    let mut fence: Option<(char, usize, usize)> = None; // (char, run, start)
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        let first = trimmed.chars().next();
        let run = first.map_or(0, |c| trimmed.chars().take_while(|d| *d == c).count());
        let is_fence = indent <= 3 && matches!(first, Some('\x60' | '~')) && run >= 3;
        match fence {
            Some((c, r, start)) => {
                if is_fence && first == Some(c) && run >= r && trimmed[run * c.len_utf8()..].trim().is_empty() {
                    out.push(start..offset + line.len());
                    fence = None;
                }
            }
            None if is_fence => fence = Some((first.unwrap(), run, offset)),
            None => {
                // Inline code spans: matching runs of backticks.
                let bytes = line.as_bytes();
                let mut i = 0;
                while i < bytes.len() {
                    if bytes[i] == b'\x60' {
                        let run = bytes[i..].iter().take_while(|b| **b == b'\x60').count();
                        let needle = &line[i..i + run];
                        if let Some(close) = line[i + run..].find(needle) {
                            let end = i + run + close + run;
                            out.push(offset + i..offset + end);
                            i = end;
                            continue;
                        }
                        i += run;
                        continue;
                    }
                    i += 1;
                }
            }
        }
        offset += line.len();
    }
    if let Some((_, _, start)) = fence {
        out.push(start..text.len());
    }
    out
}

/// Every mention in `text` outside code, in order.
pub fn find_mentions(text: &str) -> Vec<Mention> {
    let code = code_ranges(text);
    let in_code = |i: usize| code.iter().any(|r| r.contains(&i));
    let mut out = Vec::new();
    let mut prev: Option<char> = None;
    let mut iter = text.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        // An e-mail's `@` follows a word character; CJK text often runs straight into a mention.
        if c == '@' && !prev.is_some_and(|p| p.is_ascii_alphanumeric() || p == '_') && !in_code(i) {
            let rest = &text[i + 1..];
            if let Some(inner) = rest.strip_prefix('[') {
                if let Some(close) = inner.find(']') {
                    let id = &inner[..close];
                    if !id.is_empty() && !id.chars().any(char::is_whitespace) {
                        let end = i + 2 + close + 1;
                        out.push(Mention { range: i..end, kind: MentionKind::Id(id.to_string()) });
                        while iter.peek().is_some_and(|(j, _)| *j < end) {
                            iter.next();
                        }
                        prev = Some(']');
                        continue;
                    }
                }
            } else {
                let len: usize = rest.chars().take_while(|c| handle_char(*c)).map(char::len_utf8).sum();
                // A handle doesn't end in punctuation: "@ada." mentions ada.
                let handle = rest[..len].trim_end_matches(['.', '-', '/']);
                if !handle.is_empty() {
                    let end = i + 1 + handle.len();
                    out.push(Mention { range: i..end, kind: MentionKind::Handle(handle.to_string()) });
                    while iter.peek().is_some_and(|(j, _)| *j < end) {
                        iter.next();
                    }
                    prev = handle.chars().last();
                    continue;
                }
            }
        }
        prev = Some(c);
    }
    out
}

/// Who "me" is for mentions: you as a person, whichever profile you post as. `@julian` and
/// `@[vercel:user:u_julian]` mention you; `@julian/claude` mentions your agent, not you.
#[derive(Clone, Debug, Default)]
pub struct MeTerms {
    pub principal: String,
    pub handle: String,
}

impl MeTerms {
    pub fn matches(&self, m: &Mention) -> bool {
        match &m.kind {
            MentionKind::Id(id) => !self.principal.is_empty() && id == &self.principal,
            MentionKind::Handle(h) => !self.handle.is_empty() && h.eq_ignore_ascii_case(&self.handle),
        }
    }
    pub fn mentioned_in(&self, text: &str) -> bool {
        find_mentions(text).iter().any(|m| self.matches(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ids_and_handles() {
        let text = "over to @[vercel:user:u_julian+claude], cc @nobody. mail me@x.com";
        let found = find_mentions(text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].kind, MentionKind::Id("vercel:user:u_julian+claude".into()));
        assert_eq!(&text[found[0].range.clone()], "@[vercel:user:u_julian+claude]");
        assert_eq!(found[1].kind, MentionKind::Handle("nobody".into()));
    }

    #[test]
    fn skips_code() {
        let text = "see \x60@ada\x60 and\n\x60\x60\x60\n@bob\n\x60\x60\x60\nbut @carol";
        let found = find_mentions(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, MentionKind::Handle("carol".into()));
    }

    #[test]
    fn me_is_the_person() {
        let me = MeTerms { principal: "vercel:user:u_julian".into(), handle: "julian".into() };
        assert!(me.mentioned_in("@julian 帮忙看看"));
        assert!(me.mentioned_in("ping @[vercel:user:u_julian]"));
        assert!(!me.mentioned_in("@julian/claude look"));
        assert!(!me.mentioned_in("@[vercel:user:u_julian+claude] look"));
        assert!(me.mentioned_in("你好@julian")); // CJK text runs straight into a mention
    }
}
