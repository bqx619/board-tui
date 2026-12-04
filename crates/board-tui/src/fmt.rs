//! Small formatting shared by views: relative times, lease clocks, actor names, sizes.

use crate::i18n::K;
use board_client::model::{ActorKind, ActorView};

/// "4 分钟" / "4m": how long ago, short.
pub fn ago(now: i64, then: i64) -> String {
    let s = (now - then).max(0) / 1000;
    if s < 60 {
        K::JustNow.get().to_string()
    } else if s < 3600 {
        K::MinutesShort.fill(s / 60)
    } else if s < 86_400 {
        K::HoursShort.fill(s / 3600)
    } else if s < 30 * 86_400 {
        K::DaysShort.fill(s / 86_400)
    } else {
        date(then)
    }
}

/// "4m", "3h", "2d": how long ago in the fewest cells, the same in both languages.
pub fn ago_short(now: i64, then: i64) -> String {
    let s = (now - then).max(0) / 1000;
    match s {
        s if s < 60 => "now".into(),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h", s / 3600),
        s if s < 30 * 86_400 => format!("{}d", s / 86_400),
        _ => date(then),
    }
}

/// "4 分钟前" / "4m ago".
pub fn ago_long(now: i64, then: i64) -> String {
    let short = ago(now, then);
    if (now - then) < 60_000 || (now - then) >= 30 * 86_400_000 { short } else { K::Ago.fill(short) }
}

fn date(ms: i64) -> String {
    let iso = board_client::iso_from_ms(ms);
    iso.get(5..10).unwrap_or(&iso).to_string()
}

/// "3:12": a lease's time left.
pub fn clock(ms: i64) -> String {
    let s = (ms.max(0) + 999) / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// An actor's name and what qualifies it: "claude" "via julian", "www" "(production)".
pub fn actor_label(a: &ActorView) -> (String, Option<String>) {
    let name = if a.name.is_empty() { a.handle.clone() } else { a.name.clone() };
    let name = if name.is_empty() { crate::text::markdown::short_id(&a.id).to_string() } else { name };
    let suffix = match a.kind {
        ActorKind::Agent => a.via.as_ref().map(|v| format!("via {}", v.name)),
        ActorKind::Deployment => a.via.as_ref().and_then(|v| v.environment.clone()).map(|e| format!("({e})")),
        ActorKind::External => a.platform.as_ref().map(|p| format!("· {p}")),
        _ => None,
    };
    (name, suffix)
}

pub fn bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{} KB", n / 1024)
    } else {
        format!("{:.1} MB", n as f64 / 1_048_576.0)
    }
}

/// "10.6k" for counts in tight places.
pub fn count(n: usize) -> String {
    if n < 1000 { n.to_string() } else { format!("{:.1}k", n as f64 / 1000.0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{set_lang, Lang};
    #[test]
    fn times() {
        set_lang(Lang::Zh);
        assert_eq!(ago(10 * 60_000, 6 * 60_000), "4 分钟");
        assert_eq!(ago_long(10 * 60_000, 6 * 60_000), "4 分钟前");
        set_lang(Lang::En);
        assert_eq!(ago_long(3 * 3_600_000, 0), "3h ago");
        assert_eq!(clock(192_000), "3:12");
        set_lang(Lang::Zh);
    }
}
