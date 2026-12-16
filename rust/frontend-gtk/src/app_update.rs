//! Baude updated from the site (client_core::app_update): looked at as it starts and hourly, a newer version
//! downloaded and put in place in the background, then Update to <version> at the sidebar's foot (pre-Sayonara's
//! UpdateBar), which asks first: what runs now, what it'd be, that it was checked, what's new (BaudeInternal#701); a
//! version that couldn't be had says why, with Retry. Settings says how things stand, with Check for Updates. And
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
    retry: gtk::Button,
    failed: gtk::Box,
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
        // (asked first: what it'd restart onto, BaudeInternal#701)
        button.connect_clicked(|b| {
            if let Some(shell) = crate::app::shell_for(b).or_else(crate::app::active_shell) {
                confirm(&shell);
            }
        });
        root.append(&button);
        let reason = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .hexpand(true)
            .css_classes(["dim-label", "caption"])
            .build();
        let retry = gtk::Button::builder()
            .label(say("update_bar.retry", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "caption"])
            .build();
        retry.connect_clicked(|_| look());
        let failed = gtk::Box::builder()
            .spacing(6)
            .margin_start(12)
            .margin_end(6)
            .margin_top(6)
            .margin_bottom(6)
            .visible(false)
            .build();
        failed.append(&reason);
        failed.append(&retry);
        root.append(&failed);
        Self { root, button, reason, retry, failed }
    }

    fn show(&self, found: &Found) {
        match found {
            Found::Ready(ready) => {
                self.button.set_visible(true);
                self.button.set_label(&say("update_bar.update_to", &[("version", ready.name.as_str().into())]));
                // (what runs now → what it'd be)
                let from = app_update::build_info(App::Gtk).label();
                self.button.set_tooltip_text(Some(&format!("{from} → {}", ready.label())));
                self.failed.set_visible(false);
            }
            Found::Failed(why) => {
                self.button.set_visible(false);
                self.reason.set_text(why);
                self.retry.set_sensitive(!CHECKING.get() && allowed());
                self.failed.set_visible(true);
            }
            Found::UpToDate | Found::AheadOfRelease { .. } => {
                self.button.set_visible(false);
                self.failed.set_visible(false);
            }
        }
        // (get_visible: its own flag; is_visible asks its parents too, and the bar's hidden yet)
        self.root.set_visible(self.button.get_visible() || self.failed.get_visible());
    }
}

