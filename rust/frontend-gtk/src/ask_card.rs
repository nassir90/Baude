//! An Inbox ask drawn as a card (inboxview.AskCard and AskView), from client-core's ask_card: in a chat, an ask_user
//! call's ask in the call's place and an AskUserQuestion's in its form's (inboxview.AskInChat); who it's from not said
//! there (it's the chat that asked). Its title opens it as the Inbox does; Reply answers it from the chat's box.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use client_core::{
    ask_card::{Act, Comment, CUT, Field, FieldKind, Forms, Look, Proposal, Replying, Shown, Summary, Typed},
    copy::say,
};
use gtk::{gio, glib, pango, subclass::prelude::ObjectSubclassIsExt};
use gtk4 as gtk;
use libadwaita as adw;

use crate::transcript::{Ctx, markdown};
use crate::widgets::*;

/// px a cut ask's body fades out over (inboxview.FADE).
const FADE: f32 = 48.0;

thread_local! {
    /// What's been put in asks' forms, and which are opened, kept as the transcript's drawn again.
    static FORMS: RefCell<Forms> = RefCell::new(Forms::default());
}

/// An ask in its chat (AskInChat's card): drawn as a tool call is, the inside's colour in it and the rule's border.
pub fn in_chat(shown: &Shown, ctx: &Ctx) -> gtk::Widget {
    let wrap = column(0);
    wrap.add_css_class("ask-in-chat");
    wrap.append(&card(shown, ctx, true));
    wrap.upcast()
}

/// "Answered in the Inbox": an ask_user call's ask, once it's out of the Inbox, under the call's own card.
pub fn answered() -> gtk::Widget {
    gtk::Label::builder()
        .label(say("inbox.answered_in_chat", &[]))
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build()
        .upcast()
}

/// AskCard: its title, when, Reply (in a chat), then the ask (AskView), or what was said once it's answered.
pub fn card(shown: &Shown, ctx: &Ctx, in_chat: bool) -> gtk::Widget {
    FORMS.with(|f| f.borrow_mut().fill(shown));
    let card = column(10);
    card.add_css_class("card");
    card.add_css_class("ask-card");
    let gone = shown.gone();
    if gone {
        card.add_css_class("ask-gone-card");
    }
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title_text = shown.title();
    let title = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .tooltip_text(&title_text)
        .build();
    if gone {
        title.set_markup(&format!("<s>{}</s>", glib::markup_escape_text(&title_text)));
        title.set_opacity(0.55);
    } else {
        title.set_label(&title_text);
    }
    title.set_cursor_from_name(Some("pointer"));
    let click = gtk::GestureClick::new();
    {
        let (actions, host, id) = (Rc::clone(&ctx.actions), shown.host.clone(), shown.ask.id.clone());
        click.connect_released(move |_, _, _, _| actions.open_ask(&host, &id));
    }
    title.add_controller(click);
    head.append(&title);
    let at = gtk::Label::builder()
        .label(shown.at())
        .valign(gtk::Align::Center)
        .css_classes(["dim-label", "caption"])
        .visible(!gone)
        .build();
    head.append(&at);
    if in_chat {
        // (in its chat: answered in words from the chat's own box, BaudeInternal#499)
        let go = gtk::Button::builder()
            .css_classes(["flat", "ask-reply"])
            .valign(gtk::Align::Center)
            .tooltip_text(say("inbox.reply_tip", &[]))
            .build();
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        inner.append(&gtk::Image::from_icon_name("mail-reply-sender-symbolic"));
        inner.append(&gtk::Label::new(Some(&say("inbox.reply", &[]))));
        go.set_child(Some(&inner));
        let (actions, to) = (Rc::clone(&ctx.actions), Replying::to(shown));
        go.connect_clicked(move |_| actions.reply(to.clone()));
        head.append(&go);
    }
    card.append(&head);
    match shown.summary() {
        Some(summary) => card.append(&said(shown, &summary, ctx)),
        None => card.append(&view(shown, ctx, in_chat)),
    }
    card.upcast()
}

