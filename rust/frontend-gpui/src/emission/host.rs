//! A Bot's browser in Baude's own process (macOS; GTK's emission_host.rs): its host process asks
//! Baude first (the first of those running here: "home", the profile socket the daemon calls before it starts an Emission of its own: emission.rs
//! call_bot), and Baude takes the Bot's browser over: an Emission that has its profile, idle, is asked to go (its tabs
//! written down), its profile locked here, and its pages made in Baude's window (WKWebView, through wry), its socket
//! served here, so the Bot's tools drive it as before. The Browser page then shows its pages themselves, native,
//! nothing streamed. It's the Bot's again in a process of its own once Baude lets it go (idle out of sight, someone's
//! Emission asking for the profile) or quits.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{
    emission::{
        AGENT_IDLE_S,
        profiles::{AtHome, HostWindows, bot_profile, can_host, call, lock_profile, profile_socket, profiles, unlock_profile},
        protocol::{InfoReply, OkReply},
    },
    lines::{self, Asked},
};
use gpui::{AnyWindowHandle, App, AppContext, AsyncApp, Entity, Window, WindowId};

use super::EmissionView;

/// How long its lock's waited for, once it's been asked to go.
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// A browser let go of, or that couldn't be taken, isn't asked for again for this long.
const COOL: Duration = Duration::from_secs(15);
/// How often it's looked whether the home socket is served here, and can be if it isn't (another Baude has it).
const HOME_AGAIN: Duration = Duration::from_secs(5);
/// A Browser page that asked for a Bot's browser (want) doesn't ask again for this long.
const WANT_AGAIN: Duration = Duration::from_secs(2);

/// A Bot's browser hosted here: its pages (made in window, drawn only there).
#[derive(Clone)]
pub struct Here {
    pub view: Entity<EmissionView>,
    pub window: WindowId,
}

struct Service {
    _quit: gpui::Subscription,
    /// None: another Baude has it (or it couldn't be made). Bots' browsers are still shown here, as their pages ask.
    home: Option<AtHome>,
    _keep_home: gpui::Task<()>,
    _requests: gpui::Task<()>,
    _idle: gpui::Task<()>,
}

struct Shell {
    _closed: gpui::Subscription,
    handle: AnyWindowHandle,
    ours: Box<dyn Fn(&str) -> bool>,
    // Background profile probes hold only a weak reference across blocking I/O.
    lifetime: Arc<()>,
}

thread_local! {
    /// The Bots' browsers hosted here, by their profile.
    static HERE: RefCell<HashMap<String, Here>> = RefCell::default();
    static WINDOWS: RefCell<HostWindows<Shell, Service>> = const { RefCell::new(HostWindows::new()) };
    /// Profiles being taken over now (one at a time each).
    static TAKING: RefCell<HashSet<String>> = RefCell::default();
    /// When each profile was last let go of, or couldn't be taken.
    static COOLING: RefCell<HashMap<String, Instant>> = RefCell::default();
    /// Each Bot's profile (its id and name's), as looked up (bot_profile reads and may write the profiles' list).
    static PIDS: RefCell<HashMap<(String, Option<String>), String>> = RefCell::default();
    /// When a Browser page last asked for each Bot's browser.
    static WANTED: RefCell<HashMap<String, Instant>> = RefCell::default();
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
    let closed = cx.on_window_closed(move |cx, id| {
        if id != window.window_id() { return; }
        if WINDOWS.with_borrow_mut(|windows| windows.close(|shell| shell.handle.window_id() == id)) {
            let views: Vec<_> = HERE.with_borrow(|h| h.values().filter(|v| v.window == id).cloned().collect());
            for here in views {
                here.view.read(cx).let_go(true);
            }
            WANTED.with_borrow_mut(HashMap::clear);
            cx.refresh_windows();
        }
    });
    let shell = Shell { _closed: closed, handle: window, ours: Box::new(ours), lifetime: Arc::new(()) };
    WINDOWS.with_borrow_mut(|windows| windows.register(shell, || serve(cx)));
}

