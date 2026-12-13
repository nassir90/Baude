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
    // Indirect requests need the agent to resolve the intended bot.
    found.map(Route::Bot)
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
        "Connect me to whoever handles localization",
        "Switch me to Missing Bot",
        "Don't switch me to Meta",
        "What happens if I say switch me to Stack Slicer?",
        "Switch to the Meta shell and open a terminal",
    ] {
        assert_eq!(route(&app, text), None);
    }
}

// The UI thread owns all voice sessions in a desktop process. Only the most
// recently activated session can receive microphone events or drive frames.
#[derive(Default)]
struct Owner {
    generation: u64,
    bot: Option<HostItem>,
    meta: Option<HostItem>,
    pending: Option<Route>,
}

thread_local! {
    static ACTIVE: std::cell::RefCell<Owner> = Default::default();
}

#[derive(Debug)]
pub struct Active(u64);

impl Active {
    pub fn claim(bot: Option<HostItem>) -> Self {
        ACTIVE.with_borrow_mut(|state| {
            *state = Owner {
                generation: state.generation + 1,
                bot,
                ..Default::default()
            };
            Self(state.generation)
        })
    }

    pub fn current(&self) -> bool {
        ACTIVE.with_borrow(|state| state.generation == self.0)
    }

    /// The Meta chat can be created after the call starts. Only the
    /// window holding this lease may take a requested transfer.
    pub fn take_route(&self, meta: Option<HostItem>) -> Option<Route> {
        ACTIVE.with_borrow_mut(|state| {
            if state.generation != self.0 {
                return None;
            }
            state.meta = meta;
            state.pending.take()
        })
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE.with_borrow_mut(|s| {
            if s.generation == self.0 {
                *s = Owner {
                    generation: s.generation,
                    ..Default::default()
                };
            }
        });
    }
}
pub(crate) fn controls_frames(host: &str, id: &str) -> bool {
    ACTIVE.with_borrow(|s| s.bot.as_ref().is_some_and(|c| c.host == host && c.id == id))
}

/// Resolve structured tool arguments against the live sidebar. Never
/// interpret agent-generated speech as a command or pick an ambiguous bot.
pub(crate) fn voice_tool(
    app: &AppState,
    caller: &HostItem,
    meta: bool,
    args: &serde_json::Value,
) -> Result<String, String> {
    ACTIVE.with_borrow_mut(|state| {
        let owner = if meta { &state.meta } else { &state.bot };
        if owner.as_ref() != Some(caller) {
            return Err("Only the current voice owner can control the call".into());
        }
        let bots = || {
            app.hosts
                .remotes
                .iter()
                .filter(|(_, r)| !r.deactivated)
                .flat_map(|(host, remote)| {
                    remote.chats.iter().filter_map(move |chat| {
                        let bot = chat.bot.as_ref()?.as_ref()?;
                        (chat.archived != Some(true)
                            && !crate::main_menu::read_only(&app.settings, &chat.id))
                        .then_some((host, &chat.id, &bot.name))
                    })
                })
        };
        let (route, message) = match args["action"].as_str() {
            Some("list") => {
                let available: Vec<_> = bots()
                    .map(|(host, id, name)| {
                        serde_json::json!({
                            "host":host,"id":id,"name":name
                        })
                    })
                    .collect();
                return Ok(serde_json::json!({"bots": available, "meta":true}).to_string());
            }
            Some("end") => (Route::End, "Ending voice call".to_owned()),
            Some("meta") if meta => return Ok("Already talking to Meta".into()),
            Some("meta") => (Route::Meta, "Switching to Meta".to_owned()),
            Some("switch") => {
                let target = args["target"]
                    .as_str()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or("Specify a bot name or id")?;
                let host_filter = args["host"].as_str();
                let normalized = normalized(target);
                let name = normalized.strip_suffix(" bot").unwrap_or(&normalized);
                let mut options = bots().filter(|(host, id, label)| {
                    host_filter.is_none_or(|h| h == host.as_str())
                        && (id.as_str() == target || matches_bot(label, name))
                });
                let (host, id, label) = options
                    .next()
                    .ok_or("No available bot matches. Use list to see the choices.")?;
                if options.next().is_some() {
                    return Err("Ambiguous bot. Use list, then specify its host and id.".into());
                }
                let item = HostItem {
                    host: host.clone(),
                    id: id.clone(),
                };
                if &item == caller {
                    return Ok("Already talking to that bot".into());
                }
                (Route::Bot(item), format!("Switching to {label}"))
            }
            _ => return Err("Expected list, switch, meta or end".into()),
        };
        if state.pending.is_some() {
            return Err("A voice change is already pending".into());
        }
        state.pending = Some(route);
        Ok(message)
    })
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