/// An answered ask's last word (AskCard.said): what was said as a bubble, Queued with Send now while it waits; else
/// Dismissed, or Withdrawn, dim.
fn said(shown: &Shown, summary: &Summary, ctx: &Ctx) -> gtk::Widget {
    let box_ = column(10);
    box_.set_margin_top(4);
    match summary {
        Summary::Line(line) => box_.append(
            &gtk::Label::builder().label(line).xalign(0.0).wrap(true).css_classes(["dim-label"]).build(),
        ),
        Summary::Said { text, pending } => {
            let bubble = comment_bubble(text, ctx);
            if let Some(id) = pending {
                bubble.append(&pending_row(shown, id, ctx));
            }
            box_.append(&bubble);
        }
    }
    box_.upcast()
}

fn comment_bubble(text: &str, ctx: &Ctx) -> gtk::Box {
    let bubble = column(4);
    bubble.add_css_class("ask-comment");
    bubble.append(&markdown(text, ctx));
    bubble
}

/// Queued, and Send to model now (a comment its asker's yet to take).
fn pending_row(shown: &Shown, comment: &str, ctx: &Ctx) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(
        &gtk::Label::builder().label(say("inbox.comment_pending", &[])).css_classes(["dim-label", "caption"]).build(),
    );
    let send = gtk::Button::builder()
        .label(say("inbox.send_comment_now", &[]))
        .css_classes(["flat"])
        .sensitive(shown.alive)
        .build();
    let (actions, host, id, comment) =
        (Rc::clone(&ctx.actions), shown.host.clone(), shown.ask.id.clone(), comment.to_owned());
    send.connect_clicked(move |b| {
        b.set_sensitive(false);
        actions.ask(&host, &id, Act::SendNow { comment: comment.clone() });
    });
    row.append(&send);
    row.upcast()
}

/// AskView, cut: its state (who it's from, in the Inbox), its body cut with Show more, the person's words, its form,
/// a model's answer, its buttons, Dismiss and Forward….
fn view(shown: &Shown, ctx: &Ctx, in_chat: bool) -> gtk::Widget {
    let view = column(12);
    let live = shown.live();
    let state = shown.state_line();
    if !in_chat || state.is_some() {
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let from = gtk::Label::builder()
            .label(shown.from_line())
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["sender-from"])
            .visible(!in_chat)
            .build();
        top.append(&from);
        if let Some(state) = &state {
            top.append(
                &gtk::Label::builder()
                    .label(state)
                    .valign(gtk::Align::Center)
                    .css_classes(["dim-label", "caption"])
                    .build(),
            );
        }
        view.append(&top);
    }
    view.append(&body(shown, ctx));
    let comments = shown.comments();
    if !comments.is_empty() {
        let box_ = column(8);
        for c in &comments {
            box_.append(&comment(shown, c, ctx));
        }
        view.append(&box_);
    }
    let fields = shown.fields();
    if !fields.is_empty() {
        let group = adw::PreferencesGroup::new();
        for f in &fields {
            group.add(&field_row(shown, f));
        }
        group.set_sensitive(live);
        view.append(&group);
    }
    let proposal = shown.proposal();
    if let Some(p) = &proposal {
        view.append(&proposal_row(shown, p, ctx));
    }
    let suggested = match &proposal {
        Some(Proposal::Ready { button, .. }) => *button,
        _ => None,
    };
    let (pictures, buttons) = buttons_row(shown, ctx, suggested);
    if let Some(pictures) = pictures {
        pictures.set_sensitive(live);
        view.append(&pictures);
    }
    buttons.set_sensitive(live);
    view.append(&buttons);
    view.upcast()
}

/// Its body, cut CUT px down (Show more under it: Show less once opened), faded out as it's cut.
fn body(shown: &Shown, ctx: &Ctx) -> gtk::Widget {
    let box_ = column(6);
    fill_body(&box_, shown, ctx);
    box_.upcast()
}

