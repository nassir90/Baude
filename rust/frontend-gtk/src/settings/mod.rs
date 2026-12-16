//! Settings (☰ → Settings…, Ctrl+, / ⌘,): baudewindow.SettingsDialog drawn with libadwaita as the Python app draws
//! it. General (Meta's group, the general rows, sizes, Send Feedback), then Subscriptions, Dependencies, Telemetry and
//! Access. What each row shows and writes is client-core's (prefs, meta_settings); every shared row follows a
//! change another app makes to settings.json as it's written.

pub(crate) mod access;
mod deps;
mod hosts_filter;
mod subscriptions;
pub mod telemetry;

use std::{cell::Cell, rc::Rc, time::Duration};

use adw::prelude::*;
use client_core::{
    app_list,
    copy::say,
    host_ask,
    meta_settings::{self, MetaModel},
    prefs::{self, Flag, GeneralSettings, Scale},
    state::Settings,
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

use crate::app::Shell;

pub use access::chat_dialog as chat_access;
pub use hosts_filter::HostsFilter;
pub use subscriptions::limit_grid;

/// The accent drawn now: the one picked, else the system's.
pub fn accent_now() -> [f32; 3] {
    client_core::state::Settings::load_default()
        .ok()
        .and_then(|s| s.accent().and_then(prefs::accent_rgb))
        .unwrap_or_else(system_accent)
}

/// Settings opened over the window, on page ("subscriptions", "dependencies", "telemetry", "access"), or General.
/// The key again while it's open leaves it.
pub fn open(shell: &Rc<Shell>, page: Option<&str>) -> adw::PreferencesDialog {
    let dialog = adw::PreferencesDialog::builder()
        .title(say("window.settings_title", &[]))
        .content_width(820)
        .build();
    dialog.add(&general_page(shell, &dialog));
    let pages = [
        ("subscriptions", subscriptions::page(shell, &dialog)),
        ("dependencies", deps::page(shell, &dialog)),
        ("telemetry", telemetry::page(shell, &dialog)),
        ("access", access::page(shell, &dialog)),
    ];
    for (name, built) in &pages {
        built.set_name(Some(name));
        dialog.add(built);
    }
    if let Some((_, built)) = pages.iter().find(|(name, _)| Some(*name) == page) {
        dialog.set_visible_page(built);
    }
    let close = gtk::ShortcutController::new();
    close.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string(&crate::widgets::accel("<Primary>comma")),
        Some(gtk::CallbackAction::new(|widget, _| {
            if let Some(dialog) = widget.downcast_ref::<adw::Dialog>() {
                dialog.close();
            }
            glib::Propagation::Stop
        })),
    ));
    dialog.add_controller(close);
    dialog.present(Some(&shell.window));
    // (settings-at:N: the page shown scrolled N px down, for a scene's shot of what's below its first screen)
    if let Some(at) = shell.scene.iter().find_map(|s| s.strip_prefix("settings-at:")?.parse::<f64>().ok()) {
        let dialog = dialog.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(2500), move || {
            let Some(page) = dialog.visible_page() else { return };
            let mut stack = vec![page.upcast::<gtk::Widget>()];
            while let Some(w) = stack.pop() {
                if let Some(scroller) = w.downcast_ref::<gtk::ScrolledWindow>() {
                    scroller.vadjustment().set_value(at);
                    return;
                }
                let mut child = w.first_child();
                while let Some(c) = child {
                    child = c.next_sibling();
                    stack.push(c);
                }
            }
        });
    }
    // (the settings:updates scene: General scrolled to its version and update rows)
    if let Some(name) = match page {
        Some("updates") => Some("version-row"),
        Some("launcher") => Some("launcher-row"),
        _ => None,
    } {
        let dialog = dialog.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || scroll_to_named(dialog.upcast_ref(), name));
    }
    dialog
}

