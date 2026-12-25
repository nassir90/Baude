//! The chat's sign-in card, at the chat's end: what its host says of the chat's sign-in (a turn
//! failed for want of it: "Claude Code isn't signed in", Claude's reason, Sign in), or this window's own sign-in going
//! on (/login, or Sign in pressed): the page to open, a box for the code the page shows, Cancel; once signed in, who
//! as, and Send again for what the failed turn sent. client_core::chat_login decides what it says (as GTK's
//! chat_login.rs).

use frontend_gpui::link_menu::LinkMenu as _;
#[allow(unused_imports)]
use frontend_gpui::{host_pages::HostPagesOps as _, resources::{ResCore as _, databases::DatabasesOps as _, docker::DockerOps as _, kube::KubeOps as _, kube_home::KubeHomeOps as _}};
use std::sync::Arc;

use client_core::{chat_login, copy::say, history::ChatBlock, state::HostItem, subscriptions::SignInCard};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
};

use super::Shell;

/// This window's own sign-in: the chat it's for, its connection (dropped: stopped), what its card says.
pub(super) struct Running {
    item: HostItem,
    /// The subscription the chat was on as it began: let go of once the chat's on another.
    on: Option<(&'static str, Option<String>)>,
    sign_in: Option<Arc<chat_login::ChatSignIn>>,
    // Cancel callbacks when this attempt is cancelled or replaced, even
    // when the next attempt belongs to the same chat.
    _watch: gpui::Task<()>,
    card: SignInCard,
    /// The page opened in this machine's browser already (once).
    opened: bool,
    /// A turn had failed for want of signing in as it started: Send again once it's done (not for a /login asked
    /// for ahead).
    retry: bool,
}

/// The card's state: this window's sign-in, the code's box, a scene's card.
#[derive(Default)]
pub(super) struct Login {
    running: Option<Running>,
    code: Option<Entity<InputState>>,
    /// A sign-in begun since the code's box was last emptied: emptied as the window's next drawn.
    clear_code: bool,
    /// Sign in asked for, for a chat on an account of its own: that account's dialog opened as the window's next drawn.
    account: bool,
    pub scene: Option<String>,
}

impl Login {
    /// A scene's card (login:needed, login:page) drawn in its place, else what the chat's sign-in says.
    pub(super) fn with_scene(scene: Option<String>) -> Self {
        Self { scene, ..Default::default() }
    }
}

impl Shell {
    /// Whether the open chat's sign-in is at its page or waits for its code (one left for another chat isn't waited on).
    pub(super) fn signing_in(&self) -> bool {
        self.own_sign_in().is_some_and(|r| !r.card.done && !r.card.again)
    }

    fn moved_off(&self, r: &Running) -> bool {
        chat_login::moved(&r.on, &self.network.read(|app| chat_login::subscription_of(app, &r.item)))
    }

    /// This window's sign-in for the open chat, if the chat's still on the subscription it was begun for.
    fn own_sign_in(&self) -> Option<&Running> {
        let open = self.view.selected_chat.as_ref()?;
        self.login.running.as_ref().filter(|r| &r.item == open && !self.moved_off(r))
    }

    /// /login (args: claude auth login's), or Sign in: claude auth login run on the open chat's host, for it; for a chat
    /// on an account of its own, that account's sign-in, or a new token for it, as Subscriptions asks for them.
    pub(super) fn login_start(&mut self, args: Vec<String>, cx: &mut Context<Self>) {
        let Some(item) = self.view.selected_chat.clone().filter(|c| !c.host.is_empty()) else {
            return self.toast(say("chat_notes.login_needs_chat", &[]), cx);
        };
        if self.network.read(|app| chat_login::account_of(app, &item)).is_some() {
            self.login.account = true;
            return cx.notify();
        }
        let Some(address) = self.network.read(|app| app.hosts.remotes.get(&item.host).map(|r| r.way())) else { return };
        let retry = self
            .network
            .read(|app| chat_login::login_of(app, &item))
            .is_some_and(|l| l.state == client_core::wire::types::ChatLoginState::Needed);
        let on = self.network.read(|app| chat_login::subscription_of(app, &item));
        let owner = item.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let started = self.runtime.spawn(chat_login::ChatSignIn::start(address, Some(item.id.clone()), args, tx));
        let watch = cx.spawn(async move |weak, cx| {
            let got = started.await;
            let kept = weak.update(cx, |this, cx| {
                match got {
                    Ok(Ok(sign_in)) => {
                        if let Some(r) = this.login.running.as_mut().filter(|r| r.item == item) {
                            r.sign_in = Some(Arc::new(sign_in));
                        }
                    }
                    Ok(Err(why)) => this.login_ended(&item, Err(why)),
                    Err(why) => this.login_ended(&item, Err(why.to_string())),
                }
                cx.notify();
            });
            if kept.is_err() {
                return;
            }
            while let Some(heard) = rx.recv().await {
                let going = weak.update(cx, |this, cx| {
                    let done = match heard {
                        chat_login::Heard::Line(line) => {
                            let here = this.frame.local.as_deref() == Some(item.host.as_str());
                            let Some(r) = this.login.running.as_mut().filter(|r| r.item == item) else { return false };
                            r.card.heard(&line);
                            // (the page, opened in this machine's browser once: a chat here's claude opens it itself)
                            let url = r.card.body.as_ref().and_then(|b| b.1.as_ref()).map(|l| l.1.clone());
                            if let Some(url) = url.filter(|_| !r.opened && !here) {
                                r.opened = true;
                                cx.open_url(&url);
                            }
                            false
                        }
                        chat_login::Heard::End(got) => {
                            this.login_ended(&item, got);
                            true
                        }
                    };
                    cx.notify();
                    !done
                });
                if !matches!(going, Ok(true)) {
                    return;
                }
            }
        });
        self.login.running = Some(Running {
            item: owner,
            on,
            sign_in: None,
            _watch: watch,
            card: SignInCard::code("sign_in.signing_in"),
            opened: false,
            retry,
        });
        self.login.clear_code = true;
        cx.notify();
    }