/// Its body (AskView.draw_body): cut, with Show more; with pictures, cut it's its text and a taste of them, opened the
/// whole of it, its pictures where they are.
fn fill_body(box_: &gtk::Box, shown: &Shown, ctx: &Ctx) {
    while let Some(c) = box_.first_child() {
        box_.remove(&c);
    }
    let id = shown.ask.id.clone();
    let opened = FORMS.with(|f| f.borrow().opened(&id));
    let previews = shown.previews();
    let tasting = !previews.is_empty() && !opened;
    let content = column(6);
    for part in shown.body_parts(!tasting) {
        match part {
            client_core::ask_card::Part::Text(text) => {
                let md = markdown(&text, ctx);
                md.add_css_class("zoomable");
                if shown.gone() {
                    md.add_css_class("ask-gone");
                }
                content.append(&md);
            }
            client_core::ask_card::Part::Picture(media) => content.append(&crate::ask_media::wide(shown, &media, ctx)),
        }
    }
    let show = gtk::Button::builder()
        .label(say(if opened { "inbox.show_less" } else { "git.show_more" }, &[]))
        .css_classes(["flat"])
        .halign(gtk::Align::Start)
        .visible(opened || !previews.is_empty())
        .build();
    let clip = Cut::new(content.upcast_ref(), CUT);
    clip.set_open(opened);
    if !previews.is_empty() {
        // (Show more, or less: the whole ask, its pictures where they are, or the taste again)
        let (weak, shown2, ctx2) = (box_.downgrade(), shown.clone(), ctx.clone());
        show.connect_clicked(move |_| {
            FORMS.with(|f| f.borrow_mut().set_opened(&id, !opened));
            if let Some(b) = weak.upgrade() {
                fill_body(&b, &shown2, &ctx2);
            }
            crate::ask_media::show_pictures(&id, opened);
        });
        box_.append(&clip);
        if tasting {
            box_.append(&crate::ask_media::previews(shown, &show, ctx));
        } else {
            box_.append(&show);
        }
        return;
    }
    {
        let show = show.clone();
        let weak = clip.downgrade();
        clip.on_cut(move |cut| {
            let open = weak.upgrade().is_some_and(|c| c.is_open());
            show.set_visible(cut || open);
        });
    }
    {
        let weak = clip.downgrade();
        show.connect_clicked(move |b| {
            let Some(clip) = weak.upgrade() else { return };
            let on = !clip.is_open();
            clip.set_open(on);
            FORMS.with(|f| f.borrow_mut().set_opened(&id, on));
            b.set_label(&say(if on { "inbox.show_less" } else { "git.show_more" }, &[]));
        });
    }
    box_.append(&clip);
    box_.append(&show);
}

/// One of the person's words (a bubble), or the asking chat's reply (its name over its text, plain).
fn comment(shown: &Shown, c: &Comment, ctx: &Ctx) -> gtk::Widget {
    match &c.by {
        None => {
            let bubble = comment_bubble(&c.text, ctx);
            if let Some(id) = &c.pending {
                bubble.append(&pending_row(shown, id, ctx));
            }
            bubble.upcast()
        }
        Some(by) => {
            let box_ = column(4);
            box_.add_css_class("ask-reply");
            box_.append(&gtk::Label::builder().label(by).xalign(0.0).css_classes(["heading"]).build());
            box_.append(&markdown(&c.text, ctx));
            box_.upcast()
        }
    }
}