/// The scroller under root that holds the widget named name scrolled to show it near its top.
fn scroll_to_named(root: &gtk::Widget, name: &str) {
    let mut stack = vec![root.clone()];
    let mut found = None;
    while let Some(w) = stack.pop() {
        if w.widget_name() == name {
            found = Some(w);
            break;
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
    let Some(target) = found else { return };
    let Some(scroller) = target.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() else { return };
    let Some(child) = scroller.child() else { return };
    if let Some(at) = target.compute_point(&child, &gtk::graphene::Point::zero()) {
        scroller.vadjustment().set_value((f64::from(at.y()) - 160.0).max(0.0));
    }
}

/// A page of Settings, its rows as wide as the dialog has room for (widgets.settings_page).
pub fn wide_page(title: &str, icon: &str) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title(title)
        .icon_name(icon)
        .build();
    widen(&page);
    page
}

/// Every clamp inside widened past any width (as widgets.settings_page does to the page's own clamp).
pub fn widen(widget: &impl IsA<gtk::Widget>) {
    let mut stack = vec![widget.clone().upcast::<gtk::Widget>()];
    while let Some(w) = stack.pop() {
        if let Some(clamp) = w.downcast_ref::<adw::Clamp>() {
            clamp.set_maximum_size(100_000);
            clamp.set_tightening_threshold(100_000);
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
}

/// show(settings) now and each time settings.json changes, while widget lives (theming.follow_setting); syncing
/// is set while it runs, so the row's own handler doesn't write the change back.
pub fn follow(
    shell: &Rc<Shell>,
    widget: &impl IsA<gtk::Widget>,
    syncing: Rc<Cell<bool>>,
    show: impl Fn(&Settings) + 'static,
) {
    let run = move |settings: &Settings| {
        syncing.set(true);
        show(settings);
        syncing.set(false);
    };
    run(&shell.settings.current());
    let mut changes = shell.settings.subscribe();
    let weak = widget.as_ref().downgrade();
    glib::spawn_future_local(async move {
        while changes.changed().await.is_ok() {
            if weak.upgrade().is_none() {
                break;
            }
            let settings = changes.borrow_and_update().clone();
            run(&settings);
        }
    });
}

/// One change kept in settings.json.
pub fn save(shell: &Shell, change: impl FnOnce(&mut Settings)) {
    if let Err(error) = shell.settings.update(change) {
        eprintln!("baude: settings.json: {error}");
    }
}

/// A switch row for a settings.json flag (on_default: what it is unset), following other apps' changes.
fn switch_row(
    shell: &Rc<Shell>,
    title: &str,
    flag: Flag,
    read: fn(&Settings) -> bool,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().title(title).build();
    let syncing = Rc::new(Cell::new(false));
    let weak = Rc::downgrade(shell);
    let quiet = Rc::clone(&syncing);
    row.connect_active_notify(move |row| {
        if !quiet.get()
            && let Some(shell) = weak.upgrade()
        {
            let on = row.is_active();
            save(&shell, |s| flag.set(s, on));
        }
    });
    let shown = row.downgrade();
    follow(shell, &row, syncing, move |settings| {
        if let Some(row) = shown.upgrade() {
            row.set_active(read(settings));
        }
    });
    row
}

/// A size row, 1.0 the usual, in steps of 0.1 (theming.settings_size).
fn size_row(
    file: &Rc<client_core::state::SettingsFile>,
    title: &str,
    scale: Scale,
    read: fn(&Settings) -> f64,
) -> adw::SpinRow {
    let (low, high) = prefs::scale_range(scale);
    let row = adw::SpinRow::with_range(low, high, prefs::ZOOM_STEP);
    row.set_digits(1);
    row.set_title(title);
    let syncing = Rc::new(Cell::new(false));
    let quiet = Rc::clone(&syncing);
    let saving = Rc::clone(file);
    row.connect_value_notify(move |row| {
        if !quiet.get() {
            let value = row.value();
            if let Err(error) = saving.update(|s| scale.set(s, value)) {
                eprintln!("baude: settings.json: {error}");
            }
        }
    });
    // (another app's change, or Baude's ⌘+ and ⌘−, shown as it comes)
    let run = {
        let (shown, syncing) = (row.downgrade(), Rc::clone(&syncing));
        move |settings: &Settings| {
            if let Some(row) = shown.upgrade() {
                syncing.set(true);
                row.set_value(read(settings));
                syncing.set(false);
            }
        }
    };
    run(&file.current());
    let mut changes = file.subscribe();
    let weak = row.downgrade();
    glib::spawn_future_local(async move {
        while changes.changed().await.is_ok() {
            if weak.upgrade().is_none() {
                break;
            }
            let settings = changes.borrow_and_update().clone();
            run(&settings);
        }
    });
    row
}

/// Settings' Size group (Text Scale, Icon Scale, Global Scale, each a stepper 0.1 a step), kept in settings.json: Baude's
/// and Record's (B-76), on their own handle on the file.
pub fn size_group(file: Rc<client_core::state::SettingsFile>) -> adw::PreferencesGroup {
    let sizes = adw::PreferencesGroup::builder().title(say("window.size", &[])).build();
    sizes.add(&size_row(&file, &say("meta_settings.text_scale", &[]), Scale::Text, |s| s.scale(Scale::Text)));
    sizes.add(&size_row(&file, &say("meta_settings.icon_scale", &[]), Scale::Icon, |s| s.scale(Scale::Icon)));
    sizes.add(&size_row(&file, &say("meta_settings.global_scale", &[]), Scale::Zoom, |s| s.zoom_default()));
    sizes
}

fn general_page(shell: &Rc<Shell>, dialog: &adw::PreferencesDialog) -> adw::PreferencesPage {
    let page = wide_page(&say("subscriptions.general", &[]), "emblem-system-symbolic");
    page.add(&meta_group(shell));
    let group = adw::PreferencesGroup::new();
    group.add(&switch_row(
        shell,
        &say("meta_settings.full_width", &[]),
        Flag::FullWidth,
        |s| s.flag(Flag::FullWidth),
    ));
    group.add(&switch_row(
        shell,
        &say("code_view.wrap", &[]),
        Flag::CodeWrap,
        |s| s.flag(Flag::CodeWrap),
    ));
    group.add(&code_font_row(shell, dialog));
    group.add(&accent_row(shell));
    group.add(&theme_row(shell));
    group.add(&launcher_row());
    group.add(&auto_restart_row(shell));
    group.add(&rebuild_row(shell));
    group.add(&switch_row(
        shell,
        &say("shared_settings.notifications", &[]),
        Flag::Notify,
        |s| s.notify(),
    ));
    // (what runs, where it came from; then how updates stand, Check for Updates: BaudeInternal#701)
    let (title, subtitle) = prefs::version_row_for(client_core::app_update::App::Gtk);
    group.add(
        &adw::ActionRow::builder()
            .title(glib::markup_escape_text(&title))
            .subtitle(glib::markup_escape_text(&subtitle))
            .name("version-row")
            .build(),
    );
    group.add(&crate::app_update::status_row());
    page.add(&group);
    if let Ok(file) = client_core::state::SettingsFile::open_default() {
        page.add(&size_group(Rc::new(file)));
    }
    let group = adw::PreferencesGroup::new();
    let feedback = adw::ButtonRow::builder()
        .title(say("fixes.send_feedback", &[]))
        .end_icon_name("go-next-symbolic")
        .build();
    let weak = Rc::downgrade(shell);
    feedback.connect_activated(move |row| {
        // (closed first: the captures are of the window, not of this over it)
        if let Some(dialog) = row
            .ancestor(adw::Dialog::static_type())
            .and_downcast::<adw::Dialog>()
        {
            dialog.close();
        }
        if let Some(shell) = weak.upgrade() {
            crate::dialogs::open_feedback(&shell);
        }
    });
    group.add(&feedback);
    page.add(&group);
    page
}

/// Code Font: the fonts there are; picked other than the one drawing now, "<font> from Baude's next start" and
/// Restart (which closes Settings, then restarts Baude as ☰ → Restart Baude does).
fn code_font_row(shell: &Rc<Shell>, _dialog: &adw::PreferencesDialog) -> adw::ComboRow {
    let settings = shell.settings.current();
    let running = crate::dialogs::running_code_font();
    let fonts = prefs::code_fonts(&settings.code_font(), &running);
    let names: Vec<&str> = fonts.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder()
        .title(say("shared_settings.code_font", &[]))
        .model(&gtk::StringList::new(&names))
        .build();
    let restart = gtk::Button::builder()
        .label(say("shared_settings.restart", &[]))
        .valign(gtk::Align::Center)
        .build();
    let weak = Rc::downgrade(shell);
    restart.connect_clicked(move |button| {
        if let Some(dialog) = button
            .ancestor(adw::Dialog::static_type())
            .and_downcast::<adw::Dialog>()
        {
            dialog.close();
        }
        if let Some(shell) = weak.upgrade() {
            crate::dialogs::restart_app(&shell);
        }
    });
    row.add_suffix(&restart);
    let syncing = Rc::new(Cell::new(false));
    let quiet = Rc::clone(&syncing);
    let weak = Rc::downgrade(shell);
    let list = fonts.clone();
    row.connect_selected_notify(move |row| {
        if !quiet.get()
            && let Some(shell) = weak.upgrade()
            && let Some(font) = list.get(row.selected() as usize)
        {
            let font = font.clone();
            save(&shell, |s| s.code_font = Some(font));
        }
    });
    let shown = row.downgrade();
    follow(shell, &row, syncing, move |settings| {
        let Some(row) = shown.upgrade() else { return };
        let font = settings.code_font();
        if let Some(at) = fonts.iter().position(|f| *f == font) {
            row.set_selected(at as u32);
        }
        let note = prefs::code_font_note(&font, &running, "Baude");
        restart.set_visible(note.is_some());
        row.set_subtitle(&note.unwrap_or_default());
    });
    row
}

/// Accent Colour: System, then libadwaita's nine, each a 12 px dot of its colour then its name.
fn accent_row(shell: &Rc<Shell>) -> adw::ComboRow {
    let mut names = vec!["system"];
    names.extend(prefs::ACCENTS);
    let row = adw::ComboRow::builder()
        .title(say("shared_settings.accent_colour", &[]))
        .model(&gtk::StringList::new(&names))
        .build();
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let dot = gtk::DrawingArea::builder()
            .content_width(12)
            .content_height(12)
            .valign(gtk::Align::Center)
            .build();
        line.append(&dot);
        line.append(&gtk::Label::builder().xalign(0.0).build());
        item.set_child(Some(&line));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let Some(name) = item
            .item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string())
        else {
            return;
        };
        let Some(line) = item.child() else { return };
        let dot = line
            .first_child()
            .and_downcast::<gtk::DrawingArea>()
            .unwrap();
        let label = line.last_child().and_downcast::<gtk::Label>().unwrap();
        label.set_text(&prefs::accent_label(&name));
        let name = name.to_string();
        dot.set_draw_func(move |area, cr, w, h| {
            // (System's dot: the theme's accent while a theme sets one, else the desktop's: theming.settings_accent)
            #[allow(deprecated)]
            let themed = area
                .style_context()
                .lookup_color("accent_bg_color")
                .map(|c| [c.red(), c.green(), c.blue()]);
            let rgb = prefs::accent_rgb(&name)
                .or(themed)
                .unwrap_or_else(system_accent);
            cr.set_source_rgb(rgb[0].into(), rgb[1].into(), rgb[2].into());
            let r = f64::from(w.min(h)) / 2.0;
            cr.arc(
                f64::from(w) / 2.0,
                f64::from(h) / 2.0,
                r,
                0.0,
                std::f64::consts::TAU,
            );
            let _ = cr.fill();
        });
    });
    row.set_factory(Some(&factory));
    let syncing = Rc::new(Cell::new(false));
    let quiet = Rc::clone(&syncing);
    let weak = Rc::downgrade(shell);
    row.connect_selected_notify(move |row| {
        if quiet.get() {
            return;
        }
        let Some(shell) = weak.upgrade() else { return };
        let name = prefs::ACCENTS.get((row.selected() as usize).wrapping_sub(1));
        save(&shell, |s| s.accent = name.map(|n| (*n).to_owned()));
    });
    let shown = row.downgrade();
    follow(shell, &row, syncing, move |settings| {
        if let Some(row) = shown.upgrade() {
            let at = settings
                .accent()
                .and_then(|a| prefs::ACCENTS.iter().position(|n| *n == a))
                .map_or(0, |i| i + 1);
            row.set_selected(at as u32);
        }
    });
    row
}

