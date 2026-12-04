//! Screenshots and frame timing without a terminal: the demo board drawn into an in-memory
//! buffer, exported as SVG (`--shots DIR`), or drawn over and over and timed (`--bench-frames N`).

use crate::app::{App, Cmd, ComposeMode, Composer, Density, DensityPref, Input, Pane, Settings, View};
use crate::i18n::{self, Lang};
use crate::icons::IconSet;
use crate::keymap::Action;
use crate::theme::{ColorDepth, Theme};
use crate::ui;
use board_client::demo::DemoBackend;
use board_client::Backend;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;
use unicode_width::UnicodeWidthStr;

/// The demo board's clock in screenshots: the same picture every time.
pub const CLOCK: i64 = 1_764_600_000_000;

pub struct Demo {
    pub app: App,
    backend: Backend,
    rt: tokio::runtime::Runtime,
}

impl Demo {
    pub fn new(w: u16, h: u16, lang: Lang, dark: bool, icons: IconSet) -> Demo {
        i18n::set_lang(lang);
        crate::text::set_ascii(icons == IconSet::Ascii);
        let backend = Backend::Demo(DemoBackend::with_clock(CLOCK).instant());
        let theme = if dark { Theme::geist_dark(ColorDepth::True) } else { Theme::geist_light(ColorDepth::True) };
        let settings = Settings {
            theme,
            theme_pref: crate::theme::ThemePref::Family("geist"),
            term_light: !dark,
            term_bg: None,
            icons,
            density: DensityPref::Auto,
            readonly: false,
            paint_bg: true,
            view: Some(View::Channel("www/errors-www".into())),
            views: crate::app::BoardView::demo(),
            chat_first: false,
            read_floor: CLOCK - 3_600_000,
            preview_ms: 0,
        };
        let mut app = App::new(backend.caps(), backend.info(), settings, CLOCK);
        app.size = (w, h);
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("runtime");
        let mut d = Demo { app, backend, rt };
        let cmds = d.app.start();
        d.settle(cmds);
        // Screenshots show a connected board; the live stream itself isn't run here.
        d.app.live = board_client::live::LiveState::Live;
        d
    }

    /// Runs commands, and the ones their results ask for, until there are none.
    pub fn settle(&mut self, cmds: Vec<Cmd>) {
        let mut queue: VecDeque<Cmd> = cmds.into();
        let mut n = 0;
        while let Some(c) = queue.pop_front() {
            n += 1;
            if n > 2000 || !c.is_backend() {
                continue;
            }
            let b = self.backend.clone();
            if let Some(m) = self.rt.block_on(crate::app::cmd::run(b, c)) {
                self.app.now = CLOCK;
                queue.extend(self.app.on_msg(m));
            }
        }
    }

    /// Draws in another theme from now on (an id, a family, or "auto").
    pub fn theme(&mut self, id: &str) {
        self.app.theme_pref = crate::theme::ThemePref::parse(id).expect("a built-in theme");
        self.app.apply_theme();
        self.app.paint_bg = true;
    }

    pub fn act(&mut self, a: Action) {
        let mut out = Vec::new();
        self.app.act(a, &mut out);
        self.settle(out);
    }

    pub fn key(&mut self, code: ratatui::crossterm::event::KeyCode) {
        let mut out = Vec::new();
        self.app.on_key(ratatui::crossterm::event::KeyEvent::new(code, ratatui::crossterm::event::KeyModifiers::NONE), &mut out);
        self.settle(out);
    }

    pub fn view(&mut self, v: View) {
        let mut out = Vec::new();
        self.app.set_view(v, &mut out);
        self.app.after(&mut out);
        self.settle(out);
    }

    /// The screen, and where the cursor is when it shows.
    pub fn render(&self) -> (Buffer, Option<(u16, u16)>) {
        let (w, h) = self.app.size;
        let area = ratatui::layout::Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let cursor = ui::draw_all(&mut buf, area, &self.app);
        (buf, cursor)
    }
}

