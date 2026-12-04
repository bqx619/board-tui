//! Keys in normal mode. One table drives dispatch, the help screen and the footer hints, and a
//! test keeps any key from meaning two things. Full-width punctuation from a Chinese input method
//! (？：／＃、) means the same as its ASCII key, so nothing needs the IME switched off.

use crate::i18n::K;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Top,
    Bottom,
    PageUp,
    PageDown,
    FocusNext,
    FocusPrev,
    Left,
    Right,
    Open,
    Back,
    /// A tab by its number, from 1.
    Tab(u8),
    ViewNext,
    ViewPrev,
    /// The selected card into the column on the left or right.
    MoveLeft,
    MoveRight,
    /// Into any column, from a menu.
    MoveTo,
    ToggleSidebar,
    NewThread,
    Reply,
    Edit,
    Delete,
    React,
    Labels,
    Filter,
    Menu,
    Copy,
    OpenLink,
    Raw,
    Palette,
    Help,
    Quit,
    Debug,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key(pub KeyCode, pub KeyModifiers);

const fn ch(c: char) -> Key {
    Key(KeyCode::Char(c), KeyModifiers::NONE)
}
const fn ctrl(c: char) -> Key {
    Key(KeyCode::Char(c), KeyModifiers::CONTROL)
}
const fn k(code: KeyCode) -> Key {
    Key(code, KeyModifiers::NONE)
}

pub struct Binding {
    pub keys: &'static [Key],
    /// How help shows the keys; empty when another binding's line covers this one.
    pub show: &'static str,
    pub action: Action,
    pub desc: K,
    pub group: K,
}

const fn b(keys: &'static [Key], show: &'static str, action: Action, desc: K, group: K) -> Binding {
    Binding { keys, show, action, desc, group }
}

pub const BINDINGS: &[Binding] = &[
    b(&[ch('j'), k(KeyCode::Down)], "j/k ↑/↓", Action::Down, K::DescUpDown, K::KeyNav),
    b(&[ch('k'), k(KeyCode::Up)], "", Action::Up, K::DescUpDown, K::KeyNav),
    b(&[ch('g'), k(KeyCode::Home)], "g/G Home/End", Action::Top, K::DescTopBottom, K::KeyNav),
    b(&[ch('G'), k(KeyCode::End)], "", Action::Bottom, K::DescTopBottom, K::KeyNav),
    b(&[ctrl('d'), k(KeyCode::PageDown)], "Ctrl-d/u PgDn/PgUp", Action::PageDown, K::DescPage, K::KeyNav),
    b(&[ctrl('u'), k(KeyCode::PageUp)], "", Action::PageUp, K::DescPage, K::KeyNav),
    b(&[k(KeyCode::Tab)], "Tab/S-Tab h/l ←/→", Action::FocusNext, K::DescFocus, K::KeyNav),
    b(&[k(KeyCode::BackTab)], "", Action::FocusPrev, K::DescFocus, K::KeyNav),
    b(&[ch('h'), k(KeyCode::Left)], "", Action::Left, K::DescFocus, K::KeyNav),
    b(&[ch('l'), k(KeyCode::Right)], "", Action::Right, K::DescFocus, K::KeyNav),
    b(&[k(KeyCode::Enter)], "Enter / Esc", Action::Open, K::DescOpen, K::KeyNav),
    b(&[k(KeyCode::Esc)], "", Action::Back, K::DescOpen, K::KeyNav),
    b(&[ch('1')], "1-9", Action::Tab(1), K::DescTabs, K::KeyViews),
    b(&[ch('2')], "", Action::Tab(2), K::DescTabs, K::KeyViews),
    b(&[ch('3')], "", Action::Tab(3), K::DescTabs, K::KeyViews),
    b(&[ch('4')], "", Action::Tab(4), K::DescTabs, K::KeyViews),
    b(&[ch('5')], "", Action::Tab(5), K::DescTabs, K::KeyViews),
    b(&[ch('6')], "", Action::Tab(6), K::DescTabs, K::KeyViews),
    b(&[ch('7')], "", Action::Tab(7), K::DescTabs, K::KeyViews),
    b(&[ch('8')], "", Action::Tab(8), K::DescTabs, K::KeyViews),
    b(&[ch('9')], "", Action::Tab(9), K::DescTabs, K::KeyViews),
    b(&[ch('[')], "[ / ]", Action::ViewPrev, K::DescTabCycle, K::KeyViews),
    b(&[ch(']')], "", Action::ViewNext, K::DescTabCycle, K::KeyViews),
    b(&[ch('\\')], "\\", Action::ToggleSidebar, K::DescSidebar, K::KeyViews),
    b(&[ch('/')], "/", Action::Filter, K::DescFilter, K::KeyViews),
    b(&[ch('n')], "n", Action::NewThread, K::DescNew, K::KeyWrite),
    b(&[ch('r')], "r", Action::Reply, K::DescReply, K::KeyWrite),
    b(&[ch('e')], "e / D", Action::Edit, K::DescEdit, K::KeyWrite),
    b(&[ch('D')], "", Action::Delete, K::DescEdit, K::KeyWrite),
    b(&[ch('a')], "a", Action::React, K::DescReact, K::KeyWrite),
    b(&[ch('#')], "#", Action::Labels, K::DescLabels, K::KeyWrite),
    b(&[ch('H'), ch('<')], "H/L < >", Action::MoveLeft, K::DescMoveCard, K::KeyBoard),
    b(&[ch('L'), ch('>')], "", Action::MoveRight, K::DescMoveCard, K::KeyBoard),
    b(&[ch('m')], "m", Action::MoveTo, K::DescMoveTo, K::KeyBoard),
    b(&[ch(' ')], "Space", Action::Menu, K::DescMenu, K::KeyTasks),
    b(&[ch('y')], "y / o / J", Action::Copy, K::DescCopyOpen, K::KeyOther),
    b(&[ch('o')], "", Action::OpenLink, K::DescCopyOpen, K::KeyOther),
    b(&[ch('J')], "", Action::Raw, K::DescCopyOpen, K::KeyOther),
    b(&[ch(':'), ctrl('k')], ": / Ctrl-K", Action::Palette, K::DescPalette, K::KeyOther),
    b(&[ch('?'), k(KeyCode::F(1))], "? / q / F12", Action::Help, K::DescHelp, K::KeyOther),
    b(&[ch('q')], "", Action::Quit, K::DescHelp, K::KeyOther),
    b(&[k(KeyCode::F(12))], "", Action::Debug, K::DescHelp, K::KeyOther),
];