/// The system accent's colour now (libadwaita's), for System's dot.
pub fn system_accent() -> [f32; 3] {
    let rgba = adw::StyleManager::default().accent_color_rgba();
    [rgba.red(), rgba.green(), rgba.blue()]
}

/// Theme: Default, then the themes this machine's host keeps; picking one draws it at once and keeps it.
fn theme_row(shell: &Rc<Shell>) -> adw::ComboRow {
    let row = adw::ComboRow::builder()
        .title(say("shared_settings.theme", &[]))
        .build();
    let names = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let syncing = Rc::new(Cell::new(false));
    let fill = {
        let (row, names, syncing) = (row.downgrade(), Rc::clone(&names), Rc::clone(&syncing));
        move |listed: Vec<String>, picked: Option<&str>| {
            let Some(row) = row.upgrade() else { return };
            syncing.set(true);
            let labels: Vec<String> = listed.iter().map(|n| prefs::theme_label(n)).collect();
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            row.set_model(Some(&gtk::StringList::new(&labels)));
            let at = picked
                .and_then(|p| listed.iter().position(|n| n == p))
                .unwrap_or(0);
            row.set_selected(at as u32);
            *names.borrow_mut() = listed;
            syncing.set(false);
        }
    };
    let fill = Rc::new(fill);
    let picked = shell.settings.current().theme().map(str::to_owned);
    fill(
        prefs::theme_names(None, picked.as_deref()),
        picked.as_deref(),
    );
    let client = shell.here().and_then(|key| shell.network.client(&key));
    let (weak, fill2) = (Rc::downgrade(shell), Rc::clone(&fill));
    glib::spawn_future_local(async move {
        let reply = tokio_call::<_, client_core::wire::types::ThemesReply>(
            client,
            client_core::host_ask::themes_msg(),
        )
        .await;
        if let Some(shell) = weak.upgrade() {
            let settings = shell.settings.current();
            fill2(
                prefs::theme_names(reply.ok().as_ref(), settings.theme()),
                settings.theme(),
            );
        }
    });
    let (weak, quiet) = (Rc::downgrade(shell), Rc::clone(&syncing));
    let list = Rc::clone(&names);
    row.connect_selected_notify(move |row| {
        if quiet.get() {
            return;
        }
        let Some(shell) = weak.upgrade() else { return };
        let Some(name) = list.borrow().get(row.selected() as usize).cloned() else {
            return;
        };
        save(&shell, |s| s.theme = (!name.is_empty()).then_some(name));
    });
    let shown = row.downgrade();
    follow(shell, &row, Rc::clone(&syncing), move |settings| {
        let Some(row) = shown.upgrade() else { return };
        let picked = settings.theme().unwrap_or_default().to_owned();
        if let Some(at) = names.borrow().iter().position(|n| *n == picked) {
            row.set_selected(at as u32);
        }
    });
    row
}

