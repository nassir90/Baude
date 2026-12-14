//! A Bot's browser in Baude's own process (macOS; GTK's emission_host.rs, browserpane.py's Here): its host process asks
//! Baude first ("home", the profile socket the daemon calls before it starts an Emission of its own: emission.rs
//! call_bot), and Baude takes the Bot's browser over: an Emission that has its profile, idle, is asked to go (its tabs
//! written down), its profile locked here, and its pages made in Baude's window (WKWebView, through wry), its socket
//! served here, so the Bot's tools drive it as before. The Browser page then shows its pages themselves, native,
//! nothing streamed. It's the Bot's again in a process of its own once Baude lets it go (idle out of sight, someone's
//! Emission asking for the profile) or quits.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use client_core::{
    emission::{
        AGENT_IDLE_S,
        profiles::{bot_profile, call, lock_profile, profile_socket, profiles, unlock_profile},
        protocol::{InfoReply, OkReply},
    },
    lines::{self, Asked},
};
use gpui::{AnyWindowHandle, App, AppContext, AsyncApp, Entity, Window, WindowId};

use super::EmissionView;

/// An Emission busy this recently isn't taken over (a Bot's tools at it).
const IDLE_TAKE_S: f64 = 5.0;
/// How long its lock's waited for, once it's been asked to go.
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// A browser let go of, or that couldn't be taken, isn't asked for again for this long.
const COOL: Duration = Duration::from_secs(15);
/// A Browser page that asked for a Bot's browser (want) doesn't ask again for this long.
const WANT_AGAIN: Duration = Duration::from_secs(2);

/// A Bot's browser hosted here: its pages (made in window, drawn only there).
#[derive(Clone)]
pub struct Here {
    pub view: Entity<EmissionView>,
    pub window: WindowId,
}

thread_local! {
    /// The Bots' browsers hosted here, by their profile.
    static HERE: RefCell<HashMap<String, Here>> = RefCell::default();
    /// The home socket, served while Baude runs.
    static HOME: RefCell<Option<lines::Server>> = const { RefCell::new(None) };
    /// The window pages are made in (the first Baude window's).
    static WINDOW: RefCell<Option<AnyWindowHandle>> = const { RefCell::new(None) };
    /// Profiles being taken over now (one at a time each).
    static TAKING: RefCell<HashSet<String>> = RefCell::default();
    /// When each profile was last let go of, or couldn't be taken.
    static COOLING: RefCell<HashMap<String, Instant>> = RefCell::default();
    /// Each Bot's profile (its id and name's), as looked up (bot_profile reads and may write the profiles' list).
    static PIDS: RefCell<HashMap<(String, Option<String>), String>> = RefCell::default();
    /// When a Browser page last asked for each Bot's browser.
    static WANTED: RefCell<HashMap<String, Instant>> = RefCell::default();
    /// Whether a Bot (its id) is one of this Mac's own host's: only those are hosted here.
    static OURS: RefCell<Option<Box<dyn Fn(&str) -> bool>>> = const { RefCell::new(None) };
}

/// A Bot's browser hosted here, by the Bot's id and name (the Browser page's), if it is.
pub fn here(bot: &str, name: Option<&str>) -> Option<Here> {
    if HERE.with_borrow(HashMap::is_empty) {
        return None;
    }
    let pid = PIDS.with_borrow(|p| p.get(&(bot.to_owned(), name.map(str::to_owned))).cloned())?;
    HERE.with_borrow(|h| h.get(&pid).cloned())
}

/// Every Bot's browser hosted in window out of sight: whatever draws one this frame (page()) shows it again. A Baude
/// window's, as it's drawn: a native page is over everything, so it's out of sight unless its place is drawn.
pub fn hide_in(window: WindowId, cx: &App) {
    HERE.with_borrow(|h| {
        for here in h.values().filter(|here| here.window == window) {
            here.view.read(cx).out_of_sight();
        }
    });
}

