//! One ask of the Inbox (inboxview.AskView): who it's from and ⋯ (History), its Markdown with its pictures, its form as
//! setting rows, its buttons (picture buttons large, a few to a row) with Dismiss and Forward…, a model's answer to
//! confirm, and the person's words under it. Drawn in the Inbox's list as a card (AskCard: its title and when, its body
//! cut a few lines down) and in a tab of its own (AskPage: all of it, a box at the foot that writes to whoever asked).
//! What's shown is what its host says (client_core::inbox); what's done is asked of its host.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::{Rc, Weak},
};

use client_core::{
    copy::say,
    inbox::{self, AskItem, CUT, PICTURE_BUTTON, PICTURE_ROW, Proposal, Request, flat},
    pictures::{PictureKey, bot_key},
    state::HostItem,
    wire::types::{InboxAskStatus, InboxPicture, TaskField, TaskFieldType},
};
use gtk::{gio, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use serde_json::{Map, Value, json};

use crate::{
    app::Shell,
    chat,
    pictures::{self, Cut},
    widgets::*,
};

/// Now, as the clock rule reads it.
pub fn now() -> f64 {
    jiff::Timestamp::now().as_millisecond() as f64 / 1000.
}

pub fn tz() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::system()
}

pub fn clock(at: f64) -> String {
    inbox::clock_when(at, now(), &tz())
}

/// A Bot's face: its picture (its initials till it comes), shaded as the sidebar's are.
pub fn avatar(shell: &Rc<Shell>, picture: Option<PictureKey>, name: &str, size: i32) -> gtk::Widget {
    let face = adw::Avatar::builder()
        .size(size)
        .text(if name.is_empty() { "Bot" } else { name })
        .show_initials(true)
        .valign(gtk::Align::Center)
        .build();
    if let Some(key) = picture {
        pictures::want_face(shell, key, &face);
    }
    let frame = gtk::Overlay::builder()
        .child(&face)
        .valign(gtk::Align::Center)
        .css_classes(["picture-frame"])
        .build();
    frame.add_overlay(
        &gtk::Box::builder()
            .can_target(false)
            .css_classes(["picture-shade"])
            .build(),
    );
    frame.upcast()
}

/// The asking Bot's picture's key, if its host lists it with one.
fn face_key(item: &AskItem) -> Option<PictureKey> {
    bot_key(&item.bot_chat()?, item.chat.as_ref()?)
}

/// A person's Markdown words as a bubble, at the end (markdownview.message_bubble).
pub fn bubble(text: &str, class: &str, spacing: i32) -> gtk::Box {
    let bubble = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(spacing)
        .halign(gtk::Align::End)
        .css_classes([class])
        .build();
    if !text.is_empty() {
        bubble.append(&chat::markdown(text));
    }
    bubble
}

/// One of an ask's thread's messages: the person's as a bubble; the asking chat's reply (by) as a thread's message,
/// its name over its text.
fn comment_item(text: &str, by: Option<&str>, spacing: i32) -> gtk::Box {
    let Some(by) = by.filter(|b| !b.is_empty()) else {
        return bubble(text, "ask-comment", spacing);
    };
    let item = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(spacing)
        .halign(gtk::Align::Fill)
        .css_classes(["ask-reply"])
        .build();
    item.append(&gtk::Label::builder().label(by).xalign(0.).css_classes(["heading"]).build());
    item.append(&chat::markdown(text));
    item
}

/// An ask's version's Markdown, its pictures drawn by name from its host (AskMarkdown): one on a line of its own as wide
/// as the text, one alone in a table's cell there.
pub fn ask_markdown(shell: &Rc<Shell>, item: &AskItem, n: usize, text: &str) -> gtk::Box {
    let listed: BTreeMap<String, InboxPicture> = item
        .version(n)
        .pictures
        .iter()
        .map(|p| (p.name.clone(), p.clone()))
        .collect();
    let key = item.key();
    let shell = Rc::clone(shell);
    let hook = move |alt: &str, src: &str, in_cell: bool| -> Option<gtk::Widget> {
        let meta = listed.get(src)?;
        let alt = if alt.is_empty() { src } else { alt };
        let picture_key = PictureKey::Ask {
            ask: key.clone(),
            version: n,
            name: src.to_owned(),
        };
        if in_cell {
            let pic = pictures::sized(meta, 210, alt);
            pictures::want(&shell, picture_key, &pic, meta, alt);
            return Some(pic.upcast());
        }
        let (holder, pic) = pictures::wide(meta, alt);
        pictures::want(&shell, picture_key, &pic, meta, alt);
        Some(holder.upcast())
    };
    chat::markdown_with(text, Some(&hook))
}

/// A form's field as a setting row (widgets.field_row, wide_text): read, write.
struct Field {
    name: String,
    read: Box<dyn Fn() -> Value>,
    write: Box<dyn Fn(&Value)>,
}

fn value_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn field_row(field: &TaskField) -> (gtk::Widget, Field) {
    let title = inbox::field_label(field);
    let default = inbox::field_default(field);
    let name = field.name.clone();
    match field.r#type {
        TaskFieldType::Bool => {
            let check = gtk::CheckButton::builder()
                .active(default.as_bool().unwrap_or(false))
                .valign(gtk::Align::Center)
                .build();
            let row = adw::ActionRow::builder()
                .title(&title)
                .use_markup(false)
                .activatable_widget(&check)
                .build();
            row.add_prefix(&check);
            let (c1, c2) = (check.clone(), check);
            (
                row.upcast(),
                Field {
                    name,
                    read: Box::new(move || Value::Bool(c1.is_active())),
                    write: Box::new(move |v| c2.set_active(v.as_bool().unwrap_or(false))),
                },
            )
        }
        TaskFieldType::Choice => {
            let mut choices: Vec<String> = flat(&field.choices).cloned().unwrap_or_default();
            if choices.is_empty() {
                choices.push(String::new());
            }
            let strs: Vec<&str> = choices.iter().map(String::as_str).collect();
            let row = adw::ComboRow::builder()
                .title(&title)
                .use_markup(false)
                .model(&gtk::StringList::new(&strs))
                .build();
            if let Some(at) = default.as_str().and_then(|d| choices.iter().position(|c| c == d)) {
                row.set_selected(at as u32);
            }
            let (r1, r2) = (row.clone(), row.clone());
            let (k1, k2) = (choices.clone(), choices);
            (
                row.upcast(),
                Field {
                    name,
                    read: Box::new(move || {
                        Value::String(k1.get(r1.selected() as usize).cloned().unwrap_or_default())
                    }),
                    write: Box::new(move |v| {
                        if let Some(at) = v.as_str().and_then(|v| k2.iter().position(|c| c == v)) {
                            r2.set_selected(at as u32);
                        }
                    }),
                },
            )
        }
        TaskFieldType::Text => {
            let row = adw::EntryRow::builder()
                .title(&title)
                .use_markup(false)
                .text(value_text(&default))
                .build();
            let (r1, r2) = (row.clone(), row.clone());
            (
                row.upcast(),
                Field {
                    name,
                    read: Box::new(move || Value::String(r1.text().into())),
                    write: Box::new(move |v| r2.set_text(&value_text(v))),
                },
            )
        }
        TaskFieldType::Number => {
            let required = flat(&field.required).copied().unwrap_or(false);
            let entry = gtk::Entry::builder()
                .valign(gtk::Align::Center)
                .width_request(150)
                .hexpand(false)
                .input_purpose(gtk::InputPurpose::Number)
                .text(value_text(&default))
                .build();
            let row = adw::ActionRow::builder()
                .title(&title)
                .use_markup(false)
                .activatable_widget(&entry)
                .build();
            row.add_suffix(&entry);
            let mark = move |e: &gtk::Entry| {
                if inbox::number_ok(&e.text(), required) {
                    e.remove_css_class("error");
                } else {
                    e.add_css_class("error");
                }
            };
            mark(&entry);
            entry.connect_changed(mark);
            let (e1, e2) = (entry.clone(), entry);
            (
                row.upcast(),
                Field {
                    name,
                    read: Box::new(move || {
                        let text = e1.text();
                        let t = text.trim();
                        if t.is_empty() {
                            Value::Null
                        } else if let Ok(i) = t.parse::<i64>() {
                            json!(i)
                        } else if let Some(f) = t.parse::<f64>().ok().filter(|f| f.is_finite()) {
                            json!(f)
                        } else {
                            Value::String(text.into())
                        }
                    }),
                    write: Box::new(move |v| e2.set_text(&value_text(v))),
                },
            )
        }
    }
}