/// Show in Applications: Baude, Record, Emission and Multiplex in the list together.
fn launcher_row() -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title(say(
            "window.show_in",
            &[("where", app_list::place().into())],
        ))
        .active(app_list::installed())
        .name("launcher-row")
        .build();
    // (while they're there: whether every app opens, and Repair where one doesn't: #1670, C-773)
    let repair = gtk::Button::builder()
        .label(say("install.repair", &[]))
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    row.add_suffix(&repair);
    show_health(&row, &repair);
    let repair_w = repair.downgrade();
    row.connect_active_notify(move |row| {
        let on = row.is_active();
        let accent = client_core::state::Settings::load_default()
            .ok()
            .and_then(|s| s.accent().map(str::to_owned));
        // (as the Python app says it: windowdrafts.on_launcher_toggled)
        let said = if on {
            match app_list::install_all(accent.as_deref()) {
                Ok(paths) => format!(
                    "added to {}: {}",
                    app_list::place(),
                    paths
                        .first()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                ),
                Err(error) => format!("launcher: {error}"),
            }
        } else {
            match app_list::uninstall_all() {
                Ok(gone) if !gone.is_empty() => format!("removed from {}", app_list::place()),
                Ok(_) => "launcher was not installed".to_owned(),
                Err(error) => format!("launcher: {error}"),
            }
        };
        crate::dialogs::toast(row, &said);
        if let Some(repair) = repair_w.upgrade() {
            show_health(row, &repair);
        }
    });
    let row_w = row.downgrade();
    repair.connect_clicked(move |button| {
        let Some(row) = row_w.upgrade() else { return };
        button.set_sensitive(false);
        let accent = client_core::state::Settings::load_default()
            .ok()
            .and_then(|s| s.accent().map(str::to_owned));
        let (row, button) = (row.downgrade(), button.downgrade());
        glib::spawn_future_local(async move {
            let done = gtk::gio::spawn_blocking(move || app_list::repair(accent.as_deref()))
                .await
                .unwrap_or_else(|_| Err(std::io::Error::other("repair stopped")));
            let (Some(row), Some(button)) = (row.upgrade(), button.upgrade()) else { return };
            button.set_sensitive(true);
            let said = match &done {
                Ok(health) if health.all_ok() => say("install.repaired", &[]),
                Ok(health) => health.summary(),
                Err(error) => format!("launcher: {error}"),
            };
            show_health(&row, &button);
            crate::dialogs::toast(&row, &said);
        });
    });
    row
}