/// As Baude's first window opens: the home socket served (its host process asks here before it starts a Bot's
/// Emission), pages made in window; ours says which Bots are this Mac's own host's. Idle ones out of sight let go of
/// every minute.
pub fn start(window: AnyWindowHandle, ours: impl Fn(&str) -> bool + 'static, cx: &mut App) {
    if WINDOW.with_borrow(Option::is_some) {
        return;
    }
    WINDOW.with_borrow_mut(|w| *w = Some(window));
    OURS.with_borrow_mut(|o| *o = Some(Box::new(ours)));
    let Ok(path) = profile_socket("home") else { return };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Asked>();
    match lines::Server::listen(path, "baude-home", tx) {
        Ok(server) => HOME.with_borrow_mut(|h| *h = Some(server)),
        Err(why) => return eprintln!("baude: Emission's home socket: {why}"),
    }
    cx.spawn(async move |cx| {
        while let Some(asked) = rx.recv().await {
            take(asked, cx);
        }
    })
    .detach();
    // (as emission.py's Here.idle_check: idle for the Bot's own Emission's while, and not in sight, let go of)
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(60)).await;
            // (its window closed: every Bot's browser in it let go of (its pages gone with it), none made again)
            let gone = WINDOW.with_borrow(|w| *w).is_none_or(|w| cx.update_window(w, |_, _, _| ()).is_err());
            let idle: Vec<Here> = cx.update(|cx| {
                HERE.with_borrow(|h| {
                    h.values()
                        .filter(|here| {
                            let v = here.view.read(cx);
                            gone || (!v.in_sight() && v.idle_for() > Duration::from_secs(AGENT_IDLE_S))
                        })
                        .cloned()
                        .collect::<Vec<Here>>()
                })
            });
            if gone {
                WINDOW.with_borrow_mut(|w| *w = None);
            }
            for here in idle {
                cx.update(|cx| here.view.read(cx).let_go());
            }
        }
    })
    .detach();
}

/// host {bot, name}: the Bot's browser taken over and hosted here; answered once it's ready (or why it isn't).
fn take(asked: Asked, cx: &mut AsyncApp) {
    let ask: serde_json::Value = asked.parse().unwrap_or_default();
    let (bot, name) = (ask["bot"].as_str().unwrap_or_default().to_owned(), ask["name"].as_str().map(str::to_owned));
    if ask["op"] != "host" || !client_core::connection::valid_id(&bot) {
        return asked.fail("home takes host {bot, name}");
    }
    cx.spawn(async move |cx| match host(&bot, name.as_deref(), cx).await {
        Ok(()) => asked.answer_typed(&OkReply { ok: true }),
        Err(why) => asked.fail(why),
    })
    .detach();
}

/// A Browser page showing a Bot of this Mac's: its browser hosted here if it isn't (its Emission idle).
pub fn want(bot: &str, name: Option<&str>, cx: &mut App) {
    // (asked as the page's drawn: once in a while, not at every frame)
    let again = WANTED.with_borrow_mut(|w| match w.get(bot) {
        Some(at) if at.elapsed() < WANT_AGAIN => false,
        _ => {
            w.insert(bot.to_owned(), Instant::now());
            true
        }
    });
    if !again {
        return;
    }
    let (bot, name) = (bot.to_owned(), name.map(str::to_owned));
    cx.spawn(async move |cx| {
        let _ = host(&bot, name.as_deref(), cx).await;
    })
    .detach();
}

fn cooling(pid: &str) -> bool {
    COOLING.with_borrow(|c| c.get(pid).is_some_and(|at| at.elapsed() < COOL))
}

fn cool(pid: &str) {
    COOLING.with_borrow_mut(|c| c.insert(pid.to_owned(), Instant::now()));
}

