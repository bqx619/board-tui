//! Structured data in a message's text: a top-level code fence whose info string is
//! `json#<name>@<version>`, holding a JSON object. A fence inside a quote, a list item, or a longer
//! fence is text (http.md, "Schemas"). Vercel's API keeps text alone, so clients find blocks here.

use crate::model::BlockView;
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct FoundBlock {
    pub schema: String,
    pub version: u32,
    /// The object, or why the fence's content isn't one.
    pub data: Result<Map<String, Value>, String>,
    /// Line range of the fence in the text, opening and closing lines included.
    pub lines: std::ops::RangeInclusive<usize>,
}

/// `json#sandbox@1` as (`sandbox`, 1).
pub fn parse_info(info: &str) -> Option<(String, u32)> {
    let rest = info.trim().strip_prefix("json#")?;
    let (name, version) = rest.split_once('@')?;
    let ok_name = name.len() <= 80
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c));
    let version: u32 = version.parse().ok().filter(|v| (1..=99_999).contains(v))?;
    ok_name.then(|| (name.to_string(), version))
}

/// An opening or closing fence line: its indentation is at most 3 spaces.
fn fence_of(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let ch = rest.chars().next().filter(|c| *c == '\x60' || *c == '~')?;
    let run = rest.chars().take_while(|c| *c == ch).count();
    if run < 3 {
        return None;
    }
    let info = &rest[run..];
    // A backtick fence's info string can't hold a backtick.
    if ch == '\x60' && info.contains('\x60') {
        return None;
    }
    Some((ch, run, info))
}

/// Every top-level schema fence in `text`, in order, with its parsed data or problem.
pub fn find_blocks(text: &str) -> Vec<FoundBlock> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let Some((ch, run, info)) = fence_of(line) else {
            i += 1;
            continue;
        };
        // Find this fence's end: the same character, at least as long, nothing after it.
        let mut end = None;
        for (j, l) in lines.iter().enumerate().skip(i + 1) {
            if let Some((c2, r2, rest)) = fence_of(l)
                && c2 == ch && r2 >= run && rest.trim().is_empty() {
                    end = Some(j);
                    break;
                }
        }
        let close = end.unwrap_or(lines.len().saturating_sub(1));
        if let Some((schema, version)) = parse_info(info) {
            let body = lines[i + 1..end.unwrap_or(lines.len())].join("\n");
            let data = match serde_json::from_str::<Value>(&body) {
                Ok(Value::Object(map)) => Ok(map),
                Ok(_) => Err("not a JSON object".to_string()),
                Err(e) => Err(e.to_string()),
            };
            out.push(FoundBlock { schema, version, data, lines: i..=close });
        }
        i = close + 1;
    }
    out
}

/// The blocks a board would show for `text`: the well-formed ones.
pub fn blocks_in(text: &str) -> Vec<BlockView> {
    find_blocks(text)
        .into_iter()
        .filter_map(|b| b.data.ok().map(|data| BlockView { schema: b.schema, version: b.version, data }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_block() {
        let text = "sandbox sbx-123 stopped\n\n\x60\x60\x60json#sandbox@1\n{ \"id\": \"sbx-123\", \"action\": \"stopped\" }\n\x60\x60\x60\nafter";
        let found = find_blocks(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].schema, "sandbox");
        assert_eq!(found[0].version, 1);
        assert_eq!(found[0].lines, 2..=4);
        assert_eq!(found[0].data.as_ref().unwrap()["id"], "sbx-123");
        assert_eq!(blocks_in(text).len(), 1);
    }

    #[test]
    fn ignores_plain_and_nested_fences() {
        let text = "\x60\x60\x60\x60\n\x60\x60\x60json#a@1\n{}\n\x60\x60\x60\n\x60\x60\x60\x60\n\x60\x60\x60rust\nfn main() {}\n\x60\x60\x60";
        assert!(find_blocks(text).is_empty());
    }

    #[test]
    fn quoted_or_indented_fences_are_text() {
        let text = "> \x60\x60\x60json#a@1\n> {}\n> \x60\x60\x60\n    \x60\x60\x60json#b@1\n    {}\n    \x60\x60\x60";
        assert!(find_blocks(text).is_empty());
    }

    #[test]
    fn reports_bad_json_and_arrays() {
        let text = "\x60\x60\x60json#a@1\n[1,2]\n\x60\x60\x60\n~~~json#b@2\n{ nope\n~~~";
        let found = find_blocks(text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].data.as_ref().unwrap_err(), "not a JSON object");
        assert!(found[1].data.is_err());
        assert!(blocks_in(text).is_empty());
    }

    #[test]
    fn info_rules() {
        assert_eq!(parse_info("json#vercel-deployment@1"), Some(("vercel-deployment".into(), 1)));
        assert_eq!(parse_info("json#Bad@1"), None);
        assert_eq!(parse_info("json#a@0"), None);
        assert_eq!(parse_info("json#a@100000"), None);
        assert_eq!(parse_info("json"), None);
    }
}
