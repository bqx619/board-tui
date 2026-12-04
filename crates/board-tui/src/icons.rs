//! Glyphs, in three sets. Unicode by default; ASCII where the terminal draws East-Asian ambiguous
//! characters two cells wide (borders would break) or when asked; Nerd Font for those who have one.

use board_client::model::{ActorKind, TaskState};
use ratatui::symbols::border;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSet {
    Unicode,
    Nerd,
    Ascii,
}

#[derive(Clone, Debug)]
pub struct Icons {
    pub set: IconSet,
    pub logo: &'static str,
    pub reply: &'static str,
    pub unread: &'static str,
    pub expanded: &'static str,
    pub collapsed: &'static str,
    pub focus_bar: &'static str,
    pub sel_bar: &'static str,
    pub live: &'static str,
    pub retry: &'static str,
    pub off: &'static str,
    pub dot: &'static str,
    pub attach: &'static str,
    pub schedule: &'static str,
    pub edited: &'static str,
    pub synced: &'static str,
    pub link: &'static str,
    pub quote: &'static str,
    pub code: &'static str,
    pub bullet: &'static str,
    pub chevron: &'static str,
    pub card_deploy: &'static str,
    pub card_commit: &'static str,
    pub card_data: &'static str,
    pub activity: &'static str,
    pub mention: &'static str,
    pub tasks: &'static str,
    /// Data cards in messages: square.
    pub border: border::Set<'static>,
    /// Panes, the composer, overlays, notices: rounded frames with their titles in the top edge.
    pub frame: border::Set<'static>,
    /// Where a rule across a pane meets its frame: ├ and ┤.
    pub tee_left: &'static str,
    pub tee_right: &'static str,
    /// Between cards in a column.
    pub dash: &'static str,
    pub hline: &'static str,
}

const ASCII_BORDER: border::Set<'static> = border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

impl Icons {
    pub fn new(set: IconSet) -> Icons {
        match set {
            IconSet::Ascii => Icons {
                set,
                logo: "^",
                reply: "<",
                unread: "*",
                expanded: "v",
                collapsed: ">",
                focus_bar: "|",
                sel_bar: ">",
                live: "*",
                retry: "~",
                off: "o",
                dot: "-",
                attach: "@",
                schedule: "(s)",
                edited: "(e)",
                synced: "<>",
                link: "->",
                quote: "| ",
                code: "| ",
                bullet: "- ",
                chevron: ">",
                card_deploy: "^",
                card_commit: "#",
                card_data: "*",
                activity: "~",
                mention: "@",
                tasks: "#",
                border: ASCII_BORDER,
                frame: ASCII_BORDER,
                tee_left: "+",
                tee_right: "+",
                dash: "-",
                hline: "-",
            },
            IconSet::Unicode | IconSet::Nerd => {
                let nerd = set == IconSet::Nerd;
                Icons {
                    set,
                    logo: "▲",
                    reply: "↳",
                    unread: "●",
                    expanded: "▾",
                    collapsed: "▸",
                    focus_bar: "▎",
                    sel_bar: "▌",
                    live: "●",
                    retry: "◌",
                    off: "○",
                    dot: "·",
                    attach: if nerd { "\u{f0c6}" } else { "▤" },
                    schedule: if nerd { "\u{f017}" } else { "◷" },
                    edited: if nerd { "\u{f044}" } else { "✎" },
                    synced: "⇄",
                    link: "↗",
                    quote: "│ ",
                    code: "┃ ",
                    bullet: "• ",
                    chevron: "›",
                    card_deploy: "▲",
                    card_commit: if nerd { "\u{e729}" } else { "◆" },
                    card_data: "◇",
                    activity: if nerd { "\u{f0e7}" } else { "◉" },
                    mention: if nerd { "\u{f1fa}" } else { "◎" },
                    tasks: if nerd { "\u{f0ae}" } else { "▦" },
                    border: border::PLAIN,
                    frame: border::ROUNDED,
                    tee_left: "├",
                    tee_right: "┤",
                    dash: "┄",
                    hline: "─",
                }
            }
        }
    }