/// The Bot's browser hosted here: an Emission that has its profile (idle) asked to go, its profile locked here, its
/// pages made in Baude's window and its socket served here. Only a Bot of this Mac's own host's; one at a time; not
/// again soon after it's been let go of or couldn't be.
async fn host(bot: &str, name: Option<&str>, cx: &mut AsyncApp) -> Result<(), String> {
    if !client_core::connection::valid_id(bot) {
        return Err("not a Bot".into());
    }
    if !OURS.with_borrow(|o| o.as_ref().is_some_and(|ours| ours(bot))) {
        return Err("not a Bot of this Mac's".into());
    }
    // (off the main thread: bot_profile writes the profiles' list)
    let (b, n) = (bot.to_owned(), name.map(str::to_owned));
    let key = (bot.to_owned(), name.map(str::to_owned));
    let pid = match PIDS.with_borrow(|p| p.get(&key).cloned()) {
        Some(pid) => pid,
        None => {
            let pid = cx.background_executor().spawn(async move { bot_profile(&b, n.as_deref()) }).await;
            PIDS.with_borrow_mut(|p| p.insert(key, pid.clone()));
            pid
        }
    };
    if HERE.with_borrow(|h| h.contains_key(&pid)) {
        return Ok(());
    }
    if cooling(&pid) {
        return Err("the Bot's browser was let go of a moment ago".into());
    }
    if !TAKING.with_borrow_mut(|t| t.insert(pid.clone())) {
        return Err("the Bot's browser is being taken over already".into());
    }
    let took = take_over(&pid, cx).await;
    TAKING.with_borrow_mut(|t| t.remove(&pid));
    if took.is_err() {
        cool(&pid);
    }
    took
}

async fn take_over(pid: &str, cx: &mut AsyncApp) -> Result<(), String> {
    // (off the main thread: asking its Emission and waiting for its lock)
    let p = pid.to_owned();
    cx.background_executor()
        .spawn(async move {
            if let Ok(info) = call::<_, InfoReply>(&p, &serde_json::json!({"op": "info"}), Duration::from_secs(3)) {
                if info.pid == std::process::id() {
                    return Ok(()); // (it's this process's: taken already)
                }
                if !info.agent {
                    return Err("someone's own Emission has the Bot's profile".to_owned());
                }
                if info.hosted {
                    return Err("another app hosts the Bot's browser".to_owned());
                }
                // (watched from elsewhere (a Browser pane, the phone): drawn where it is, for them)
                if info.watchers > 0 {
                    return Err("someone's watching the Bot's browser".to_owned());
                }
                if info.idle_s < IDLE_TAKE_S {
                    return Err("the Bot's browser is busy".to_owned());
                }
                let _ = call::<_, OkReply>(&p, &serde_json::json!({"op": "quit", "from_pane": true}), Duration::from_secs(3));
            }
            let since = Instant::now();
            while !lock_profile(&p) {
                if since.elapsed() > LOCK_WAIT {
                    return Err("the Bot's browser didn't let its profile go".to_owned());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(())
        })
        .await?;
    if HERE.with_borrow(|h| h.contains_key(pid)) {
        return Ok(());
    }
    let profile = profiles().into_iter().find(|p| p.id == pid).map_or_else(|| "Bot".to_owned(), |p| p.name);
    let Some(handle) = WINDOW.with_borrow(|w| *w) else {
        unlock_profile(pid);
        return Err("Baude has no window to show it in".into());
    };
    let p = pid.to_owned();
    let made = handle.update(cx, |_, window: &mut Window, cx| {
        let release = {
            let p = p.clone();
            move || released(&p)
        };
        let view = EmissionView::bot(profile, p.clone(), release, window, cx);
        // (out of sight till a Browser page draws it)
        view.read(cx).out_of_sight();
        Here { view, window: window.window_handle().window_id() }
    });
    match made {
        Ok(here) => {
            HERE.with_borrow_mut(|h| h.insert(p, here));
            // (the Browser pages drawn again: one showing the Bot's draws its pages now)
            cx.update(|cx| cx.refresh_windows());
            Ok(())
        }
        Err(why) => {
            unlock_profile(pid);
            Err(format!("its window is gone: {why}"))
        }
    }
}

/// Let go of: out of what's hosted; its lock a moment on (its pages' store let go of first); the Bot's again, in an Emission of its own as its tools next ask.
fn released(pid: &str) {
    HERE.with_borrow_mut(|h| h.remove(pid));
    cool(pid);
    let p = pid.to_owned();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        // (not taken here again meanwhile: it cools for longer than this)
        unlock_profile(&p);
    });
}
