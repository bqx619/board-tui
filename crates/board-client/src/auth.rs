//! Where a board's token comes from, in the order `vb` looks (`packages/board/src/client/node.ts`):
//! what the connection names (`token`, `token_env`, `token_cmd`), `BOARD_TOKEN`, the token
//! `vb serve` leaves for a board on this machine, then the one `vb` minted with your Vercel login
//! and cached for its 12-hour life. With none of them a request goes without a token, for a board
//! that knows its callers another way (one behind `tailscale serve`, say).
//!
//! Vercel's own API ([`Auth::vercel`]) takes a Vercel token instead: the connection's, then
//! `BOARD_TOKEN`, `VERCEL_AUTH_TOKEN`, then your `vercel login`, which the Vercel CLI keeps in its
//! `auth.json` and refreshes itself. Never `VERCEL_TOKEN`, a name people set for other reasons.

use crate::error::{BoardError, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::sync::Mutex;

/// What a connection says about its token.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenConfig {
    /// The token itself (the config file should then be readable by you alone).
    pub token: Option<String>,
    /// A variable that holds it.
    pub token_env: Option<String>,
    /// A command that prints it, run again when the token runs out or the board refuses it.
    pub token_cmd: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Config,
    Env(String),
    Command(String),
    /// The token `vb serve` left for the board it runs on this machine.
    LocalServe(PathBuf),
    /// A token `vb` minted with your Vercel login.
    VbLogin(PathBuf),
    /// Your `vercel login`: the Vercel CLI's `auth.json`.
    VercelLogin(PathBuf),
    None,
}

pub struct Auth {
    url: String,
    source: Source,
    fixed: Option<String>,
    /// The token and when it runs out (ms).
    cached: Mutex<Option<(String, i64)>>,
}

impl Auth {
    /// Picks where the token for the board at `url` comes from. Nothing is read yet.
    pub fn resolve(url: &str, cfg: &TokenConfig) -> Auth {
        let url = url.trim_end_matches('/').to_string();
        let (source, fixed) = if let Some(named) = named(cfg) {
            named
        } else if std::env::var("BOARD_TOKEN").is_ok_and(|t| !t.trim().is_empty()) {
            (Source::Env("BOARD_TOKEN".into()), None)
        } else if let Some(p) = local_token_file(&url).filter(|p| is_loopback(&url) && p.exists()) {
            (Source::LocalServe(p), None)
        } else if let Some(p) = vb_cache_file(&url).filter(|p| p.exists()) {
            (Source::VbLogin(p), None)
        } else {
            (Source::None, None)
        };
        Auth { url, source, fixed, cached: Mutex::new(None) }
    }