/// Forward…'s popover: every Bot in the mesh (its picture, its name, its host after it, narrowed as it's searched), a
/// message to go with it, Forward (inboxview.forward_popover).
fn forward_popover(view: &Rc<AskView>) -> gtk::Popover {
    let Some(shell) = view.shell.upgrade() else {
        return gtk::Popover::new();
    };
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .width_request(320)
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text(say("inbox.search_bots", &[]))
        .build();
    content.append(&search);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .css_classes(["model-list"])
        .build();
    let bots = shell.network.read(|app| inbox::forward_bots(app, ""));
    let faces = shell.network.read(|app| {
        bots.iter()
            .map(|b| app.session(&b.chat).and_then(|s| bot_key(&b.chat, s)))
            .collect::<Vec<_>>()
    });
    let rows: Rc<RefCell<Vec<(gtk::ListBoxRow, inbox::ForwardBot)>>> = Rc::default();
    for (bot, face) in bots.into_iter().zip(faces) {
        let line = gtk::Box::builder()
            .spacing(8)
            .margin_top(4)
            .margin_bottom(4)
            .margin_start(4)
            .margin_end(8)
            .build();
        line.append(&avatar(&shell, face, &bot.name, 24));
        line.append(&gtk::Label::builder().label(&bot.name).xalign(0.).hexpand(true).build());
        line.append(
            &gtk::Label::builder()
                .label(&bot.host_label)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
        let row = gtk::ListBoxRow::builder().child(&line).build();
        list.append(&row);
        rows.borrow_mut().push((row, bot));
    }
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(320)
        .build();
    content.append(&scroll);
    let narrowing = Rc::clone(&rows);
    search.connect_search_changed(move |search| {
        let words: Vec<String> = search.text().split_whitespace().map(str::to_lowercase).collect();
        for (row, bot) in narrowing.borrow().iter() {
            let hay = format!("{} {}", bot.name, bot.host_label).to_lowercase();
            row.set_visible(words.iter().all(|w| hay.contains(w)));
        }
    });
    let note = gtk::Entry::builder()
        .placeholder_text(say("inbox.forward_note_hint", &[]))
        .build();
    content.append(&note);
    let go = gtk::Button::builder()
        .label(say("browser.forward", &[]))
        .css_classes(["suggested-action"])
        .sensitive(false)
        .halign(gtk::Align::End)
        .build();
    content.append(&go);
    let go_on = go.clone();
    list.connect_row_selected(move |_, row| go_on.set_sensitive(row.is_some()));
    let popover = gtk::Popover::builder()
        .child(&content)
        .css_classes(["model-palette"])
        .build();
    let weak = Rc::downgrade(view);
    let pop = popover.downgrade();
    let forward = move || {
        let (Some(view), Some(row)) = (weak.upgrade(), list.selected_row()) else {
            return;
        };
        let Some(bot) = rows.borrow().iter().find(|(r, _)| *r == row).map(|(_, b)| b.clone()) else {
            return;
        };
        let item = view.item.borrow().clone();
        let request = bot.request(&item, &note.text());
        if let Some(pop) = pop.upgrade() {
            pop.popdown();
        }
        view.request(request.to_value(), move |shell, reply| {
            // (told there: delivered by this head, to a Bot on another host)
            if let Some(text) = reply["deliver"].as_str() {
                let input = Request::Input {
                    session: bot.chat.id.clone(),
                    text: text.to_owned(),
                };
                let (name, host) = (bot.name.clone(), bot.host_label.clone());
                shell.request(&bot.chat.host, input.to_value(), move |shell, reply| {
                    if let Some(why) = inbox::reply_error(&reply) {
                        shell.toast(&say(
                            "inbox.forward_failed",
                            &[("bot", name.into()), ("host", host.into()), ("why", why.into())],
                        ));
                    }
                });
            }
        });
    };
    let forward = Rc::new(forward);
    let f1 = Rc::clone(&forward);
    go.connect_clicked(move |_| f1());
    popover
}

/// One ask (inboxview.AskView).
pub struct AskView {
    pub root: gtk::Box,
    shell: Weak<Shell>,
    pub item: RefCell<AskItem>,
    cutting: bool,
    opened: Cell<bool>,
    shown_n: Cell<usize>,
    drawn: RefCell<Option<(usize, usize, InboxAskStatus)>>,
    /// Shown in the chat that asked: who it's from not said.
    pub no_sender: Cell<bool>,
    /// In its own tab: its versions a thread under it, not ⋯'s History.
    pub threaded: Cell<bool>,
    pub top: gtk::Box,
    face: gtk::Box,
    face_alive: Cell<Option<bool>>,
    from_line: gtk::Label,
    state: gtk::Label,
    pub more: gtk::MenuButton,
    pub route: RefCell<Option<gtk::MenuButton>>,
    pub body_box: gtk::Box,
    pub comments_box: gtk::Box,
    form_box: gtk::Box,
    proposal: gtk::Box,
    pub pictures_row: gtk::Box,
    buttons_row: gtk::Box,
    fields: RefCell<Vec<Field>>,
    button_widgets: RefCell<Vec<gtk::Button>>,
    twins: RefCell<BTreeMap<usize, gtk::Button>>,
    controls: RefCell<Vec<gtk::Widget>>,
    pub previews: RefCell<Vec<(String, String, InboxPicture)>>,
    filled_from: RefCell<Option<String>>,
    actions: gio::SimpleActionGroup,
    version_action: gio::SimpleAction,
    /// What's done once a button's press is taken (its tab closed: AskPage).
    pub concluded: RefCell<Option<Box<dyn Fn()>>>,
    /// Its Show more opened or closed (the list keeps it).
    pub on_opened: RefCell<Option<Box<dyn Fn(bool)>>>,
}

impl AskView {
    pub fn new(shell: &Rc<Shell>, item: AskItem, cut: bool) -> Rc<Self> {
        let root = column(12);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let face = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        top.append(&face);
        let from_line = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["sender-from"])
            .build();
        top.append(&from_line);
        let state = gtk::Label::builder()
            .valign(gtk::Align::Center)
            .css_classes(["dim-label", "caption"])
            .visible(false)
            .build();
        top.append(&state);
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .css_classes(["flat"])
            .valign(gtk::Align::Center)
            .tooltip_text(say("inbox.more", &[]))
            .build();
        top.append(&more);
        root.append(&top);
        let body_box = column(6);
        let comments_box = column(8);
        let form_box = column(0);
        let proposal = gtk::Box::builder()
            .spacing(10)
            .visible(false)
            .css_classes(["ask-proposal"])
            .build();
        let pictures_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .visible(false)
            .build();
        let buttons_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        for part in [&body_box, &comments_box, &form_box, &proposal, &pictures_row, &buttons_row] {
            root.append(part);
        }
        let actions = gio::SimpleActionGroup::new();
        let version_action =
            gio::SimpleAction::new_stateful("version", Some(glib::VariantTy::STRING), &"".to_variant());
        actions.add_action(&version_action);
        root.insert_action_group("ask", Some(&actions));
        let shown = item.ask.versions.len();
        let view = Rc::new(Self {
            root,
            shell: Rc::downgrade(shell),
            item: RefCell::new(item),
            cutting: cut,
            opened: Cell::new(false),
            shown_n: Cell::new(shown),
            drawn: RefCell::default(),
            no_sender: Cell::new(false),
            threaded: Cell::new(false),
            top,
            face,
            face_alive: Cell::new(None),
            from_line,
            state,
            more,
            route: RefCell::default(),
            body_box,
            comments_box,
            form_box,
            proposal,
            pictures_row,
            buttons_row,
            fields: RefCell::default(),
            button_widgets: RefCell::default(),
            twins: RefCell::default(),
            controls: RefCell::default(),
            previews: RefCell::default(),
            filled_from: RefCell::default(),
            actions,
            version_action,
            concluded: RefCell::default(),
            on_opened: RefCell::default(),
        });
        view.wire();
        view.draw();
        view
    }

    fn wire(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.version_action.connect_change_state(move |_, value| {
            if let (Some(view), Some(n)) = (
                weak.upgrade(),
                value.and_then(|v| v.str()).and_then(|s| s.parse::<usize>().ok()),
            ) {
                view.show_version(n);
            }
        });
        let remove = gio::SimpleAction::new("remove", None);
        let weak = Rc::downgrade(self);
        remove.connect_activate(move |_, _| {
            if let Some(view) = weak.upgrade() {
                let ask = view.item.borrow().ask.id.clone();
                view.request(Request::Remove { ask }.to_value(), |_, _| {});
            }
        });
        self.actions.add_action(&remove);
        let quietly = gio::SimpleAction::new("dismiss-quietly", None);
        let weak = Rc::downgrade(self);
        quietly.connect_activate(move |_, _| {
            if let Some(view) = weak.upgrade() {
                view.dismiss(true);
            }
        });
        self.actions.add_action(&quietly);
        let weak = Rc::downgrade(self);
        self.from_line.connect_activate_link(move |_, _| {
            if let Some(view) = weak.upgrade() {
                view.open_asker();
            }
            glib::Propagation::Stop
        });
    }

    fn shell(&self) -> Option<Rc<Shell>> {
        self.shell.upgrade()
    }

    /// Can it be answered here now: waiting, its latest version shown, its host there.
    pub fn live(&self) -> bool {
        self.item.borrow().live(self.shown_n.get())
    }

    pub fn draw(self: &Rc<Self>) {
        let Some(shell) = self.shell() else { return };
        let item = self.item.borrow().clone();
        let key = (item.ask.versions.len(), self.shown_n.get(), item.status());
        // (its host back: its picture asked for again)
        if item.alive
            && self.face_alive.get() == Some(false)
            && let Some(child) = self.face.first_child()
        {
            self.face.remove(&child);
        }
        if self.face.first_child().is_none() && item.from_bot() {
            let name = flat(&item.ask.bot).cloned().unwrap_or_default();
            self.face.append(&avatar(&shell, face_key(&item), &name, 20));
        }
        self.face_alive.set(Some(item.alive));
        let no_sender = self.no_sender.get();
        self.face.set_visible(self.face.first_child().is_some() && !no_sender);
        self.from_line.set_visible(!no_sender);
        let from = glib::markup_escape_text(&item.from_line());
        self.from_line.set_markup(&if item.ask.session.is_empty() {
            from.to_string()
        } else {
            format!("<a href=\"asker\">{from}</a>")
        });
        let state = item.state_line().unwrap_or_default();
        self.state.set_label(&state);
        self.state.set_visible(!state.is_empty());
        self.menu();
        if no_sender {
            self.more.set_visible(false);
        }
        self.top.set_visible(!no_sender || self.state.is_visible());
        if self.drawn.borrow().as_ref() != Some(&key) {
            let kept = self.values();
            self.drawn.replace(Some(key));
            self.draw_body();
            self.draw_form(&kept);
            self.draw_buttons();
        }
        self.draw_proposal();
        self.draw_comments();
        let live = self.live();
        self.form_box.set_sensitive(live);
        self.buttons_row.set_sensitive(live);
        for w in self.controls.borrow().iter() {
            w.set_sensitive(live);
        }
    }

    fn pending_row(self: &Rc<Self>, comment: &str) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(
            &gtk::Label::builder()
                .label(say("inbox.comment_pending", &[]))
                .css_classes(["dim-label", "caption"])
                .build(),
        );
        let alive = self.item.borrow().alive;
        let send = gtk::Button::builder()
            .label(say("inbox.send_comment_now", &[]))
            .css_classes(["flat"])
            .sensitive(alive)
            .build();
        let weak = Rc::downgrade(self);
        let comment = comment.to_owned();
        send.connect_clicked(move |button| {
            let Some(view) = weak.upgrade() else { return };
            button.set_sensitive(false);
            let ask = view.item.borrow().ask.id.clone();
            let button = button.downgrade();
            let alive = view.item.borrow().alive;
            view.request_or(
                Request::SendNow {
                    ask,
                    comment: comment.clone(),
                }
                .to_value(),
                |_, _| {},
                move || {
                    if let Some(b) = button.upgrade() {
                        b.set_sensitive(alive);
                    }
                },
            );
        });
        row.append(&send);
        row
    }

    fn draw_comments(self: &Rc<Self>) {
        clear(&self.comments_box);
        let item = self.item.borrow().clone();
        for c in item.comments_since_latest() {
            let by = c.by.as_deref();
            let b = comment_item(&c.text, by, 4);
            if c.pending && by.is_none_or(str::is_empty) {
                b.append(&self.pending_row(&c.id));
            }
            self.comments_box.append(&b);
        }
    }

    fn menu(&self) {
        let item = self.item.borrow();
        let menu = gio::Menu::new();
        let history = gio::Menu::new();
        for (n, label) in item.history(now(), &tz()) {
            let entry = gio::MenuItem::new(Some(&label), None);
            entry.set_action_and_target_value(Some("ask.version"), Some(&n.to_string().to_variant()));
            history.append_item(&entry);
        }
        if !self.threaded.get() {
            menu.append_section(Some(&say("inbox.history", &[])), &history);
        }
        if item.stopped() {
            menu.append(Some(&say("common.remove", &[])), Some("ask.remove"));
        }
        self.version_action
            .set_state(&self.shown_n.get().to_string().to_variant());
        self.more.set_menu_model(Some(&menu));
        self.more.set_visible(menu.n_items() > 0);
    }

    fn draw_body(self: &Rc<Self>) {
        let Some(shell) = self.shell() else { return };
        clear(&self.body_box);
        let item = self.item.borrow().clone();
        let n = self.shown_n.get();
        let v = item.version(n);
        let mut text = if self.cutting {
            inbox::under_title(v)
        } else {
            v.body.clone()
        };
        if item.stopped() && text == v.body {
            text = inbox::struck_first_heading(&text);
        }
        let previews = if self.cutting { inbox::previewed(v) } else { vec![] };
        let previews: Vec<(String, String, InboxPicture)> = previews
            .into_iter()
            .filter_map(|(name, alt)| {
                let meta = v.pictures.iter().find(|p| p.name == name)?.clone();
                Some((name, alt, meta))
            })
            .collect();
        let tasting = !previews.is_empty() && !self.opened.get();
        if tasting {
            let listed: BTreeSet<&str> = v.pictures.iter().map(|p| p.name.as_str()).collect();
            text = inbox::without_pictures(&text, &listed);
        }
        self.previews.replace(previews.clone());
        let md = ask_markdown(&shell, &item, n, &text);
        md.add_css_class("zoomable");
        if item.stopped() {
            md.add_css_class("ask-gone");
        }
        if !self.cutting {
            self.body_box.append(&md);
            return;
        }
        let show = gtk::Button::builder()
            .label(say("git.show_more", &[]))
            .css_classes(["flat"])
            .halign(gtk::Align::Start)
            .visible(false)
            .build();
        let has_previews = !previews.is_empty();
        let cut_open: Rc<Cell<bool>> = Rc::new(Cell::new(self.opened.get()));
        let show_w = show.downgrade();
        let open_w = Rc::clone(&cut_open);
        let clip = Rc::new(Cut::new(
            &md,
            CUT as i32,
            move |cut| {
                if let Some(show) = show_w.upgrade() {
                    show.set_visible(cut || open_w.get() || has_previews);
                }
            },
            None,
        ));
        clip.set_open(self.opened.get());
        if has_previews {
            show.set_visible(true);
            show.set_label(&say(
                if self.opened.get() {
                    "inbox.show_less"
                } else {
                    "git.show_more"
                },
                &[],
            ));
            let weak = Rc::downgrade(self);
            show.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.set_opened(!view.opened.get());
                }
            });
            self.body_box.append(&clip.root);
            if tasting {
                let numbers = inbox::numbered(v);
                self.body_box.append(&pictures::previews(
                    &shell,
                    &item.key(),
                    n,
                    &previews,
                    Some(show.upcast()),
                    &numbers,
                ));
            } else {
                self.body_box.append(&show);
            }
            return;
        }
        let weak = Rc::downgrade(self);
        let c = Rc::clone(&clip);
        show.connect_clicked(move |show| {
            let open = !c.is_open();
            c.set_open(open);
            cut_open.set(open);
            show.set_label(&say(if open { "inbox.show_less" } else { "git.show_more" }, &[]));
            if let Some(view) = weak.upgrade() {
                view.opened.set(open);
                if let Some(f) = view.on_opened.borrow().as_ref() {
                    f(open);
                }
            }
        });
        self.body_box.append(&clip.root);
        self.body_box.append(&show);
        // (the Cut is held by its button's handler, as long as the body's drawn)
    }

    /// Cut, with pictures, Show more not pressed: its pictures a row of previews, its picture buttons plain.
    fn tasting(&self) -> bool {
        !self.previews.borrow().is_empty() && !self.opened.get()
    }

    pub fn set_opened(self: &Rc<Self>, on: bool) {
        self.opened.set(on);
        self.draw_body();
        self.show_pictures();
        if let Some(f) = self.on_opened.borrow().as_ref() {
            f(on);
        }
    }

    fn show_pictures(&self) {
        let tasting = self.tasting();
        self.pictures_row
            .set_visible(self.pictures_row.first_child().is_some() && !tasting);
        for b in self.twins.borrow().values() {
            b.set_visible(tasting);
        }
    }

    fn draw_form(self: &Rc<Self>, kept: &Map<String, Value>) {
        clear(&self.form_box);
        let item = self.item.borrow().clone();
        let form = &item.version(self.shown_n.get()).form;
        let mut fields = vec![];
        if form.is_empty() {
            self.form_box.set_visible(false);
            self.fields.replace(fields);
            return;
        }
        let group = adw::PreferencesGroup::new();
        for f in form {
            let (row, field) = field_row(f);
            group.add(&row);
            if let Some(v) = kept.get(&f.name) {
                (field.write)(v);
            }
            fields.push(field);
        }
        self.fields.replace(fields);
        self.form_box.append(&group);
        self.form_box.set_visible(true);
    }

    fn draw_buttons(self: &Rc<Self>) {
        let Some(shell) = self.shell() else { return };
        clear(&self.pictures_row);
        clear(&self.buttons_row);
        let item = self.item.borrow().clone();
        let n = self.shown_n.get();
        let v = item.version(n);
        let grid = pictures::grid(PICTURE_BUTTON as i32, PICTURE_ROW as i32, 12);
        let wrap = adw::WrapBox::builder()
            .child_spacing(8)
            .line_spacing(8)
            .hexpand(true)
            .build();
        let numbers = inbox::numbered(v);
        let mut buttons = vec![];
        let mut twins = BTreeMap::new();
        let mut any_picture = false;
        for (i, b) in v.buttons.iter().enumerate() {
            let mut made = vec![];
            let primary = if let Some(name) = flat(&b.picture) {
                let (unit, button) = self.picture_button(&shell, &item, n, &b.label, name);
                grid.add(&unit);
                any_picture = true;
                made.push(button.clone());
                if self.cutting {
                    let inside = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    inside.append(&pictures::number_badge(numbers.get(name).copied().unwrap_or(0)));
                    inside.append(&gtk::Label::new(Some(&b.label)));
                    let twin = gtk::Button::builder()
                        .child(&inside)
                        .valign(gtk::Align::Start)
                        .visible(false)
                        .build();
                    wrap.append(&twin);
                    made.push(twin.clone());
                    twins.insert(i, twin);
                }
                button
            } else {
                let button = gtk::Button::builder()
                    .label(&b.label)
                    .valign(gtk::Align::Start)
                    .build();
                wrap.append(&button);
                made.push(button.clone());
                button
            };
            let style = inbox::style_name(b.style);
            for w in &made {
                if style == "primary" {
                    w.add_css_class("suggested-action");
                } else if inbox::COLOURS.contains(&style) {
                    w.add_css_class(&format!("ask-{style}"));
                }
                let weak = Rc::downgrade(self);
                w.connect_clicked(move |_| {
                    if let Some(view) = weak.upgrade() {
                        view.press(i);
                    }
                });
            }
            buttons.push(primary);
        }
        let mut controls: Vec<gtk::Widget> = buttons.iter().map(|b| b.clone().upcast()).collect();
        controls.extend(twins.values().map(|b| b.clone().upcast()));
        self.button_widgets.replace(buttons);
        self.twins.replace(twins);
        if any_picture {
            self.pictures_row.append(&grid);
        }
        self.show_pictures();
        self.buttons_row.append(&wrap);
        let quietly = gio::Menu::new();
        quietly.append(Some(&say("inbox.dismiss_quietly", &[])), Some("ask.dismiss-quietly"));
        let dismiss = adw::SplitButton::builder()
            .label(say("code_apart.dismiss", &[]))
            .menu_model(&quietly)
            .css_classes(["flat", "ask-dismiss"])
            .valign(gtk::Align::Start)
            .tooltip_text(say("inbox.dismiss_tip", &[]))
            .build();
        let weak = Rc::downgrade(self);
        dismiss.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.dismiss(false);
            }
        });
        let route = gtk::MenuButton::builder()
            .label(say("inbox.forward_menu", &[]))
            .css_classes(["flat"])
            .valign(gtk::Align::Start)
            .tooltip_text(say("inbox.forward_tip", &[]))
            .always_show_arrow(true)
            .build();
        let weak = Rc::downgrade(self);
        route.set_create_popup_func(move |menu| {
            if let Some(view) = weak.upgrade() {
                menu.set_popover(Some(&forward_popover(&view)));
            }
        });
        self.buttons_row.append(&dismiss);
        self.buttons_row.append(&route);
        controls.push(dismiss.upcast());
        controls.push(route.clone().upcast());
        self.route.replace(Some(route));
        self.controls.replace(controls);
    }

    /// A picture button: its picture, which a click opens large, over a button with its label, which presses it.
    fn picture_button(
        &self,
        shell: &Rc<Shell>,
        item: &AskItem,
        n: usize,
        label: &str,
        name: &str,
    ) -> (gtk::Box, gtk::Button) {
        let meta = item
            .version(n)
            .pictures
            .iter()
            .find(|p| p.name == name)
            .cloned()
            .unwrap_or(InboxPicture {
                height: None,
                mime: "image/png".into(),
                name: name.to_owned(),
                size: 0,
                width: None,
            });
        let (holder, pic) = pictures::part(&meta, label);
        let frame = gtk::Overlay::builder()
            .child(&holder)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["ask-picture-frame"])
            .build();
        pictures::want(
            shell,
            PictureKey::Ask {
                ask: item.key(),
                version: n,
                name: name.to_owned(),
            },
            &pic,
            &meta,
            label,
        );
        let text = gtk::Label::builder()
            .label(label)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .build();
        let button = gtk::Button::builder()
            .child(&text)
            .css_classes(["picture-press"])
            .build();
        let unit = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .valign(gtk::Align::Start)
            .build();
        unit.append(&frame);
        unit.append(&button);
        (unit, button)
    }

    fn draw_proposal(self: &Rc<Self>) {
        clear(&self.proposal);
        for b in self
            .button_widgets
            .borrow()
            .iter()
            .chain(self.twins.borrow().values())
        {
            b.remove_css_class("ask-suggested");
        }
        let item = self.item.borrow().clone();
        let Some(p) = item.proposal().filter(|_| self.live()) else {
            self.proposal.set_visible(false);
            return;
        };
        self.proposal.set_visible(true);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .build();
        match p {
            Proposal::Answering(words) => {
                self.proposal.append(
                    &gtk::Spinner::builder()
                        .spinning(true)
                        .width_request(16)
                        .height_request(16)
                        .valign(gtk::Align::Center)
                        .build(),
                );
                self.proposal.append(
                    &gtk::Label::builder()
                        .label(&words)
                        .xalign(0.)
                        .hexpand(true)
                        .build(),
                );
                return;
            }
            Proposal::Failed(words) => {
                text.append(&gtk::Label::builder().label(&words).xalign(0.).wrap(true).build());
            }
            Proposal::Would {
                head,
                why,
                button,
                values,
            } => {
                text.append(
                    &gtk::Label::builder()
                        .label(&head)
                        .xalign(0.)
                        .wrap(true)
                        .css_classes(["heading"])
                        .build(),
                );
                if let Some(why) = why.filter(|w| !w.is_empty()) {
                    text.append(&gtk::Label::builder().label(&why).xalign(0.).wrap(true).build());
                }
                if let Some(i) = button {
                    if let Some(b) = self.button_widgets.borrow().get(i) {
                        b.add_css_class("ask-suggested");
                    }
                    if let Some(b) = self.twins.borrow().get(&i) {
                        b.add_css_class("ask-suggested");
                    }
                }
                let key = format!("{button:?}{}", serde_json::to_string(&values).unwrap_or_default());
                if self.filled_from.borrow().as_deref() != Some(&key) {
                    self.filled_from.replace(Some(key));
                    self.fill(&values);
                }
            }
        }
        self.proposal.append(&text);
        let dismiss = gtk::Button::builder()
            .label(say("code_apart.dismiss", &[]))
            .css_classes(["flat"])
            .valign(gtk::Align::Start)
            .build();
        let weak = Rc::downgrade(self);
        dismiss.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                let ask = view.item.borrow().ask.id.clone();
                view.request(Request::DropProposal { ask }.to_value(), |_, _| {});
            }
        });
        self.proposal.append(&dismiss);
    }

    fn show_version(self: &Rc<Self>, n: usize) {
        let count = self.item.borrow().ask.versions.len();
        if (1..=count).contains(&n) && n != self.shown_n.get() {
            self.shown_n.set(n);
            self.draw();
        }
    }

    /// The ask as its host says it now: a new version shown (if the latest was), its state, a model's answer.
    pub fn update(self: &Rc<Self>, item: AskItem) {
        let was = self.item.borrow().ask.versions.len();
        if self.shown_n.get() == was {
            self.shown_n.set(item.ask.versions.len());
        }
        self.item.replace(item);
        self.draw();
    }

    pub fn values(&self) -> Map<String, Value> {
        self.fields
            .borrow()
            .iter()
            .map(|f| (f.name.clone(), (f.read)()))
            .collect()
    }

    /// values written into the form (a model's answer).
    fn fill(&self, values: &BTreeMap<String, Value>) {
        for f in self.fields.borrow().iter() {
            if let Some(v) = values.get(&f.name) {
                (f.write)(v);
            }
        }
    }

    /// A request of its host, an error said (and on_error called).
    pub fn request(&self, message: Value, done: impl FnOnce(&Rc<Shell>, Value) + 'static) {
        self.request_or(message, done, || {});
    }

    fn request_or(
        &self,
        message: Value,
        done: impl FnOnce(&Rc<Shell>, Value) + 'static,
        on_error: impl FnOnce() + 'static,
    ) {
        let Some(shell) = self.shell() else { return };
        let host = self.item.borrow().host.clone();
        shell.request(&host, message, move |shell, reply| {
            if let Some(why) = inbox::reply_error(&reply) {
                shell.toast(&why);
                on_error();
            } else {
                done(shell, reply);
            }
        });
    }

    /// Its From line clicked: the chat that asked (a task's: its Bot's) opened.
    fn open_asker(&self) {
        let Some(shell) = self.shell() else { return };
        let item = self.item.borrow();
        if item.chat.is_some() {
            shell.open(HostItem {
                host: item.host.clone(),
                id: item.ask.session.clone(),
            });
        }
    }

    fn dismiss(self: &Rc<Self>, quiet: bool) {
        let ask = self.item.borrow().ask.id.clone();
        let weak = Rc::downgrade(self);
        self.request(Request::Dismiss { ask, quiet }.to_value(), move |_, _| {
            if let Some(view) = weak.upgrade()
                && let Some(f) = view.concluded.borrow().as_ref()
            {
                f();
            }
        });
    }

    fn press(self: &Rc<Self>, i: usize) {
        if !self.live() {
            return;
        }
        let item = self.item.borrow().clone();
        let version = item.version(self.shown_n.get()).n;
        let weak = Rc::downgrade(self);
        self.request(
            Request::Press {
                ask: item.ask.id.clone(),
                button: i,
                values: self.values(),
                version,
            }
            .to_value(),
            move |_, _| {
                if let Some(view) = weak.upgrade()
                    && let Some(f) = view.concluded.borrow().as_ref()
                {
                    f();
                }
            },
        );
    }
}

