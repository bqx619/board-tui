//! Data blocks (`\x60\x60\x60json#name@version` fences) drawn as cards: a framed title and key/value rows.
//! Two schemas have their own layout; any other shows its first fields.

use crate::i18n::K;
use crate::icons::Icons;
use crate::text::{truncate, width};
use crate::theme::Theme;
use ratatui::text::{Line, Span};
use serde_json::{Map, Value};

fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "—".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn short_url(u: &str) -> &str {
    u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).unwrap_or(u)
}

fn short_sha(s: &str) -> String {
    s.chars().take(7).collect()
}

/// Card lines for a block, at most `max` cells wide.
pub fn card(schema: &str, version: u32, data: &Map<String, Value>, max: usize, theme: &Theme, icons: &Icons) -> Vec<Line<'static>> {
    let get = |k: &str| data.get(k).map(scalar).filter(|s| !s.is_empty());
    let (icon, title, rows): (&str, &str, Vec<(String, String)>) = match schema {
        "vercel-deployment" => {
            let mut rows = Vec::new();
            if let Some(s) = get("state").or_else(|| get("readyState")) {
                rows.push(("●".to_string(), s));
            }
            if let Some(u) = get("url") {
                rows.push((K::CardUrl.get().to_string(), short_url(&u).to_string()));
            }
            if let Some(s) = get("gitSha").or_else(|| get("sha")) {
                rows.push((K::CardSha.get().to_string(), short_sha(&s)));
            }
            (icons.card_deploy, K::CardDeployment.get(), rows)
        }
        "git-commit" => {
            let sha = get("sha").map(|s| short_sha(&s)).unwrap_or_default();
            let title = get("title").or_else(|| get("message")).unwrap_or_default();
            (icons.card_commit, K::CardCommit.get(), vec![(sha, title)])
        }
        _ => {
            let rows = data.iter().take(6).map(|(k, v)| (k.clone(), scalar(v))).collect();
            (icons.card_data, "", rows)
        }
    };
    let label = if title.is_empty() { format!("{icon} {schema}@{version}") } else { format!("{icon} {title} · {schema}@{version}") };
    let key_w = rows.iter().map(|(k, _)| width(k)).max().unwrap_or(0);
    let content_w = rows.iter().map(|(_, v)| key_w + 2 + width(v)).max().unwrap_or(0).max(width(&label) + 2);
    let inner = content_w.clamp(24, 60).min(max.saturating_sub(4)).max(8);
    let b = &icons.border;
    let border = theme.border();
    let mut out = Vec::with_capacity(rows.len() + 2);
    let label = truncate(&label, inner);
    let fill = (inner + 2).saturating_sub(width(&label) + 2);
    out.push(Line::from(vec![
        Span::styled(format!("{}{} ", b.top_left, b.horizontal_top), border),
        Span::styled(label, theme.muted()),
        Span::styled(format!(" {}{}", b.horizontal_top.repeat(fill.saturating_sub(1)), b.top_right), border),
    ]));
    for (k, v) in rows {
        let key = crate::text::fit(&k, key_w);
        let val_w = inner.saturating_sub(key_w + 2);
        let val = truncate(&v, val_w);
        let pad = inner.saturating_sub(key_w + 2 + width(&val));
        let val_style = if k == K::CardUrl.get() { theme.link() } else { theme.text() };
        out.push(Line::from(vec![
            Span::styled(format!("{} ", b.vertical_left), border),
            Span::styled(key, theme.dim()),
            Span::raw("  "),
            Span::styled(val, val_style),
            Span::raw(" ".repeat(pad)),
            Span::styled(format!(" {}", b.vertical_right), border),
        ]));
    }
    out.push(Line::from(Span::styled(format!("{}{}{}", b.bottom_left, b.horizontal_bottom.repeat(inner + 2), b.bottom_right), border)));
    out
}