fn hex(c: Color, fallback: Color) -> String {
    let c = if c == Color::Reset { fallback } else { c };
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Black => "#000000".into(),
        Color::White | Color::Gray => "#e5e5e5".into(),
        Color::DarkGray => "#666666".into(),
        Color::Red | Color::LightRed => "#ff6166".into(),
        Color::Green | Color::LightGreen => "#62c073".into(),
        Color::Yellow | Color::LightYellow => "#f5a524".into(),
        Color::Blue | Color::LightBlue => "#52a8ff".into(),
        Color::Magenta | Color::LightMagenta => "#bf7af0".into(),
        Color::Cyan | Color::LightCyan => "#0ac7b4".into(),
        _ => "#888888".into(),
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The buffer as an SVG of a terminal: one rect per background run, one text per run of
/// same-styled narrow characters, each wide character on its own, all pinned to the cell grid.
pub fn svg(buf: &Buffer, cursor: Option<(u16, u16)>, theme: &Theme) -> String {
    const CW: f64 = 9.0;
    const CH: f64 = 20.0;
    let (w, h) = (buf.area.width, buf.area.height);
    let (fg0, bg0) = (theme.fg_rgb(), theme.bg_rgb());
    let mut s = String::new();
    let _ = write!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" xml:space="preserve" width="{}" height="{}" viewBox="0 0 {} {}"><rect width="100%" height="100%" fill="{}"/><style>text{{font-family:'JetBrains Mono','Noto Sans Mono CJK SC','Noto Emoji','Noto Sans Symbols 2','Noto Sans Math',monospace;font-size:15px;white-space:pre}}</style>"#,
        w as f64 * CW,
        h as f64 * CH,
        w as f64 * CW,
        h as f64 * CH,
        hex(bg0, bg0)
    );
    for y in 0..h {
        // Backgrounds: a wide character's covers both its cells, as in a terminal (ratatui resets
        // the cell after it).
        let mut bgs = Vec::with_capacity(w as usize);
        let mut x = 0;
        while x < w {
            let c = &buf[(x, y)];
            let bg = if c.modifier.contains(Modifier::REVERSED) { c.fg } else { c.bg };
            for _ in 0..c.symbol().width().clamp(1, 2).min((w - x) as usize) {
                bgs.push(bg);
                x += 1;
            }
        }
        let mut x = 0;
        while x < w {
            let bg = bgs[x as usize];
            if bg == Color::Reset {
                x += 1;
                continue;
            }
            let start = x;
            while x < w && bgs[x as usize] == bg {
                x += 1;
            }
            let _ = write!(s, r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#, start as f64 * CW, y as f64 * CH, (x - start) as f64 * CW, CH, hex(bg, bg0));
        }
        // Text.
        let base = y as f64 * CH + CH * 0.72;
        let mut x = 0;
        while x < w {
            let c = &buf[(x, y)];
            let sym = c.symbol();
            let sw = sym.width().max(1) as u16;
            let fg = if c.modifier.contains(Modifier::REVERSED) { if c.bg == Color::Reset { bg0 } else { c.bg } } else { c.fg };
            let attrs = |m: Modifier| {
                let mut a = String::new();
                if m.contains(Modifier::BOLD) {
                    a.push_str(r#" font-weight="700""#);
                }
                if m.contains(Modifier::ITALIC) {
                    a.push_str(r#" font-style="italic""#);
                }
                if m.contains(Modifier::DIM) {
                    a.push_str(r#" opacity="0.6""#);
                }
                match (m.contains(Modifier::UNDERLINED), m.contains(Modifier::CROSSED_OUT)) {
                    (true, true) => a.push_str(r#" text-decoration="underline line-through""#),
                    (true, false) => a.push_str(r#" text-decoration="underline""#),
                    (false, true) => a.push_str(r#" text-decoration="line-through""#),
                    _ => {}
                }
                a
            };
            if sw >= 2 {
                // As terminals do: the glyph at its own width, centered in its two cells.
                if !sym.trim().is_empty() {
                    let _ = write!(s, r#"<text x="{}" y="{base}" text-anchor="middle" font-size="17px" fill="{}"{}>{}</text>"#, (x as f64 + sw as f64 / 2.0) * CW, hex(fg, fg0), attrs(c.modifier), esc(sym));
                }
                x += sw;
                continue;
            }
            let start = x;
            let mut run = String::new();
            while x < w {
                let d = &buf[(x, y)];
                let dfg = if d.modifier.contains(Modifier::REVERSED) { if d.bg == Color::Reset { bg0 } else { d.bg } } else { d.fg };
                if d.symbol().width() >= 2 || dfg != fg || d.modifier != c.modifier {
                    break;
                }
                run.push_str(if d.symbol().is_empty() { " " } else { d.symbol() });
                x += 1;
            }
            if !run.trim().is_empty() {
                let n = x - start;
                let _ = write!(s, r#"<text x="{}" y="{base}" fill="{}" textLength="{}" lengthAdjust="spacingAndGlyphs"{}>{}</text>"#, start as f64 * CW, hex(fg, fg0), n as f64 * CW, attrs(c.modifier), esc(&run));
            }
        }
    }
    if let Some((x, y)) = cursor {
        let _ = write!(s, r#"<rect x="{}" y="{}" width="2" height="{}" fill="{}"/>"#, x as f64 * CW, y as f64 * CH + 2.0, CH - 4.0, hex(fg0, fg0));
    }
    s.push_str("</svg>");
    s
}

/// The scenes the design review looks at, each at a few sizes, languages and themes.
pub fn run(dir: &Path) -> ExitCode {
    if let Err(e) = std::fs::create_dir_all(dir) {
        eprintln!("board-tui: {}: {e}", dir.display());
        return ExitCode::from(1);
    }
    type Scene = fn(&mut Demo);
    use ratatui::crossterm::event::KeyCode;
    // ---- the board layout (the default) ----
    let board: Scene = |d| {
        d.act(Action::Right);
        d.act(Action::Down);
    };
    let board_panel: Scene = |d| {
        d.act(Action::Right);
        d.act(Action::Open);
    };
    let board_focus: Scene = |d| {
        d.act(Action::Right);
        d.act(Action::Open);
        d.act(Action::FocusNext);
        d.act(Action::Down);
    };
    let roadmap: Scene = |d| {
        d.act(Action::Tab(2));
        d.act(Action::Right);
    };
    let channels: Scene = |d| {
        d.act(Action::Tab(3));
        d.act(Action::Right);
        d.act(Action::Right);
    };
    let move_menu: Scene = |d| {
        d.act(Action::Right);
        d.act(Action::MoveTo);
    };
    let move_denied: Scene = |d| {
        d.act(Action::Right);
        d.act(Action::Right);
        d.act(Action::MoveRight);
    };
    let new_card: Scene = |d| {
        d.act(Action::Tab(2));
        d.act(Action::Right);
        d.act(Action::NewThread);
        if let Some(c) = &mut d.app.composer {
            c.input = Input::new(if i18n::lang() == Lang::En { "Board: drag to reorder (mouse)" } else { "看板：拖拽排序（鼠标）" });
        }
    };
    let no_match: Scene = |d| {
        d.act(Action::Filter);
        for c in "zzz".chars() {
            d.key(KeyCode::Char(c));
        }
        d.key(KeyCode::Enter);
    };
    let mine: Scene = |d| {
        d.act(Action::Filter);
        for c in "@me".chars() {
            d.key(KeyCode::Char(c));
        }
        d.key(KeyCode::Enter);
    };
    let readonly: Scene = |d| {
        d.app.readonly = true;
        d.act(Action::Right);
        d.act(Action::Open);
    };
    let help: Scene = |d| d.act(Action::Help);
    let palette: Scene = |d| {
        d.act(Action::Palette);
        for c in "移动".chars() {
            d.key(KeyCode::Char(c));
        }
    };
    // ---- the chat layout (the last tab) ----
    let main: Scene = |d| {
        to_chat(d);
        d.act(Action::Right);
        for _ in 0..3 {
            d.act(Action::Down);
        }
    };
    let compose: Scene = |d| {
        to_chat(d);
        d.act(Action::Right);
        d.act(Action::Bottom);
        d.act(Action::Reply);
        if let Some(c) = &mut d.app.composer {
            c.input = Input::new(if i18n::lang() == Lang::En { "@ada on it: rolling back to 9f8e7d6, then a hotfix" } else { "@ada 我来看看，先回滚到 9f8e7d6，再发一个 hotfix" });
        }
    };
    let completion: Scene = |d| {
        to_chat(d);
        d.act(Action::Right);
        d.act(Action::Reply);
        d.app.composer = Some(Composer { mode: ComposeMode::Reply { root: d.app.detail.as_ref().map(|x| x.root.clone()).unwrap_or_default(), to: None }, input: Input::new("谢谢 @"), comp: None });
        d.key(KeyCode::Char('h'));
    };
    let tasks: Scene = |d| {
        to_chat(d);
        d.view(View::Tasks);
    };
    let task_menu: Scene = |d| {
        to_chat(d);
        d.view(View::Tasks);
        for _ in 0..3 {
            d.act(Action::Down);
        }
        d.act(Action::Menu);
    };
    let activity: Scene = |d| {
        to_chat(d);
        d.view(View::Activity);
        d.act(Action::Down);
    };
    let mentions: Scene = |d| {
        to_chat(d);
        d.view(View::Mentions);
    };
    let chat_palette: Scene = |d| {
        to_chat(d);
        d.act(Action::Palette);
        for c in "err".chars() {
            d.key(KeyCode::Char(c));
        }
    };
    let dev: Scene = |d| {
        to_chat(d);
        d.view(View::Channel("dev".into()));
        d.act(Action::Down);
        d.act(Action::Right);
    };
    let narrow_detail: Scene = |d| {
        to_chat(d);
        d.act(Action::Open);
    };
    let all = vec![(Lang::Zh, true), (Lang::En, true), (Lang::Zh, false), (Lang::En, false)];
    let en = vec![(Lang::En, true)];
    let zh = vec![(Lang::Zh, true)];
    let scenes: Vec<(&str, Scene, Vec<(u16, u16)>, Vec<(Lang, bool)>)> = vec![
        ("board", board, vec![(160, 46)], all.clone()),
        ("board", board, vec![(220, 60), (120, 36), (100, 30), (80, 24), (56, 20), (120, 26), (60, 16), (40, 10)], zh.clone()),
        ("board-panel", board_panel, vec![(160, 46), (200, 50)], zh.clone()),
        ("board-panel", board_panel, vec![(160, 46)], vec![(Lang::En, true)]),
        ("board-focus", board_focus, vec![(160, 46)], zh.clone()),
        ("board-full", board_panel, vec![(120, 36), (80, 24)], zh.clone()),
        ("roadmap", roadmap, vec![(160, 46), (100, 30)], all.clone()),
        ("channels", channels, vec![(160, 46)], zh.clone()),
        ("move-menu", move_menu, vec![(160, 46), (60, 16)], zh.clone()),
        ("move-denied", move_denied, vec![(160, 46)], zh.clone()),
        ("new-card", new_card, vec![(160, 46), (100, 30)], zh.clone()),
        ("no-match", no_match, vec![(120, 36)], zh.clone()),
        ("mine", mine, vec![(160, 46)], zh.clone()),
        ("readonly", readonly, vec![(160, 46)], zh.clone()),
        ("help", help, vec![(120, 40), (60, 16)], zh.clone()),
        ("palette", palette, vec![(160, 46), (60, 16)], zh.clone()),
        ("chat", main, vec![(160, 46), (120, 36), (90, 30), (80, 24), (60, 20)], zh.clone()),
        ("chat", main, vec![(160, 46)], vec![(Lang::En, true), (Lang::Zh, false)]),
        ("chat-compose", compose, vec![(160, 46)], zh.clone()),
        ("chat-compose", compose, vec![(160, 46)], en.clone()),
        ("new-card", new_card, vec![(160, 46)], en.clone()),
        ("help", help, vec![(120, 40)], en.clone()),
        ("chat-complete", completion, vec![(160, 46)], zh.clone()),
        ("chat-dev", dev, vec![(160, 46)], zh.clone()),
        ("chat-tasks", tasks, vec![(160, 46)], zh.clone()),
        ("chat-task-menu", task_menu, vec![(160, 46)], zh.clone()),
        ("chat-activity", activity, vec![(160, 46)], zh.clone()),
        ("chat-mentions", mentions, vec![(160, 46)], zh.clone()),
        ("chat-palette", chat_palette, vec![(160, 46)], zh.clone()),
        ("chat-narrow", narrow_detail, vec![(80, 26)], zh.clone()),
    ];
    let mut written = 0;
    let mut save = |name: String, d: &Demo| -> bool {
        let (buf, cursor) = d.render();
        let file = dir.join(name);
        if let Err(e) = std::fs::write(&file, svg(&buf, cursor, &d.app.theme)) {
            eprintln!("board-tui: {}: {e}", file.display());
            return false;
        }
        written += 1;
        true
    };
    for (name, scene, sizes, variants) in scenes {
        for (w, h) in sizes {
            for &(lang, dark) in &variants {
                let mut d = Demo::new(w, h, lang, dark, IconSet::Unicode);
                scene(&mut d);
                let file = format!("{name}-{w}x{h}-{}-{}.svg", if lang == Lang::Zh { "zh" } else { "en" }, if dark { "dark" } else { "light" });
                if !save(file, &d) {
                    return ExitCode::from(1);
                }
            }
        }
    }
    // ASCII fallback, both layouts.
    for (name, scene) in [("board", board), ("chat", main)] {
        let mut d = Demo::new(120, 36, Lang::Zh, true, IconSet::Ascii);
        scene(&mut d);
        if !save(format!("ascii-{name}-120x36-zh-dark.svg"), &d) {
            return ExitCode::from(1);
        }
    }
    // Every built-in theme, on the board; and the picker.
    for p in crate::theme::PALETTES {
        let mut d = Demo::new(120, 30, Lang::Zh, p.dark, IconSet::Unicode);
        d.theme(p.id);
        board(&mut d);
        if !save(format!("theme-{}-120x30.svg", p.id), &d) {
            return ExitCode::from(1);
        }
    }
    // A few in English, for the English README.
    for p in crate::theme::PALETTES.iter().filter(|p| ["catppuccin-mocha", "tokyonight-night", "gruvbox-dark", "github-light"].contains(&p.id)) {
        let mut d = Demo::new(120, 30, Lang::En, p.dark, IconSet::Unicode);
        d.theme(p.id);
        board(&mut d);
        if !save(format!("theme-{}-120x30-en.svg", p.id), &d) {
            return ExitCode::from(1);
        }
    }
    let mut d = Demo::new(160, 46, Lang::Zh, true, IconSet::Unicode);
    board(&mut d);
    d.act(Action::Palette);
    for c in "主题".chars() {
        d.key(KeyCode::Char(c));
    }
    d.key(KeyCode::Enter);
    d.key(KeyCode::Down);
    if !save("themes-160x46-zh-dark.svg".into(), &d) {
        return ExitCode::from(1);
    }
    let d = Demo::new(120, 26, Lang::Zh, true, IconSet::Unicode);
    assert_eq!(d.app.density(), Density::Compact);
    i18n::set_lang(Lang::Zh);
    crate::text::set_ascii(false);
    println!("{written} screenshots in {}", dir.display());
    ExitCode::SUCCESS
}

/// To the chat layout: the tab after the board's views.
pub fn to_chat(d: &mut Demo) {
    let n = d.app.views.len() as u8 + 1;
    d.act(Action::Tab(n));
}

fn stats(mut v: Vec<u128>) -> String {
    v.sort_unstable();
    let p = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
    format!("p50 {}µs  p95 {}µs  p99 {}µs  max {}µs", p(0.5), p(0.95), p(0.99), v[v.len() - 1])
}

fn rss_mb() -> String {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS:")).map(|l| l.split_whitespace().nth(1).unwrap_or("0").parse::<u64>().unwrap_or(0)))
        .map_or_else(|| "?".into(), |kb| format!("{:.1} MB", kb as f64 / 1024.0))
}

/// Draws N frames of the 10k-message channel, a 1,000-reply thread, and boards of 2,000 cards, and
/// reports times.
pub fn bench(n: usize) -> ExitCode {
    let n = n.max(10);
    let t0 = Instant::now();
    let mut d = Demo::new(200, 60, Lang::Zh, true, IconSet::Unicode);
    // Boards over the CI channel's 2,000 builds: by channel, and by status (passed / failed).
    d.app.views.push(crate::app::BoardView { scope: "ci/".into(), ..crate::app::BoardView::new(crate::app::board::ViewName::Text("ci".into()), crate::app::board::Group::Channel) });
    d.app.views.push(crate::app::BoardView { scope: "ci/".into(), ..crate::app::BoardView::new(crate::app::board::ViewName::Text("ci status".into()), crate::app::board::Group::Label("status".into())) });
    to_chat(&mut d);
    d.view(View::Channel("ci/builds".into()));
    // Read the whole channel: 2,000 threads, 8,000 replies.
    for _ in 0..60 {
        let older = d.app.store.channel("ci/builds").and_then(|c| c.older.clone());
        let Some(before) = older else { break };
        d.settle(vec![Cmd::LoadThreads { channel: "ci/builds".into(), before: Some(before) }]);
    }
    let roots: Vec<String> = d.app.store.channel_threads("ci/builds").to_vec();
    for r in &roots {
        d.settle(vec![Cmd::LoadThread(r.clone())]);
    }
    let load = t0.elapsed();
    let s = d.app.store.stats();
    println!("loaded {} messages, {} threads in {:.0?} · rss {}", s.messages, s.threads, load, rss_mb());
    let mut term = Terminal::new(TestBackend::new(200, 60)).expect("terminal");
    let mut times = Vec::with_capacity(n);
    for i in 0..n {
        d.act(if i % 200 < 100 { Action::Down } else { Action::Up });
        let t = Instant::now();
        term.draw(|f| ui::draw(f, &d.app)).expect("draw");
        times.push(t.elapsed().as_micros());
    }
    println!("chat · ci/builds list, 200×60, {n} frames: {}", stats(times));
    for (tab, label) in [(1u8, "board · tasks"), (4, "board · ci by channel (2,000 cards)"), (5, "board · ci by status (2,000 cards)")] {
        d.act(Action::Tab(tab));
        let mut warm = Vec::with_capacity(n);
        let mut cold = Vec::with_capacity(n);
        for i in 0..n {
            d.act(if i % 200 < 100 { Action::Down } else { Action::Up });
            let t = Instant::now();
            term.draw(|f| ui::draw(f, &d.app)).expect("draw");
            warm.push(t.elapsed().as_micros());
            // As if the feed had changed something: the columns grouped again.
            d.app.fb.borrow_mut().board_cache = None;
            let t = Instant::now();
            term.draw(|f| ui::draw(f, &d.app)).expect("draw");
            cold.push(t.elapsed().as_micros());
        }
        println!("{label}, 200×60, {n} frames: {}", stats(warm));
        println!("{label}, regrouped every frame: {}", stats(cold));
    }
    to_chat(&mut d);
    d.view(View::Channel("dev".into()));
    let load_test = d.app.store.channel_threads("dev").iter().find(|r| d.app.store.reply_count(r) >= 1000).cloned();
    if let Some(root) = load_test {
        let mut out = Vec::new();
        d.app.open_thread(&root, true, None, &mut out);
        d.settle(out);
        d.app.pane = Pane::Detail;
        let mut times = Vec::with_capacity(n);
        for i in 0..n {
            d.act(if i % 400 < 200 { Action::Down } else { Action::Up });
            let t = Instant::now();
            term.draw(|f| ui::draw(f, &d.app)).expect("draw");
            times.push(t.elapsed().as_micros());
        }
        println!("chat · 1,000-reply thread, 200×60, {n} frames: {}", stats(times));
    }
    println!("rss after: {}", rss_mb());
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::board::{ColKind, Group, TASK_ORDER};
    use crate::app::{Hit, Msg, Overlay, TaskAct};
    use crate::theme::ThemePref;
    use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use crate::i18n::K;
    use board_client::backend::TaskOp;
    use board_client::model::TaskState;
    use ratatui::crossterm::event::Event;

    fn demo(w: u16, h: u16) -> Demo {
        Demo::new(w, h, Lang::Zh, true, IconSet::Unicode)
    }

    /// The screen's rows as text, a wide character once.
    fn rows(buf: &Buffer) -> Vec<String> {
        (0..buf.area.height)
            .map(|y| {
                let mut s = String::new();
                let mut x = 0;
                while x < buf.area.width {
                    let sym = buf[(x, y)].symbol();
                    s.push_str(sym);
                    x += sym.width().max(1) as u16;
                }
                s
            })
            .collect()
    }

    fn resize(d: &mut Demo, w: u16, h: u16) {
        let out = d.app.on_msg(Msg::Term(Event::Resize(w, h)));
        d.settle(out);
    }

    fn mouse(d: &mut Demo, kind: MouseEventKind, x: u16, y: u16) {
        let _ = d.render();
        let out = d.app.on_msg(Msg::Term(Event::Mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE })));
        d.settle(out);
    }

    fn click(d: &mut Demo, (x, y): (u16, u16)) {
        mouse(d, MouseEventKind::Down(MouseButton::Left), x, y);
    }

    /// Where something answering `want` is on screen (inside it, a cell in).
    fn spot(d: &Demo, want: impl Fn(&Hit) -> bool) -> (u16, u16) {
        let _ = d.render();
        let fb = d.app.fb.borrow();
        let (r, _) = fb.hits.iter().rev().find(|(_, h)| want(h)).unwrap_or_else(|| panic!("not on screen: {:?}", fb.hits.iter().map(|x| &x.1).collect::<Vec<_>>()));
        (r.x + r.width.min(2) - 1, r.y)
    }

    #[test]
    fn the_mouse_works_the_board() {
        let mut d = demo(160, 46);
        // One click selects a card; another on it opens it.
        let at = spot(&d, |h| *h == Hit::Card { col: 2, idx: 1 });
        click(&mut d, at);
        let p = d.app.bpos();
        assert_eq!((p.col, p.idx), (2, 1), "selected");
        assert!(d.app.detail.is_none(), "one click doesn't open");
        d.app.now += 5_000;
        click(&mut d, at);
        assert_eq!(d.app.detail.as_ref().map(|x| x.root.clone()), d.app.board_card(), "the second click opens it");
        // In the panel: a click focuses it; the wheel scrolls it.
        let at = spot(&d, |h| *h == Hit::Detail);
        click(&mut d, at);
        assert_eq!(d.app.pane, Pane::Detail);
        // A column's head selects the column; the wheel over a column moves down it.
        let at = spot(&d, |h| *h == Hit::Head(1));
        click(&mut d, at);
        assert_eq!((d.app.pane, d.app.bpos().col, d.app.bpos().idx), (Pane::List, 1, 0));
        mouse(&mut d, MouseEventKind::ScrollDown, at.0, at.1 + 3);
        assert_eq!(d.app.bpos().idx, 1, "the wheel steps through the column");
        // Hints are buttons: m opens the move menu; a click outside closes it, on an entry picks it.
        let at = spot(&d, |h| *h == Hit::Key(Action::MoveTo));
        click(&mut d, at);
        assert!(matches!(d.app.overlay, Some(Overlay::Menu { .. })), "m from the footer");
        click(&mut d, (1, 44));
        assert!(d.app.overlay.is_none(), "a click outside closes it");
        // Tabs.
        let at = spot(&d, |h| *h == Hit::Tab(1));
        click(&mut d, at);
        assert_eq!(d.app.tab, 1);
        let at = spot(&d, |h| *h == Hit::Tab(3));
        click(&mut d, at);
        assert!(!d.app.on_board(), "the chat tab");
        // The chat: a sidebar entry opens its view, a row selects, again opens.
        let at = spot(&d, |h| matches!(h, Hit::Side(k) if *k > 4));
        click(&mut d, at);
        assert!(matches!(d.app.view, crate::app::View::Channel(_)));
        let at = spot(&d, |h| *h == Hit::Row(1));
        click(&mut d, at);
        assert_eq!((d.app.pane, d.app.pos().sel), (Pane::List, 1));
        d.app.now += 5_000;
        click(&mut d, at);
        assert!(d.app.detail.is_some());
    }

    #[test]
    fn the_mouse_picks_from_overlays() {
        let mut d = demo(160, 46);
        d.act(Action::Palette);
        for c in "主题".chars() {
            d.key(KeyCode::Char(c));
        }
        d.key(KeyCode::Enter);
        let Some(Overlay::Palette { items, .. }) = &d.app.overlay else { panic!("the theme picker") };
        assert_eq!(items.len(), 1 + 7 + crate::theme::PALETTES.len(), "auto, the families that switch, every variant");
        // Typed down to one, then clicked.
        for c in "dracula".chars() {
            d.key(KeyCode::Char(c));
        }
        let Some(Overlay::Palette { items, shown, .. }) = &d.app.overlay else { panic!("still open") };
        let k = shown.iter().position(|&i| items[i].label == "Dracula").expect("Dracula is shown");
        let at = spot(&d, |h| *h == Hit::Entry(k));
        click(&mut d, at);
        assert!(d.app.overlay.is_none());
        assert_eq!(d.app.theme.name, "Dracula");
        assert!(d.app.paint_bg);
    }

    #[test]
    fn the_theme_follows_the_terminal() {
        let mut d = demo(120, 30);
        d.app.theme_pref = ThemePref::parse("catppuccin").unwrap();
        d.app.term_bg = Some(0x101010);
        d.app.term_light = false;
        d.app.apply_theme();
        assert_eq!(d.app.theme.name, "Catppuccin Mocha");
        d.app.on_msg(Msg::TermBg(0xFAFAFA));
        assert_eq!(d.app.theme.name, "Catppuccin Latte", "the terminal went light");
        let out = d.app.on_msg(Msg::Term(Event::FocusGained));
        assert!(out.iter().any(|c| matches!(c, Cmd::AskBg)), "back in focus: ask again");
        d.app.theme_pref = ThemePref::parse("gruvbox-dark").unwrap();
        d.app.apply_theme();
        d.app.on_msg(Msg::TermBg(0x101010));
        d.app.on_msg(Msg::TermBg(0xFFFFFF));
        assert_eq!(d.app.theme.name, "Gruvbox Dark", "a variant stays");
        let out = d.app.on_msg(Msg::Term(Event::FocusGained));
        assert!(!out.iter().any(|c| matches!(c, Cmd::AskBg)), "nothing to follow");
        // Auto: Geist, on the terminal's own background.
        d.app.theme_pref = ThemePref::Auto;
        d.app.apply_theme();
        assert!(!d.app.paint_bg);
        assert_eq!(d.app.theme.name, "Geist Light");
    }

    fn tab(d: &mut Demo, n: u8) {
        d.act(Action::Tab(n));
    }

    /// Selects the first card on the current tab that `ok` takes.
    fn pick(d: &mut Demo, ok: impl Fn(&App, &str) -> bool) -> String {
        let cols = d.app.columns();
        let id = cols.cols.iter().flat_map(|c| c.cards.iter()).find(|id| ok(&d.app, id)).cloned().expect("a card to pick");
        assert!(d.app.board_select(&id));
        id
    }

    fn state(app: &App, id: &str) -> Option<TaskState> {
        app.store.msg(id).and_then(|m| m.view.task.as_ref()).map(|t| t.state_now(app.now))
    }

    fn col_of(app: &App, id: &str) -> Option<ColKind> {
        app.columns().cols.iter().find(|c| c.cards.iter().any(|x| x == id)).map(|c| c.kind.clone())
    }

    #[test]
    fn groups_tasks_by_state() {
        let d = demo(160, 46);
        assert!(d.app.on_board() && d.app.tab == 0, "the board is where it starts");
        let cols = d.app.columns();
        let order: Vec<TaskState> = cols.cols.iter().map(|c| match c.kind {
            ColKind::State(s) => s,
            ref k => panic!("{k:?} on the task view"),
        }).collect();
        let known: Vec<TaskState> = TASK_ORDER.iter().copied().filter(|s| order.contains(s)).collect();
        assert_eq!(order[..known.len()], known[..], "columns in flow order");
        let mut seen = std::collections::HashSet::new();
        for c in &cols.cols {
            for id in &c.cards {
                assert!(seen.insert(id.clone()), "{id} twice");
                assert_eq!(ColKind::State(state(&d.app, id).unwrap()), c.kind);
            }
        }
        assert_eq!(seen.len(), cols.total);
        assert!(cols.total >= 15, "the demo has tasks in every state: {}", cols.total);
    }

    #[test]
    fn groups_by_label_and_channel() {
        let mut d = demo(160, 46);
        tab(&mut d, 2);
        let cols = d.app.columns();
        let kinds: Vec<ColKind> = cols.cols.iter().map(|c| c.kind.clone()).collect();
        let want: Vec<ColKind> = ["todo", "doing", "review", "done"].iter().map(|v| ColKind::Value(v.to_string())).collect();
        assert_eq!(kinds, want, "the configured columns, no 'none' column");
        for c in &cols.cols {
            let ColKind::Value(v) = &c.kind else { unreachable!() };
            for id in &c.cards {
                let m = d.app.store.msg(id).unwrap();
                assert_eq!(m.view.channel, "roadmap");
                assert_eq!(m.view.labels.get("status"), Some(v));
            }
        }
        assert_eq!(cols.total, 14);
        tab(&mut d, 3);
        let cols = d.app.columns();
        assert!(cols.cols.len() >= 5);
        for c in &cols.cols {
            let ColKind::Channel(ch) = &c.kind else { panic!("{:?}", c.kind) };
            assert!(!ch.starts_with("ci/"), "ci/ is excluded");
            for id in &c.cards {
                assert_eq!(&d.app.store.msg(id).unwrap().view.channel, ch);
            }
        }
        assert!(Group::parse("label:board.task").is_err());
    }

    #[test]
    fn task_acts_follow_the_backend_rules() {
        let mut d = demo(160, 46);
        let cols = d.app.columns();
        let me = d.app.store.me().unwrap().handle.clone();
        let acts = |app: &App, id: &str, a: TaskAct| app.task_acts(id).into_iter().find(|(x, _)| *x == a).unwrap().1;
        let mut checked = std::collections::HashSet::new();
        for id in cols.cols.iter().flat_map(|c| c.cards.iter()) {
            let s = state(&d.app, id).unwrap();
            checked.insert(format!("{s:?}"));
            let claim = acts(&d.app, id, TaskAct::Claim);
            match s {
                TaskState::Waiting => assert_eq!(claim, Err(K::WhyDeps.get().into())),
                TaskState::Claimed => {
                    assert!(claim.is_err());
                    assert!(acts(&d.app, id, TaskAct::Complete).is_err(), "someone else's claim");
                    assert!(acts(&d.app, id, TaskAct::Block).is_ok(), "blocking needs no claim");
                }
                TaskState::Completed | TaskState::Canceled => {
                    for (a, r) in d.app.task_acts(id) {
                        assert!(r.is_err(), "{a:?} on a finished task");
                    }
                }
                TaskState::Failed => assert!(acts(&d.app, id, TaskAct::Reopen).is_ok()),
                TaskState::Blocked => assert!(acts(&d.app, id, TaskAct::Unblock).is_ok() && claim.is_err()),
                _ => {}
            }
            if s != TaskState::Failed {
                assert!(acts(&d.app, id, TaskAct::Reopen).is_err(), "only a failed task reopens");
            }
            assert!(acts(&d.app, id, TaskAct::Complete).is_err(), "I hold nothing yet");
        }
        assert!(checked.len() >= 6, "states covered: {checked:?}");
        // Claim one: then it's mine to complete, release or fail, and not someone's to claim.
        let id = pick(&mut d, |app, id| state(app, id) == Some(TaskState::Ready) && app.task_acts(id)[0].1.is_ok());
        let mut out = Vec::new();
        d.app.act(Action::MoveRight, &mut out);
        assert!(out.iter().any(|c| matches!(c, Cmd::Task { root, op: TaskOp::Claim { .. } } if *root == id)), "L on a ready card claims it: {out:?}");
        assert!(d.app.working.contains(&id), "dimmed while the write runs");
        d.settle(out);
        assert_eq!(state(&d.app, &id), Some(TaskState::Claimed));
        assert!(d.app.holds_claim(&id) && !d.app.working.contains(&id));
        assert_eq!(d.app.board_card().as_deref(), Some(id.as_str()), "the selection follows the card");
        let key = d.app.columns().cols.iter().find(|c| c.cards.contains(&id)).unwrap().key();
        assert_eq!(d.app.bpos().col_key, Some(key));
        for a in [TaskAct::Complete, TaskAct::Release, TaskAct::Fail, TaskAct::Renew] {
            assert!(acts(&d.app, &id, a).is_ok(), "{a:?}");
        }
        assert_eq!(d.app.task_move(&id, TaskState::Claimed, TaskState::Completed), Ok(TaskAct::Complete));
        assert_eq!(d.app.task_move(&id, TaskState::Claimed, TaskState::Waiting), Err(K::WhyDeps.get().into()));
        assert_eq!(d.app.held_count(), 1);
        // H puts it back.
        let mut out = Vec::new();
        d.app.act(Action::MoveLeft, &mut out);
        assert!(out.iter().any(|c| matches!(c, Cmd::Task { op: TaskOp::Release { .. }, .. })), "{out:?}");
        let _ = me;
    }

    #[test]
    fn moving_on_a_label_view_sets_the_label() {
        let mut d = demo(160, 46);
        tab(&mut d, 2);
        let id = pick(&mut d, |app, id| app.store.msg(id).unwrap().view.labels.get("status").map(String::as_str) == Some("todo"));
        let mut out = Vec::new();
        d.app.act(Action::MoveRight, &mut out);
        assert!(out.iter().any(|c| matches!(c, Cmd::Label { id: x, set, unset } if *x == id && set.get("status").map(String::as_str) == Some("doing") && unset.is_empty())), "{out:?}");
        d.settle(out);
        assert_eq!(col_of(&d.app, &id), Some(ColKind::Value("doing".into())));
        assert_eq!(d.app.board_card().as_deref(), Some(id.as_str()), "the selection follows the card");
        // The move menu names every column, the current one marked.
        d.act(Action::MoveTo);
        let Some(Overlay::Menu { items, .. }) = &d.app.overlay else { panic!("no menu") };
        assert_eq!(items.len(), 4);
        assert!(items[1].off, "the column it's in");
    }

    #[test]
    fn readonly_and_channels_refuse_moves() {
        let mut d = demo(160, 46);
        tab(&mut d, 2);
        d.app.readonly = true;
        pick(&mut d, |_, _| true);
        let mut out = Vec::new();
        d.app.act(Action::MoveRight, &mut out);
        assert!(out.is_empty(), "read-only writes nothing: {out:?}");
        assert!(!d.app.toasts.is_empty());
        d.app.readonly = false;
        tab(&mut d, 3);
        pick(&mut d, |_, _| true);
        let mut out = Vec::new();
        d.app.act(Action::MoveRight, &mut out);
        assert!(out.iter().all(|c| !matches!(c, Cmd::Label { .. } | Cmd::Task { .. })), "{out:?}");
        assert!(d.app.toasts.iter().any(|t| t.text.contains(K::WhyChannelMove.get())));
    }

    #[test]
    fn settings_changed_in_the_app_are_saved() {
        fn pick(d: &mut Demo, what: &str) -> Vec<Cmd> {
            d.act(Action::Palette);
            for c in what.chars() {
                d.key(KeyCode::Char(c));
            }
            let mut out = Vec::new();
            d.app.on_key(ratatui::crossterm::event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &mut out);
            out
        }
        fn saved(out: &[Cmd]) -> Option<(&'static str, String)> {
            out.iter().find_map(|c| match c {
                Cmd::SaveSetting { key, value } => Some((*key, value.clone())),
                _ => None,
            })
        }
        let mut d = Demo::new(120, 36, Lang::En, true, IconSet::Unicode);
        assert_eq!(saved(&pick(&mut d, "language")), Some(("lang", "zh-CN".into())));
        assert_eq!(i18n::lang(), Lang::Zh);
        i18n::set_lang(Lang::En);
        assert_eq!(saved(&pick(&mut d, "density")), Some(("density", "compact".into())));
        assert_eq!(saved(&pick(&mut d, "icons")), Some(("icons", "ascii".into())));
        crate::text::set_ascii(false);
        assert_eq!(saved(&pick(&mut d, "theme")), None, "the picker opens");
        for c in "nord".chars() {
            d.key(KeyCode::Char(c));
        }
        let mut out = Vec::new();
        d.app.on_key(ratatui::crossterm::event::KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &mut out);
        assert_eq!(saved(&out), Some(("theme", "nord".into())));
        // Whatever the config can't take shows, and the app goes on.
        d.app.on_msg(Msg::SaveFailed("config.toml: read-only".into()));
        assert!(d.app.toasts.iter().any(|t| t.text.contains("read-only")));
    }

    #[test]
    fn the_overview_keeps_its_rows() {
        let mut d = demo(150, 20);
        to_chat(&mut d);
        d.app.pane = Pane::Sidebar;
        for _ in 0..40 {
            d.act(Action::Down);
        }
        // Twice: the first frame scrolls the channels, the second must still show the overview.
        let _ = d.render();
        let (buf, _) = d.render();
        let text = rows(&buf).join("\n");
        for k in [K::Activity, K::Mentions, K::Tasks] {
            assert!(text.contains(k.get()), "{:?} missing:\n{text}", k.get());
        }
    }

    #[test]
    fn header_keeps_readonly_and_mentions() {
        for w in [40u16, 48, 56, 64, 80, 100, 120, 160, 250] {
            let mut d = demo(w, 24);
            d.app.readonly = true;
            let (buf, _) = d.render();
            let top = &rows(&buf)[0];
            assert!(top.contains(K::ReadonlyMark.get()), "{w}: {top}");
            assert!(top.contains(d.app.icons.mention), "{w}: {top}");
            assert!(top.contains("1 任务"), "{w}: the current tab is named: {top}");
            if w >= 160 {
                assert!(top.contains("? 帮助") && top.contains("julian"), "{w}: {top}");
            }
        }
    }

    /// Every scene at every size: nothing panics, the cursor stays on screen, and the selected
    /// card is somewhere to be seen.
    #[test]
    fn resize_sweep() {
        type Scene = fn(&mut Demo);
        let scenes: Vec<(&str, Scene)> = vec![
            ("board", |d| d.act(Action::Right)),
            ("panel", |d| {
                d.act(Action::Right);
                d.act(Action::Open);
            }),
            ("panel-focus", |d| {
                d.act(Action::Right);
                d.act(Action::Open);
                d.act(Action::FocusNext);
            }),
            ("roadmap", |d| d.act(Action::Tab(2))),
            ("channels", |d| {
                d.act(Action::Tab(3));
                d.act(Action::Right);
            }),
            ("move-menu", |d| {
                d.act(Action::Right);
                d.act(Action::MoveTo);
            }),
            ("new-card", |d| {
                d.act(Action::Tab(2));
                d.act(Action::NewThread);
            }),
            ("filter", |d| d.act(Action::Filter)),
            ("help", |d| d.act(Action::Help)),
            ("palette", |d| d.act(Action::Palette)),
            ("emoji", |d| {
                d.act(Action::Open);
                d.act(Action::React);
            }),
            ("chat", |d| {
                to_chat(d);
                d.act(Action::Right);
            }),
            ("chat-reply", |d| {
                to_chat(d);
                d.act(Action::Reply);
            }),
        ];
        let widths = [40u16, 53, 54, 59, 60, 99, 100, 119, 120, 139, 140, 200, 250];
        let heights = [10u16, 15, 16, 19, 20, 29, 30, 46, 70];
        for (name, scene) in scenes {
            let mut d = demo(160, 46);
            scene(&mut d);
            for &w in &widths {
                for &h in &heights {
                    resize(&mut d, w, h);
                    let (buf, cursor) = d.render();
                    if let Some((x, y)) = cursor {
                        assert!(x < w && y < h, "{name} {w}×{h}: cursor at {x},{y}");
                    }
                    if d.app.on_board() && d.app.overlay.is_none() && d.app.composer.is_none() && d.app.filter_input.is_none() {
                        let Some(id) = d.app.board_card() else { continue };
                        let head: String = d.app.preview(&id).chars().take(3).collect();
                        let text = rows(&buf).join("\n");
                        assert!(text.contains(&head), "{name} {w}×{h}: {head:?} not on screen\n{text}");
                    }
                    if d.app.on_board() && d.app.detail.is_some() && !d.app.panel_fits() {
                        assert_eq!(d.app.pane, Pane::Detail, "{name} {w}×{h}: full-screen card has the focus");
                    }
                }
            }
        }
    }
}
