//! Meta's page in the main area (metachat.MetaChat, metacards.MetaCards): schema/ui Meta.panel. The conversation
//! (client_core::meta::view's blocks), its cards and forms, the changes bar, the box with its @ list, and the foot
//! (Rotate, the working dots, the context meter). Its session and tools are client_core::meta::MetaCore's; this
//! draws what it says and does what it leaves in its effects.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

use client_core::{
    copy::say,
    meta::{
        Effect, Event, MetaCore,
        forms::{self, FieldKind, FormView},
        settings::Takes,
        store::{self, Store},
        tools::{self, Press},
        view::{self, Batch, Block, Hunk, MarkRow, MessageView, SettingView, ToolView},
    },
    state::{MainPage, SettingsFile},
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use serde_json::{Value, json};

use crate::{
    app::Shell,
    chat::{code_block, markdown},
    widgets::*,
};

type Core = Rc<RefCell<MetaCore>>;

pub struct MetaPage {
    pub root: gtk::Box,
    core: RefCell<Option<Core>>,
    scroller: gtk::ScrolledWindow,
    transcript: gtk::Box,
    stick: Rc<Cell<bool>>,
    pins: gtk::Box,
    /// The form pinned over the conversation, and the gap kept in its place.
    pinned: RefCell<Option<(String, gtk::Box)>>,
    find: gtk::SearchBar,
    find_entry: gtk::SearchEntry,
    pub changes: gtk::Box,
    changes_label: gtk::Label,
    keep_all: gtk::Button,
    undo_all: gtk::Button,
    exhausted: gtk::Label,
    pub composer: gtk::Overlay,
    pub input: gtk::TextView,
    send: gtk::Button,
    refs: gtk::Popover,
    refs_list: gtk::ListBox,
    refs_found: RefCell<Vec<tools::RefItem>>,
    rotate: gtk::Button,
    dots: gtk::Box,
    meter_box: gtk::Box,
    meter: gtk::LevelBar,
    meter_label: gtk::Label,
    /// Forms drawn, by id: kept as the conversation's drawn again, so what's typed in them stays.
    forms: RefCell<HashMap<String, (gtk::Widget, FormParts)>>,
    /// The widget focused before Ctrl+M showed Meta, and the page it was on.
    before: RefCell<Option<(glib::WeakRef<gtk::Widget>, MainPage)>>,
    busy: Cell<bool>,
    tick: Cell<u32>,
    syncing: Cell<bool>,
    /// A selection across the conversation's messages (chatfind.ChatSelection, as the chat's).
    select: Rc<crate::chatselect::ChatSelection>,
}

/// A form card's parts that change as it's filled.
#[derive(Clone)]
struct FormParts {
    wrong: gtk::Label,
    said: gtk::Label,
    go: gtk::Button,
    buttons: gtk::Box,
    fields: gtk::Widget,
    card: gtk::Box,
}

fn caption(text: &str, classes: &[&str]) -> gtk::Label {
    let l = paragraph(text);
    l.add_css_class("caption");
    for c in classes {
        l.add_css_class(c);
    }
    l
}

impl MetaPage {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.add_css_class("meta-page");

        // the conversation, as the chat's: the same margins and width, opened at its end
        let transcript = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .margin_top(px("gap.chat-v"))
            .margin_bottom(px("gap.chat-v"))
            .margin_start(px("gap.chat-h"))
            .margin_end(px("gap.chat-h"))
            .css_classes(["zoomable"])
            .build();
        let clamp = adw::Clamp::builder()
            .child(&transcript)
            // (Meta's conversation is as wide as its page: metachat.MetaChat has no clamp)
            .maximum_size(100_000)
            .build();
        let viewport = gtk::Viewport::builder()
            .child(&clamp)
            .vscroll_policy(gtk::ScrollablePolicy::Natural)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&viewport)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let stick = Rc::new(Cell::new(true));
        let adjustment = scroller.vadjustment();
        for notify in ["upper", "page-size"] {
            let stick = Rc::clone(&stick);
            adjustment.connect_notify_local(Some(notify), move |adj, _| {
                if stick.get() {
                    adj.set_value((adj.upper() - adj.page_size()).max(0.0));
                }
            });
        }
        adjustment.connect_value_changed({
            let stick = Rc::clone(&stick);
            move |adj| stick.set(adj.upper() - adj.value() - adj.page_size() < 36.0)
        });
        // (the form pinned over the conversation's top, once its place has scrolled up past it)
        let pins = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Start)
            .css_classes(["meta-pins"])
            .build();
        let clamp_pins = adw::Clamp::builder()
            .child(&pins)
            .maximum_size(px("gap.chat-max"))
            .valign(gtk::Align::Start)
            .build();
        let over = gtk::Overlay::builder().child(&scroller).vexpand(true).build();
        let select = crate::chatselect::ChatSelection::install(&transcript, &scroller, &over);
        over.add_overlay(&clamp_pins);
        let find_entry = gtk::SearchEntry::builder().hexpand(true).build();
        let find = gtk::SearchBar::builder().child(&find_entry).show_close_button(true).build();
        find.connect_entry(&find_entry);
        root.append(&find);
        root.append(&over);

        // over the box: the changes bar; the box (as the chat's: the same card, margins and button); the foot
        let lower = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(6)
            .build();
        let changes = gtk::Box::builder().spacing(6).visible(false).css_classes(["changes-bar"]).build();
        let changes_label = gtk::Label::builder().xalign(0.0).hexpand(true).build();
        let keep_all = gtk::Button::builder().label(say("meta.keep", &[])).css_classes(["flat"]).build();
        let undo_all = gtk::Button::builder().label(say("common.undo", &[])).css_classes(["flat"]).build();
        changes.append(&changes_label);
        changes.append(&keep_all);
        changes.append(&undo_all);
        lower.append(&changes);
        let exhausted = caption("", &["error"]);
        exhausted.set_visible(false);
        lower.append(&exhausted);
        let (button, inset, pad) = (px("composer.button"), px("composer.inset"), 10);
        let input = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(pad)
            .bottom_margin(pad)
            .left_margin(pad)
            .right_margin(inset + button + pad)
            .accepts_tab(false)
            .css_classes(["zoomable"])
            .build();
        let input_scroll = gtk::ScrolledWindow::builder()
            .min_content_height(button + 2 * inset)
            .max_content_height(220)
            .propagate_natural_height(true)
            .hexpand(true)
            .child(&input)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .build();
        let composer = gtk::Overlay::builder()
            .child(&input_scroll)
            .hexpand(true)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["card", "composer-box"])
            .build();
        let send = gtk::Button::builder()
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .margin_end(inset)
            .margin_bottom(inset)
            .css_classes(["composer-send"])
            .build();
        crate::app::send_button(&send, false);
        composer.add_overlay(&send);
        lower.append(&composer);
        root.append(&lower);
        let refs_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .css_classes(["navigation-sidebar"])
            .build();
        let refs = gtk::Popover::builder()
            .child(
                &gtk::ScrolledWindow::builder()
                    .child(&refs_list)
                    .max_content_height(280)
                    .propagate_natural_height(true)
                    .min_content_width(320)
                    .build(),
            )
            .has_arrow(false)
            .autohide(false)
            .can_focus(false)
            .position(gtk::PositionType::Top)
            .build();
        refs.set_parent(&composer);

        // the foot: as tall as the chat's status line, so the two boxes are on a line
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        foot.add_css_class("statusbar");
        foot.add_css_class("meta-foot");
        let rotate = gtk::Button::builder()
            .label(say("sidebar.rotate", &[]))
            .tooltip_text(say("meta.rotate_tip", &[]))
            .css_classes(["flat"])
            .build();
        foot.append(&rotate);
        let dots = gtk::Box::builder().spacing(2).visible(false).css_classes(["meta-dots"]).build();
        for _ in 0..3 {
            dots.append(&gtk::Label::new(Some("•")));
        }
        foot.append(&dots);
        let meter_box = gtk::Box::builder().spacing(6).hexpand(true).halign(gtk::Align::End).build();
        let meter = gtk::LevelBar::builder()
            .min_value(0.0)
            .max_value(1.0)
            .valign(gtk::Align::Center)
            .width_request(110)
            .css_classes(["context-meter"])
            .build();
        for name in ["low", "high", "full"] {
            meter.remove_offset_value(Some(name));
        }
        for (name, at) in [("ctx-low", 0.6), ("ctx-mid", 0.85), ("ctx-high", 1.0)] {
            meter.add_offset_value(name, at);
        }
        let meter_label = gtk::Label::builder()
            .label(say("context_usage.nothing", &[]))
            .css_classes(["context-count"])
            .build();
        let attrs = gtk::pango::AttrList::new();
        attrs.insert(gtk::pango::AttrFloat::new_scale(0.8));
        meter_label.set_attributes(Some(&attrs));
        let meter_over = gtk::Overlay::builder().child(&meter).build();
        meter_over.add_overlay(&meter_label);
        meter_box.append(&meter_over);
        foot.append(&meter_box);
        root.append(&foot);
        install_css();
        Self {
            root,
            core: RefCell::default(),
            scroller,
            transcript,
            stick,
            pins,
            pinned: RefCell::default(),
            find,
            find_entry,
            changes,
            changes_label,
            keep_all,
            undo_all,
            exhausted,
            composer,
            input,
            send,
            refs,
            refs_list,
            refs_found: RefCell::default(),
            rotate,
            dots,
            meter_box,
            meter,
            meter_label,
            forms: RefCell::default(),
            before: RefCell::default(),
            busy: Cell::new(false),
            tick: Cell::new(0),
            syncing: Cell::new(false),
            select,
        }
    }

    /// A form's card, as drawn (Meta shell holds one over its box).
    pub fn form_widget(&self, id: &str) -> Option<gtk::Widget> {
        self.forms.borrow().get(id).map(|(w, _)| w.clone())
    }

    pub fn core(&self) -> Option<Core> {
        self.core.borrow().clone()
    }

    /// Its session's core, and its signals, once the window's made.
    pub fn connect(&self, shell: &Rc<Shell>) {
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let _ = tools::RUNTIME.set(handle);
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
        let store = store::default_path().map(Store::open).unwrap_or_else(|_| Store::in_memory());
        let settings = match SettingsFile::open_default() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("baude: Meta's settings: {e}");
                return;
            }
        };
        let core = Rc::new(RefCell::new(MetaCore::new(store, settings, Some(shell.network.clone()), tx)));
        *self.core.borrow_mut() = Some(Rc::clone(&core));
        let weak = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            while let Some(event) = rx.recv().await {
                let Some(shell) = weak.upgrade() else { break };
                if let Some(core) = shell.meta.core() {
                    core.borrow_mut().handle(event);
                }
                pump(&shell);
            }
        });
        let weak = Rc::downgrade(shell);
        glib::timeout_add_local(Duration::from_millis(350), move || {
            let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
            let n = shell.meta.tick.get().wrapping_add(1);
            shell.meta.tick.set(n);
            shell.meta.animate();
            if n % 3 == 0
                && let Some(core) = shell.meta.core()
            {
                core.borrow_mut().tick();
                let changed = core.borrow_mut().reload();
                if changed {
                    core.borrow_mut().push_effect(Effect::Redraw);
                }
                pump(&shell);
            }
            glib::ControlFlow::Continue
        });

        // the box: Enter sends (Shift+Enter, a new line); Esc puts a revert back, or stops; @ lists what's referenced
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(shell);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(shell) = weak.upgrade() else { return glib::Propagation::Proceed };
            if shell.meta.refs.is_visible() && shell.meta.refs_key(key) {
                return glib::Propagation::Stop;
            }
            match key {
                gdk::Key::Return | gdk::Key::KP_Enter if !state.contains(gdk::ModifierType::SHIFT_MASK) => {
                    submit(&shell);
                    glib::Propagation::Stop
                }
                gdk::Key::Escape => {
                    let took = shell.meta.core().is_some_and(|c| c.borrow_mut().escape());
                    if took {
                        pump(&shell);
                        glib::Propagation::Stop
                    } else {
                        glib::Propagation::Proceed
                    }
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.input.add_controller(keys);
        let weak = Rc::downgrade(shell);
        self.input.buffer().connect_changed(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.meta.refs_look();
            }
        });
        crate::app::clicked(&self.send, shell, |shell| {
            let busy = shell.meta.core().is_some_and(|c| c.borrow().busy());
            if busy {
                if let Some(c) = shell.meta.core() {
                    c.borrow_mut().stop();
                }
                pump(shell);
            } else {
                submit(shell);
            }
        });
        let weak = Rc::downgrade(shell);
        self.refs_list.connect_row_activated(move |_, row| {
            if let Some(shell) = weak.upgrade() {
                shell.meta.refs_pick(row.index() as usize);
            }
        });
        crate::app::clicked(&self.rotate, shell, |shell| {
            if let Some(c) = shell.meta.core() {
                c.borrow_mut().clear(true);
            }
            pump(shell);
        });
        crate::app::clicked(&self.keep_all, shell, |shell| {
            if let Some(c) = shell.meta.core() {
                c.borrow_mut().keep_all();
            }
            pump(shell);
        });
        crate::app::clicked(&self.undo_all, shell, |shell| {
            if let Some(c) = shell.meta.core() {
                c.borrow_mut().undo_all();
            }
            pump(shell);
        });
        let weak = Rc::downgrade(shell);
        self.scroller.vadjustment().connect_value_changed(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.meta.place_pins();
            }
        });
        // Ctrl+F: the find bar over the conversation
        let find_keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(shell);
        find_keys.connect_key_pressed(move |_, key, _, state| {
            let Some(shell) = weak.upgrade() else { return glib::Propagation::Proceed };
            if key == gdk::Key::f && state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK) {
                shell.meta.find.set_search_mode(true);
                shell.meta.find_entry.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.root.add_controller(find_keys);
        let weak = Rc::downgrade(shell);
        self.find_entry.connect_search_changed(move |e| {
            if let Some(shell) = weak.upgrade() {
                shell.meta.find_text(&e.text(), false);
            }
        });
        let weak = Rc::downgrade(shell);
        self.find_entry.connect_activate(move |e| {
            if let Some(shell) = weak.upgrade() {
                shell.meta.find_text(&e.text(), true);
            }
        });
        self.window_info(shell);
        core.borrow_mut().push_effect(Effect::Redraw);
        core.borrow_mut().push_effect(Effect::MarksChanged);
        pump(shell);
    }

    /// What the window tells Meta of itself: its folder, the chat open, in sight or not.
    fn window_info(&self, shell: &Rc<Shell>) {
        let Some(core) = self.core() else { return };
        let Ok(mut c) = core.try_borrow_mut() else { return };
        c.window.cwd = Some(shell.cwd.borrow().clone());
        c.window.open_chat = shell.view.borrow().selected_chat.clone();
        c.window.in_sight = shell.view.borrow().main == MainPage::Meta && shell.window.is_active();
    }

    /// Called on every change to the hosts while the window's up.
    pub fn refresh(&self, shell: &Rc<Shell>) {
        self.window_info(shell);
    }

    /// Ctrl+M: Meta shown, the focus in its box; again while it's shown, the page and focus it came from.
    pub fn toggle(&self, shell: &Rc<Shell>) {
        let shown = shell.view.borrow().main == MainPage::Meta;
        if shown {
            let before = self.before.borrow_mut().take();
            let page = before.as_ref().map(|b| b.1).filter(|p| *p != MainPage::Meta).unwrap_or(MainPage::Chat);
            shell.show_main(page.name());
            if let Some(w) = before.and_then(|b| b.0.upgrade()) {
                w.grab_focus();
            }
        } else {
            let focus = GtkWindowExt::focus(&shell.window);
            let page = shell.view.borrow().main;
            let weak = glib::WeakRef::new();
            weak.set(focus.as_ref());
            *self.before.borrow_mut() = Some((weak, page));
            shell.show_main(MainPage::Meta.name());
            self.input.grab_focus();
        }
    }

    fn animate(&self) {
        if !self.busy.get() {
            return;
        }
        let lit = (self.tick.get() % 3) as i32;
        let mut child = self.dots.first_child();
        let mut i = 0;
        while let Some(w) = child {
            if i == lit {
                w.remove_css_class("dim");
            } else {
                w.add_css_class("dim");
            }
            i += 1;
            child = w.next_sibling();
        }
    }

    // ---------------------------------------------------------------- drawing

    /// The conversation drawn again: each message's blocks, the turn going last.
    fn draw(&self, shell: &Rc<Shell>) {
        let Some(core) = self.core() else { return };
        if let Some((id, _)) = self.pinned.borrow_mut().take()
            && let Some((w, _)) = self.forms.borrow().get(&id)
        {
            self.pins.remove(w);
            w.remove_css_class("meta-pinned");
        }
        let messages = view::conversation(&core.borrow());
        self.select.forget();
        while let Some(child) = self.transcript.first_child() {
            self.transcript.remove(&child);
        }
        let mut live_forms = Vec::new();
        for m in &messages {
            if m.reverted {
                continue;
            }
            let w = self.message(shell, m, &mut live_forms);
            self.transcript.append(&w);
        }
        self.forms.borrow_mut().retain(|id, _| live_forms.contains(id));
        self.chrome(&core);
        let weak = Rc::downgrade(shell);
        glib::idle_add_local_once(move || {
            if let Some(shell) = weak.upgrade() {
                shell.meta.place_pins();
            }
        });
    }

    /// What's around the conversation: the changes bar, the box (off while the model's out of room), the meter.
    fn chrome(&self, core: &Core) {
        let c = core.borrow();
        match view::changes_bar(&c) {
            Some((said, _)) => {
                self.changes_label.set_text(&said);
                self.changes.set_visible(true);
            }
            None => self.changes.set_visible(false),
        }
        let exhausted = c.exhausted();
        self.exhausted.set_visible(exhausted.is_some());
        self.exhausted.set_text(exhausted.as_deref().unwrap_or(""));
        self.composer.set_sensitive(exhausted.is_none());
        let busy = c.busy() || self.busy.get() && c.turn.is_none() && c.agent.is_none();
        self.busy.set(busy);
        self.dots.set_visible(busy);
        crate::app::send_button(&self.send, busy);
        if !busy {
            self.send.set_tooltip_text(Some(&c.send_tip()));
        }
        let (said, fraction, tip) = c.meter();
        self.meter_label.set_text(&said);
        self.meter.set_value(fraction.unwrap_or(0.0));
        self.meter_box.set_tooltip_text(Some(&tip));
    }

    fn message(&self, shell: &Rc<Shell>, m: &MessageView, forms: &mut Vec<String>) -> gtk::Widget {
        if m.user {
            return self.user_turn(shell, m);
        }
        let reply = column(8);
        for b in &m.blocks {
            if let Some(w) = self.block(shell, b, forms) {
                reply.append(&w);
            }
        }
        reply.upcast()
    }

    /// Yours: in a bubble on the right, its @references in their colour; the revert button fading in beside it.
    fn user_turn(&self, shell: &Rc<Shell>, m: &MessageView) -> gtk::Widget {
        let Some(Block::User { at, text, refs, quote }) = m.blocks.first() else {
            return column(0).upcast();
        };
        let bubble = column(6);
        bubble.add_css_class("user-bubble");
        bubble.set_halign(gtk::Align::End);
        if let Some(q) = quote {
            bubble.append(&caption(q, &["quote-in-bubble"]));
        }
        if refs.is_empty() {
            bubble.append(&markdown(text));
        } else {
            let mut markup = String::new();
            let mut from = 0;
            for (_, start, end) in refs {
                markup.push_str(&glib::markup_escape_text(&text[from..*start]));
                // (drawn without its @, as the Python app's bubble has it)
                let start = &if text[*start..].starts_with('@') { start + 1 } else { *start };
                markup.push_str(&format!(
                    "<span foreground=\"{}\" background=\"#2f8f7224\" weight=\"bold\">{}</span>",
                    client_core::meta::REF_COLOR,
                    glib::markup_escape_text(&text[*start..*end])
                ));
                from = *end;
            }
            markup.push_str(&glib::markup_escape_text(&text[from..]));
            let l = paragraph("");
            l.set_markup(&markup);
            l.set_selectable(true);
            bubble.append(&l);
        }
        let row = gtk::Box::builder().spacing(6).margin_start(28).halign(gtk::Align::End).build();
        let revert = gtk::Button::builder()
            .icon_name("edit-undo-symbolic")
            .tooltip_text(say("chat_turns.revert", &[]))
            .valign(gtk::Align::End)
            .opacity(0.0)
            .css_classes(["flat", "circular", "revert-turn"])
            .build();
        revert.set_sensitive(self.core().is_some_and(|c| c.borrow().can_revert()));
        let hover = gtk::EventControllerMotion::new();
        let r = revert.clone();
        hover.connect_enter(move |_, _, _| r.set_opacity(1.0));
        let r = revert.clone();
        hover.connect_leave(move |_| r.set_opacity(0.0));
        row.add_controller(hover);
        let at = *at;
        crate::app::clicked(&revert, shell, move |shell| {
            let draft = shell.meta.box_text();
            if let Some(c) = shell.meta.core() {
                c.borrow_mut().revert_to(at, &draft);
            }
            pump(shell);
        });
        row.append(&revert);
        row.append(&bubble);
        row.upcast()
    }

    fn block(&self, shell: &Rc<Shell>, b: &Block, forms: &mut Vec<String>) -> Option<gtk::Widget> {
        Some(match b {
            Block::User { .. } => return None,
            Block::Warned(t) => caption(t, &["dim-label"]).upcast(),
            Block::Prose(t) => markdown(t).upcast(),
            Block::Tool(t) => self.tool_card(shell, t).upcast(),
            Block::Changes { caption: said, rows, batch, hunks } => {
                self.change_box(shell, said, rows, batch, hunks).upcast()
            }
            Block::Setting(s) => self.setting_box(shell, s),
            Block::Rows(rows) => {
                let list = boxed_list();
                for r in rows {
                    let row = adw::ActionRow::builder()
                        .title(glib::markup_escape_text(&r.title))
                        .subtitle(glib::markup_escape_text(&r.subtitle))
                        .activatable(true)
                        .build();
                    row.add_prefix(&gtk::Image::from_icon_name(&r.icon));
                    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                    let item = r.open.clone();
                    let weak = Rc::downgrade(shell);
                    row.connect_activated(move |_| {
                        if let Some(shell) = weak.upgrade() {
                            shell.open(item.clone());
                        }
                    });
                    list.append(&row);
                }
                ui(list.upcast())
            }
            Block::Changelog(entries) => {
                let list = boxed_list();
                for (commit, when, subject) in entries {
                    list.append(
                        &adw::ActionRow::builder()
                            .title(glib::markup_escape_text(subject))
                            .subtitle(format!("{when} · {commit}"))
                            .build(),
                    );
                }
                ui(list.upcast())
            }
            Block::Button(bv) => {
                let btn = gtk::Button::builder()
                    .label(&bv.label)
                    .halign(gtk::Align::Start)
                    .css_classes(["meta-ui"])
                    .build();
                if bv.destructive {
                    btn.add_css_class("destructive-action");
                }
                let press = bv.press.clone();
                crate::app::clicked(&btn, shell, move |shell| press_button(shell, &press));
                btn.upcast()
            }
            Block::Form(f) => {
                forms.push(f.id.clone());
                self.form_card(shell, f)
            }
            Block::Compaction { state, said } => {
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                line.append(&gtk::Image::from_icon_name(if state == "running" {
                    "content-loading-symbolic"
                } else {
                    "view-list-symbolic"
                }));
                line.append(&caption(said, &["dim-label"]));
                line.upcast()
            }
            Block::Error(t) => {
                let l = paragraph(t);
                l.add_css_class("error");
                l.set_selectable(true);
                l.upcast()
            }
            Block::Ask { id, text, code, yes } => {
                let card = column(8);
                card.add_css_class("tool-card");
                card.add_css_class("asking");
                card.append(&paragraph(text));
                if let Some(code) = code {
                    card.append(&code_block("", code));
                }
                let row = gtk::Box::builder().spacing(6).halign(gtk::Align::End).build();
                let deny = gtk::Button::with_label(&say("common.deny", &[]));
                let allow = gtk::Button::builder().label(yes).css_classes(["suggested-action"]).build();
                for (btn, ok) in [(&deny, false), (&allow, true)] {
                    let id = *id;
                    crate::app::clicked(btn, shell, move |shell| {
                        if let Some(c) = shell.meta.core() {
                            c.borrow_mut().answer(id, ok);
                        }
                        pump(shell);
                    });
                    row.append(btn);
                }
                card.append(&row);
                card.upcast()
            }
        })
    }

    /// A batch's buttons: Keep while any's marked, Undo all of them; Redo once they're undone.
    fn batch_controls(&self, shell: &Rc<Shell>, batch: &Batch) -> gtk::Box {
        let row = gtk::Box::builder().spacing(2).valign(gtk::Align::Center).build();
        let mut buttons: Vec<(&str, String, u8)> = Vec::new();
        if batch.keep {
            buttons.push(("object-select-symbolic", say("meta.keep", &[]), 0));
        }
        if batch.undo {
            buttons.push(("edit-undo-symbolic", say("common.undo", &[]), 1));
        } else if batch.redo {
            buttons.push(("edit-redo-symbolic", say("common.redo", &[]), 2));
        }
        for (icon, tip, what) in buttons {
            let btn = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(&tip)
                .valign(gtk::Align::Center)
                .css_classes(["flat", "meta-batch"])
                .build();
            let ids = batch.ids.clone();
            crate::app::clicked(&btn, shell, move |shell| {
                if let Some(c) = shell.meta.core() {
                    let mut c = c.borrow_mut();
                    match what {
                        0 => c.keep(&ids),
                        1 => {
                            c.undo_many(&ids, true);
                        }
                        _ => {
                            c.redo_many(&ids, true);
                        }
                    }
                }
                pump(shell);
            });
            row.append(&btn);
        }
        row
    }

    /// What lights in the left bar as the pointer's over a change's card.
    fn hover_lights(&self, shell: &Rc<Shell>, card: &gtk::Box, batch: &Batch) {
        if batch.is_empty() {
            return;
        }
        let hover = gtk::EventControllerMotion::new();
        let light = |on: bool| {
            let ids = batch.ids.clone();
            let weak = Rc::downgrade(shell);
            move || {
                let Some(shell) = weak.upgrade() else { return };
                if let Some(c) = shell.meta.core() {
                    c.borrow_mut().light(&ids, on);
                }
                pump(&shell);
            }
        };
        let on = light(true);
        hover.connect_enter(move |_, _, _| on());
        let off = light(false);
        hover.connect_leave(move |_| off());
        card.add_controller(hover);
    }

    fn hunks(&self, hunks: &[Hunk], dim: bool) -> Option<gtk::Box> {
        if hunks.is_empty() {
            return None;
        }
        let b = column(6);
        b.set_margin_top(6);
        for h in hunks {
            b.append(&diff_block(h));
        }
        if dim {
            b.add_css_class("dim-label");
        }
        Some(b)
    }

    /// A tool card as the chat has one: its name, what it was for, an edit's hunks or Input (Code), Output; a
    /// spinner while it runs, red if it failed; a call that changed things, its batch's buttons.
    fn tool_card(&self, shell: &Rc<Shell>, t: &ToolView) -> gtk::Box {
        let card = column(0);
        card.add_css_class("tool-card");
        if t.state == "error" || t.state == "interrupted" {
            card.add_css_class("error");
        }
        let grid = gtk::Grid::new();
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = gtk::Label::builder().xalign(0.0).build();
        title.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(&t.title)));
        let toggles = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let header = gtk::Label::builder()
            .label(&t.summary)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        if t.batch.undone && !t.batch.is_empty() {
            header.add_css_class("dim-label");
        }
        line.append(&title);
        line.append(&toggles);
        line.append(&header);
        grid.attach(&line, 0, 0, 1, 1);
        card.append(&grid);
        // (an edit's Input: its hunks, old on red and new on green, rather than its arguments)
        if let Some(h) = self.hunks(&t.hunks, t.batch.undone && !t.batch.is_empty()) {
            let word = t.input.as_ref().map_or_else(|| say("meta.input", &[]), |(w, _, _)| w.clone());
            disclosure(&toggles, &grid, 1, &word, h.upcast());
        } else if let Some((word, text, lang)) = &t.input {
            disclosure(&toggles, &grid, 1, word, code_block(lang, text).upcast());
        }
        if let Some((word, text)) = &t.output {
            disclosure(&toggles, &grid, 2, word, code_block("", text).upcast());
        }
        if !t.batch.is_empty() {
            card.set_tooltip_text(Some(&t.batch.labels.join("\n")));
            line.append(&self.batch_controls(shell, &t.batch));
            self.hover_lights(shell, &card, &t.batch);
        }
        if t.state == "running" {
            line.append(
                &gtk::Spinner::builder()
                    .spinning(true)
                    .width_request(16)
                    .height_request(16)
                    .valign(gtk::Align::Center)
                    .build(),
            );
        }
        card
    }

    /// Chats a call changed: what it did and its buttons, then each chat, painted as the left bar marks it.
    fn change_box(&self, shell: &Rc<Shell>, said: &str, rows: &[MarkRow], batch: &Batch, hunks: &[Hunk]) -> gtk::Box {
        let card = column(6);
        card.add_css_class("tool-card");
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let label = paragraph(said);
        label.set_hexpand(true);
        if batch.undone {
            label.add_css_class("dim-label");
        }
        line.append(&label);
        if !batch.is_empty() {
            line.append(&self.batch_controls(shell, batch));
        }
        card.append(&line);
        let items = column(0);
        for r in rows {
            let l = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let name = gtk::Label::builder()
                .label(&r.name)
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            if r.live {
                name.add_css_class(&format!("mark-{}", r.how));
            }
            l.append(&name);
            if !r.note.is_empty() {
                l.append(&gtk::Label::builder().label(&r.note).xalign(0.0).css_classes(["meta-note"]).build());
            }
            let item = gtk::Button::builder()
                .child(&l)
                .halign(gtk::Align::Start)
                .tooltip_text(say("meta.open_item", &[("name", r.name.as_str().into())]))
                .css_classes(["flat", "meta-item"])
                .build();
            let open = r.open.clone();
            let removed = r.how == "removed";
            crate::app::clicked(&item, shell, move |shell| match &open {
                Some(item) => shell.open(item.clone()),
                None if removed => shell.toast("It's in Baude's trash: undo brings it back"),
                None => {}
            });
            items.append(&item);
        }
        card.append(&items);
        if let Some(h) = self.hunks(hunks, batch.undone) {
            card.append(&h);
        }
        self.hover_lights(shell, &card, batch);
        card
    }

    /// A setting's row under a reply, as Settings has it (hollow, outlined), to go on adjusting it; what it was before
    /// and the change's Undo (Redo) on it. An access rule's: a row each host (those it changed).
    fn setting_box(&self, shell: &Rc<Shell>, s: &SettingView) -> gtk::Widget {
        let list = boxed_list();
        if let Some(rule) = s.name.strip_prefix("access_") {
            for (host, name, said) in &s.hosts {
                const CHOICES: [&str; 3] = ["everybody", "nobody", "chosen"];
                let row = adw::ComboRow::builder()
                    .title(glib::markup_escape_text(&s.title))
                    .subtitle(glib::markup_escape_text(name))
                    .build();
                row.set_model(Some(&gtk::StringList::new(&CHOICES)));
                self.syncing.set(true);
                row.set_selected(CHOICES.iter().position(|c| said.starts_with(c)).unwrap_or(0) as u32);
                self.syncing.set(false);
                let (rule, host) = (rule.to_owned(), host.clone());
                let weak = Rc::downgrade(shell);
                row.connect_selected_notify(move |row| {
                    let Some(shell) = weak.upgrade() else { return };
                    if shell.meta.syncing.get() {
                        return;
                    }
                    if let Some(c) = shell.meta.core() {
                        tools::access_row_set(&c.borrow(), &rule, &host, CHOICES[row.selected() as usize]);
                    }
                });
                list.append(&row);
            }
            return ui(list.upcast());
        }
        let name = s.name.clone();
        let weak = Rc::downgrade(shell);
        let set = move |value: Value| {
            let Some(shell) = weak.upgrade() else { return };
            if shell.meta.syncing.get() {
                return;
            }
            if let Some(c) = shell.meta.core() {
                tools::row_set(&mut c.borrow_mut(), &name, &value);
            }
            pump(&shell);
        };
        let title = glib::markup_escape_text(&s.title).to_string();
        self.syncing.set(true);
        let (row, action): (adw::PreferencesRow, adw::ActionRow) = match &s.takes {
            Takes::Choice(values) => {
                let labels: Vec<String> = values
                    .iter()
                    .map(|v| s.labels.iter().find(|(k, _)| k == v).map(|(_, l)| l.clone()).unwrap_or_else(|| v.clone()))
                    .collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                let row = adw::ComboRow::builder().title(&title).build();
                row.set_model(Some(&gtk::StringList::new(&refs)));
                let now = s.value.as_str().map(str::to_owned).unwrap_or_else(|| s.value.to_string());
                row.set_selected(values.iter().position(|v| *v == now).unwrap_or(0) as u32);
                let values = values.clone();
                row.connect_selected_notify(move |row| {
                    if let Some(v) = values.get(row.selected() as usize) {
                        set(json!(v));
                    }
                });
                (row.clone().upcast(), row.upcast())
            }
            Takes::Range(lo, hi) => {
                // (theming.settings_size: the zoom's steps of 0.1, one digit)
                let row = adw::SpinRow::with_range(*lo, *hi, 0.1);
                row.set_title(&title);
                row.set_digits(1);
                row.set_value(s.value.as_f64().unwrap_or(1.0));
                row.connect_value_notify(move |row| set(json!(row.value())));
                (row.clone().upcast(), row.upcast())
            }
            Takes::Bool => {
                let row = adw::SwitchRow::builder().title(&title).build();
                row.set_active(s.value == true);
                row.connect_active_notify(move |row| set(json!(row.is_active())));
                (row.clone().upcast(), row.upcast())
            }
        };
        self.syncing.set(false);
        if let Some(sub) = &s.subtitle {
            action.set_subtitle(&glib::markup_escape_text(sub));
        } else if !s.note.is_empty() {
            action.set_subtitle(&glib::markup_escape_text(&s.note));
        }
        if !s.batch.is_empty() {
            action.add_suffix(&self.batch_controls(shell, &s.batch));
        }
        if let Some(t) = &s.tooltip {
            row.set_tooltip_text(Some(t));
        }
        list.append(&row);
        ui(list.upcast())
    }

    // ---------------------------------------------------------------- forms

    /// A form's card: its heading, what it says, its fields, what's wrong, Cancel and its own button; submitted or
    /// cancelled, what came of it. Kept (by its id) as the conversation's drawn again. Right-click: Pin, Unpin.
    fn form_card(&self, shell: &Rc<Shell>, f: &FormView) -> gtk::Widget {
        if let Some((w, parts)) = self.forms.borrow().get(&f.id).cloned() {
            if let Some(parent) = w.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) {
                parent.remove(&w);
            }
            form_looks(&parts, f);
            return w;
        }
        let card = column(8);
        card.add_css_class("meta-form");
        card.append(&gtk::Label::builder().label(&f.heading).xalign(0.0).wrap(true).css_classes(["heading"]).build());
        if !f.body.is_empty() {
            card.append(&caption(&f.body, &["dim-label"]));
        }
        let grid = gtk::Grid::builder().row_spacing(8).column_spacing(12).build();
        for (i, field) in f.fields.iter().enumerate() {
            let name = gtk::Label::builder()
                .label(&field.label)
                .xalign(1.0)
                .valign(if field.kind == FieldKind::Long { gtk::Align::Start } else { gtk::Align::Center })
                .css_classes(["dim-label"])
                .build();
            let id = f.id.clone();
            let fname = field.name;
            let weak = Rc::downgrade(shell);
            let edited = move |value: String| {
                if let Some(shell) = weak.upgrade() {
                    shell.meta.form_edited(&id, fname, &value);
                }
            };
            let widget: gtk::Widget = match &field.kind {
                FieldKind::Text(placeholder) => {
                    let e = gtk::Entry::builder()
                        .text(&field.value)
                        .placeholder_text(placeholder)
                        .hexpand(true)
                        .build();
                    e.connect_changed(move |e| edited(e.text().to_string()));
                    let id = f.id.clone();
                    let weak = Rc::downgrade(shell);
                    e.connect_activate(move |_| {
                        if let Some(shell) = weak.upgrade() {
                            shell.meta.form_do(&shell, &id, true);
                        }
                    });
                    e.upcast()
                }
                FieldKind::Choice(choices) => {
                    let labels: Vec<&str> = choices.iter().map(|c| c.1.as_str()).collect();
                    let dd = gtk::DropDown::from_strings(&labels);
                    dd.set_hexpand(true);
                    dd.set_selected(choices.iter().position(|c| c.0 == field.value).unwrap_or(0) as u32);
                    let values: Vec<(String, String)> = choices.iter().map(|c| (c.0.clone(), c.2.clone())).collect();
                    let tip = |dd: &gtk::DropDown, values: &[(String, String)]| {
                        let at = values.get(dd.selected() as usize);
                        dd.set_tooltip_text(at.filter(|(v, s)| !s.is_empty() && s != v).map(|(_, s)| s.as_str()));
                    };
                    tip(&dd, &values);
                    dd.connect_selected_notify(move |dd| {
                        tip(dd, &values);
                        if let Some((v, _)) = values.get(dd.selected() as usize) {
                            edited(v.clone());
                        }
                    });
                    dd.upcast()
                }
                FieldKind::Long => {
                    let tv = gtk::TextView::builder()
                        .wrap_mode(gtk::WrapMode::WordChar)
                        .accepts_tab(false)
                        .top_margin(6)
                        .bottom_margin(6)
                        .left_margin(8)
                        .right_margin(8)
                        .build();
                    tv.buffer().set_text(&field.value);
                    tv.buffer().connect_changed(move |b| edited(b.text(&b.start_iter(), &b.end_iter(), true).to_string()));
                    gtk::ScrolledWindow::builder()
                        .child(&tv)
                        .min_content_height(96)
                        .hscrollbar_policy(gtk::PolicyType::Never)
                        .hexpand(true)
                        .css_classes(["card"])
                        .build()
                        .upcast()
                }
            };
            // (a form of one field: just it, as the app's own dialog has it; its placeholder says what it is)
            if f.fields.len() == 1 {
                widget.set_hexpand(true);
                grid.attach(&widget, 0, i as i32, 2, 1);
            } else {
                grid.attach(&name, 0, i as i32, 1, 1);
                grid.attach(&widget, 1, i as i32, 1, 1);
            }
        }
        card.append(&grid);
        let wrong = caption("", &["error"]);
        card.append(&wrong);
        let said = caption("", &["dim-label"]);
        card.append(&said);
        let buttons = gtk::Box::builder().spacing(6).halign(gtk::Align::End).build();
        let cancel = gtk::Button::with_label(&say("common.cancel", &[]));
        let go = gtk::Button::builder().label(&f.verb).css_classes(["suggested-action"]).build();
        buttons.append(&cancel);
        buttons.append(&go);
        card.append(&buttons);
        for (btn, submit) in [(&cancel, false), (&go, true)] {
            let id = f.id.clone();
            crate::app::clicked(btn, shell, move |shell| shell.meta.form_do(shell, &id, submit));
        }
        let menu = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let id = f.id.clone();
        let weak = Rc::downgrade(shell);
        let held = card.clone();
        menu.connect_pressed(move |_, _, x, y| {
            if let Some(shell) = weak.upgrade() {
                shell.meta.form_menu(&held, &id, x, y);
            }
        });
        card.add_controller(menu);
        let parts = FormParts { wrong, said, go, buttons, fields: grid.upcast(), card: card.clone() };
        form_looks(&parts, f);
        self.forms.borrow_mut().insert(f.id.clone(), (card.clone().upcast(), parts));
        card.upcast()
    }

    /// A field typed in: kept, and the card's what's-wrong and button as it is now (not drawn again: the focus stays).
    fn form_edited(&self, id: &str, field: &str, value: &str) {
        let Some(core) = self.core() else { return };
        core.borrow_mut().form_edit(id, field, value);
        core.borrow_mut().take_effects();
        self.form_sync(id);
    }

    fn form_sync(&self, id: &str) {
        let Some(core) = self.core() else { return };
        let c = core.borrow();
        let spec = forms::all_specs(&c).into_iter().find(|s| s["id"] == id);
        if let (Some(spec), Some((_, parts))) = (spec, self.forms.borrow().get(id)) {
            form_looks(parts, &forms::view(&c, &spec));
        }
    }

    fn form_do(&self, shell: &Rc<Shell>, id: &str, submit: bool) {
        let Some(core) = self.core() else { return };
        if submit {
            core.borrow_mut().form_submit(id);
        } else {
            core.borrow_mut().form_cancel(id);
        }
        self.form_sync(id);
        pump(shell);
    }

    fn form_menu(&self, card: &gtk::Box, id: &str, x: f64, y: f64) {
        let Some(core) = self.core() else { return };
        let spec = forms::all_specs(&core.borrow()).into_iter().find(|s| s["id"] == id);
        let Some(spec) = spec.filter(|s| s["state"].as_str().unwrap_or("open") == "open") else { return };
        let pinned = spec["pinned"].as_bool().unwrap_or(true);
        let pop = gtk::Popover::builder().has_arrow(false).build();
        let btn = gtk::Button::builder()
            .label(if pinned { say("meta.unpin", &[]) } else { say("meta.pin", &[]) })
            .css_classes(["flat"])
            .build();
        let id = id.to_owned();
        let p = pop.clone();
        btn.connect_clicked(move |_| {
            p.popdown();
            core.borrow_mut().form_pin(&id, !pinned);
            core.borrow_mut().take_effects();
        });
        pop.set_child(Some(&btn));
        pop.set_parent(card);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
    }

    /// The form pinned over the conversation's top: the last one open and pinned whose place has gone up past the
    /// pane's top (a gap its height kept there); none once its place is back in view.
    fn place_pins(&self) {
        let Some(core) = self.core() else { return };
        let want = forms::pinnable(&core.borrow());
        let top = |w: &gtk::Widget| {
            w.compute_point(&self.scroller, &gtk::graphene::Point::new(0.0, 0.0)).map(|p| p.y())
        };
        let current = self.pinned.borrow().clone();
        if let Some((id, gap)) = current {
            let keep = want.as_deref() == Some(id.as_str()) && top(gap.upcast_ref()).is_some_and(|y| y < 8.0);
            if keep {
                return;
            }
            if let Some((w, _)) = self.forms.borrow().get(&id) {
                self.pins.remove(w);
                w.remove_css_class("meta-pinned");
                if let Some(slot) = gap.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) {
                    slot.insert_child_after(w, Some(&gap));
                    slot.remove(&gap);
                }
            }
            *self.pinned.borrow_mut() = None;
        }
        let Some(id) = want else { return };
        let forms = self.forms.borrow();
        let Some((w, _)) = forms.get(&id) else { return };
        let Some(slot) = w.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) else { return };
        if top(w).is_some_and(|y| y < 8.0) && w.height() > 0 {
            let gap = gtk::Box::builder().height_request(w.height()).build();
            slot.insert_child_after(&gap, Some(w));
            slot.remove(w);
            w.add_css_class("meta-pinned");
            self.pins.append(w);
            *self.pinned.borrow_mut() = Some((id, gap));
        }
    }

    // ---------------------------------------------------------------- the box and its @ list

    pub fn box_text(&self) -> String {
        let b = self.input.buffer();
        b.text(&b.start_iter(), &b.end_iter(), true).to_string()
    }

    /// What's typed after an @ before the cursor (spaces allowed, up to 40 characters), and where its @ is.
    fn ref_query(&self) -> Option<(String, i32)> {
        let b = self.input.buffer();
        let cursor = b.iter_at_mark(&b.get_insert());
        let mut line_start = cursor;
        line_start.set_line_offset(0);
        let before = b.text(&line_start, &cursor, true).to_string();
        let at = before.rfind('@')?;
        let ok_before = before[..at].chars().last().is_none_or(|c| c.is_whitespace() || c == '(');
        let query = &before[at + 1..];
        (ok_before && query.chars().count() <= 40)
            .then(|| (query.to_owned(), line_start.offset() + before[..at].chars().count() as i32))
    }

    fn refs_look(&self) {
        let Some(core) = self.core() else { return };
        let Some((query, _)) = self.ref_query() else {
            self.refs.popdown();
            return;
        };
        let found = tools::search_refs(&core.borrow(), &query, 8);
        while let Some(r) = self.refs_list.first_child() {
            self.refs_list.remove(&r);
        }
        if found.is_empty() {
            self.refs.popdown();
            return;
        }
        for it in &found {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            line.append(&gtk::Image::from_icon_name(it.icon.as_deref().unwrap_or("mail-attachment-symbolic")));
            let words = column(0);
            words.append(&gtk::Label::builder().label(&it.surface).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build());
            words.append(&caption(&it.summary, &["dim-label"]));
            line.append(&words);
            margins(&line, 6, 4);
            self.refs_list.append(&line);
        }
        if let Some(first) = self.refs_list.row_at_index(0) {
            self.refs_list.select_row(Some(&first));
        }
        *self.refs_found.borrow_mut() = found;
        self.refs.popup();
    }

    fn refs_key(&self, key: gdk::Key) -> bool {
        let n = self.refs_found.borrow().len() as i32;
        let at = self.refs_list.selected_row().map_or(0, |r| r.index());
        match key {
            gdk::Key::Up | gdk::Key::Down => {
                let to = (at + if key == gdk::Key::Up { -1 } else { 1 }).rem_euclid(n.max(1));
                if let Some(r) = self.refs_list.row_at_index(to) {
                    self.refs_list.select_row(Some(&r));
                }
                true
            }
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::Tab => {
                self.refs_pick(at as usize);
                true
            }
            gdk::Key::Escape => {
                self.refs.popdown();
                true
            }
            _ => false,
        }
    }

    /// An @ list's item picked: what's typed after the @ replaced by its name, and a space.
    fn refs_pick(&self, at: usize) {
        let Some(it) = self.refs_found.borrow().get(at).cloned() else { return };
        let Some((_, start)) = self.ref_query() else { return };
        let b = self.input.buffer();
        let mut from = b.iter_at_offset(start + 1);
        let mut to = b.iter_at_mark(&b.get_insert());
        b.delete(&mut from, &mut to);
        let mut here = b.iter_at_offset(start + 1);
        b.insert(&mut here, &format!("{} ", it.surface));
        self.refs.popdown();
    }

    // ---------------------------------------------------------------- find

    /// Ctrl+F's text found in the conversation: the first match (next: the one after the last) selected and shown.
    fn find_text(&self, text: &str, next: bool) {
        let text = text.to_lowercase();
        if text.is_empty() {
            return;
        }
        fn walk(w: &gtk::Widget, out: &mut Vec<gtk::Label>) {
            if let Some(l) = w.downcast_ref::<gtk::Label>() {
                out.push(l.clone());
            }
            let mut c = w.first_child();
            while let Some(x) = c {
                walk(&x, out);
                c = x.next_sibling();
            }
        }
        let mut labels = Vec::new();
        walk(self.transcript.upcast_ref(), &mut labels);
        let start = if next {
            labels.iter().position(|l| l.selection_bounds().is_some_and(|(a, b)| a != b)).map_or(0, |i| i + 1)
        } else {
            0
        };
        let order = labels.iter().skip(start).chain(labels.iter().take(start));
        let found = order.clone().find(|l| l.text().to_lowercase().contains(&text)).cloned();
        for l in &labels {
            if l.is_selectable() {
                l.select_region(0, 0);
            }
        }
        if let Some(l) = found {
            let lower = l.text().to_lowercase();
            let at = lower.find(&text).unwrap_or(0);
            let chars = lower[..at].chars().count() as i32;
            l.set_selectable(true);
            l.select_region(chars, chars + text.chars().count() as i32);
            if let Some(p) = l.compute_point(&self.transcript, &gtk::graphene::Point::new(0.0, 0.0)) {
                self.stick.set(false);
                self.scroller.vadjustment().set_value((p.y() as f64 - 40.0).max(0.0));
            }
        }
    }

    /// A scene's --do for Meta: type:TEXT (in the box), busy[:TEXT] (asked, Meta at work: the dots, Meta shell's
    /// bar), reply:TEXT (Meta answered), form:NAME (a form brought up), act:GROUP (Meta made a group), send:TEXT (sent
    /// to Meta's session, the fake claude).
    pub fn scene_do(&self, shell: &Rc<Shell>, what: &str) {
        let Some(core) = self.core() else { return };
        let (name, value) = what.split_once(':').unwrap_or((what, ""));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        let idle = |shell: &Rc<Shell>| {
            shell.meta.busy.set(false);
            shell.meta.dots.set_visible(false);
            shell.meta_shell.busy(shell, false);
        };
        match name {
            "type" => self.input.buffer().set_text(value),
            "busy" => {
                if !value.is_empty() {
                    core.borrow_mut().store.messages.push(json!({"role": "user", "text": value, "t": now}));
                    core.borrow_mut().push_effect(Effect::Redraw);
                }
                self.busy.set(true);
                self.dots.set_visible(true);
                shell.meta_shell.busy(shell, true);
            }
            "reply" => {
                core.borrow_mut().store.messages.push(json!({"role": "meta", "text": value, "t": now}));
                core.borrow_mut().push_effect(Effect::Redraw);
                pump(shell);
                idle(shell);
            }
            "form" => {
                forms::scene_form(&mut core.borrow_mut(), value, "Here's the form.");
                pump(shell);
                idle(shell);
            }
            "act" => {
                {
                    let mut c = core.borrow_mut();
                    c.turn = Some(client_core::meta::core::Turn::default());
                    if let Err(e) = tools::handle(&mut c, "make_group", &json!({"name": value})) {
                        eprintln!("baude: scene act: {e}");
                    }
                    let turn = c.turn.take().unwrap_or_default();
                    c.store.messages.push(json!({"role": "meta", "text": format!("Made the group {value}."), "t": now, "actions": turn.actions}));
                    c.push_effect(Effect::Redraw);
                }
                pump(shell);
                idle(shell);
            }
            "select-all" => self.select.select_all(),
            "send" => {
                self.input.buffer().set_text(value);
                submit(shell);
            }
            _ => {}
        }
        pump(shell);
    }
}

