//! Bookmarks (BaudeInternal#621): a passage picked out of a chat kept with a note on a Bookmarks page
//! (client_core::record::bookmarks). In a Bot's chat (a Bot, or a chat under one) a selection's right-click offers
//! Bookmark…: a box with the passage quoted and a note, saved to the Bot's page (bookmark_add). The Bot's bookmarks
//! listed (Bot Settings → Bookmarks…): each with its passage, note and where it's from; a chat's opens it, and each
//! can be taken off the page. Record offers the same Bookmark… on a chat it reads, kept in the notebook open there.

use std::rc::Rc;

use client_core::{
    copy::say,
    record::bookmarks::{Bookmark, Source, from_wire},
    state::HostItem,
};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};

use crate::{app::Shell, dialogs::toast};

thread_local! {
    /// The label last right-clicked under an area Bookmark… is offered on (its selection is what's bookmarked).
    static PICKED: glib::WeakRef<gtk::Label> = glib::WeakRef::new();
}

/// Bookmark… on the right-click menu of a selectable label under area; its item runs action (e.g. "win.bookmark"),
/// and is hidden while that's disabled. before runs as the right-click comes (to say whether it's enabled).
pub fn offer(area: &impl IsA<gtk::Widget>, action: &str, before: impl Fn() + 'static) {
    let menu = gio::Menu::new();
    let item = gio::MenuItem::new(Some(&say("bookmarks.bookmark", &[])), Some(action));
    item.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
    menu.append_item(&item);
    let click = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .propagation_phase(gtk::PropagationPhase::Capture)
        .build();
    let area_w = area.upcast_ref::<gtk::Widget>().downgrade();
    click.connect_pressed(move |_, _, x, y| {
        let Some(area) = area_w.upgrade() else { return };
        before();
        PICKED.with(|p| p.set(None));
        let mut at = area.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(widget) = at {
            if let Some(label) = widget.downcast_ref::<gtk::Label>() {
                if label.is_selectable() {
                    if label.extra_menu().is_none() {
                        label.set_extra_menu(Some(&menu));
                    }
                    PICKED.with(|p| p.set(Some(label)));
                }
                return;
            }
            at = widget.parent();
        }
    });
    area.add_controller(click);
}

/// A scene's passage (--open bookmark-menu, bookmark): the first long enough paragraph of the open chat's reply
/// selected (its first few words), made the label Bookmark… acts on, as a right-click there does.
pub(crate) fn scene_select(shell: &Shell) -> Option<gtk::Label> {
    let mut stack = vec![shell.chat().scroller.clone().upcast::<gtk::Widget>()];
    let mut found = None;
    while let Some(w) = stack.pop() {
        if let Some(label) = w.downcast_ref::<gtk::Label>()
            && label.is_selectable()
            && label.text().chars().count() > 40
            && label.ancestor(gtk::Button::static_type()).is_none()
        {
            found = Some(label.clone());
            break;
        }
        let mut kids = Vec::new();
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            kids.push(c);
        }
        stack.extend(kids.into_iter().rev());
    }
    let label = found?;
    let end = label.text().char_indices().filter(|(_, c)| c.is_whitespace()).nth(7).map_or(40, |(i, _)| label.text()[..i].chars().count());
    label.select_region(0, end as i32);
    PICKED.with(|p| p.set(Some(&label)));
    if let Some(action) = shell.window.lookup_action("bookmark").and_downcast::<gio::SimpleAction>() {
        action.set_enabled(has_keeper(shell));
    }
    Some(label)
}

/// A scene's right-click menu on that passage: Bookmark… on it as offer puts it, the label's menu popped up.
pub(crate) fn scene_menu(shell: &Shell) {
    let Some(label) = scene_select(shell) else { return };
    let menu = gio::Menu::new();
    let item = gio::MenuItem::new(Some(&say("bookmarks.bookmark", &[])), Some("win.bookmark"));
    item.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
    menu.append_item(&item);
    label.set_extra_menu(Some(&menu));
    let _ = label.activate_action("menu.popup", None);
}

/// What's selected in a label (its text as shown), if anything is.
pub fn label_selection(label: &gtk::Label) -> Option<String> {
    let (a, b) = label.selection_bounds()?;
    let (a, b) = (usize::try_from(a.min(b)).ok()?, usize::try_from(a.max(b)).ok()?);
    let text: String = label.text().chars().skip(a).take(b - a).collect();
    Some(text).filter(|t| !t.trim().is_empty())
}

