//! The host's item in macOS's menu bar: a few words of what it's doing, its sessions at a turn, asking or between
//! turns (picked, each opened in Baude), and Quit. What it says is worked out here for every system (said); the item
//! itself is AppKit's, on the main thread, the host then on a thread of its own (run).

use baude_wire::types::{self as wire, SessionState};

use crate::{tools::mesh::chat_name, wording::say};

/// At most this many sessions listed, each name cut at this many characters.
const LISTED: usize = 12;
const NAME: usize = 48;

/// What the item says: its few words in the menu bar, the menu's first line, and the sessions under it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub title: String,
    pub line: String,
    pub sessions: Vec<Row>,
    /// A session's agent is running: macOS isn't to nap the host.
    pub running: bool,
    /// Stopping already: Quit isn't picked again.
    pub stopping: bool,
}

/// A session's line, and the session it opens.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub text: String,
}

/// How far along stopping a host is: the agents left of those it's stopping, once it's begun on them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stopping {
    pub restart: bool,
    pub left: Option<(usize, usize)>,
}

/// What the item says of a host's sessions (asking first, then working, then the last spoken to).
pub fn said(listing: &[wire::Session]) -> Said {
    let of = |s: &wire::Session| s.state.unwrap_or(SessionState::Stopped);
    // (a new chat not written in yet, and an archived one: not ones to count)
    let shown: Vec<_> = listing.iter().filter(|s| s.draft != Some(true) && s.archived != Some(true)).collect();
    let mut running: Vec<_> = shown.iter().copied().filter(|s| of(s) != SessionState::Stopped).collect();
    let count = |state| running.iter().filter(|s| of(s) == state).count();
    let (asking, working) = (count(SessionState::Waiting), count(SessionState::Working));
    let title = match (asking, working) {
        (0, 0) => "Baude".to_owned(),
        (0, n) => say("host_menu.title_working", &[("n", n.into())]),
        (n, _) => say("host_menu.title_asking", &[("n", n.into())]),
    };
    let line = if running.is_empty() {
        say("host_menu.sessions_none_running", &[("n", shown.len().into())])
    } else {
        say("host_menu.sessions_running", &[("n", shown.len().into()), ("running", running.len().into())])
    };
    let at = |s: &wire::Session| s.said.clone().flatten().and_then(|n| n.as_f64()).unwrap_or(0.0);
    let rank = |s: &wire::Session| match of(s) {
        SessionState::Waiting => 0,
        SessionState::Working => 1,
        _ => 2,
    };
    running.sort_by(|a, b| rank(a).cmp(&rank(b)).then(at(b).total_cmp(&at(a))));
    let sessions = running
        .iter()
        .take(LISTED)
        .map(|s| {
            let name = chat_name(s).unwrap_or_else(|| say("common.untitled", &[]));
            let state = match of(s) {
                SessionState::Waiting => say("host_menu.asking", &[]),
                SessionState::Working => say("host_menu.working", &[]),
                _ => say("host_menu.waiting_for_you", &[]),
            };
            Row { id: s.id.clone(), text: format!("{} — {state}", name.chars().take(NAME).collect::<String>()) }
        })
        .collect();
    Said { title, line, sessions, running: !running.is_empty(), stopping: false }
}

/// What it says while the host's stopping, in place of its sessions.
pub fn said_stopping(stopping: Stopping) -> Said {
    let Stopping { restart, left } = stopping;
    let host = say("host_menu.daemon", &[]);
    let line = match left {
        Some((left, total)) if left > 0 => say(
            if restart { "host_status.restarting_left" } else { "host_status.stopping_left" },
            &[("host", host.into()), ("left", left.into()), ("total", total.into())],
        ),
        Some((_, total)) if total > 0 => say(
            if restart { "host_status.restarting_all_stopped" } else { "host_status.stopping_all_stopped" },
            &[("host", host.into())],
        ),
        _ => say(if restart { "host_status.restarting" } else { "host_status.stopping" }, &[("host", host.into())]),
    };
    Said {
        title: say(if restart { "host_menu.title_restarting" } else { "host_menu.title_stopping" }, &[]),
        line,
        sessions: Vec::new(),
        running: true,
        stopping: true,
    }
}

#[cfg(target_os = "macos")]
pub use mac::{can_show, prepare, run, show};
#[cfg(target_os = "macos")]
pub(crate) use mac::{sessions, shown, start, stopping};

/// Nowhere else has the item: what the host says of itself goes nowhere.
#[cfg(not(target_os = "macos"))]
mod none {
    use super::{Stopping, wire};

