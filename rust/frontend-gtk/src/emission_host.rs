//! A Bot's browser in Baude's own process (browserpane.py's Here, macOS): its host process asks Baude first ("home",
//! the profile socket the daemon calls before it starts an Emission of its own: emission.rs call_bot), and Baude takes
//! the Bot's browser over: an Emission that has its profile, idle, is asked to go (its tabs written down), its profile
//! locked here, and its window made in this process (emission_gtk's, never shown), its socket served here, so the Bot's
//! tools drive it as before. The Browser page then shows its pages themselves, native, nothing streamed. It's the
//! Bot's again in a process of its own once Baude lets it go (idle, someone's Emission asking for the profile) or quits.
//! Elsewhere (Linux: a Bot's input is its own display's) every browser is streamed.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use client_core::{
    emission::{
        profiles::{bot_profile, call, lock_profile, profile_socket, profiles},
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
}

/// A Bot's browser hosted here, by the Bot's id and name (the Browser page's), if it is.
pub fn here(bot: &str, name: Option<&str>) -> Option<Rc<Here>> {
    let pid = bot_profile(bot, name);
    HERE.with_borrow(|h| h.get(&pid).cloned())
}

/// As Baude starts: the home socket served (its host process asks here before it starts a Bot's Emission).
pub fn start(app: &adw::Application) {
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

thread_local! {
    /// When each Bot's browser was last asked for (want): not asked again for a while.
    static ASKED: RefCell<HashMap<String, std::time::Instant>> = RefCell::default();
}

/// A Browser page showing a Bot of this Mac's: its browser hosted here if it isn't (its Emission idle), tried again
/// only every so often.
pub fn want(app: &adw::Application, bot: &str, name: Option<&str>) {
    let pid = bot_profile(bot, name);
    if HERE.with_borrow(|h| h.contains_key(&pid)) {
        return;
    }
    let fresh = ASKED.with_borrow_mut(|a| {
        let recent = a.get(&pid).is_some_and(|at| at.elapsed() < Duration::from_secs(15));
        if !recent {
            a.insert(pid.clone(), std::time::Instant::now());
        }
        !recent
    });
    if !fresh {
        return;
    }
    let (app, bot, name) = (app.clone(), bot.to_owned(), name.map(str::to_owned));
    glib::spawn_future_local(async move {
        let _ = host(&app, &bot, name.as_deref()).await;
    });
}

/// The Bot's browser hosted here: an Emission that has its profile (idle) asked to go, its profile locked here, its
/// window made in this process and its socket served here.
async fn host(app: &adw::Application, bot: &str, name: Option<&str>) -> Result<(), String> {
    if !client_core::connection::valid_id(bot) {
        return Err("not a Bot".into());
    }
    let pid = bot_profile(bot, name);
    if HERE.with_borrow(|h| h.contains_key(&pid)) {
        return Ok(());
    }
    // (off the main thread: asking its Emission and waiting for its lock)
    let p = pid.clone();
    gtk::gio::spawn_blocking(move || -> Result<(), String> {
        if let Ok(info) = call::<_, InfoReply>(&p, &serde_json::json!({"op": "info"}), Duration::from_secs(3)) {
            if !info.agent {
                return Err("someone's own Emission has the Bot's profile".into());
            }
            if info.hosted {
                return Err("another app hosts the Bot's browser".into());
            }
            if info.idle_s < IDLE_TAKE_S {
                return Err("the Bot's browser is busy".into());
            }
            let _ = call::<_, OkReply>(&p, &serde_json::json!({"op": "quit", "from_pane": true}), Duration::from_secs(3));
        }
        let since = std::time::Instant::now();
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
    // (another ask took it meanwhile)
    if HERE.with_borrow(|h| h.contains_key(&pid)) {
        return Ok(());
    }
    let profile = profiles().into_iter().find(|p| p.id == pid).map_or_else(|| "Bot".to_owned(), |p| p.name);
    let open = emission_gtk::Open { url: None, profile, agent: true, size: None };
    let window = emission_gtk::Window::new(app, &open, None);
    let content = window.take_content().ok_or("its window had nothing to show")?;
    let (p, shown) = (pid.clone(), content.clone());
    window.host(move || {
        // (let go of: out of the page that showed it; the Bot's again, in an Emission of its own as its tools next ask)
        if let Some(parent) = shown.parent().and_downcast::<gtk::Box>() {
            parent.remove(&shown);
        }
        HERE.with_borrow_mut(|h| h.remove(&p));
    });
    HERE.with_borrow_mut(|h| h.insert(pid, Rc::new(Here { window, content })));
    Ok(())
}