/// A field as a setting row (widgets.field_row, wide text): a check box before its title, a drop-down, a box the row's
/// width, or a number's box at its end (marked while it isn't one). What's put in it kept in FORMS.
fn field_row(shown: &Shown, f: &Field) -> gtk::Widget {
    let id = shown.ask.id.clone();
    let typed = FORMS.with(|forms| forms.borrow().typed(&id, f));
    let put = {
        let (id, name) = (id.clone(), f.name.clone());
        move |t: Typed| FORMS.with(|forms| forms.borrow_mut().put(&id, &name, t))
    };
    match &f.kind {
        FieldKind::Bool { .. } => {
            let check = gtk::CheckButton::builder()
                .active(typed == Typed::Bool(true))
                .valign(gtk::Align::Center)
                .build();
            let row = adw::ActionRow::builder().title(&f.title).use_markup(false).activatable_widget(&check).build();
            row.add_prefix(&check);
            check.connect_toggled(move |c| put(Typed::Bool(c.is_active())));
            row.upcast()
        }
        FieldKind::Choice { choices, .. } => {
            let names: Vec<&str> = choices.iter().map(String::as_str).collect();
            let row = adw::ComboRow::builder()
                .title(&f.title)
                .use_markup(false)
                .model(&gtk::StringList::new(&names))
                .build();
            if let Typed::Choice(i) = typed {
                row.set_selected(i as u32);
            }
            row.connect_selected_notify(move |r| put(Typed::Choice(r.selected() as usize)));
            row.upcast()
        }
        FieldKind::Text { .. } => {
            let row = adw::EntryRow::builder().title(&f.title).use_markup(false).build();
            if let Typed::Text(t) = &typed {
                row.set_text(t);
            }
            row.connect_changed(move |r| put(Typed::Text(r.text().to_string())));
            row.upcast()
        }
        FieldKind::Number { .. } => {
            let entry = gtk::Entry::builder()
                .valign(gtk::Align::Center)
                .width_request(150)
                .hexpand(false)
                .input_purpose(gtk::InputPurpose::Number)
                .build();
            if let Typed::Text(t) = &typed {
                entry.set_text(t);
            }
            let mark = {
                let f = f.clone();
                move |e: &gtk::Entry| {
                    if f.valid(&Typed::Text(e.text().to_string())) {
                        e.remove_css_class("error");
                    } else {
                        e.add_css_class("error");
                    }
                }
            };
            mark(&entry);
            entry.connect_changed(move |e| {
                mark(e);
                put(Typed::Text(e.text().to_string()));
            });
            let row = adw::ActionRow::builder().title(&f.title).use_markup(false).activatable_widget(&entry).build();
            row.add_suffix(&entry);
            row.upcast()
        }
    }
}

/// A model's answer, waiting to be confirmed (AskView.draw_proposal): answering, failed, or what it'd press, Dismiss.
fn proposal_row(shown: &Shown, p: &Proposal, ctx: &Ctx) -> gtk::Widget {
    let box_ = gtk::Box::builder().spacing(10).css_classes(["ask-proposal"]).build();
    if let Proposal::Answering(line) = p {
        let spinner = gtk::Spinner::builder()
            .spinning(true)
            .width_request(16)
            .height_request(16)
            .valign(gtk::Align::Center)
            .build();
        box_.append(&spinner);
        box_.append(&gtk::Label::builder().label(line).xalign(0.0).hexpand(true).build());
        return box_.upcast();
    }
    let text = column(2);
    text.set_hexpand(true);
    match p {
        Proposal::Failed(line) => text.append(&gtk::Label::builder().label(line).xalign(0.0).wrap(true).build()),
        Proposal::Ready { head, text: words, .. } => {
            text.append(&gtk::Label::builder().label(head).xalign(0.0).wrap(true).css_classes(["heading"]).build());
            if let Some(words) = words {
                text.append(&gtk::Label::builder().label(words).xalign(0.0).wrap(true).build());
            }
        }
        Proposal::Answering(_) => {}
    }
    box_.append(&text);
    let dismiss = gtk::Button::builder()
        .label(say("code_apart.dismiss", &[]))
        .css_classes(["flat"])
        .valign(gtk::Align::Start)
        .build();
    let (actions, host, id) = (Rc::clone(&ctx.actions), shown.host.clone(), shown.ask.id.clone());
    dismiss.connect_clicked(move |_| actions.ask(&host, &id, Act::Unroute));
    box_.append(&dismiss);
    box_.upcast()
}

