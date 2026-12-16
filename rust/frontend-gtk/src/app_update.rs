//! Baude updated from the site (client_core::app_update): looked at as it starts and hourly, a newer version
//! downloaded and put in place in the background, then Update at the sidebar's foot (pre-Sayonara's UpdateBar), and
//! with Settings → Auto update on, the app restarted onto it by itself once nobody's used it for a minute and no
//! dialog's open: its windows, chats and drafts put back, as ☰ → Restart Baude does.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use client_core::{
    app_update::{self, App, Found},
    copy::say,
    prefs::GeneralSettings,
};
use adw::prelude::*;
use gtk::glib;
use libadwaita as adw;
use gtk4 as gtk;

use crate::app::Shell;

/// The Update bar at a sidebar's foot: a rule, then Update (or why a newer version can't be had).
pub(crate) struct Bar {
    pub(crate) root: gtk::Box,
    button: gtk::Button,
    reason: gtk::Label,
}

impl Bar {
    pub(crate) fn new() -> Self {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).visible(false).css_classes(["update-bar"]).build();
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let button = gtk::Button::builder()
            .label(say("update_bar.update", &[]))
            .halign(gtk::Align::Start)
            .margin_start(6)
            .margin_end(6)
            .margin_top(4)
            .margin_bottom(4)
            .css_classes(["flat"])
            .visible(false)
            .build();
        button.connect_clicked(|b| {
            if let Some(shell) = crate::app::shell_for(b).or_else(crate::app::active_shell) {
                restart_now(&shell);
            }
        });
        root.append(&button);
        let reason = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .margin_start(12)
            .margin_end(12)
            .margin_top(8)
            .margin_bottom(8)
            .css_classes(["dim-label", "caption"])
            .visible(false)
            .build();
        root.append(&reason);
        Self { root, button, reason }
    }

    fn show(&self, found: &Found) {
        match found {
            Found::Ready(ready) => {
                self.button.set_visible(true);
                self.button.set_label(&say("update_bar.update_to", &[("version", ready.name.as_str().into())]));
                self.button.set_tooltip_text(Some(&say("update_bar.ready_version", &[("version", ready.label().into())])));
                self.reason.set_visible(false);
            }
            Found::Failed(why) => {
                self.button.set_visible(false);
                self.reason.set_text(why);
                self.reason.set_visible(true);
            }
            Found::UpToDate | Found::AheadOfRelease { .. } => {
                self.button.set_visible(false);
                self.reason.set_visible(false);
            }
        }
        // (get_visible: its own flag; is_visible asks its parents too, and the bar's hidden yet)
        self.root.set_visible(self.button.get_visible() || self.reason.get_visible());
    }
}

thread_local! {
    static FOUND: RefCell<Found> = const { RefCell::new(Found::UpToDate) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    /// When someone last used a Baude window (a key, a click, the pointer).
    static USED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The version an automatic restart's been tried for: not tried again if it failed (Update still can).
    static TRIED: Cell<Option<u64>> = const { Cell::new(None) };
}

/// The program the Update restarts onto, if there's one.
fn ready_program() -> Option<PathBuf> {
    FOUND.with_borrow(|f| {
        let ready = f.ready()?;
        // (what the restart goes for, written down first: checked once it's started again, BaudeInternal#701)
        let _ = app_update::record_update_intent(App::Gtk, &app_update::build_info(App::Gtk), ready);
        Some(ready.program.clone())
    })
}

fn ready_code() -> Option<u64> {
    FOUND.with_borrow(|f| f.ready().map(|r| r.code))
}

/// Every window's bar as things stand.
fn show_all() {
    FOUND.with_borrow(|found| {
        for shell in crate::app::desktops() {
            shell.sidebar.update_bar.show(found);
        }
    });
}

/// A new window's bar as things stand, and its use noted (what an automatic restart waits on).
pub(crate) fn attach(shell: &Rc<Shell>) {
    FOUND.with_borrow(|found| shell.sidebar.update_bar.show(found));
    let used = gtk::EventControllerLegacy::new();
    used.set_propagation_phase(gtk::PropagationPhase::Capture);
    used.connect_event(|_, event| {
        use gtk::gdk::EventType::*;
        if matches!(event.event_type(), KeyPress | ButtonPress | MotionNotify | Scroll | TouchBegin) {
            USED.set(Some(Instant::now()));
        }
        glib::Propagation::Proceed
    });
    shell.window.add_controller(used);
}

/// Looked at now and every hour (one timer for the whole app), and every 10 s whether an automatic restart can go.
pub(crate) fn start(shell: &Rc<Shell>) {
    if WATCHING.replace(true) {
        return;
    }
    // (a restart onto an update that started this: said how it went, a warning if it isn't what it went for)
    if let Some(outcome) = app_update::verify_after_restart(App::Gtk) {
        crate::dialogs::toast(&shell.window, &outcome.said());
    }
    if !client_core::prefs::updates_allowed() {
        return;
    }
    // (as if just used: a version found as it starts doesn't restart it under the person who opened it)
    USED.set(Some(Instant::now()));
    look();
    glib::timeout_add_seconds_local(app_update::LOOK_EVERY_S as u32, || {
        look();
        glib::ControlFlow::Continue
    });
    glib::timeout_add_seconds_local(10, || {
        if let Some(shell) = crate::app::active_shell().or_else(|| crate::app::desktops().into_iter().next())
            && let Some(code) = ready_code()
            && TRIED.get() != Some(code)
            && shell.settings.current().auto_update()
            // (never by itself off a checkout's own build: it follows its checkout, BaudeInternal#701)
            && app_update::can_auto_update(App::Gtk)
            && idle()
        {
            TRIED.set(Some(code));
            restart_now(&shell);
        }
        glib::ControlFlow::Continue
    });
}

/// Nobody's used a window for IDLE_S, and none has a dialog open.
fn idle() -> bool {
    let quiet = USED.get().is_some_and(|t| t.elapsed() >= Duration::from_secs(app_update::IDLE_S));
    quiet && crate::app::desktops().iter().all(|s| s.window.visible_dialog().is_none())
}

fn look() {
    glib::spawn_future_local(async {
        let Ok(found) = gtk::gio::spawn_blocking(|| app_update::look(App::Gtk)).await else { return };
        FOUND.set(found);
        show_all();
    });
}

/// The update-bar scene: a new version shown as ready (nothing downloaded, nothing restarted onto).
pub(crate) fn preview(shell: &Rc<Shell>) {
    FOUND.set(Found::Ready(app_update::Ready::preview(PathBuf::from("/nonexistent"), "0.1.26", 1_026)));
    FOUND.with_borrow(|found| shell.sidebar.update_bar.show(found));
}

/// Restarted onto the new version: every window put back, as ☰ → Restart Baude does.
fn restart_now(shell: &Rc<Shell>) {
    let Some(program) = ready_program() else { return };
    crate::dialogs::restart_onto(shell, Some(&program));
    // (back here: the restart didn't go)
    app_update::forget_update_intent(App::Gtk);
}
