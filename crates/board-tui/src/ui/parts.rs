//! Pieces several views share: an author, a task's state, labels, reactions, badges.

use crate::app::App;
use crate::fmt;
use crate::i18n::K;
use crate::icons::emoji;
use board_client::model::{MessageView, TaskState};
use ratatui::style::Modifier;
use ratatui::text::Span;

pub fn author(app: &App, m: &MessageView, suffix: bool) -> Vec<Span<'static>> {
    let a = app.store.author_of(m);
    let t = &app.theme;
    let (name, sfx) = fmt::actor_label(&a);
    let mut v = vec![Span::styled(app.icons.actor(a.kind).to_string(), t.actor_icon(a.kind)), Span::raw(" "), Span::styled(name, t.actor(a.kind))];
    if suffix
        && let Some(s) = sfx {
            v.push(Span::styled(format!(" {s}"), t.dim()));
        }
    v
}

pub fn actor_name(app: &App, id: &str) -> String {
    fmt::actor_label(&app.store.actor_or_fallback(id)).0
}

pub fn state_name(s: TaskState) -> &'static str {
    match s {
        TaskState::Waiting => K::StateWaiting.get(),
        TaskState::Ready => K::StateReady.get(),
        TaskState::Claimed => K::StateClaimed.get(),
        TaskState::Blocked => K::StateBlocked.get(),
        TaskState::Completed => K::StateCompleted.get(),
        TaskState::Failed => K::StateFailed.get(),
        TaskState::Canceled => K::StateCanceled.get(),
        TaskState::Unknown => K::StateUnknown.get(),
    }
}

/// A task's state and what goes with it: "◐ 已认领 · claude · 剩 3:12".
pub fn task(app: &App, root: &str, with_state: bool) -> Vec<Span<'static>> {
    let t = &app.theme;
    let Some(task) = app.store.msg(root).and_then(|m| m.view.task.clone()) else { return vec![] };
    let s = task.state_now(app.now);
    let mut parts: Vec<Span<'static>> = Vec::new();
    if with_state {
        parts.push(Span::styled(format!("{} {}", app.icons.task(s), state_name(s)), t.task(s).add_modifier(Modifier::BOLD)));
    }
    let mut extra: Vec<Span<'static>> = Vec::new();
    match s {
        TaskState::Waiting => {
            let open = task.needs.iter().filter(|n| app.task_state(n) != Some(TaskState::Completed)).count();
            if open > 0 {
                extra.push(Span::styled(K::NeedsOpen.fill(open), t.muted()));
            }
        }
        TaskState::Ready => {
            if task.state == TaskState::Claimed {
                extra.push(Span::styled(K::LeaseExpired.get(), t.warn()));
            } else if let Some(f) = &task.for_actor {
                extra.push(Span::styled(K::AssignedTo.fill(actor_name(app, f)), t.accent()));
            }
        }
        TaskState::Claimed => {
            if let Some(c) = &task.claim {
                if app.holds_claim(root) {
                    extra.push(Span::styled(K::HeldByYou.get(), t.warn().add_modifier(Modifier::BOLD)));
                } else {
                    let a = app.store.actor_or_fallback(&c.actor);
                    extra.push(Span::styled(format!("{} {}", app.icons.actor(a.kind), fmt::actor_label(&a).0), t.actor(a.kind)));
                }
            }
            if let Some(left) = task.lease_left_ms(app.now) {
                extra.push(Span::styled(K::LeaseLeft.fill(fmt::clock(left)), t.warn()));
                app.fb.borrow_mut().second_tick = true;
            }
        }
        TaskState::Blocked => {
            if let Some(b) = &task.blocked {
                extra.push(Span::styled(b.reason.clone(), t.pink()));
            }
        }
        TaskState::Completed => {
            if let Some(r) = &task.result {
                extra.push(Span::styled(r.clone(), t.muted()));
            }
        }
        TaskState::Failed | TaskState::Canceled => {
            if let Some(r) = &task.reason {
                extra.push(Span::styled(r.clone(), t.muted()));
            }
        }
        TaskState::Unknown => {}
    }
    for e in extra {
        if !parts.is_empty() {
            parts.push(Span::styled(format!(" {} ", app.icons.dot), t.dim()));
        }
        parts.push(e);
    }
    parts
}

pub fn labels(app: &App, m: &MessageView) -> Vec<Span<'static>> {
    let mut v = Vec::new();
    for (k, val) in m.labels.iter().filter(|(k, _)| !k.starts_with("board.")) {
        if !v.is_empty() {
            v.push(Span::raw(" "));
        }
        let text = if val.is_empty() { k.clone() } else { format!("{k}={val}") };
        let style = match (k.as_str(), val.as_str()) {
            (_, "open" | "failed" | "critical" | "high") => app.theme.warn(),
            (_, "resolved" | "passed" | "done") => app.theme.good(),
            _ => app.theme.label_chip(),
        };
        v.push(Span::styled(text, style));
    }
    v
}

pub fn reactions(app: &App, m: &MessageView) -> Vec<Span<'static>> {
    let me = app.my_actor();
    let t = &app.theme;
    let mut v = Vec::new();
    for name in m.reaction_emojis() {
        let n = m.reaction_count(name);
        if n == 0 {
            continue;
        }
        if !v.is_empty() {
            v.push(Span::raw("  "));
        }
        let mine = m.reactions.get(name).is_some_and(|who| who.contains(&me));
        let glyph = emoji(name).map_or_else(|| format!(":{name}:"), str::to_string);
        v.push(Span::raw(glyph));
        v.push(Span::styled(format!(" {n}"), if mine { t.accent().add_modifier(Modifier::BOLD) } else { t.muted() }));
    }
    v
}

/// Where it came from, edited, scheduled, files.
pub fn badges(app: &App, m: &MessageView) -> Vec<Span<'static>> {
    let t = &app.theme;
    let i = &app.icons;
    let mut v = Vec::new();
    let mut add = |s: String| {
        v.push(Span::styled(format!(" {} ", i.dot), t.dim()));
        v.push(Span::styled(s, t.dim()));
    };
    if let Some(from) = &m.from {
        add(format!("{} {from}", i.synced));
    }
    if m.edited_at.is_some() && !m.deleted {
        add(format!("{} {}", i.edited, K::Edited.get()));
    }
    if m.schedule.is_some() {
        add(format!("{} {}", i.schedule, K::Scheduled.get()));
    }
    v
}

/// A list item's third line: the task, or labels, reactions and files.
pub fn meta(app: &App, m: &MessageView) -> Vec<Span<'static>> {
    if m.task.is_some() {
        return task(app, &m.id, true);
    }
    let t = &app.theme;
    let mut v = labels(app, m);
    let r = reactions(app, m);
    if !r.is_empty() {
        if !v.is_empty() {
            v.push(Span::styled(format!(" {} ", app.icons.dot), t.dim()));
        }
        v.extend(r);
    }
    if let Some(from) = &m.from {
        if !v.is_empty() {
            v.push(Span::styled(format!(" {} ", app.icons.dot), t.dim()));
        }
        v.push(Span::styled(format!("{} {from}", app.icons.synced), t.dim()));
    }
    if !m.attachments.is_empty() {
        if !v.is_empty() {
            v.push(Span::styled(format!(" {} ", app.icons.dot), t.dim()));
        }
        v.push(Span::styled(format!("{} {}", app.icons.attach, m.attachments.len()), t.dim()));
    }
    v
}