/// Its buttons (in their colours; the one a model would press marked), then Dismiss (Dismiss Without Telling in its
/// menu) and Forward….
/// (its picture buttons' grid, if it has any, over the rest)
fn buttons_row(shown: &Shown, ctx: &Ctx, suggested: Option<usize>) -> (Option<gtk::Widget>, gtk::Widget) {
    use client_core::ask_card::{PICTURE_BUTTON, PICTURE_GAP, PICTURE_ROW};
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let wrap = adw::WrapBox::builder().child_spacing(8).line_spacing(8).hexpand(true).build();
    let grid = crate::ask_media::PictureGrid::new(PICTURE_BUTTON, PICTURE_ROW, PICTURE_GAP);
    let id = shown.ask.id.clone();
    let tasting = !shown.previews().is_empty() && !FORMS.with(|f| f.borrow().opened(&id));
    let numbers = shown.numbers();
    for (i, b) in shown.buttons().iter().enumerate() {
        let mut made = Vec::new();
        // (a picture button: its picture, which a click opens large, over a button with its label; in a card, a plain
        // twin with its number in its place while the ask's tasting)
        if let Some(m) = shown.button_media(b) {
            let (unit, button, pic) = crate::ask_media::picture_button(shown, &m, &b.label);
            crate::ask_media::fill_button(shown, &m, &pic, ctx);
            grid.append(&unit);
            made.push(button);
            let inside = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            if let Some(n) = numbers.get(&m.name) {
                inside.append(&crate::ask_media::number_badge(*n));
            }
            inside.append(&gtk::Label::new(Some(&b.label)));
            let twin = gtk::Button::builder().child(&inside).valign(gtk::Align::Start).build();
            crate::ask_media::swapped(&id, &twin, true, tasting);
            wrap.append(&twin);
            made.push(twin);
        } else {
            let button = gtk::Button::builder().label(&b.label).valign(gtk::Align::Start).build();
            wrap.append(&button);
            made.push(button);
        }
        for button in made {
            match b.look {
                Look::Primary => button.add_css_class("suggested-action"),
                Look::Colour(c) => button.add_css_class(&format!("ask-{c}")),
                Look::Plain => {}
            }
            if suggested == Some(i) {
                button.add_css_class("ask-suggested");
            }
            let (actions, shown) = (Rc::clone(&ctx.actions), shown.clone());
            button.connect_clicked(move |_| {
                if !shown.live() {
                    return;
                }
                let values = FORMS.with(|f| f.borrow().values(&shown));
                actions.ask(&shown.host, &shown.ask.id, Act::Press { button: i, values, version: shown.version() });
            });
        }
    }
    let pictures = (!grid.is_empty()).then(|| {
        crate::ask_media::swapped(&id, &grid, false, tasting);
        grid.upcast::<gtk::Widget>()
    });
    row.append(&wrap);
    let quietly = gio::Menu::new();
    quietly.append(Some(&say("inbox.dismiss_quietly", &[])), Some("ask.dismiss-quietly"));
    let dismiss = adw::SplitButton::builder()
        .label(say("code_apart.dismiss", &[]))
        .menu_model(&quietly)
        .css_classes(["flat", "ask-dismiss"])
        .valign(gtk::Align::Start)
        .tooltip_text(say("inbox.dismiss_tip", &[]))
        .build();
    let group = gio::SimpleActionGroup::new();
    let hush = gio::SimpleAction::new("dismiss-quietly", None);
    {
        let (actions, host, id) = (Rc::clone(&ctx.actions), shown.host.clone(), shown.ask.id.clone());
        hush.connect_activate(move |_, _| actions.ask(&host, &id, Act::Dismiss { quiet: true }));
    }
    group.add_action(&hush);
    dismiss.insert_action_group("ask", Some(&group));
    {
        let (actions, host, id) = (Rc::clone(&ctx.actions), shown.host.clone(), shown.ask.id.clone());
        dismiss.connect_clicked(move |_| actions.ask(&host, &id, Act::Dismiss { quiet: false }));
    }
    row.append(&dismiss);
    let route = gtk::MenuButton::builder()
        .label(say("inbox.forward_menu", &[]))
        .css_classes(["flat"])
        .valign(gtk::Align::Start)
        .tooltip_text(say("inbox.forward_tip", &[]))
        .always_show_arrow(true)
        .build();
    {
        let (ctx, shown) = (ctx.clone(), shown.clone());
        route.set_create_popup_func(move |m| m.set_popover(Some(&forward_popover(&shown, &ctx))));
    }
    row.append(&route);
    (pictures, row.upcast())
}