pub fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// An ask in the Inbox's list (inboxview.AskCard): its title and when (a stopped one: struck through), then the ask
/// itself, cut a few lines down; answered, what was said in its place.
pub struct AskCard {
    pub root: gtk::Box,
    pub view: Rc<AskView>,
    title: gtk::Label,
    at: gtk::Label,
    summary: gtk::Box,
    query: RefCell<String>,
    shell: Weak<Shell>,
}

impl AskCard {
    pub fn new(shell: &Rc<Shell>, item: AskItem) -> Rc<Self> {
        Self::build(shell, item, false)
    }

    /// in_chat: shown in the chat that asked (AskInChat): who it's from not said, a quiet ↩ Reply in its head that
    /// answers it from the chat's own box.
    fn build(shell: &Rc<Shell>, item: AskItem, in_chat: bool) -> Rc<Self> {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .css_classes(["card", "ask-card"])
            .build();
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        title.set_cursor_from_name(Some("pointer"));
        head.append(&title);
        let at = gtk::Label::builder()
            .css_classes(["dim-label", "caption"])
            .valign(gtk::Align::Center)
            .build();
        head.append(&at);
        if in_chat {
            let go = gtk::Button::builder()
                .css_classes(["flat", "ask-reply"])
                .valign(gtk::Align::Center)
                .tooltip_text(say("inbox.reply_tip", &[]))
                .build();
            let inner = gtk::Box::new(gtk::Orientation::Horizontal, 5);
            inner.append(&gtk::Image::from_icon_name("mail-reply-sender-symbolic"));
            inner.append(&gtk::Label::new(Some(&say("inbox.reply", &[]))));
            go.set_child(Some(&inner));
            let weak = Rc::downgrade(shell);
            let key = item.key();
            go.connect_clicked(move |_| {
                if let Some(shell) = weak.upgrade()
                    && let Some(item) = shell.network.read(|app| inbox::find(app, &key))
                {
                    shell.reply_to_ask(item);
                }
            });
            head.append(&go);
        }
        root.append(&head);
        let view = AskView::new(shell, item.clone(), true);
        if in_chat {
            view.no_sender.set(true);
        }
        root.append(&view.root);
        let summary = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .visible(false)
            .margin_top(4)
            .build();
        root.append(&summary);
        let card = Rc::new(Self {
            root,
            view,
            title,
            at,
            summary,
            query: RefCell::default(),
            shell: Rc::downgrade(shell),
        });
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(&card);
        click.connect_released(move |_, _, _, _| {
            if let Some(card) = weak.upgrade()
                && let Some(shell) = card.shell.upgrade()
            {
                let key = card.view.item.borrow().key();
                shell.open_ask(key);
            }
        });
        card.title.add_controller(click);
        let touch = gtk::GestureClick::builder()
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let weak = Rc::downgrade(&card);
        touch.connect_pressed(move |_, _, _, _| {
            if let Some(card) = weak.upgrade()
                && let Some(shell) = card.shell.upgrade()
            {
                shell.view.borrow_mut().selected_ask = Some(card.view.item.borrow().key());
            }
        });
        card.root.add_controller(touch);
        card.update(item);
        card
    }