/// Show in Applications says how the apps stand while they're there: every one opens, or which won't (in the error
/// colour, Repair beside it); nothing while they aren't.
fn show_health(row: &adw::SwitchRow, repair: &gtk::Button) {
    if !app_list::installed() {
        row.set_subtitle("");
        row.remove_css_class("suite-broken");
        repair.set_visible(false);
        return;
    }
    let health = app_list::health();
    row.set_subtitle(&glib::markup_escape_text(&health.summary()));
    if health.all_ok() {
        row.remove_css_class("suite-broken");
    } else {
        row.add_css_class("suite-broken");
    }
    repair.set_visible(!health.all_ok());
}

/// Restart on binary change: the app opens again as it was when its own program is replaced (app::watch_rebuilds).
fn rebuild_row(shell: &Rc<Shell>) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title(say("updates.restart_on_rebuild", &[]))
        .build();
    let syncing = Rc::new(Cell::new(false));
    let quiet = Rc::clone(&syncing);
    let weak = Rc::downgrade(shell);
    row.connect_active_notify(move |row| {
        if !quiet.get()
            && let Some(shell) = weak.upgrade()
        {
            let on = row.is_active();
            save(&shell, |s| s.restart_on_rebuild = Some(on));
        }
    });
    let shown = row.downgrade();
    follow(shell, &row, syncing, move |settings| {
        if let Some(row) = shown.upgrade() {
            row.set_active(settings.restart_on_rebuild == Some(true));
        }
    });
    row
}