/// Forward…'s popover (inboxview.forward_popover, BaudeInternal#436): every Bot in the mesh, its host after it, narrowed
/// as it's searched; a message to go with it; Forward.
fn forward_popover(shown: &Shown, ctx: &Ctx) -> gtk::Popover {
    let pop = gtk::Popover::new();
    let box_ = column(6);
    box_.set_size_request(320, -1);
    let search = gtk::SearchEntry::builder().placeholder_text(say("inbox.search_bots", &[])).build();
    box_.append(&search);
    let list = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
    let bots = ctx.actions.bots();
    for bot in &bots {
        let line = gtk::Box::builder().spacing(8).margin_top(4).margin_bottom(4).margin_start(4).margin_end(8).build();
        line.append(&gtk::Label::builder().label(&bot.name).xalign(0.0).hexpand(true).build());
        line.append(&gtk::Label::builder().label(&bot.host_name).css_classes(["dim-label", "caption"]).build());
        list.append(&line);
    }
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(320)
        .child(&list)
        .build();
    box_.append(&scroller);
    let bots = Rc::new(bots);
    {
        let (bots, list) = (Rc::clone(&bots), list.clone());
        search.connect_search_changed(move |s| {
            let text = s.text().to_string();
            let mut i = 0;
            while let Some(row) = list.row_at_index(i) {
                row.set_visible(bots.get(i as usize).is_some_and(|b| b.matches(&text)));
                i += 1;
            }
        });
    }
    let note = gtk::Entry::builder().placeholder_text(say("inbox.forward_note_hint", &[])).build();
    box_.append(&note);
    let go = gtk::Button::builder()
        .label(say("browser.forward", &[]))
        .css_classes(["suggested-action"])
        .sensitive(false)
        .halign(gtk::Align::End)
        .build();
    {
        let go = go.clone();
        list.connect_row_selected(move |_, row| go.set_sensitive(row.is_some()));
    }
    box_.append(&go);
    let forward: Rc<dyn Fn()> = {
        let (list, note, pop, actions) = (list.clone(), note.clone(), pop.clone(), Rc::clone(&ctx.actions));
        let (host, id) = (shown.host.clone(), shown.ask.id.clone());
        Rc::new(move || {
            let Some(row) = list.selected_row() else { return };
            let Some(bot) = bots.get(row.index() as usize).cloned() else { return };
            pop.popdown();
            actions.ask(&host, &id, Act::Forward { bot, note: note.text().to_string() });
        })
    };
    {
        let forward = Rc::clone(&forward);
        go.connect_clicked(move |_| forward());
    }
    list.connect_row_activated(move |_, _| forward());
    pop.set_child(Some(&box_));
    pop
}

mod imp {
    use super::*;
    use gtk::{graphene, gsk, subclass::prelude::*};