    fn login_ended(&mut self, item: &HostItem, got: Result<Option<String>, String>) {
        let Some(r) = self.login.running.as_mut().filter(|r| &r.item == item) else { return };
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
    fn login_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(code_box) = self.login.code.clone() else { return };
        let code = code_box.read(cx).value().trim().to_owned();
        let Some(r) = self.login.running.as_mut() else { return };
        let Some(sign_in) = r.sign_in.clone().filter(|_| !code.is_empty()) else { return };
        r.card.code_sent();
        code_box.update(cx, |s, cx| s.set_value("", window, cx));
        self.runtime.spawn(async move {
            sign_in.code(&code).await;
        });
        cx.notify();
    }

    /// Send again, once signed in: what the failed turn sent, sent again.
    fn login_send_again(&mut self, cx: &mut Context<Self>) {
        if self.pending || self.chat_busy() {
            return;
        }
        self.login.running = None;
        let Some(item) = self.view.selected_chat.clone() else { return };
        let text = self.history.blocks.iter().rev().find_map(|b| match b {
            ChatBlock::User(t) => Some(t.clone()),
            _ => None,
        });
        if let Some(text) = text {
            self.say_again(item, text, cx);
        }
        cx.notify();
    }

    /// /logout: claude auth logout on this machine (the open chat's on another: said to do it there).
    pub(super) fn logout(&mut self, cx: &mut Context<Self>) {
        let host = self.view.selected_chat.as_ref().map(|c| c.host.clone()).or_else(|| self.host_for_new());
        if let Some(host) = host.filter(|h| self.frame.local.as_deref() != Some(h.as_str())) {
            let name = self.res_host_name(&host);
            return self.toast(say("sign_in.signs_out_there", &[("host", name.as_str().into())]), cx);
        }
        // (off the window's thread: claude takes a moment)
        let out = self.runtime.spawn_blocking(|| std::process::Command::new("claude").args(["auth", "logout"]).output());
        cx.spawn(async move |weak, cx| {
            let said = match out.await {
                Ok(Ok(o)) if o.status.success() => say("chat_notes.signed_out", &[]),
                Ok(Ok(o)) => String::from_utf8_lossy(&o.stderr).trim().to_owned(),
                Ok(Err(why)) => why.to_string(),
                Err(_) => say("sign_in.failed", &[]),
            };
            let _ = weak.update(cx, |this, cx| this.toast(said, cx));
        })
        .detach();
    }

    /// As the window's drawn: one of this window's sign-ins that's over, for a chat no longer open, let go of (its host's
    /// say from then on), and one whose chat was moved to another subscription, stopped if it's going on; the code's box
    /// made once one asks for it.
    pub(super) fn login_follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.view.selected_chat.as_ref();
        if self.login.running.as_ref().is_some_and(|r| self.moved_off(r) || (r.card.done || r.card.again) && Some(&r.item) != open) {
            self.login.running = None;
        }
        if std::mem::take(&mut self.login.account)
            && let Some(item) = self.view.selected_chat.clone()
            && let Some(account) = self.network.read(|app| chat_login::account_of(app, &item))
        {
            self.chat_account_form(&item.host, &item.id, account, window, cx);
        }
        let wants_code = self.login.scene.as_deref() == Some("page") || self.login.running.as_ref().is_some_and(|r| r.card.code_box);
        if wants_code && self.login.code.is_none() {
            self.login.code = Some(cx.new(|cx| InputState::new(window, cx).placeholder(say("sign_in.code_hint", &[]))));
            // (Continue lit as soon as there's a code)
            if let Some(code) = &self.login.code {
                cx.subscribe(code, |_, _, _: &gpui_kit::input::InputEvent, cx| cx.notify()).detach();
            }
        }
        // (a new sign-in's box empty: no code typed for one cancelled or failed)
        if std::mem::take(&mut self.login.clear_code)
            && let Some(code) = self.login.code.clone()
        {
            code.update(cx, |s, cx| s.set_value("", window, cx));
        }
    }