/// What's selected in the label last right-clicked where Bookmark… is offered.
pub fn picked() -> Option<String> {
    PICKED.with(glib::WeakRef::upgrade).and_then(|l| label_selection(&l))
}

/// The Bookmark This Passage box over parent: the passage quoted, a note; Save hands save the note typed.
/// body: where it's kept (bookmarks.body, bookmarks.body_notebook).
pub fn ask(parent: &impl IsA<gtk::Widget>, quote: &str, body_text: &str, save: impl Fn(String) + 'static) {
    let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let passage = gtk::Label::builder()
        .label(quote.trim())
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .lines(8)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .selectable(false)
        .css_classes(["bookmark-quote", "dim-label"])
        .build();
    let note = gtk::Entry::builder()
        .placeholder_text(say("bookmarks.note_hint", &[]))
        .activates_default(true)
        .build();
    body.append(&passage);
    body.append(&note);
    let dialog = adw::AlertDialog::builder()
        .heading(say("bookmarks.heading", &[]))
        .body(body_text)
        .extra_child(&body)
        .default_response("save")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &say("common.cancel", &[]));
    dialog.add_response("save", &say("common.save", &[]));
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.connect_response(Some("save"), move |_, _| save(note.text().to_string()));
    dialog.present(Some(parent));
    // (the note's to be typed straight away)
    let entry = body.last_child();
    glib::idle_add_local_once(move || {
        if let Some(entry) = entry {
            entry.grab_focus();
        }
    });
}

/// The Bot a chat's passages are bookmarked to (itself, or the Bot it's under, on its host), and the Bot's name.
fn keeper_of(shell: &Shell, item: &HostItem) -> Option<(client_core::docs::DocsTarget, String)> {
    shell.network.read(|app| {
        let chat = app.session(item)?;
        let target = client_core::side_panel::memory::memory_of(app, item, chat)?;
        let bot = app.hosts.remotes.get(&target.host)?.chats.iter().find(|c| c.id == target.session)?;
        let name = bot
            .bot
            .clone()
            .flatten()
            .map(|b| b.name).filter(|n| !n.trim().is_empty())
            .or_else(|| bot.title.clone().flatten())
            .unwrap_or_default();
        Some((target, name))
    })
}

/// The open chat's selection (across its paragraphs, else in the label right-clicked) bookmarked to its Bot: the
/// box asked, then bookmark_add; what came of it said.
pub(crate) fn bookmark_selection(shell: &Rc<Shell>) {
    let across = crate::chat_select::main_text();
    let Some(quote) = Some(across).filter(|t| !t.trim().is_empty()).or_else(picked) else {
        toast(&shell.window, &say("bookmarks.nothing_selected", &[]));
        return;
    };
    let Some(item) = shell.view.borrow().selected_chat.clone() else { return };
    // (offered only in a Bot's chat: the action's disabled elsewhere)
    let Some((keeper, name)) = keeper_of(shell, &item) else { return };
    let title = shell
        .current_chat()
        .and_then(|c| c.title.flatten())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| item.id.clone());
    let source = Source::chat(&title, &item.id);
    let weak = Rc::downgrade(shell);
    let said_name = name.clone();
    let body = say("bookmarks.body", &[("bot", name.into())]);
    ask(&shell.window, &quote.clone(), &body, move |note| {
        let Some(shell) = weak.upgrade() else { return };
        let client = shell.network.client(&keeper.host);
        let (quote, source, bot, name, window) =
            (quote.clone(), source.clone(), keeper.session.clone(), said_name.clone(), shell.window.clone());
        glib::spawn_future_local(async move {
            let done = match client {
                Some(client) => tokio::spawn(async move { client.bookmark_add(&bot, &quote, &note, Some(&source)).await })
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.map(|_| ()).map_err(|e| e.to_string())),
                None => Err(say("bookmarks.chat_gone", &[])),
            };
            let said = match done {
                Ok(()) => say("bookmarks.added", &[("bot", name.into())]),
                Err(why) => say("bookmarks.failed", &[("why", why.into())]),
            };
            toast(&window, &said);
        });
    });
}

