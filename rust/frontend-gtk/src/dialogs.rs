//! The dialogs ☰ opens and what its app section does (baudewindow, update, meshui, feedback, windowproc,
//! sidebarmenu's Bot Settings): Changelog, Mesh (with Update and Waiting For), Send Feedback (its Capture bar and
//! Mark regions), Bot Settings, Copy Transcript for an Issue, Read-only session, Restart Baude, Restart Daemon, Quit
//! Baude; and the window-wide pieces Settings needs (toasts, the accent's cross-fade, the window's logo).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use adw::prelude::*;
use client_core::{
    bot_settings, copy::say, feedback, host_filter, mesh_versions, prefs, restart,
    state::HostItem, transcript_report,
};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita as adw;

use crate::{app::Shell, settings::tokio_call};

thread_local! {
    /// The window's toast overlay and top overlay (install): toasts, the capture bar, the accent's fade.
    static FRAME: RefCell<Option<(adw::ToastOverlay, gtk::Overlay)>> = const { RefCell::new(None) };
    static DRAFT: RefCell<feedback::Draft> = RefCell::new(feedback::Draft::default());
    static CAPTURE_BAR: RefCell<Option<gtk::Revealer>> = const { RefCell::new(None) };
}

/// What the window needs from this module: its content wrapped for toasts and overlays, the accent and theme
/// followed, ☰'s actions, the keys, a restart's windows and drafts put back, notes not filed yet filed.
pub fn install(shell: &Rc<Shell>) {
    if let Some(content) = shell.window.content() {
        shell.window.set_content(None::<&gtk::Widget>);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&content));
        content.set_vexpand(true);
        // (the Capture bar under the window's content, pushing it up while a capture's pending: a bottom bar)
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&toasts);
        let bar = capture_bar(shell);
        column.append(&bar);
        let top = gtk::Overlay::builder().child(&column).build();
        shell.window.set_content(Some(&top));
        FRAME.with(|f| *f.borrow_mut() = Some((toasts, top.clone())));
        CAPTURE_BAR.with(|b| *b.borrow_mut() = Some(bar));
    }
    let _ = prefs_running_font();
    crate::settings::follow_app(shell);
    crate::main_menu::install(shell);
    #[cfg(not(windows))]
    crate::terminal::view::register(shell);
    #[cfg(not(windows))]
    crate::resources::docker::register(shell);
    #[cfg(not(windows))]
    crate::resources::kube::register(shell);
    #[cfg(not(windows))]
    crate::resources::databases::register(shell);
    restored(shell);
    feedback::keep_filing();
}

fn prefs_running_font() -> String {
    running_code_font()
}

/// The code font this process draws with: what Settings said as it started (a change since is the next start's).
pub fn running_code_font() -> String {
    use prefs::GeneralSettings;
    static RUNNING: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RUNNING
        .get_or_init(|| {
            client_core::state::Settings::load_default()
                .map(|s| s.code_font())
                .unwrap_or_else(|_| prefs::DEFAULT_CODE_FONT.to_owned())
        })
        .clone()
}

/// A toast over what widget is in: its Settings (or other preferences dialog), else the window.
pub fn toast(widget: &impl IsA<gtk::Widget>, text: &str) {
    let t = adw::Toast::builder()
        .title(glib::markup_escape_text(text).as_str())
        .timeout(3)
        .build();
    if let Some(dialog) = widget
        .ancestor(adw::PreferencesDialog::static_type())
        .and_downcast::<adw::PreferencesDialog>()
    {
        dialog.add_toast(t);
        return;
    }
    window_toast(t);
}

pub fn window_toast(t: adw::Toast) {
    FRAME.with(|f| match f.borrow().as_ref() {
        Some((toasts, _)) => toasts.add_toast(t),
        None => eprintln!("baude: {}", t.title().unwrap_or_default()),
    });
}

/// The window drawn as it is now, faded out over the next duration: an accent change cross-fades the whole window.
pub fn cross_fade(window: &adw::ApplicationWindow, duration: Duration) {
    let Some(top) = FRAME.with(|f| f.borrow().as_ref().map(|(_, top)| top.clone())) else {
        return;
    };
    let (w, h) = (window.width(), window.height());
    if w <= 0 || h <= 0 {
        return;
    }
    let snap = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(&top)).snapshot(&snap, f64::from(w), f64::from(h));
    let Some(texture) = snap
        .to_node()
        .zip(window.renderer())
        .map(|(node, r)| r.render_texture(&node, None))
    else {
        return;
    };
    let picture = gtk::Picture::builder()
        .paintable(&texture)
        .can_target(false)
        .content_fit(gtk::ContentFit::Fill)
        .build();
    top.add_overlay(&picture);
    let target = adw::CallbackAnimationTarget::new({
        let picture = picture.clone();
        move |v| picture.set_opacity(1.0 - v)
    });
    let animation =
        adw::TimedAnimation::new(&picture, 0.0, 1.0, duration.as_millis() as u32, target);
    let (top_ref, pic) = (top.downgrade(), picture.clone());
    animation.connect_done(move |_| {
        if let Some(top) = top_ref.upgrade() {
            top.remove_overlay(&pic);
        }
    });
    animation.play();
}

/// The window's logo in the accent: written where the icon theme looks, the window told its name (Linux's window
/// icon); macOS's Dock tile set from it.
pub fn window_logo(window: &adw::ApplicationWindow, accent: Option<&str>) {
    let svg = client_core::app_list::baude_logo(accent);
    if svg.is_empty() {
        return;
    }
    if let Some(cache) = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
    {
        let folder = cache.join("baude/rust-icons");
        let apps = folder.join("hicolor/scalable/apps");
        let name = format!("dev.baude.Baude.{}", accent.unwrap_or("own"));
        if std::fs::create_dir_all(&apps).is_ok()
            && std::fs::write(apps.join(format!("{name}.svg")), &svg).is_ok()
        {
            if let Some(display) = gdk::Display::default() {
                let theme = gtk::IconTheme::for_display(&display);
                if !theme.search_path().iter().any(|p| p == &folder) {
                    theme.add_search_path(&folder);
                }
            }
            window.set_icon_name(Some(&name));
        }
    }
    client_core::dock::set_icon(&svg);
}

/// ☰ → Changelog (update.changelog_dialog): the running version's commits (or commit's), 50 then Show N more.
pub fn changelog<A: AppWindow + ?Sized>(shell: &Rc<A>, commit: Option<String>) {
    let commit = commit.or_else(prefs::started);
    let entries = prefs::changelog(commit.as_deref());
    let page = crate::settings::wide_page("", "");
    let group = adw::PreferencesGroup::new();
    let add = |group: &adw::PreferencesGroup, c: &prefs::Commit| {
        group.add(
            &adw::ActionRow::builder()
                .title(c.subject.as_str())
                .use_markup(false)
                .subtitle(prefs::made_when(c.made))
                .tooltip_text(c.short.as_str())
                .build(),
        );
    };
    let shown = entries.len().min(prefs::CHANGELOG_FIRST);
    for c in &entries[..shown] {
        add(&group, c);
    }
    if shown < entries.len() {
        let more = adw::ButtonRow::builder()
            .title(say(
                "meta.show_more",
                &[("n", (entries.len() - shown).into())],
            ))
            .build();
        let rest: Vec<prefs::Commit> = entries[shown..].to_vec();
        let g = group.downgrade();
        more.connect_activated(move |row| {
            if let Some(group) = g.upgrade() {
                group.remove(row);
                for c in &rest {
                    add(&group, c);
                }
            }
        });
        group.add(&more);
    }
    if entries.is_empty() {
        group.add(
            &adw::ActionRow::builder()
                .title(say("changelog.empty", &[]))
                .build(),
        );
    }
    page.add(&group);
    let title = adw::WindowTitle::new(
        &say("changelog.title", &[]),
        &version_subtitle(commit.as_deref()),
    );
    let head = adw::HeaderBar::builder().title_widget(&title).build();
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&head);
    let dialog = adw::Dialog::builder()
        .title(say("changelog.title", &[]))
        .content_width(640)
        .content_height(720)
        .child(&view)
        .build();
    dialog.present(Some(&shell.window()));
}

fn version_subtitle(commit: Option<&str>) -> String {
    prefs::version(commit)
        .map(|(short, made)| {
            say(
                "changelog.version_made",
                &[
                    ("commit", short.into()),
                    ("made", prefs::made_when(made).into()),
                ],
            )
        })
        .unwrap_or_default()
}

/// ☰ → Mesh (meshui.mesh_dialog): a group per machine, its daemon and apps a line each, Update where it's behind,
/// ⋮ Rename… and Remove…; looked at again every 2 s while it's open.
pub fn mesh<A: AppWindow + 'static>(shell: &Rc<A>) {
    let view = adw::ToolbarView::new();
    let bar = adw::HeaderBar::new();
    view.add_top_bar(&bar);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&view));
    let dialog = adw::Dialog::builder()
        .title(say("mesh_versions.title", &[]))
        .content_width(640)
        .content_height(720)
        .child(&toasts)
        .build();
    let update_all = gtk::Button::builder()
        .label(say("mesh_versions.update_all", &[]))
        .css_classes(["suggested-action"])
        .visible(false)
        .build();
    bar.pack_end(&update_all);
    let shown: Rc<RefCell<Option<String>>> = Rc::default();
    let open = Rc::new(Cell::new(true));
    let pending: Rc<RefCell<Vec<(String, client_core::wire::types::RestartState)>>> = Rc::default();
    let showing = Rc::new(Cell::new(false));
    let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    let update: Rc<dyn Fn(&mesh_versions::Machine)> = {
        let (weak, toasts, pending, showing) = (
            Rc::downgrade(shell),
            toasts.downgrade(),
            Rc::clone(&pending),
            Rc::clone(&showing),
        );
        Rc::new(move |m: &mesh_versions::Machine| {
            let (Some(shell), Some(key)) = (weak.upgrade(), m.ask.clone()) else {
                return;
            };
            let client = shell.network().client(&key);
            let (toasts, name, pending, showing, weak) = (
                toasts.clone(),
                m.name.clone(),
                Rc::clone(&pending),
                Rc::clone(&showing),
                weak.clone(),
            );
            glib::spawn_future_local(async move {
                let reply = crate::settings::tokio_call::<
                    _,
                    client_core::wire::types::Updating,
                >(client, mesh_versions::update_msg())
                .await;
                let (said, state) = mesh_versions::update_said(&reply, &name);
                if let Some(t) = toasts.upgrade() {
                    t.add_toast(
                        adw::Toast::builder()
                            .title(glib::markup_escape_text(&said).as_str())
                            .timeout(6)
                            .build(),
                    );
                }
                if let (Some(state), Some(shell)) = (state, weak.upgrade()) {
                    pending.borrow_mut().push((key, state));
                    show_update_blockers(&shell, &pending, &showing);
                }
            });
        })
    };
    {
        let (weak, update) = (Rc::downgrade(shell), Rc::clone(&update));
        update_all.connect_clicked(move |_| {
            let Some(shell) = weak.upgrade() else { return };
            if let Some((_, machines)) = shell.network().read(mesh_versions::machines) {
                for m in machines.iter().filter(|m| m.can_update()) {
                    update(m);
                }
            }
        });
    }
    let make_fill: Rc<dyn Fn()> = {
        let (weak, view, shown, update_all, update, dialog_ref, fill_ref) = (
            Rc::downgrade(shell),
            view.downgrade(),
            Rc::clone(&shown),
            update_all.clone(),
            Rc::clone(&update),
            dialog.downgrade(),
            Rc::clone(&fill),
        );
        Rc::new(move || {
            let (Some(shell), Some(view)) = (weak.upgrade(), view.upgrade()) else {
                return;
            };
            let got = shell.network().read(mesh_versions::machines);
            let said = format!("{got:?}");
            if shown.borrow().as_deref() == Some(said.as_str()) {
                return;
            }
            *shown.borrow_mut() = Some(said);
            let page = crate::settings::wide_page("", "");
            match got {
                None => page.add(
                    &adw::PreferencesGroup::builder()
                        .description(say("mesh_versions.none", &[]))
                        .build(),
                ),
                Some((newest, machines)) => {
                    update_all.set_visible(machines.iter().any(mesh_versions::Machine::can_update));
                    for m in machines {
                        let group = adw::PreferencesGroup::builder()
                            .title(glib::markup_escape_text(&m.name).as_str())
                            .build();
                        let suffix = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                        if m.can_update() {
                            let button = gtk::Button::builder()
                                .label(say("update_bar.update", &[]))
                                .valign(gtk::Align::Center)
                                .build();
                            let (update, m2) = (Rc::clone(&update), m.clone());
                            button.connect_clicked(move |_| update(&m2));
                            suffix.append(&button);
                        }
                        if let Some(key) = &m.key {
                            suffix.append(&machine_menu(
                                &shell,
                                key,
                                dialog_ref.clone(),
                                Rc::clone(&fill_ref),
                            ));
                        }
                        if suffix.first_child().is_some() {
                            group.set_header_suffix(Some(&suffix));
                        }
                        if let Some(down) = &m.down {
                            group.set_description(Some(&glib::markup_escape_text(down)));
                            group.add_css_class("dim-label");
                        }
                        for (title, code) in m.rows() {
                            group.add(&version_row(&shell, &title, &code, &newest));
                        }
                        page.add(&group);
                    }
                }
            }
            view.set_content(Some(&page));
        })
    };
    *fill.borrow_mut() = Some(Rc::clone(&make_fill));
    make_fill();
    {
        let (open, f) = (Rc::clone(&open), Rc::clone(&make_fill));
        glib::timeout_add_seconds_local(mesh_versions::LOOK_S as u32, move || {
            if open.get() {
                f();
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }
    dialog.connect_closed(move |_| open.set(false));
    dialog.present(Some(&shell.window()));
}

fn machine_menu<A: AppWindow + 'static>(
    shell: &Rc<A>,
    key: &str,
    dialog: glib::WeakRef<adw::Dialog>,
    fill: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
) -> gtk::MenuButton {
    let menu = gio::Menu::new();
    menu.append(
        Some(&format!("{}…", say("common.rename", &[]))),
        Some("mesh.rename"),
    );
    menu.append(
        Some(&format!("{}…", say("common.remove", &[]))),
        Some("mesh.remove"),
    );
    let actions = gio::SimpleActionGroup::new();
    for name in ["rename", "remove"] {
        let action = gio::SimpleAction::new(name, None);
        let (weak, key, dialog, fill) = (
            Rc::downgrade(shell),
            key.to_owned(),
            dialog.clone(),
            Rc::clone(&fill),
        );
        action.connect_activate(move |_, _| {
            let (Some(shell), Some(parent)) = (weak.upgrade(), dialog.upgrade()) else {
                return;
            };
            let refill = fill.borrow().clone();
            if name == "rename" {
                mesh_rename(&shell, &parent, &key, refill);
            } else {
                mesh_remove(&shell, &parent, &key, refill);
            }
        });
        actions.add_action(&action);
    }
    let button = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .menu_model(&menu)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .tooltip_text(say("chat_header.menu", &[]))
        .build();
    button.insert_action_group("mesh", Some(&actions));
    button
}

fn mesh_rename<A: AppWindow + 'static>(shell: &Rc<A>, parent: &adw::Dialog, key: &str, then: Option<Rc<dyn Fn()>>) {
    let (label, own, alias) = shell.network().read(|app| {
        let r = app.hosts.remotes.get(key);
        (
            r.and_then(|r| r.label().map(str::to_owned))
                .unwrap_or_else(|| key.to_owned()),
            r.and_then(|r| r.info.as_ref().and_then(|i| i.name.clone()))
                .unwrap_or_default(),
            r.and_then(|r| r.alias.clone()).unwrap_or_default(),
        )
    });
    let entry = gtk::Entry::builder()
        .text(alias)
        .activates_default(true)
        .width_chars(30)
        .placeholder_text(own.as_str())
        .build();
    let dialog = adw::AlertDialog::builder()
        .heading(say(
            "mesh_versions.rename_heading",
            &[("host", label.into())],
        ))
        .body(say("mesh_versions.rename_body", &[("name", own.into())]))
        .extra_child(&entry)
        .default_response("rename")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("rename", &say("common.rename", &[]));
    dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
    let (weak, key, typed) = (Rc::downgrade(shell), key.to_owned(), entry.clone());
    dialog.connect_response(Some("rename"), move |_, _| {
        if let Some(shell) = weak.upgrade() {
            shell.network().rename(&key, typed.text().as_str());
            if let Some(then) = &then {
                then();
            }
        }
    });
    dialog.present(Some(parent));
    crate::widgets::focus_all(&entry);
}

