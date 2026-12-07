//! Record's dialogs: its small questions as libadwaita alerts (Enter takes the default, Escape cancels), Open a
//! Chat…, Export, and Settings.

use std::{path::PathBuf, rc::Rc};

use adw::prelude::*;
use client_core::{
    copy::say,
    record::{
        backup_zip, book,
        export::{export_zip, size_text, zip_sizes},
        pages::file_part,
        short_dir,
        store::{MARKUP_MODES, Notebook},
        time_ago,
        transcripts::recent_sessions,
    },
};
use gtk::{gio, glib};
use gtk4 as gtk;
use libadwaita as adw;

use super::Win;

/// work run on a thread of its own, then done with what it made, on the main loop.
pub fn off_main<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    glib::spawn_future_local(async move {
        if let Ok(got) = rx.await {
            done(got);
        }
    });
}

/// A name asked for: heading, body, the text it starts with, what the default button says.
pub fn ask_text(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    text: &str,
    doing: &str,
    done: impl Fn(String) + 'static,
) {
    let d = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .close_response("cancel")
        .build();
    let entry = gtk::Entry::builder()
        .text(text)
        .activates_default(true)
        .hexpand(true)
        .build();
    d.set_extra_child(Some(&entry));
    d.add_response("cancel", &say("common.cancel", &[]));
    d.add_response("ok", doing);
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    let e = entry.clone();
    d.connect_response(None, move |_, r| {
        if r == "ok" {
            done(e.text().to_string());
        }
    });
    d.present(Some(parent));
    entry.grab_focus();
}

/// Something that can't be undone, asked first (Cancel the default).
pub fn ask_sure(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    doing: &str,
    done: impl Fn() + 'static,
) {
    let d = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .default_response("cancel")
        .close_response("cancel")
        .build();
    d.add_response("cancel", &say("common.cancel", &[]));
    d.add_response("delete", doing);
    d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    d.connect_response(None, move |_, r| {
        if r == "delete" {
            done();
        }
    });
    d.present(Some(parent));
}

/// Open a Chat…: the last 80 Claude Code chats on this machine, newest used first, filtered as "Search chats" is
/// typed in; the one clicked read in a tab.
pub fn choose_chat(parent: &impl IsA<gtk::Widget>, picked: impl Fn(PathBuf) + 'static) {
    let d = adw::Dialog::builder()
        .title("Open a chat")
        .content_width(560)
        .content_height(620)
        .build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(12)
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search chats")
        .build();
    column.append(&search);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .valign(gtk::Align::Start)
        .css_classes(["boxed-list"])
        .build();
    let stack = gtk::Stack::new();
    stack.add_named(&adw::Spinner::new(), Some("loading"));
    stack.add_named(
        &gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .build(),
        Some("list"),
    );
    column.append(&stack);
    tv.set_content(Some(&column));
    d.set_child(Some(&tv));
    let sessions: Rc<std::cell::RefCell<Vec<client_core::record::transcripts::Recent>>> =
        Rc::default();
    let fill = {
        let (list, search, sessions) = (list.clone(), search.clone(), Rc::clone(&sessions));
        Rc::new(move || {
            while let Some(row) = list.row_at_index(0) {
                list.remove(&row);
            }
            let q = search.text().to_lowercase();
            let q = q.trim();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let mut n = 0;
            for (i, s) in sessions.borrow().iter().enumerate() {
                if !q.is_empty()
                    && !s.title.to_lowercase().contains(q)
                    && !s.cwd.to_lowercase().contains(q)
                {
                    continue;
                }
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&s.title))
                    .subtitle(glib::markup_escape_text(&format!(
                        "{} · {}",
                        short_dir(&s.cwd),
                        time_ago(s.used)
                    )))
                    .activatable(true)
                    .name(i.to_string())
                    .build();
                if now - s.mtime < 180.0 {
                    row.add_suffix(
                        &gtk::Label::builder()
                            .label("live")
                            .css_classes(["success", "caption-heading"])
                            .build(),
                    );
                }
                list.append(&row);
                n += 1;
            }
            list.set_visible(n > 0);
        })
    };
    let f = Rc::clone(&fill);
    search.connect_search_changed(move |_| f());
    let (dd, s) = (d.clone(), Rc::clone(&sessions));
    list.connect_row_activated(move |_, row| {
        let path = row
            .widget_name()
            .parse::<usize>()
            .ok()
            .and_then(|i| s.borrow().get(i).map(|r| r.path.clone()));
        if let Some(path) = path {
            picked(path);
            dd.close();
        }
    });
    let (stack2, f) = (stack.clone(), Rc::clone(&fill));
    off_main(
        move || recent_sessions(80),
        move |got| {
            *sessions.borrow_mut() = got;
            f();
            stack2.set_visible_child_name("list");
        },
    );
    d.present(Some(parent));
}

