//! The current call owner accepts structured voice actions from its agent.
use crate::state::{AppState, HostItem};
#[cfg(not(target_arch = "wasm32"))]
use std::{io, path::PathBuf};

#[derive(Debug, PartialEq)]
pub enum Route {
    End,
    Meta,
    Bot(HostItem),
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

/// During Meta resume the id is known before attachment finishes.
pub fn meta_target(
    network: &crate::network::Network,
    settings: &crate::state::Settings,
    chat: Option<HostItem>,
    resuming_on: Option<String>,
) -> Option<HostItem> {
    let item = chat.or_else(|| {
        Some(HostItem {
            host: resuming_on?,
            id: settings.meta_chats.as_ref()?.last()?.clone(),
        })
    })?;
    network
        .read(|app| {
            crate::meta_settings::compatible(settings, &item.id, app.session(&item))
        })
        .then_some(item)
}

/// Defer reading until Realtime starts. The destination transcript can arrive
/// during negotiation. Never fall back to the foreground or previous chat.
pub fn call_history(
    network: crate::network::Network,
    owner: Option<HostItem>,
) -> impl Fn() -> Vec<(&'static str, String)> + Send {
    move || {
        let Some(owner) = owner.as_ref() else {
            return Vec::new();
        };
        let transcript = network.read(|app| {
            app.hosts
                .remotes
                .get(&owner.host)?
                .transcripts
                .get(&owner.id)
                .cloned()
        });
        let Some(transcript) = transcript else {
            return Vec::new();
        };
        let history = crate::history::ChatHistory::read(&transcript);
        recent_messages(&history.blocks[..history.settled()])
    }
}

fn recent_messages(blocks: &[crate::history::ChatBlock]) -> Vec<(&'static str, String)> {
    use crate::history::ChatBlock;
    // Leave room for the developer item within the V3 startup budget.
    let mut remaining = 7000;
    let mut messages = Vec::new();
    for block in blocks.iter().rev() {
        let (role, text) = match block {
            ChatBlock::User(t) | ChatBlock::StartPrompt { text: t, .. } => ("user", t),
            ChatBlock::Reply(t) => ("assistant", t),
            _ => continue,
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let start = text.ceil_char_boundary(text.len().saturating_sub(remaining.min(3500)));
        let tail = &text[start..];
        messages.push((role, tail.to_owned()));
        remaining -= tail.len();
        if remaining < 4 || messages.len() == 32 {
            break;
        }
    }
    messages.reverse();
    messages
}

#[test]
fn realtime_context_is_bounded_visible_dialogue_in_order() {
    use crate::history::ChatBlock::*;
    let messages = recent_messages(&[
        User("old".into()),
        Reply("🚀".repeat(2000)),
        Thinking("private".into()),
        User("question".into()),
        Reply("answer".into()),
    ]);
    assert_eq!(messages[1].1.len(), 3500);
    assert_eq!(
        messages[2..],
        [("user", "question".into()), ("assistant", "answer".into())]
    );
    assert!(messages.iter().all(|(_, text)| text != "private"));
    let many = (0..100).map(|i| User(i.to_string())).collect::<Vec<_>>();
    assert_eq!(recent_messages(&many).len(), 32);
    assert_eq!(recent_messages(&many)[0].1, "68");
}

/// An id's first 8 characters (what list shows, what a switch may name).
fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

/// The chat target names among chats (each its host, id, name, whether it's a Bot's, last used; the last used
/// first): its whole id, else the start of one (6 or more characters), else a Bot's name as matches_bot reads it,
/// else a name that's the same (any case, punctuation aside), else one that has it (3 or more characters). Two in
/// the best tier that matches: which, said back with their ids, not one guessed; none: the last used, said.
fn pick_target<'a>(
    chats: &'a [(&'a String, &'a String, String, bool, f64)],
    target: &str,
) -> Result<(&'a String, &'a String, String), String> {
    let wanted = normalized(target);
    let bot_name = wanted.strip_suffix(" bot").unwrap_or(&wanted).to_owned();
    let tiers: [&dyn Fn(&(&String, &String, String, bool, f64)) -> bool; 5] = [
        &|c| c.1.as_str() == target,
        &|c| target.chars().count() >= 6 && c.1.starts_with(target),
        &|c| c.3 && matches_bot(&c.2, &bot_name),
        &|c| normalized(&c.2) == wanted,
        &|c| wanted.chars().count() >= 3 && normalized(&c.2).contains(&wanted),
    ];
    let said = |list: &[&(&String, &String, String, bool, f64)]| {
        list.iter().map(|c| format!("{} {}", short(c.1), c.2)).collect::<Vec<_>>().join("; ")
    };
    for tier in tiers {
        let found: Vec<_> = chats.iter().filter(|c| tier(c)).collect();
        match found.as_slice() {
            [] => continue,
            [one] => return Ok((one.0, one.1, one.2.clone())),
            many => return Err(format!("More than one chat is {target}: {}. Name one by its id", said(&many[..many.len().min(8)]))),
        }
    }
    let near: Vec<_> = chats.iter().take(8).collect();
    Err(format!("No chat is called {target}. The last used: {}", said(&near)))
}

/// Whose voice settings a box's voice goes by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chooser {
    Bot,
    Meta,
    /// Those of every chat with none of its own.
    Default,
}

