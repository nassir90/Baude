//! The Side questions page (schema/ui/SideQuestions.panel.json): a box at the top, in its own pill as tall as the
//! other pages' empty lists, asks a new /btw question (Ctrl+Enter / ⌘Enter; nothing while it's empty); under it one
//! row per question, newest first, titled with its question, a spinner while it answers, its thread opening under its
//! line (⌄) or filling the page (⤢), on the inset's background, with its own box (Meta's) for follow-ups. Empty: only
//! the box (sidepanel's btw parts, sidequestion.SideQuestion).

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use adw::prelude::*;
use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    side_panel::{
        rows::Mark,
        side_questions::{self as core, SideQuestion},
    },
    state::HostItem,
};
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

use super::{PanelPage, expand::Expand, lists};
use crate::{app::Shell, chat, widgets::px};

const COMPOSER_PAD: i32 = 10;

/// A side question's box (composerview.Composer): its text, and its send button by the text's last line.
struct Composer {
    root: gtk::Box,
    input: gtk::TextView,
    send: gtk::Button,
}

fn composer(tip: &str) -> Composer {
    let (button, inset) = (px("composer.button"), px("composer.inset"));
    let input = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(COMPOSER_PAD)
        .bottom_margin(COMPOSER_PAD)
        .left_margin(COMPOSER_PAD)
        .right_margin(inset + button + COMPOSER_PAD)
        .accepts_tab(false)
        .vexpand(true)
        .css_classes(["zoomable"])
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .min_content_height(button + 2 * inset)
        .max_content_height(220)
        .propagate_natural_height(true)
        .hexpand(true)
        .vexpand(true)
        .child(&input)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::External)
        .build();
    // (its button by the text's last line, not the box's foot: over the text alone, the box under it as tall as
    // it's made)
    scroll.set_vexpand(false);
    let text = gtk::Overlay::builder()
        .child(&scroll)
        .hexpand(true)
        .valign(gtk::Align::Start)
        .build();
    let send = gtk::Button::builder()
        .icon_name("baude-return-symbolic")
        .tooltip_text(tip)
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .margin_end(inset)
        .margin_bottom(inset)
        .css_classes(["composer-send"])
        .build();
    let actions = gtk::Box::builder()
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .css_classes(["composer-actions"])
        .build();
    actions.append(&send);
    text.add_overlay(&actions);
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["card", "composer-box"])
        .build();
    root.append(&text);
    root.set_cursor_from_name(Some("text"));
    // (a click anywhere in it is in the text)
    let click = gtk::GestureClick::new();
    let focus = input.clone();
    click.connect_pressed(move |_, _, _, _| {
        focus.grab_focus();
    });
    root.add_controller(click);
    Composer { root, input, send }
}

fn text_of(view: &gtk::TextView) -> String {
    let buffer = view.buffer();
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), true)
        .to_string()
}

fn send_tip() -> String {
    let key = say(
        if cfg!(target_os = "macos") {
            "composer.send_key_mac"
        } else {
            "composer.send_key"
        },
        &[],
    );
    say("side_questions.ask_tip", &[("key", key.into())])
}

/// Whether a key press sends (Ctrl+Enter, ⌘Enter): Enter alone is a new line.
fn sends(key: gdk::Key, state: gdk::ModifierType) -> bool {
    client_core::keys::submits(
        matches!(key, gdk::Key::Return | gdk::Key::KP_Enter),
        state.contains(gdk::ModifierType::META_MASK),
        state.contains(gdk::ModifierType::CONTROL_MASK),
    )
}

/// One side question's row, kept while it's listed.
struct QuestionRow {
    row: gtk::ListBoxRow,
    status: gtk::Box,
    title: gtk::Label,
    toggle: gtk::Button,
    full: gtk::Button,
    reveal: gtk::Revealer,
    inside: gtk::Box,
    scroll: gtk::ScrolledWindow,
    body: gtk::Box,
    comp: gtk::Box,
    box_: Composer,
    foot: gtk::Box,
    dots: gtk::Label,
    meter: gtk::LevelBar,
    count: gtk::Label,
    drawn: RefCell<Vec<ChatBlock>>,
    syncing: Cell<bool>,
}