fn mesh_remove<A: AppWindow + 'static>(shell: &Rc<A>, parent: &adw::Dialog, key: &str, then: Option<Rc<dyn Fn()>>) {
    let label = shell.network().read(|app| {
        app.hosts
            .remotes
            .get(key)
            .and_then(|r| r.label().map(str::to_owned))
            .unwrap_or_else(|| key.to_owned())
    });
    let dialog = adw::AlertDialog::builder()
        .heading(say(
            "mesh_versions.remove_heading",
            &[("host", label.into())],
        ))
        .body(say("mesh_versions.remove_body", &[]))
        .default_response("cancel")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("remove", &say("common.remove", &[]));
    dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    let (weak, key) = (Rc::downgrade(shell), key.to_owned());
    dialog.connect_response(Some("remove"), move |_, _| {
        if let Some(shell) = weak.upgrade() {
            shell.network().remove(&key);
            if let Some(then) = &then {
                then();
            }
        }
    });
    dialog.present(Some(parent));
}

/// A daemon's or app's line: what it is, its commit (a link to its changelog), where that stands.
fn version_row<A: AppWindow + 'static>(
    shell: &Rc<A>,
    title: &str,
    code: &mesh_versions::Code,
    newest: &mesh_versions::Newest,
) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::builder()
        .activatable(false)
        .selectable(false)
        .build();
    let line = gtk::Box::builder()
        .spacing(12)
        .margin_top(5)
        .margin_bottom(5)
        .margin_start(12)
        .margin_end(12)
        .build();
    line.append(
        &gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build(),
    );
    let (kind, said) = mesh_versions::standing(code, newest);
    match &code.commit {
        Some(commit) => {
            let link = gtk::Label::builder()
                .label(&commit[..commit.len().min(7)])
                .css_classes(["monospace", "accent"])
                .cursor(
                    &gdk::Cursor::from_name("pointer", None)
                        .unwrap_or_else(|| gdk::Cursor::from_name("default", None).unwrap()),
                )
                .build();
            let click = gtk::GestureClick::new();
            let (weak, commit) = (Rc::downgrade(shell), commit.clone());
            click.connect_released(move |_, _, _, _| {
                if let Some(shell) = weak.upgrade() {
                    changelog(&shell, Some(commit.clone()));
                }
            });
            link.add_controller(click);
            line.append(&link);
        }
        None => line.append(
            &gtk::Label::builder()
                .label(say("updates.version_unknown", &[]))
                .css_classes(["dim-label"])
                .build(),
        ),
    }
    let behind = gtk::Label::builder()
        .label(said)
        .xalign(1.0)
        .width_chars(16)
        .build();
    behind.add_css_class(if kind == "newest" {
        "dim-label"
    } else {
        "warning"
    });
    line.append(&behind);
    row.set_child(Some(&line));
    row
}

fn show_update_blockers<A: AppWindow + 'static>(
    shell: &Rc<A>,
    pending: &Rc<RefCell<Vec<(String, client_core::wire::types::RestartState)>>>,
    showing: &Rc<Cell<bool>>,
) {
    if showing.get() || pending.borrow().is_empty() {
        return;
    }
    let (key, state) = pending.borrow_mut().remove(0);
    showing.set(true);
    let (weak, pending, showing2) = (Rc::downgrade(shell), Rc::clone(pending), Rc::clone(showing));
    waiting_for(
        shell,
        Some(key),
        Some(state),
        vec![],
        Box::new(move || {
            showing2.set(false);
            if let Some(shell) = weak.upgrade() {
                show_update_blockers(&shell, &pending, &showing2);
            }
        }),
    );
}

