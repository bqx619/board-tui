//! board-tui: a terminal client for Vercel Board.

mod app;
mod config;
mod fmt;
mod i18n;
mod icons;
mod keymap;
mod persist;
mod shots;
mod term;
mod text;
mod theme;
mod ui;

use app::{App, Cmd, DensityPref, Msg, Settings, View};
use board_client::auth::{Auth, Source, TokenConfig};
use board_client::backend::Profile;
use board_client::custom::{CustomBackend, CustomConfig};
use board_client::official::{OfficialBackend, OfficialConfig};
use board_client::demo::DemoBackend;
use board_client::live::LiveItem;
use board_client::model::Me;
use board_client::{now_ms, Backend, BoardError};
use i18n::Lang;
use icons::IconSet;
use ratatui::crossterm::event;
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use ratatui::crossterm::{execute, queue};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const HELP: &str = "\
board-tui — a terminal client for Vercel Board

USAGE
  board-tui [OPTIONS]

  With no options and no connection in the config, board-tui opens your Vercel
  team's default board when you're logged in (vercel login, or BOARD_TOKEN /
  VERCEL_AUTH_TOKEN).

CONNECTION
  --demo               a built-in board with made-up people, agents and tasks
  --conn NAME          a connection from the config file
  --official           Vercel's hosted board, through Vercel's API, as your
                       vercel login (or BOARD_TOKEN / VERCEL_AUTH_TOKEN)
  --team TEAM          team ID or slug (default: VERCEL_ORG_ID, else the team
                       the Vercel CLI works in)
  --board NAME         board name or brd_ ID (default: the team's default board)
  --url URL            a board that speaks the Board protocol (custom): vb serve's
                       http://127.0.0.1:4100/api/board, or your app's mount; or a
                       Vercel board's URL as vb whoami prints it (official)
  --token-env VAR      read the token from this variable (else BOARD_TOKEN; for a
                       custom board the token vb serve or vb's Vercel login left
                       for that URL, for Vercel's your vercel login)
  --as PROFILE         post as one of your profiles (an agent name)
  --readonly           read only (the board is asked for read access alone)

LOOK
  --lang en|zh         language (default en)
  --theme THEME        auto (default: Geist, following the terminal's light or dark),
                       a family that follows it too: geist github catppuccin tokyonight
                       gruvbox solarized one nord dracula; or one variant: geist-dark
                       geist-light github-dark github-light catppuccin-mocha
                       catppuccin-latte tokyonight-night tokyonight-day gruvbox-dark
                       gruvbox-light solarized-dark solarized-light one-dark one-light
  --icons unicode|nerd|ascii
  --density auto|comfortable|compact
  --layout board|chat  start on the board (default) or the chat tab
  --no-mouse           leave the mouse to the terminal (the wheel still scrolls)
  --config FILE        config file (default ~/.config/board-tui/config.toml, or
                       $XDG_CONFIG_HOME/board-tui/config.toml). Language, theme,
                       density and icons changed in the app (: or Ctrl-K) are
                       saved there.

TOOLS
  --shots DIR          write SVG screenshots of the demo to DIR
  --bench-frames N     time N frames over the demo's 10k-message channel
  -h, --help           this help
  -V, --version        the version
";

#[derive(Default)]
struct Args {
    demo: bool,
    conn: Option<String>,
    official: bool,
    team: Option<String>,
    board: Option<String>,
    url: Option<String>,
    token_env: Option<String>,
    as_profile: Option<String>,
    readonly: bool,
    lang: Option<String>,
    theme: Option<String>,
    icons: Option<String>,
    density: Option<String>,
    layout: Option<String>,
    mouse: Option<bool>,
    config: Option<PathBuf>,
    shots: Option<PathBuf>,
    bench: Option<usize>,
}

fn parse_args() -> Result<Option<Args>, lexopt::Error> {
    use lexopt::prelude::*;
    let mut a = Args::default();
    let mut p = lexopt::Parser::from_env();
    while let Some(arg) = p.next()? {
        match arg {
            Long("demo") => a.demo = true,
            Long("conn") => a.conn = Some(p.value()?.string()?),
            Long("official") => a.official = true,
            Long("team") => a.team = Some(p.value()?.string()?),
            Long("board") => a.board = Some(p.value()?.string()?),
            Long("url") => a.url = Some(p.value()?.string()?),
            Long("token-env") => a.token_env = Some(p.value()?.string()?),
            Long("as") => a.as_profile = Some(p.value()?.string()?),
            Long("readonly") => a.readonly = true,
            Long("lang") => a.lang = Some(p.value()?.string()?),
            Long("theme") => a.theme = Some(p.value()?.string()?),
            Long("icons") => a.icons = Some(p.value()?.string()?),
            Long("density") => a.density = Some(p.value()?.string()?),
            Long("layout") => a.layout = Some(p.value()?.string()?),
            Long("mouse") => a.mouse = Some(true),
            Long("no-mouse") => a.mouse = Some(false),
            Long("config") => a.config = Some(p.value()?.parse()?),
            Long("shots") => a.shots = Some(p.value()?.parse()?),
            Long("bench-frames") => a.bench = Some(p.value()?.parse()?),
            Short('h') | Long("help") => {
                print!("{HELP}");
                return Ok(None);
            }
            Short('V') | Long("version") => {
                println!("board-tui {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            _ => return Err(arg.unexpected()),
        }
    }
    Ok(Some(a))
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(Some(a)) => a,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("board-tui: {e}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    let cfg = match config::load(args.config.as_deref()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("board-tui: {e}");
            return ExitCode::from(2);
        }
    };
    let lang = args.lang.as_deref().or(cfg.lang.as_deref()).and_then(Lang::parse).unwrap_or(Lang::En);
    i18n::set_lang(lang);
    if let Some(dir) = &args.shots {
        return shots::run(dir);
    }
    if let Some(n) = args.bench {
        return shots::bench(n);
    }
    let conn = cfg.connection(args.conn.as_deref()).cloned();
    if args.conn.is_some() && conn.is_none() {
        eprintln!("board-tui: no connection named {:?} in the config", args.conn.unwrap_or_default());
        return ExitCode::from(2);
    }
    let demo = args.demo || (args.url.is_none() && conn.as_ref().is_some_and(|c| c.backend == "demo"));
    let token_of = |c: Option<&config::Connection>| TokenConfig {
        token: c.and_then(|c| c.token.clone()),
        token_env: args.token_env.clone().or_else(|| c.and_then(|c| c.token_env.clone())),
        token_cmd: c.and_then(|c| c.token_cmd.clone()),
    };
    // Vercel's board: --official, a connection with backend = "official", or a board URL of Vercel's
    // API (as vb whoami prints it). --team and --board win over the connection's.
    let official_conn = conn.as_ref().filter(|c| c.backend == "official");
    // Nothing named (no flag, no connection): a Vercel login is enough, for the team's default board.
    let vercel_login = || !matches!(Auth::vercel(&token_of(None)).source(), Source::None);
    let official = if demo {
        None
    } else if let Some(oc) = args.url.as_deref().and_then(OfficialConfig::from_url) {
        Some(OfficialConfig { token: token_of(official_conn), readonly: args.readonly, ..oc })
    } else if args.url.is_none() && (args.official || official_conn.is_some() || (conn.is_none() && vercel_login())) {
        let c = official_conn;
        let base = c.and_then(|c| c.url.as_deref()).map_or_else(OfficialConfig::default, |u| OfficialConfig::from_url(u).unwrap_or(OfficialConfig { api: Some(u.to_string()), ..Default::default() }));
        Some(OfficialConfig {
            team: args.team.clone().or_else(|| c.and_then(|c| c.team.clone())).or(base.team),
            board: args.board.clone().or_else(|| c.and_then(|c| c.board.clone())).or(base.board),
            token: token_of(c),
            readonly: args.readonly,
            api: base.api,
        })
    } else {
        None
    };
    // A custom board: --url, or a connection that names one (its token settings come with it).
    let custom = if demo || official.is_some() {
        None
    } else if let Some(url) = &args.url {
        let c = conn.as_ref().filter(|c| c.backend == "custom" && c.url.as_deref().map(|u| u.trim_end_matches('/')) == Some(url.trim_end_matches('/')));
        Some((url.clone(), c))
    } else {
        match conn.as_ref() {
            Some(c) if c.backend == "custom" => match &c.url {
                Some(u) => Some((u.clone(), Some(c))),
                None => {
                    eprintln!("board-tui: connection {:?}: a custom board needs its url", c.name);
                    return ExitCode::from(2);
                }
            },
            _ => None,
        }
    };
    if !demo && custom.is_none() && official.is_none() {
        if let Some(c) = conn.as_ref().filter(|c| !c.backend.is_empty()) {
            eprintln!("board-tui: connection {:?}: backend {:?}: expected \"custom\", \"official\" or \"demo\"", c.name, c.backend);
        } else {
            let path = args.config.clone().or_else(config::default_path).map(|p| p.display().to_string()).unwrap_or_default();
            eprintln!(
                "board-tui: no board to connect to yet.

  Vercel Board    vercel login, then run board-tui again
                  (or set VERCEL_AUTH_TOKEN; --team / --board pick another board)
  your own board  board-tui --url https://example.com/api/board
  just looking    board-tui --demo

  Connections and settings: {path}"
            );
        }
        return ExitCode::from(2);
    }
    let profile = args.as_profile.clone().or_else(|| conn.as_ref().and_then(|c| c.profile.clone())).filter(|p| !p.is_empty()).map(|name| Profile {
        name,
        avatar: conn.as_ref().and_then(|c| c.avatar.clone()),
    });
    let depth = theme::detect_depth();
    let theme_pref = match theme::ThemePref::parse(args.theme.as_deref().or(cfg.theme.as_deref()).unwrap_or("auto")) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("board-tui: {e}");
            return ExitCode::from(2);
        }
    };
    let mouse = args.mouse.or(cfg.mouse).unwrap_or(true);
    let icons_pref = args.icons.clone().or(cfg.icons.clone()).unwrap_or_else(|| "unicode".into());
    let ambiguous = cfg.ambiguous_width.clone().unwrap_or_else(|| "auto".into());
    let density = match args.density.as_deref().or(cfg.density.as_deref()) {
        Some("compact") => DensityPref::Compact,
        Some("comfortable") => DensityPref::Comfortable,
        _ => DensityPref::Auto,
    };
    let chat_first = match args.layout.as_deref().or(cfg.layout.as_deref()) {
        None | Some("board") => false,
        Some("chat") => true,
        Some(other) => {
            eprintln!("board-tui: layout = {other:?}: expected \"board\" or \"chat\"");
            return ExitCode::from(2);
        }
    };
    // The demo has its own views (a roadmap among them) unless the config names some.
    let views = match conn.as_ref().filter(|c| !c.views.is_empty()) {
        Some(c) => match c.board_views() {
            Ok(v) => v,
            Err(e) => {
                eprintln!("board-tui: {e}");
                return ExitCode::from(2);
            }
        },
        None if demo => app::BoardView::demo(),
        None => app::BoardView::builtin(),
    };
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("board-tui: {e}");
            return ExitCode::from(1);
        }
    };
    let connected = match (official, custom) {
        (Some(cfg), _) => Some(rt.block_on(OfficialBackend::connect(cfg)).map(Backend::Official)),
        (None, Some((url, c))) => {
            let cfg = CustomConfig { url, name: c.map(|c| c.name.clone()), token: token_of(c), bypass: None, readonly: args.readonly };
            Some(rt.block_on(CustomBackend::connect(cfg)).map(Backend::Custom))
        }
        (None, None) => None,
    };
    let (backend, me, url) = match connected {
        None => (Backend::Demo(DemoBackend::new()), None, None),
        Some(Err(e)) => {
            eprintln!("board-tui: {}", explain(&e));
            return ExitCode::from(1);
        }
        Some(Ok(backend)) => {
            let url = backend.info().location;
            if profile.is_some() {
                backend.set_profile(profile.clone());
            }
            // Who I am, read before the screen changes: a token the board refuses says so here.
            let me = match rt.block_on(backend.me()) {
                Ok(me) => Some(me),
                Err(e) if e.is_transient() => None,
                Err(e) => {
                    eprintln!("board-tui: {}", explain(&e));
                    return ExitCode::from(1);
                }
            };
            (backend, me, Some(url))
        }
    };
    if url.is_none() && profile.is_some() {
        backend.set_profile(profile);
    }
    let marks = url.as_deref().and_then(persist::load);
    let config = args.config.clone().or_else(config::default_path);
    let opts = Opts { depth, theme_pref, icons_pref, ambiguous, density, readonly: args.readonly, views, chat_first, mouse, demo: url.is_none(), me, url, marks, config };
    let local = tokio::task::LocalSet::new();
    match local.block_on(&rt, run(backend, opts)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            term::leave();
            eprintln!("board-tui: {e}");
            ExitCode::from(1)
        }
    }
}