    /// Picks the token for Vercel's API: the connection's, `BOARD_TOKEN`, `VERCEL_AUTH_TOKEN`, then
    /// your `vercel login`.
    pub fn vercel(cfg: &TokenConfig) -> Auth {
        let given = |v: &str| std::env::var(v).is_ok_and(|t| !t.trim().is_empty());
        let (source, fixed) = if let Some(named) = named(cfg) {
            named
        } else if given("BOARD_TOKEN") {
            (Source::Env("BOARD_TOKEN".into()), None)
        } else if given("VERCEL_AUTH_TOKEN") {
            (Source::Env("VERCEL_AUTH_TOKEN".into()), None)
        } else if let Some(p) = vercel_login_file() {
            (Source::VercelLogin(p), None)
        } else {
            (Source::None, None)
        };
        Auth { url: String::new(), source, fixed, cached: Mutex::new(None) }
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    /// Where the token came from, in words: `BOARD_TOKEN`, `token_cmd`, `vb serve`, …
    pub fn describe(&self) -> String {
        match &self.source {
            Source::Config => "token (config)".into(),
            Source::Env(v) => v.clone(),
            Source::Command(_) => "token_cmd".into(),
            Source::LocalServe(_) => "vb serve".into(),
            Source::VbLogin(_) => "vb (Vercel login)".into(),
            Source::VercelLogin(_) => "your Vercel login (vercel login)".into(),
            Source::None => "none".into(),
        }
    }

    /// Whether asking again can give another token, after the board refused one.
    pub fn refreshable(&self) -> bool {
        matches!(self.source, Source::Command(_) | Source::LocalServe(_) | Source::VbLogin(_) | Source::VercelLogin(_))
    }

    /// The token to send, or None for a board that's asked without one. `fresh` asks again
    /// rather than taking the one in hand (the board refused it).
    pub async fn token(&self, fresh: bool) -> Result<Option<String>> {
        let now = crate::now_ms();
        let mut cached = self.cached.lock().await;
        if !fresh
            && let Some((t, until)) = cached.as_ref()
            && *until - 60_000 > now
        {
            return Ok(Some(t.clone()));
        }
        if let Source::VercelLogin(p) = &self.source {
            let (token, until) = read_vercel_login(p, fresh, now).await?;
            *cached = Some((token.clone(), until));
            return Ok(Some(token));
        }
        let token = match &self.source {
            Source::None | Source::VercelLogin(_) => return Ok(None),
            Source::Config => self.fixed.clone().unwrap_or_default(),
            Source::Env(var) => std::env::var(var)
                .ok()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .ok_or_else(|| BoardError::local("no_token", format!("{var} is empty or not set")).with_hint(format!("Set {var} to the board's token.")))?,
            Source::Command(cmd) => run_command(cmd).await?,
            Source::LocalServe(p) => read_local(p, &self.url)?,
            Source::VbLogin(p) => read_vb_cache(p, &self.url, now)?,
        };
        let until = jwt_exp_ms(&token).unwrap_or(now + 5 * 60_000);
        *cached = Some((token.clone(), until));
        Ok(Some(token))
    }
}

/// The token the connection names: the token itself, a variable, or a command.
fn named(cfg: &TokenConfig) -> Option<(Source, Option<String>)> {
    let nonempty = |s: &Option<String>| s.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Some(t) = nonempty(&cfg.token) {
        Some((Source::Config, Some(t)))
    } else if let Some(var) = nonempty(&cfg.token_env) {
        Some((Source::Env(var), None))
    } else {
        nonempty(&cfg.token_cmd).map(|cmd| (Source::Command(cmd), None))
    }
}

/// `$XDG_CONFIG_HOME/board`, or `~/.config/board`: where `vb` keeps its tokens.
fn vb_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("board"))
}

fn digest32(s: &str) -> String {
    let d = Sha256::digest(s.as_bytes());
    d.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Where `vb serve` leaves the token for the board it runs at `url` (`localTokenFile`).
pub fn local_token_file(url: &str) -> Option<PathBuf> {
    Some(vb_dir()?.join("local").join(format!("{}.json", digest32(url.trim_end_matches('/')))))
}

/// Where `vb` caches the token it minted for `url` with `vercel login` (`cacheFile`).
pub fn vb_cache_file(url: &str) -> Option<PathBuf> {
    Some(vb_dir()?.join("tokens").join(format!("{}.json", digest32(url.trim_end_matches('/')))))
}

pub fn is_loopback(url: &str) -> bool {
    reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).is_some_and(|h| matches!(h.as_str(), "127.0.0.1" | "localhost" | "[::1]"))
}

fn read_local(path: &Path, url: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Saved {
        url: Option<String>,
        token: Option<String>,
    }
    let gone = || BoardError::local("no_token", format!("vb serve isn't serving {url} any more")).with_hint("Start it again (vb serve), or set BOARD_TOKEN.");
    let text = std::fs::read_to_string(path).map_err(|_| gone())?;
    let saved: Saved = serde_json::from_str(&text).map_err(|_| gone())?;
    match (saved.url, saved.token) {
        (Some(u), Some(t)) if u.trim_end_matches('/') == url => Ok(t),
        _ => Err(gone()),
    }
}