/// Waiting For (meshui.restart_dialog): what a host's restart waits for, held while open; Restart (once nothing's
/// running), Force Restart (now); See Thread on a row opens it. own: what the app restarting with it stops besides.
pub fn waiting_for<A: AppWindow + 'static>(
    shell: &Rc<A>,
    host: Option<String>,
    initial: Option<client_core::wire::types::RestartState>,
    own: Vec<String>,
    finished: Box<dyn Fn()>,
) {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .valign(gtk::Align::Start)
        .build();
    let nothing = gtk::Label::builder()
        .label(say("hosts.restart_nothing", &[]))
        .css_classes(["dim-label"])
        .margin_top(12)
        .margin_bottom(12)
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .propagate_natural_height(true)
        .max_content_height(320)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .width_request(560)
        .focusable(false)
        .build();
    let dialog = adw::AlertDialog::builder()
        .heading(say("hosts.restart_blockers", &[]))
        .extra_child(&scroll)
        .default_response("restart")
        .close_response("close")
        .prefer_wide_layout(true)
        .build();
    dialog.add_response("force", &say("hosts.force_restart", &[]));
    dialog.add_response("restart", &say("shared_settings.restart", &[]));
    dialog.set_response_appearance("force", adw::ResponseAppearance::Destructive);
    dialog.set_response_appearance("restart", adw::ResponseAppearance::Suggested);
    let open = Rc::new(Cell::new(true));
    let shown: Rc<RefCell<Option<String>>> = Rc::default();
    let draw = {
        let (weak, host, list, nothing, shown, open, dialog_ref) = (
            Rc::downgrade(shell),
            host.clone(),
            list.clone(),
            nothing.clone(),
            Rc::clone(&shown),
            Rc::clone(&open),
            dialog.downgrade(),
        );
        move || -> bool {
            let Some(shell) = weak.upgrade() else {
                return false;
            };
            if !open.get() {
                return false;
            }
            let state = host
                .as_ref()
                .and_then(|h| {
                    shell.network().read(|app| {
                        app.hosts
                            .remotes
                            .get(h)
                            .and_then(|r| r.info.as_ref())
                            .and_then(|i| i.restart.clone().flatten())
                    })
                })
                .or_else(|| initial.clone());
            let hostkey = host.clone().unwrap_or_default();
            let chat = |id: &str| {
                shell.network().read(|app| {
                    let s = app
                        .hosts
                        .remotes
                        .get(&hostkey)?
                        .chats
                        .iter()
                        .find(|c| c.id == id)?;
                    let name = s
                        .bot
                        .as_ref()
                        .and_then(Option::as_ref)
                        .map(|b| b.name.clone())
                        .unwrap_or_default();
                    let bot = s
                        .bot
                        .as_ref()
                        .and_then(Option::as_ref)
                        .map(|_| (hostkey.clone(), id.to_owned(), name.clone()));
                    Some((name, bot))
                })
            };
            let rows = restart::blockers(state.as_ref(), &own, &hostkey, chat);
            let said = format!("{rows:?}");
            if shown.borrow().as_deref() == Some(said.as_str()) {
                return true;
            }
            *shown.borrow_mut() = Some(said);
            while let Some(row) = list.row_at_index(0) {
                list.remove(&row);
            }
            list.set_placeholder(if rows.is_empty() {
                Some(&nothing)
            } else {
                None
            });
            for b in rows {
                let row = adw::ActionRow::builder()
                    .title(b.title.as_str())
                    .title_lines(1)
                    .use_markup(false)
                    .focusable(false)
                    .build();
                if let Some(tip) = &b.tip {
                    row.set_tooltip_text(Some(tip));
                }
                match &b.bot {
                    Some((bhost, bsid, name)) => {
                        let avatar = adw::Avatar::builder()
                            .size(20)
                            .text(name.as_str())
                            .show_initials(true)
                            .valign(gtk::Align::Center)
                            .build();
                        let stamp = shell.network().read(|app| {
                            app.hosts
                                .remotes
                                .get(bhost)?
                                .chats
                                .iter()
                                .find(|c| c.id == *bsid)?
                                .bot
                                .as_ref()?
                                .as_ref()?
                                .picture
                                .as_ref()?
                                .as_ref()
                                .map(|p| p.to_string())
                        });
                        if let Some(stamp) = stamp {
                            shell.bot_picture(bhost, bsid, &stamp, &avatar);
                        }
                        row.add_prefix(&avatar);
                    }
                    None => {
                        let icon = gtk::Image::from_icon_name(b.icon);
                        if b.waiting {
                            icon.add_css_class("warning");
                        }
                        row.add_prefix(&icon);
                    }
                }
                if let Some(session) = b.session.clone() {
                    let go = gtk::Button::builder()
                        .label(say("hosts.see_thread", &[]))
                        .valign(gtk::Align::Center)
                        .build();
                    let (weak, host, dialog_ref) =
                        (Rc::downgrade(&shell), hostkey.clone(), dialog_ref.clone());
                    go.connect_clicked(move |_| {
                        if let Some(d) = dialog_ref.upgrade() {
                            d.force_close();
                        }
                        if let Some(shell) = weak.upgrade() {
                            shell.open_chat(HostItem {
                                host: host.clone(),
                                id: session.clone(),
                            });
                        }
                    });
                    row.add_suffix(&go);
                }
                list.append(&row);
            }
            true
        }
    };
    draw();
    glib::timeout_add_local(Duration::from_millis(500), move || {
        if draw() {
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    });
    let client = host.as_ref().and_then(|h| shell.network().client(h));
    if let Some(client) = client.clone() {
        glib::spawn_future_local(async move {
            let _ = tokio::spawn(async move {
                restart::send_restart(Some(client), &restart::pause_msg()).await
            })
            .await;
        });
    }
    let finished = Rc::new(finished);
    let (weak, open2, host2) = (Rc::downgrade(shell), Rc::clone(&open), host.clone());
    dialog.connect_response(None, move |_, response| {
        if !open2.get() {
            return;
        }
        open2.set(false);
        let client = client.clone();
        let msg = match response {
            "restart" => Some(restart::restart_msg(false)),
            "force" => Some(restart::restart_msg(true)),
            _ => host2.as_ref().map(|_| restart::free_msg()),
        };
        if let Some(msg) = msg {
            glib::spawn_future_local(async move {
                let _ = tokio::spawn(async move { restart::send_restart(client, &msg).await }).await;
            });
        }
        let _ = weak.upgrade();
        finished();
    });
    dialog.present(Some(&shell.window()));
}

/// A toast over the window weak's, while it's there.
fn say_over<A: AppWindow + ?Sized>(weak: &std::rc::Weak<A>, toast: adw::Toast) {
    if let Some(app) = weak.upgrade() {
        app.toast(toast);
    }
}

/// ☰ → Restart Daemon: this machine's host process restarted once nothing runs on it (asked of an older one as it
/// was then); its toasts as it waits and once it's back.
pub fn restart_daemon<A: AppWindow + 'static>(shell: &Rc<A>) {
    let Some(key) = shell.here() else {
        shell.toast(adw::Toast::new(&say("hosts.daemon_restarted", &[])));
        return;
    };
    let client = shell.network().client(&key);
    let weak = Rc::downgrade(shell);
    glib::spawn_future_local(async move {
        let reply = tokio::spawn({
            let client = client.clone();
            async move { restart::send_restart(client, &restart::restart_msg(false)).await }
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        match reply {
            Ok(Ok(_)) => {}
            Ok(Err(err)) if err.code == Some(restart::UNSUPPORTED) => loop {
                let client = client.clone();
                let older = tokio::spawn(async move {
                    restart::send_quit(client, &restart::older_msg(false)).await
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                let Ok(restart::QuitReply::Busy(busy)) = older else {
                    break;
                };
                let n = busy.sessions.as_ref().map_or(1, |s| s.len().max(1));
                say_over(&weak, adw::Toast::new(&say(
                    "hosts.restart_waiting",
                    &[("n", n.into())],
                )));
                glib::timeout_future_seconds(5).await;
            },
            Ok(Err(err)) => {
                say_over(&weak, adw::Toast::new(&say(
                    "hosts.restart_failed",
                    &[("why", err.error.into())],
                )));
                return;
            }
            Err(why) => {
                say_over(&weak, adw::Toast::new(&say(
                    "hosts.restart_failed",
                    &[("why", why.into())],
                )));
                return;
            }
        }
        // (its pending restart toasted with Details while it waits; once it's back, said)
        let Some(shell) = weak.upgrade() else { return };
        let state = shell.network().read(|app| {
            app.hosts
                .remotes
                .get(&key)
                .and_then(|r| r.info.as_ref())
                .and_then(|i| i.restart.clone().flatten())
        });
        if let Some(said) = state.as_ref().and_then(|s| restart::said(s, None)) {
            let t = adw::Toast::builder()
                .title(glib::markup_escape_text(&said).as_str())
                .button_label(say("hosts.restart_details", &[]))
                .timeout(10)
                .build();
            let (weak, key) = (Rc::downgrade(&shell), key.clone());
            t.connect_button_clicked(move |_| {
                if let Some(shell) = weak.upgrade() {
                    waiting_for(&shell, Some(key.clone()), None, vec![], Box::new(|| {}));
                }
            });
            shell.toast(t);
        }
        let mut changes = shell.network().changes();
        drop(shell);
        let mut gone = false;
        while changes.changed().await.is_ok() {
            let Some(shell) = weak.upgrade() else { return };
            let alive = shell
                .network()
                .read(|app| app.hosts.remotes.get(&key).is_some_and(|r| r.alive()));
            if !alive {
                gone = true;
            } else if gone {
                shell.toast(adw::Toast::new(&say("hosts.daemon_restarted", &[])));
                return;
            }
        }
    });
}

/// What the window keeps across a restart: its folder, chat, size, side panel; every chat's draft.
/// Every Baude window as it is (the one restarting from first, the others after it: restart::others), and every
/// window's drafts, what's typed in each box now among them.
fn restart_state(shell: &Rc<Shell>) -> restart::RestartState {
    let mut shells = vec![Rc::clone(shell)];
    shells.extend(crate::app::desktops().into_iter().filter(|s| !Rc::ptr_eq(s, shell) && s.window.is_visible()));
    // (drafts are by chat: each window's kept ones, then what's typed in each box now over them (the restarting
    // window's last, so it wins); an empty box drops its chat's draft only if no box has words for that chat)
    let mut drafts = std::collections::BTreeMap::new();
    for s in &shells {
        drafts.extend(s.drafts.borrow().clone());
    }
    // (each well's box: the active one's and the others', each for its own chat)
    let text_of = |input: &gtk::TextView| {
        let buffer = input.buffer();
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string()
    };
    let mut typed: Vec<_> = shells
        .iter()
        .map(|s| (s.view.borrow().selected_chat.clone(), text_of(&s.chat().input)))
        .collect();
    for s in &shells {
        typed.extend(s.well_panes.borrow().values().map(|w| (w.chat.clone(), text_of(&w.pane.input))));
    }
    for (selected, _) in typed.iter().filter(|(_, t)| t.is_empty()) {
        if !typed.iter().any(|(other, t)| other == selected && !t.is_empty()) {
            drafts.remove(selected);
        }
    }
    for (selected, text) in typed.iter().rev().filter(|(_, t)| !t.is_empty()) {
        drafts.insert(selected.clone(), text.clone());
    }
    let mut windows = Vec::new();
    for s in &shells {
        // (its first well's chat the window's own; its other wells after, each with its chat, and which was active)
        let (wells, active) = s.well_states();
        // (maximized: its size the one it has unmaximized, GTK's default size; its place where the platform tells it:
        // BaudeInternal#708)
        let maximized = s.window.is_maximized();
        let size = if maximized { s.window.default_size() } else { (s.window.width(), s.window.height()) };
        windows.push(restart::WindowState {
            cwd: s.cwd.borrow().display().to_string(),
            session: s.well_chat(0).map(|item| item.id),
            size: Some(size).filter(|(w, h)| *w > 0 && *h > 0),
            panel: s.panel.root.is_visible(),
            wells,
            active,
            position: crate::window_place::position(s.window.upcast_ref()),
            maximized,
        });
    }
    restart::RestartState { windows, drafts: drafts.into_iter().collect() }
}

/// ☰ → Restart Baude: this process replaced by a fresh one that puts the window back as it was, drafts too.
pub fn restart_app(shell: &Rc<Shell>) {
    restart_onto(shell, None);
}

/// Restarted onto program (an update's; None: this one's own file), every window put back.
pub fn restart_onto(shell: &Rc<Shell>, program: Option<&std::path::Path>) {
    let state = restart_state(shell);
    if let Err(error) = restart::keep(&state) {
        toast(&shell.window, &error.to_string());
        return;
    }
    let args = state
        .windows
        .first()
        .map(restart::window_args)
        .unwrap_or_default();
    let error = match program {
        Some(program) => restart::exec_at(program, &args),
        None => restart::exec_self(&args),
    };
    toast(&shell.window, &error.to_string());
}

/// A restart's drafts put back (the window itself came back from its arguments).
/// (and the restart's other windows opened again, each as it was, with the drafts too)
fn restored(shell: &Rc<Shell>) {
    let Some(state) = restart::take() else { return };
    let drafts = restart::drafts(&state);
    put_back_drafts(shell, &drafts);
    if let Some(first) = state.windows.first() {
        restore_wells(shell, first);
        restore_place(shell, first);
    }
    // (once the first window's made: not inside its own making)
    let others = restart::others(&state).to_vec();
    if others.is_empty() {
        return;
    }
    let app = shell.window.application().and_downcast::<adw::Application>();
    glib::idle_add_local_once(move || {
        let Some(app) = app else { return };
        for window in &others {
            if let Some(s) = crate::app::reopen_window(&app, window) {
                put_back_drafts(&s, &drafts);
                restore_wells(&s, window);
                restore_place(&s, window);
            }
        }
    });
}

/// A window put where a restart found it (where the platform lets it be: window_place), maximized if it was.
fn restore_place(shell: &Rc<Shell>, window: &restart::WindowState) {
    match window.position {
        Some(at) => crate::window_place::place(shell.window.upcast_ref(), at, window.maximized),
        None if window.maximized => shell.window.maximize(),
        None => {}
    }
}

/// A window's chat wells as a restart kept them, split in again (once their chats are listed: looked for a while)
/// and the one that was active made so.
fn restore_wells(shell: &Rc<Shell>, window: &restart::WindowState) {
    if window.wells.is_empty() {
        return;
    }
    let (wells, active) = (window.wells.clone(), window.active);
    let weak = Rc::downgrade(shell);
    let tries = std::cell::Cell::new(0);
    glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
        let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
        let listed = |session: &str| crate::frames::chat_named(&shell, Some(session)).is_ok();
        tries.set(tries.get() + 1);
        if !wells.iter().filter_map(|w| w.session.as_deref()).all(listed) && tries.get() < 30 {
            return glib::ControlFlow::Continue;
        }
        for well in &wells {
            let Some(session) = well.session.as_deref().filter(|s| listed(s)) else { continue };
            let before = shell.wells.borrow().ids().to_vec();
            let args = serde_json::json!({"action": "split", "view": "chat", "chat": session, "side": well.side.as_str()});
            if crate::frames::command(&shell, &args).is_ok()
                && well.id == active
                && let Some(made) = shell.wells.borrow().ids().iter().copied().find(|w| !before.contains(w))
            {
                let shell = Rc::clone(&shell);
                glib::idle_add_local_once(move || shell.activate_well(made));
            }
        }
        glib::ControlFlow::Break
    });
}

/// A window's drafts as a restart kept them, the open chat's shown in its box.
fn put_back_drafts(shell: &Rc<Shell>, drafts: &std::collections::BTreeMap<Option<HostItem>, String>) {
    *shell.drafts.borrow_mut() = drafts.clone();
    let selected = shell.view.borrow().selected_chat.clone();
    // (not typing: its host's draft, if it has one, is newer)
    let text = shell.drafts.borrow().get(&selected).cloned();
    if let Some(text) = text {
        crate::host_draft::shown(shell, &text);
    }
}

/// ☰ → Quit Baude: the daemon (asked first when something runs, said), every Emission, then Baude.
pub fn quit(shell: &Rc<Shell>, confirmed: bool) {
    let weak = Rc::downgrade(shell);
    let Some(key) = shell.here() else {
        restart::quit_emissions();
        if let Some(app) = shell.window.application() {
            app.quit();
        }
        return;
    };
    let client = shell.network.client(&key);
    glib::spawn_future_local(async move {
        let reply = tokio::spawn(async move {
            restart::send_quit(client, &restart::quit_msg(confirmed)).await
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let Some(shell) = weak.upgrade() else { return };
        match reply {
            Ok(restart::QuitReply::Quitting(_)) => {}
            Ok(restart::QuitReply::Busy(busy)) if !confirmed => {
                let why = restart::quit_blockers(&busy, &host_filter::this_machine());
                let dialog = adw::AlertDialog::builder()
                    .heading(say("code_apart.quit_heading", &[("app", "Baude".into())]))
                    .body(format!(
                        "{}\n{}",
                        say("code_apart.quit_body", &[("app", "Baude".into())]),
                        why.iter()
                            .map(|w| format!("• {w}"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    ))
                    .default_response("cancel")
                    .close_response("cancel")
                    .build();
                dialog.add_response("cancel", &say("common.cancel", &[]));
                dialog.add_response("quit", &say("code_apart.quit", &[]));
                dialog.set_response_appearance("quit", adw::ResponseAppearance::Destructive);
                let weak = Rc::downgrade(&shell);
                dialog.connect_response(Some("quit"), move |_, _| {
                    if let Some(shell) = weak.upgrade() {
                        quit(&shell, true);
                    }
                });
                dialog.present(Some(&shell.window));
                return;
            }
            Ok(restart::QuitReply::Busy(_)) => {
                toast(
                    &shell.window,
                    &say("code_apart.quit_failed", &[("why", "busy".into())]),
                );
                return;
            }
            Ok(restart::QuitReply::Error(err)) => {
                toast(
                    &shell.window,
                    &say("code_apart.quit_failed", &[("why", err.error.into())]),
                );
                return;
            }
            Err(why) => {
                toast(
                    &shell.window,
                    &say("code_apart.quit_failed", &[("why", why.into())]),
                );
                return;
            }
        }
        std::thread::spawn(restart::quit_emissions).join().ok();
        if let Some(app) = shell.window.application() {
            app.quit();
        }
    });
}

/// ☰ → Copy Transcript for an Issue: the open chat as text for an issue on the clipboard, "Transcript copied".
pub fn copy_transcript(shell: &Rc<Shell>) {
    let text = report(shell, transcript_report::REPORT_MOST)
        .unwrap_or_else(|| say("report.nothing_said", &[]) + "\n");
    shell.window.clipboard().set_text(&text);
    toast(&shell.window, &say("window.transcript_copied", &[]));
}

/// The open chat's report (windowproc.report), None with no transcript yet.
pub fn report(shell: &Rc<Shell>, most: usize) -> Option<String> {
    let item = shell.view.borrow().selected_chat.clone()?;
    let (entries, session, host) = shell.network.read(|app| {
        let remote = app.hosts.remotes.get(&item.host)?;
        let entries = remote
            .transcripts
            .get(&item.id)
            .map(transcript_report::entries)?;
        let session = remote.chats.iter().find(|c| c.id == item.id).cloned();
        let host = if remote.mine() {
            host_filter::this_machine()
        } else {
            remote.label().unwrap_or(&remote.key).to_owned()
        };
        Some((entries, session, host))
    })?;
    if entries.is_empty() {
        return None;
    }
    let model = session
        .as_ref()
        .and_then(|s| s.model.as_ref().and_then(Option::as_deref))
        .unwrap_or("default")
        .to_owned();
    let effort = session
        .as_ref()
        .and_then(|s| s.effort.as_ref().and_then(Option::as_deref));
    let mode = session
        .as_ref()
        .and_then(|s| s.mode.as_ref().and_then(Option::as_deref))
        .unwrap_or_default();
    let account = session
        .as_ref()
        .and_then(|s| s.account.as_ref().and_then(Option::as_ref))
        .map(|a| a.name.as_str());
    let cwd = session
        .as_ref()
        .and_then(|s| s.cwd.as_ref().and_then(Option::as_deref))
        .unwrap_or_default();
    let head = transcript_report::head(
        Some(&item.id),
        &model,
        None,
        effort,
        mode,
        &host,
        account,
        cwd,
        "",
        None,
        &[],
    );
    Some(transcript_report::report(&head, entries, most))
}

/// ☰ → Read-only session: the chat's text box hidden or shown, kept for the session (archived: forced on).
pub fn set_read_only(shell: &Rc<Shell>, on: bool) {
    let Some(item) = shell.view.borrow().selected_chat.clone() else {
        apply_read_only(shell);
        return;
    };
    let settings = shell.settings.current();
    let kept = client_core::main_menu::read_only_kept(&settings, &item.id, on);
    crate::settings::save(shell, |s| s.read_only_sessions = kept);
    apply_read_only(shell);
}

/// The text box as the chat asks: read-only by choice, or archived (☰'s item checked and greyed).
pub fn apply_read_only(shell: &Rc<Shell>) {
    let item = shell.view.borrow().selected_chat.clone();
    let archived = item.as_ref().is_some_and(|item| {
        shell.network.read(|app| {
            app.hosts
                .remotes
                .get(&item.host)
                .and_then(|r| r.chats.iter().find(|c| c.id == item.id))
                .is_some_and(|s| s.archived == Some(true))
        })
    });
    let chosen = item
        .as_ref()
        .is_some_and(|i| client_core::main_menu::read_only(&shell.settings.current(), &i.id));
    let on = chosen || archived;
    if let Some(action) = shell
        .window
        .lookup_action("readonly")
        .and_downcast::<gio::SimpleAction>()
    {
        action.set_state(&on.to_variant());
        action.set_enabled(!archived);
    }
    if let Some(composer) = shell.chat().input.ancestor(gtk::Overlay::static_type()) {
        let column = composer.parent().unwrap_or(composer);
        column.set_visible(!on);
    }
}

/// ☰ → Open in Record: the Record running here handed this chat, else started on it (one gone as it started said).
pub fn open_record(shell: &Rc<Shell>) {
    let chat = shell.view.borrow().selected_chat.clone().and_then(|item| {
        shell.network.read(|app| {
            let r = app.hosts.remotes.get(&item.host)?;
            r.mine().then_some(())?;
            let s = r.chats.iter().find(|c| c.id == item.id)?;
            s.transcript.clone().flatten()
        })
    });
    let chat = chat.filter(|p| std::path::Path::new(p).exists());
    launch_record(
        shell.window.upcast_ref(),
        client_core::record_launch::Open::chat(chat.as_deref()),
    );
}

/// Record opened on what (the one running here handed it, else one started); why it couldn't be, or that it went as
/// it started, said in a toast on widget.
pub fn launch_record(widget: &gtk::Widget, what: client_core::record_launch::Open) {
    match client_core::record_launch::open(what) {
        Err(why) => toast(widget, &why),
        Ok(None) => {}
        Ok(Some(child)) => {
            let child = RefCell::new(child);
            let weak = widget.downgrade();
            let started = std::time::Instant::now();
            glib::timeout_add_local(Duration::from_millis(500), move || {
                let gone = child.borrow_mut().try_wait().ok().flatten().is_some();
                if gone {
                    if let (Some(said), Some(widget)) = (
                        client_core::record_launch::died(&mut child.borrow_mut()),
                        weak.upgrade(),
                    ) {
                        toast(&widget, &said);
                    }
                    return glib::ControlFlow::Break;
                }
                if started.elapsed().as_secs() < client_core::record_launch::RECORD_DIED_S {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            });
        }
    }
}

/// Promote… / Bot Settings… for a chat on a host (sidebarmenu.ask_bot).
pub fn bot_settings_dialog(shell: &Rc<Shell>, host: &str, session: &str) {
    let listed = shell.network.read(|app| {
        app.hosts
            .remotes
            .get(host)
            .and_then(|r| r.chats.iter().find(|c| c.id == session))
            .cloned()
    });
    let bot = listed.as_ref().and_then(|s| s.bot.clone().flatten());
    let title = listed
        .as_ref()
        .and_then(|s| s.title.as_ref().and_then(Option::as_deref))
        .unwrap_or_default();
    let named = bot_settings::first_name(bot.as_ref(), title);
    let entry = gtk::Entry::builder()
        .text(named.as_str())
        .placeholder_text(say("common.name", &[]))
        .activates_default(true)
        .build();
    let avatar = adw::Avatar::builder()
        .size(64)
        .text(if named.is_empty() {
            say("sidebar.bot", &[])
        } else {
            named.clone()
        })
        .show_initials(true)
        .halign(gtk::Align::Center)
        .build();
    // (Tab: the name, Cancel, then Save, as the Python dialogs' one helper has it: the picture's buttons by click)
    let choose = gtk::Button::builder()
        .label(say("bot_settings.choose_picture", &[]))
        .can_focus(false)
        .build();
    let remove = gtk::Button::builder()
        .label(say("bot_settings.remove_picture", &[]))
        .visible(false)
        .can_focus(false)
        .build();
    let pick: Rc<RefCell<Option<Vec<u8>>>> = Rc::default();
    let has_picture = bot
        .as_ref()
        .is_some_and(|b| b.picture.as_ref().and_then(Option::as_ref).is_some());
    if has_picture {
        let (client, avatar, remove, pick, session) = (
            shell.network.client(host),
            avatar.downgrade(),
            remove.downgrade(),
            Rc::clone(&pick),
            session.to_owned(),
        );
        glib::spawn_future_local(async move {
            let reply = crate::settings::tokio_call::<
                _,
                client_core::wire::types::BotPictureReply,
            >(client, bot_settings::picture_msg(&session))
            .await;
            if let (Ok(reply), Some(avatar), Some(remove)) =
                (reply, avatar.upgrade(), remove.upgrade())
                && let Some(png) = bot_settings::picture_of(&reply)
                && pick.borrow().is_none()
                && let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from(&png))
            {
                avatar.set_custom_image(Some(&texture));
                remove.set_visible(true);
            }
        });
    }
    {
        let (weak, avatar, remove, pick) = (
            Rc::downgrade(shell),
            avatar.clone(),
            remove.clone(),
            Rc::clone(&pick),
        );
        choose.connect_clicked(move |_| {
            let Some(shell) = weak.upgrade() else { return };
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Pictures"));
            filter.add_pixbuf_formats();
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            let picker = gtk::FileDialog::builder()
                .title(say("bot_settings.choose_a_picture", &[]))
                .filters(&filters)
                .build();
            let (avatar, remove, pick) = (avatar.clone(), remove.clone(), Rc::clone(&pick));
            picker.open(Some(&shell.window), gio::Cancellable::NONE, move |result| {
                let Some(path) = result.ok().and_then(|f| f.path()) else {
                    return;
                };
                match bot_settings::picture_file(&path) {
                    Ok(png) => {
                        if let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from(&png)) {
                            avatar.set_custom_image(Some(&texture));
                        }
                        *pick.borrow_mut() = Some(png);
                        remove.set_visible(true);
                    }
                    Err(why) => toast(&avatar, &why),
                }
            });
        });
    }
    {
        let (avatar, pick, had) = (avatar.clone(), Rc::clone(&pick), has_picture);
        remove.connect_clicked(move |b| {
            *pick.borrow_mut() = had.then(Vec::new);
            avatar.set_custom_image(None::<&gdk::Paintable>);
            b.set_visible(false);
        });
    }
    let buttons = gtk::Box::builder()
        .spacing(6)
        .halign(gtk::Align::Center)
        .build();
    buttons.append(&choose);
    buttons.append(&remove);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.append(&avatar);
    body.append(&buttons);
    body.append(&entry);
    // (a Bot's bookmarks, listed: crate::bookmarks)
    if bot.is_some() {
        body.append(&crate::bookmarks::list_button(shell, host, session));
    }
    let (heading, text, save_label) = bot_settings::words(bot.is_some());
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .extra_child(&body)
        .default_response("save")
        .close_response("cancel")
        .build();
    if let Some(text) = text {
        dialog.set_body(&text);
    }
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("save", &save_label);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    {
        let (dialog_ref, avatar) = (dialog.downgrade(), avatar.clone());
        let typed = move |e: &gtk::Entry| {
            let name = bot_settings::name_of(&e.text());
            avatar.set_text(Some(&if name.is_empty() {
                say("sidebar.bot", &[])
            } else {
                name.clone()
            }));
            if let Some(d) = dialog_ref.upgrade() {
                d.set_response_enabled("save", !name.is_empty());
            }
        };
        typed(&entry);
        entry.connect_changed(typed);
    }
    let (client, session, entry2, weak) = (
        shell.network.client(host),
        session.to_owned(),
        entry.clone(),
        Rc::downgrade(shell),
    );
    dialog.connect_response(Some("save"), move |_, _| {
        let name = bot_settings::name_of(&entry2.text());
        if name.is_empty() {
            return;
        }
        let msg = bot_settings::bot_msg(&session, &name, pick.borrow().as_deref());
        let (client, weak) = (client.clone(), weak.clone());
        glib::spawn_future_local(async move {
            let reply = crate::settings::tokio_call::<_, client_core::wire::types::BotSetReply>(
                client, msg,
            )
            .await;
            if let (Err(why), Some(shell)) = (reply, weak.upgrade()) {
                toast(&shell.window, &bot_settings::failed(&why));
            }
        });
    });
    dialog.present(Some(&shell.window));
    entry.grab_focus();
}

// ---- the window a dialog's over

/// What a dialog shared by Baude's and Record's windows needs of the one it's over (Changelog, Mesh, Restart Daemon
/// and its Waiting For: Record's ☰ too, P244-2, P344-2, P393-2): the window, the network, this machine's host; and,
/// where there are chats to open, opening one and a Bot's picture.
pub trait AppWindow {
    fn window(&self) -> gtk::Window;
    fn network(&self) -> client_core::network::Network;
    /// This machine's host, by its key.
    fn here(&self) -> Option<String>;
    /// A chat opened (Waiting For's See Thread); where there are none to open, nothing.
    fn open_chat(&self, _item: HostItem) {}
    /// A Bot's picture put in avatar (Waiting For's rows); where there are none, its initials stay.
    fn bot_picture(&self, _host: &str, _id: &str, _stamp: &str, _avatar: &adw::Avatar) {}
    /// A toast over the window (Baude's: its frame's).
    fn toast(&self, toast: adw::Toast) {
        window_toast(toast);
    }
}

impl AppWindow for Shell {
    fn window(&self) -> gtk::Window {
        self.window.clone().upcast()
    }
    fn network(&self) -> client_core::network::Network {
        self.network.clone()
    }
    fn here(&self) -> Option<String> {
        Shell::here(self)
    }
    fn open_chat(&self, item: HostItem) {
        if let Some(shell) = crate::app::desktops().into_iter().find(|s| std::ptr::eq(s.as_ref(), self)) {
            shell.open(item);
        }
    }
    fn bot_picture(&self, host: &str, id: &str, stamp: &str, avatar: &adw::Avatar) {
        if let Some(shell) = crate::app::desktops().into_iter().find(|s| std::ptr::eq(s.as_ref(), self)) {
            self.sidebar.load_bot_picture(&shell, host, id, stamp, avatar);
        }
    }
}

// ---- Send Feedback

/// What Send Feedback is opened over (Baude's window, Record's: B-69): the dialog's one implementation, each app
/// giving what it has of the note's context.
pub trait FeedbackHost {
    /// The window the dialog's over (its toasts' and captures'), while it's there.
    fn window(&self) -> Option<gtk::Window>;
    /// The note's context lines: the session, the notebook, the folder… (the app's own path is added after them).
    fn context(&self) -> Vec<String>;
    /// Whether there's a chat whose transcripts Attach would send (else Attach isn't offered).
    fn has_chat(&self) -> bool;
    /// That chat's transcript, as Attach sends it.
    fn transcript(&self) -> Option<String>;
    /// A toast over the window.
    fn toast(&self, toast: adw::Toast);
    /// This machine's host (Ongoing Feedback's notes are read from it).
    fn client(&self) -> Option<client_core::connection::Client>;
    /// Dictation in the note (Baude's draft_voice); none by default.
    fn attach_voice(&self, _note: &gtk::TextView, _actions: &gtk::Box, _enter: &gtk::Button) {}
    /// Whether this app takes captures of its window (+ in the note); then one begun, a capture's regions marked.
    fn captures(&self) -> bool {
        false
    }
    fn start_capture(&self) {}
    fn mark(&self, _over: &gtk::Widget, _at: usize, _done: Box<dyn Fn()>) {}
}

/// Baude's window as Send Feedback's host: the open chat, its folder, its captures and dictation.
struct ShellFeedback(std::rc::Weak<Shell>);

impl FeedbackHost for ShellFeedback {
    fn window(&self) -> Option<gtk::Window> {
        self.0.upgrade().map(|s| s.window.clone().upcast())
    }
    fn context(&self) -> Vec<String> {
        let Some(shell) = self.0.upgrade() else { return vec![] };
        let mut context = vec![];
        if let Some(item) = shell.view.borrow().selected_chat.clone() {
            let title = shell.network.read(|app| {
                app.hosts
                    .remotes
                    .get(&item.host)
                    .and_then(|r| r.chats.iter().find(|c| c.id == item.id))
                    .and_then(|s| s.title.clone())
            });
            context.push(format!("- session: {} ({})", item.id, title.flatten().unwrap_or_default()));
        }
        context.push(say("report.folder_line", &[("folder", shell.cwd.borrow().display().to_string().into())]));
        context
    }
    fn has_chat(&self) -> bool {
        self.0.upgrade().is_some_and(|s| s.view.borrow().selected_chat.is_some())
    }
    fn transcript(&self) -> Option<String> {
        report(&self.0.upgrade()?, feedback::REPORT_MOST)
    }
    fn toast(&self, toast: adw::Toast) {
        window_toast(toast);
    }
    fn client(&self) -> Option<client_core::connection::Client> {
        let shell = self.0.upgrade()?;
        shell.here().and_then(|host| shell.network.client(&host))
    }
    fn attach_voice(&self, note: &gtk::TextView, actions: &gtk::Box, enter: &gtk::Button) {
        if let Some(shell) = self.0.upgrade() {
            crate::draft_voice::attach(&shell, note, actions, enter);
        }
    }
    fn captures(&self) -> bool {
        true
    }
    fn start_capture(&self) {
        CAPTURE_BAR.with(|b| {
            if let Some(bar) = b.borrow().as_ref() {
                bar.set_reveal_child(true);
            }
        });
    }
    fn mark(&self, over: &gtk::Widget, at: usize, done: Box<dyn Fn()>) {
        if let Some(shell) = self.0.upgrade() {
            mark_regions(&shell, Some(over), at, done);
        }
    }
}

/// Baude's window as Send Feedback's and Ongoing Feedback's host.
pub(crate) fn shell_feedback(shell: &Rc<Shell>) -> Rc<dyn FeedbackHost> {
    Rc::new(ShellFeedback(Rc::downgrade(shell)))
}

/// ☰ → Send Feedback… (⌘. / Ctrl+.) over Baude's window.
pub fn open_feedback(shell: &Rc<Shell>) {
    open_feedback_on(Rc::new(ShellFeedback(Rc::downgrade(shell))));
}

/// Send Feedback… over host: the note, its captures (where host takes them), Attach open chat transcripts (where it
/// has a chat); Save keeps it and files it.
pub fn open_feedback_on(host: Rc<dyn FeedbackHost>) {
    let draft = DRAFT.with(|d| d.borrow().clone());
    let note = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(10)
        .bottom_margin(30)
        .left_margin(12)
        .right_margin(36)
        .build();
    note.buffer().set_text(&draft.text);
    let scroller = gtk::ScrolledWindow::builder()
        .child(&note)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_height(140)
        .max_content_height(280)
        .propagate_natural_height(true)
        .build();
    let card = gtk::Overlay::builder()
        .child(&scroller)
        // (its text's square background clipped to its rounded corners, as the chat's box is: it covered the border
        // there, BaudeInternal#643)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["card", "composer-box", "feedback-note"])
        .build();
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .css_classes(["flat", "circular"])
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .margin_end(6)
        .margin_bottom(6)
        .tooltip_text(say("feedback.add_capture", &[]))
        .visible(host.captures())
        .build();
    let actions = gtk::Box::builder().halign(gtk::Align::End).valign(gtk::Align::End)
        .css_classes(["composer-actions"]).build();
    let enter = gtk::Button::builder().icon_name("baude-return-symbolic")
        .tooltip_text(say("common.save", &[])).css_classes(["composer-send"])
        .valign(gtk::Align::End).margin_end(6).margin_bottom(6).build();
    actions.append(&add);
    actions.append(&enter);
    note.set_right_margin(78);
    host.attach_voice(&note, &actions, &enter);
    card.add_overlay(&actions);
    let strip = gtk::Box::builder().spacing(8).build();
    let strip_scroll = gtk::ScrolledWindow::builder()
        .child(&strip)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .visible(!draft.captures.is_empty())
        .build();
    let attach = gtk::CheckButton::builder()
        .label(say("feedback.attach_transcripts", &[]))
        .active(draft.send_transcript)
        .visible(host.has_chat())
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .margin_top(12)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();
    content.append(&strip_scroll);
    content.append(&card);
    content.append(&attach);
    let head = adw::HeaderBar::builder()
        .show_end_title_buttons(false)
        .show_start_title_buttons(false)
        .build();
    let cancel = gtk::Button::builder()
        .label(say("common.cancel", &[]))
        .build();
    let save = gtk::Button::builder()
        .label(say("common.save", &[]))
        .css_classes(["suggested-action"])
        .build();
    head.pack_start(&cancel);
    head.pack_end(&save);
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&head);
    let dialog = adw::Dialog::builder()
        .title(say("feedback.title", &[]))
        .content_width(560)
        .child(&view)
        .build();
    let sync = {
        let (note, save, attach) = (note.clone(), save.clone(), attach.clone());
        Rc::new(move || {
            let text = crate::markdown_input::text(&note);
            DRAFT.with(|d| {
                let mut d = d.borrow_mut();
                d.text = text;
                d.send_transcript = attach.is_active();
                save.set_sensitive(d.can_save());
            });
        })
    };
    sync();
    let fill_strip = {
        let (strip, strip_scroll, sync, weak, dialog_ref) = (
            strip.clone(),
            strip_scroll.clone(),
            Rc::clone(&sync),
            Rc::clone(&host),
            dialog.downgrade(),
        );
        Rc::new(RefCell::new(None::<Rc<dyn Fn()>>)).tap(|me| {
            let me2 = Rc::clone(me);
            *me.borrow_mut() = Some(Rc::new(move || {
                while let Some(c) = strip.first_child() {
                    strip.remove(&c);
                }
                let captures = DRAFT.with(|d| d.borrow().captures.clone());
                strip_scroll.set_visible(!captures.is_empty());
                for (i, cap) in captures.iter().enumerate() {
                    let thumb = thumb(cap);
                    let overlay = gtk::Overlay::builder().child(&thumb).build();
                    let tag = gtk::Label::builder()
                        .label(cap.tag())
                        .halign(gtk::Align::Start)
                        .valign(gtk::Align::End)
                        .css_classes(["capture-tag", "caption"])
                        .build();
                    overlay.add_overlay(&tag);
                    let x = gtk::Button::builder()
                        .icon_name("window-close-symbolic")
                        .css_classes(["circular", "osd"])
                        .halign(gtk::Align::End)
                        .valign(gtk::Align::Start)
                        .tooltip_text(say("feedback.remove_capture", &[]))
                        .build();
                    let (sync, me) = (Rc::clone(&sync), Rc::clone(&me2));
                    x.connect_clicked(move |_| {
                        DRAFT.with(|d| {
                            let mut d = d.borrow_mut();
                            if i < d.captures.len() {
                                d.captures.remove(i);
                            }
                        });
                        sync();
                        if let Some(f) = me.borrow().clone() {
                            f();
                        }
                    });
                    overlay.add_overlay(&x);
                    let click = gtk::GestureClick::new();
                    let (host, dialog_ref, me) =
                        (Rc::clone(&weak), dialog_ref.clone(), Rc::clone(&me2));
                    click.connect_released(move |_, _, _, _| {
                        if let Some(parent) = dialog_ref.upgrade() {
                            let me = Rc::clone(&me);
                            host.mark(
                                parent.upcast_ref(),
                                i,
                                Box::new(move || {
                                    if let Some(f) = me.borrow().clone() {
                                        f();
                                    }
                                }),
                            );
                        }
                    });
                    thumb.add_controller(click);
                    thumb.set_tooltip_text(Some(&say("feedback.mark_capture", &[])));
                    thumb.set_cursor_from_name(Some("zoom-in"));
                    strip.append(&overlay);
                }
            }));
        })
    };
    if let Some(f) = fill_strip.borrow().clone() {
        f();
    }
    {
        let sync = Rc::clone(&sync);
        note.buffer().connect_changed(move |_| sync());
        crate::markdown_input::dress(&note);
    }
    {
        let sync = Rc::clone(&sync);
        attach.connect_toggled(move |_| sync());
    }
    {
        let d = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            DRAFT.with(|draft| *draft.borrow_mut() = feedback::Draft::default());
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
    }
    {
        let (host, d) = (Rc::clone(&host), dialog.downgrade());
        add.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
            host.start_capture();
        });
    }
    let saving = Rc::new(Cell::new(false));
    let do_save = {
        let (host, d, save_btn, saving) = (
            Rc::clone(&host),
            dialog.downgrade(),
            save.clone(),
            Rc::clone(&saving),
        );
        Rc::new(move || {
            let Some(dialog) = d.upgrade() else {
                return;
            };
            if saving.get() || !save_btn.is_sensitive() {
                return;
            }
            save_feedback(&host, &dialog, &save_btn, &saving);
        })
    };
    {
        let s = Rc::clone(&do_save);
        save.connect_clicked(move |_| s());
        enter.connect_clicked(move |_| do_save());
    }
    // (⌘↩ presses Save, as in every dialog: widgets::pointer_cursors' hook)
    dialog.present(host.window().as_ref());
    note.grab_focus();
    let end = note.buffer().end_iter();
    note.buffer().place_cursor(&end);
}

trait Tap: Sized {
    fn tap(self, f: impl FnOnce(&Self)) -> Self {
        f(&self);
        self
    }
}
impl<T> Tap for T {}

fn thumb(cap: &feedback::Capture) -> gtk::Picture {
    let texture = gdk::Texture::from_bytes(&glib::Bytes::from(
        &cap.marked_png(crate::settings::accent_now()),
    ))
    .ok();
    let (w, h) = (cap.width.max(1), cap.height.max(1));
    let scale = 160.0 / f64::from(w.max(h));
    gtk::Picture::builder()
        .paintable(
            &texture
                .map(|t| t.upcast::<gdk::Paintable>())
                .unwrap_or_else(|| gdk::Paintable::new_empty(1, 1)),
        )
        .width_request((f64::from(w) * scale) as i32)
        .height_request((f64::from(h) * scale) as i32)
        .content_fit(gtk::ContentFit::Contain)
        .css_classes(["capture-thumb"])
        .build()
}

fn save_feedback(
    host: &Rc<dyn FeedbackHost>,
    dialog: &adw::Dialog,
    save: &gtk::Button,
    saving: &Rc<Cell<bool>>,
) {
    let draft = DRAFT.with(|d| d.borrow().clone());
    let mut context = host.context();
    context.push(format!(
        "- app: {}",
        std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    ));
    if draft.send_transcript
        && let Some(text) = host.transcript()
    {
        context.extend(feedback::report_lines(&[(
            say("report.the_chat", &[]),
            text,
        )]));
    }
    let files = feedback::note_files(&draft, &context, crate::settings::accent_now());
    saving.set(true);
    save.set_sensitive(false);
    let (host, dialog, save, saving) = (
        Rc::clone(host),
        dialog.downgrade(),
        save.clone(),
        Rc::clone(saving),
    );
    glib::spawn_future_local(async move {
        let repo = gio::spawn_blocking(feedback::issues_repo)
            .await
            .ok()
            .flatten();
        let saved = gio::spawn_blocking(move || match feedback::save(files) {
            feedback::Saved::Folder(f) => Ok(f),
            feedback::Saved::Unsaved(u) => Err(Some(u)),
            feedback::Saved::Failed(why) => {
                eprintln!("baude: feedback: {why}");
                Err(None)
            }
        })
        .await
        .unwrap_or(Err(None));
        saving.set(false);
        save.set_sensitive(true);
        match saved {
            Ok(folder) => {
                DRAFT.with(|d| *d.borrow_mut() = feedback::Draft::default());
                if let Some(d) = dialog.upgrade() {
                    d.close();
                }
                let t = adw::Toast::builder()
                    .title(say(
                        if repo.is_some() {
                            "feedback.saved_filing"
                        } else {
                            "feedback.saved"
                        },
                        &[],
                    ))
                    .button_label(say("feedback.open_folder", &[]))
                    .timeout(6)
                    .build();
                let (f2, w2) = (folder.clone(), host.window().map(|w| w.downgrade()));
                t.connect_button_clicked(move |_| {
                    gtk::FileLauncher::new(Some(&gio::File::for_path(&f2))).launch(
                        w2.as_ref().and_then(|w| w.upgrade()).as_ref(),
                        gio::Cancellable::NONE,
                        |_| {},
                    );
                });
                host.toast(t);
                if let Some(repo) = repo {
                    let r2 = repo.clone();
                    let result =
                        gio::spawn_blocking(move || feedback::file_issue(&folder, &r2, false))
                            .await
                            .unwrap_or_else(|_| Err(String::new()));
                    filed_toast(&host, &repo, &result, 8);
                }
            }
            Err(Some(unsaved)) => {
                let Some(repo) = repo else {
                    host.toast(
                        adw::Toast::builder()
                            .title(
                                glib::markup_escape_text(&say("feedback.disk_full_kept", &[]))
                                    .as_str(),
                            )
                            .timeout(10)
                            .build(),
                    );
                    return;
                };
                host.toast(
                    adw::Toast::builder()
                        .title(
                            glib::markup_escape_text(&say(
                                "feedback.disk_full_filing",
                                &[("repo", repo.clone().into())],
                            ))
                            .as_str(),
                        )
                        .timeout(10)
                        .build(),
                );
                let r2 = repo.clone();
                let result = gio::spawn_blocking(move || feedback::file_unsaved(&unsaved, &r2))
                    .await
                    .unwrap_or_else(|_| Err(String::new()));
                match &result {
                    Ok(_) => {
                        DRAFT.with(|d| *d.borrow_mut() = feedback::Draft::default());
                        if let Some(d) = dialog.upgrade() {
                            d.close();
                        }
                        filed_toast(&host, &repo, &result, 8);
                    }
                    Err(why) => host.toast(
                        adw::Toast::builder()
                            .title(
                                glib::markup_escape_text(&say(
                                    "feedback.disk_full_not_filed",
                                    &[(
                                        "why",
                                        why.lines()
                                            .next()
                                            .unwrap_or_default()
                                            .chars()
                                            .take(100)
                                            .collect::<String>()
                                            .into(),
                                    )],
                                ))
                                .as_str(),
                            )
                            .timeout(10)
                            .build(),
                    ),
                }
            }
            Err(None) => {}
        }
    });
}

fn filed_toast(host: &Rc<dyn FeedbackHost>, repo: &str, result: &Result<String, String>, timeout: u32) {
    let t = adw::Toast::builder()
        .title(glib::markup_escape_text(&feedback::filed_said(repo, result)).as_str())
        .timeout(if result.is_ok() { timeout } else { 10 })
        .build();
    if let Ok(url) = result {
        t.set_button_label(Some(&say("feedback.open_issue", &[])));
        let (url, w) = (url.clone(), host.window().map(|w| w.downgrade()));
        t.connect_button_clicked(move |_| {
            gtk::UriLauncher::new(&url).launch(
                w.as_ref().and_then(|w| w.upgrade()).as_ref(),
                gio::Cancellable::NONE,
                |_| {},
            );
        });
    }
    host.toast(t);
}

/// The Capture bar: while a capture's pending, a bar at the window's foot (a camera, what to do, Cancel, Capture).
fn capture_bar(shell: &Rc<Shell>) -> gtk::Revealer {
    // (a Gtk.ActionBar, as the Python app's: the camera and the line at its start, Capture and Cancel at its end)
    let bar = gtk::ActionBar::new();
    bar.add_css_class("capture-bar");
    bar.pack_start(&gtk::Image::from_icon_name("camera-photo-symbolic"));
    bar.pack_start(
        &gtk::Label::builder()
            .label(say("feedback.capture_bar", &[]))
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build(),
    );
    let cancel = gtk::Button::builder()
        .label(say("common.cancel", &[]))
        .build();
    let capture = gtk::Button::builder()
        .label(say("feedback.capture", &[]))
        .css_classes(["suggested-action"])
        .build();
    bar.pack_end(&capture);
    bar.pack_end(&cancel);
    let revealer = gtk::Revealer::builder()
        .child(&bar)
        .transition_type(gtk::RevealerTransitionType::SlideUp)
        .reveal_child(false)
        .build();
    {
        let (weak, r) = (Rc::downgrade(shell), revealer.downgrade());
        cancel.connect_clicked(move |_| {
            if let Some(r) = r.upgrade() {
                r.set_reveal_child(false);
            }
            if let Some(shell) = weak.upgrade() {
                open_feedback(&shell);
            }
        });
    }
    {
        let weak = Rc::downgrade(shell);
        capture.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                take_capture(&shell);
            }
        });
    }
    revealer
}

