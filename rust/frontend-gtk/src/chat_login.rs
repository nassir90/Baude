//! The chat's sign-in card (chatinput.LoginCard), at the chat's end: what its host says of the chat's sign-in
//! (a turn failed for want of it: "Claude Code isn't signed in", Claude's reason, Sign in), or this window's own
//! sign-in going on (/login, or Sign in pressed): the page to open, a box for the code the page shows, Cancel; once
//! signed in, who as, and Send again for what the failed turn sent. client_core::chat_login decides what it says.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use client_core::{chat_login, copy::say, state::HostItem, subscriptions::SignInCard};
use gtk::{glib, prelude::*};
use gtk4 as gtk;

use crate::app::Shell;

/// This window's own sign-in: the chat it's for, its connection (dropped: stopped), what its card says.
pub struct Running {
    item: HostItem,
    sign_in: Option<Arc<chat_login::ChatSignIn>>,
    card: SignInCard,
    /// The page opened in this machine's browser already (once).
    opened: bool,
    /// A turn had failed for want of signing in as it started: Send again once it's done (not for a /login asked
    /// for ahead).
    retry: bool,
}

pub struct LoginCard {
    pub root: gtk::Box,
    title: gtk::Label,
    body: gtk::Label,
    note: gtk::Label,
    code_row: gtk::Box,
    code: gtk::Entry,
    sign_in: gtk::Button,
    cancel: gtk::Button,
    again: gtk::Button,
    running: RefCell<Option<Running>>,
    /// What it was last drawn as, to draw it only as that changes.
    drawn: RefCell<Option<String>>,
}

