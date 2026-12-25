//! A Bot's browser drawn (the Browser page's pane, and its window of its own): its Pane's picture of the page, its bar
//! and prompts, the pointer and keys sent to it. Baude's side panel's, and the window ☰ → Browser opens on another
//! host (Baude's and Record's: C-781).

use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use client_core::{
    copy::say,
    network::Network,
    side_panel::browser::{
        self as core, Body, Card, Pane,
        history::{Offer, domain},
        input::{Button as MouseKind, Mods},
        pointer,
    },
};
use gpui::{
    AnyElement, App, AppContext, Bounds, ClipboardItem, Context, Corners, Entity, FocusHandle,
    Focusable, Hsla, InteractiveElement, IntoElement, KeyDownEvent, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels, Render,
    RenderImage, ScrollDelta, ScrollEvent, StatefulInteractiveElement, Styled, StyledImage,
    Window, WindowBounds, WindowOptions, canvas, div, img, point, prelude::FluentBuilder, px, size,
    svg,
};
use gpui_kit::{
    ActiveTheme, Disableable, Icon, Root, Selectable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::DropdownMenu as _,
};

use crate::{
    skin::{Skin, decode},
    ui::{Metrics, column, inside, row},
};

type Fields = Vec<(&'static str, Entity<InputState>)>;

/// Vertical space above and below the browser controls.
pub const BAR_GAP: f32 = 4.;
const BAR_H: f32 = crate::ui::BROWSER_BUTTON;

/// One Browser page: its Pane, drawn.
pub struct BrowserPane {
    pub pane: Pane,
    window_mode: bool,
    network: Network,
    handle: tokio::runtime::Handle,
    address: Entity<InputState>,
    address_shown: String,
    /// The listing's looked at every second, while the page is shown.
    ticking: bool,
    address_focused: bool,
    focus: FocusHandle,
    image: Option<(i64, Arc<RenderImage>)>,
    decoding: Option<i64>,
    prompts: Vec<(Card, Fields)>,
    prompt_ids: Option<Vec<String>>,
    picture: Rc<Cell<Bounds<Pixels>>>,
    glow: Option<((u32, u32, u32, u8), Arc<RenderImage>)>,
    profile_search: Entity<InputState>,
    exit_search: Entity<InputState>,
    offers: Vec<Offer>,
    offer_at: Option<usize>,
    pub skin: Option<Rc<Skin>>,
    pub metrics: Option<Metrics>,
    /// Usable width between the dock’s side insets.
    pub dock_width: f32,
    pub scened: bool,
    pub shell_overlay: bool,
    picker_open: Rc<Cell<bool>>,
    /// A window's: the panel's page it came out of.
    panel: Option<gpui::WeakEntity<BrowserPane>>,
    /// The panel's: the window it's out in.
    out_window: Option<gpui::AnyWindowHandle>,
    /// Where the window it's moved out into opens (a scene's: over the main window), else centred.
    pub window_at: Option<Bounds<Pixels>>,
    /// Its Bot's browser hosted in Baude, drawn last time itself (emission/host.rs): no frames decoded nor asked for.
    native: bool,
    /// The page last drawn here, told whether something's over it (EmissionView::covered).
    covering: Option<gpui::WeakEntity<crate::emission::EmissionView>>,
}

impl BrowserPane {
    /// The listing looked at every second while the page is shown (the glow as the Bot's turn is, its browser on a
    /// phone or back); stopped once it's hidden, started again as it's shown.
    pub fn tick(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.ticking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let going = this.update(cx, |p, cx| {
                    if !p.pane.shown() {
                        p.ticking = false;
                        return false;
                    }
                    // (its pointer's to fade out by now; its browser's still to be brought here, asked for as it's
                    // drawn (hosted))
                    let fades = p.pane.presence_wanted() && p.pane.pointer.busy();
                    if p.pane.presence_check() || fades || p.to_host() {
                        cx.notify();
                    }
                    true
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn new(
        network: Network,
        handle: tokio::runtime::Handle,
        window_mode: bool,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (pane, mut events) = Pane::new(handle.clone(), network.clone(), window_mode);
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                let gone = this
                    .update(cx, |p, cx| {
                        if p.pane.handle(event) {
                            p.after(cx);
                            cx.notify();
                        }
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        })
        .detach();
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder(say("browser.address", &[])));
        cx.subscribe_in(
            &address,
            window,
            |this, input, event, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let mut text = input.read(cx).value().to_string();
                    if let Some(at) = this.offer_at.filter(|_| !this.offers.is_empty())
                        && let Some(offer) = this.offers.get(at)
                    {
                        text = offer.url.clone();
                    }
                    this.offers.clear();
                    this.offer_at = None;
                    this.pane.submit_address(&text);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
                InputEvent::Change => {
                    if this.window_mode && this.address_focused {
                        let typed = input.read(cx).value().to_string();
                        if typed != this.address_shown {
                            this.offers = this.pane.suggest(&typed);
                            this.offer_at = None;
                        }
                    }
                    cx.notify();
                }
                InputEvent::Focus => this.address_focused = true,
                InputEvent::Blur => {
                    this.address_focused = false;
                    this.offers.clear();
                    cx.notify();
                }
            },
        )
        .detach();
        Self {
            ticking: false,
            pane,
            window_mode,
            network,
            handle,
            address,
            address_shown: String::new(),
            address_focused: false,
            focus: cx.focus_handle(),
            image: None,
            decoding: None,
            prompts: Vec::new(),
            prompt_ids: None,
            picture: Rc::new(Cell::new(Bounds::default())),
            glow: None,
            profile_search: crate::host_list::search(window, cx),
            exit_search: crate::host_list::search(window,cx),
            offers: Vec::new(),
            offer_at: None,
            skin: None,
            metrics: Some(metrics),
            dock_width: 0.,
            scened: false,
            shell_overlay: false,
            picker_open: Rc::default(),
            panel: None,
            out_window: None,
            window_at: None,
            native: false,
            covering: None,
        }
    }

    /// After the Pane changed: a new frame decoded (and acked once it's in), the clipboard written.
    pub fn after(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.pane.clipboard.take() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        // (hosted here: its streamed frames not drawn nor asked for again, its pages shown themselves)
        if self.native {
            return;
        }
        match &self.pane.frame {
            None => {
                self.image = None;
                self.decoding = None;
            }
            Some(frame)
                if self.image.as_ref().map(|(s, _)| *s) != Some(frame.seq)
                    && self.decoding != Some(frame.seq) =>
            {
                let (seq, bytes) = (frame.seq, frame.jpeg.clone());
                self.decoding = Some(seq);
                cx.spawn(async move |this, cx| {
                    let image = cx
                        .background_executor()
                        .spawn(async move { decode(&bytes) })
                        .await;
                    let _ = this.update(cx, |p, cx| {
                        if p.decoding == Some(seq) {
                            p.decoding = None;
                            if let Some(image) = image {
                                p.image = Some((seq, image));
                            }
                            p.pane.frame_shown(seq);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            _ => {}
        }
    }

    /// Whose browser it is, if it's one that can be hosted here.
    #[cfg(target_os = "macos")]
    fn hostable(&self) -> Option<&client_core::side_panel::browser::Whose> {
        // (a scene's picture of a page (browser-frame): drawn as it is, not this Mac's real page over it)
        if self.pane.still() {
            return None;
        }
        let whose = self.pane.whose.as_ref().filter(|w| !w.default)?;
        // (only this Mac's own host's Bots: another host's browser is its own machine's)
        let here = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        (here.is_some() && self.pane.remote == here).then_some(whose)
    }

    /// Whether its browser's one to be hosted here that isn't yet.
    fn to_host(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.hostable().is_some_and(|whose| {
            crate::emission::host::here(&whose.id, Some(whose.name.as_str()).filter(|n| !n.is_empty())).is_none()
        });
        #[cfg(not(target_os = "macos"))]
        false
    }

    /// The pane's Bot's browser, if it's hosted in Baude (macOS, a Bot of this Mac's host, in this window): its pages
    /// drawn here themselves; the takeover asked for if it isn't yet (emission/host.rs want), streamed meanwhile.
    #[cfg(target_os = "macos")]
    fn hosted(&self, window: &Window, cx: &mut App) -> Option<Entity<crate::emission::EmissionView>> {
        let whose = self.hostable()?;
        let name = Some(whose.name.as_str()).filter(|n| !n.is_empty());
        let Some(hosted) = crate::emission::host::here(&whose.id, name) else {
            crate::emission::host::want(&whose.id, name, cx);
            return None;
        };
        // (made in another Baude window: its pages can only be drawn there, so this one streams)
        (hosted.window == window.window_handle().window_id()).then_some(hosted.view)
    }

    #[cfg(not(target_os = "macos"))]
    fn hosted(&self, _window: &Window, _cx: &mut App) -> Option<Entity<crate::emission::EmissionView>> {
        None
    }

    fn act(&mut self, f: impl FnOnce(&mut Pane), cx: &mut Context<Self>) {
        f(&mut self.pane);
        self.after(cx);
        cx.notify();
    }

    /// Its browser out in a window of its own (on), or back in the panel.
    pub fn disembody(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !on {
            if let Some(handle) = self.out_window.take() {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            self.pane.set_out(false);
            cx.notify();
            return;
        }
        let Some(chat) = self.pane.chat.clone() else {
            return;
        };
        self.pane.set_out(true);
        let me = cx.entity().downgrade();
        let (network, handle, skin, metrics) = (
            self.network.clone(),
            self.handle.clone(),
            self.skin.clone(),
            self.metrics.expect("set as it's made"),
        );
        let _ = window;
        // (opened once this frame's drawn: a window opened while one draws leaves its elements behind)
        let at = self.window_at;
        let back = me.clone();
        cx.defer(move |cx| {
            // (a window opens as a task now: the pane takes its handle once it's open)
            let opening = open_window(core::ProfileTarget::Chat(chat), network, handle, skin, metrics, Some(me), at, cx);
            cx.spawn(async move |cx| {
                let handle = opening.await.ok().map(gpui::AnyWindowHandle::from);
                if let Some(pane) = back.upgrade() {
                    pane.update(cx, |p, cx| {
                        p.out_window = handle;
                        cx.notify();
                    });
                }
            })
            .detach();
        });
        cx.notify();
    }

    /// Save as PDF…: where, asked (Downloads, the page's name), then the page in front made a PDF
    /// where the Bot's browser is and written there, "Saved <name>" said on the page's line.
    fn ask_pdf(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.pane.pdf_name() else { return };
        let asked = cx.prompt_for_new_path(&client_core::emission::address::downloads_folder(), Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = asked.await else { return };
            let _ = this.update(cx, |this, cx| this.act(|p| p.save_pdf(path), cx));
        })
        .detach();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let m = mods(&k.modifiers);
        // (Cmd+L / Ctrl+L: the address; a window's Ctrl/Cmd+T, W, R)
        if (m.ctrl || m.cmd) && !m.shift && !m.alt {
            match k.key.as_str() {
                "l" => {
                    self.address.update(cx, |s, cx| s.focus(window, cx));
                    cx.stop_propagation();
                    return;
                }
                "t" if self.window_mode => {
                    self.act(Pane::new_tab, cx);
                    cx.stop_propagation();
                    return;
                }
                "w" if self.window_mode => {
                    self.act(
                        |p| {
                            if let Some(t) = p.selected() {
                                p.close_tab(&t.id);
                            }
                        },
                        cx,
                    );
                    cx.stop_propagation();
                    return;
                }
                "r" if self.window_mode => {
                    self.act(Pane::reload, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        // (Up and Down over what a window's address offers)
        if self.address_focused && !self.offers.is_empty() {
            let n = self.offers.len();
            match k.key.as_str() {
                "down" => {
                    self.offer_at = Some(self.offer_at.map_or(0, |i| (i + 1).min(n - 1)));
                    cx.notify();
                    cx.stop_propagation();
                }
                "up" => {
                    self.offer_at = self.offer_at.and_then(|i| i.checked_sub(1));
                    cx.notify();
                    cx.stop_propagation();
                }
                "escape" => {
                    self.offers.clear();
                    cx.notify();
                    cx.stop_propagation();
                }
                _ => {}
            }
        }
    }

    fn on_page_key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let m = mods(&k.modifiers);
        let ch = k.key_char.as_ref().and_then(|s| {
            let mut chars = s.chars();
            let c = chars.next()?;
            chars.next().is_none().then_some(c)
        });
        let ch = ch.or_else(|| {
            let mut chars = k.key.chars();
            let c = chars.next()?;
            chars.next().is_none().then_some(c)
        });
        let took = self.pane.key(&k.key, ch, m);
        let primary = if core::input::primary_is_cmd() {
            m.cmd && !m.ctrl
        } else {
            m.ctrl && !m.cmd
        };
        if took && primary && !m.shift && !m.alt && k.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.pane.paste(&text);
            }
        }
        if took {
            self.after(cx);
            cx.stop_propagation();
        }
    }

    fn local(&self, at: gpui::Point<Pixels>) -> (f64, f64) {
        let b = self.picture.get();
        (
            f64::from(f32::from(at.x - b.origin.x)),
            f64::from(f32::from(at.y - b.origin.y)),
        )
    }
}

impl Focusable for BrowserPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn mods(m: &Modifiers) -> Mods {
    Mods {
        shift: m.shift,
        ctrl: m.control,
        alt: m.alt,
        cmd: m.platform,
    }
}

fn flat_icon(id: &'static str, path: &'static str, tip: String) -> Button {
    crate::ui::browser_button(id, path).tooltip(tip)
}

impl Render for BrowserPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let metrics = self.metrics.expect("set as it's made");
        // (the picture's size, as it was laid out last: the frames asked for at it)
        let b = self.picture.get();
        let (pw, ph) = (
            f64::from(f32::from(b.size.width)),
            f64::from(f32::from(b.size.height)),
        );
        if pw > 0. && ph > 0. {
            self.pane
                .set_picture(pw, ph, f64::from(window.scale_factor()));
        }
        // (the address: the tab in front's, unless something's being typed there)
        if !self.address_focused && self.address_shown != self.pane.address {
            self.address_shown = self.pane.address.clone();
            let text = self.address_shown.clone();
            self.address
                .update(cx, |s, cx| s.set_value(text, window, cx));
        }
        // (the prompt cards made again only when the prompts change: what's typed kept)
        let cards = self.pane.cards();
        let ids: Vec<String> = cards.iter().map(|c| c.id.clone()).collect();
        if self.prompt_ids.as_ref() != Some(&ids) {
            self.prompt_ids = Some(ids);
            self.prompts = cards
                .into_iter()
                .map(|card| {
                    let mut fields: Fields = Vec::new();
                    if let Some(default) = &card.text_field {
                        let d = default.clone();
                        fields.push((
                            "text",
                            cx.new(|cx| InputState::new(window, cx).default_value(d)),
                        ));
                    }
                    if card.sign_in {
                        fields.push((
                            "user",
                            cx.new(|cx| {
                                InputState::new(window, cx)
                                    .placeholder(say("browser.user_name", &[]))
                            }),
                        ));
                        fields.push((
                            "password",
                            cx.new(|cx| {
                                InputState::new(window, cx)
                                    .placeholder(say("browser.password", &[]))
                                    .masked(true)
                            }),
                        ));
                    }
                    (card, fields)
                })
                .collect();
        }
        let out = self.pane.is_out();
        let drives = self.pane.drives();
        let has = self.pane.whose.is_some();
        let loading = self.pane.loading();
        let read_only = self.pane.read_only;
        // (another's machine's: watched, and each control says why it's no more)
        let barred = self.pane.barred();
        let tip = |key: &str| barred.clone().unwrap_or_else(|| say(key, &[]));
        let accent = theme.primary;

        // ---- the bar
        let back = flat_icon(
            "b-back",
            "adwaita/go-previous-symbolic.svg",
            tip("browser.back"),
        )
        .disabled(!drives)
        .cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.act(Pane::back, cx)));
        let fwd = flat_icon(
            "b-fwd",
            "adwaita/go-next-symbolic.svg",
            tip("browser.forward"),
        )
        .disabled(!drives)
        .on_click(cx.listener(|this, _, _, cx| this.act(Pane::forward, cx)));
        let reload = flat_icon(
            "b-reload",
            if loading {
                "adwaita/process-stop-symbolic.svg"
            } else {
                "adwaita/view-refresh-symbolic.svg"
            },
            tip("browser.reload"),
        )
        .disabled(!drives)
        .on_click(cx.listener(|this, _, _, cx| this.act(Pane::reload, cx)));
        // (the bar's spare room, at least ADDRESS_PX: its wrapper flexes and the field fills it, as the composer's field
        // takes its row's; a width reckoned from the icons' guessed size left a gap before them)
        let address = div().flex_1().min_w(px(core::ADDRESS_PX as f32)).child(
            crate::fields::search_field(Input::new(&self.address).disabled(!drives), cx)
                .when(!drives, |el| el.opacity(0.5)),
        );
        let new = flat_icon(
            "b-new",
            "adwaita/tab-new-symbolic.svg",
            tip("browser.new_tab"),
        )
        .disabled(!drives)
        .cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.act(Pane::new_tab, cx)));
        let lock = flat_icon(
            "b-ro",
            "adwaita/changes-prevent-symbolic.svg",
            tip("bot_browser.read_only"),
        )
        .children(crate::steps::mark("browser-barred", barred.clone().unwrap_or_default()))
        .selected(read_only || barred.is_some())
        .disabled(self.pane.phoned || barred.is_some())
        .on_click(cx.listener(move |this, _, _, cx| this.act(|p| p.set_read_only(!read_only), cx)));
        let picker = || {
            let open = self.picker_open.clone();
            move |shown, _: &mut App| open.set(shown)
        };
        let host_pick = (!out && self.pane.hosts.len() > 1).then(|| {
            let hosts = self.pane.hosts.clone();
            let selected = self.pane.remote.clone().unwrap_or_default();
            let owner = cx.entity().downgrade();
            crate::host_list::picker(
                "profile-owner",
                flat_icon("b-host", "adwaita/network-server-symbolic.svg", self.pane.host_tip()),
                &self.profile_search,
                move || {
                    let items = hosts.iter().map(|(key,name)| crate::host_list::Item { faint: None,
                        key: key.clone(), name: name.clone(), icon: Some("adwaita/network-server-symbolic.svg".into()),
                    }).collect();
                    (items,selected.clone())
                },
                move |key,_,cx| {
                    if let Some(owner) = owner.upgrade() {
                        owner.update(cx, |this,cx| {
                            if let Some(i) = this.pane.hosts.iter().position(|(id,_)| id == &key) {
                                this.image = None;
                                this.act(|p| p.pick_host(i),cx);
                            }
                        });
                    }
                }, picker(), cx,
            )
        });
        let exit_pick = (self.window_mode && !self.pane.exit_nodes.is_empty()).then(|| {
            let items:Vec<_> = self.pane.exit_nodes.iter().map(|(key,name)| crate::host_list::Item { faint: None,
                key:key.clone(), name:name.clone(), icon:Some("adwaita/network-server-symbolic.svg".into()),
            }).collect();
            let selected = self.pane.exit_node.clone();
            let owner = cx.entity().downgrade();
            crate::host_list::picker(
                "remote-exit",
                Button::new("remote-exit-button").ghost().label(self.pane.exit_label()).disabled(read_only || barred.is_some()),
                &self.exit_search,
                move || (items.clone(),selected.clone()),
                move |key,_,cx| if let Some(owner)=owner.upgrade(){
                    owner.update(cx,|this,cx|this.act(|p|p.choose_exit(key),cx))
                }, picker(),cx,
            )
        });
        let out_toggle = (!self.window_mode && has).then(|| {
            flat_icon(
                "b-out",
                "adwaita/window-new-symbolic.svg",
                (if out { core::PUT_BACK } else { core::MOVE_OUT }).to_owned(),
            )
            .selected(out)
            .cursor_pointer().on_click(cx.listener(move |this, _, window, cx| this.disembody(!out, window, cx)))
        });
        let bar = if self.window_mode {
            row()
                .w_full()
                .mt(px(BAR_GAP)).h(px(BAR_H)).flex_shrink_0()
                .px(px(6.))
                .gap(px(2.))
                .child(back)
                .child(fwd)
                .child(reload)
                .child(address)
                .child(new)
                .child(
                    div()
                        .px(px(6.))
                        .text_color(theme.muted_foreground)
                        .child(format!("{} · {}", self.pane.profile(), self.pane.owner())),
                )
                .children(host_pick)
                .children(exit_pick)
                .child(lock)
                // (its menu, Emission's own window's: Save as PDF… of the page in front)
                .child({
                    let me = cx.entity().downgrade();
                    let open = self.picker_open.clone();
                    flat_icon("b-menu", "adwaita/open-menu-symbolic.svg", say("chat_header.menu", &[]))
                        .disabled(self.pane.phoned || barred.is_some())
                        .dropdown_menu(move |menu, _, _| {
                            let me = me.clone();
                            menu.item(gpui_kit::menu::PopupMenuItem::new(say("browser.save_pdf", &[])).on_click(move |_, _, cx| {
                                if let Some(me) = me.upgrade() {
                                    me.update(cx, |this, cx| this.ask_pdf(cx));
                                }
                            }))
                        }).on_visibility_change(move |shown| open.set(shown))
                })
        } else if !out && self.dock_width < core::ADDRESS_PX as f32
            + (5 + usize::from(host_pick.is_some()) + usize::from(out_toggle.is_some())) as f32 * (crate::ui::BROWSER_BUTTON + 2.)
        {
            // At the minimum panel width even seven square controls fit
            // in one row. Give the address its own line instead of clipping.
            column().w_full().flex_shrink_0().gap(px(BAR_GAP))
                .child(row().w_full().justify_between()
                    .child(back).child(fwd).child(reload).children(host_pick)
                    .child(new).children(out_toggle).child(lock))
                .child(address.flex_none().w_full())
        } else {
            row()
                .w_full()
                .h(px(BAR_H)).flex_shrink_0()
                .gap(px(2.))
                .when(!out, |el| {
                    el.child(back).child(fwd).child(reload).child(address)
                })
                .when(out, |el| el.child(div().flex_1()))
                .children(host_pick)
                .when(!out, |el| el.child(new))
                .children(out_toggle)
                .when(!out, |el| el.child(lock))
        };

        // ---- the tab strip: only while there's more than one tab
        let tabs = if out { Vec::new() } else { self.pane.tabs() };
        let strip = (tabs.len() > 1).then(|| {
            // (greyed while it can't be driven: read-only, or on a phone)
            let mut strip = row()
                .w_full()
                .px(px(6.))
                .py(px(3.)).flex_shrink_0()
                .gap(px(2.))
                .when(!drives, |el| el.opacity(0.5));
            for (i, t) in tabs.iter().enumerate() {
                let id = t.id.clone();
                let close_id = t.id.clone();
                let selected = t.selected;
                strip = strip.child(
                    row()
                        .id(("b-tab", i))
                        .flex_1()
                        .min_w_0()
                        .h(px(30.))
                        .px(px(8.))
                        .gap(px(4.))
                        .justify_center()
                        .rounded(px(6.))
                        .when(selected, |el| el.bg(theme.foreground.opacity(0.1)))
                        .when(!selected, |el| {
                            el.hover(|s| s.bg(theme.foreground.opacity(0.05)))
                        })
                        .when(t.acting, |el| {
                            el.border_1()
                                .border_color(accent.opacity(0.45))
                                .bg(accent.opacity(0.12))
                        })
                        .when(t.loading, |el| {
                            el.child(
                                gpui_kit::spinner::Spinner::new()
                                    .with_size(gpui_kit::Size::XSmall),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(metrics.caption + 0.5))
                                .when(selected, |el| el.font_weight(gpui::FontWeight::SEMIBOLD))
                                .child(t.title.clone()),
                        )
                        .when(selected, |el| {
                            el.child(
                                Button::new(("b-close", i))
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::empty().path("adwaita/window-close-symbolic.svg"))
                                    .tooltip(tip("bot_browser.close_tab"))
                                    .disabled(!drives)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let id = close_id.clone();
                                        this.act(|p| p.close_tab(&id), cx);
                                    })),
                            )
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if drives {
                                let id = id.clone();
                                this.act(|p| p.select_tab(&id), cx);
                            }
                        })),
                );
            }
            strip
        });

        // ---- the prompt cards
        let mut cards = column().px(px(6.)).gap(px(4.));
        if !out {
            for (card, fields) in &self.prompts {
                let mut boxed = column()
                    .mt(px(4.))
                    .gap(px(4.))
                    .rounded(px(metrics.card + 4.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.list)
                    .child(div().px(px(8.)).pt(px(6.)).child(card.text.clone()));
                for (_, f) in fields {
                    boxed = boxed.child(
                        div()
                            .px(px(8.))
                            .child(Input::new(f).disabled(!drives)),
                    );
                }
                let mut buttons = row().justify_end().gap(px(6.)).px(px(8.)).pb(px(6.));
                let answer = |accept: bool, label: String, idx: &'static str| {
                    let (id, fields) = (card.id.clone(), fields.clone());
                    let mut b = Button::new((
                        idx,
                        card.id.len() + id.chars().map(|c| c as usize).sum::<usize>(),
                    ))
                    .small()
                    .label(label)
                    .disabled(!drives || (accept && card.ok_disabled))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let values: Vec<(&str, String)> = fields
                            .iter()
                            .map(|(k, f)| (*k, f.read(cx).value().to_string()))
                            .collect();
                        let id = id.clone();
                        this.act(|p| p.answer_prompt(&id, accept, &values), cx);
                    }));
                    if accept {
                        b = b.primary();
                    }
                    b
                };
                if card.cancel {
                    buttons = buttons.child(answer(false, say("common.cancel", &[]), "b-cancel"));
                }
                buttons = buttons.child(answer(true, say("common.ok", &[]), "b-ok"));
                cards = cards.child(boxed.child(buttons));
            }
        }

        // ---- the page
        let look = if self.pane.presence_wanted() {
            let look = self.pane.pointer.look();
            if self.pane.pointer.busy() {
                window.request_animation_frame();
            }
            Some(look)
        } else {
            None
        };
        let rect = self.pane.frame_rect();
        let rgb = {
            let c = accent.to_rgb();
            (c.r as f64, c.g as f64, c.b as f64)
        };
        let glow = match (&look, rect) {
            (Some(look), Some((_, _, w, h, _, _))) if look.glow > 0. => {
                let k = window.scale_factor() as f64;
                let (gw, gh) = ((w * k).round() as u32, (h * k).round() as u32);
                let bucket = (look.glow * 16.).round() as u8;
                let key = (gw, gh, rgb_key(rgb), bucket);
                if self.glow.as_ref().map(|(k, _)| *k) != Some(key) && gw > 0 && gh > 0 {
                    let mut px = pointer::glow_frame(gw as usize, gh as usize, rgb, k);
                    let alpha = f64::from(bucket) / 16.;
                    // (premultiplied RGBA made straight BGRA, the glow's fade in it)
                    for p in px.chunks_exact_mut(4) {
                        let a = p[3];
                        let (r, g, b) = if a > 0 {
                            let un = |c: u8| ((u32::from(c) * 255) / u32::from(a)).min(255) as u8;
                            (un(p[0]), un(p[1]), un(p[2]))
                        } else {
                            (0, 0, 0)
                        };
                        p[0] = b;
                        p[1] = g;
                        p[2] = r;
                        p[3] = (f64::from(a) * alpha).round() as u8;
                    }
                    if let Some(buf) = image::RgbaImage::from_raw(gw, gh, px) {
                        self.glow =
                            Some((key, Arc::new(RenderImage::new([image::Frame::new(buf)]))));
                    }
                }
                self.glow.as_ref().map(|(_, i)| i.clone())
            }
            _ => None,
        };
        let picture_cell = self.picture.clone();
        // (where the frame sits for the picture's size as it's laid out this frame, not as render last saw it: mid
        // resize the glow and the Bot's pointer fit the page now, P543)
        let place = self.pane.frame_place();
        let frame_at = move |b: Bounds<Pixels>| {
            place?.rect((f64::from(f32::from(b.size.width)), f64::from(f32::from(b.size.height))))
        };
        let presence = canvas(
            move |bounds, window, _| {
                // (laid out at a new size: drawn again, render then making the glow at it and asking for frames at it)
                if picture_cell.get().size != bounds.size {
                    window.request_animation_frame();
                }
                picture_cell.set(bounds);
                bounds
            },
            move |_, bounds, window, _| {
                let (Some(look), Some((x, y, w, h, sx, sy))) = (look, frame_at(bounds)) else {
                    return;
                };
                let o = bounds.origin;
                let at = |px_: f64, py_: f64| point(o.x + px(px_ as f32), o.y + px(py_ as f32));
                let frame = Bounds {
                    origin: at(x, y),
                    size: size(px(w as f32), px(h as f32)),
                };
                window.with_content_mask(Some(gpui::ContentMask { bounds: frame }), |window| {
                    if let Some(glow) = glow {
                        let _ = window.paint_image(frame, frame, Corners::default(), glow, 0, false);
                    }
                    paint_pointer(window, &look, rgb, &at, x, y, sx, sy);
                });
            },
        )
        .absolute()
        .size_full();
        // (a Bot of this Mac's: its browser hosted here and shown itself, whatever the stream says: emission/host.rs)
        let native = if matches!(self.pane.body, Body::Out) { None } else { self.hosted(window, cx) };
        // (a dialog, Send Feedback or a sheet over the window: the native page, above all the window draws, out of
        // sight and a picture of it in its place till they're gone, BaudeInternal#573)
        let over = crate::emission::window_overlay(window, cx) || self.shell_overlay
            || (cfg!(target_os = "macos") && (self.picker_open.get()
                || (self.window_mode && self.address_focused && !self.offers.is_empty())));
        // (a page covered here and not drawn here any more (the pane closed, another page in its place): uncovered,
        // so it's not left out of sight under its old picture wherever it's drawn next)
        if let Some(old) = self.covering.take()
            && native.as_ref().is_none_or(|v| v.entity_id() != old.entity_id())
            && let Some(old) = old.upgrade()
        {
            old.read(cx).covered(false);
        }
        if let Some(view) = &native {
            view.read(cx).covered(over);
            self.covering = Some(view.downgrade());
        }
        let was_native = std::mem::replace(&mut self.native, native.is_some());
        if was_native && !self.native {
            self.after(cx); // (streamed again: the frame in hand decoded)
        }
        let body: AnyElement = if let Some(view) = native {
            // (out of sight while something's dragged (the panel's edge, say): a native page takes the pointer's moves
            // over it from the window, so a drag across it would stop there)
            column().size_full().when(!(cx.has_active_drag() && window.is_window_active()), |el| el.children(view.read(cx).page())).into_any_element()
        } else { match &self.pane.body {
            Body::Status { title, text } => column()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .px(px(12.))
                .child(
                    svg()
                        .path("adwaita/web-browser-symbolic.svg")
                        .size(px(128.))
                        .text_color(theme.foreground.opacity(0.5)),
                )
                .child(
                    div()
                        .text_size(px(26.))
                        .font_weight(gpui::FontWeight::EXTRA_BOLD)
                        .text_center()
                        .child(crate::words::words("page-title", title.clone())),
                )
                .when(!text.is_empty(), |el| {
                    el.child(div().text_center().child(crate::words::words("page-text", text.clone())))
                })
                .child(presence)
                .into_any_element(),
            Body::Out => column()
                .size_full()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(20.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(theme.muted_foreground)
                        .child(core::DISEMBODIED),
                )
                .child(presence)
                .into_any_element(),
            Body::Page => {
                let mut page = div()
                    .id("b-page")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .overflow_hidden()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_page_key))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, w, cx| {
                            press(this, e, MouseKind::Left, w, cx)
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, e: &MouseDownEvent, w, cx| {
                            press(this, e, MouseKind::Right, w, cx)
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(|this, e: &MouseDownEvent, w, cx| {
                            press(this, e, MouseKind::Middle, w, cx)
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                        let at = this.local(e.position);
                        this.pane.moved(at);
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(release))
                    .on_mouse_up(MouseButton::Right, cx.listener(release))
                    .on_mouse_up(MouseButton::Middle, cx.listener(release))
                    .on_scroll(cx.listener(|this, e: &ScrollEvent, _, _| {
                        let at = this.local(e.position);
                        this.pane.moved(at);
                        match e.delta {
                            ScrollDelta::Lines(d) => {
                                this.pane.scrolled(-f64::from(d.x), -f64::from(d.y), true)
                            }
                            ScrollDelta::Pixels(d) => this.pane.scrolled(
                                -f64::from(f32::from(d.x)),
                                -f64::from(f32::from(d.y)),
                                false,
                            ),
                        }
                    }));
                if let Some((_, image)) = &self.image {
                    // (laid over the page's whole area, kept in proportion, centred: whatever's above it takes)
                    page = page.child(
                        img(image.clone())
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .object_fit(gpui::ObjectFit::Contain),
                    );
                }
                page.child(presence).into_any_element()
            }
        } };
        // (set into the panel as its other pages are: the inside's colour, frosted over a theme's scene)
        let inside = match &self.skin {
            Some(skin) => inside(skin, &theme),
            None => column()
                .border_1()
                .border_color(theme.border)
                .bg(theme.list),
        }
        .flex_1()
        .min_h_0()
        .w_full()
        .child(body);
        let said = self.pane.said.clone().filter(|_| !out).map(|said| {
            div()
                .id("b-said")
                .px(px(8.))
                .py(px(4.))
                .text_color(theme.muted_foreground)
                .child(said.text.clone())
                .when_some(said.tip.clone(), |el, tip| {
                    el.tooltip(move |w, cx| {
                        gpui_kit::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                })
        });
        let offers =
            (self.window_mode && self.address_focused && !self.offers.is_empty()).then(|| {
                let mut list = column()
                    .absolute()
                    .top(px(BAR_GAP + BAR_H))
                    .left(px(120.))
                    .w(px(360.))
                    .p(px(4.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .shadow_md();
                for (i, offer) in self.offers.iter().enumerate() {
                    let url = offer.url.clone();
                    list = list.child(
                        column()
                            .id(("b-offer", i))
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .when(self.offer_at == Some(i), |el| el.bg(theme.accent))
                            .hover(|s| s.bg(theme.accent))
                            .child(
                                div()
                                    .truncate()
                                    .when(!offer.title.is_empty(), |el| {
                                        el.font_weight(gpui::FontWeight::BOLD)
                                    })
                                    .child(if offer.title.is_empty() {
                                        offer.url.clone()
                                    } else {
                                        offer.title.clone()
                                    }),
                            )
                            .when(!offer.title.is_empty(), |el| {
                                el.child(
                                    div()
                                        .truncate()
                                        .text_size(px(metrics.caption))
                                        .text_color(theme.muted_foreground)
                                        .child(domain(&offer.url)),
                                )
                            })
                            .cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                                this.offers.clear();
                                this.pane.submit_address(&url);
                                window.focus(&this.focus, cx);
                                cx.notify();
                            })),
                    );
                }
                gpui::deferred(list)
            });
        if self.window_mode {
            let title = self.pane.window_title();
            window.set_window_title(&title);
        }
        column()
            .id("browser")
            .size_full()
            .relative()
            // (its bar clicked (the address): the keys back from its native page that had them, in a window of its own
            // too)
            .capture_any_mouse_down(|_, window, _| crate::keys_to_gpui(window))
            .on_key_down(cx.listener(Self::on_key))
            .child(bar)
            .children(strip)
            .child(cards)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    // The dock supplies the other three edges in side_pages::panel.
                    .pt(px(BAR_GAP))
                    .when(self.window_mode, |el| el.px(px(6.)).pb(px(6.)))
                    .child(inside),
            )
            .children(said)
            .children(offers)
    }
}