/// The Bot's bookmarks (host, bot), newest first, in a window of their own over the main one.
pub(crate) fn list(shell: &Rc<Shell>, host: &str, bot: &str) {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .valign(gtk::Align::Start)
        .build();
    let empty = adw::StatusPage::builder()
        .icon_name("user-bookmarks-symbolic")
        .description(say("bookmarks.none", &[]))
        .vexpand(true)
        .visible(false)
        .build();
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_top(12)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();
    column.append(&list);
    column.append(&empty);
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&adw::Clamp::builder().maximum_size(640).tightening_threshold(640).child(&column).build())
        .build();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&scroller));
    let view = adw::ToolbarView::builder().content(&toasts).build();
    view.add_top_bar(&adw::HeaderBar::new());
    let dialog = adw::Dialog::builder()
        .title(say("bookmarks.list", &[]))
        .content_width(560)
        .content_height(560)
        .child(&view)
        .build();
    let lister = Rc::new(Lister {
        shell: Rc::downgrade(shell),
        host: host.to_owned(),
        bot: bot.to_owned(),
        list,
        empty,
        toasts,
        dialog: dialog.downgrade(),
    });
    lister.load();
    // (kept as long as its window is: what's asked of the host answered into it)
    let kept = Rc::clone(&lister);
    dialog.connect_closed(move |_| {
        let _ = &kept;
    });
    dialog.present(Some(&shell.window));
}

struct Lister {
    shell: std::rc::Weak<Shell>,
    host: String,
    bot: String,
    list: gtk::ListBox,
    empty: adw::StatusPage,
    toasts: adw::ToastOverlay,
    dialog: glib::WeakRef<adw::Dialog>,
}

impl Lister {
    fn client(&self) -> Option<client_core::connection::Client> {
        self.shell.upgrade()?.network.client(&self.host)
    }

    fn say(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::new(&glib::markup_escape_text(text)));
    }

    /// The Bot's bookmarks asked for and listed.
    fn load(self: &Rc<Self>) {
        let (client, bot, me) = (self.client(), self.bot.clone(), Rc::downgrade(self));
        glib::spawn_future_local(async move {
            let got = match client {
                Some(client) => tokio::spawn(async move { client.bookmarks(&bot).await })
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.map_err(|e| e.to_string())),
                None => Err(say("bookmarks.chat_gone", &[])),
            };
            let Some(me) = me.upgrade() else { return };
            match got {
                Ok(reply) => me.draw(&reply.bookmarks.iter().map(from_wire).collect::<Vec<_>>()),
                Err(why) => {
                    me.draw(&[]);
                    me.empty.set_description(Some(&say("bookmarks.read_failed", &[("why", why.into())])));
                }
            }
        });
    }

    fn draw(self: &Rc<Self>, kept: &[Bookmark]) {
        self.list.remove_all();
        self.empty.set_description(Some(&say("bookmarks.none", &[])));
        self.empty.set_visible(kept.is_empty());
        self.list.set_visible(!kept.is_empty());
        for bookmark in kept {
            self.list.append(&self.row(bookmark));
        }
    }

    /// A bookmark's row: its title, the passage, the note, where it's from and when; a chat's opens it.
    fn row(self: &Rc<Self>, bookmark: &Bookmark) -> gtk::ListBoxRow {
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .hexpand(true)
            .build();
        let line = |label: &str, classes: &[&str], lines: i32| {
            let l = gtk::Label::builder()
                .label(label)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .lines(lines)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(classes.iter().map(|c| c.to_string()).collect::<Vec<_>>())
                .build();
            text.append(&l);
        };
        // (the title only where it says more than the passage's or note's first words, which it's made of)
        let made_of = |text: &str| {
            let words = |t: &str| t.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
            let title = words(bookmark.title.trim_end_matches('…'));
            !title.is_empty() && words(text).starts_with(&title[..title.len() - 1])
        };
        if !made_of(&bookmark.quote) && !made_of(&bookmark.note) {
            line(&bookmark.title, &["heading"], 2);
        }
        if !bookmark.quote.is_empty() {
            line(&bookmark.quote, &["bookmark-quote"], 6);
        }
        if !bookmark.note.is_empty() {
            line(&bookmark.note, &["dim-label"], 6);
        }
        let label = bookmark.source.as_ref().map(|s| s.label.trim()).filter(|l| !l.is_empty());
        let from = match (label, bookmark.at.is_empty()) {
            (Some(source), false) => say("bookmarks.from_at", &[("source", source.to_owned().into()), ("at", bookmark.at.clone().into())]),
            (Some(source), true) => say("bookmarks.from", &[("source", source.to_owned().into())]),
            (None, false) => bookmark.at.clone(),
            (None, true) => String::new(),
        };
        if !from.is_empty() {
            line(&from, &["caption", "dim-label"], 1);
        }
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text(say("common.remove", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let body = gtk::Box::builder()
            .spacing(12)
            .margin_top(10)
            .margin_bottom(10)
            .margin_start(12)
            .margin_end(6)
            .build();
        body.append(&text);
        body.append(&remove);
        let chat = bookmark.source.as_ref().and_then(Source::session).map(str::to_owned);
        let row = gtk::ListBoxRow::builder().child(&body).activatable(chat.is_some()).build();
        if chat.is_some() {
            row.set_tooltip_text(Some(&say("bookmarks.open_chat", &[])));
        }
        let me = Rc::downgrade(self);
        row.connect_activate(move |_| {
            if let (Some(me), Some(chat)) = (me.upgrade(), chat.as_deref()) {
                me.open(chat);
            }
        });
        let (me, bookmark) = (Rc::downgrade(self), bookmark.clone());
        remove.connect_clicked(move |b| {
            if let Some(me) = me.upgrade() {
                b.set_sensitive(false);
                me.remove(&bookmark);
            }
        });
        row
    }

    /// The chat a bookmark's from opened in the main window (on whichever host lists it, the Bot's first).
    fn open(&self, chat: &str) {
        let Some(shell) = self.shell.upgrade() else { return };
        if !open_chat(&shell, chat, Some(&self.host)) {
            self.say(&say("bookmarks.chat_gone", &[]));
            return;
        }
        if let Some(dialog) = self.dialog.upgrade() {
            dialog.close();
        }
    }

    /// A bookmark taken off the Bot's page (bookmark_remove), and the list again.
    fn remove(self: &Rc<Self>, bookmark: &Bookmark) {
        let (client, bot, bookmark, me) = (self.client(), self.bot.clone(), bookmark.clone(), Rc::downgrade(self));
        glib::spawn_future_local(async move {
            let done = match client {
                Some(client) => tokio::spawn(async move { client.bookmark_remove(&bot, &bookmark).await })
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.map_err(|e| e.to_string())),
                None => Err(say("bookmarks.chat_gone", &[])),
            };
            let Some(me) = me.upgrade() else { return };
            me.say(&match done {
                Ok(true) => say("bookmarks.removed", &[]),
                Ok(false) => say("bookmarks.gone", &[]),
                Err(why) => say("bookmarks.remove_failed", &[("why", why.into())]),
            });
            me.load();
        });
    }
}