fn boxed_list() -> gtk::ListBox {
    gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build()
}

fn ui(w: gtk::Widget) -> gtk::Widget {
    w.add_css_class("meta-ui");
    w
}

fn form_looks(parts: &FormParts, f: &FormView) {
    let open = f.open();
    parts.fields.set_sensitive(open);
    parts.buttons.set_visible(open);
    parts.go.set_sensitive(f.ready);
    parts.wrong.set_text(f.wrong.as_deref().unwrap_or(""));
    parts.wrong.set_visible(f.wrong.is_some());
    parts.said.set_text(f.said.as_deref().unwrap_or(""));
    parts.said.set_visible(!open && f.said.is_some());
    parts.card.set_tooltip_text(f.tooltip.as_deref());
}

/// An edit's hunk as the chat shows one: what it replaces on red, then what it puts in on green.
fn diff_block(h: &Hunk) -> gtk::Box {
    let b = column(0);
    b.add_css_class("codeblock");
    if let Some(path) = &h.path {
        b.append(&caption(path, &["dim-label", "tool-path"]));
    }
    for (text, class, sign) in [(&h.old, "diff-old", "-"), (&h.new, "diff-new", "+")] {
        for line in text.lines() {
            b.append(
                &gtk::Label::builder()
                    .label(format!("{sign} {line}"))
                    .xalign(0.0)
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .selectable(true)
                    .css_classes(["mono", class])
                    .build(),
            );
        }
    }
    b
}