struct Opts {
    depth: theme::ColorDepth,
    theme_pref: theme::ThemePref,
    mouse: bool,
    icons_pref: String,
    ambiguous: String,
    density: DensityPref,
    readonly: bool,
    views: Vec<app::BoardView>,
    chat_first: bool,
    demo: bool,
    /// Who I am, when the board answered before the screen changed.
    me: Option<Me>,
    /// The board's URL (not for the demo): where read marks are kept.
    url: Option<String>,
    marks: Option<persist::Marks>,
    /// Where settings changed in the app go.
    config: Option<PathBuf>,
}

/// An error as the board said it, with what fixes it.
fn explain(e: &BoardError) -> String {
    let mut s = format!("{}: {}", e.code, e.message);
    if let Some(h) = &e.hint {
        s.push_str("\n  ");
        s.push_str(h);
    }
    s
}

async fn run(backend: Backend, o: Opts) -> std::io::Result<()> {
    term::install_panic_hook();
    let cfg = o.config.clone();
    let cfg = cfg.as_deref();
    let mut terminal = term::enter(o.mouse)?;
    // The terminal's background picks the variant (and is what auto's surfaces mix from).
    let probe = term::probe(o.theme_pref.follows());
    let light = probe.bg.map(theme::is_light).or_else(theme::background_is_light).unwrap_or(false);
    let theme = o.theme_pref.theme(light, probe.bg, o.depth);
    let wide = match o.ambiguous.as_str() {
        "2" => true,
        "1" => false,
        _ => probe.ambiguous_wide.unwrap_or(false),
    };
    let icons = match o.icons_pref.as_str() {
        _ if wide => IconSet::Ascii,
        "ascii" => IconSet::Ascii,
        "nerd" => IconSet::Nerd,
        _ => IconSet::Unicode,
    };
    text::set_ascii(icons == IconSet::Ascii);
    let now = now_ms();
    let settings = Settings {
        theme,
        theme_pref: o.theme_pref,
        term_light: light,
        term_bg: probe.bg,
        icons,
        density: o.density,
        readonly: o.readonly,
        paint_bg: o.theme_pref.paints(),
        view: o.demo.then(|| View::Channel("www/errors-www".into())),
        views: o.views,
        chat_first: o.chat_first,
        // Unread: what came after the last run (a week back at most), or the last hour.
        read_floor: o.marks.as_ref().map_or(now - 3_600_000, |m| m.at.max(now - 7 * 86_400_000)),
        preview_ms: 120,
    };
    let mut app = App::new(backend.caps(), backend.info(), settings, now);
    if let Some(m) = o.marks {
        app.apply_marks(m);
    }
    let mut saved = o.url.as_ref().map(|u| app.marks(u));
    let mut last_save = Instant::now();
    let size = terminal.size()?;
    app.size = (size.width, size.height);

    let (tx, mut rx) = unbounded_channel::<Msg>();
    let input_tx = tx.clone();
    std::thread::spawn(move || {
        // The background's answers (asked again on focus) arrive among the keys.
        let mut bg = term::BgReply::default();
        while let Ok(ev) = event::read() {
            let msgs = match bg.feed(ev) {
                term::Fed::Pass(evs) => evs.into_iter().map(Msg::Term).collect(),
                term::Fed::Held => vec![],
                term::Fed::Color(c) => vec![Msg::TermBg(c)],
            };
            for m in msgs {
                if input_tx.send(m).is_err() {
                    return;
                }
            }
        }
    });
    let mut live: Option<UnboundedReceiver<LiveItem>> = None;
    let cmds = match o.me {
        Some(me) => app.on_msg(Msg::Me(Ok(me))),
        None => app.start(),
    };
    exec(cmds, &backend, &tx, &mut live, cfg);
    let frame = Duration::from_millis(16);
    let mut last_draw = Instant::now() - frame;
    loop {
        app.now = now_ms();
        if app.quit {
            break;
        }
        // Read marks, at most once a minute, when they changed.
        if let (Some(url), Some(prev)) = (&o.url, &mut saved)
            && last_save.elapsed() >= Duration::from_secs(60)
        {
            last_save = Instant::now();
            let now_marks = app.marks(url);
            if now_marks.last_read != prev.last_read || now_marks.seen != prev.seen || now_marks.activity_seen != prev.activity_seen {
                let _ = persist::save(&now_marks);
                *prev = now_marks;
            }
        }
        if app.dirty && last_draw.elapsed() >= frame {
            let _ = queue!(terminal.backend_mut(), BeginSynchronizedUpdate);
            terminal.draw(|f| ui::draw(f, &app))?;
            let _ = execute!(terminal.backend_mut(), EndSynchronizedUpdate);
            app.dirty = false;
            last_draw = Instant::now();
        }
        let deadline = app.next_deadline();
        let mut wait = Duration::from_millis((deadline - app.now).max(1) as u64);
        if app.dirty {
            wait = wait.min(frame.saturating_sub(last_draw.elapsed()).max(Duration::from_millis(1)));
        }
        tokio::select! {
            m = rx.recv() => {
                let Some(m) = m else { break };
                app.now = now_ms();
                let cmds = app.on_msg(m);
                exec(cmds, &backend, &tx, &mut live, cfg);
                // Take whatever else is waiting before drawing: a burst becomes one frame.
                while let Ok(m) = rx.try_recv() {
                    let cmds = app.on_msg(m);
                    exec(cmds, &backend, &tx, &mut live, cfg);
                }
            }
            item = next_live(&mut live) => {
                match item {
                    Some(item) => {
                        app.now = now_ms();
                        let cmds = app.on_msg(Msg::Live(item));
                        exec(cmds, &backend, &tx, &mut live, cfg);
                    }
                    None => live = None,
                }
            }
            _ = tokio::time::sleep(wait) => {
                app.now = now_ms();
                if app.now >= deadline {
                    let cmds = app.tick();
                    exec(cmds, &backend, &tx, &mut live, cfg);
                }
            }
        }
    }
    term::leave();
    if let Some(url) = &o.url {
        let _ = persist::save(&app.marks(url));
    }
    Ok(())
}

async fn next_live(live: &mut Option<UnboundedReceiver<LiveItem>>) -> Option<LiveItem> {
    match live {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

fn exec(cmds: Vec<Cmd>, backend: &Backend, tx: &UnboundedSender<Msg>, live: &mut Option<UnboundedReceiver<LiveItem>>, cfg: Option<&Path>) {
    for c in cmds {
        match c {
            Cmd::StartLive(after) => *live = Some(backend.live(after)),
            Cmd::Copy(s) => term::copy(&s),
            Cmd::OpenUrl(u) => term::open_url(&u),
            Cmd::Notify { title, body } => term::notify(&title, &body),
            Cmd::AskBg => term::ask_background(),
            Cmd::SaveSetting { key, value } => {
                if let Some(path) = cfg
                    && let Err(e) = config::save_setting(path, key, &value)
                {
                    let _ = tx.send(Msg::SaveFailed(e));
                }
            }
            c => {
                let b = backend.clone();
                let tx = tx.clone();
                tokio::task::spawn_local(async move {
                    if let Some(m) = app::cmd::run(b, c).await {
                        let _ = tx.send(m);
                    }
                });
            }
        }
    }
}