pub struct View {
    expand: Expand,
    ask: Composer,
    list: gtk::ListBox,
    status: gtk::Box,
    title: gtk::Label,
    back: gtk::Button,
    holder: gtk::Box,
    rows: RefCell<HashMap<(HostItem, u64), Rc<QuestionRow>>>,
    /// The row whose thread fills the page now.
    shown: RefCell<Option<Rc<QuestionRow>>>,
    chat: RefCell<Option<HostItem>>,
    syncing: Cell<bool>,
    shell: RefCell<std::rc::Weak<Shell>>,
}

impl View {
    pub fn new() -> Self {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // the box a new one's asked in, over the list in its own pill: at least as tall as the other pages' empty
        // lists (an unseen one under it, the box filling it), taller as more's typed
        let ask = composer(&send_tip());
        ask.root.add_css_class("side-question-ask");
        ask.send.set_sensitive(false);
        let ghost = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .opacity(0.)
            .can_target(false)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .css_classes(["boxed-list"])
            .build();
        ghost.set_placeholder(Some(&super::widgets::empty("")));
        let holder = gtk::Overlay::builder().child(&ghost).vexpand(false).build();
        holder.add_overlay(&ask.root);
        holder.set_measure_overlay(&ask.root, true);
        holder.set_margin_start(10);
        holder.set_margin_end(10 + px("gap.inside"));
        holder.set_margin_top(10);
        page.append(&holder);
        // (none asked: the list hidden, no empty line: its outline would draw a line under the box)
        let list = lists::list(None);
        list.set_visible(false);
        let scroll = lists::scrolled(&list);
        list.set_margin_end(10 + px("gap.inside"));
        page.append(&scroll);
        // a question's page: its row as its header (its status, its question, back where its ⤢ is)
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // (the frame's detail header, as a side question's row has it: its status only while it has one, its
        // question not bold, no line under it, each part where the row has it across)
        let header = super::widgets::detail_header(client_core::side_panel::BackTo::SideQuestions);
        let (status, title, back) = (
            header.status.clone(),
            header.title.clone(),
            header.back.clone(),
        );
        status.set_visible(false);
        title.remove_css_class("heading");
        back.add_css_class("side-question-full");
        header.root.set_spacing(12);
        header.root.set_margin_start(13);
        header.root.set_margin_end(7 + px("gap.inside"));
        header.root.set_margin_top(8);
        header.root.set_margin_bottom(8);
        if let Some(titles) = title.parent() {
            titles.set_margin_start(0);
        }
        let top = header.root;
        detail.append(&top);
        let holder = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .vexpand(true)
            .margin_top(6)
            .build();
        detail.append(&holder);
        Self {
            expand: Expand::new(&page, &detail),
            ask,
            list,
            status,
            title,
            back,
            holder,
            rows: RefCell::default(),
            shown: RefCell::default(),
            chat: RefCell::default(),
            syncing: Cell::new(false),
            shell: RefCell::default(),
        }
    }

