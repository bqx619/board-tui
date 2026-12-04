//! Colors and styles. A theme is a palette (background, text, a few accents); the surfaces in
//! between (cards, bars, selection, borders) are mixed from it, so every palette gets the same
//! look. Built in: Geist (Vercel's, the default) and the common terminal schemes, most with a dark
//! and a light variant. "auto" follows the terminal: its variant comes from the terminal's
//! background (asked over OSC 11, again when the terminal regains focus), and it doesn't paint a
//! background of its own. Colors degrade from truecolor to the 256-color palette; NO_COLOR drops
//! color but keeps emphasis.

use board_client::model::{ActorKind, TaskState};
use ratatui::style::{Color, Modifier, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorDepth {
    True,
    Ansi256,
    None,
}

/// A color scheme: what a theme is made from.
#[derive(Debug, PartialEq, Eq)]
pub struct Palette {
    /// "catppuccin-mocha": what the config names.
    pub id: &'static str,
    /// "catppuccin": the variants that switch with the terminal.
    pub family: &'static str,
    pub name: &'static str,
    pub dark: bool,
    bg: u32,
    fg: u32,
    muted: u32,
    dim: u32,
    blue: u32,
    green: u32,
    amber: u32,
    red: u32,
    purple: u32,
    pink: u32,
    teal: u32,
}

#[allow(clippy::too_many_arguments)]
const fn pal(id: &'static str, family: &'static str, name: &'static str, dark: bool, [bg, fg, muted, dim]: [u32; 4], [blue, green, amber, red, purple, pink, teal]: [u32; 7]) -> Palette {
    Palette { id, family, name, dark, bg, fg, muted, dim, blue, green, amber, red, purple, pink, teal }
}

/// Every built-in scheme, families together, dark first. The first is the default.
pub const PALETTES: &[Palette] = &[
    pal("geist-dark", "geist", "Geist Dark", true, [0x0A0A0A, 0xEDEDED, 0xA1A1A1, 0x6F6F6F], [0x52A8FF, 0x62C073, 0xF5A524, 0xFF6166, 0xBF7AF0, 0xF75F8F, 0x0AC7B4]),
    pal("geist-light", "geist", "Geist Light", false, [0xFFFFFF, 0x171717, 0x666666, 0x8F8F8F], [0x0068D6, 0x297A3A, 0xA35200, 0xDA2F35, 0x7820BC, 0xC41562, 0x067A6E]),
    pal("github-dark", "github", "GitHub Dark", true, [0x0D1117, 0xE6EDF3, 0x9198A1, 0x6E7681], [0x4493F8, 0x3FB950, 0xD29922, 0xF85149, 0xAB7DF8, 0xDB61A2, 0x39C5CF]),
    pal("github-light", "github", "GitHub Light", false, [0xFFFFFF, 0x1F2328, 0x59636E, 0x818B98], [0x0969DA, 0x1A7F37, 0x9A6700, 0xD1242F, 0x8250DF, 0xBF3989, 0x1B7C83]),
    pal("catppuccin-mocha", "catppuccin", "Catppuccin Mocha", true, [0x1E1E2E, 0xCDD6F4, 0xA6ADC8, 0x6C7086], [0x89B4FA, 0xA6E3A1, 0xFAB387, 0xF38BA8, 0xCBA6F7, 0xF5C2E7, 0x94E2D5]),
    pal("catppuccin-latte", "catppuccin", "Catppuccin Latte", false, [0xEFF1F5, 0x4C4F69, 0x6C6F85, 0x9CA0B0], [0x1E66F5, 0x40A02B, 0xDF8E1D, 0xD20F39, 0x8839EF, 0xEA76CB, 0x179299]),
    pal("tokyonight-night", "tokyonight", "Tokyo Night", true, [0x1A1B26, 0xC0CAF5, 0xA9B1D6, 0x565F89], [0x7AA2F7, 0x9ECE6A, 0xE0AF68, 0xF7768E, 0xBB9AF7, 0xFF007C, 0x73DACA]),
    pal("tokyonight-day", "tokyonight", "Tokyo Night Day", false, [0xE1E2E7, 0x3760BF, 0x6172B0, 0x848CB5], [0x2E7DE9, 0x587539, 0x8C6C3E, 0xF52A65, 0x9854F1, 0xD20065, 0x118C74]),
    pal("gruvbox-dark", "gruvbox", "Gruvbox Dark", true, [0x282828, 0xEBDBB2, 0xA89984, 0x7C6F64], [0x83A598, 0xB8BB26, 0xFABD2F, 0xFB4934, 0xD3869B, 0xFE8019, 0x8EC07C]),
    pal("gruvbox-light", "gruvbox", "Gruvbox Light", false, [0xFBF1C7, 0x3C3836, 0x7C6F64, 0xA89984], [0x076678, 0x79740E, 0xB57614, 0x9D0006, 0x8F3F71, 0xAF3A03, 0x427B58]),
    pal("solarized-dark", "solarized", "Solarized Dark", true, [0x002B36, 0x93A1A1, 0x839496, 0x586E75], [0x268BD2, 0x859900, 0xB58900, 0xDC322F, 0x6C71C4, 0xD33682, 0x2AA198]),
    pal("solarized-light", "solarized", "Solarized Light", false, [0xFDF6E3, 0x586E75, 0x657B83, 0x93A1A1], [0x268BD2, 0x859900, 0xB58900, 0xDC322F, 0x6C71C4, 0xD33682, 0x2AA198]),
    pal("one-dark", "one", "One Dark", true, [0x282C34, 0xABB2BF, 0x8B929E, 0x5C6370], [0x61AFEF, 0x98C379, 0xE5C07B, 0xE06C75, 0xC678DD, 0xD19A66, 0x56B6C2]),
    pal("one-light", "one", "One Light", false, [0xFAFAFA, 0x383A42, 0x696C77, 0xA0A1A7], [0x4078F2, 0x50A14F, 0xC18401, 0xE45649, 0xA626A4, 0x986801, 0x0184BC]),
    pal("nord", "nord", "Nord", true, [0x2E3440, 0xECEFF4, 0xA5ABB6, 0x616E88], [0x88C0D0, 0xA3BE8C, 0xEBCB8B, 0xBF616A, 0xB48EAD, 0xD08770, 0x8FBCBB]),
    pal("dracula", "dracula", "Dracula", true, [0x282A36, 0xF8F8F2, 0xA9ABB5, 0x6272A4], [0x8BE9FD, 0x50FA7B, 0xFFB86C, 0xFF5555, 0xBD93F9, 0xFF79C6, 0xF1FA8C]),
];

/// A family as people call it.
pub fn family_name(family: &str) -> &'static str {
    match family {
        "geist" => "Geist",
        "github" => "GitHub",
        "catppuccin" => "Catppuccin",
        "tokyonight" => "Tokyo Night",
        "gruvbox" => "Gruvbox",
        "solarized" => "Solarized",
        "one" => "One",
        "nord" => "Nord",
        "dracula" => "Dracula",
        _ => "?",
    }
}