/// Auto restart on update: greyed and off with why outside a checkout following a branch.
fn auto_restart_row(shell: &Rc<Shell>) -> adw::SwitchRow {
    let (subtitle, can) = prefs::auto_restart_row();
    let row = adw::SwitchRow::builder()
        .title(say("updates.auto_restart", &[]))
        .subtitle(subtitle)
        .sensitive(can)
        .build();
    let syncing = Rc::new(Cell::new(false));
    let quiet = Rc::clone(&syncing);
    let weak = Rc::downgrade(shell);
    row.connect_active_notify(move |row| {
        if !quiet.get()
            && row.is_sensitive()
            && let Some(shell) = weak.upgrade()
        {
            let on = row.is_active();
            save(&shell, |s| s.auto_update = Some(on));
        }
    });
    let shown = row.downgrade();
    follow(shell, &row, syncing, move |settings| {
        if let Some(row) = shown.upgrade() {
            row.set_active(can && settings.auto_update());
        }
    });
    row
}

/// The one-reply ask, on the runtime (the host's connection is there), awaited on the GTK thread.
pub async fn tokio_call<
    Q: client_core::wire::Message + Send + Sync + 'static,
    R: client_core::wire::Message + Send + 'static,
>(
    client: Option<client_core::connection::Client>,
    request: Q,
) -> Result<R, String> {
    let task = tokio::spawn(async move { host_ask::call::<Q, R>(client, &request).await });
    task.await.unwrap_or_else(|e| Err(e.to_string()))
}