fn press(
    this: &mut BrowserPane,
    e: &MouseDownEvent,
    kind: MouseKind,
    window: &mut Window,
    cx: &mut Context<BrowserPane>,
) {
    window.focus(&this.focus, cx);
    let at = this.local(e.position);
    this.pane.pressed(at, kind, mods(&e.modifiers));
}

fn release(
    this: &mut BrowserPane,
    _e: &MouseUpEvent,
    _w: &mut Window,
    cx: &mut Context<BrowserPane>,
) {
    this.pane.released();
    this.after(cx);
}

fn rgb_key(rgb: (f64, f64, f64)) -> u32 {
    ((rgb.0 * 255.) as u32) << 16 | ((rgb.1 * 255.) as u32) << 8 | (rgb.2 * 255.) as u32
}

/// The rings, chevrons and the Bot's pointer over the page.
#[allow(clippy::too_many_arguments)]
fn paint_pointer(
    window: &mut Window,
    look: &pointer::Look,
    rgb: (f64, f64, f64),
    at: &dyn Fn(f64, f64) -> gpui::Point<Pixels>,
    ox: f64,
    oy: f64,
    sx: f64,
    sy: f64,
) {
    let t = pointer::tokens();
    let a = look.alpha;
    let color = |c: (f64, f64, f64), alpha: f64| -> Hsla {
        gpui::Rgba {
            r: c.0 as f32,
            g: c.1 as f32,
            b: c.2 as f32,
            a: alpha.clamp(0., 1.) as f32,
        }
        .into()
    };
    let circle = |cx_: f64, cy_: f64, r: f64, b: &mut PathBuilder| {
        for i in 0..=32 {
            let th = std::f64::consts::TAU * f64::from(i) / 32.;
            let p = at(cx_ + r * th.cos(), cy_ + r * th.sin());
            if i == 0 {
                b.move_to(p);
            } else {
                b.line_to(p);
            }
        }
        b.close();
    };
    for &(x, y, r, ra) in &look.rings {
        let (cx_, cy_) = (ox + x * sx, oy + y * sy);
        let mut fill = PathBuilder::fill();
        circle(cx_, cy_, r, &mut fill);
        if let Ok(path) = fill.build() {
            window.paint_path(path, color(rgb, 0.22 * ra * a));
        }
        let mut stroke = PathBuilder::stroke(px(t.ring_edge as f32));
        circle(cx_, cy_, r, &mut stroke);
        if let Ok(path) = stroke.build() {
            window.paint_path(path, color(rgb, ra * a));
        }
    }
    for &(x, y, dx, dy, k, ha) in &look.hints {
        let ((ux, uy), (cx_, cy_)) = pointer::hint_at(ox + x * sx, oy + y * sy, dx, dy, k);
        let lines = pointer::chevrons(cx_, cy_, ux, uy);
        for (width, c) in [(t.hint_halo, (1., 1., 1.)), (t.hint_edge, rgb)] {
            let mut b = PathBuilder::stroke(px(width as f32));
            for line in &lines {
                b.move_to(at(line[0].0, line[0].1));
                b.line_to(at(line[1].0, line[1].1));
                b.line_to(at(line[2].0, line[2].1));
            }
            if let Ok(path) = b.build() {
                window.paint_path(path, color(c, ha * a));
            }
        }
    }
    if let Some((px_, py_)) = look.at
        && a > 0.
    {
        let (tx, ty) = (ox + px_ * sx, oy + py_ * sy);
        let arrow = |x: f64, y: f64, mut b: PathBuilder| {
            for (i, (qx, qy)) in pointer::arrow_at(x, y, look.scale).into_iter().enumerate() {
                if i == 0 {
                    b.move_to(at(qx, qy));
                } else {
                    b.line_to(at(qx, qy));
                }
            }
            b.close();
            b.build().ok()
        };
        if let Some(p) = arrow(
            tx + t.arrow_shadow.0,
            ty + t.arrow_shadow.1,
            PathBuilder::fill(),
        ) {
            window.paint_path(p, color((0., 0., 0.), 0.28 * a));
        }
        if let Some(p) = arrow(tx, ty, PathBuilder::fill()) {
            window.paint_path(p, color(rgb, a));
        }
        if let Some(p) = arrow(tx, ty, PathBuilder::stroke(px(t.arrow_edge as f32))) {
            window.paint_path(p, color((1., 1., 1.), a));
        }
    }
}