    /// The card as it is now for the open chat: this window's own sign-in for it, else its host's say, else none.
    pub(super) fn login_card(&self, cx: &mut Context<Self>) -> Option<(AnyElement, bool)> {
        let item = self.view.selected_chat.clone();
        let (card, cancel, again) = if let Some(scene) = self.login.scene.clone() {
            let card = scene_card(&scene);
            (card.clone(), card.cancel, card.done)
        } else if let Some(r) = self.own_sign_in() {
            (r.card.clone(), r.card.cancel, r.card.done && r.retry)
        } else {
            let item = item?;
            let login = self.network.read(|app| chat_login::login_of(app, &item))?;
            let host = (self.frame.local.as_deref() != Some(item.host.as_str())).then(|| self.res_host_name(&item.host));
            let account = self.network.read(|app| chat_login::account_of(app, &item));
            let card = chat_login::card_of(&login, host.as_deref(), account.as_ref());
            let done = card.done;
            (card, false, done)
        };
        let replaces_error = card.again && chat_login::replaces_error(
            self.shown.last().map(|block| block.as_ref()),
            card.body.as_ref().map(|body| body.0.as_str()),
        );
        let theme = cx.theme().clone();
        let code_box = card.code_box.then(|| self.login.code.clone()).flatten();
        let typed = code_box.as_ref().is_some_and(|c| !c.read(cx).value().trim().is_empty());
        let body = card.body.clone().map(|(before, link, after)| {
            let mut line = div().flex().flex_wrap().when(card.dim, |el| el.text_color(theme.muted_foreground)).child(before);
            if let Some((label, url)) = link {
                line = line.child(
                    div()
                        .id("sign-in-link")
                        .text_color(theme.link)
                        .cursor_pointer()
                        .child(label)
                        .link_menu(url.as_str())
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
            line.child(after)
        });
        let buttons = div()
            .flex()
            .gap(px(6.))
            .when(card.again, |el| {
                el.child(
                    Button::new("sign-in-start")
                        .primary()
                        .small()
                        .label(say("sign_in.sign_in", &[]))
                        .on_click(cx.listener(|this, _, _, cx| this.login_start(Vec::new(), cx))),
                )
            })
            .when(cancel, |el| {
                el.child(
                    Button::new("sign-in-cancel")
                        .small()
                        .label(say("common.cancel", &[]))
                        // (its connection dropped: the sign-in there stopped; the card says again what its host says)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.login.running = None;
                            cx.notify();
                        })),
                )
            })
            .when(again, |el| {
                el.child(
                    Button::new("sign-in-again")
                        .small()
                        .label(say("sign_in.send_again", &[]))
                        .on_click(cx.listener(|this, _, _, cx| this.login_send_again(cx))),
                )
            });
        Some((
            div()
                .mx(px(10.))
                .mb(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .px(px(12.))
                .py(px(8.))
                // (as GTK's .perm-card: the warning colour's edge)
                .rounded(px(frontend_gpui::theme::number_or("radius.card", 8., cx)))
                .border_1()
                .border_color(theme.warning)
                .child(div().font_weight(FontWeight::BOLD).child(card.title.clone()))
                .children(body)
                .children(code_box.map(|code| {
                    div()
                        .flex()
                        .gap(px(6.))
                        .items_center()
                        .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                            if ev.keystroke.key == "enter" {
                                this.login_paste(window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(div().flex_1().child(Input::new(&code)))
                        .child(
                            Button::new("sign-in-code")
                                .primary()
                                .small()
                                .label(say("common.continue", &[]))
                                .map(|b| gpui_kit::Disableable::disabled(b, !typed))
                                .on_click(cx.listener(|this, _, window, cx| this.login_paste(window, cx))),
                        )
                }))
                .children(card.note.clone().map(|note| div().text_color(theme.muted_foreground).child(note)))
                .child(buttons)
                .into_any_element(),
            replaces_error,
        ))
    }
}

pub(super) const EXPIRED_REASON: &str = "OAuth token has expired. Please obtain a new token or refresh your existing token.";

/// A scene's card (login:needed, login:page): its host saying the chat isn't signed in, or a sign-in of this window's
/// at its page.
fn scene_card(which: &str) -> SignInCard {
    use client_core::wire::types::{ChatLogin, ChatLoginState};
    match which {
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
                reason: Some(Some(EXPIRED_REASON.into())),
                who: None,
                turn: None,
            },
            Some("another machine"),
            None,
        ),
    }
}