/// The families, in order, each once.
pub fn families() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = Vec::new();
    for p in PALETTES {
        if !v.contains(&p.family) {
            v.push(p.family);
        }
    }
    v
}

/// A family's variant for a dark or light terminal; the family's only one when it has one.
pub fn variant(family: &str, light: bool) -> &'static Palette {
    let mut it = PALETTES.iter().filter(|p| p.family == family);
    let first = it.next().unwrap_or(&PALETTES[0]);
    std::iter::once(first).chain(it).find(|p| p.dark != light).unwrap_or(first)
}

/// What the config or the palette asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemePref {
    /// Geist's variant for the terminal's background, on the terminal's own background.
    Auto,
    /// A family's variant for the terminal's background, on the theme's background.
    Family(&'static str),
    /// One variant, whatever the terminal.
    Fixed(&'static Palette),
}

impl ThemePref {
    pub fn parse(s: &str) -> Result<ThemePref, String> {
        let s = s.trim().to_ascii_lowercase();
        match s.as_str() {
            "" | "auto" => return Ok(ThemePref::Auto),
            "dark" => return Ok(ThemePref::Fixed(&PALETTES[0])),
            "light" => return Ok(ThemePref::Fixed(variant("geist", true))),
            _ => {}
        }
        if let Some(p) = PALETTES.iter().find(|p| p.id == s) {
            // A family with one variant is that variant, and still a family.
            return Ok(if PALETTES.iter().filter(|q| q.family == p.family).count() == 1 { ThemePref::Family(p.family) } else { ThemePref::Fixed(p) });
        }
        if let Some(f) = families().into_iter().find(|f| *f == s) {
            return Ok(ThemePref::Family(f));
        }
        let mut names: Vec<&str> = vec!["auto"];
        for n in families().into_iter().chain(PALETTES.iter().map(|p| p.id)) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        Err(format!("theme = {s:?}: expected one of {}", names.join(", ")))
    }

    /// The variant switches with the terminal's background.
    /// What the config file says for it: `auto`, a family, or a variant's id.
    pub fn id(&self) -> &'static str {
        match self {
            ThemePref::Auto => "auto",
            ThemePref::Family(f) => f,
            ThemePref::Fixed(p) => p.id,
        }
    }

    pub fn follows(&self) -> bool {
        !matches!(self, ThemePref::Fixed(_))
    }

    /// The theme paints its own background (auto keeps the terminal's).
    pub fn paints(&self) -> bool {
        !matches!(self, ThemePref::Auto)
    }

    pub fn palette(&self, light: bool) -> &'static Palette {
        match self {
            ThemePref::Auto => variant("geist", light),
            ThemePref::Family(f) => variant(f, light),
            ThemePref::Fixed(p) => p,
        }
    }

    /// The theme for a terminal with this background (light or not, and its color when known).
    pub fn theme(&self, light: bool, term_bg: Option<u32>, depth: ColorDepth) -> Theme {
        let p = self.palette(light);
        // Surfaces mix from the background that's really there.
        let bg = if self.paints() { None } else { term_bg.filter(|bg| is_light(*bg) == !p.dark) };
        Theme::new(p, depth, bg)
    }
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: &'static str,
    pub depth: ColorDepth,
    bg: Color,
    fg: Color,
    muted: Color,
    dim: Color,
    border: Color,
    /// Rules inside a pane (between cards): fainter than its frame.
    rule: Color,
    /// Bars, cards: a step up from the background.
    raise: Color,
    /// Overlays and notices: a step more.
    panel_bg: Color,
    /// The selection, tinted with the accent; and where the focus isn't.
    sel_bg: Color,
    sel_dim: Color,
    code_fg: Color,
    code_bg: Color,
    mention_bg: Color,
    blue: Color,
    green: Color,
    amber: Color,
    red: Color,
    purple: Color,
    pink: Color,
    teal: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// a → b by t (0..1), per channel.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xFF) as f32, ((b >> s) & 0xFF) as f32);
        ((x + (y - x) * t).round().clamp(0.0, 255.0) as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// Whether a background is light (perceived brightness).
pub fn is_light(rgb: u32) -> bool {
    let (r, g, b) = (((rgb >> 16) & 0xFF) as f64, ((rgb >> 8) & 0xFF) as f64, (rgb & 0xFF) as f64);
    0.2126 * r + 0.7152 * g + 0.0722 * b > 140.0
}

impl Theme {
    pub fn new(p: &Palette, depth: ColorDepth, bg_override: Option<u32>) -> Theme {
        let bg = bg_override.unwrap_or(p.bg);
        let k = if p.dark { 1.0 } else { 0.8 };
        Theme {
            name: p.name,
            depth,
            bg: rgb(bg),
            fg: rgb(p.fg),
            muted: rgb(p.muted),
            dim: rgb(p.dim),
            border: rgb(mix(bg, p.fg, 0.28 * k)),
            rule: rgb(mix(bg, p.fg, 0.16 * k)),
            raise: rgb(mix(bg, p.fg, 0.075 * k)),
            panel_bg: rgb(mix(bg, p.fg, 0.11 * k)),
            sel_bg: rgb(mix(mix(bg, p.fg, 0.05 * k), p.blue, if p.dark { 0.22 } else { 0.14 })),
            sel_dim: rgb(mix(bg, p.fg, 0.15 * k)),
            code_fg: rgb(mix(p.amber, p.fg, 0.25)),
            code_bg: rgb(mix(bg, p.fg, 0.08 * k)),
            mention_bg: rgb(mix(bg, p.amber, if p.dark { 0.2 } else { 0.16 })),
            blue: rgb(p.blue),
            green: rgb(p.green),
            amber: rgb(p.amber),
            red: rgb(p.red),
            purple: rgb(p.purple),
            pink: rgb(p.pink),
            teal: rgb(p.teal),
        }
    }

    pub fn geist_dark(depth: ColorDepth) -> Theme {
        Theme::new(variant("geist", false), depth, None)
    }

    pub fn geist_light(depth: ColorDepth) -> Theme {
        Theme::new(variant("geist", true), depth, None)
    }

    /// A color as this terminal can show it.
    pub fn c(&self, color: Color) -> Color {
        match (self.depth, color) {
            (ColorDepth::None, _) => Color::Reset,
            (ColorDepth::Ansi256, Color::Rgb(r, g, b)) => Color::Indexed(to_256(r, g, b)),
            (_, c) => c,
        }
    }

    fn st(&self, color: Color) -> Style {
        Style::new().fg(self.c(color))
    }

    fn fill(&self, color: Color) -> Style {
        if self.depth == ColorDepth::None { Style::new() } else { Style::new().bg(self.c(color)) }
    }

    /// The theme's own background, for terminals whose background doesn't match it.
    pub fn bg(&self) -> Color {
        self.c(self.bg)
    }
    /// The raw colors, for exporting screenshots.
    pub fn bg_rgb(&self) -> Color {
        self.bg
    }
    pub fn fg_rgb(&self) -> Color {
        self.fg
    }
    /// Bars and cards: a step up from the background.
    pub fn raise(&self) -> Style {
        self.fill(self.raise)
    }
    /// A raised surface: overlays and toasts.
    pub fn panel(&self) -> Style {
        self.fill(self.panel_bg)
    }
    pub fn text(&self) -> Style {
        self.st(self.fg)
    }
    pub fn strong(&self) -> Style {
        self.st(self.fg).add_modifier(Modifier::BOLD)
    }
    pub fn muted(&self) -> Style {
        self.st(self.muted)
    }
    pub fn dim(&self) -> Style {
        self.st(self.dim)
    }
    pub fn border(&self) -> Style {
        self.st(self.border)
    }
    /// A pane's frame: the accent where the focus is.
    pub fn frame(&self, focused: bool) -> Style {
        if focused { self.st(self.blue) } else { self.st(self.border) }
    }
    pub fn rule(&self) -> Style {
        self.st(self.rule)
    }
    pub fn accent(&self) -> Style {
        self.st(self.blue)
    }
    pub fn link(&self) -> Style {
        self.st(self.blue).add_modifier(Modifier::UNDERLINED)
    }
    pub fn good(&self) -> Style {
        self.st(self.green)
    }
    pub fn warn(&self) -> Style {
        self.st(self.amber)
    }
    pub fn bad(&self) -> Style {
        self.st(self.red)
    }
    pub fn agent(&self) -> Style {
        self.st(self.purple)
    }
    pub fn pink(&self) -> Style {
        self.st(self.pink)
    }
    pub fn teal(&self) -> Style {
        self.st(self.teal)
    }
    /// The selected row where the focus is: tinted with the accent, or reverse video without color.
    pub fn selected(&self) -> Style {
        if self.depth == ColorDepth::None { Style::new().add_modifier(Modifier::REVERSED) } else { Style::new().bg(self.c(self.sel_bg)) }
    }
    /// The selection where the focus isn't.
    pub fn selected_dim(&self) -> Style {
        if self.depth == ColorDepth::None { Style::new().add_modifier(Modifier::BOLD) } else { Style::new().bg(self.c(self.sel_dim)) }
    }
    /// Text on the accent: the current tab, the mode.
    pub fn on_accent(&self) -> Style {
        if self.depth == ColorDepth::None {
            Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::new().fg(self.c(self.bg)).bg(self.c(self.blue)).add_modifier(Modifier::BOLD)
        }
    }
    /// Text on another color: a notice's kind, a warning mode.
    pub fn on(&self, s: Style) -> Style {
        match s.fg {
            Some(c) if self.depth != ColorDepth::None => Style::new().fg(self.c(self.bg)).bg(c).add_modifier(Modifier::BOLD),
            _ => Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD),
        }
    }
    pub fn code(&self) -> Style {
        let s = self.st(self.code_fg);
        if self.depth == ColorDepth::None { s } else { s.bg(self.c(self.code_bg)) }
    }
    pub fn code_block(&self) -> Style {
        let s = self.st(self.muted);
        if self.depth == ColorDepth::None { s } else { s.bg(self.c(self.code_bg)) }
    }
    /// A mention: of someone else, or of you (stands out).
    pub fn mention(&self, me: bool) -> Style {
        if me {
            let s = self.st(self.amber).add_modifier(Modifier::BOLD);
            if self.depth == ColorDepth::None { s.add_modifier(Modifier::REVERSED) } else { s.bg(self.c(self.mention_bg)) }
        } else {
            self.st(self.blue)
        }
    }
    pub fn focus_bar(&self) -> Style {
        self.st(self.blue)
    }
    pub fn label_chip(&self) -> Style {
        self.st(self.teal)
    }

    pub fn task(&self, state: TaskState) -> Style {
        match state {
            TaskState::Waiting => self.muted(),
            TaskState::Ready => self.accent(),
            TaskState::Claimed => self.warn(),
            TaskState::Blocked => self.pink(),
            TaskState::Completed => self.good(),
            TaskState::Failed => self.bad(),
            TaskState::Canceled => self.dim().add_modifier(Modifier::CROSSED_OUT),
            TaskState::Unknown => self.muted(),
        }
    }

    pub fn actor(&self, kind: ActorKind) -> Style {
        match kind {
            ActorKind::Person => self.strong(),
            ActorKind::Agent => self.agent().add_modifier(Modifier::BOLD),
            ActorKind::Deployment => self.strong(),
            ActorKind::Workflow => self.teal().add_modifier(Modifier::BOLD),
            ActorKind::External => self.warn().add_modifier(Modifier::BOLD),
            ActorKind::Unknown => self.strong(),
        }
    }

    pub fn actor_icon(&self, kind: ActorKind) -> Style {
        match kind {
            ActorKind::Person => self.good(),
            ActorKind::Agent => self.agent(),
            ActorKind::Deployment => self.text(),
            ActorKind::Workflow => self.teal(),
            ActorKind::External => self.warn(),
            ActorKind::Unknown => self.muted(),
        }
    }
}