#[cfg(not(target_arch = "wasm32"))]
/// The settings a Bot or Meta would have of its own, and whose they'd be. None: any other chat, on the default.
fn own(default: &std::path::Path, bot: Option<&HostItem>, meta: bool) -> Option<(Chooser, PathBuf)> {
    if meta {
        return Some((Chooser::Meta, default.with_file_name("voice-meta")));
    }
    let item = bot?;
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    Some((Chooser::Bot, default.with_file_name("voice-bots").join(hex(&item.host)).join(hex(&item.id))))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn preference(bot: Option<&HostItem>, meta: bool, write: bool) -> io::Result<PathBuf> {
    let default = crate::network::default_home()?.with_file_name("voice-default");
    Ok(match own(&default, bot, meta) {
        Some((_, file)) if write || file.is_file() => file,
        _ => default,
    })
}

#[cfg(not(target_arch = "wasm32"))]
/// Whose settings `preference` reads for it.
pub fn chooser(bot: Option<&HostItem>, meta: bool) -> io::Result<Chooser> {
    let default = crate::network::default_home()?.with_file_name("voice-default");
    Ok(own(&default, bot, meta).filter(|(_, file)| file.is_file()).map_or(Chooser::Default, |(whose, _)| whose))
}

#[test]
fn a_bots_settings_and_metas_are_their_own() {
    let default = std::path::Path::new("/data/voice-default");
    let bot = HostItem { host: "h".into(), id: "b".into() };
    assert_eq!(own(default, None, false), None);
    assert_eq!(own(default, Some(&bot), false), Some((Chooser::Bot, "/data/voice-bots/68/62".into())));
    assert_eq!(own(default, Some(&bot), true), Some((Chooser::Meta, "/data/voice-meta".into())));
}

#[test]
fn tool_targets_match_whole_bot_names() {
    assert!(matches_bot("Stack Slicer (Kube One)", "stack slicer"));
    assert!(matches_bot("Localisation Bot", "localization"));
    assert!(!matches_bot("Stack Slicer Pro", "stack slicer"));
    assert!(!matches_bot("Stack Slicer", "switch me to stack slicer"));
}

// The UI thread owns all voice sessions in a desktop process. Only the most
// recently activated session can receive microphone events or drive frames.
#[derive(Default)]
struct Owner {
    generation: u64,
    bot: Option<HostItem>,
    meta: Option<HostItem>,
    pending: Option<Route>,
    /// What the pending route records once it's taken: (to, from) for a handover, None for back or end.
    pending_handed: Option<(Option<HostItem>, Option<HostItem>)>,
}

thread_local! {
    static ACTIVE: std::cell::RefCell<Owner> = Default::default();
    /// Who handed the call to whom, the latest last (None: Meta): what back hands it to.
    static HANDED: std::cell::RefCell<Vec<(Option<HostItem>, Option<HostItem>)>> = Default::default();
}

#[derive(Debug)]
pub struct Active(u64, Option<tokio::sync::mpsc::UnboundedReceiver<String>>);

impl Active {
    pub fn claim(bot: Option<HostItem>) -> Self {
        ACTIVE.with_borrow_mut(|state| {
            *state = Owner {
                generation: state.generation + 1,
                bot,
                ..Default::default()
            };
            Self(state.generation, None)
        })
    }

    /// Bind once, including a new chat whose id only becomes known after
    /// starting voice. Serialize writes so captions cannot overtake speech.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn bind(
        &mut self,
        network: &crate::network::Network,
        runtime: &tokio::runtime::Handle,
        item: Option<&HostItem>,
        meta: bool,
    ) -> Option<tokio::sync::mpsc::UnboundedSender<(&'static str, String)>> {
        if self.1.is_some() || !self.current() {
            return None;
        }
        let item = item?;
        network.client(&item.host)?;
        let (network, host) = (network.clone(), item.host.clone());
        ACTIVE.with_borrow_mut(|state| {
            if meta {
                state.meta = Some(item.clone());
            } else {
                state.bot = Some(item.clone());
            }
        });
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(&'static str, String)>();
        let (errors, receive) = tokio::sync::mpsc::unbounded_channel();
        self.1 = Some(receive);
        let id = item.id.clone();
        runtime.spawn(async move {
            // (attached to one connection: again to the next, if its host's lost or goes another way meanwhile)
            let mut on = None;
            let mut next = None;
            loop {
                let connected = network.connected(&host);
                if let Some((now, client)) = connected.as_ref().filter(|(now, _)| !meta && on != Some(*now)) {
                    on = Some(*now);
                    if let Err(e) = client.attach_voice_tools(&id).await {
                        let _ = errors.send(format!("Voice tools unavailable: {e}"));
                    }
                }
                let said = match next.take() {
                    Some(said) => said,
                    None => match rx.recv().await {
                        // (its connection looked at anew first)
                        Some(said) => {
                            next = Some(said);
                            continue;
                        }
                        None => return,
                    },
                };
                let (role, text): (&str, String) = said;
                let msg = serde_json::json!({"type":"realtime_message","role":role,"text":text});
                let sent = match connected {
                    Some((_, client)) => client.send_agent_msg(&id, &msg).await,
                    None => Err(crate::connection::Error::Closed),
                };
                if let Err(e) = sent {
                    let _ = errors.send(format!("Could not save voice transcript: {e}"));
                }
            }
        });
        Some(tx)
    }

    pub fn error(&mut self) -> Option<String> {
        self.1.as_mut()?.try_recv().ok()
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
            let route = state.pending.take();
            // (a handover kept once it's taken, not as it's asked for: back returns only one that happened)
            if route.is_some()
                && let Some(handed) = state.pending_handed.take()
            {
                HANDED.with_borrow_mut(|h| {
                    h.push(handed);
                    let over = h.len().saturating_sub(32);
                    h.drain(..over);
                });
            }
            route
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
        // (any chat the call can go to, a Bot's or not (owner, 2026-12-13: "an arbitrary restriction"): not archived,
        // not read-only, not Meta's own; its name its Bot's, else its title; the last used first)
        let metas = app.settings.meta_chats.clone().unwrap_or_default();
        let chats = || {
            let metas = &metas;
            let mut all: Vec<_> = app
                .hosts
                .remotes
                .iter()
                .filter(|(_, r)| !r.deactivated)
                .flat_map(|(host, remote)| {
                    remote.chats.iter().filter_map(move |chat| {
                        (chat.archived != Some(true) && !crate::main_menu::read_only(&app.settings, &chat.id) && !metas.contains(&chat.id))
                            .then(|| (host, &chat.id, crate::desktop::chat_title(chat), chat.bot.as_ref().is_some_and(Option::is_some), crate::desktop::last_used(chat)))
                    })
                })
                .collect();
            all.sort_by(|a, b| b.4.total_cmp(&a.4));
            all
        };
        let (route, message) = match args["action"].as_str() {
            Some("list") => {
                // (the Bots, then the 20 chats last used: short, so a switch can name one straight after)
                let all = chats();
                let pick = all.iter().filter(|c| c.3).chain(all.iter().filter(|c| !c.3).take(20));
                let lines: Vec<String> = pick
                    .map(|(host, id, name, bot, _)| format!("{} {name}{} (host {host})", short(id), if *bot { " [Bot]" } else { "" }))
                    .collect();
                return Ok(format!("Meta, and these chats (id, name). Switch with target set to a name or id:\n{}", lines.join("\n")));
            }
            Some("end") => (Route::End, "Ending voice call".to_owned()),
            // (to whoever handed it here, the one who had it before: one call, no list; that handover used up)
            Some("back") => {
                let me = (!meta).then(|| caller.clone());
                let from = HANDED.with_borrow_mut(|h| {
                    let at = h.iter().rposition(|(to, _)| *to == me)?;
                    Some(h.remove(at).1)
                });
                let still = |item: &HostItem| chats().iter().any(|c| c.0 == &item.host && c.1 == &item.id);
                match from {
                    Some(None) if !meta => (Route::Meta, "Handing the call back to Meta".to_owned()),
                    Some(Some(item)) if still(&item) => {
                        let name = app.session(&item).map(crate::desktop::chat_title).unwrap_or_default();
                        (Route::Bot(item), format!("Handing the call back to {name}"))
                    }
                    _ => return Err("Nobody that can take it handed this call here: switch to a chat by its name instead".into()),
                }
            }
            Some("meta") if meta => return Ok("Already talking to Meta".into()),
            Some("meta") => (Route::Meta, "Switching to Meta".to_owned()),
            Some("switch") => {
                let target = args["target"]
                    .as_str()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or("Name the chat or Bot to switch to (its name, title or id)")?;
                let host_filter = args["host"].as_str();
                let all: Vec<_> = chats().into_iter().filter(|c| host_filter.is_none_or(|h| h == c.0.as_str())).collect();
                let (host, id, label) = pick_target(&all, target)?;
                let item = HostItem {
                    host: host.clone(),
                    id: id.clone(),
                };
                if &item == caller {
                    return Ok("Already talking to that chat".into());
                }
                (Route::Bot(item), format!("Switching to {label}"))
            }
            _ => return Err("Expected switch, back, meta, end or list".into()),
        };
        if state.pending.is_some() {
            return Err("A voice change is already pending".into());
        }
        // (kept once it's taken, so back can return it: a forward handover, not back's own)
        let backing = args["action"].as_str() == Some("back");
        state.pending_handed = match &route {
            Route::Meta if !backing => Some((None, (!meta).then(|| caller.clone()))),
            Route::Bot(item) if !backing => Some((Some(item.clone()), (!meta).then(|| caller.clone()))),
            _ => None,
        };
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

#[test]
fn a_switch_names_any_chat_in_one_call() {
    let (h, a, b, c) = ("mac".to_string(), "85056a27-3570".to_string(), "1b1f3242-df0c".to_string(), "9ce2eb6d-ae0e".to_string());
    let chats = vec![
        (&h, &a, "Add full Space Edits to App Lab".to_string(), false, 30.0),
        (&h, &b, "Stack Slicer (Kube One)".to_string(), true, 20.0),
        (&h, &c, "Release notes".to_string(), false, 10.0),
    ];
    assert_eq!(pick_target(&chats, "space edits").map(|t| t.1.clone()), Ok(a.clone()));
    assert_eq!(pick_target(&chats, "Stack Slicer bot").map(|t| t.1.clone()), Ok(b.clone()));
    assert_eq!(pick_target(&chats, "9ce2eb").map(|t| t.1.clone()), Ok(c.clone()));
    assert_eq!(pick_target(&chats, "release notes").map(|t| t.1.clone()), Ok(c.clone()));
    assert!(pick_target(&chats, "nothing like it").is_err());
    // (too short to be a part of a name: not guessed)
    assert!(pick_target(&chats, "re").is_err());
    // (two the same: which, said, not guessed)
    let d = "d1d1d1d1-0000".to_string();
    let twice = vec![(&h, &a, "Planning".to_string(), false, 2.0), (&h, &d, "Planning".to_string(), false, 1.0)];
    assert!(pick_target(&twice, "planning").unwrap_err().contains("More than one"));
}