/// Export: whether the chats go too, then where the zip goes; written off the main loop, whole or not at all.
pub fn ask_export(win: &Rc<Win>, notebooks: Vec<Notebook>, name: &str) {
    let d = adw::AlertDialog::builder()
        .heading(format!("Export {name}"))
        .close_response("cancel")
        .build();
    let extras = gtk::CheckButton::builder()
        .label("Include glossary and chats")
        .tooltip_text("What's shown of the chats named in its notes")
        .build();
    d.set_extra_child(Some(&extras));
    d.add_response("cancel", &say("common.cancel", &[]));
    d.add_response("ok", "Export…");
    d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("ok"));
    let weak = Rc::downgrade(win);
    let name = name.to_string();
    d.connect_response(None, move |_, r| {
        if r != "ok" {
            return;
        }
        let Some(win) = weak.upgrade() else { return };
        let (notebooks, with) = (notebooks.clone(), extras.is_active());
        let weak = Rc::downgrade(&win);
        gtk::FileDialog::builder()
            .title("Export")
            .modal(true)
            .initial_name(format!("{}.zip", file_part(&name)))
            .build()
            .save(Some(&win.window), None::<&gio::Cancellable>, move |got| {
                let Some(path) = got.ok().and_then(|f| f.path()) else {
                    return;
                };
                let Some(win) = weak.upgrade() else { return };
                if let Some(open) = win.window.visible_dialog() {
                    open.close();
                }
                let shown = path.display().to_string();
                let weak = Rc::downgrade(&win);
                off_main(
                    move || export_zip(&path, &notebooks, with).map_err(|e| e.to_string()),
                    move |r| {
                        if let Some(win) = weak.upgrade() {
                            win.toast(
                                &match r {
                                    Ok(()) => format!("Exported to {shown}"),
                                    Err(e) => format!("Couldn't export: {e}"),
                                },
                                4,
                            );
                        }
                    },
                );
            });
    });
    d.present(Some(&win.window));
}

/// "Version {commit}" and when it was made, from the checkout Record runs from.
fn version() -> (String, String) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["log", "-1", "--format=%h%x09%cd", "--date=format:%-d %b %Y"])
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let (commit, date) = text.split_once('\t').unwrap_or((&text, ""));
            (format!("Version {commit}"), date.to_string())
        }
        _ => ("Version unknown".into(), "Not a git checkout".into()),
    }
}

/// ☰ → Settings… (Ctrl/⌘+,): Record's own rows (what its window does), each taken at once and kept.
pub fn settings(win: &Rc<Win>) {
    let d = adw::PreferencesDialog::builder()
        .title(say("window.settings_title", &[]))
        .content_width(820)
        .build();
    let page = adw::PreferencesPage::builder()
        .title(say("subscriptions.general", &[]))
        .icon_name("emblem-system-symbolic")
        .build();
    let group = adw::PreferencesGroup::new();
    let wide = adw::SwitchRow::builder()
        .title(say("meta_settings.full_width", &[]))
        .active(win.store.borrow().full_width)
        .build();
    let weak = Rc::downgrade(win);
    wide.connect_active_notify(move |row| {
        if let Some(win) = weak.upgrade() {
            win.set_full_width(row.is_active());
        }
    });
    group.add(&wide);
    let modes = gtk::StringList::new(
        &MARKUP_MODES
            .iter()
            .map(|(_, said)| *said)
            .collect::<Vec<_>>(),
    );
    let markup = adw::ComboRow::builder()
        .title("Markup visibility")
        .model(&modes)
        .build();
    let at = MARKUP_MODES
        .iter()
        .position(|(k, _)| *k == win.store.borrow().markup)
        .unwrap_or(0);
    markup.set_selected(at as u32);
    let weak = Rc::downgrade(win);
    markup.connect_selected_notify(move |row| {
        if let (Some(win), Some((key, _))) =
            (weak.upgrade(), MARKUP_MODES.get(row.selected() as usize))
        {
            win.set_markup(key);
        }
    });
    group.add(&markup);
    let (said, when) = version();
    group.add(&adw::ActionRow::builder().title(said).subtitle(when).build());
    let backup = adw::SwitchRow::builder()
        .title("Include glossary and chats in backup")
        .subtitle(short_dir(&backup_zip().to_string_lossy()))
        .active(win.store.borrow().backup_all)
        .build();
    let weak = Rc::downgrade(win);
    backup.connect_active_notify(move |row| {
        if let Some(win) = weak.upgrade() {
            win.store.borrow_mut().backup_all = row.is_active();
            win.save_now();
        }
    });
    group.add(&backup);
    page.add(&group);
    let exports = adw::PreferencesGroup::new();
    let mut wanted: Vec<(String, &str, Vec<Notebook>)> = Vec::new();
    if let Some(n) = win.with_current(|n| n.clone()) {
        wanted.push((format!("Export {}…", book(false)), "win.export", vec![n]));
    }
    wanted.push((
        format!("Export All {}…", book(true)),
        "win.exportall",
        win.store.borrow().notebooks.clone(),
    ));
    for (title, action, notebooks) in wanted {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle("Working out size…")
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let weak = Rc::downgrade(win);
        row.connect_activated(move |_| {
            if let Some(win) = weak.upgrade() {
                let _ = gtk::prelude::WidgetExt::activate_action(&win.window, action, None);
            }
        });
        exports.add(&row);
        let r = row.clone();
        off_main(
            move || zip_sizes(&notebooks),
            move |(alone, whole)| {
                r.set_subtitle(&match whole {
                    Some(whole) => format!(
                        "{}, or {} with glossary and chats",
                        size_text(alone),
                        size_text(whole)
                    ),
                    None => format!("{}; with glossary and chats, not known", size_text(alone)),
                });
            },
        );
    }
    page.add(&exports);
    d.add(&page);
    d.present(Some(&win.window));
}