/// Capture pressed: the bar hidden at once, then (120 ms on) the window captured, then Mark regions over it.
pub fn take_capture(shell: &Rc<Shell>) {
    CAPTURE_BAR.with(|b| {
        if let Some(bar) = b.borrow().as_ref() {
            bar.set_transition_duration(0);
            bar.set_reveal_child(false);
            bar.set_transition_duration(250);
        }
    });
    let weak = Rc::downgrade(shell);
    glib::timeout_add_local_once(Duration::from_millis(120), move || {
        let Some(shell) = weak.upgrade() else { return };
        let Some(cap) = capture_window(&shell) else {
            return;
        };
        let at = DRAFT.with(|d| {
            let mut d = d.borrow_mut();
            d.captures.push(cap);
            d.captures.len() - 1
        });
        let w2 = Rc::downgrade(&shell);
        mark_regions(
            &shell,
            None,
            at,
            Box::new(move || {
                if let Some(shell) = w2.upgrade() {
                    open_feedback(&shell);
                }
            }),
        );
    });
}

/// The window as an image, with the text on screen: each label's lines, where they were and which part of the window.
fn capture_window(shell: &Rc<Shell>) -> Option<feedback::Capture> {
    let window = &shell.window;
    let (w, h) = (window.width(), window.height());
    let snap = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(window)).snapshot(&snap, f64::from(w), f64::from(h));
    let texture = window.renderer()?.render_texture(&snap.to_node()?, None);
    let png = texture.save_to_png_bytes().to_vec();
    let mut items = vec![];
    let mut stack = vec![window.clone().upcast::<gtk::Widget>()];
    while let Some(widget) = stack.pop() {
        if !widget.is_mapped() {
            continue;
        }
        if let Some(label) = widget.downcast_ref::<gtk::Label>()
            && !label.text().is_empty()
            && let Some(bounds) = label.compute_bounds(window)
        {
            let area = area_of(&widget);
            let layout = label.layout();
            let (ox, oy) = label.layout_offsets();
            let text = label.text().to_string();
            let mut iter = layout.iter();
            loop {
                let Some(line) = iter.line_readonly() else {
                    break;
                };
                let (_, logical) = iter.line_extents();
                let start = line.start_index() as usize;
                let end = start + line.length() as usize;
                let piece = text
                    .get(start..end.min(text.len()))
                    .unwrap_or_default()
                    .trim_end_matches('\n')
                    .to_owned();
                if !piece.trim().is_empty() {
                    let lx = f64::from(bounds.x())
                        + f64::from(ox)
                        + f64::from(logical.x()) / f64::from(gtk::pango::SCALE);
                    let ly = f64::from(bounds.y())
                        + f64::from(oy)
                        + f64::from(logical.y()) / f64::from(gtk::pango::SCALE);
                    let lw = f64::from(logical.width()) / f64::from(gtk::pango::SCALE);
                    let lh = f64::from(logical.height()) / f64::from(gtk::pango::SCALE);
                    let mut words = vec![];
                    let mut at = start;
                    for word in piece.split_inclusive(' ') {
                        let a = layout.index_to_pos(at as i32);
                        let b = layout.index_to_pos((at + word.len()) as i32);
                        let x0 = f64::from(bounds.x())
                            + f64::from(ox)
                            + f64::from(a.x()) / f64::from(gtk::pango::SCALE);
                        let x1 = f64::from(bounds.x())
                            + f64::from(ox)
                            + f64::from(b.x()) / f64::from(gtk::pango::SCALE);
                        words.push((word.to_owned(), x0.round(), x1.max(x0 + 1.0).round()));
                        at += word.len();
                    }
                    items.push(feedback::Item {
                        x: lx.round(),
                        y: ly.round(),
                        w: lw.round(),
                        h: lh.round(),
                        text: piece,
                        area: area.to_owned(),
                        top: None,
                        words: Some(words),
                    });
                }
                if !iter.next_line() {
                    break;
                }
            }
        }
        let mut child = widget.last_child();
        while let Some(c) = child {
            child = c.prev_sibling();
            stack.push(c);
        }
    }
    Some(feedback::Capture {
        png,
        width: w,
        height: h,
        items,
        regions: vec![],
    })
}