/// A toggle on a card's line opening what it was given or gave back (widgets.Disclosure, button=True).
fn disclosure(toggles: &gtk::Box, grid: &gtk::Grid, row: i32, word: &str, child: gtk::Widget) {
    let button = gtk::ToggleButton::builder()
        .label(word)
        .valign(gtk::Align::Center)
        .focus_on_click(false)
        .css_classes(["tool-toggle"])
        .build();
    toggles.append(&button);
    let reveal = gtk::Revealer::builder().child(&child).reveal_child(false).build();
    grid.attach(&reveal, 0, row, 1, 1);
    button.connect_toggled(move |b| reveal.set_reveal_child(b.is_active()));
}

fn install_css() {
    thread_local! { static DONE: Cell<bool> = const { Cell::new(false) }; }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    match baude_theme::css_template(include_str!("meta.css")) {
        Ok(css) => {
            provider.load_from_string(&css);
            crate::corners::hold(&css);
        }
        Err(e) => eprintln!("baude: Meta's CSS: {e}"),
    }
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
}

/// The box's text sent (or a revert's committed): cleared once it's taken.
pub fn submit(shell: &Rc<Shell>) {
    let Some(core) = shell.meta.core() else { return };
    let text = shell.meta.box_text();
    shell.meta.refs.popdown();
    let sent = core.borrow_mut().submit(&text);
    if sent {
        shell.meta.input.buffer().set_text("");
    }
    pump(shell);
}

