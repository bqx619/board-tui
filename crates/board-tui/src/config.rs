//! `~/.config/board-tui/config.toml` (`$XDG_CONFIG_HOME` when set, on every system): look,
//! language, and the boards to connect to. Settings changed in the app (language, theme, density,
//! icons) are written back to it, the rest of the file left as it is.

use crate::app::board::{BoardView, Group, ViewName};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub lang: Option<String>,
    pub theme: Option<String>,
    pub icons: Option<String>,
    pub ambiguous_width: Option<String>,
    pub density: Option<String>,
    /// "board" (the default) or "chat": the tab to start on.
    pub layout: Option<String>,
    /// Clicks and the wheel (on unless false; Shift-drag still selects text in most terminals).
    pub mouse: Option<bool>,
    pub default: Option<String>,
    pub connections: Vec<Connection>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Connection {
    pub name: String,
    /// "official" (Vercel's hosted boards), "custom" (any server speaking the Board protocol), or "demo".
    pub backend: String,
    pub team: Option<String>,
    pub board: Option<String>,
    pub url: Option<String>,
    pub token: Option<String>,
    pub token_env: Option<String>,
    pub token_cmd: Option<String>,
    pub profile: Option<String>,
    pub avatar: Option<String>,
    /// The board layout's tabs; the first is where it starts.
    pub views: Vec<ViewConfig>,
}

/// One `[[connections.views]]`.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewConfig {
    pub name: String,
    /// "task", "channel", or "label:<key>".
    pub group: String,
    /// A channel, a subtree ("www/"), or every channel (empty).
    pub scope: Option<String>,
    pub exclude: Vec<String>,
    pub columns: Vec<String>,
    pub show_empty: bool,
}

/// Tabs 1–9 are the views, and the chat is the last.
pub const MAX_VIEWS: usize = 8;

impl Connection {
    /// The connection's views, checked; the built-in ones when it names none.
    pub fn board_views(&self) -> Result<Vec<BoardView>, String> {
        if self.views.is_empty() {
            return Ok(BoardView::builtin());
        }
        if self.views.len() > MAX_VIEWS {
            return Err(format!("connection {:?}: at most {MAX_VIEWS} views (tabs 1–9, the last is the chat)", self.name));
        }
        self.views
            .iter()
            .map(|v| {
                if v.name.trim().is_empty() {
                    return Err(format!("connection {:?}: every view needs a name", self.name));
                }
                let group = Group::parse(&v.group).map_err(|e| format!("view {:?}: {e}", v.name))?;
                Ok(BoardView { name: ViewName::Text(v.name.clone()), group, scope: v.scope.clone().unwrap_or_default(), exclude: v.exclude.clone(), columns: v.columns.clone(), show_empty: v.show_empty })
            })
            .collect()
    }
}

/// `$XDG_CONFIG_HOME/board-tui/config.toml`, else `~/.config/board-tui/config.toml` (macOS and
/// Windows too: one place to look, as most terminal tools do).
pub fn default_path() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = var("XDG_CONFIG_HOME").or_else(|| var("HOME").or_else(|| var("USERPROFILE")).map(|h| h.join(".config")))?;
    Some(base.join("board-tui").join("config.toml"))
}

/// What a config made by the app starts with.
const NEW_FILE: &str = "# board-tui settings: https://github.com/bqx619/board-tui#configuration
# The app writes what you change in it (language, theme, density, icons); the rest is yours.
";

/// Sets one top-level setting (`lang = "en"`) in the config at `path`, keeping the rest of the file
/// as it is: comments, order, connections. A file not there yet is made, readable by you alone.
pub fn save_setting(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let old = match std::fs::read_to_string(path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(at(&e)),
    };
    let text = set_key(old.as_deref().unwrap_or(NEW_FILE), key, value);
    // Never write what the next run couldn't read.
    toml::from_str::<Config>(&text).map_err(|e| at(&e))?;
    if old.is_some() {
        // In place: a link (dotfiles) stays a link, and the file keeps its mode.
        return std::fs::write(path, text).map_err(|e| at(&e));
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| at(&e))?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    use std::io::Write;
    o.open(path).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| at(&e))
}