/// A chat opened in the main window by its session alone (a bookmark's source), on whichever host lists it (first
/// prefer); false if none does.
pub(crate) fn open_chat(shell: &Rc<Shell>, chat: &str, prefer: Option<&str>) -> bool {
    let host = shell.network.read(|app| {
        let lists = |host: &str| app.hosts.remotes.get(host).is_some_and(|r| r.chats.iter().any(|c| c.id == chat));
        if let Some(host) = prefer.filter(|h| lists(h)) {
            return Some(host.to_owned());
        }
        app.hosts.remotes.keys().find(|h| lists(h)).cloned()
    });
    let Some(host) = host else { return false };
    shell.show_main("chat");
    shell.open(HostItem { host, id: chat.to_owned() });
    true
}

/// A link's chat, if it's a bookmark source's (chat:SESSION).
pub(crate) fn chat_link(uri: &str) -> Option<String> {
    Source { label: String::new(), link: Some(uri.trim().to_owned()) }.session().map(str::to_owned)
}

/// The open chat's Bot (on its host), if it's one of a Bot's chats: whose bookmarks Bookmark… keeps.
pub(crate) fn has_keeper(shell: &Shell) -> bool {
    shell.view.borrow().selected_chat.as_ref().is_some_and(|item| keeper_of(shell, item).is_some())
}

/// The bookmarks list's button for a Bot's settings (host, bot).
pub(crate) fn list_button(shell: &Rc<Shell>, host: &str, bot: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .label(say("bookmarks.open_list", &[]))
        .halign(gtk::Align::Center)
        .can_focus(false)
        .build();
    let (weak, host, bot) = (Rc::downgrade(shell), host.to_owned(), bot.to_owned());
    button.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            list(&shell, &host, &bot);
        }
    });
    button
}