fn read_vb_cache(path: &Path, url: &str, now: i64) -> Result<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Cached {
        token: String,
        expires_at: i64,
    }
    let expired = || {
        BoardError::local("no_token", format!("the token vb minted for {url} has run out"))
            .with_hint(format!("Run vb whoami --url {url} to mint another with your Vercel login (it lasts 12 hours), or set BOARD_TOKEN."))
    };
    let text = std::fs::read_to_string(path).map_err(|_| expired())?;
    let c: Cached = serde_json::from_str(&text).map_err(|_| expired())?;
    if c.expires_at - 60_000 <= now {
        return Err(expired());
    }
    Ok(c.token)
}

/// Where the Vercel CLI keeps your login: `com.vercel.cli/auth.json` in its data directory
/// (`$XDG_DATA_HOME`, `~/.local/share`, or on macOS `~/Library/Application Support`), or an
/// older CLI's `~/.vercel` / `~/.now`. The first that's there.
pub fn vercel_login_file() -> Option<PathBuf> {
    vercel_cli_dirs().into_iter().map(|d| d.join("auth.json")).find(|p| p.is_file())
}

fn vercel_cli_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    let mut dirs = Vec::new();
    if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(x).join("com.vercel.cli"));
    }
    if let Some(h) = &home {
        if cfg!(target_os = "macos") {
            dirs.push(h.join("Library/Application Support/com.vercel.cli"));
        }
        dirs.push(h.join(".local/share/com.vercel.cli"));
        dirs.push(h.join(".vercel"));
        dirs.push(h.join(".now"));
    }
    if let Some(a) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(a).join("com.vercel.cli"));
    }
    dirs
}

/// The team the Vercel CLI works in (`vercel switch`): its `config.json`'s `currentTeam`.
pub fn vercel_cli_team() -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Config {
        current_team: Option<String>,
    }
    let dir = vercel_login_file()?.parent()?.to_path_buf();
    let c: Config = serde_json::from_str(&std::fs::read_to_string(dir.join("config.json")).ok()?).ok()?;
    c.current_team.filter(|t| !t.trim().is_empty())
}

/// The login's token and when it runs out (ms). One that has run out, or that Vercel refused
/// (`fresh`), the Vercel CLI refreshes itself: `vercel whoami` does, and the file is read again.
/// This never writes the CLI's file.
async fn read_vercel_login(path: &Path, fresh: bool, now: i64) -> Result<(String, i64)> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Saved {
        token: Option<String>,
        /// Seconds since the epoch.
        expires_at: Option<i64>,
    }
    let read = || -> Option<(String, i64)> {
        let s: Saved = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        let t = s.token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty())?;
        Some((t, s.expires_at.map_or(now + 5 * 60_000, |e| e.saturating_mul(1000))))
    };
    if !fresh
        && let Some((t, until)) = read()
        && until - 60_000 > now
    {
        return Ok((t, until));
    }
    let refreshed = refresh_vercel_login().await;
    match read() {
        Some((t, until)) if until > now => Ok((t, until)),
        _ => Err(BoardError::local("not_logged_in", match refreshed {
            Ok(()) => "your Vercel login has run out".to_string(),
            Err(why) => format!("your Vercel login has run out, and the Vercel CLI couldn't refresh it: {why}"),
        })
        .with_hint("Run vercel login.")),
    }
}

