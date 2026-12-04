//! The terminal: raw mode and the alternate screen, bracketed paste, focus reports, the kitty
//! keyboard protocol where there is one, the mouse (or wheel-as-arrows without it); probes for the
//! background color and for how wide ambiguous characters draw, and reads the background's answer
//! out of the key stream later on; side effects (clipboard, notifications, a browser).

use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyModifiers, KeyboardEnhancementFlags};
use ratatui::crossterm::style::Print;
use ratatui::crossterm::{cursor, execute, terminal};
use ratatui::Terminal;
use std::io::{self, Stdout, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub type Tui = Terminal<CrosstermBackend<Stdout>>;

static KITTY: AtomicBool = AtomicBool::new(false);
static ENTERED: AtomicBool = AtomicBool::new(false);
static MOUSE: AtomicBool = AtomicBool::new(false);

/// Into the alternate screen; with `mouse`, clicks and the wheel come as mouse events (Shift-drag
/// still selects text in most terminals), else the wheel sends arrow keys.
pub fn enter(mouse: bool) -> io::Result<Tui> {
    terminal::enable_raw_mode()?;
    ENTERED.store(true, Ordering::SeqCst);
    let mut out = io::stdout();
    execute!(out, terminal::EnterAlternateScreen, event::EnableBracketedPaste, event::EnableFocusChange, cursor::Hide)?;
    if mouse {
        execute!(out, event::EnableMouseCapture)?;
        MOUSE.store(true, Ordering::SeqCst);
    } else {
        // Alternate scroll: the wheel sends arrow keys, and text selection stays the terminal's.
        out.write_all(b"\x1b[?1007h")?;
    }
    if matches!(terminal::supports_keyboard_enhancement(), Ok(true)) {
        execute!(out, event::PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
        KITTY.store(true, Ordering::SeqCst);
    }
    out.flush()?;
    Terminal::new(CrosstermBackend::new(io::stdout()))
}

pub fn leave() {
    if !ENTERED.swap(false, Ordering::SeqCst) {
        return;
    }
    let mut out = io::stdout();
    if KITTY.swap(false, Ordering::SeqCst) {
        let _ = execute!(out, event::PopKeyboardEnhancementFlags);
    }
    if MOUSE.swap(false, Ordering::SeqCst) {
        let _ = execute!(out, event::DisableMouseCapture);
    } else {
        let _ = out.write_all(b"\x1b[?1007l");
    }
    let _ = execute!(out, event::DisableFocusChange, event::DisableBracketedPaste, terminal::LeaveAlternateScreen, cursor::Show);
    let _ = terminal::disable_raw_mode();
}

/// Puts the terminal back before a panic prints, so the message is readable.
pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        leave();
        prev(info);
    }));
}

pub struct Probe {
    /// The terminal draws East-Asian ambiguous characters (│ ● …) two cells wide.
    pub ambiguous_wide: Option<bool>,
    /// The background's color.
    pub bg: Option<u32>,
}

/// Asks the terminal its background (OSC 11) and draws `│` to see how wide it comes out (CSI 6n).
/// Run before the input thread starts: replies arrive as input.
pub fn probe(ask_background: bool) -> Probe {
    let mut out = io::stdout();
    if ask_background {
        let _ = out.write_all(b"\x1b]11;?\x1b\\");
    }
    let _ = execute!(out, cursor::MoveTo(0, 0), Print("│"));
    let ambiguous_wide = cursor::position().ok().map(|(x, _)| x >= 2);
    // The background reply came before the position report; crossterm read it as keys.
    let mut reply = String::new();
    while event::poll(Duration::ZERO).unwrap_or(false) {
        if let Ok(Event::Key(k)) = event::read()
            && let KeyCode::Char(c) = k.code {
                reply.push(c);
            }
    }
    let _ = execute!(out, cursor::MoveTo(0, 0), terminal::Clear(terminal::ClearType::All));
    Probe { ambiguous_wide, bg: parse_osc11(&reply) }
}

/// Asks for the background again; the answer comes through the key stream (see `BgReply`).
pub fn ask_background() {
    let mut out = io::stdout();
    let _ = out.write_all(b"\x1b]11;?\x1b\\");
    let _ = out.flush();
}

/// "rgb:0a0a/0a0a/0a0a" (or "rgba:…") → the color, by the high byte of each channel.
pub fn parse_osc11(s: &str) -> Option<u32> {
    let at = s.find("rgb")?;
    let rest = &s[at..];
    let rest = &rest[rest.find(':')? + 1..];
    let parts: Vec<u32> = rest.split('/').take(3).map(|p| u32::from_str_radix(p.get(..2).unwrap_or(p), 16).unwrap_or(0)).collect();
    if parts.len() < 3 {
        return None;
    }
    Some((parts[0] << 16) | (parts[1] << 8) | parts[2])
}

/// The background's answer, picked out of the key stream: crossterm reads "ESC ] 11;rgb:…/…/… ST"
/// as Alt-], then the characters, then Alt-\ (or Ctrl-G for BEL). Keys that turn out not to be
/// one go on as they were.
#[derive(Default)]
pub struct BgReply {
    held: Vec<Event>,
    text: String,
}

