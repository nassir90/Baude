//! Desktop notifications (widgets.desktop_notify, windowproc's left_remote and tell_desktop): a chat this window has
//! had open, whose turn ends, or that starts waiting on you, while you aren't looking at it, said by the desktop. Only
//! chats opened here (not every chat on the mesh: other heads' are theirs to tell), as Python watched the ones it left
//! mid-turn. The head posts them and takes one back once its chat's seen.

use std::collections::HashMap;

use crate::copy::say;
use crate::desktop::Dot;
use crate::state::{AppState, HostItem};

/// What's said of a chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Tell {
    pub item: HostItem,
    /// The chat's name.
    pub title: String,
    /// What happened: it's finished, or it's waiting for you.
    pub body: String,
}

/// The chats watched (opened in this window), each with its dot as last seen.
#[derive(Default)]
pub struct Watch {
    seen: HashMap<HostItem, Dot>,
}

/// What a chat's dot going from was to now says, if anything: waiting on you, or its turn over.
pub fn change(was: Dot, now: Dot) -> Option<String> {
    if was == now {
        return None;
    }
    match now {
        Dot::Waiting => Some(say("asks.waiting", &[])),
        Dot::Done | Dot::Inactive if matches!(was, Dot::Working | Dot::Waiting) => Some(say("meta.finished", &[])),
        _ => None,
    }
}

impl Watch {
    /// A chat opened in this window: watched from now on, as it is now (nothing said of how it got here).
    pub fn watch(&mut self, app: &AppState, item: &HostItem) {
        if item.host.is_empty() || self.seen.contains_key(item) {
            return;
        }
        // (not known yet, its host's list still coming: watched once it is, not taken for idle and then said to wait)
        let Some(chat) = app.session(item) else { return };
        self.seen.insert(item.clone(), Dot::of(chat, false));
    }

    /// What's happened to the watched chats since they were last looked at.
    pub fn changes(&mut self, app: &AppState) -> Vec<Tell> {
        let mut told = Vec::new();
        for (item, was) in &mut self.seen {
            let Some(chat) = app.session(item) else { continue };
            let now = Dot::of(chat, false);
            if let Some(body) = change(*was, now) {
                told.push(Tell { item: item.clone(), title: crate::desktop::chat_title(chat), body });
            }
            *was = now;
        }
        told
    }

    /// A notification's key: one per chat (a newer one takes the older's place).
    pub fn key(item: &HostItem) -> String {
        format!("chat-{}-{}", item.host, item.id)
    }
}

/// What a notification's text is, as the desktop shows it: one line, at most 160 characters.
pub fn body_line(body: &str) -> String {
    let one: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = one.chars().collect();
    if chars.len() > 160 { chars[..157].iter().collect::<String>() + "…" } else { one }
}

/// The osascript that posts a notification on macOS (widgets.macos_notification): the chat's name its title, what
/// happened its body.
pub fn macos_script(title: &str, body: &str) -> String {
    let quote = |t: &str| format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\""));
    format!("display notification {} with title {}", quote(body), quote(title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_ending_or_waiting_is_said_nothing_else() {
        assert_eq!(change(Dot::Working, Dot::Done), Some(say("meta.finished", &[])));
        assert_eq!(change(Dot::Working, Dot::Inactive), Some(say("meta.finished", &[])));
        assert_eq!(change(Dot::Working, Dot::Waiting), Some(say("asks.waiting", &[])));
        assert_eq!(change(Dot::Waiting, Dot::Done), Some(say("meta.finished", &[])));
        assert_eq!(change(Dot::Inactive, Dot::Working), None);
        assert_eq!(change(Dot::Done, Dot::Inactive), None, "seen: not a turn's end");
        assert_eq!(change(Dot::Working, Dot::Working), None);
    }

    #[test]
    fn its_words_fit_and_are_quoted() {
        assert_eq!(body_line("a\n  b"), "a b");
        assert_eq!(body_line(&"x".repeat(200)).chars().count(), 158);
        assert_eq!(macos_script("A \"chat\"", "done\\"), r#"display notification "done\\" with title "A \"chat\"""#);
    }
}