/// A button show put under a reply, pressed.
fn press_button(shell: &Rc<Shell>, press: &Press) {
    match press {
        Press::PickHost(key) => shell.sidebar.pick_host(shell, key),
        Press::Trash(item) => {
            let title = shell
                .network
                .read(|app| app.session(item).map(client_core::desktop::chat_title))
                .unwrap_or_default();
            let host = shell.host_name(&item.host);
            let dlg = adw::AlertDialog::builder()
                .heading(say("trash.heading", &[("title", title.as_str().into())]))
                .body(say("trash.body", &[("where", say("trash.on_host", &[("host", host.as_str().into())]).as_str().into())]))
                .default_response("cancel")
                .close_response("cancel")
                .build();
            dlg.add_response("cancel", &say("common.cancel", &[]));
            dlg.add_response("trash", &say("trash.move", &[]));
            dlg.set_response_appearance("trash", adw::ResponseAppearance::Destructive);
            let item = item.clone();
            let weak = Rc::downgrade(shell);
            dlg.connect_response(None, move |_, response| {
                let Some(shell) = weak.upgrade() else { return };
                if response != "trash" {
                    return;
                }
                if let Some(client) = shell.network.client(&item.host) {
                    let id = item.id.clone();
                    tokio::spawn(async move {
                        let _ = tools::ask_host(&client, json!({"op": "delete", "session": id}), "deleted").await;
                    });
                }
            });
            dlg.present(Some(&shell.window));
        }
    }
}