pub enum Fed {
    /// Not part of an answer: these events, in order.
    Pass(Vec<Event>),
    /// Held, maybe part of one.
    Held,
    /// An answer: the background's color.
    Color(u32),
}

impl BgReply {
    pub fn feed(&mut self, ev: Event) -> Fed {
        let key = match &ev {
            Event::Key(k) => Some((k.code, k.modifiers)),
            _ => None,
        };
        let alt = |c: char| key == Some((KeyCode::Char(c), KeyModifiers::ALT));
        if self.held.is_empty() {
            if alt(']') {
                self.held.push(ev);
                return Fed::Held;
            }
            return Fed::Pass(vec![ev]);
        }
        let end = alt('\\') || key == Some((KeyCode::Char('g'), KeyModifiers::CONTROL)) || key == Some((KeyCode::Char('\u{7}'), KeyModifiers::NONE));
        if end && self.text.starts_with("11;rgb") {
            let color = parse_osc11(&self.text);
            self.held.clear();
            self.text.clear();
            return match color {
                Some(c) => Fed::Color(c),
                None => Fed::Held,
            };
        }
        let c = match key {
            Some((KeyCode::Char(c), m)) if m.is_empty() || m == KeyModifiers::SHIFT => Some(c),
            _ => None,
        };
        let fits = c.is_some_and(|c| {
            let mut t = self.text.clone();
            t.push(c);
            const HEAD: &str = "11;rgb";
            if t.len() <= HEAD.len() { HEAD.starts_with(&t) } else { t.starts_with(HEAD) && (c.is_ascii_hexdigit() || matches!(c, '/' | ':' | 'a')) && t.len() < 48 }
        });
        if let (true, Some(c)) = (fits, c) {
            self.text.push(c);
            self.held.push(ev);
            return Fed::Held;
        }
        self.text.clear();
        let mut out = std::mem::take(&mut self.held);
        out.push(ev);
        Fed::Pass(out)
    }
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// To the clipboard, through the terminal (OSC 52): works over SSH too.
pub fn copy(text: &str) {
    let mut out = io::stdout();
    let _ = write!(out, "\x1b]52;c;{}\x07", b64(text.as_bytes()));
    let _ = out.flush();
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() && *c != ';').take(200).collect()
}

/// A desktop notification (OSC 777 and OSC 9; terminals ignore the one they don't know).
pub fn notify(title: &str, body: &str) {
    let mut out = io::stdout();
    let (t, b) = (clean(title), clean(body));
    let _ = write!(out, "\x1b]777;notify;{t};{b}\x1b\\\x1b]9;{t}: {b}\x1b\\");
    let _ = out.flush();
}

/// Opens a web link in the browser; nothing else.
pub fn open_url(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    let cmd = if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
    let _ = std::process::Command::new(cmd).arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base64_and_osc11() {
        assert_eq!(b64(b"hi!"), "aGkh");
        assert_eq!(b64(b"hi"), "aGk=");
        assert_eq!(b64("中".as_bytes()), "5Lit");
        assert_eq!(parse_osc11("]11;rgb:0a0a/0a0a/0a0a\\"), Some(0x0A0A0A));
        assert_eq!(parse_osc11("]11;rgb:ffff/ffff/fefe"), Some(0xFFFFFE));
        assert_eq!(parse_osc11("11;rgba:1e1e/1e1e/2e2e/ffff"), Some(0x1E1E2E));
        assert_eq!(parse_osc11("garbage"), None);
    }

    fn key(c: char, m: KeyModifiers) -> Event {
        Event::Key(event::KeyEvent::new(KeyCode::Char(c), m))
    }

    #[test]
    fn picks_the_background_out_of_keys() {
        let mut r = BgReply::default();
        let mut got = None;
        let mut passed = 0;
        let mut events = vec![key(']', KeyModifiers::ALT)];
        events.extend("11;rgb:fafa/f4f4/eded".chars().map(|c| key(c, KeyModifiers::NONE)));
        events.push(key('\\', KeyModifiers::ALT));
        events.push(key('j', KeyModifiers::NONE));
        for ev in events {
            match r.feed(ev) {
                Fed::Color(c) => got = Some(c),
                Fed::Pass(v) => passed += v.len(),
                Fed::Held => {}
            }
        }
        assert_eq!(got, Some(0xFAF4ED));
        assert_eq!(passed, 1, "only the j after it");
        // Alt-] then a key that isn't an answer: both go on.
        let mut r = BgReply::default();
        assert!(matches!(r.feed(key(']', KeyModifiers::ALT)), Fed::Held));
        assert!(matches!(r.feed(key('1', KeyModifiers::NONE)), Fed::Held));
        match r.feed(key('x', KeyModifiers::NONE)) {
            Fed::Pass(v) => assert_eq!(v.len(), 3),
            _ => panic!("should pass"),
        }
    }
}