thread_local! {
    static FOUND: RefCell<Found> = const { RefCell::new(Found::UpToDate) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    /// When someone last used a Baude window (a key, a click, the pointer).
    static USED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The version an automatic restart's been tried for: not tried again if it failed (Update still can).
    static TRIED: Cell<Option<u64>> = const { Cell::new(None) };
    /// A look under way (Settings says Looking for updates…; Retry and Check greyed).
    static CHECKING: Cell<bool> = const { Cell::new(false) };
    /// Whether the site's been looked at yet (till then Settings says nothing of how updates stand).
    static LOOKED: Cell<bool> = const { Cell::new(false) };
    /// An update scene's: shown as a build that takes updates would be (nothing's looked at or downloaded).
    static SCENE: Cell<bool> = const { Cell::new(false) };
}

/// Whether the site may be looked at (BAUDE_UPDATE=0 turns it off: Check for Updates and Retry greyed), or a scene
/// shows it as if it may.
fn allowed() -> bool {
    client_core::prefs::updates_allowed() || SCENE.get()
}

thread_local! {
    /// Settings' status rows open now, each told as things change.
    static STATUS: RefCell<Vec<(glib::WeakRef<adw::ActionRow>, glib::WeakRef<gtk::Button>)>> = const { RefCell::new(Vec::new()) };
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

/// Every window's bar, and Settings' status rows, as things stand.
fn show_all() {
    FOUND.with_borrow(|found| {
        for shell in crate::app::desktops() {
            shell.sidebar.update_bar.show(found);
        }
    });
    STATUS.with_borrow_mut(|rows| {
        rows.retain(|(row, check)| {
            let (Some(row), Some(check)) = (row.upgrade(), check.upgrade()) else { return false };
            show_status(&row, &check);
            true
        });
    });
}

fn show_status(row: &adw::ActionRow, check: &gtk::Button) {
    let checking = CHECKING.get();
    let said = if checking {
        say("update_bar.checking", &[])
    } else if LOOKED.get() {
        FOUND.with_borrow(|found| app_update::status_summary(App::Gtk, found))
    } else {
        String::new()
    };
    row.set_subtitle(&glib::markup_escape_text(&said));
    check.set_sensitive(!checking && allowed());
}

/// Settings' Updates row: how things stand (status_summary), told as they change, and Check for Updates, which looks
/// now.
pub(crate) fn status_row() -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(say("updates.status", &[])).build();
    let check = gtk::Button::builder()
        .label(say("update_bar.check", &[]))
        .valign(gtk::Align::Center)
        .build();
    check.connect_clicked(|_| look());
    row.add_suffix(&check);
    show_status(&row, &check);
    STATUS.with_borrow_mut(|rows| rows.push((row.downgrade(), check.downgrade())));
    row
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

/// The site looked at now, off the main thread (one look at a time); every bar and status row told.
fn look() {
    if !client_core::prefs::updates_allowed() || CHECKING.replace(true) {
        return;
    }
    show_all();
    glib::spawn_future_local(async {
        let found = gtk::gio::spawn_blocking(|| app_update::look(App::Gtk)).await;
        CHECKING.set(false);
        if let Ok(found) = found {
            LOOKED.set(true);
            FOUND.set(found);
        }
        show_all();
    });
}

/// Update to <version>'s confirmation: what runs now, what it'd be (its commits, when it was published), that its
/// download was checked, what's new and its release notes, and a warning if it moves off a checkout's own build;
/// Restart & Update, or Later.
pub(crate) fn confirm(shell: &Rc<Shell>) {
    let Some(ready) = FOUND.with_borrow(|f| f.ready().cloned()) else { return };
    let built = app_update::build_info(App::Gtk);
    let rows = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let row = |title: &str, subtitle: &str| {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(glib::markup_escape_text(subtitle))
            .subtitle_selectable(true)
            .css_classes(["property"])
            .build();
        rows.append(&row);
        row
    };
    row(&say("update_bar.current_build", &[]), &built.label());
    let mut new = vec![ready.label()];
    if let Some(n) = ready.commits_ahead.filter(|n| *n > 0) {
        new.push(say("update_bar.commits_ahead", &[("n", i64::from(n).into())]));
    }
    if let Some(day) = ready.published_at.as_deref().and_then(|p| p.get(..10)) {
        new.push(day.to_owned());
    }
    // (the whole suite comes with it: "Includes Baude, Record, Emission, Multiplex", under it: #1670)
    let new_said = match ready.apps_said() {
        Some(apps) => format!("{}\n{apps}", new.join(" · ")),
        None => new.join(" · "),
    };
    row(&say("update_bar.new_version", &[]), &new_said);
    // (a download checked against the site's checksum says nothing; one that couldn't be, a red line: #705)
    let notes = ready.notes.as_deref().map(str::trim).filter(|n| !n.is_empty());
    if notes.is_some() || ready.release_url.is_some() {
        // (what's new as the release notes say it, Markdown drawn as the chat draws it: #706)
        let title = gtk::Label::builder()
            .label(say("update_bar.whats_new", &[]))
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["caption", "dim-label"])
            .build();
        let head = gtk::Box::builder().spacing(6).build();
        head.append(&title);
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_top(8)
            .margin_bottom(10)
            .margin_start(12)
            .margin_end(8)
            .build();
        body.append(&head);
        if let Some(notes) = notes {
            let drawn = crate::chat::markdown(notes);
            drawn.add_css_class("update-notes");
            let scroller = gtk::ScrolledWindow::builder()
                .child(&drawn)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .max_content_height(220)
                .build();
            body.append(&scroller);
        }
        let whats_new = gtk::ListBoxRow::builder().activatable(false).child(&body).build();
        if let Some(url) = ready.release_url.clone() {
            let open = gtk::Button::builder()
                .icon_name("adw-external-link-symbolic")
                .tooltip_text(say("update_bar.release_notes", &[]))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let window = shell.window.clone();
            open.connect_clicked(move |_| {
                gtk::UriLauncher::new(&url).launch(Some(&window), gtk::gio::Cancellable::NONE, |_| {});
            });
            head.append(&open);
        }
        rows.append(&whats_new);
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.append(&rows);
    // (a download the site's checksum couldn't vouch for: said under the rows in red, as the checkout warning is in
    // yellow (#705))
    if ready.sha256.is_none() {
        body.append(
            &gtk::Label::builder()
                .label(say("update_bar.sha_unverified", &[]))
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .css_classes(["error", "caption"])
                .build(),
        );
    }
    if ready.switches_from_checkout {
        let folder = match &built.source {
            app_update::BuildSource::Checkout { top, .. } => client_core::record::short_dir(&top.to_string_lossy()),
            _ => String::new(),
        };
        let warning = gtk::Label::builder()
            .label(say("update_bar.switch_warning", &[("folder", folder.into())]))
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["warning", "caption"])
            .build();
        body.append(&warning);
    }
    let dialog = adw::AlertDialog::builder()
        .heading(say("update_bar.dialog_title", &[]))
        .extra_child(&body)
        .default_response("update")
        .close_response("later")
        .build();
    dialog.set_prefer_wide_layout(true);
    dialog.add_response("later", &say("update_bar.later", &[]));
    dialog.add_response("update", &say("update_bar.restart_update", &[]));
    dialog.set_response_appearance("update", adw::ResponseAppearance::Suggested);
    let (weak, code) = (Rc::downgrade(shell), ready.code);
    dialog.connect_response(Some("update"), move |_, _| {
        let Some(shell) = weak.upgrade() else { return };
        // (only onto the version shown: one found since is asked about again, none now leaves it be)
        match ready_code() {
            Some(now) if now == code => restart_now(&shell),
            Some(_) => confirm(&shell),
            None => {}
        }
    });
    dialog.present(Some(&shell.window));
}

/// The update-bar scene: a new version shown as ready (nothing downloaded, nothing restarted onto).
pub(crate) fn preview(shell: &Rc<Shell>) {
    FOUND.set(Found::Ready(app_update::Ready::preview(PathBuf::from("/nonexistent"), "0.1.26", 1_026)));
    FOUND.with_borrow(|found| shell.sidebar.update_bar.show(found));
}

/// The update scenes (--open update-ready, update-dialog[:checkout], update-failed[:settings]): a version ready as the feed
/// says it (its commit, checksum, size, date, notes; off a checkout's build, with checkout), or one that couldn't be
/// had; shown, and with update-dialog its confirmation opened. Nothing downloaded or restarted onto.
pub(crate) fn scene(shell: &Rc<Shell>, what: &str, arg: Option<&str>) {
    let found = if what == "update-failed" {
        Found::Failed(say("update_bar.why_mismatched", &[("version", "0.1.57".into())]))
    } else {
        Found::Ready(app_update::Ready {
            commit: Some("10c45c8ec72d67b66ce009efee5d8d758afa6a28".into()),
            sha256: (arg != Some("unverified")).then(|| "3f9a1c0e7b52d4a8e6f1029c3b7d5e4a9f0c1b2d3e4f5a6b7c8d9e0f1a2b3c4d".into()),
            size: Some(48_213_504),
            published_at: Some("2026-12-16T15:12:00Z".into()),
            release_url: Some("https://github.com/nassir90/Baude/releases".into()),
            notes: Some("## What's new\n\n- **Bookmarks**: select a passage in a Bot's chat and pick *Bookmark…*\n- Tables fill the chat; `code_view.wrap_table` toggles wrapping\n- See [the release](https://github.com/nassir90/Baude/releases)".into()),
            commits_ahead: (arg == Some("checkout")).then_some(12),
            apps: ["Baude", "Record", "Emission", "Multiplex"].map(String::from).to_vec(),
            switches_from_checkout: arg == Some("checkout"),
            ..app_update::Ready::preview(PathBuf::from("/nonexistent"), "0.1.57", 1_057)
        })
    };
    SCENE.set(true);
    FOUND.set(found);
    LOOKED.set(true);
    show_all();
    if what == "update-dialog" {
        confirm(shell);
    }
    // (with settings: Settings opened at its Updates row, saying how things stand)
    if arg == Some("settings") {
        crate::settings::open(shell, Some("updates"));
    }
}

/// Restarted onto the new version: every window put back, as ☰ → Restart Baude does.
fn restart_now(shell: &Rc<Shell>) {
    let Some(program) = ready_program() else { return };
    crate::dialogs::restart_onto(shell, Some(&program));
    // (back here: the restart didn't go)
    app_update::forget_update_intent(App::Gtk);
}