/// The browser out in a window of its own (BrowserWindow): Emission's bar over the same page, 1180 by 820, titled
/// "<page> — <Bot>"; closed, its browser back in the panel.
#[allow(clippy::too_many_arguments)]
fn open_window(
    target: core::ProfileTarget,
    network: Network,
    handle: tokio::runtime::Handle,
    skin: Option<Rc<Skin>>,
    metrics: Metrics,
    panel: Option<gpui::WeakEntity<BrowserPane>>,
    at: Option<Bounds<Pixels>>,
    cx: &mut App,
) -> gpui::Task<gpui::Result<gpui::WindowHandle<Root>>> {
    let bounds = at.unwrap_or_else(|| Bounds::centered(None, size(px(1180.), px(820.)), cx));
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some("baude".into()),
            ..Default::default()
        },
        move |window, cx| {
            let pane = cx.new(|cx| {
                let mut pane = BrowserPane::new(network, handle, true, metrics, window, cx);
                pane.skin = skin;
                pane.panel = panel.clone();
                pane.pane.show_profile(target);
                pane.pane.set_shown(true);
                pane.tick(cx);
                pane
            });
            let back = panel.clone();
            window.on_window_should_close(cx, move |_, cx| {
                if let Some(panel) = back.as_ref().and_then(|w| w.upgrade()) {
                    panel.update(cx, |p, cx| {
                        p.out_window = None;
                        p.pane.set_out(false);
                        cx.notify();
                    });
                }
                true
            });
            cx.new(|cx| Root::new(pane, window, cx))
        },
    )
}

/// Another host's browser (its default profile) in a window of its own, Emission's bar over its page (☰ → Browser on
/// another host: Baude's and Record's).
pub fn open_profile_window(network: Network, handle: tokio::runtime::Handle, skin: Option<Rc<Skin>>, metrics: Metrics, host: String, cx: &mut App) {
    open_window(core::ProfileTarget::Default(host), network, handle, skin, metrics, None, None, cx).detach();
}