impl LoginCard {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .css_classes(["perm-card", "card"])
            .visible(false)
            .build();
        let label = || gtk::Label::builder().xalign(0.0).wrap(true).selectable(true).build();
        let (title, body, note) = (label(), label(), label());
        note.add_css_class("dim-label");
        let code = gtk::Entry::builder().hexpand(true).placeholder_text(say("sign_in.code_hint", &[])).build();
        let send = gtk::Button::builder().label(say("common.continue", &[])).sensitive(false).css_classes(["suggested-action"]).build();
        let code_row = gtk::Box::builder().spacing(6).visible(false).build();
        code_row.append(&code);
        code_row.append(&send);
        let buttons = gtk::Box::builder().spacing(6).build();
        let sign_in = gtk::Button::builder().label(say("sign_in.sign_in", &[])).css_classes(["suggested-action"]).build();
        let cancel = gtk::Button::builder().label(say("common.cancel", &[])).build();
        let again = gtk::Button::builder().label(say("sign_in.send_again", &[])).build();
        for b in [&sign_in, &cancel, &again] {
            buttons.append(b);
        }
        for w in [title.upcast_ref::<gtk::Widget>(), body.upcast_ref(), code_row.upcast_ref(), note.upcast_ref(), buttons.upcast_ref()] {
            root.append(w);
        }
        let card = Rc::new(Self {
            root,
            title,
            body,
            note,
            code_row,
            code: code.clone(),
            sign_in,
            cancel,
            again,
            running: RefCell::default(),
            drawn: RefCell::default(),
        });
        let s = send.clone();
        code.connect_changed(move |e| s.set_sensitive(!e.text().trim().is_empty()));
        let weak = Rc::downgrade(&card);
        let paste = move || {
            if let Some(card) = weak.upgrade() {
                card.paste();
            }
        };
        let p = paste.clone();
        code.connect_activate(move |_| p());
        send.connect_clicked(move |_| paste());
        card
    }

    /// Its buttons, given the window they act in.
    pub fn wire(self: &Rc<Self>, shell: &Rc<Shell>) {
        let (card, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
        self.sign_in.connect_clicked(move |_| {
            if let (Some(card), Some(shell)) = (card.upgrade(), weak.upgrade()) {
                card.start(&shell, Vec::new());
            }
        });
        let (card, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
        self.cancel.connect_clicked(move |_| {
            if let (Some(card), Some(shell)) = (card.upgrade(), weak.upgrade()) {
                // (its connection dropped: the sign-in there stopped; the card says again what its host says)
                card.running.borrow_mut().take();
                card.refresh(&shell);
            }
        });
        let (card, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
        self.again.connect_clicked(move |_| {
            if let (Some(card), Some(shell)) = (card.upgrade(), weak.upgrade()) {
                card.running.borrow_mut().take();
                shell.send_again();
                card.refresh(&shell);
            }
        });
    }

    /// /login (args: claude auth login's), or Sign in: claude auth login run on the open chat's host, for it.
    pub fn start(self: &Rc<Self>, shell: &Rc<Shell>, args: Vec<String>) {
        let Some(item) = shell.view.borrow().selected_chat.clone() else { return };
        let Some(address) = shell.network.read(|app| app.hosts.remotes.get(&item.host).map(|r| r.address.clone())) else { return };
        let retry = shell
            .network
            .read(|app| chat_login::login_of(app, &item))
            .is_some_and(|l| l.state == client_core::wire::types::ChatLoginState::Needed);
        *self.running.borrow_mut() =
            Some(Running { item: item.clone(), sign_in: None, card: SignInCard::code("sign_in.signing_in"), opened: false, retry });
        self.code.set_text("");
        self.refresh(shell);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (card, weak, session) = (Rc::downgrade(self), Rc::downgrade(shell), item.id.clone());
        glib::spawn_future_local(async move {
            let started = tokio::spawn(chat_login::ChatSignIn::start(address, Some(session), args, tx)).await;
            let Some(me) = card.upgrade() else { return };
            match started {
                Ok(Ok(sign_in)) => {
                    if let Some(r) = me.running.borrow_mut().as_mut().filter(|r| r.item == item) {
                        r.sign_in = Some(Arc::new(sign_in));
                    }
                }
                Ok(Err(why)) => me.ended(&item, Err(why)),
                Err(why) => me.ended(&item, Err(why.to_string())),
            }
            if let Some(shell) = weak.upgrade() {
                me.refresh(&shell);
            }
            drop(me);
            while let Some(heard) = rx.recv().await {
                let (Some(me), Some(shell)) = (card.upgrade(), weak.upgrade()) else { return };
                match heard {
                    chat_login::Heard::Line(line) => {
                        let open = {
                            let mut running = me.running.borrow_mut();
                            let Some(r) = running.as_mut().filter(|r| r.item == item) else { return };
                            r.card.heard(&line);
                            // (the page, opened in this machine's browser once: a chat here's claude opens it itself)
                            let url = r.card.body.as_ref().and_then(|b| b.1.as_ref()).map(|l| l.1.clone());
                            let open = url.filter(|_| !r.opened && !shell.is_here(&item.host));
                            if open.is_some() {
                                r.opened = true;
                            }
                            open
                        };
                        if let Some(url) = open {
                            gtk::UriLauncher::new(&url).launch(Some(&shell.window), gtk::gio::Cancellable::NONE, |_| {});
                        }
                    }
                    chat_login::Heard::End(got) => {
                        me.ended(&item, got);
                        me.refresh(&shell);
                        return;
                    }
                }
                me.refresh(&shell);
            }
        });
    }

    fn ended(&self, item: &HostItem, got: Result<Option<String>, String>) {
        let mut running = self.running.borrow_mut();
        let Some(r) = running.as_mut().filter(|r| &r.item == item) else { return };
        r.sign_in = None;
        let card = &mut r.card;
        card.code_box = false;
        card.cancel = false;
        card.checking = false;
        card.note = None;
        match got {
            Ok(who) => {
                card.title = say("sign_in.signed_in", &[]);
                let said = who.map_or_else(|| say("sign_in.who_unknown", &[]), |w| say("sign_in.as_who", &[("who", w.as_str().into())]));
                card.body = Some((said, None, String::new()));
                card.dim = false;
                card.done = true;
                card.again = false;
            }
            Err(why) => {
                card.title = say("sign_in.failed", &[]);
                card.body = Some((why, None, String::new()));
                card.dim = true;
                card.again = true;
            }
        }
    }

    /// The code the page showed, passed to the sign-in going on.
    fn paste(self: &Rc<Self>) {
        let code = self.code.text().trim().to_owned();
        let sign_in = {
            let mut running = self.running.borrow_mut();
            let Some(r) = running.as_mut() else { return };
            r.card.code_sent();
            r.sign_in.clone()
        };
        let Some(sign_in) = sign_in.filter(|_| !code.is_empty()) else { return };
        self.code.set_text("");
        self.drawn.borrow_mut().take();
        self.draw_running();
        tokio::spawn(async move {
            sign_in.code(&code).await;
        });
    }

    fn draw_running(&self) {
        if let Some(r) = self.running.borrow().as_ref() {
            self.draw(&r.card.clone(), r.card.cancel, r.card.done);
        }
    }

    /// The card as it is now for the open chat: this window's own sign-in for it, else its host's say, else hidden.
    pub fn refresh(self: &Rc<Self>, shell: &Rc<Shell>) {
        let item = shell.view.borrow().selected_chat.clone();
        // (one of this window's that's over, for a chat no longer open: let go of, its host's say from then on)
        let over_elsewhere = self.running.borrow().as_ref().is_some_and(|r| r.sign_in.is_none() && Some(&r.item) != item.as_ref());
        if over_elsewhere {
            self.running.borrow_mut().take();
        }
        let own = self
            .running
            .borrow()
            .as_ref()
            .filter(|r| Some(&r.item) == item.as_ref())
            .map(|r| (r.card.clone(), r.retry));
        if let Some((card, retry)) = own {
            return self.draw(&card, card.cancel, card.done && retry);
        }
        let hosted = item.as_ref().and_then(|item| {
            let login = shell.network.read(|app| chat_login::login_of(app, item))?;
            let host = (!shell.is_here(&item.host)).then(|| shell.host_name(&item.host));
            Some(chat_login::card_of(&login, host.as_deref()))
        });
        match hosted {
            Some(card) => {
                let done = card.done;
                self.draw(&card, false, done)
            }
            None => {
                self.drawn.borrow_mut().take();
                self.root.set_visible(false);
            }
        }
    }

    fn draw(&self, card: &SignInCard, cancel: bool, done: bool) {
        let key = format!("{card:?}{cancel}{done}");
        if self.drawn.borrow().as_deref() == Some(key.as_str()) && self.root.is_visible() {
            return;
        }
        *self.drawn.borrow_mut() = Some(key);
        self.root.set_visible(true);
        self.title.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(&card.title)));
        match &card.body {
            Some((before, link, after)) => {
                let link = link.as_ref().map(|(label, url)| {
                    format!("<a href=\"{}\">{}</a>", glib::markup_escape_text(url), glib::markup_escape_text(label))
                });
                self.body.set_markup(&format!(
                    "{}{}{}",
                    glib::markup_escape_text(before),
                    link.unwrap_or_default(),
                    glib::markup_escape_text(after)
                ));
                self.body.set_visible(true);
            }
            None => self.body.set_visible(false),
        }
        if card.dim {
            self.body.add_css_class("dim-label");
        } else {
            self.body.remove_css_class("dim-label");
        }
        self.code_row.set_visible(card.code_box);
        self.note.set_text(card.note.as_deref().unwrap_or(""));
        self.note.set_visible(card.note.is_some());
        self.sign_in.set_visible(card.again);
        self.cancel.set_visible(cancel);
        self.again.set_visible(done);
    }

    /// A scene's card (login:needed, login:page): its host saying the chat isn't signed in, or a sign-in of this
    /// window's at its page, as they're drawn.
    pub fn scene(&self, which: &str) {
        use client_core::wire::types::{ChatLogin, ChatLoginState};
        let card = match which {
            "page" => {
                let mut card = SignInCard::code("sign_in.signing_in");
                card.heard("Browser didn't open? Use the url below to sign in: https://claude.ai/oauth/authorize?code=true");
                card
            }
            _ => chat_login::card_of(
                &ChatLogin {
                    state: ChatLoginState::Needed,
                    method: None,
                    url: None,
                    code: None,
                    port: None,
                    opened: None,
                    expired: Some(true),
                    reason: Some(Some("OAuth token has expired. Please obtain a new token or refresh your existing token.".into())),
                    who: None,
                    turn: None,
                },
                Some("naza-cache"),
            ),
        };
        self.draw(&card, card.cancel, card.done);
    }
}