fn serve(cx: &mut App) -> Service {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Asked>();
    let mut said = None;
    let mut keep = move |home: &mut Option<AtHome>| {
        let kept = profile_socket("home").and_then(|path| AtHome::keep(home, &path, &tx));
        let why = kept.err().map(|why| why.to_string());
        if let Some(why) = why.as_ref().filter(|_| why != said) {
            eprintln!("baude: Emission's home socket: {why}");
        }
        said = why;
    };
    let mut home = None;
    keep(&mut home);
    let keep_home = cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(HOME_AGAIN).await;
            WINDOWS.with_borrow_mut(|windows| windows.service().map(|service| keep(&mut service.home)));
        }
    });
    let requests = cx.spawn(async move |cx| {
        while let Some(asked) = rx.recv().await {
            take(asked, cx);
        }
    });
    let idle = cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(60)).await;
            cx.update(|cx| {
                let views: Vec<_> = HERE.with_borrow(|h| h.values().cloned().collect());
                for here in views {
                    let v = here.view.read(cx);
                    if !v.in_sight() && v.idle_for() > Duration::from_secs(AGENT_IDLE_S) {
                        v.let_go(false);
                    }
                }
            });
        }
    });
    // App shutdown clears windows without necessarily closing each one first.
    let quit = cx.on_app_quit(|cx| {
        let views: Vec<_> = HERE.with_borrow(|h| h.values().cloned().collect());
        for here in views {
            let model = &here.view.read(cx).model;
            model.interrupt("bot_browser.quit_during_action");
            model.let_go();
        }
        async {}
    });
    Service { _quit: quit, home, _keep_home: keep_home, _requests: requests, _idle: idle }
}

/// host {bot, name}: the Bot's browser taken over and hosted here; answered once it's ready (or why it isn't).
fn take(asked: Asked, cx: &mut AsyncApp) {
    let ask: serde_json::Value = asked.parse().unwrap_or_default();
    let (bot, name) = (ask["bot"].as_str().unwrap_or_default().to_owned(), ask["name"].as_str().map(str::to_owned));
    if ask["op"] != "host" || !client_core::wire::text::is_id(&bot) {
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
    if !client_core::wire::text::is_id(bot) {
        return Err("not a Bot".into());
    }
    if !WINDOWS.with_borrow(|w| w.eligible(|shell| (shell.ours)(bot)).is_some()) {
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
    let took = take_over(&pid, bot, cx).await;
    TAKING.with_borrow_mut(|t| t.remove(&pid));
    if took.is_err() {
        cool(&pid);
    }
    took
}

async fn take_over(pid: &str, bot: &str, cx: &mut AsyncApp) -> Result<(), String> {
    // Re-evaluate the eligible windows on the main thread after a slow info
    // probe. Retry only the window lookup, never a command already issued.
    let p = pid.to_owned();
    let info = cx.background_executor().spawn(async move {
        call::<_, InfoReply>(&p, &serde_json::json!({"op": "info"}), Duration::from_secs(3))
    }).await;
    if let Ok(info) = info {
        if info.pid == std::process::id() {
            return Ok(());
        }
        can_host(&info).map_err(str::to_owned)?;
        loop {
            let probe = WINDOWS.with_borrow(|w| {
                w.eligible(|shell| (shell.ours)(bot)).map(|shell| Arc::downgrade(&shell.lifetime))
            }).ok_or("Baude has no window for this Bot")?;
            let p = pid.to_owned();
            let sent = cx.background_executor().spawn(async move {
                if probe.upgrade().is_none() {
                    return false;
                }
                let _ = call::<_, OkReply>(&p, &serde_json::json!({"op": "quit", "from_pane": true}), Duration::from_secs(3));
                true
            }).await;
            if sent { break; }
        }
    }
    let p = pid.to_owned();
    cx.background_executor().spawn(async move {
        let since = Instant::now();
        while !lock_profile(&p) {
            if since.elapsed() > LOCK_WAIT {
                return Err("the Bot's browser didn't let its profile go".to_owned());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }).await?;
    if HERE.with_borrow(|h| h.contains_key(pid)) {
        return Ok(());
    }
    #[cfg(all(test, feature = "snapshot"))]
    if let Some(close) = tests::CLOSE_AFTER_PROBE.take() {
        close.update(cx, |_, window, _| window.remove_window()).unwrap();
    }
    let profile = profiles().into_iter().find(|p| p.id == pid).map_or_else(|| "Bot".to_owned(), |p| p.name);
    let mut stale = HashSet::new();
    while let Some(handle) = WINDOWS.with_borrow(|windows| {
        windows.eligible(|shell| !stale.contains(&shell.handle.window_id()) && (shell.ours)(bot))
            .map(|shell| shell.handle)
    }) {
        let p = pid.to_owned();
        let made = handle.update(cx, |_, window: &mut Window, cx| {
            let release = {
                let p = p.clone();
                move || released(&p)
            };
            let view = EmissionView::bot(profile.clone(), p.clone(), release, window, cx);
            // (out of sight till a Browser page draws it)
            view.read(cx).out_of_sight();
            Here { view, window: window.window_handle().window_id() }
        });
        if let Ok(here) = made {
            HERE.with_borrow_mut(|h| h.insert(p, here));
            cx.update(|cx| cx.refresh_windows());
            return Ok(());
        }
        stale.insert(handle.window_id());
    }
    unlock_profile(pid);
    Err("Baude has no window to show it in".into())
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


#[cfg(all(test, feature = "snapshot"))]
mod tests;