/// `text` with the top-level `key` set to the string `value`: the line that sets it changed in
/// place (its comment kept), else a new line after the other top-level settings.
fn set_key(text: &str, key: &str, value: &str) -> String {
    let quoted = format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""));
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let first_table = lines.iter().position(|l| l.trim_start().starts_with('['));
    let top = first_table.unwrap_or(lines.len());
    if let Some(l) = lines[..top].iter_mut().find(|l| value_at(l, key).is_some()) {
        let (start, end) = value_at(l, key).unwrap_or_default();
        l.replace_range(start..end, &quoted);
    } else {
        // After the last top-level setting; with none, before the first table and the comments
        // right above it; with no table, at the end.
        let last = lines[..top].iter().rposition(|l| {
            let t = l.trim_start();
            !t.is_empty() && !t.starts_with('#')
        });
        let at = match (last, first_table) {
            (Some(i), _) => i + 1,
            (None, Some(mut i)) => {
                while i > 0 && lines[i - 1].trim_start().starts_with('#') {
                    i -= 1;
                }
                lines.insert(i, String::new());
                i
            }
            (None, None) => lines.len(),
        };
        lines.insert(at, format!("{key} = {quoted}"));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Where the value is on a line that sets `key` (`lang = "zh"  # note` → the `"zh"`).
fn value_at(line: &str, key: &str) -> Option<(usize, usize)> {
    let after = line.trim_start().strip_prefix(key)?;
    if !after.starts_with([' ', '\t', '=']) {
        return None;
    }
    let v = after.trim_start().strip_prefix('=')?.trim_start();
    let start = line.len() - v.len();
    let len = if let Some(body) = v.strip_prefix('"') {
        let mut esc = false;
        body.char_indices().find_map(|(i, c)| {
            let end = !esc && c == '"';
            esc = !esc && c == '\\';
            end.then_some(i + 2)
        })
    } else if let Some(body) = v.strip_prefix('\'') {
        body.find('\'').map(|i| i + 2)
    } else {
        v.find(|c: char| c.is_whitespace() || c == '#')
    };
    Some((start, start + len.unwrap_or(v.len())))
}

/// The config at `path`, or the default place; none there is an empty config.
pub fn load(path: Option<&Path>) -> Result<Config, String> {
    let (path, required) = match path {
        Some(p) => (p.to_path_buf(), true),
        None => match default_path() {
            Some(p) => (p, false),
            None => return Ok(Config::default()),
        },
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if !required && e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let cfg: Config = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let open = std::fs::metadata(&path).map(|m| m.permissions().mode() & 0o077 != 0).unwrap_or(false);
        if open && cfg.connections.iter().any(|c| c.token.is_some()) {
            eprintln!("board-tui: warning: {} holds a token and others can read it (chmod 600)", path.display());
        }
    }
    Ok(cfg)
}

impl Config {
    pub fn connection(&self, name: Option<&str>) -> Option<&Connection> {
        let name = name.or(self.default.as_deref());
        match name {
            Some(n) => self.connections.iter().find(|c| c.name == n),
            None => self.connections.first(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_the_documented_example() {
        let text = r#"
lang = "zh-CN"
theme = "auto"
icons = "unicode"
ambiguous_width = "auto"
density = "auto"
mouse = false
default = "acme"

[[connections]]
name = "acme"
backend = "official"
team = "team_xxx"
board = "General"
token_env = "BOARD_TOKEN"
profile = "claude"

[[connections]]
name = "self"
backend = "custom"
url = "https://board.example.com/api/board"
token_cmd = "my-minter"
"#;
        let c: Config = toml::from_str(text).unwrap();
        assert_eq!(c.connections.len(), 2);
        assert_eq!(c.connection(None).unwrap().backend, "official");
        assert_eq!(c.connection(Some("self")).unwrap().url.as_deref(), Some("https://board.example.com/api/board"));
        assert!(toml::from_str::<Config>("nope = 1").is_err(), "unknown keys are mistakes");
        assert_eq!(c.connection(None).unwrap().board_views().unwrap().len(), 2, "built-in views when none are named");
    }

    #[test]
    fn a_setting_changes_its_line_and_nothing_else() {
        let readme = "lang = \"zh-CN\"            # zh-CN | en\ntheme = \"auto\"\n\n[[connections]]\nname = \"acme\"\nbackend = \"official\"\n";
        assert_eq!(set_key(readme, "lang", "en"), readme.replace("\"zh-CN\"", "\"en\""), "in place, comment and spacing kept");
        let added = set_key(readme, "density", "compact");
        assert_eq!(added, readme.replace("theme = \"auto\"\n", "theme = \"auto\"\ndensity = \"compact\"\n"), "after the other settings");
        // Only top-level lines: not a key in a table, not a longer key, not a comment.
        let tables = "# mine\n\n# the board\n[[connections]]\nname = \"lang\"\ntheme = \"x\"\n";
        let t = set_key(tables, "theme", "nord");
        assert_eq!(t, "# mine\n\ntheme = \"nord\"\n\n# the board\n[[connections]]\nname = \"lang\"\ntheme = \"x\"\n", "before the table and its comment");
        assert_eq!(set_key("language = 1\n# lang = \"en\"\n", "lang", "en"), "language = 1\nlang = \"en\"\n# lang = \"en\"\n");
        assert_eq!(set_key("lang='zh' # x\n", "lang", "en"), "lang=\"en\" # x\n");
        assert_eq!(set_key("lang = \"a\\\"b\" # x\n", "lang", "en"), "lang = \"en\" # x\n", "escaped quote");
        assert_eq!(set_key("", "lang", "en"), "lang = \"en\"\n");
        assert_eq!(set_key("a = \"b\"", "theme", "say \"hi\""), "a = \"b\"\ntheme = \"say \\\"hi\\\"\"\n");
    }

    #[test]
    fn saving_makes_the_file_then_keeps_it() {
        let dir = std::env::temp_dir().join(format!("board-tui-config-{}", std::process::id()));
        let path = dir.join("board-tui").join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);
        save_setting(&path, "lang", "zh-CN").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "a new file is yours alone");
        }
        save_setting(&path, "theme", "catppuccin").unwrap();
        save_setting(&path, "lang", "en").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(NEW_FILE), "{text}");
        assert!(text.ends_with("lang = \"en\"\ntheme = \"catppuccin\"\n"), "{text}");
        let c = load(Some(&path)).unwrap();
        assert_eq!((c.lang.as_deref(), c.theme.as_deref()), (Some("en"), Some("catppuccin")));
        // A file it can't read is left alone.
        let broken = "lang = \"zh\"\n[[connections\n";
        std::fs::write(&path, broken).unwrap();
        assert!(save_setting(&path, "lang", "en").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_views() {
        let text = r#"
layout = "board"

[[connections]]
name = "acme"
backend = "official"

[[connections.views]]
name = "任务"
group = "task"

[[connections.views]]
name = "路线图"
group = "label:status"
scope = "roadmap"
columns = ["todo", "doing", "review", "done"]

[[connections.views]]
name = "频道"
group = "channel"
exclude = ["ci/"]
"#;
        let c: Config = toml::from_str(text).unwrap();
        let views = c.connection(None).unwrap().board_views().unwrap();
        assert_eq!(views.len(), 3);
        assert_eq!(views[1].group, Group::Label("status".into()));
        assert_eq!(views[1].one_channel(), Some("roadmap"));
        assert!(views[2].in_scope("www/errors-www") && !views[2].in_scope("ci/builds"));
        let bad = |group: &str| Connection { name: "x".into(), views: vec![ViewConfig { name: "v".into(), group: group.into(), ..Default::default() }], ..Default::default() }.board_views();
        assert!(bad("label:board.task").is_err(), "the task label is the board's own");
        assert!(bad("label:").is_err());
        assert!(bad("people").is_err());
        assert!(bad("label:status").is_ok());
    }
}
