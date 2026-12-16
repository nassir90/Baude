//! A chat's file links opened (BaudeInternal#695, client_core::html_links): a click on an HTML page on this machine
//! opens it in the person's browser; one on another host is served here through it and opened in Emission; any
//! other file as before (views::open_code). A right-click on a file link: Copy Path, Open in Your Browser, Open in
//! Internal Browser.

use std::{path::PathBuf, rc::Rc};

use client_core::{copy::say, html_links};
use gtk::{gdk, gio, glib, prelude::*};
use gtk4 as gtk;

/// A file a link names: on this machine, or on a host (with the chat whose transcript links it).
#[derive(Clone, Debug)]
enum Linked {
    Here { path: PathBuf, line: Option<u32> },
    Remote { host: String, session: String, path: PathBuf },
}

impl Linked {
    fn of(uri: &str) -> Option<Self> {
        if let Some((host, session, path)) = html_links::parse_remote_href(uri) {
            return Some(Self::Remote { host, session, path });
        }
        client_core::links::parse_href(uri).map(|(path, line)| Self::Here { path, line })
    }

    fn path(&self) -> &PathBuf {
        match self {
            Self::Here { path, .. } | Self::Remote { path, .. } => path,
        }
    }
}

/// Where a page's opened.
#[derive(Clone, Copy)]
enum In {
    Yours,
    Internal,
}

/// A link's click: true if it was a file's, opened (an HTML page as a page, anything else as before).
pub fn activate(widget: &impl IsA<gtk::Widget>, uri: &str) -> bool {
    match Linked::of(uri) {
        Some(Linked::Here { path, line }) if line.is_none() && html_links::is_html(&path) => {
            html_links::open_in_browser(&html_links::file_url(&path));
            true
        }
        Some(Linked::Here { path, line }) => {
            crate::side_panel::views::open_code(widget, &path.to_string_lossy(), line.map(i64::from));
            true
        }
        Some(linked @ Linked::Remote { .. }) => {
            open(&linked, In::Internal);
            true
        }
        None => false,
    }
}

/// A page opened: this machine's as its file:// URL; a host's served here through it first.
fn open(linked: &Linked, how: In) {
    let go = move |url: String| match how {
        In::Yours => {
            html_links::open_in_browser(&url);
            Ok(())
        }
        In::Internal => html_links::open_in_emission(&url),
    };
    let Some(shell) = crate::app::active_shell() else { return };
    let label = linked.clone();
    let task = match linked.clone() {
        Linked::Here { path, .. } => {
            let url = html_links::file_url(&path);
            tokio::task::spawn_blocking(move || Ok(go(url)))
        }
        Linked::Remote { host, session, path } => {
            let Some(client) = shell.network.client(&host) else {
                return shell.noted(said(&shell, &label, &say("html_links.not_connected", &[])));
            };
            tokio::spawn(async move {
                Ok(match html_links::serve(&host, client, &session, &path).await {
                    Ok(url) => tokio::task::spawn_blocking(move || go(url)).await.unwrap_or_else(|e| Err(e.to_string())),
                    Err(why) => Err(why),
                })
            })
        }
    };
    shell.finish(task, move |shell, done: Result<(), String>| {
        if let Err(why) = done {
            shell.noted(said(shell, &label, &why));
        }
    });
}

/// Why a page couldn't be opened, said (its path, its host's name).
fn said(shell: &Rc<crate::app::Shell>, linked: &Linked, why: &str) -> String {
    let host = match linked {
        Linked::Here { .. } => shell.here().unwrap_or_default(),
        Linked::Remote { host, .. } => host.clone(),
    };
    let name = shell
        .network
        .read(|app| app.hosts.remotes.get(&host).and_then(|r| r.label().map(str::to_owned)))
        .unwrap_or(host);
    say(
        "html_links.not_opened",
        &[("path", linked.path().to_string_lossy().as_ref().into()), ("host", name.as_str().into()), ("why", why.into())],
    )
}

/// A label's file links given their right-click menu: Copy Path, Open in Your Browser, Open in Internal Browser (a
/// web address's, and the rest of the label, keep GTK's own).
pub fn menu_on(label: &gtk::Label) {
    let click = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .propagation_phase(gtk::PropagationPhase::Capture)
        .build();
    let weak = label.downgrade();
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(label) = weak.upgrade() else { return };
        let Some(linked) = label.current_uri().and_then(|uri| Linked::of(&uri)) else { return };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        popup(&label, linked, x, y);
    });
    label.add_controller(click);
}

fn popup(label: &gtk::Label, linked: Linked, x: f64, y: f64) {
    let group = gio::SimpleActionGroup::new();
    let add = |name: &str, run: Box<dyn Fn()>| {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(move |_, _| run());
        group.add_action(&action);
    };
    let (l, w) = (linked.clone(), label.downgrade());
    add(
        "copy",
        Box::new(move || {
            if let Some(label) = w.upgrade() {
                label.clipboard().set_text(&l.path().to_string_lossy());
            }
        }),
    );
    let l = linked.clone();
    add("yours", Box::new(move || open(&l, In::Yours)));
    let l = linked;
    add("internal", Box::new(move || open(&l, In::Internal)));
    label.insert_action_group("link", Some(&group));
    let model = gio::Menu::new();
    model.append(Some(&say("code_view.copy_path", &[])), Some("link.copy"));
    model.append(Some(&say("html_links.open_in_your_browser", &[])), Some("link.yours"));
    model.append(Some(&say("html_links.open_in_internal_browser", &[])), Some("link.internal"));
    let popover = gtk::PopoverMenu::from_model(Some(&model));
    popover.set_has_arrow(false);
    popover.set_parent(label);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || {
            if p.parent().is_some() {
                p.unparent();
            }
        });
    });
    popover.popup();
}