    pub fn can_show(_options: &crate::Options) -> bool {
        false
    }
    pub fn prepare() {}
    pub fn run() {}
    pub(crate) fn shown() -> bool {
        false
    }
    pub(crate) fn start(_host: &crate::server::Host) {}
    pub(crate) fn sessions(_listing: &[wire::Session]) {}
    pub(crate) fn stopping(_stopping: Stopping) {}
}
#[cfg(not(target_os = "macos"))]
pub use none::{can_show, prepare, run};
#[cfg(not(target_os = "macos"))]
pub(crate) use none::{sessions, shown, start, stopping};

#[cfg(target_os = "macos")]
mod mac {
    use std::{
        cell::RefCell,
        sync::{Arc, Mutex, Weak},
    };

    use dispatch2::DispatchQueue;
    use objc2::{
        MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::AnyObject, runtime::NSObject,
        runtime::NSObjectProtocol, runtime::ProtocolObject, sel,
    };
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSApplicationTerminateReply, NSMenu,
        NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
    };
    use objc2_foundation::{
        NSActivityOptions, NSDictionary, NSNumber, NSProcessInfo, NSString, NSUserDefaults, ns_string,
    };

    use super::{Said, Stopping, said, said_stopping, wire};
    use crate::{server::Host, wording::say};

    type ServerLock = crate::ownwatch::ServerLock;

    /// What the item is to say, set from the host's threads and read on the main one; the host its picks are for.
    #[derive(Default)]
    struct Item {
        shown: bool,
        said: Said,
        host: Weak<ServerLock>,
        runtime: Option<tokio::runtime::Handle>,
        /// Quit picked, or AppKit's own asked: once is enough, and one before the host's listening waits for it.
        quit: bool,
    }

    static ITEM: Mutex<Option<Item>> = Mutex::new(None);

    thread_local! {
        /// The item in the menu bar (the main thread's), once the host's listening.
        static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
    }

    struct Bar {
        item: Retained<NSStatusItem>,
        target: Retained<Target>,
        said: Option<Said>,
        /// (while sessions run: macOS not to nap the host, which would hold up what its agents say)
        awake: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    }

    /// Is there a menu bar to be in: this user's own host (never one on a state folder of its own, a test's or a
    /// trial's), in a session at its screen (not one ssh started). BAUDE_MENU_BAR=0 keeps it out.
    pub fn can_show(options: &crate::Options) -> bool {
        let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
        // (--mesh or not: one with a state folder of its own is never this user's host)
        crate::state::same_dir(&options.state, &crate::state::state_home())
            && !set("SSH_CONNECTION")
            && std::env::var_os("BAUDE_MENU_BAR").is_none_or(|v| v != "0")
            && crate::platform::at_the_screen()
    }

    /// The item to come: before the host starts on its thread, which tells it what it's doing.
    pub fn prepare() {
        ITEM.lock().unwrap().get_or_insert_default();
    }

    /// Is there an item to tell.
    pub(crate) fn shown() -> bool {
        ITEM.lock().unwrap().is_some()
    }

    /// AppKit's run loop, on the main thread, till the process ends: the host's on another.
    pub fn run() {
        let mtm = MainThreadMarker::new().expect("the main thread");
        let app = NSApplication::sharedApplication(mtm);
        // (a menu bar item's: no Dock icon)
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let target = Target::new(mtm);
        app.setDelegate(Some(ProtocolObject::from_ref(&*target)));
        prepare();
        // (no windows brought back after a crash: AppKit could ask in an alert, and wait on it)
        let ignore = NSDictionary::from_slices(&[ns_string!("ApplePersistenceIgnoreState")], &[&*NSNumber::new_bool(true)]);
        // SAFETY: a dictionary of a property list's own kinds.
        unsafe { NSUserDefaults::standardUserDefaults().registerDefaults(ignore.cast_unchecked::<NSString, AnyObject>()) };
        app.run();
    }

    /// The host's listening: its item shown, its picks the host's.
    pub(crate) fn start(host: &Host) {
        let quit = match ITEM.lock().unwrap().as_mut() {
            Some(item) => {
                item.host = Arc::downgrade(host);
                item.runtime = tokio::runtime::Handle::try_current().ok();
                item.quit
            }
            None => return,
        };
        if quit {
            return halt();
        }
        sessions(&[]);
    }

    /// The host's sessions as they are now.
    pub(crate) fn sessions(listing: &[wire::Session]) {
        if ITEM.lock().unwrap().is_some() {
            show(said(listing), false);
        }
    }

    /// The host's stopping, so far along.
    pub(crate) fn stopping(stopping: Stopping) {
        if ITEM.lock().unwrap().is_some() {
            show(said_stopping(stopping), false);
        }
    }

    /// The item saying this, from any thread; first: made even with no host started (a picture of it).
    pub fn show(said: Said, first: bool) {
        {
            let mut item = ITEM.lock().unwrap();
            let Some(item) = (if first { Some(item.get_or_insert_default()) } else { item.as_mut() }) else { return };
            // (once it's stopping, a last look at its sessions doesn't take its place)
            if (item.said.stopping && !said.stopping) || (item.shown && item.said == said) {
                return;
            }
            item.said = said;
            item.shown = true;
        }
        DispatchQueue::main().exec_async(|| {
            let mtm = MainThreadMarker::new().expect("the main queue's on the main thread");
            BAR.with_borrow_mut(|bar| bar.get_or_insert_with(|| Bar::new(mtm)).refresh(mtm));
        });
    }

    impl Bar {
        fn new(mtm: MainThreadMarker) -> Self {
            let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
            Self { item, target: Target::new(mtm), said: None, awake: None }
        }

        fn refresh(&mut self, mtm: MainThreadMarker) {
            let Some(said) = ITEM.lock().unwrap().as_ref().map(|i| i.said.clone()) else { return };
            if self.said.as_ref() == Some(&said) {
                return;
            }
            self.awake(said.running);
            if let Some(button) = self.item.button(mtm) {
                button.setTitle(&NSString::from_str(&said.title));
            }
            self.item.setMenu(Some(&menu(&said, &self.target, mtm)));
            self.said = Some(said);
        }

        fn awake(&mut self, running: bool) {
            let process = NSProcessInfo::processInfo();
            if !running {
                if let Some(activity) = self.awake.take() {
                    // SAFETY: the activity beginActivity gave, ended once.
                    unsafe { process.endActivity(&activity) };
                }
            } else if self.awake.is_none() {
                let why = ns_string!("Sessions running");
                self.awake = Some(process.beginActivityWithOptions_reason(
                    NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                    why,
                ));
            }
        }
    }

    fn menu(said: &Said, target: &Target, mtm: MainThreadMarker) -> Retained<NSMenu> {
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let add = |text: &str, action: Option<objc2::runtime::Sel>, key: &str| {
            // SAFETY: the actions are Target's own, each taking the item picked.
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(text),
                    action,
                    &NSString::from_str(key),
                )
            };
            // (what only says something: read, not picked)
            item.setEnabled(action.is_some());
            if action.is_some() {
                // SAFETY: the target outlives the menu (both the Bar's).
                unsafe { item.setTarget(Some(target)) };
            }
            menu.addItem(&item);
            item
        };
        add(&said.line, None, "");
        for row in &said.sessions {
            let item = add(&row.text, Some(sel!(openChat:)), "");
            item.setIndentationLevel(1);
            // SAFETY: any object may be the item's; read back as the string it is.
            unsafe { item.setRepresentedObject(Some(&NSString::from_str(&row.id))) };
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(&say("host_menu.quit", &[]), Some(sel!(quitHost:)), "q").setEnabled(!said.stopping);
        menu
    }

    /// The host asked something, on its own threads: never the main one, which its lock could hold.
    fn ask(what: impl FnOnce(Host) + Send + 'static) {
        let (host, runtime) = match ITEM.lock().unwrap().as_ref() {
            Some(item) => (item.host.upgrade(), item.runtime.clone()),
            None => return,
        };
        if let (Some(host), Some(runtime)) = (host, runtime) {
            runtime.spawn_blocking(move || what(host));
        }
    }

    /// Quit: the host stopped, one that's restarting too (it isn't started again).
    fn quit() {
        {
            let mut item = ITEM.lock().unwrap();
            let Some(item) = item.as_mut() else { return };
            if std::mem::replace(&mut item.quit, true) {
                return;
            }
        }
        // (said at once, before it's begun: the pick shows it's taken)
        show(said_stopping(Stopping::default()), false);
        halt();
    }

    fn halt() {
        ask(|host| host.lock().unwrap().halt(false));
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and Target no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        struct Target;

        unsafe impl NSObjectProtocol for Target {}

        unsafe impl NSApplicationDelegate for Target {
            /// AppKit's own quit (at logout, say): Quit's, so its agents end as they should. It goes once they have.
            #[unsafe(method(applicationShouldTerminate:))]
            fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
                quit();
                NSApplicationTerminateReply::TerminateLater
            }
        }

        impl Target {
            #[unsafe(method(quitHost:))]
            fn quit_host(&self, _item: &NSMenuItem) {
                quit();
            }

            #[unsafe(method(openChat:))]
            fn open_chat(&self, item: &NSMenuItem) {
                let Some(id) = item.representedObject().and_then(|o| o.downcast::<NSString>().ok()) else { return };
                let id = id.to_string();
                ask(move |host| super::open_chat(&host, id));
            }
        }
    );

    impl Target {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(());
            // SAFETY: NSObject's init.
            unsafe { msg_send![super(this), init] }
        }
    }
}