/// Asks the Vercel CLI who you are, which refreshes its login when it has run out.
async fn refresh_vercel_login() -> std::result::Result<(), String> {
    let mut c = tokio::process::Command::new(if cfg!(windows) { "vercel.cmd" } else { "vercel" });
    c.args(["whoami", "--no-color"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(60), c.output()).await.map_err(|_| "vercel whoami took over a minute".to_string())?.map_err(|e| format!("vercel: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr).lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default().to_string();
    Err(format!("vercel whoami failed ({}){}", out.status, if why.is_empty() { String::new() } else { format!(": {why}") }))
}

/// Runs `token_cmd` through the shell, with no terminal: the token is its output's last line.
async fn run_command(cmd: &str) -> Result<String> {
    let mut c = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/C", cmd]);
        c
    } else {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", cmd]);
        c
    };
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let fail = |m: String| BoardError::local("no_token", m).with_hint("token_cmd should print the board's token and exit 0.");
    let out = tokio::time::timeout(Duration::from_secs(60), c.output())
        .await
        .map_err(|_| fail(format!("token_cmd took over a minute: {cmd}")))?
        .map_err(|e| fail(format!("token_cmd: {e}")))?;
    let last = |b: &[u8]| String::from_utf8_lossy(b).lines().map(str::trim).rfind(|l| !l.is_empty()).map(str::to_string);
    if !out.status.success() {
        let why = last(&out.stderr).unwrap_or_default();
        return Err(fail(format!("token_cmd failed ({}){}", out.status, if why.is_empty() { String::new() } else { format!(": {why}") })));
    }
    last(&out.stdout).ok_or_else(|| fail("token_cmd printed nothing".into()))
}

/// When a JWT runs out, in ms; None for a token that isn't one or says nothing.
pub fn jwt_exp_ms(token: &str) -> Option<i64> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64url(payload)?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let exp = v.get("exp")?.as_f64()?;
    Some((exp * 1000.0) as i64)
}

fn base64url(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_jwt_expiry() {
        // {"alg":"none"} . {"sub":"x","exp":1700000000} .
        let t = "eyJhbGciOiJub25lIn0.eyJzdWIiOiJ4IiwiZXhwIjoxNzAwMDAwMDAwfQ.";
        assert_eq!(jwt_exp_ms(t), Some(1_700_000_000_000));
        assert_eq!(jwt_exp_ms("not-a-jwt"), None);
        assert_eq!(base64url("aGVsbG8").unwrap(), b"hello");
    }

    #[test]
    fn finds_vb_files_where_vb_puts_them() {
        // sha256("http://127.0.0.1:4100/api/board"), as node's createHash gives it.
        let want = &digest32("http://127.0.0.1:4100/api/board");
        assert_eq!(want.len(), 32);
        let p = local_token_file("http://127.0.0.1:4100/api/board/").unwrap();
        assert!(p.ends_with(format!("board/local/{want}.json")), "{}", p.display());
        assert!(is_loopback("http://127.0.0.1:4100/api/board") && is_loopback("http://localhost:3000/x") && !is_loopback("https://board.example.com"));
    }

    #[test]
    fn vercel_takes_the_connection_then_the_login() {
        let a = Auth::vercel(&TokenConfig { token: Some("vtok".into()), ..Default::default() });
        assert_eq!(a.source(), &Source::Config);
        let a = Auth::vercel(&TokenConfig { token_env: Some("SOME_VAR_THAT_IS_NOT_SET_42".into()), ..Default::default() });
        assert_eq!(a.source(), &Source::Env("SOME_VAR_THAT_IS_NOT_SET_42".into()));
        // With nothing named, never a vb token for a URL: BOARD_TOKEN, VERCEL_AUTH_TOKEN, the login, or none.
        let a = Auth::vercel(&TokenConfig::default());
        assert!(matches!(a.source(), Source::Env(_) | Source::VercelLogin(_) | Source::None), "{:?}", a.source());
    }

    #[test]
    fn the_connection_wins() {
        let cfg = TokenConfig { token: Some(" abc ".into()), token_cmd: Some("echo x".into()), ..Default::default() };
        let a = Auth::resolve("https://board.example.com/api/board", &cfg);
        assert_eq!(a.source(), &Source::Config);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        assert_eq!(rt.block_on(a.token(false)).unwrap().as_deref(), Some("abc"));
        let cmd = Auth::resolve("https://board.example.com/api/board", &TokenConfig { token_cmd: Some("echo first; echo tok-123".into()), ..Default::default() });
        assert!(cmd.refreshable());
        assert_eq!(rt.block_on(cmd.token(false)).unwrap().as_deref(), Some("tok-123"));
        let bad = Auth::resolve("https://board.example.com/api/board", &TokenConfig { token_cmd: Some("echo nope >&2; exit 3".into()), ..Default::default() });
        let e = rt.block_on(bad.token(false)).unwrap_err();
        assert!(e.message.contains("nope"), "{e:?}");
    }
}