/// A key as normal mode reads it: Shift folded into the character, full-width punctuation as ASCII.
pub fn normalize(key: &KeyEvent) -> Key {
    let mut mods = key.modifiers;
    mods.remove(KeyModifiers::SHIFT);
    let code = match key.code {
        KeyCode::Char(c) => KeyCode::Char(match c {
            '？' => '?',
            '：' => ':',
            '／' => '/',
            '＃' => '#',
            '、' | '＼' => '\\',
            '　' => ' ',
            '１' => '1',
            '２' => '2',
            '３' => '3',
            '４' => '4',
            '５' => '5',
            '６' => '6',
            '７' => '7',
            '８' => '8',
            '９' => '9',
            '０' => '0',
            '《' | '＜' => '<',
            '》' | '＞' => '>',
            '【' | '［' => '[',
            '】' | '］' => ']',
            c => c,
        }),
        c => c,
    };
    Key(code, mods)
}

pub fn action(key: &KeyEvent) -> Option<Action> {
    let k = normalize(key);
    BINDINGS.iter().find(|b| b.keys.contains(&k)).map(|b| b.action)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_key_means_two_things() {
        let all: Vec<Key> = BINDINGS.iter().flat_map(|b| b.keys.iter().copied()).collect();
        for (i, a) in all.iter().enumerate() {
            assert!(!all[i + 1..].contains(a), "{a:?} is bound twice");
        }
    }

    #[test]
    fn ime_punctuation_works() {
        let ev = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        assert_eq!(action(&ev('？')), Some(Action::Help));
        assert_eq!(action(&ev('：')), Some(Action::Palette));
        assert_eq!(action(&ev('４')), Some(Action::Tab(4)));
        assert_eq!(action(&ev('》')), Some(Action::MoveRight));
        assert_eq!(action(&ev('【')), Some(Action::ViewPrev));
        assert_eq!(action(&KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT)), Some(Action::MoveRight));
        assert_eq!(action(&KeyEvent::new(KeyCode::Char('<'), KeyModifiers::SHIFT)), Some(Action::MoveLeft));
        assert_eq!(action(&KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT)), Some(Action::Bottom));
        assert_eq!(action(&KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)), Some(Action::FocusPrev));
    }
}