/// A session picked: Baude here brought to the front with it (the one connected last), else one started on it.
#[cfg(target_os = "macos")]
fn open_chat(host: &crate::server::Host, session: String) {
    {
        let server = host.lock().unwrap();
        let app = server
            .connections
            .iter()
            .rev()
            .find(|(_, c)| c.origin.is_none() && c.shows_chats && c.head.as_ref().is_some_and(|(client, _)| client == "baude"));
        if let Some((&conn, _)) = app {
            server.send(conn, wire::ShowChat { session, ..Default::default() });
            return;
        }
    }
    let Some(exe) = crate::state::companion("baude") else {
        eprintln!("baude-server: no Baude here to open a chat in");
        return;
    };
    let mut command = std::process::Command::new(exe);
    command.args(["--session", &session]);
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    crate::platform::detach_std(&mut command);
    match command.spawn() {
        // (waited for: a child never waited for stays a zombie till the host's gone)
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("baude-server: couldn't start Baude: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, title: &str, state: SessionState, at: i64) -> wire::Session {
        wire::Session {
            id: id.into(),
            title: Some(Some(title.into())),
            state: Some(state),
            said: Some(Some(at.into())),
            ..Default::default()
        }
    }

    #[test]
    fn sessions_are_listed_asking_first() {
        use SessionState::*;
        assert_eq!(said(&[]).title, "Baude");
        assert_eq!(said(&[]).line, "0 sessions, none running");
        let mut bot = chat("e", "its chat's title", Idle, 9);
        bot.bot = Some(Some(wire::BotListing { name: "Trips".into(), ..Default::default() }));
        let mut list = vec![
            chat("a", "Old", Idle, 1),
            chat("b", "", Working, 2),
            chat("c", &"x".repeat(60), Waiting, 3),
            chat("d", "Done", Stopped, 4),
            bot,
        ];
        let mut draft = chat("f", "Draft", Stopped, 5);
        draft.draft = Some(true);
        let mut archived = chat("g", "Away", Stopped, 5);
        archived.archived = Some(true);
        list.extend([draft, archived]);
        let got = said(&list);
        assert_eq!((got.title.as_str(), got.line.as_str()), ("Baude · 1 asking", "5 sessions, 4 running"));
        let rows: Vec<_> = got.sessions.iter().map(|r| (r.id.as_str(), r.text.clone())).collect();
        assert_eq!(rows, [
            ("c", format!("{} — asking", "x".repeat(48))),
            ("b", "(untitled) — working".into()),
            ("e", "Trips — waiting for you".into()),
            ("a", "Old — waiting for you".into()),
        ]);
        list.remove(2);
        assert_eq!(said(&list).title, "Baude · 1 working");
        let many: Vec<_> = (0..20).map(|n| chat(&n.to_string(), "One", Working, n)).collect();
        assert_eq!(said(&many).sessions.len(), LISTED);
        assert_eq!(said(&many).sessions[0].id, "19");
    }

    #[test]
    fn stopping_takes_the_sessions_place() {
        let line = |restart, left| said_stopping(Stopping { restart, left });
        assert_eq!(line(false, None).title, "Baude · stopping");
        assert_eq!(line(false, None).line, "Daemon stopping…");
        assert_eq!(line(false, Some((2, 3))).line, "Daemon stopping — 2 of 3 processes to stop");
        assert_eq!(line(false, Some((0, 3))).line, "Daemon stopping — every process stopped");
        assert_eq!(line(true, Some((1, 1))).line, "Daemon restarting — 1 of 1 process to stop");
        assert_eq!(line(true, Some((0, 0))).title, "Baude · restarting");
        assert!(line(true, None).sessions.is_empty() && line(true, None).stopping);
    }
}