/// Meta's group: Model, Provider, Effort, Run commands, Code mode (meta.settings_group).
fn meta_group(shell: &Rc<Shell>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(say("meta_settings.title", &[]))
        .build();
    // Model: a picker button with the family icon and name, its popover a searchable palette.
    let model_row = adw::ActionRow::builder()
        .title(say("common.model", &[]))
        .build();
    let face_icon = gtk::Image::builder().pixel_size(16).build();
    let face_label = gtk::Label::new(None);
    let face = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    face.append(&face_icon);
    face.append(&face_label);
    let picker = gtk::MenuButton::builder()
        .child(&face)
        .always_show_arrow(true)
        .valign(gtk::Align::Center)
        .css_classes(["flat", "choice", "model-picker"])
        .build();
    model_row.add_suffix(&picker);
    model_row.set_activatable_widget(Some(&picker));
    group.add(&model_row);
    // Provider: '<host> / <provider>', a menu of the providers that have Meta's model.
    let provider_row = adw::ActionRow::builder()
        .title(say("meta_settings.provider", &[]))
        .build();
    let provider = gtk::MenuButton::builder()
        .always_show_arrow(true)
        .valign(gtk::Align::Center)
        .css_classes(["flat", "choice"])
        .tooltip_text(say("meta_settings.provider_picker", &[]))
        .build();
    provider_row.add_suffix(&provider);
    provider_row.set_activatable_widget(Some(&provider));
    group.add(&provider_row);
    let effort_row = adw::ComboRow::builder()
        .title(say("meta_settings.effort", &[]))
        .build();
    group.add(&effort_row);
    let commands_row = adw::SwitchRow::builder()
        .title(say("meta_settings.run_commands", &[]))
        .build();
    group.add(&commands_row);

    let syncing = Rc::new(Cell::new(false));
    let levels = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    {
        let (quiet, weak, levels) = (
            Rc::clone(&syncing),
            Rc::downgrade(shell),
            Rc::clone(&levels),
        );
        effort_row.connect_selected_notify(move |row| {
            if quiet.get() {
                return;
            }
            let Some(shell) = weak.upgrade() else { return };
            let level = levels
                .borrow()
                .get((row.selected() as usize).wrapping_sub(1))
                .cloned();
            save(&shell, |s| s.meta_effort = level);
        });
    }
    for (row, key) in [
        (&commands_row, Flag::MetaCommands),
    ] {
        let (quiet, weak) = (Rc::clone(&syncing), Rc::downgrade(shell));
        row.connect_active_notify(move |row| {
            if !quiet.get()
                && let Some(shell) = weak.upgrade()
            {
                let on = row.is_active();
                save(&shell, |s| key.set(s, on));
            }
        });
    }
    let shown = group.downgrade();
    let weak = Rc::downgrade(shell);
    let show = move |settings: &Settings| {
        let (Some(_), Some(shell)) = (shown.upgrade(), weak.upgrade()) else {
            return;
        };
        let offered = shell
            .network
            .read(|app| meta_settings::models(settings, app));
        let listed = meta_settings::listed(settings, &offered);
        let value = meta_settings::model(settings);
        let picked = meta_settings::entry(&value, &offered).cloned();
        let name = picked.as_ref().map_or(value.clone(), |m| m.label.clone());
        face_label.set_text(&meta_settings::ellipsize(&name, 30));
        match picked
            .as_ref()
            .and_then(|m| client_core::models::icon(&m.value, &m.label))
        {
            Some(icon) => {
                face_icon.set_icon_name(Some(&icon));
                face_icon.set_visible(true);
            }
            None => face_icon.set_visible(false),
        }
        picker.set_popover(Some(&model_palette(
            &shell,
            &listed,
            picked.as_ref().map(|m| m.value.as_str()),
        )));
        match meta_settings::providers(settings, &offered) {
            Some((hosts, pid)) => {
                provider_row.set_visible(true);
                let count: usize = hosts.iter().map(|(_, l)| l.len()).sum();
                provider_row.set_sensitive(count > 1);
                let (host, pname) = hosts
                    .iter()
                    .find_map(|(h, l)| {
                        l.iter()
                            .find(|(i, _)| *i == pid)
                            .map(|(_, n)| (h.clone(), n.clone()))
                    })
                    .unwrap_or_default();
                provider.set_label(&meta_settings::provider_face(&host, &pname));
                provider.set_popover(Some(&provider_menu(&shell, &hosts, &pid)));
            }
            None => provider_row.set_visible(false),
        }
        let efforts = meta_settings::efforts(settings, &offered);
        let mut labels = vec![say("meta_settings.effort_default", &[])];
        labels.extend(efforts.iter().map(|l| meta_settings::effort_label(l)));
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        effort_row.set_model(Some(&gtk::StringList::new(&labels)));
        let at = meta_settings::effort(settings, &offered)
            .and_then(|e| efforts.iter().position(|l| *l == e))
            .map_or(0, |i| i + 1);
        effort_row.set_selected(at as u32);
        effort_row.set_sensitive(!efforts.is_empty());
        effort_row
            .set_subtitle(&meta_settings::effort_note(settings, &offered).unwrap_or_default());
        *levels.borrow_mut() = efforts;
        let takes = meta_settings::takes_commands(settings, &offered);
        commands_row.set_active(takes && meta_settings::commands_on(settings));
        commands_row.set_sensitive(takes);
        commands_row
            .set_subtitle(&meta_settings::commands_note(settings, &offered).unwrap_or_default());
    };
    follow(shell, &group, syncing, show);
    group
}

/// Meta's model palette (model_palette's): a pick is Meta's model from its next message.
fn model_palette(shell: &Rc<Shell>, models: &[MetaModel], picked: Option<&str>) -> gtk::Popover {
    let entries: Vec<crate::model_palette::Entry> = models
        .iter()
        .map(|m| crate::model_palette::Entry { value: m.value.clone(), label: m.label.clone(), not_here: None })
        .collect();
    let weak = Rc::downgrade(shell);
    crate::model_palette::palette(
        &entries,
        picked,
        Rc::new(move |value| {
            if let Some(shell) = weak.upgrade() {
                save(&shell, |s| s.meta_model = Some(value));
            }
        }),
    )
}