    /// Its title (a stopped one's struck through), what the Inbox's searched for shaded in it.
    pub fn draw_title(&self, query: Option<&str>) {
        if let Some(q) = query {
            self.query.replace(q.to_owned());
        }
        let item = self.view.item.borrow();
        let title = {
            let t = inbox::title_of(item.latest());
            if t.is_empty() { item.asker() } else { t }
        };
        if item.stopped() {
            self.title
                .set_markup(&format!("<s>{}</s>", glib::markup_escape_text(&title)));
        } else {
            self.title.set_attributes(None);
            self.title.set_label(&title);
        }
        self.title.set_tooltip_text(Some(&title));
        shade_found(&self.title, &self.query.borrow());
    }

    pub fn query(&self) -> String {
        self.query.borrow().clone()
    }

    pub fn update(&self, item: AskItem) {
        let gone = item.stopped();
        let done = matches!(item.status(), InboxAskStatus::Answered | InboxAskStatus::Withdrawn);
        self.at.set_label(&clock(item.ask.at.as_f64().unwrap_or(0.)));
        self.at.set_visible(!gone);
        self.view.update(item.clone());
        self.draw_title(None);
        if done {
            self.done_summary(&item);
        }
        self.summary.set_visible(done);
        self.view.root.set_visible(!done);
        if gone {
            self.root.add_css_class("ask-gone-card");
        } else {
            self.root.remove_css_class("ask-gone-card");
        }
        self.title.set_opacity(if gone { 0.55 } else { 1. });
    }

