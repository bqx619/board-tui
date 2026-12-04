//! Read marks kept between runs, one file per board: `$XDG_STATE_HOME/board-tui/<host>-<hash>.json`
//! (`~/.local/state/board-tui/…`). What came after the last run is unread; a channel or card read
//! since keeps when it was read. Nothing else is kept: the board has the rest.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marks {
    /// The board these are for.
    pub url: String,
    /// When they were written: the end of the last run, near enough.
    pub at: i64,
    /// Channel → its latest activity when it was last read.
    pub last_read: HashMap<String, i64>,
    /// Card (thread root) → its latest activity when it was last opened.
    pub seen: HashMap<String, i64>,
    pub activity_seen: i64,
}

/// At most this many cards' marks are kept, the latest read.
const SEEN_MAX: usize = 5_000;

fn dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(|h| PathBuf::from(h).join(".local").join("state")))?;
    Some(base.join("board-tui"))
}

/// FNV-1a: a stable name for a URL, not a secret.
fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

pub fn path(url: &str) -> Option<PathBuf> {
    let host: String = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .take(64)
        .collect();
    Some(dir()?.join(format!("{host}-{:016x}.json", fnv(url))))
}

/// The marks kept for the board at `url`, if any.
pub fn load(url: &str) -> Option<Marks> {
    let text = std::fs::read_to_string(path(url)?).ok()?;
    let m: Marks = serde_json::from_str(&text).ok()?;
    (m.url == url).then_some(m)
}

/// Writes them (to a temporary file first, then over the old ones), readable by you alone.
pub fn save(marks: &Marks) -> std::io::Result<()> {
    let Some(path) = path(&marks.url) else { return Ok(()) };
    let mut m = marks.clone();
    if m.seen.len() > SEEN_MAX {
        let mut v: Vec<(String, i64)> = m.seen.into_iter().collect();
        v.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
        v.truncate(SEEN_MAX);
        m.seen = v.into_iter().collect();
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&m).unwrap_or_default())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_files_by_board() {
        let a = path("https://board.example.com/api/board").unwrap();
        let b = path("https://board.example.com/api/other").unwrap();
        assert_ne!(a, b);
        assert!(a.file_name().unwrap().to_string_lossy().starts_with("board.example.com-"));
        assert!(path("http://127.0.0.1:4100/api/board").unwrap().file_name().unwrap().to_string_lossy().starts_with("127.0.0.1_4100-"));
    }
}