/// What Meta's core left to do, done: drawn again, a chat opened, a toast, the box set, the sidebar's marks.
pub fn pump(shell: &Rc<Shell>) {
    let Some(core) = shell.meta.core() else { return };
    let effects = core.borrow_mut().take_effects();
    let mut draw = false;
    for e in effects {
        match e {
            Effect::Redraw | Effect::RedrawLive => draw = true,
            Effect::MarksChanged => {
                shell.sidebar.meta_marks(shell);
                draw = true;
            }
            Effect::Light { keys, on } => shell.sidebar.light(shell, &keys, on),
            Effect::OpenChat(item) => shell.open(item),
            Effect::PickHost(key) => shell.sidebar.pick_host(shell, &key),
            Effect::Trash(item) => press_button(shell, &Press::Trash(item)),
            Effect::Toast(said) => shell.toast(&said),
            Effect::Notify(said) => shell.notify_meta(&said),
            Effect::SetBox(text) => shell.meta.input.buffer().set_text(&text),
            Effect::FocusBox => {
                shell.meta.input.grab_focus();
            }
            Effect::Busy(b) => {
                shell.meta.busy.set(b);
                shell.meta.dots.set_visible(b);
                shell.meta_shell.busy(shell, b);
            }
            Effect::SettingChanged(_) => shell.refresh(),
        }
    }
    if draw {
        shell.meta.draw(shell);
        shell.meta_shell.refresh(shell);
    } else {
        shell.meta.chrome(&core);
    }
}