    /// An answered ask's last word: what was said (written, or the button pressed) as a bubble, Queued with Send now
    /// while its asker's yet to take it; else Dismissed (quietly), or Withdrawn; a taste of its pictures over it.
    fn done_summary(&self, item: &AskItem) {
        let Some(shell) = self.shell.upgrade() else { return };
        clear(&self.summary);
        let v = item.latest();
        let shown: Vec<(String, String, InboxPicture)> = inbox::previewed(v)
            .into_iter()
            .filter_map(|(name, alt)| {
                let meta = v.pictures.iter().find(|p| p.name == name)?.clone();
                Some((name, alt, meta))
            })
            .collect();
        if !shown.is_empty() {
            self.summary.append(&pictures::previews(
                &shell,
                &item.key(),
                item.ask.versions.len(),
                &shown,
                None,
                &inbox::numbered(v),
            ));
        }
        let answer = flat(&item.ask.answer);
        let comments = item.ask.comments.as_deref().unwrap_or_default();
        let queued = comments.iter().rev().find(|c| c.pending);
        let said = queued
            .map(|c| c.text.clone())
            .filter(|t| !t.is_empty())
            .or_else(|| answer.and_then(|a| flat(&a.text).cloned()).filter(|t| !t.is_empty()))
            .or_else(|| answer.filter(|a| a.button >= 0).map(|a| a.label.clone()))
            .filter(|t| !t.is_empty());
        let withdrawn = item.status() == InboxAskStatus::Withdrawn;
        match said.filter(|_| !withdrawn) {
            None => {
                let quiet = answer.and_then(|a| flat(&a.quiet).copied()).unwrap_or(false);
                self.summary.append(
                    &gtk::Label::builder()
                        .xalign(0.)
                        .wrap(true)
                        .css_classes(["dim-label"])
                        .label(say(
                            if withdrawn {
                                "inbox.withdrawn"
                            } else if quiet {
                                "inbox.dismissed_quietly"
                            } else {
                                "inbox.dismissed"
                            },
                            &[],
                        ))
                        .build(),
                );
            }
            Some(said) => {
                let b = bubble(&said, "ask-comment", 4);
                if let Some(q) = queued {
                    b.append(&self.view.pending_row(&q.id));
                }
                self.summary.append(&b);
            }
        }
    }
}