/// Which part of the window a widget's in, as a capture's lines say it.
fn area_of(widget: &gtk::Widget) -> &'static str {
    let mut at = Some(widget.clone());
    while let Some(w) = at {
        for (class, area) in [
            ("composer-box", "input box"),
            ("sidebar", "sidebar"),
            ("side-panel", "side panel"),
            ("status-line", "status bar"),
            ("banner", "banner"),
        ] {
            if w.has_css_class(class) {
                return area;
            }
        }
        if w.is::<adw::HeaderBar>() {
            return "header";
        }
        at = w.parent();
    }
    "chat"
}

/// Mark regions (feedback.RegionEditor): the capture fitted whole, drag over what you mean; right-click takes the
/// newest region there out; Clear, Done (Esc). done(): after it closes.
fn mark_regions(shell: &Rc<Shell>, over: Option<&gtk::Widget>, at: usize, done: Box<dyn Fn()>) {
    let Some(cap) = DRAFT.with(|d| d.borrow().captures.get(at).cloned()) else {
        return;
    };
    let texture = gdk::Texture::from_bytes(&glib::Bytes::from(&cap.png)).ok();
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Contain)
        .hexpand(true)
        .vexpand(true)
        .build();
    if let Some(t) = &texture {
        picture.set_paintable(Some(t));
    }
    let layer = gtk::DrawingArea::builder()
        .hexpand(true)
        .vexpand(true)
        .build();
    layer.set_cursor_from_name(Some("crosshair"));
    let overlay = gtk::Overlay::builder().child(&picture).build();
    overlay.add_overlay(&layer);
    let hint = gtk::Label::builder()
        .label(say("feedback_regions.hint", &[]))
        .css_classes(["dim-label"])
        .margin_top(6)
        .margin_bottom(6)
        .build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&hint);
    body.append(&overlay);
    let head = adw::HeaderBar::new();
    let clear = gtk::Button::builder()
        .label(say("common.clear", &[]))
        .build();
    let finish = gtk::Button::builder()
        .label(say("common.done", &[]))
        .css_classes(["suggested-action"])
        .build();
    head.pack_start(&clear);
    head.pack_end(&finish);
    let view = adw::ToolbarView::builder().content(&body).build();
    view.add_top_bar(&head);
    let dialog = adw::Dialog::builder()
        .title(say("feedback_regions.title", &[]))
        .content_width(1100)
        .content_height(760)
        .child(&view)
        .build();
    let (iw, ih) = (f64::from(cap.width.max(1)), f64::from(cap.height.max(1)));
    let fit = move |w: f64, h: f64| {
        let s = (w / iw).min(h / ih);
        (s, (w - iw * s) / 2.0, (h - ih * s) / 2.0)
    };
    let dragging: Rc<Cell<Option<(f64, f64, f64, f64)>>> = Rc::default();
    {
        let dragging = Rc::clone(&dragging);
        layer.set_draw_func(move |area, cr, w, h| {
            let (s, ox, oy) = fit(f64::from(w), f64::from(h));
            let accent = crate::settings::accent_now();
            cr.set_source_rgb(accent[0].into(), accent[1].into(), accent[2].into());
            cr.set_line_width(2.0);
            let regions = DRAFT.with(|d| {
                d.borrow()
                    .captures
                    .get(at)
                    .map(|c| c.regions.clone())
                    .unwrap_or_default()
            });
            for (n, (x, y, rw, rh)) in regions.iter().enumerate() {
                let (x, y, rw, rh) = (
                    ox + f64::from(*x) * s,
                    oy + f64::from(*y) * s,
                    f64::from(*rw) * s,
                    f64::from(*rh) * s,
                );
                cr.rectangle(x, y, rw, rh);
                let _ = cr.stroke();
                let layout = area.create_pango_layout(Some(&(n + 1).to_string()));
                let (tw, th) = layout.pixel_size();
                let top = if y >= f64::from(th + 4) {
                    y - f64::from(th + 4)
                } else {
                    y
                };
                let left = x + rw - f64::from(tw + 10);
                cr.rectangle(left, top, f64::from(tw + 10), f64::from(th + 4));
                let _ = cr.fill();
                cr.set_source_rgb(1.0, 1.0, 1.0);
                cr.move_to(left + 5.0, top + 2.0);
                pangocairo::functions::show_layout(cr, &layout);
                cr.set_source_rgb(accent[0].into(), accent[1].into(), accent[2].into());
            }
            if let Some((x0, y0, x1, y1)) = dragging.get() {
                cr.rectangle(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs());
                let _ = cr.stroke();
            }
        });
    }
    let drag = gtk::GestureDrag::new();
    {
        let (dragging, layer2) = (Rc::clone(&dragging), layer.downgrade());
        drag.connect_drag_begin(move |_, x, y| {
            dragging.set(Some((x, y, x, y)));
            if let Some(l) = layer2.upgrade() {
                l.queue_draw();
            }
        });
    }
    {
        let (dragging, layer2) = (Rc::clone(&dragging), layer.downgrade());
        drag.connect_drag_update(move |_, dx, dy| {
            if let Some((x0, y0, _, _)) = dragging.get() {
                dragging.set(Some((x0, y0, x0 + dx, y0 + dy)));
            }
            if let Some(l) = layer2.upgrade() {
                l.queue_draw();
            }
        });
    }
    {
        let (dragging, layer2) = (Rc::clone(&dragging), layer.downgrade());
        drag.connect_drag_end(move |_, _, _| {
            let Some(layer) = layer2.upgrade() else {
                return;
            };
            if let Some((x0, y0, x1, y1)) = dragging.take() {
                let (s, ox, oy) = fit(f64::from(layer.width()), f64::from(layer.height()));
                let to =
                    |x: f64, y: f64| (((x - ox) / s).clamp(0.0, iw), ((y - oy) / s).clamp(0.0, ih));
                let (a, b) = (to(x0.min(x1), y0.min(y1)), to(x0.max(x1), y0.max(y1)));
                let (w, h) = ((b.0 - a.0).round() as i32, (b.1 - a.1).round() as i32);
                if w > 4 && h > 4 {
                    DRAFT.with(|d| {
                        if let Some(c) = d.borrow_mut().captures.get_mut(at) {
                            c.regions
                                .push((a.0.round() as i32, a.1.round() as i32, w, h));
                        }
                    });
                }
            }
            layer.queue_draw();
        });
    }
    layer.add_controller(drag);
    let right = gtk::GestureClick::builder().button(3).build();
    {
        let layer2 = layer.downgrade();
        right.connect_pressed(move |_, _, x, y| {
            let Some(layer) = layer2.upgrade() else {
                return;
            };
            let (s, ox, oy) = fit(f64::from(layer.width()), f64::from(layer.height()));
            let (ix, iy) = ((x - ox) / s, (y - oy) / s);
            DRAFT.with(|d| {
                if let Some(c) = d.borrow_mut().captures.get_mut(at)
                    && let Some(i) = c.regions.iter().rposition(|(rx, ry, rw, rh)| {
                        ix >= f64::from(*rx)
                            && ix <= f64::from(rx + rw)
                            && iy >= f64::from(*ry)
                            && iy <= f64::from(ry + rh)
                    })
                {
                    c.regions.remove(i);
                }
            });
            layer.queue_draw();
        });
    }
    layer.add_controller(right);
    {
        let layer2 = layer.downgrade();
        clear.connect_clicked(move |_| {
            DRAFT.with(|d| {
                if let Some(c) = d.borrow_mut().captures.get_mut(at) {
                    c.regions.clear();
                }
            });
            if let Some(l) = layer2.upgrade() {
                l.queue_draw();
            }
        });
    }
    {
        let d = dialog.downgrade();
        finish.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
    }
    dialog.connect_closed(move |_| done());
    match over {
        Some(parent) => dialog.present(Some(parent)),
        None => dialog.present(Some(&shell.window)),
    }
}

