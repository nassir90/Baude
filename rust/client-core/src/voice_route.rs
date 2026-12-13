//! Only complete address changes are handled locally. A quoted command inside
//! a longer message belongs to the current conversation.
use crate::state::{AppState, HostItem};
use std::{io, path::PathBuf};

#[derive(Debug, PartialEq)]
pub enum Route {
    End,
    Meta,
    Bot(HostItem),
    Unknown(String),
}

fn normalized(s: &str) -> String {
    s.to_lowercase()
        .replace(['’', '\''], "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace("localisation", "localization")
}

fn command(s: &str) -> &str {
    let s = s
        .strip_prefix("ok ")
        .or_else(|| s.strip_prefix("okay "))
        .unwrap_or(s);
    let s = s
        .strip_prefix("can you ")
        .or_else(|| s.strip_prefix("could you "))
        .unwrap_or(s);
    let s = s.strip_prefix("please ").unwrap_or(s);
    s.strip_suffix(" please").unwrap_or(s)
}

fn target(s: &str) -> Option<&str> {
    if matches!(
        s,
        "thats all for now" | "end voice" | "stop listening" | "end audio"
    ) {
        return Some("");
    }
    let name = [
        "let me talk to ",
        "let me speak to ",
        "switch voice to ",
        "switch me to ",
        "switch me over to ",
        "switch over to ",
        "switch to ",
        "connect me to ",
    ]
    .iter()
    .find_map(|p| s.strip_prefix(p))?;
    let name = name.strip_prefix("the ").unwrap_or(name);
    let name = name.strip_suffix(" bot").unwrap_or(name);
    (!name.is_empty()).then_some(name)
}
fn matches_bot(label: &str, name: &str) -> bool {
    let matches = |label: &str| {
        let text = normalized(label);
        text.strip_suffix(" bot").unwrap_or(&text) == name
    };
    matches(label)
        || label
            .trim_end()
            .strip_suffix(')')
            .and_then(|s| s.rsplit_once(" ("))
            .is_some_and(|(short, _)| matches(short))
}

pub fn route(app: &AppState, text: &str) -> Option<Route> {
    let s = normalized(text);
    let s = command(&s);
    let name = target(s)?;
    match name {
        "" => return Some(Route::End),
        "meta" | "meta shell" | "metashell" => return Some(Route::Meta),
        _ => {}
    }
    let mut found = None;
    for (host, r) in &app.hosts.remotes {
        for c in &r.chats {
            let Some(bot) = c.bot.as_ref().and_then(Option::as_ref) else {
                continue;
            };
            if c.archived == Some(true) || !matches_bot(&bot.name, name) {
                continue;
            }
            if found.is_some() {
                return Some(Route::Unknown(format!(
                    "More than one bot named {name}. Select one in the sidebar."
                )));
            }
            found = Some(HostItem {
                host: host.clone(),
                id: c.id.clone(),
            });
        }
    }
    // "Switch to dark mode" and similar instructions belong to the agent.
    // Only claim a general switch command for a known voice destination.
    if found.is_none() && (s.starts_with("switch to ") || s.starts_with("switch over to ")) {
        return None;
    }
    Some(
        found
            .map(Route::Bot)
            .unwrap_or_else(|| Route::Unknown(format!("No active bot named {name}."))),
    )
}

pub fn preference(bot: Option<&HostItem>, meta: bool, write: bool) -> io::Result<PathBuf> {
    let default = crate::network::default_home()?.with_file_name("voice-default");
    let file = if meta {
        default.with_file_name("voice-meta")
    } else if let Some(item) = bot {
        let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
        default
            .with_file_name("voice-bots")
            .join(hex(&item.host))
            .join(hex(&item.id))
    } else {
        return Ok(default);
    };
    Ok(if write || file.is_file() {
        file
    } else {
        default
    })
}

#[test]
fn addressed_commands() {
    assert!(matches_bot("Stack Slicer (Kube One)", "stack slicer"));
    assert!(matches_bot("Localisation Bot", "localization"));
    assert!(!matches_bot("Stack Slicer Pro", "stack slicer"));
    for (s, expected) in [
        (
            "OK, let me talk to the Stack Slicer bot.",
            Some("stack slicer"),
        ),
        ("Okay, that's all for now.", Some("")),
        ("Let me talk to Meta!", Some("meta")),
        ("Do not stop listening", None),
        ("Explain let me talk to Meta", None),
    ] {
        assert_eq!(target(command(&normalized(s))), expected);
    }
}

#[test]
fn spoken_switches_reach_bots_and_meta_only_when_addressed() {
    use crate::hosts::{FoundBy, Remote};
    use crate::wire::types::{BotListing, Session, Where};
    let mut app = AppState::default();
    let mut host = Remote::new(0, "local".into(), Where::default(), FoundBy::Local);
    host.chats.push(Session {
        id: "slicer".into(),
        bot: Some(Some(BotListing {
            name: "Stack Slicer (Kube One)".into(),
            since: None,
            picture: None,
        })),
        ..Default::default()
    });
    app.hosts.remotes.insert("local".into(), host);
    for text in [
        "Switch me to the Stack Slicer bot.",
        "Okay, can you please switch me over to Stack Slicer?",
        "Switch to Stack Slicer, please.",
    ] {
        assert_eq!(
            route(&app, text),
            Some(Route::Bot(HostItem {
                host: "local".into(),
                id: "slicer".into(),
            }))
        );
    }
    for text in [
        "Switch me to Meta",
        "Switch to the Meta shell.",
        "Could you switch over to Metashell please?",
        "Let me talk to Meta shell.",
    ] {
        assert_eq!(route(&app, text), Some(Route::Meta));
    }
    for text in [
        "Switch to dark mode",
        "Don't switch me to Meta",
        "What happens if I say switch me to Stack Slicer?",
        "Switch to the Meta shell and open a terminal",
    ] {
        assert_eq!(route(&app, text), None);
    }
    assert!(matches!(
        route(&app, "Switch me to Missing Bot"),
        Some(Route::Unknown(_))
    ));
}

// The UI thread owns all voice sessions in a desktop process. Only the most
// recently activated session can receive microphone events or drive frames.
thread_local! {
    static ACTIVE:std::cell::RefCell<(u64,Option<HostItem>)>=const{std::cell::RefCell::new((0,None))};
}
#[derive(Debug)]
pub struct Active(u64);
impl Active {
    pub fn claim(bot: Option<HostItem>) -> Self {
        ACTIVE.with_borrow_mut(|state| {
            state.0 += 1;
            state.1 = bot;
            Self(state.0)
        })
    }
    pub fn current(&self) -> bool {
        ACTIVE.with_borrow(|state| state.0 == self.0)
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE.with_borrow_mut(|s| {
            if s.0 == self.0 {
                s.1 = None;
            }
        });
    }
}
pub(crate) fn controls_frames(host: &str, id: &str) -> bool {
    ACTIVE.with_borrow(|s| s.1.as_ref().is_some_and(|c| c.host == host && c.id == id))
}

#[test]
fn old_calls_cannot_drive_frames_or_clear_new_owner() {
    let lease = Active::claim(Some(HostItem {
        host: "a".into(),
        id: "first".into(),
    }));
    assert!(controls_frames("a", "first"));
    assert!(!controls_frames("b", "first"));
    let next = Active::claim(Some(HostItem {
        host: "b".into(),
        id: "next".into(),
    }));
    assert!(!lease.current());
    drop(lease);
    assert!(!controls_frames("a", "first"));
    assert!(controls_frames("b", "next"));
    drop(next);
    assert!(!controls_frames("b", "next"));
}

/// Keep following the voice owner's incremental transcript while the foreground
/// window is displaying a different conversation. Only clone the Arc-backed
/// transcript on a network change and parse it outside the network lock.
#[derive(Default)]
pub struct BackgroundHistory {
    revision: Option<u64>,
    pub history: crate::history::ChatHistory,
}

impl BackgroundHistory {
    pub fn update(&mut self, network: &crate::network::Network, owner: &HostItem) {
        let revision = *network.changes().borrow();
        if self.revision.replace(revision) == Some(revision) {
            return;
        }
        let incoming = network.read(|app| {
            app.hosts
                .remotes
                .get(&owner.host)?
                .transcripts
                .get(&owner.id)
                .cloned()
        });
        if let Some(incoming) = incoming {
            self.history.update(&incoming);
        }
    }
}