/// An ask in a tab of its own (inboxview.AskPage): all of it, its earlier versions and what was written between them
/// folded at its foot, and a box at the foot that writes to whoever asked. Answered elsewhere: it says so, its buttons
/// off.
/// Over a chat's box while what's written there answers one of its asks (an AskCard's Reply, inboxview.ReplyBar): the
/// reply sign and the ask's subject, quiet; × and what's sent goes to the chat again.
pub struct ReplyBar {
    pub root: gtk::Box,
    subject: gtk::Label,
    pub ask: RefCell<Option<AskItem>>,
}

impl ReplyBar {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::builder().spacing(6).visible(false).css_classes(["reply-bar"]).build();
        root.append(&gtk::Image::from_icon_name("mail-reply-sender-symbolic"));
        let subject = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption", "reply-subject"])
            .build();
        root.append(&subject);
        let off = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat", "circular", "reply-off"])
            .valign(gtk::Align::Center)
            .tooltip_text(say("inbox.reply_off", &[]))
            .build();
        root.append(&off);
        let bar = Rc::new(Self { root, subject, ask: RefCell::default() });
        let weak = Rc::downgrade(&bar);
        off.connect_clicked(move |_| {
            if let Some(bar) = weak.upgrade() {
                bar.clear();
            }
        });
        bar
    }

    pub fn set_ask(&self, item: AskItem) {
        self.subject.set_label(&item.tab_title());
        self.ask.replace(Some(item));
        self.root.set_visible(true);
    }

    pub fn clear(&self) {
        self.ask.replace(None);
        self.root.set_visible(false);
    }
}