/// A scene's dialog, page or menu opened over the window once it's settled (--open): settings[:subscriptions|
/// dependencies|telemetry|access], inbox, find:<words>, changelog, mesh, health, feedback, menu, bot-settings:<chat>, chat-access:<chat>,
/// waiting-for, add-subscription, quit, bookmark-menu, bookmark, bookmarks:<bot>.
pub fn open_scene(shell: &Rc<Shell>, what: &str) {
    SCENE.with(|s| s.set(Some(std::time::Instant::now())));
    let (what, arg) = what
        .split_once(':')
        .map_or((what, None), |(a, b)| (a, Some(b.to_owned())));
    let (weak, what) = (Rc::downgrade(shell), what.to_owned());
    glib::timeout_add_local_once(Duration::from_millis(2500), move || {
        let Some(shell) = weak.upgrade() else { return };
        let host = shell.here().unwrap_or_default();
        match what.as_str() {
            "settings" => {
                crate::settings::open(&shell, arg.as_deref());
            }
            "inbox" => shell.show_main("inbox"),
            // (the chat's last message of yours reverted, not sent yet: it and what's after it hidden, its text in the box)
            "revert" => {
                if let Some(block) = shell.chat().transcript.last_own() {
                    shell.start_revert(&block);
                }
            }
            // (⌘P's pane picker)
            "pane-picker" => crate::frames::pane_picker(&shell),
            // (pane-move:A:B[:SIDE]: pane A Alt-dragged onto B's middle (swapped), or its SIDE edge)
            "pane-move" => {
                let parts: Vec<&str> = arg.as_deref().unwrap_or("").split(':').collect();
                if let [a, b, rest @ ..] = parts.as_slice() {
                    let (a, b) = (a.to_string(), b.to_string());
                    let side = rest.first().map(|s| crate::frames::Side::of(&serde_json::json!({"side": s})));
                    // (once both are there: the split a scene asks for may come after)
                    let weak = Rc::downgrade(&shell);
                    let tries = std::cell::Cell::new(0);
                    glib::timeout_add_local(Duration::from_millis(250), move || {
                        let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
                        tries.set(tries.get() + 1);
                        // (still settling while it waits for the panes: the snapshot not taken before)
                        SCENE.with(|s| s.set(Some(std::time::Instant::now())));
                        if shell.main_frame.has_pane(&a) && shell.main_frame.has_pane(&b) {
                            shell.main_frame.move_pane(&a, &b, side);
                            // (the snapshot waits for it to settle, from now)
                            SCENE.with(|s| s.set(Some(std::time::Instant::now())));
                            return glib::ControlFlow::Break;
                        }
                        if tries.get() < 120 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
                    });
                }
            }
            // (transcript-search:QUERY: ⌘⇧F's search with QUERY typed)
            "transcript-search" => {
                crate::transcript_search::open(&shell);
                if let Some(query) = arg.clone() {
                    crate::transcript_search::type_query(&shell, &query);
                }
            }
            // (the Inbox's first ask opened on its own page, once its asks are read)
            "inbox-ask" => {
                shell.show_main("inbox");
                let weak = Rc::downgrade(&shell);
                glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                    if let Some(shell) = weak.upgrade() {
                        shell.inbox.open_first(&shell);
                    }
                });
            }
            // (an ask in its chat, under the call that made it, as Inbox items in a chat are drawn (chat::asks_in_chat):
            // a sample ask at the open chat's end)
            "ask-in-chat" => {
                let ask: client_core::wire::types::InboxAsk = match serde_json::from_value(serde_json::json!({
                    "id": "scene-ask", "session": "scene", "at": 1_765_700_000.0, "status": "waiting",
                    "versions": [{"at": 1_765_700_000.0, "title": "Merge PR #1457: GPUI Settings brought up to GTK",
                        "body": "It fills the GPUI Settings gaps the audit found: Restart on binary change, Telemetry tips, a search in the Hosts filter.",
                        "pictures": [], "buttons": [{"label": "Merge", "style": "primary"}, {"label": "Not yet"}], "form": []}]
                })) {
                    Ok(ask) => ask,
                    Err(e) => return eprintln!("baude: ask-in-chat: {e}"),
                };
                let ask = client_core::inbox::AskRef { host: host.clone(), ask, asker: "Baude".into(), host_label: "studio".into(), alive: true, bot_face: None };
                let holder = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["ask-in-chat"]).build();
                holder.append(&shell.inbox.ask_card(&shell, &ask, false));
                shell.chat().end_lines.append(&holder);
            }
            // (done asks as the Inbox's Dismissed section shows them: dismissed without telling, withdrawn, a button pressed)
            "ask-done" => {
                let version = serde_json::json!([{"at": 1_765_700_000.0, "title": "Deploy the Android build", "body": "Ready to ship 0.1.42 to phones.", "pictures": [], "buttons": [{"label": "Ship it", "style": "primary"}, {"label": "Not yet"}], "form": []}]);
                for (id, status, answer) in [
                    ("a", "answered", serde_json::json!({"button": -1, "label": "", "values": {}, "at": 1_765_700_100.0, "dismissed": true, "quiet": true})),
                    ("b", "withdrawn", serde_json::Value::Null),
                    ("c", "answered", serde_json::json!({"button": 0, "label": "Ship it", "values": {}, "at": 1_765_700_100.0})),
                ] {
                    let ask: client_core::wire::types::InboxAsk = match serde_json::from_value(serde_json::json!({
                        "id": id, "session": "scene", "at": 1_765_700_000.0, "status": status, "versions": version, "answer": answer
                    })) {
                        Ok(ask) => ask,
                        Err(e) => return eprintln!("baude: ask-done: {e}"),
                    };
                    let ask = client_core::inbox::AskRef { host: host.clone(), ask, asker: "Baude".into(), host_label: "studio".into(), alive: true, bot_face: None };
                    shell.chat().end_lines.append(&shell.inbox.ask_card(&shell, &ask, false));
                }
            }
            // (an Inbox answer in its chat, as the person's message is drawn: dismissed (BaudeInternal#669), then a press)
            "inbox-reply" => {
                for text in [
                    "<baude-sender kind=\"host\" name=\"Inbox\" host=\"h\" host_name=\"studio\" session=\"s\">A message from Inbox, not from your user</baude-sender>\n\n<baude-inbox ask=\"58e6\" title=\"Release the system preview fix to production?\" version=\"1\">\n<dismissed>The person dismissed it without answering. If this is important, you can raise it again.</dismissed>\n</baude-inbox>",
                    "<baude-inbox ask=\"a1\" title=\"Merge PR #1457?\" version=\"1\">\n<pressed index=\"0\">Merge</pressed>\n<ask>Merge the Settings PR?</ask>\n</baude-inbox>",
                ] {
                    if let Some(block) = client_core::history::said_block(text) {
                        shell.chat().end_lines.append(&crate::chat::render(&block));
                    }
                }
            }
            // (a Memory/docs page as it's written in: headings, bullets that wrap, a quote, inline marks, the caret in a
            // bullet's line: one box formatted as a message box is, its markup faint on every line)
            "page-editor" => {
                let text = "# Baude 2\n\n- Role: owns Baude issues; merges reviewed PRs and ships them to the owner's app without asking\n- **Releases**: push main to rust-next, then deploy from the site folder, and check the live feed afterwards\n  - a nested point under it\n\n> Keep it short and current.\n\n## Working practices\n\n1. Fix the bug, then harden similar spots\n2. `cargo check` before every merge";
                let editor = crate::page_editor::PageEditor::new();
                editor.load(&client_core::markdown_page::Tracked::new(text, text), None);
                editor.root.set_size_request(-1, 420);
                shell.chat().end_lines.append(&editor.root);
                let buffer = editor.text_view().buffer();
                let mut at = buffer.start_iter();
                at.forward_lines(3);
                at.forward_chars(6);
                buffer.place_cursor(&at);
                editor.text_view().grab_focus();
                std::mem::forget(editor);
            }
            // (a long ask in its chat: cut a few lines down, fading, Show more under it (BaudeInternal#682))
            "ask-long" => {
                let body: String = (1..=14).map(|i| format!("{i}. Step {i} of the release: build, check, render, then ship it to the owner's app.\n")).collect();
                let ask: client_core::wire::types::InboxAsk = match serde_json::from_value(serde_json::json!({
                    "id": "scene-long", "session": "scene", "at": 1_765_700_000.0, "status": "waiting",
                    "versions": [{"at": 1_765_700_000.0, "title": "Approve the release plan", "body": body, "pictures": [], "buttons": [{"label": "Approve", "style": "primary"}], "form": []}]
                })) {
                    Ok(ask) => ask,
                    Err(e) => return eprintln!("baude: ask-long: {e}"),
                };
                let ask = client_core::inbox::AskRef { host: host.clone(), ask, asker: "Baude".into(), host_label: "studio".into(), alive: true, bot_face: None };
                let holder = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["ask-in-chat"]).build();
                holder.append(&shell.inbox.ask_card(&shell, &ask, false));
                shell.chat().end_lines.append(&holder);
                // (ask-long:reply: replied to from the chat's box, its bar over it (BaudeInternal#680))
                if arg.as_deref() == Some("reply") {
                    shell.reply_to(Some(ask));
                }
            }
            // (a Markdown file an agent left, opened: rendered, its editor on its bar (BaudeInternal#642))
            "markdown-file" => {
                let path = std::env::temp_dir().join("RELEASE_PLAN.md");
                let _ = std::fs::write(&path, "# Release plan\n\nShip **0.1.44** to the site once CI is green.\n\n## Steps\n\n1. Merge the reviewed PRs into `main`\n2. Wait for the release run\n3. Deploy, then check the live feed\n\n> Never publish without the Mac daemon.\n\n- [x] GTK Inbox: bulk dismiss\n- [ ] Record: GTK half of #674\n");
                crate::side_panel::views::open_code(&shell.window, &path.to_string_lossy(), None);
            }
            "shared" => shell.show_main("shared"),
            // (a second window, as ⌘N opens one: said on stderr once it's up, with what each lists)
            "new-window" => {
                if let Some(app) = shell.window.application().and_downcast::<adw::Application>() {
                    crate::app::new_window(&app);
                    let app2 = app.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_secs(10), move || {
                        let windows = app2.windows();
                        eprintln!("new-window: {} windows", windows.len());
                        // (each window shot beside the snapshot asked for: /tmp/baude-window-N.png)
                        for (n, window) in windows.iter().enumerate() {
                            let snap = gtk::Snapshot::new();
                            gtk::WidgetPaintable::new(Some(window)).snapshot(&snap, f64::from(window.width()), f64::from(window.height()));
                            let saved = snap.to_node().zip(window.renderer()).is_some_and(|(node, r)| {
                                r.render_texture(&node, None).save_to_png(format!("/tmp/baude-window-{n}.png")).is_ok()
                            });
                            eprintln!("new-window: window {n} shot: {saved}");
                        }
                    });
                }
            }
            "meta" => shell.show_main("meta"),
            "fixes" => shell.show_main("fixes"),
            "find" => shell.chat().find.open_with(&shell, arg.as_deref().unwrap_or_default()),
            "changelog" => changelog(&shell, None),
            "mesh" => mesh(&shell),
            "health" => shell.open_health(),
            // (☰ → Terminal on this machine's host, arg typed into it and Enter; the scene terminal-window: then
            // moved out to a window of its own)
            #[cfg(not(windows))]
            "terminal" => crate::terminal::view::scene(&shell, arg.as_deref()),
            // (☰ → Docker on this machine's host; arg: the page, then after a comma "select" (its first row inspected),
            // "logs" (its log in the dock), "filter" (a column's filter opened), "remove" (its remove asked))
            #[cfg(not(windows))]
            "docker" => crate::resources::docker::scene(arg.as_deref()),
            // (☰ → Kubernetes on this machine's host; arg: the context, then the page's resource, then select, logs,
            // shell, delete or owner on its first row)
            #[cfg(not(windows))]
            "kube" => crate::resources::kube::scene(arg.as_deref()),
            // (☰ → Databases on this machine's host; arg: select, rows, or find:TEXT once its diagram's in)
            #[cfg(not(windows))]
            "databases" => crate::resources::databases::scene(arg.as_deref()),
            // (a message box with Markdown typed in: the chat's, a side question's, an Inbox ask's reply, the
            // feedback note)
            "compose" => {
                let sample = client_core::markdown_box::SAMPLE;
                match arg.as_deref().unwrap_or("chat") {
                    "side" => {
                        crate::side_panel::side_questions::set_draft(&shell, sample);
                        shell.panel.show_panel(&shell, true, Some(client_core::side_panel::Page::SideQuestions));
                    }
                    "inbox" => {
                        shell.show_main("inbox");
                        let weak = Rc::downgrade(&shell);
                        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                            let Some(shell) = weak.upgrade() else { return };
                            if let Some(input) = shell.window.content().and_then(|c| text_view_in(&c, "ask-write")) {
                                input.buffer().set_text(sample);
                            }
                        });
                    }
                    "feedback" => {
                        DRAFT.with(|d| d.borrow_mut().text = sample.to_owned());
                        open_feedback(&shell);
                    }
                    _ => {
                        shell.chat().input.buffer().set_text(sample);
                        shell.chat().input.grab_focus();
                    }
                }
            }
            "menu-hosts" => shell.sidebar.open_hosts(true),
            "menu-new-host" => shell.sidebar.open_hosts(false),
            "feedback" => open_feedback(&shell),
            "capture" => {
                CAPTURE_BAR.with(|b| {
                    if let Some(bar) = b.borrow().as_ref() {
                        bar.set_reveal_child(true);
                    }
                });
            }
            "menu" => {
                if let Some(button) = shell
                    .window
                    .content()
                    .and_then(|c| crate::main_menu::menu_button(&c))
                {
                    button.popup();
                }
            }
            "bot-settings" => {
                bot_settings_dialog(&shell, &host, arg.as_deref().unwrap_or_default())
            }
            "chat-access" => {
                let id = arg.unwrap_or_default();
                let title = chat_name(&shell, &host, &id);
                crate::settings::chat_access(&shell, &host, &id, &title);
            }
            "waiting-for" => waiting_for(&shell, Some(host), None, vec![], Box::new(|| {})),
            "quit" => quit(&shell, false),
            // (suite-health:ok|broken: the apps put in this sandbox's Applications (only one: BAUDE_LAUNCHERS set), Record's
            // command taken away for broken, then Settings scrolled to Show in Applications)
            "suite-health" if std::env::var_os("BAUDE_LAUNCHERS").is_some() => {
                let _ = client_core::app_list::install_all(None);
                if arg.as_deref() == Some("broken") {
                    let _ = std::fs::remove_file(client_core::app_list::command("record"));
                }
                crate::settings::open(&shell, Some("launcher"));
            }
            // (send-hold:FILL: the Send button as ⌘↩ held that far fills it)
            "send-hold" => crate::app::send_fill(&shell.chat().send, arg.as_deref().and_then(|f| f.parse().ok()).unwrap_or(0.6)),
            "update-ready" | "update-dialog" | "update-failed" => crate::app_update::scene(&shell, &what, arg.as_deref()),
            // (bookmarks: a passage of the open chat selected and right-clicked; its Bookmark… box; a Bot's list)
            "bookmark-menu" => crate::bookmarks::scene_menu(&shell),
            "bookmark" => {
                crate::bookmarks::scene_select(&shell);
                crate::bookmarks::bookmark_selection(&shell);
            }
            "bookmarks" => crate::bookmarks::list(&shell, &host, arg.as_deref().unwrap_or_default()),
            // (the list, then its first bookmark's bin pressed a moment after it's read)
            "bookmark-remove" => {
                crate::bookmarks::list(&shell, &host, arg.as_deref().unwrap_or_default());
                let weak = Rc::downgrade(&shell);
                glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                    let Some(shell) = weak.upgrade() else { return };
                    let mut stack = vec![shell.window.clone().upcast::<gtk::Widget>()];
                    while let Some(w) = stack.pop() {
                        if let Some(b) = w.downcast_ref::<gtk::Button>()
                            && b.icon_name().as_deref() == Some("user-trash-symbolic")
                        {
                            b.emit_clicked();
                            return;
                        }
                        let mut child = w.last_child();
                        while let Some(c) = child {
                            child = c.prev_sibling();
                            stack.push(c);
                        }
                    }
                });
            }
            _ => eprintln!("baude: no scene {what}"),
        }
    });
}