    fn question_row(&self, item: &HostItem, q: &SideQuestion) -> Rc<QuestionRow> {
        let key = (item.clone(), q.key);
        if let Some(row) = self.rows.borrow().get(&key) {
            return Rc::clone(row);
        }
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let head = gtk::Box::builder()
            .spacing(12)
            .margin_start(12)
            .margin_end(6)
            .margin_top(8)
            .margin_bottom(8)
            .css_classes(["side-question-head"])
            .build();
        let status = lists::status_box(Mark::Running);
        status.set_visible(false);
        let title = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["title"])
            .build();
        let toggle = gtk::Button::builder()
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let full = gtk::Button::builder()
            .icon_name("window-maximize-symbolic")
            .tooltip_text("Open this side question in the whole panel")
            .valign(gtk::Align::Center)
            .css_classes(["flat", "side-question-full"])
            .build();
        head.append(&status);
        head.append(&title);
        head.append(&toggle);
        head.append(&full);
        rows.append(&head);
        // its thread and its box on the darker inside: under its line, or the page's whole
        let inside = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let inside = crate::app::inside(&inside, false)
            .downcast::<gtk::Box>()
            .unwrap();
        inside.set_margin_end(0);
        inside.set_margin_bottom(0);
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_start(12)
            .margin_end(12)
            .margin_top(12)
            .css_classes(["zoomable"])
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .child(
                &gtk::Viewport::builder()
                    .child(&body)
                    .vscroll_policy(gtk::ScrollablePolicy::Natural)
                    .build(),
            )
            .hscrollbar_policy(gtk::PolicyType::Never)
            .visible(false)
            .build();
        inside.append(&scroll);
        let comp = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(10)
            .margin_end(10)
            .margin_top(10)
            .margin_bottom(10)
            .build();
        let box_ = composer(&send_tip());
        comp.append(&box_.root);
        let foot = gtk::Box::builder()
            .spacing(12)
            .css_classes(["meta-foot"])
            .build();
        let dots = gtk::Label::builder()
            .label("•••")
            .xalign(0.)
            .visible(false)
            .build();
        let meter = gtk::LevelBar::builder()
            .min_value(0.)
            .max_value(1.)
            .valign(gtk::Align::Center)
            .width_request(110)
            .css_classes(["context-meter"])
            .build();
        let count = gtk::Label::builder()
            .label(say("context_usage.nothing", &[]))
            .css_classes(["context-count"])
            .build();
        let attrs = gtk::pango::AttrList::new();
        attrs.insert(gtk::pango::AttrFloat::new_scale(0.8));
        count.set_attributes(Some(&attrs));
        let gauge = gtk::Overlay::builder()
            .child(&meter)
            .hexpand(true)
            .halign(gtk::Align::End)
            .tooltip_text(say("context_usage.tooltip", &[]))
            .build();
        gauge.add_overlay(&count);
        foot.append(&dots);
        foot.append(&gauge);
        comp.append(&foot);
        inside.append(&comp);
        let reveal = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .build();
        rows.append(&reveal);
        let row = gtk::ListBoxRow::builder()
            .activatable(false)
            .child(&rows)
            .name(q.key.to_string())
            .css_classes(["side-question"])
            .build();
        let made = Rc::new(QuestionRow {
            row,
            status,
            title,
            toggle,
            full,
            reveal,
            inside,
            scroll,
            body,
            comp,
            box_,
            foot,
            dots,
            meter,
            count,
            drawn: RefCell::default(),
            syncing: Cell::new(false),
        });
        put_inside_row(&made, false);
        self.hook(item, q.key, &made);
        self.rows.borrow_mut().insert(key, Rc::clone(&made));
        made
    }

    fn hook(&self, item: &HostItem, key: u64, row: &Rc<QuestionRow>) {
        let shell = self.shell.borrow().clone();
        let edit = move |shell: &std::rc::Weak<Shell>, f: Box<dyn FnOnce(&mut SideQuestion)>| {
            if let Some(shell) = shell.upgrade() {
                lists::with(&shell, |chat, _, _| {
                    if let Some(q) = chat.questions.get(key) {
                        f(q);
                    }
                });
                shell.panel.refresh(&shell);
            }
        };
        let s = shell.clone();
        row.toggle
            .connect_clicked(move |_| edit(&s, Box::new(|q| q.expanded = !q.expanded)));
        let (s, expand, widget) = (shell.clone(), self.expand.clone(), row.row.clone());
        row.full.connect_clicked(move |_| {
            if let Some(shell) = s.upgrade() {
                expand.from_row(widget.upcast_ref());
                lists::with(&shell, |chat, _, _| chat.questions.shown = Some(key));
                shell.panel.refresh(&shell);
            }
        });
        // its own box: follow-ups (Ctrl+Enter), Esc stops its answer
        let (s, me) = (shell.clone(), Rc::downgrade(row));
        row.box_.input.buffer().connect_changed(move |buffer| {
            let Some(me) = me.upgrade() else { return };
            if me.syncing.get() {
                return;
            }
            let text = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string();
            if let Some(shell) = s.upgrade() {
                lists::with(&shell, |chat, _, _| {
                    if let Some(q) = chat.questions.get(key) {
                        q.draft = text;
                    }
                });
            }
        });
        let keys = gtk::EventControllerKey::new();
        // (before the text takes the Enter as a new line)
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (s, i) = (shell.clone(), item.clone());
        keys.connect_key_pressed(move |_, k, _, state| {
            let Some(shell) = s.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if sends(k, state) {
                follow_up(&shell, &i, key);
                return glib::Propagation::Stop;
            }
            if k == gdk::Key::Escape {
                stop(&shell, &i, key);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        row.box_.input.add_controller(keys);
        let (s, i) = (shell, item.clone());
        row.box_.send.connect_clicked(move |_| {
            if let Some(shell) = s.upgrade() {
                if is_busy(&shell, &i, key) {
                    stop(&shell, &i, key);
                } else {
                    follow_up(&shell, &i, key);
                }
            }
        });
    }

    fn draw(&self, item: &HostItem, q: &SideQuestion, said: &core::Said) -> Rc<QuestionRow> {
        let row = self.question_row(item, q);
        row.title.set_text(&q.question);
        match said.mark {
            Some(mark) => {
                lists::set_status(&row.status, mark);
                row.status.set_visible(true);
            }
            None => row.status.set_visible(false),
        }
        row.toggle.set_icon_name(if q.expanded {
            "list-remove-symbolic"
        } else {
            "pan-down-symbolic"
        });
        row.toggle.set_tooltip_text(Some(if q.expanded {
            "Hide this side question"
        } else {
            "Show this side question"
        }));
        row.reveal.set_reveal_child(q.expanded);
        let parts = ChatHistory::read(&said.thread).blocks;
        {
            let mut drawn = row.drawn.borrow_mut();
            let keep = drawn.iter().zip(&parts).take_while(|(a, b)| a == b).count();
            if keep != drawn.len() || keep != parts.len() {
                let mut child = row.body.first_child();
                let mut n = 0;
                while let Some(widget) = child {
                    child = widget.next_sibling();
                    if n >= keep {
                        row.body.remove(&widget);
                    }
                    n += 1;
                }
                for part in &parts[keep..] {
                    row.body.append(&chat::render(part));
                }
                *drawn = parts;
            }
        }
        let shown_full = self
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|s| Rc::ptr_eq(s, &row));
        row.scroll
            .set_visible(shown_full || !row.drawn.borrow().is_empty());
        row.dots.set_visible(said.busy);
        let (count, fill) = said
            .context
            .clone()
            .unwrap_or_else(|| (say("context_usage.nothing", &[]), 0.));
        row.count.set_text(&count);
        row.meter.set_value(fill);
        if said.busy {
            row.box_.send.set_icon_name("media-playback-stop-symbolic");
            row.box_
                .send
                .set_tooltip_text(Some(&say("composer.stop", &[])));
            row.box_.send.add_css_class("destructive-action");
        } else {
            row.box_.send.set_icon_name("baude-return-symbolic");
            row.box_.send.set_tooltip_text(Some(&send_tip()));
            row.box_.send.remove_css_class("destructive-action");
        }
        if text_of(&row.box_.input) != q.draft {
            row.syncing.set(true);
            row.box_.input.buffer().set_text(&q.draft);
            row.syncing.set(false);
        }
        row
    }
}

/// Its thread back under its line, as tall as it is (put_inside_row).
fn put_inside_row(row: &QuestionRow, _from_page: bool) {
    if let Some(parent) = row.inside.parent().and_downcast::<gtk::Box>() {
        parent.remove(&row.inside);
    }
    row.scroll
        .set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
    row.scroll.set_propagate_natural_height(true);
    row.scroll.set_vexpand(false);
    row.inside.set_vexpand(false);
    row.inside.set_margin_start(px("gap.inside"));
    row.comp.set_margin_bottom(10);
    row.foot.set_visible(false);
    row.reveal.set_child(Some(&row.inside));
}

/// Its thread for the whole page: scrolled there, its box at its foot, dots and meter under it (take_inside).
fn take_inside(row: &QuestionRow, holder: &gtk::Box) {
    row.reveal.set_child(gtk::Widget::NONE);
    row.scroll
        .set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    row.scroll.set_propagate_natural_height(false);
    row.scroll.set_vexpand(true);
    row.scroll.set_visible(true);
    row.inside.set_vexpand(true);
    row.inside.set_margin_start(0);
    row.inside.set_margin_end(px("gap.inside"));
    row.inside.set_margin_bottom(px("gap.inside"));
    row.comp.set_margin_bottom(0);
    row.foot.set_visible(true);
    holder.append(&row.inside);
}

fn is_busy(shell: &Rc<Shell>, item: &HostItem, key: u64) -> bool {
    let q = lists::with_chat(item, |chat| {
        chat.questions.list.iter().find(|q| q.key == key).cloned()
    })
    .flatten();
    let Some(q) = q else { return false };
    let live = live_of(shell, &q);
    q.said(&live).busy
}

/// What a side question's session has sent this connection so far (raw agent stream-json frames from `Transcript.live`).
fn live_of(shell: &Shell, q: &SideQuestion) -> Vec<serde_json::Value> {
    let Some(session) = &q.session else {
        return Vec::new();
    };
    shell.network.read(|app| {
        app.hosts
            .remotes
            .get(&session.host)
            .and_then(|r| r.transcripts.get(&session.id))
            .map(|t| t.live.iter().map(|frame| serde_json::Value::clone(frame)).collect())
            .unwrap_or_default()
    })
}

/// question asked on the side of the open chat ("/btw" in its box): a row at the top, open under its line.
pub fn ask(shell: &Rc<Shell>, question: &str) {
    let Some((item, key)) = lists::with(shell, |chat, _, item| {
        (item.clone(), chat.questions.add(question))
    }) else {
        return;
    };
    start(shell, &item, key, question.to_owned(), false);
}

/// The question typed over the list asked: a row of its own at the top, open under its line; the box emptied. If it
/// couldn't be asked, the row's dropped, the text back in the box, and the window's note says why (ask_typed).
fn ask_typed(shell: &Rc<Shell>) {
    let Some(Some((item, text, key))) = lists::with(shell, |chat, _, item| {
        let text = chat.questions.draft.trim().to_owned();
        if text.is_empty() {
            return None;
        }
        let key = chat.questions.add(&text);
        chat.questions.draft.clear();
        Some((item.clone(), text, key))
    }) else {
        return;
    };
    start(shell, &item, key, text, true);
}

/// Its session started on the chat's host, and text asked of it as its first question.
fn start(shell: &Rc<Shell>, item: &HostItem, key: u64, text: String, from_box: bool) {
    let Some(client) = shell.network.client(&item.host) else {
        return;
    };
    let chat = shell.current_chat();
    let model = chat.as_ref().and_then(|c| c.model.clone().flatten());
    let cwd = chat.as_ref().and_then(|c| c.cwd.clone().flatten());
    let id = item.id.clone();
    let task = tokio::spawn(async move {
        core::start(&client, Some(&id), cwd.as_deref(), model.as_deref()).await
    });
    let weak = Rc::downgrade(shell);
    let item = item.clone();
    shell.panel.refresh(shell);
    glib::spawn_future_local(async move {
        let result = task.await;
        let Some(shell) = weak.upgrade() else { return };
        match result {
            Ok(Ok(session)) => {
                let session = HostItem {
                    host: item.host.clone(),
                    id: session,
                };
                lists::with_chat(&item, |chat| {
                    if let Some(q) = chat.questions.get(key) {
                        q.session = Some(session.clone());
                        q.refused = None;
                    }
                });
                send(&shell, &item, key, text, true);
            }
            Ok(Err(error)) => refused(&shell, &item, key, text, from_box, error.to_string()),
            Err(error) => refused(&shell, &item, key, text, from_box, error.to_string()),
        }
    });
}

fn refused(
    shell: &Rc<Shell>,
    item: &HostItem,
    key: u64,
    text: String,
    from_box: bool,
    why: String,
) {
    lists::with_chat(item, |chat| {
        if from_box {
            chat.questions.drop(key);
            if chat.questions.draft.is_empty() {
                chat.questions.draft = text;
            }
        } else if let Some(q) = chat.questions.get(key) {
            q.refused = Some(why.clone());
            q.draft = text;
        }
    });
    shell.failed(core::not_asked(&why));
    shell.panel.refresh(shell);
}

/// text sent to its session (first: its first question), noted where its session's messages are up to.
fn send(shell: &Rc<Shell>, item: &HostItem, key: u64, text: String, first: bool) {
    let Some(q) = lists::with_chat(item, |chat| chat.questions.get(key).cloned()).flatten() else {
        return;
    };
    let Some(session) = q.session.clone() else {
        return;
    };
    let at = live_of(shell, &q).len();
    lists::with_chat(item, |chat| {
        if let Some(q) = chat.questions.get(key) {
            q.asks.push((text.clone(), at));
            q.stopped = false;
        }
    });
    let Some(client) = shell.network.client(&session.host) else {
        return;
    };
    let id = session.id.clone();
    tokio::spawn(async move { core::ask(&client, &id, &text, first).await });
    shell.panel.refresh(shell);
}

/// What's in its own box asked (its first question again, if it couldn't be asked before).
fn follow_up(shell: &Rc<Shell>, item: &HostItem, key: u64) {
    let Some(q) = lists::with_chat(item, |chat| chat.questions.get(key).cloned()).flatten() else {
        return;
    };
    let text = q.draft.trim().to_owned();
    if text.is_empty() || q.said(&live_of(shell, &q)).busy {
        return;
    }
    lists::with_chat(item, |chat| {
        if let Some(q) = chat.questions.get(key) {
            q.draft.clear();
        }
    });
    if q.session.is_none() {
        start(shell, item, key, text, false);
    } else {
        send(shell, item, key, text, false);
    }
}

fn stop(shell: &Rc<Shell>, item: &HostItem, key: u64) {
    let Some(q) = lists::with_chat(item, |chat| chat.questions.get(key).cloned()).flatten() else {
        return;
    };
    let Some(session) = q.session.clone() else {
        return;
    };
    if !q.said(&live_of(shell, &q)).busy {
        return;
    }
    lists::with_chat(item, |chat| {
        if let Some(q) = chat.questions.get(key) {
            q.stopped = true;
        }
    });
    if let Some(client) = shell.network.client(&session.host) {
        tokio::spawn(async move { core::stop(&client, &session.id).await });
    }
}

/// Its meter asked again after each answer.
fn ask_usage(shell: &Rc<Shell>, item: &HostItem, key: u64, session: HostItem, answers: usize) {
    lists::with_chat(item, |chat| {
        if let Some(q) = chat.questions.get(key) {
            q.usage_at = answers;
        }
    });
    let Some(client) = shell.network.client(&session.host) else {
        return;
    };
    let item = item.clone();
    let task = tokio::spawn(async move { core::ask_usage(&client, &session.id).await });
    glib::spawn_future_local(async move {
        if let Ok(Ok(id)) = task.await {
            lists::with_chat(&item, |chat| {
                if let Some(q) = chat.questions.get(key) {
                    q.usage_asks.push(id);
                }
            });
        }
    });
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.expand.root()
    }

    fn connect(&self, shell: &Rc<Shell>) {
        *self.shell.borrow_mut() = Rc::downgrade(shell);
        let weak = Rc::downgrade(shell);
        let send = self.ask.send.clone();
        let syncing = Rc::new(Cell::new(false));
        let guard = Rc::clone(&syncing);
        self.ask.input.buffer().connect_changed(move |buffer| {
            let text = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), true)
                .to_string();
            send.set_sensitive(!text.trim().is_empty());
            if guard.get() {
                return;
            }
            if let Some(shell) = weak.upgrade() {
                lists::with(&shell, |chat, _, _| chat.questions.draft = text);
            }
        });
        let keys = gtk::EventControllerKey::new();
        // (before the text takes the Enter as a new line)
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(shell);
        keys.connect_key_pressed(move |_, key, _, state| {
            if sends(key, state) {
                if let Some(shell) = weak.upgrade() {
                    ask_typed(&shell);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.ask.input.add_controller(keys);
        let weak = Rc::downgrade(shell);
        self.ask.send.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                ask_typed(&shell);
            }
        });
        let weak = Rc::downgrade(shell);
        self.back.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                lists::with(&shell, |chat, _, _| chat.questions.shown = None);
                shell.panel.refresh(&shell);
            }
        });
        let _ = syncing;
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        let item = shell.view.borrow().selected_chat.clone();
        // the scenes' asks: questions asked, one typed, rows closed, one on the whole page, a follow-up
        let mut asks = Vec::new();
        let mut follow = None;
        let state = lists::with(shell, |chat, _, item| {
            for text in lists::scene_values(shell, "ask:") {
                if lists::scene_ask(shell, chat, &format!("ask:{text}")) {
                    let key = chat.questions.add(text);
                    asks.push((key, text.to_owned()));
                }
            }
            if let Some(text) = lists::scene_values(shell, "type:").first()
                && lists::scene_ask(shell, chat, &format!("type:{text}"))
            {
                chat.questions.draft = (*text).to_owned();
            }
            let qs: Vec<SideQuestion> = chat.questions.list.clone();
            (
                item.clone(),
                qs,
                chat.questions.shown,
                chat.questions.draft.clone(),
            )
        });
        for (key, text) in asks {
            if let Some(item) = &item {
                start(shell, item, key, text, true);
            }
        }
        let Some((item, questions, shown, draft)) = state else {
            self.list.set_visible(false);
            return;
        };
        // (the box as this chat has it)
        if self.chat.borrow().as_ref() != Some(&item) || text_of(&self.ask.input) != draft {
            self.syncing.set(true);
            self.ask.input.buffer().set_text(&draft);
            self.syncing.set(false);
            *self.chat.borrow_mut() = Some(item.clone());
        }
        let saids: Vec<core::Said> = questions
            .iter()
            .map(|q| q.said(&live_of(shell, q)))
            .collect();
        let all_answered =
            saids.iter().all(|s| !s.busy) && questions.iter().all(|q| q.session.is_some());
        let scene_rows = lists::with(shell, |chat, _, _| {
            let mut changed = false;
            if all_answered && !questions.is_empty() {
                if lists::scene_ask(shell, chat, "collapse") {
                    for q in chat.questions.list.iter_mut().skip(1) {
                        q.expanded = false;
                    }
                    changed = true;
                }
                if let Some(n) = lists::scene_values(shell, "full:")
                    .first()
                    .and_then(|n| n.parse::<usize>().ok())
                    && lists::scene_ask(shell, chat, &format!("full:{n}"))
                {
                    chat.questions.shown = chat.questions.list.get(n).map(|q| q.key);
                    changed = true;
                }
                if let Some(text) = lists::scene_values(shell, "followup:").first()
                    && lists::scene_ask(shell, chat, &format!("followup:{text}"))
                    && let Some(q) = chat.questions.list.last_mut()
                {
                    q.draft = (*text).to_owned();
                    follow = Some(q.key);
                }
            }
            changed
        });
        if let Some(key) = follow {
            follow_up(shell, &item, key);
            return;
        }
        if scene_rows == Some(true) {
            return self.refresh(shell);
        }
        // its meter asked again after each answer
        for (q, said) in questions.iter().zip(&saids) {
            if let Some(session) = &q.session
                && !said.busy
                && said.answers > q.usage_at
            {
                ask_usage(shell, &item, q.key, session.clone(), said.answers);
            }
        }
        // the rows, newest first
        let rows: Vec<Rc<QuestionRow>> = questions
            .iter()
            .zip(&saids)
            .map(|(q, said)| self.draw(&item, q, said))
            .collect();
        let mut i = 0;
        while let Some(child) = self.list.row_at_index(i) {
            if rows.iter().any(|r| r.row == child) {
                i += 1;
            } else {
                self.list.remove(&child);
            }
        }
        for (n, row) in rows.iter().enumerate() {
            if self.list.row_at_index(n as i32).as_ref() != Some(&row.row) {
                if let Some(parent) = row.row.parent().and_downcast::<gtk::ListBox>() {
                    parent.remove(&row.row);
                }
                self.list.insert(&row.row, n as i32);
            }
        }
        self.list.set_visible(!rows.is_empty());
        // the one filling the page
        let want = shown.and_then(|key| {
            questions
                .iter()
                .position(|q| q.key == key)
                .map(|n| (Rc::clone(&rows[n]), n))
        });
        let current = self.shown.borrow().clone();
        match want {
            Some((row, n)) => {
                if current.as_ref().is_none_or(|c| !Rc::ptr_eq(c, &row)) {
                    if let Some(old) = current {
                        put_inside_row(&old, true);
                    }
                    take_inside(&row, &self.holder);
                    *self.shown.borrow_mut() = Some(Rc::clone(&row));
                }
                self.title.set_text(&questions[n].question);
                match saids[n].mark {
                    Some(mark) => {
                        lists::set_status(&self.status, mark);
                        self.status.set_visible(true);
                    }
                    None => self.status.set_visible(false),
                }
                self.expand.set_origin(&questions[n].key.to_string());
                self.expand.show_page(&self.holder);
            }
            None => {
                self.expand.show_list(true);
                if let Some(old) = self.shown.borrow_mut().take() {
                    put_inside_row(&old, true);
                }
            }
        }
    }
}