/// An ask a chat's agent made (its ask_user or revise_ask call), shown in the chat as the Inbox shows it
/// (inboxview.AskInChat): the whole card cut CUT px down with Show more, its form and buttons, live; once it's
/// answered, or gone from the Inbox, Answered in its place. The call's own card is shown while it's not.
pub struct AskInChat {
    pub root: gtk::Box,
    key: HostItem,
    card: RefCell<Option<Rc<AskCard>>>,
    done: gtk::Label,
    seen: Cell<bool>,
    /// The call's own card: hidden while the ask's shown in its place.
    call: gtk::Widget,
    shell: Weak<Shell>,
}

impl AskInChat {
    pub fn new(shell: &Rc<Shell>, key: HostItem, call: gtk::Widget) -> Rc<Self> {
        let root = column(6);
        root.add_css_class("ask-in-chat");
        root.append(&call);
        let done = gtk::Label::builder()
            .xalign(0.)
            .css_classes(["dim-label"])
            .visible(false)
            .label(say("inbox.answered_in_chat", &[]))
            .build();
        root.append(&done);
        let this = Rc::new(Self {
            root,
            key,
            card: RefCell::default(),
            done,
            seen: Cell::new(false),
            call,
            shell: Rc::downgrade(shell),
        });
        this.refresh();
        this
    }

    pub fn key(&self) -> &HostItem {
        &self.key
    }

    /// Looked at again as the network changes.
    pub fn refresh(&self) {
        let Some(shell) = self.shell.upgrade() else { return };
        let ask = shell.network.read(|app| inbox::in_chat(app, &self.key));
        match (ask, self.card.borrow().clone()) {
            (Some(item), Some(card)) => {
                self.seen.set(true);
                card.update(item);
            }
            (Some(item), None) => {
                self.seen.set(true);
                let card = AskCard::build(&shell, item, true);
                let show = gtk::Button::builder()
                    .label(say("git.show_more", &[]))
                    .css_classes(["flat"])
                    .halign(gtk::Align::Start)
                    .visible(false)
                    .build();
                // (the whole of it cut, its form and buttons too, but not where all it'd hide is those)
                let view = Rc::downgrade(&card.view);
                let text_end: Rc<dyn Fn(i32) -> i32> = Rc::new(move |width| {
                    let Some(view) = view.upgrade() else { return 0 };
                    if !view.previews.borrow().is_empty() {
                        return 0;
                    }
                    let mut end = 0;
                    for w in [view.top.upcast_ref::<gtk::Widget>(), view.body_box.upcast_ref(), view.comments_box.upcast_ref(), view.pictures_row.upcast_ref()] {
                        if w.is_visible() {
                            end += w.measure(gtk::Orientation::Vertical, width).1 + if end > 0 { 12 } else { 0 };
                        }
                    }
                    end
                });
                let show_w = show.downgrade();
                let open: Rc<Cell<bool>> = Rc::default();
                let open_w = Rc::clone(&open);
                card.root.remove(&card.view.root);
                let clip = Rc::new(crate::pictures::Cut::new(
                    &card.view.root,
                    CUT as i32,
                    move |cut| {
                        if let Some(show) = show_w.upgrade() {
                            show.set_visible(cut || open_w.get());
                        }
                    },
                    Some(text_end),
                ));
                card.root.insert_child_after(&clip.root, card.root.first_child().as_ref());
                card.root.insert_child_after(&show, Some(&clip.root));
                let clip_c = Rc::clone(&clip);
                show.connect_clicked(move |b| {
                    open.set(!open.get());
                    clip_c.set_open(open.get());
                    b.set_label(&say(if open.get() { "inbox.show_less" } else { "git.show_more" }, &[]));
                });
                self.root.prepend(&card.root);
                self.card.replace(Some(card));
            }
            (None, Some(card)) => {
                self.root.remove(&card.root);
                self.card.replace(None);
                if shell.chat_reply_bar().ask.borrow().as_ref().is_some_and(|a| a.key() == self.key) {
                    shell.chat_reply_bar().clear(); // (answered elsewhere while it was being replied to)
                }
            }
            (None, None) => {}
        }
        let shown = self.card.borrow().is_some();
        self.call.set_visible(!shown);
        self.done.set_visible(!shown && self.seen.get());
    }
}

pub struct AskPage {
    pub root: gtk::Box,
    pub key: HostItem,
    pub view: Rc<AskView>,
    pub scroll: gtk::ScrolledWindow,
    banner: adw::Banner,
    history: gtk::Expander,
    thread: gtk::Box,
    thread_mode: Cell<bool>,
    pub composer: crate::app::Composer,
    pub tray: Rc<crate::attachtray::Tray>,
    shell: Weak<Shell>,
}