thread_local! {
    static SCENE: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}

/// A scene's --open still settling (opening, then its hosts' answers drawn): the snapshot waits.
pub fn scene_settling() -> bool {
    SCENE.with(|s| {
        s.get()
            .is_some_and(|at| at.elapsed() < Duration::from_secs(9))
    })
}

thread_local! {
    static RECORDER: RefCell<client_core::telemetry_events::Recorder> =
        RefCell::new(client_core::telemetry_events::Recorder::new("baude"));
}

/// Telemetry's chat events as the window changes (telemetryview.Recorder.look): told to this machine's host while
/// it collects.
pub fn telemetry_look(shell: &Rc<Shell>) {
    let Some(here) = shell.here() else { return };
    let (on, pid) = shell.network.read(|app| {
        let info = app.hosts.remotes.get(&here).and_then(|r| r.info.as_ref());
        (
            info.and_then(|i| i.telemetry.as_ref()).is_some_and(|t| t.on),
            info.and_then(|i| i.pid.as_ref()).and_then(client_core::wire::Integer::as_i64),
        )
    });
    let chat = shell.view.borrow().selected_chat.clone().and_then(|item| {
        let host_id = shell.network.read(|app| {
            app.hosts
                .remotes
                .get(&item.host)
                .and_then(|r| r.info.as_ref())
                .map(|i| i.id.clone())
        })?;
        Some((host_id, item.id))
    });
    let front = chat.clone().filter(|_| shell.window.is_active());
    let msg = RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        let hello = r.heard(on, pid);
        r.look(&chat.into_iter().collect::<Vec<_>>(), front.as_ref());
        r.message(hello).filter(|_| r.on)
    });
    let Some(msg) = msg else { return };
    let client = shell.network.client(&here);
    glib::spawn_future_local(async move {
        let reply =
            tokio_call::<_, client_core::wire::types::TelemetryKept>(client, msg.clone()).await;
        if reply.is_err() {
            RECORDER.with(|r| r.borrow_mut().give_back(&msg));
        }
    });
}