/// Provider's menu: each host's providers that have Meta's model, this machine's first; a pick moves Meta there.
fn provider_menu(
    shell: &Rc<Shell>,
    hosts: &[(String, Vec<(String, String)>)],
    picked: &str,
) -> gtk::Popover {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 2);
    content.set_margin_top(6);
    content.set_margin_bottom(6);
    let popover = gtk::Popover::builder().child(&content).build();
    for (host, providers) in hosts {
        content.append(
            &gtk::Label::builder()
                .label(host.as_str())
                .xalign(0.0)
                .css_classes(["dim-label", "caption-heading"])
                .margin_start(8)
                .build(),
        );
        for (pid, name) in providers {
            let button = gtk::CheckButton::builder()
                .label(name.as_str())
                .active(pid == picked)
                .build();
            let (weak, pid, pop) = (Rc::downgrade(shell), pid.clone(), popover.downgrade());
            button.connect_toggled(move |b| {
                if !b.is_active() {
                    return;
                }
                if let Some(pop) = pop.upgrade() {
                    pop.popdown();
                }
                let Some(shell) = weak.upgrade() else { return };
                let settings = shell.settings.current();
                let offered = shell
                    .network
                    .read(|app| meta_settings::models(&settings, app));
                if let Some(value) = meta_settings::provider_model(&settings, &offered, &pid) {
                    save(&shell, |s| s.meta_model = Some(value));
                }
            });
            content.append(&button);
        }
    }
    popover
}

/// What Settings follows for the whole app: the accent (its CSS, a 200 ms cross-fade, the logos), and the theme
/// picked, as settings.json changes (here or in another app).
pub fn follow_app(shell: &Rc<Shell>) {
    // (the code font Settings has, set up as the app starts: a change is the next start's)
    if let Some(display) = gdk::Display::default() {
        let font = gtk::CssProvider::new();
        font.load_from_string(&format!(
            ".mono, .monospace, .code-block textview, .tool-card textview {{ font-family: \"{}\"; }}",
            crate::dialogs::running_code_font()
        ));
        gtk::style_context_add_provider_for_display(
            &display,
            &font,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
        );
    }
    let accent_css = gtk::CssProvider::new();
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &accent_css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
    }
    let last_accent = Rc::new(std::cell::RefCell::new(None::<Option<String>>));
    let last_theme = Rc::new(std::cell::RefCell::new(None::<Option<String>>));
    let weak = Rc::downgrade(shell);
    let apply = move |settings: &Settings| {
        let Some(shell) = weak.upgrade() else { return };
        let accent = settings.accent().map(str::to_owned);
        let was = last_accent.replace(Some(accent.clone()));
        if was.as_ref() != Some(&accent) {
            if was.is_some() {
                crate::dialogs::cross_fade(&shell.window, Duration::from_millis(200));
            }
            accent_css.load_from_string(&accent.as_deref().and_then(prefs::accent_rgb).map_or_else(
                String::new,
                |[r, g, b]| {
                    let rgba = format!(
                        "rgb({},{},{})",
                        (r * 255.0).round(),
                        (g * 255.0).round(),
                        (b * 255.0).round()
                    );
                    format!("@define-color accent_bg_color {rgba};\n:root {{ --accent-bg-color: {rgba}; }}")
                },
            ));
            crate::dialogs::window_logo(&shell.window, accent.as_deref());
            if was.is_some() {
                let accent = accent.clone();
                std::thread::spawn(move || app_list::redraw_logos(accent.as_deref()));
            }
        }
        shell.style.set_options(settings.theme_options.clone().unwrap_or_default());
        let theme = settings.theme().map(str::to_owned);
        let was = last_theme.replace(Some(theme.clone()));
        if was.is_some() && was.as_ref() != Some(&theme) {
            let path = theme
                .as_ref()
                .and_then(|name| prefs::themes_folder().map(|f| f.join(name)))
                .filter(|p| p.exists());
            if let Err(error) = shell.style.load(path.as_deref()) {
                eprintln!("baude: theme: {error}");
            }
        }
    };
    follow(shell, &shell.window, Rc::new(Cell::new(false)), apply);
}