/// The nearest xterm-256 color: the 6×6×6 cube or the gray ramp, whichever is closer.
pub fn to_256(r: u8, g: u8, b: u8) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let nearest = |v: u8| LEVELS.iter().enumerate().min_by_key(|(_, l)| (**l as i32 - v as i32).abs()).map_or(0, |(i, _)| i);
    let (ri, gi, bi) = (nearest(r), nearest(g), nearest(b));
    let cube = 16 + 36 * ri + 6 * gi + bi;
    let cube_rgb = (LEVELS[ri], LEVELS[gi], LEVELS[bi]);
    let gray_level = ((r as u32 + g as u32 + b as u32) / 3) as u8;
    let gi_idx = if gray_level < 8 { 0 } else { ((gray_level as u32 - 8 + 5) / 10).min(23) as u8 };
    let gray_v = 8 + gi_idx * 10;
    let dist = |(a, b2, c): (u8, u8, u8)| (a as i32 - r as i32).pow(2) + (b2 as i32 - g as i32).pow(2) + (c as i32 - b as i32).pow(2);
    if dist((gray_v, gray_v, gray_v)) < dist(cube_rgb) { 232 + gi_idx } else { cube as u8 }
}

/// What this terminal shows, from the environment: NO_COLOR, COLORTERM, TERM.
pub fn detect_depth() -> ColorDepth {
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return ColorDepth::None;
    }
    let colorterm = std::env::var("COLORTERM").unwrap_or_default().to_ascii_lowercase();
    if colorterm.contains("truecolor") || colorterm.contains("24bit") {
        return ColorDepth::True;
    }
    let term = std::env::var("TERM").unwrap_or_default();
    let program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    if ["iTerm.app", "WezTerm", "vscode", "ghostty"].contains(&program.as_str()) || term.contains("kitty") || term.contains("alacritty") || term.contains("ghostty") || term.contains("direct") {
        return ColorDepth::True;
    }
    ColorDepth::Ansi256
}