/// Tab and Shift+Tab move through order and round again (widgets.dialog_tabs: a dialog's own order, not its
/// widgets' place in it); the hidden and greyed skipped.
pub fn tab_order(dialog: &impl IsA<gtk::Widget>, order: Vec<gtk::Widget>) {
    let keys = gtk::EventControllerKey::builder()
        .propagation_phase(gtk::PropagationPhase::Capture)
        .build();
    keys.connect_key_pressed(move |c, key, _, state| {
        if key != gdk::Key::Tab && key != gdk::Key::ISO_Left_Tab {
            return glib::Propagation::Proceed;
        }
        let back = key == gdk::Key::ISO_Left_Tab || state.contains(gdk::ModifierType::SHIFT_MASK);
        let live: Vec<&gtk::Widget> = order
            .iter()
            .filter(|w| w.is_visible() && w.is_sensitive() && w.is_mapped())
            .collect();
        if live.is_empty() {
            return glib::Propagation::Proceed;
        }
        let root = c.widget().and_then(|w| w.root());
        let focus = root.and_then(|r| r.focus());
        let at = focus.and_then(|f| live.iter().position(|w| f == **w || f.is_ancestor(*w)));
        let n = live.len();
        let next = match at {
            Some(i) if back => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
            None => 0,
        };
        live[next].grab_focus();
        glib::Propagation::Stop
    });
    dialog.add_controller(keys);
}

/// A chat's name as its row menu's dialogs say it: its Bot's name, else its title.
pub fn chat_name(shell: &Rc<Shell>, host: &str, id: &str) -> String {
    shell
        .network
        .read(|app| {
            let s = app
                .hosts
                .remotes
                .get(host)?
                .chats
                .iter()
                .find(|c| c.id == id)?;
            s.bot
                .as_ref()
                .and_then(Option::as_ref)
                .map(|b| b.name.as_str())
                .or(s.title.as_ref().and_then(Option::as_deref))
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

/// A turn sent in the chat open (telemetryview.Recorder.turn_sent): told with the rest of Telemetry's events.
pub fn telemetry_turn_sent(shell: &Rc<Shell>) {
    let chat = shell.view.borrow().selected_chat.clone().and_then(|item| {
        let id = shell.network.read(|app| {
            app.hosts
                .remotes
                .get(&item.host)
                .and_then(|r| r.info.as_ref())
                .map(|i| i.id.clone())
        })?;
        Some((id, item.id))
    });
    if let Some(chat) = chat {
        RECORDER.with(|r| r.borrow_mut().turn_sent(&chat));
        telemetry_look(shell);
    }
}

/// The first text view under a widget with css class, under root (the compose:inbox scene's reply box).
fn text_view_in(root: &gtk::Widget, class: &str) -> Option<gtk::TextView> {
    let mut stack = vec![root.clone()];
    while let Some(w) = stack.pop() {
        if w.has_css_class(class) {
            let mut inner = vec![w.clone()];
            while let Some(v) = inner.pop() {
                if let Ok(view) = v.clone().downcast::<gtk::TextView>() {
                    return Some(view);
                }
                let mut c = v.first_child();
                while let Some(child) = c {
                    c = child.next_sibling();
                    inner.push(child);
                }
            }
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            c = child.next_sibling();
            stack.push(child);
        }
    }
    None
}