    #[derive(Default)]
    pub struct Cut {
        pub child: RefCell<Option<gtk::Widget>>,
        pub height: Cell<f32>,
        pub open: Cell<bool>,
        pub cut: Cell<Option<bool>>,
        pub on_cut: RefCell<Option<Box<dyn Fn(bool)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Cut {
        const NAME: &'static str = "BaudeAskCut";
        type Type = super::Cut;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Cut {
        fn dispose(&self) {
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Cut {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.child.borrow().clone() else { return (0, 0, -1, -1) };
            let open = self.open.get();
            // (its width never depends on the height it's cut to: BaudeInternal#571)
            let for_size = if orientation == gtk::Orientation::Horizontal && !open { -1 } else { for_size };
            let (min, nat, _, _) = child.measure(orientation, for_size);
            if orientation == gtk::Orientation::Vertical && !open {
                let h = self.height.get() as i32;
                return (min.min(h), nat.min(h), -1, -1);
            }
            (min, nat, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let Some(child) = self.child.borrow().clone() else { return };
            let nat = child.measure(gtk::Orientation::Vertical, width).1;
            child.allocate(width, height.max(nat), -1, None);
            let cut = nat as f32 > self.height.get() + 1.0;
            if self.cut.get() != Some(cut) {
                self.cut.set(Some(cut));
                let weak = self.obj().downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(obj) = weak.upgrade()
                        && let Some(f) = obj.imp().on_cut.borrow().as_ref()
                    {
                        f(cut);
                    }
                });
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let Some(child) = self.child.borrow().clone() else { return };
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            if self.cut.get() != Some(true) || self.open.get() || h <= FADE {
                obj.snapshot_child(&child, snapshot);
                return;
            }
            // (a mask of the child itself, so it fades into whatever's under it: BaudeInternal#357)
            snapshot.push_mask(gsk::MaskMode::Alpha);
            let top = gtk::gdk::RGBA::BLACK;
            let bottom = gtk::gdk::RGBA::new(0.0, 0.0, 0.0, 0.0);
            snapshot.append_color(&top, &graphene::Rect::new(0.0, 0.0, w, h - FADE));
            snapshot.append_linear_gradient(
                &graphene::Rect::new(0.0, h - FADE, w, FADE),
                &graphene::Point::new(0.0, h - FADE),
                &graphene::Point::new(0.0, h),
                &[gsk::ColorStop::new(0.0, top), gsk::ColorStop::new(1.0, bottom)],
            );
            snapshot.pop();
            obj.snapshot_child(&child, snapshot);
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    /// Its child shown down to a height at most (open: all of it), faded out as it's cut (inboxview.Cut).
    pub struct Cut(ObjectSubclass<imp::Cut>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Cut {
    fn new(child: &gtk::Widget, height: f32) -> Self {
        let obj: Self = glib::Object::builder().property("hexpand", true).property("overflow", gtk::Overflow::Hidden).build();
        child.set_parent(&obj);
        obj.imp().child.replace(Some(child.clone()));
        obj.imp().height.set(height);
        obj
    }

    fn set_open(&self, on: bool) {
        self.imp().open.set(on);
        self.queue_resize();
        self.queue_draw();
    }

    fn is_open(&self) -> bool {
        self.imp().open.get()
    }

    fn on_cut(&self, f: impl Fn(bool) + 'static) {
        self.imp().on_cut.replace(Some(Box::new(f)));
    }
}

/// Over the chat's box while what's written there answers one of its asks (inboxview.ReplyBar, BaudeInternal#499): the
/// reply sign and the ask's subject, quiet; × and what's sent goes to the chat again.
struct ReplyBar {
    root: gtk::Box,
    subject: gtk::Label,
    to: RefCell<Option<Replying>>,
}

thread_local! {
    static REPLY_BAR: ReplyBar = {
        let root = gtk::Box::builder().spacing(6).visible(false).css_classes(["reply-bar"]).build();
        root.append(&gtk::Image::from_icon_name("mail-reply-sender-symbolic"));
        let subject = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["caption", "reply-subject"])
            .build();
        root.append(&subject);
        let off = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat", "circular", "reply-off"])
            .valign(gtk::Align::Center)
            .tooltip_text(say("inbox.reply_off", &[]))
            .build();
        off.connect_clicked(|_| set_replying(None));
        root.append(&off);
        ReplyBar { root, subject, to: RefCell::new(None) }
    };
}

/// The reply bar, to go over the chat's box (one per window).
pub fn reply_bar() -> gtk::Widget {
    REPLY_BAR.with(|b| b.root.clone().upcast())
}

/// The ask what's written answers, if one is being replied to.
pub fn replying() -> Option<Replying> {
    REPLY_BAR.with(|b| b.to.borrow().clone())
}

/// One of the chat's asks replied to (its card's Reply), or none (×, sent, or another chat opened).
pub fn set_replying(to: Option<Replying>) {
    REPLY_BAR.with(|b| {
        if let Some(to) = &to {
            b.subject.set_label(&to.subject);
        }
        b.root.set_visible(to.is_some());
        b.to.replace(to);
    });
}
