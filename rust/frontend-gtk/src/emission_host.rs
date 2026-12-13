//! A Bot's browser in Baude's own process (browserpane.py's Here, macOS): its host process asks Baude first ("home",
//! the profile socket the daemon calls before it starts an Emission of its own: emission.rs call_bot), and Baude takes
//! the Bot's browser over: an Emission that has its profile, idle, is asked to go (its tabs written down), its profile
//! locked here, and its window made in this process (emission_gtk's, never shown), its socket served here, so the Bot's
//! tools drive it as before. The Browser page then shows its pages themselves, native, nothing streamed. It's the
//! Bot's again in a process of its own once Baude lets it go (idle, someone's Emission asking for the profile) or quits.
//! Elsewhere (Linux: a Bot's input is its own display's) every browser is streamed.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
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
use gtk::{glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

/// An Emission busy this recently isn't taken over (a Bot's tools at it).
const IDLE_TAKE_S: f64 = 5.0;
/// How long its lock's waited for, once it's been asked to go.
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// A browser let go of, or that couldn't be taken, isn't asked for again for this long (someone's own Emission that
/// asked for its profile gets it; a busy one isn't taken in its next pause).
const COOL: Duration = Duration::from_secs(15);

/// A Bot's browser hosted here: its window (never shown) and what it shows (its pages and their bar).
pub struct Here {
    pub window: Rc<emission_gtk::Window>,
    pub content: gtk::Widget,
}

thread_local! {
    /// The Bots' browsers hosted here, by their profile.
    static HERE: RefCell<HashMap<String, Rc<Here>>> = RefCell::default();
    /// The home socket, served while Baude runs.
    static HOME: RefCell<Option<lines::Server>> = const { RefCell::new(None) };
    /// Profiles being taken over now (one at a time each).
    static TAKING: RefCell<HashSet<String>> = RefCell::default();
    /// When each profile was last let go of, or couldn't be taken: not asked for again for COOL.
    static COOLING: RefCell<HashMap<String, Instant>> = RefCell::default();
    /// Whether a Bot (its id) is one of this Mac's own host's: only those are hosted here.
    static OURS: RefCell<Option<Box<dyn Fn(&str) -> bool>>> = const { RefCell::new(None) };
}

/// A Bot's browser hosted here, by the Bot's id and name (the Browser page's), if it is.
pub fn here(bot: &str, name: Option<&str>) -> Option<Rc<Here>> {
    let pid = bot_profile(bot, name);
    HERE.with_borrow(|h| h.get(&pid).cloned())
}

/// As Baude starts: the home socket served (its host process asks here before it starts a Bot's Emission); ours says
/// which Bots are this Mac's own host's. Idle ones out of sight let go of every minute.
pub fn start(app: &adw::Application, ours: impl Fn(&str) -> bool + 'static) {
    OURS.with_borrow_mut(|o| *o = Some(Box::new(ours)));
    let Ok(path) = profile_socket("home") else { return };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Asked>();
    match lines::Server::listen(path, "baude-home", tx) {
        Ok(server) => HOME.with_borrow_mut(|h| *h = Some(server)),
        Err(why) => return eprintln!("baude: Emission's home socket: {why}"),
    }
    let app = app.clone();
    glib::spawn_future_local(async move {
        while let Some(asked) = rx.recv().await {
            take(&app, asked);
        }
    });
    // (as emission.py's Here.idle_check: idle for the Bot's own Emission's while, and not in sight, let go of)
    glib::timeout_add_seconds_local(60, || {
        let idle: Vec<Rc<Here>> = HERE.with_borrow(|h| {
            h.values()
                .filter(|here| !here.content.is_mapped() && here.window.idle_for() > Duration::from_secs(AGENT_IDLE_S))
                .cloned()
                .collect()
        });
        for here in idle {
            here.window.let_go();
        }
        glib::ControlFlow::Continue
    });
}

/// host {bot, name}: the Bot's browser taken over and hosted here; answered once it's ready (or why it isn't).
fn take(app: &adw::Application, asked: Asked) {
    let ask: serde_json::Value = asked.parse().unwrap_or_default();
    let (bot, name) = (ask["bot"].as_str().unwrap_or_default().to_owned(), ask["name"].as_str().map(str::to_owned));
    if ask["op"] != "host" || !client_core::connection::valid_id(&bot) {
        return asked.fail("home takes host {bot, name}");
    }
    let app = app.clone();
    glib::spawn_future_local(async move {
        match host(&app, &bot, name.as_deref()).await {
            Ok(()) => asked.answer_typed(&OkReply { ok: true }),
            Err(why) => asked.fail(why),
        }
    });
}

/// A Browser page showing a Bot of this Mac's: its browser hosted here if it isn't (its Emission idle).
pub fn want(app: &adw::Application, bot: &str, name: Option<&str>) {
    let (app, bot, name) = (app.clone(), bot.to_owned(), name.map(str::to_owned));
    glib::spawn_future_local(async move {
        let _ = host(&app, &bot, name.as_deref()).await;
    });
}

fn cooling(pid: &str) -> bool {
    COOLING.with_borrow(|c| c.get(pid).is_some_and(|at| at.elapsed() < COOL))
}

fn cool(pid: &str) {
    COOLING.with_borrow_mut(|c| c.insert(pid.to_owned(), Instant::now()));
}

/// The Bot's browser hosted here: an Emission that has its profile (idle) asked to go, its profile locked here, its
/// window made in this process and its socket served here. Only a Bot of this Mac's own host's; one at a time; not
/// again soon after it's been let go of or couldn't be.
async fn host(app: &adw::Application, bot: &str, name: Option<&str>) -> Result<(), String> {
    if !client_core::connection::valid_id(bot) {
        return Err("not a Bot".into());
    }
    if !OURS.with_borrow(|o| o.as_ref().is_some_and(|ours| ours(bot))) {
        return Err("not a Bot of this Mac's".into());
    }
    let pid = bot_profile(bot, name);
    if HERE.with_borrow(|h| h.contains_key(&pid)) {
        return Ok(());
    }
    if cooling(&pid) {
        return Err("the Bot's browser was let go of a moment ago".into());
    }
    if !TAKING.with_borrow_mut(|t| t.insert(pid.clone())) {
        return Err("the Bot's browser is being taken over already".into());
    }
    let took = take_over(app, &pid).await;
    TAKING.with_borrow_mut(|t| t.remove(&pid));
    if took.is_err() {
        cool(&pid);
    }
    took
}

async fn take_over(app: &adw::Application, pid: &str) -> Result<(), String> {
    // (off the main thread: asking its Emission and waiting for its lock)
    let p = pid.to_owned();
    gtk::gio::spawn_blocking(move || -> Result<(), String> {
        if let Ok(info) = call::<_, InfoReply>(&p, &serde_json::json!({"op": "info"}), Duration::from_secs(3)) {
            if info.pid == std::process::id() {
                return Ok(()); // (it's this process's: taken already)
            }
            if !info.agent {
                return Err("someone's own Emission has the Bot's profile".into());
            }
            if info.hosted {
                return Err("another app hosts the Bot's browser".into());
            }
            // (watched from elsewhere (a Browser pane, the phone): drawn where it is, for them; not taken here, where it'd
            // be drawn only while this page shows it)
            if info.watchers > 0 {
                return Err("someone's watching the Bot's browser".into());
            }
            if info.idle_s < IDLE_TAKE_S {
                return Err("the Bot's browser is busy".into());
            }
            let _ = call::<_, OkReply>(&p, &serde_json::json!({"op": "quit", "from_pane": true}), Duration::from_secs(3));
        }
        let since = Instant::now();
        while !lock_profile(&p) {
            if since.elapsed() > LOCK_WAIT {
                return Err("the Bot's browser didn't let its profile go".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    })
    .await
    .unwrap_or_else(|_| Err("taking it over failed".into()))?;
    if HERE.with_borrow(|h| h.contains_key(pid)) {
        return Ok(());
    }
    let profile = profiles().into_iter().find(|p| p.id == pid).map_or_else(|| "Bot".to_owned(), |p| p.name);
    let open = emission_gtk::Open { url: None, profile, agent: true, size: None, hosted: true };
    let window = emission_gtk::Window::new(app, &open, None);
    let Some(content) = window.take_content() else {
        window.let_go();
        unlock_profile(pid);
        return Err("its window had nothing to show".into());
    };
    let (p, shown) = (pid.to_owned(), content.clone());
    window.host(move || {
        // (let go of: out of the page that showed it; its lock a moment on (its pages' store let go of first), unless
        // it's been taken here again meanwhile; the Bot's again, in an Emission of its own as its tools next ask)
        if let Some(parent) = shown.parent().and_downcast::<gtk::Box>() {
            parent.remove(&shown);
        }
        HERE.with_borrow_mut(|h| h.remove(&p));
        cool(&p);
        let p = p.clone();
        glib::timeout_add_local_once(Duration::from_secs(2), move || {
            if !HERE.with_borrow(|h| h.contains_key(&p)) {
                unlock_profile(&p);
            }
        });
    });
    HERE.with_borrow_mut(|h| h.insert(pid.to_owned(), Rc::new(Here { window, content })));
    Ok(())
}