impl AskPage {
    pub fn new(shell: &Rc<Shell>, item: AskItem) -> Rc<Self> {
        let key = item.key();
        let view = AskView::new(shell, item.clone(), false);
        view.threaded.set(true);
        view.menu();
        view.root.set_margin_top(18);
        view.root.set_margin_start(28);
        view.root.set_margin_end(28);
        view.root.set_margin_bottom(18);
        let col = column(0);
        let banner = adw::Banner::builder()
            .title(say("inbox.gone", &[]))
            .revealed(false)
            .build();
        col.append(&banner);
        col.append(&view.root);
        let history = gtk::Expander::builder()
            .label(say("inbox.thread_history", &[]))
            .margin_start(28)
            .margin_end(28)
            .margin_bottom(18)
            .css_classes(["ask-history"])
            .build();
        let thread = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .margin_top(10)
            .build();
        history.set_child(Some(&thread));
        col.append(&history);
        let root = column(0);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&clamped(shell, &col))
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        root.append(&scroll);
        let scroll = scroll.clone();
        let bot = if item.is_task() {
            flat(&item.ask.bot).cloned().unwrap_or_else(|| "Bot".into())
        } else {
            item.asker()
        };
        let composer = crate::app::composer();
        composer
            .send
            .set_tooltip_text(Some(&say("inbox.send_to", &[("bot", bot.into())])));
        let foot = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .margin_start(20)
            .margin_end(20)
            .margin_bottom(10)
            .build();
        let toaster = Rc::downgrade(shell);
        let tray = crate::attachtray::Tray::new(move |t| {
            if let Some(shell) = toaster.upgrade() {
                shell.toast(t);
            }
        });
        tray.strip.set_margin_bottom(6);
        foot.append(&tray.strip);
        foot.append(&composer.root);
        root.append(&foot);
        let page = Rc::new(Self {
            root,
            key,
            view,
            scroll,
            banner,
            history,
            thread,
            thread_mode: Cell::new(false),
            composer,
            tray,
            shell: Rc::downgrade(shell),
        });
        let weak = Rc::downgrade(&page);
        page.composer.attach.connect_clicked(move |button| {
            if let Some(page) = weak.upgrade() {
                page.tray.pick(button.root().and_downcast::<gtk::Window>().as_ref());
            }
        });
        let weak = Rc::downgrade(&page);
        page.composer.input.connect_paste_clipboard(move |input| {
            if let Some(page) = weak.upgrade()
                && page.tray.paste(input)
            {
                input.stop_signal_emission_by_name("paste-clipboard");
            }
        });
        page.draw_thread(&item);
        page.show_box(&item);
        let weak = Rc::downgrade(&page);
        page.view.concluded.replace(Some(Box::new(move || {
            if let Some(page) = weak.upgrade() {
                page.conclude();
            }
        })));
        let weak = Rc::downgrade(&page);
        page.composer.send.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.send();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&page);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(page) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if matches!(key, gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter)
                && !state.intersects(gtk::gdk::ModifierType::SHIFT_MASK)
            {
                page.send();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        page.composer.input.add_controller(keys);
        page
    }

    fn text(&self) -> String {
        let buffer = self.composer.input.buffer();
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).into()
    }

    /// Its box, while it writes to whoever asked; stopped, only with what's written in it, not sent.
    fn show_box(&self, item: &AskItem) {
        let live = item.writes_to();
        self.composer
            .root
            .set_visible(live || !self.text().trim().is_empty());
        self.composer.send.set_sensitive(live);
    }

    /// Answered with one of its buttons: its tab closed, the Inbox's list shown.
    fn conclude(&self) {
        if let Some(shell) = self.shell.upgrade() {
            shell.inbox.close_ask(&shell, &self.key);
        }
    }

    fn send(self: &Rc<Self>) {
        let text = self.text().trim().to_owned();
        if text.is_empty() && self.tray.is_empty() || !self.view.item.borrow().writes_to() {
            return;
        }
        let attachments = self.tray.blocks();
        let weak = Rc::downgrade(self);
        self.view.request(
            Request::Say {
                ask: self.key.id.clone(),
                text,
                attachments,
            }
            .to_value(),
            move |_, _| {
                if let Some(page) = weak.upgrade() {
                    page.composer.input.buffer().set_text("");
                    page.tray.clear();
                    page.conclude();
                }
            },
        );
    }

    /// Its thread, oldest first: each earlier version (what it changed, or the whole of it) and what was written back
    /// between them, as bubbles; folded at its foot (none with no earlier version or reply).
    fn draw_thread(self: &Rc<Self>, item: &AskItem) {
        let Some(shell) = self.shell.upgrade() else { return };
        clear(&self.thread);
        let versions = &item.ask.versions;
        let whole = self.thread_mode.get();
        enum It<'a> {
            Version(usize),
            Comment(&'a client_core::wire::types::InboxAskCommentsItem),
        }
        let mut items: Vec<(f64, It)> = versions[..versions.len().saturating_sub(1)]
            .iter()
            .enumerate()
            .map(|(i, v)| (v.at.as_f64().unwrap_or(0.), It::Version(i + 1)))
            .collect();
        for c in item.ask.comments.as_deref().unwrap_or_default() {
            items.push((c.at.as_f64().unwrap_or(0.), It::Comment(c)));
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        if versions.len() > 2 {
            let toggles = gtk::Box::builder()
                .css_classes(["linked"])
                .halign(gtk::Align::Start)
                .build();
            let changes = gtk::ToggleButton::builder()
                .label(say("meta.tool_changes", &[]))
                .active(!whole)
                .build();
            let all = gtk::ToggleButton::builder()
                .label(say("inbox.whole", &[]))
                .group(&changes)
                .active(whole)
                .build();
            for (b, mode) in [(&changes, false), (&all, true)] {
                let weak = Rc::downgrade(self);
                b.connect_toggled(move |b| {
                    if let Some(page) = weak.upgrade()
                        && b.is_active()
                        && page.thread_mode.get() != mode
                    {
                        page.thread_mode.set(mode);
                        let item = page.view.item.borrow().clone();
                        page.draw_thread(&item);
                    }
                });
                toggles.append(b);
            }
            self.thread.append(&toggles);
        }
        for (at, it) in items {
            match it {
                It::Comment(c) => {
                    let by = c.by.as_deref();
                    let b = comment_item(&c.text, by, 2);
                    b.append(
                        &gtk::Label::builder()
                            .label(clock(at))
                            .xalign(if by.is_some_and(|b| !b.is_empty()) { 0. } else { 1. })
                            .css_classes(["dim-label", "caption"])
                            .build(),
                    );
                    self.thread.append(&b);
                }
                It::Version(n) => self.thread.append(&self.version_item(&shell, item, n, whole)),
            }
        }
        self.history
            .set_visible(versions.len() > 1 || !item.ask.comments.as_deref().unwrap_or_default().is_empty());
    }

    /// An earlier version in its thread: Version n · when, then what it changed from the one before (the first: all
    /// of it), or all of it.
    fn version_item(&self, shell: &Rc<Shell>, item: &AskItem, n: usize, whole: bool) -> gtk::Box {
        let v = item.version(n);
        let b = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .css_classes(["ask-thread-item"])
            .build();
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(
            &gtk::Label::builder()
                .label(say("inbox.version_n", &[("n", n.to_string().into())]))
                .css_classes(["heading"])
                .build(),
        );
        head.append(
            &gtk::Label::builder()
                .label(clock(v.at.as_f64().unwrap_or(0.)))
                .css_classes(["dim-label", "caption"])
                .hexpand(true)
                .xalign(0.)
                .build(),
        );
        b.append(&head);
        if !whole && n > 1 {
            b.append(&changes(&item.version(n - 1).body, &v.body));
        } else {
            b.append(&ask_markdown(shell, item, n, &v.body));
        }
        b
    }

    pub fn refresh(self: &Rc<Self>, item: Option<AskItem>) {
        let Some(item) = item else {
            // (answered, here or elsewhere, or withdrawn: not waiting any more)
            self.banner.set_revealed(true);
            let mut gone = self.view.item.borrow().clone();
            gone.ask.status = InboxAskStatus::Answered;
            self.view.update(gone);
            return;
        };
        self.banner.set_revealed(false);
        self.show_box(&item);
        let changed = {
            let was = self.view.item.borrow();
            serde_json::to_value(&was.ask).ok() != serde_json::to_value(&item.ask).ok() || was.alive != item.alive
        };
        if changed {
            self.view.update(item.clone());
            self.draw_thread(&item);
        }
    }
}

/// What one version changed from the one before, line by line, as Record draws a change (botmemory.review): lines
/// taken out struck and red, lines put in green.
fn changes(before: &str, after: &str) -> gtk::Box {
    let b = column(2);
    for (how, text) in inbox::line_changes(before, after) {
        let label = paragraph("");
        let escaped = glib::markup_escape_text(&text);
        match how {
            inbox::LineChange::Same => label.set_markup(&escaped),
            inbox::LineChange::Removed => {
                label.set_markup(&format!("<s>{escaped}</s>"));
                label.add_css_class("diff-del");
            }
            inbox::LineChange::Added => {
                label.set_markup(&escaped);
                label.add_css_class("diff-add");
            }
        }
        b.append(&label);
    }
    b
}

/// child in a column as wide as the chat's (gap.chat-max), or the whole pane with Full-width text on.
pub fn clamped(shell: &Rc<Shell>, child: &impl IsA<gtk::Widget>) -> adw::Clamp {
    let full = shell.setting("full_width").as_bool().unwrap_or(false);
    adw::Clamp::builder()
        .child(child)
        .css_classes(["inbox-clamp"])
        .maximum_size(if full { 100_000 } else { px("gap.chat-max") })
        .tightening_threshold(if full { 100_000 } else { px("gap.chat-tighten") })
        .build()
}