    pub fn actor(&self, kind: ActorKind) -> &'static str {
        match (self.set, kind) {
            (IconSet::Ascii, ActorKind::Person) => "o",
            (IconSet::Ascii, ActorKind::Agent) => "*",
            (IconSet::Ascii, ActorKind::Deployment) => "^",
            (IconSet::Ascii, ActorKind::Workflow) => "~",
            (IconSet::Ascii, ActorKind::External) => "&",
            (IconSet::Ascii, ActorKind::Unknown) => "?",
            (IconSet::Nerd, ActorKind::Person) => "\u{f007}",
            (IconSet::Nerd, ActorKind::Agent) => "\u{f06a9}",
            (IconSet::Nerd, ActorKind::Workflow) => "\u{f013}",
            (_, ActorKind::Person) => "●",
            (_, ActorKind::Agent) => "◆",
            (_, ActorKind::Deployment) => "▲",
            (_, ActorKind::Workflow) => "◇",
            (_, ActorKind::External) => "⇄",
            (_, ActorKind::Unknown) => "○",
        }
    }

    pub fn task(&self, state: TaskState) -> &'static str {
        match (self.set, state) {
            (IconSet::Ascii, TaskState::Waiting) => ".",
            (IconSet::Ascii, TaskState::Ready) => "o",
            (IconSet::Ascii, TaskState::Claimed) => "@",
            (IconSet::Ascii, TaskState::Blocked) => "!",
            (IconSet::Ascii, TaskState::Completed) => "+",
            (IconSet::Ascii, TaskState::Failed) => "x",
            (IconSet::Ascii, TaskState::Canceled) => "-",
            (IconSet::Ascii, TaskState::Unknown) => "?",
            (_, TaskState::Waiting) => "◌",
            (_, TaskState::Ready) => "○",
            (_, TaskState::Claimed) => "◐",
            (_, TaskState::Blocked) => "⊘",
            (_, TaskState::Completed) => "✓",
            (_, TaskState::Failed) => "✗",
            (_, TaskState::Canceled) => "⊖",
            (_, TaskState::Unknown) => "?",
        }
    }
}

/// Reactions as glyphs: single code points with emoji presentation (no ZWJ or VS16 sequences), so
/// every terminal agrees they take two cells. Anything else shows by name.
pub fn emoji(name: &str) -> Option<&'static str> {
    EMOJI.iter().find(|(n, _)| *n == name).map(|(_, g)| *g)
}

pub const EMOJI: &[(&str, &str)] = &[
    ("eyes", "👀"),
    ("thumbs_up", "👍"),
    ("thumbs_down", "👎"),
    ("rocket", "🚀"),
    ("tada", "🎉"),
    ("heart", "💗"),
    ("white_check_mark", "✅"),
    ("x", "❌"),
    ("fire", "🔥"),
    ("pray", "🙏"),
    ("thinking_face", "🤔"),
    ("joy", "😂"),
    ("smile", "😄"),
    ("confused", "😕"),
    ("cry", "😢"),
    ("bug", "🐛"),
    ("bulb", "💡"),
    ("hourglass", "⏳"),
    ("wave", "👋"),
    ("clap", "👏"),
    ("100", "💯"),
    ("rotating_light", "🚨"),
    ("ship", "🚢"),
    ("zap", "⚡"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn emoji_are_two_cells() {
        for (name, glyph) in EMOJI {
            assert_eq!(glyph.width(), 2, "{name}");
            assert_eq!(glyph.chars().count(), 1, "{name} is one code point");
        }
    }

    #[test]
    fn unicode_icons_are_one_cell() {
        let i = Icons::new(IconSet::Unicode);
        for s in [i.logo, i.reply, i.unread, i.expanded, i.collapsed, i.focus_bar, i.sel_bar, i.live, i.dot, i.attach, i.edited, i.synced, i.chevron] {
            assert_eq!(s.width(), 1, "{s:?}");
        }
        for k in [ActorKind::Person, ActorKind::Agent, ActorKind::Deployment, ActorKind::Workflow, ActorKind::External] {
            assert_eq!(i.actor(k).width(), 1);
        }
        for s in TaskState::ALL {
            assert_eq!(i.task(s).width(), 1);
        }
    }
}