/// Whether the terminal's background is light, from COLORFGBG ("15;0" is light text on dark).
pub fn background_is_light() -> Option<bool> {
    let v = std::env::var("COLORFGBG").ok()?;
    let bg: u8 = v.rsplit(';').next()?.parse().ok()?;
    Some(matches!(bg, 7 | 15))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_to_256() {
        assert_eq!(to_256(0, 0, 0), 16);
        assert_eq!(to_256(255, 255, 255), 231);
        assert_eq!(to_256(0xED, 0xED, 0xED), 255);
        assert_eq!(to_256(0x52, 0xA8, 0xFF), 75);
    }
    #[test]
    fn no_color_keeps_emphasis() {
        let t = Theme::geist_dark(ColorDepth::None);
        assert_eq!(t.strong().fg, Some(Color::Reset));
        assert!(t.strong().add_modifier.contains(Modifier::BOLD));
        assert!(t.selected().add_modifier.contains(Modifier::REVERSED));
        assert_eq!(t.raise(), Style::new(), "no surfaces without color");
    }
    #[test]
    fn palettes_are_sound() {
        let mut ids: Vec<&str> = PALETTES.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), PALETTES.len(), "ids are unique");
        for p in PALETTES {
            assert_eq!(is_light(p.bg), !p.dark, "{}: its background is as dark as it says", p.id);
            assert_ne!(is_light(p.fg), is_light(p.bg), "{}: text contrasts", p.id);
        }
        for f in families() {
            assert!(variant(f, false).dark || PALETTES.iter().filter(|p| p.family == f).all(|p| !p.dark), "{f}: dark first");
        }
    }
    #[test]
    fn prefs_follow_the_terminal() {
        assert_eq!(ThemePref::parse("auto").unwrap(), ThemePref::Auto);
        let cat = ThemePref::parse("catppuccin").unwrap();
        assert_eq!(cat.palette(false).id, "catppuccin-mocha");
        assert_eq!(cat.palette(true).id, "catppuccin-latte");
        assert!(cat.follows() && cat.paints());
        let fixed = ThemePref::parse("gruvbox-light").unwrap();
        assert_eq!(fixed.palette(false).id, "gruvbox-light", "a variant stays put");
        assert!(!fixed.follows());
        assert_eq!(ThemePref::parse("nord").unwrap(), ThemePref::Family("nord"), "one variant: the family");
        assert_eq!(ThemePref::parse("nord").unwrap().palette(true).id, "nord", "dark-only stays dark");
        assert_eq!(ThemePref::parse("light").unwrap().palette(false).id, "geist-light");
        assert!(ThemePref::parse("solarised").is_err());
        // Auto keeps the terminal's background and mixes from it.
        let t = ThemePref::Auto.theme(false, Some(0x1E1E2E), ColorDepth::True);
        assert_eq!(t.bg_rgb(), Color::Rgb(0x1E, 0x1E, 0x2E));
        assert_eq!(t.name, "Geist Dark");
        let t = ThemePref::Auto.theme(true, Some(0xFAFAFA), ColorDepth::True);
        assert_eq!(t.name, "Geist Light");
    }
}
