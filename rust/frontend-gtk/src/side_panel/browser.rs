//! The Browser page (schema/ui/Browser.panel.json, browserpane.BrowserPane): the open chat's browser streamed from its
//! host, drawn and driven here. What it is and does is client_core::side_panel::browser::Pane's; this draws it: the
//! bar (back, forward, reload, the address, the host, a new tab, out in its own window, read-only), Emission's tab
//! strip under it while there are two tabs or more, the prompts a page waits on as cards, the page (its frames, the
//! Bot's pointer and glow over them), the line under it. The same page, its bar Emission's, fills a window of its own
//! when the browser's moved out (BrowserWindow).

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
    time::Duration,
};

use adw::prelude::*;
use client_core::{
    copy::say,
    network::Network,
    side_panel::browser::{
        self as core, Body, Card, Pane,
        input::{Button, Mods},
        pointer,
    },
};
use gtk::{cairo, gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

use super::PanelPage;
use crate::app::{Shell, inside};

/// One Browser page's widgets and its Pane.
pub struct Inner {
    pane: RefCell<Option<Pane>>,
    window: bool,
    root: gtk::Box,
    back: gtk::Button,
    fwd: gtk::Button,
    reload: gtk::Button,
    address: gtk::Entry,
    gap: gtk::Box,
    host_pick: gtk::MenuButton,
    exit_pick: gtk::MenuButton,
    new: gtk::Button,
    out: gtk::ToggleButton,
    read_only: gtk::ToggleButton,
    profile: gtk::Label,
    tab_bar: adw::TabBar,
    mirror: adw::TabView,
    mirrored: RefCell<BTreeMap<String, adw::TabPage>>,
    syncing: Cell<bool>,
    prompts: gtk::Box,
    prompt_ids: RefCell<Option<Vec<String>>>,
    body: gtk::Stack,
    status: adw::StatusPage,
    picture: gtk::Picture,
    presence: gtk::DrawingArea,
    said: gtk::Label,
    shown_seq: Cell<Option<i64>>,
    setting: Cell<bool>,
    ticking: RefCell<Option<gtk::TickCallbackId>>,
    glow: RefCell<Option<((i32, i32, u32), cairo::ImageSurface)>>,
    offers: gtk::ListBox,
    drop: gtk::Popover,
    shell: RefCell<Weak<Shell>>,
    /// The window it's out in (the side panel's page's).
    out_window: RefCell<Option<(adw::Window, Rc<Inner>)>>,
    scened: Cell<bool>,
    /// Where a hosted Bot's browser's pages are put (the body's "here").
    here: gtk::Box,
}

pub struct View {
    inner: Rc<Inner>,
}

fn flat(icon: &str, tip: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tip)
        .build();
    b.add_css_class("flat");
    b
}

impl View {
    pub fn new() -> Self {
        Self {
            inner: Inner::build(false),
        }
    }
}

impl Inner {
    fn build(window: bool) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let back = flat("go-previous-symbolic", &say("browser.back", &[]));
        let fwd = flat("go-next-symbolic", &say("browser.forward", &[]));
        let reload = flat("view-refresh-symbolic", &say("browser.reload", &[]));
        let address = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text(say("browser.address", &[]))
            .width_chars(4)
            .width_request(core::ADDRESS_PX)
            .build();
        let gap = gtk::Box::builder().hexpand(true).visible(false).build();
        let exit_pick = gtk::MenuButton::builder().label("Exit Node").visible(false).build();
        let host_pick = gtk::MenuButton::builder()
            .tooltip_text(core::HOST)
            .icon_name("network-server-symbolic")
            .visible(false)
            .build();
        let new = flat("tab-new-symbolic", &say("browser.new_tab", &[]));
        let out = gtk::ToggleButton::builder()
            .icon_name("window-new-symbolic")
            .tooltip_text(core::MOVE_OUT)
            .visible(false)
            .build();
        out.add_css_class("flat");
        let read_only = gtk::ToggleButton::builder()
            .icon_name("changes-prevent-symbolic")
            .tooltip_text(say("bot_browser.read_only", &[]))
            .build();
        read_only.add_css_class("flat");
        let profile = gtk::Label::builder()
            .sensitive(false)
            .margin_start(6)
            .margin_end(6)
            .build();
        let mirror = adw::TabView::builder().visible(false).build();
        mirror.set_shortcuts(adw::TabViewShortcuts::NONE);
        let tab_bar = adw::TabBar::builder().autohide(true).view(&mirror).build();
        tab_bar.add_css_class("inline");
        tab_bar.add_css_class("tab-agent-glow");
        let prompts = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_start(6)
            .margin_end(6)
            .build();
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Contain)
            .can_shrink(true)
            .hexpand(true)
            .vexpand(true)
            .focusable(true)
            .build();
        let status = adw::StatusPage::builder()
            .icon_name("web-browser-symbolic")
            .title(say("bot_browser.no_pages", &[]))
            .vexpand(true)
            .build();
        let body = gtk::Stack::builder().vexpand(true).build();
        body.add_named(&status, Some("status"));
        let presence = gtk::DrawingArea::builder()
            .can_target(false)
            .hexpand(true)
            .vexpand(true)
            .build();
        let page = gtk::Overlay::builder().child(&picture).build();
        page.add_overlay(&presence);
        body.add_named(&page, Some("page"));
        let disembodied = gtk::Label::builder()
            .label(core::DISEMBODIED)
            .valign(gtk::Align::Center)
            .css_classes(["dim-label", "title-3"])
            .build();
        body.add_named(&disembodied, Some("out"));
        // (a Bot of this Mac's browser hosted in Baude: its pages themselves, native, nothing streamed: emission_host)
        let here = gtk::Box::builder().vexpand(true).hexpand(true).build();
        body.add_named(&here, Some("here"));
        let over = gtk::Overlay::builder().child(&body).vexpand(true).build();
        let said = gtk::Label::builder()
            .wrap(true)
            .xalign(0.)
            .visible(false)
            .margin_start(8)
            .margin_end(8)
            .margin_bottom(4)
            .css_classes(["dim-label"])
            .build();
        let offers = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .can_focus(false)
            .css_classes(["navigation-sidebar"])
            .build();
        let drop = gtk::Popover::builder()
            .child(&offers)
            .autohide(false)
            .has_arrow(false)
            .position(gtk::PositionType::Bottom)
            .can_focus(false)
            .build();
        drop.add_css_class("address-offers");
        drop.set_parent(&address);
        if window {
            // (Emission's bar: back, forward, reload, the address, a new tab, the profile greyed; read-only at its end)
            let head = adw::HeaderBar::new();
            head.pack_start(&back);
            head.pack_start(&fwd);
            head.pack_start(&reload);
            address.set_hexpand(true);
            address.set_width_request(300);
            head.set_title_widget(Some(&address));
            head.pack_end(&read_only);
            head.pack_end(&exit_pick);
            head.pack_end(&host_pick);
            head.pack_end(&profile);
            head.pack_end(&new);
            let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
            content.append(&mirror);
            content.append(&prompts);
            content.append(&inside(&over, true));
            content.append(&said);
            let frame = adw::ToolbarView::builder()
                .content(&content)
                .vexpand(true)
                .build();
            frame.add_css_class("baude-frame");
            frame.add_top_bar(&head);
            frame.add_top_bar(&tab_bar);
            root.append(&frame);
        } else {
            let bar = gtk::Box::builder()
                .spacing(2)
                .margin_start(6)
                .margin_end(6)
                .margin_top(4)
                .margin_bottom(4)
                .build();
            for w in [
                back.upcast_ref::<gtk::Widget>(),
                fwd.upcast_ref(),
                reload.upcast_ref(),
            ] {
                bar.append(w);
            }
            bar.append(&address);
            bar.append(&gap);
            bar.append(&host_pick);
            bar.append(&new);
            bar.append(&out);
            bar.append(&read_only);
            root.append(&bar);
            root.append(&mirror);
            root.append(&tab_bar);
            root.append(&prompts);
            let set = inside(&over, false);
            set.set_margin_start(0);
            root.append(&set);
            root.append(&said);
        }
        let inner = Rc::new(Self {
            pane: RefCell::new(None),
            window,
            root,
            back,
            fwd,
            reload,
            address,
            gap,
            host_pick,
            exit_pick,
            new,
            out,
            read_only,
            profile,
            tab_bar,
            mirror,
            mirrored: RefCell::default(),
            syncing: Cell::new(false),
            prompts,
            prompt_ids: RefCell::new(None),
            body,
            status,
            picture,
            presence,
            said,
            shown_seq: Cell::new(None),
            setting: Cell::new(false),
            ticking: RefCell::new(None),
            glow: RefCell::new(None),
            offers,
            drop,
            shell: RefCell::new(Weak::new()),
            out_window: RefCell::new(None),
            scened: Cell::new(false),
            here,
        });
        inner.hook();
        inner
    }

    /// The Pane made (once there's a network: the window's), its events drained into it, drawn after each.
    fn start(self: &Rc<Self>, network: Network) {
        if self.pane.borrow().is_some() {
            return;
        }
        let (pane, mut events) = Pane::new(tokio::runtime::Handle::current(), network, self.window);
        *self.pane.borrow_mut() = Some(pane);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Some(event) = events.recv().await {
                let Some(inner) = weak.upgrade() else { break };
                let redraw = inner.with(|pane| pane.handle(event)).unwrap_or(false);
                if redraw {
                    inner.draw();
                }
            }
        });
        // (the picture's size looked at as it's laid out, while it's in sight: the frames asked for at it)
        let weak = Rc::downgrade(self);
        crate::widgets::while_mapped(&self.picture, Duration::from_millis(500), move || {
            if let Some(inner) = weak.upgrade() {
                inner.size_check();
            }
        });
    }

    fn with<R>(&self, f: impl FnOnce(&mut Pane) -> R) -> Option<R> {
        self.pane.borrow_mut().as_mut().map(f)
    }

    fn size_check(&self) {
        let (w, h) = (self.picture.width(), self.picture.height());
        let scale = self.picture.scale_factor();
        if w > 0 && h > 0 {
            self.with(|p| p.set_picture(f64::from(w), f64::from(h), f64::from(scale)));
            self.presence.queue_draw();
        }
    }

    fn hook(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let act = move |f: fn(&mut Pane)| {
            let weak = weak.clone();
            move |_: &gtk::Button| {
                if let Some(inner) = weak.upgrade() {
                    inner.with(f);
                    inner.draw();
                }
            }
        };
        self.back.connect_clicked(act(Pane::back));
        self.fwd.connect_clicked(act(Pane::forward));
        self.reload.connect_clicked(act(Pane::reload));
        self.new.connect_clicked(act(Pane::new_tab));
        let weak = Rc::downgrade(self);
        self.address.connect_activate(move |entry| {
            let Some(inner) = weak.upgrade() else { return };
            // (Enter: the offer picked, if one is)
            if inner.drop.is_visible()
                && let Some(row) = inner.offers.selected_row()
            {
                entry.set_text(&row.widget_name());
            }
            inner.drop.popdown();
            let text = entry.text().to_string();
            inner.with(|p| p.submit_address(&text));
            inner.picture.grab_focus();
            inner.draw();
        });
        if self.window {
            let weak = Rc::downgrade(self);
            self.address.connect_changed(move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.offer();
                }
            });
            let weak = Rc::downgrade(self);
            self.offers.connect_row_activated(move |_, row| {
                if let Some(inner) = weak.upgrade() {
                    inner.setting.set(true);
                    inner.address.set_text(&row.widget_name());
                    inner.setting.set(false);
                    inner.drop.popdown();
                    inner.address.emit_activate();
                }
            });
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            let weak = Rc::downgrade(self);
            keys.connect_key_pressed(move |_, key, _, _| {
                let Some(inner) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                if !inner.drop.is_visible() {
                    return glib::Propagation::Proceed;
                }
                let rows: Vec<gtk::ListBoxRow> =
                    (0..).map_while(|i| inner.offers.row_at_index(i)).collect();
                let at = inner
                    .offers
                    .selected_row()
                    .and_then(|r| rows.iter().position(|x| *x == r))
                    .map_or(-1, |i| i as i32);
                match key {
                    gdk::Key::Down | gdk::Key::Up => {
                        let at = if key == gdk::Key::Down {
                            (at + 1).min(rows.len() as i32 - 1)
                        } else {
                            (at - 1).max(-1)
                        };
                        inner
                            .offers
                            .select_row(usize::try_from(at).ok().and_then(|i| rows.get(i)));
                        glib::Propagation::Stop
                    }
                    gdk::Key::Escape => {
                        inner.drop.popdown();
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
            self.address.add_controller(keys);
            let focus = gtk::EventControllerFocus::new();
            let weak = Rc::downgrade(self);
            focus.connect_leave(move |_| {
                let weak = weak.clone();
                glib::timeout_add_local_once(Duration::from_millis(150), move || {
                    if let Some(inner) = weak.upgrade() {
                        inner.drop.popdown();
                    }
                });
            });
            self.address.add_controller(focus);
        }
        let weak = Rc::downgrade(self);
        let exits = weak.clone();
        let choose = weak.clone();
        crate::host_list::picker(&self.exit_pick, move || {
            exits.upgrade().and_then(|inner| inner.with(|p| {
                let items = p.exit_nodes.iter().map(|(key,name)| crate::host_list::Item {
                    key:key.clone(), name:name.clone(), icon:"network-server-symbolic".into(),
                }).collect();
                (items,p.exit_node.clone())
            })).unwrap_or_default()
        }, move |key| {
            if let Some(inner) = choose.upgrade() { inner.with(|p|p.choose_exit(key)); }
        });
        let select = weak.clone();
        crate::host_list::picker(&self.host_pick, move || {
            weak.upgrade().and_then(|inner| inner.with(|p| {
                let items = p.hosts.iter().map(|(key, name)| crate::host_list::Item {
                    key: key.clone(), name: name.clone(), icon: "network-server-symbolic".into(),
                }).collect();
                (items, p.remote.clone().unwrap_or_default())
            })).unwrap_or_default()
        }, move |key| {
            let Some(inner) = select.upgrade() else { return };
            inner.with(|p| {
                if let Some(i) = p.hosts.iter().position(|(id,_)| id == &key) { p.pick_host(i); }
            });
            inner.draw();
        });
        let weak = Rc::downgrade(self);
        self.read_only.connect_toggled(move |b| {
            let Some(inner) = weak.upgrade() else { return };
            if inner.setting.get() {
                return;
            }
            inner.with(|p| p.set_read_only(b.is_active()));
            inner.draw();
        });
        let weak = Rc::downgrade(self);
        self.out.connect_toggled(move |b| {
            let Some(inner) = weak.upgrade() else { return };
            if !inner.setting.get() {
                inner.disembody(b.is_active());
            }
        });
        // (the strip's stand-ins: picked or closed here, asked of the browser; gone there, gone here)
        let weak = Rc::downgrade(self);
        self.mirror.connect_selected_page_notify(move |view| {
            let Some(inner) = weak.upgrade() else { return };
            if inner.syncing.get() {
                return;
            }
            let Some(page) = view.selected_page() else {
                return;
            };
            let id = inner.tab_of(&page);
            if let Some(id) = id {
                inner.with(|p| p.select_tab(&id));
            }
        });
        let weak = Rc::downgrade(self);
        self.mirror.connect_close_page(move |view, page| {
            let Some(inner) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if inner.syncing.get() {
                view.close_page_finish(page, true);
                return glib::Propagation::Stop;
            }
            let id = inner.tab_of(page);
            view.close_page_finish(page, false);
            if let Some(id) = id {
                inner.with(|p| p.close_tab(&id));
            }
            glib::Propagation::Stop
        });
        // (shown: watched; hidden: let go of, till it's back: #304)
        let weak = Rc::downgrade(self);
        self.root.connect_map(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.size_check();
                inner.with(|p| p.set_shown(true));
                inner.draw();
            }
        });
        let weak = Rc::downgrade(self);
        self.root.connect_unmap(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.with(|p| p.set_shown(false));
            }
        });
        self.input();
        let weak = Rc::downgrade(self);
        self.presence.set_draw_func(move |area, cr, _w, _h| {
            if let Some(inner) = weak.upgrade() {
                inner.draw_presence(area, cr);
            }
        });
    }

    fn tab_of(&self, page: &adw::TabPage) -> Option<String> {
        self.mirrored
            .borrow()
            .iter()
            .find(|(_, p)| *p == page)
            .map(|(id, _)| id.clone())
    }

    /// What's done on the picture: one gesture for press, move and let go; the pointer's moves; the wheel; keys.
    fn input(self: &Rc<Self>) {
        let press = gtk::GestureDrag::builder().button(0).build();
        let weak = Rc::downgrade(self);
        press.connect_drag_begin(move |g, x, y| {
            let Some(inner) = weak.upgrade() else { return };
            inner.picture.grab_focus();
            let button = match g.current_button() {
                3 => Button::Right,
                2 => Button::Middle,
                _ => Button::Left,
            };
            let mods = mods(g.current_event_state());
            inner.with(|p| p.pressed((x, y), button, mods));
        });
        let weak = Rc::downgrade(self);
        press.connect_drag_update(move |g, dx, dy| {
            let Some(inner) = weak.upgrade() else { return };
            if let Some((x, y)) = g.start_point() {
                inner.with(|p| p.moved((x + dx, y + dy)));
            }
        });
        let weak = Rc::downgrade(self);
        press.connect_drag_end(move |_, _, _| {
            if let Some(inner) = weak.upgrade() {
                inner.with(Pane::released);
            }
        });
        self.picture.add_controller(press);
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(inner) = weak.upgrade() {
                inner.with(|p| p.moved((x, y)));
            }
        });
        self.picture.add_controller(motion);
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |ctl, dx, dy| {
            if let Some(inner) = weak.upgrade() {
                let wheel = ctl.unit() == gdk::ScrollUnit::Wheel;
                inner.with(|p| p.scrolled(dx, dy, wheel));
            }
            glib::Propagation::Stop
        });
        self.picture.add_controller(scroll);
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(inner) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let name = key.name().map(|n| n.to_string()).unwrap_or_default();
            let ch = key.to_unicode();
            let mods = mods(state);
            let took = inner.with(|p| p.key(&name, ch, mods)).unwrap_or(false);
            // (paste: this machine's clipboard into the page)
            let primary = if client_core::side_panel::browser::input::primary_is_cmd() {
                mods.cmd && !mods.ctrl
            } else {
                mods.ctrl && !mods.cmd
            };
            if took
                && primary
                && !mods.shift
                && !mods.alt
                && ch.map(|c| c.to_ascii_lowercase()) == Some('v')
            {
                let weak = Rc::downgrade(&inner);
                inner.picture.clipboard().read_text_async(
                    None::<&gtk::gio::Cancellable>,
                    move |text| {
                        if let (Some(inner), Ok(Some(text))) = (weak.upgrade(), text) {
                            inner.with(|p| p.paste(&text));
                        }
                    },
                );
            }
            if took {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.picture.add_controller(keys);
    }

    /// What's been to before that has what's typed, under a window's address bar.
    fn offer(&self) {
        if self.setting.get() || !self.address.has_focus() {
            self.drop.popdown();
            return;
        }
        let typed = self.address.text().to_string();
        let got = self.with(|p| p.suggest(&typed)).unwrap_or_default();
        super::widgets::clear(&self.offers);
        for item in &got {
            let row_box = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .margin_top(2)
                .margin_bottom(2)
                .build();
            let title = gtk::Label::builder()
                .label(if item.title.is_empty() {
                    &item.url
                } else {
                    &item.title
                })
                .xalign(0.)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            if !item.title.is_empty() {
                title.add_css_class("heading");
            }
            row_box.append(&title);
            if !item.title.is_empty() {
                row_box.append(
                    &gtk::Label::builder()
                        .label(core::history::domain(&item.url))
                        .xalign(0.)
                        .ellipsize(gtk::pango::EllipsizeMode::Middle)
                        .css_classes(["caption", "dim-label"])
                        .build(),
                );
            }
            let row = gtk::ListBoxRow::builder()
                .child(&row_box)
                .can_focus(false)
                .tooltip_text(&item.url)
                .name(&item.url)
                .build();
            self.offers.append(&row);
        }
        if got.is_empty() {
            self.drop.popdown();
        } else {
            self.drop
                .set_size_request(self.address.width().max(300), -1);
            self.drop.popup();
        }
    }

    /// Its browser out in a window of its own (on), the same pages, or back in the panel.
    fn disembody(self: &Rc<Self>, on: bool) {
        if !on {
            if let Some((window, _)) = self.out_window.borrow_mut().take() {
                window.close();
            }
            self.with(|p| p.set_out(false));
            self.draw();
            return;
        }
        let Some(shell) = self.shell.borrow().upgrade() else {
            return;
        };
        let chat = self.with(|p| p.chat.clone()).flatten();
        let Some(chat) = chat else { return };
        self.with(|p| p.set_out(true));
        let (window, pane) = open_window(shell.network.clone(), shell.window.application(), Rc::downgrade(&shell), core::ProfileTarget::Chat(chat), Rc::downgrade(self));
        *self.out_window.borrow_mut() = Some((window, pane));
        self.draw();
    }

    /// The page drawn again from its Pane.
    /// Whether the pane's Bot's browser is hosted in Baude (macOS, a Bot of this Mac's host): its pages put in the
    /// pane's "here", the takeover asked for if it isn't yet (emission_host::want).
    #[cfg(target_os = "macos")]
    fn hosted(&self, pane: &Pane) -> bool {
        let Some(shell) = self.shell.borrow().upgrade() else { return false };
        let Some(whose) = pane.whose.as_ref().filter(|w| !w.default) else { return false };
        // (only this Mac's own host's Bots: another host's browser is its own machine's)
        if pane.remote.as_deref().is_none_or(|r| Some(r) != shell.here().as_deref()) {
            return false;
        }
        let name = Some(whose.name.as_str()).filter(|n| !n.is_empty());
        let Some(here) = crate::emission_host::here(&whose.id, name) else {
            if let Some(app) = shell.window.application().and_downcast::<adw::Application>() {
                crate::emission_host::want(&app, &whose.id, name);
            }
            return false;
        };
        // (shown in one pane at a time: one already showing it keeps it, this one streams)
        let parent = here.content.parent();
        if parent.as_ref() != Some(self.here.upcast_ref()) {
            if parent.is_some() {
                return false;
            }
            self.here.append(&here.content);
            here.content.set_hexpand(true);
            here.content.set_vexpand(true);
        }
        true
    }

    #[cfg(not(target_os = "macos"))]
    fn hosted(&self, _pane: &Pane) -> bool {
        false
    }

    fn draw(self: &Rc<Self>) {
        let pane_ref = self.pane.borrow();
        let Some(pane) = pane_ref.as_ref() else {
            return;
        };
        self.setting.set(true);
        let has = pane.whose.is_some();
        let out = pane.is_out();
        // (the hosts there are: picked from when there's more than one)
        self.host_pick.set_visible(!out && pane.hosts.len() > 1);
        self.host_pick.set_tooltip_text(Some(&pane.host_tip()));
        if !self.window {
            self.out.set_visible(has);
            self.out.set_active(out);
            self.out
                .set_tooltip_text(Some(if out { core::PUT_BACK } else { core::MOVE_OUT }));
            for w in [
                self.back.upcast_ref::<gtk::Widget>(),
                self.fwd.upcast_ref(),
                self.reload.upcast_ref(),
                self.address.upcast_ref(),
                self.new.upcast_ref(),
                self.read_only.upcast_ref(),
            ] {
                w.set_visible(!out);
            }
            self.gap.set_visible(out);
            self.tab_bar.set_visible(!out);
            self.prompts.set_visible(!out);
        } else {
            self.exit_pick.set_visible(!pane.exit_nodes.is_empty());
            self.exit_pick.set_sensitive(!pane.read_only);
            self.exit_pick.set_label(&pane.exit_label());
            self.profile.set_label(&format!("{} · {}", pane.profile(), pane.owner()));
        }
        self.read_only.set_active(pane.read_only);
        let drives = pane.drives();
        for w in [
            self.back.upcast_ref::<gtk::Widget>(),
            self.fwd.upcast_ref(),
            self.reload.upcast_ref(),
            self.address.upcast_ref(),
            self.new.upcast_ref(),
            self.tab_bar.upcast_ref(),
            self.prompts.upcast_ref(),
        ] {
            w.set_sensitive(drives);
        }
        self.read_only.set_sensitive(!pane.phoned);
        self.reload.set_icon_name(if pane.loading() {
            "process-stop-symbolic"
        } else {
            "view-refresh-symbolic"
        });
        // (the address: the tab in front's, unless something's being typed there)
        if !self.address.has_focus() && self.address.text() != pane.address {
            self.address.set_text(&pane.address);
        }
        self.setting.set(false);
        self.sync_mirror(&pane.tabs(), out);
        let cards = pane.cards();
        let ids: Vec<String> = cards.iter().map(|c| c.id.clone()).collect();
        if self.prompt_ids.borrow().as_ref() != Some(&ids) {
            *self.prompt_ids.borrow_mut() = Some(ids);
            self.show_prompts(&cards);
        }
        // (a Bot of this Mac's: its browser hosted here and shown itself, whatever the stream says: emission_host)
        let hosted = !matches!(pane.body, Body::Out) && self.hosted(pane);
        match &pane.body {
            _ if hosted => self.body.set_visible_child_name("here"),
            Body::Status { title, text } => {
                self.status.set_title(title);
                self.status
                    .set_description((!text.is_empty()).then_some(text.as_str()));
                self.body.set_visible_child_name("status");
            }
            Body::Page => self.body.set_visible_child_name("page"),
            Body::Out => self.body.set_visible_child_name("out"),
        }
        // (not showing it now: a hosted Bot's pages given up, for another page to show)
        if !hosted {
            while let Some(child) = self.here.first_child() {
                self.here.remove(&child);
            }
        }
        // (hosted here: its streamed frames not drawn nor asked for again, its pages shown themselves)
        if self.body.visible_child_name().as_deref() == Some("here") {
            return;
        }
        // (a new frame drawn; the next asked for once it's on screen)
        match &pane.frame {
            Some(frame)
                if self.shown_seq.get() != Some(frame.seq)
                    || self.picture.paintable().is_none() =>
            {
                if let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from(&frame.jpeg[..])) {
                    self.picture.set_paintable(Some(&texture));
                }
                self.shown_seq.set(Some(frame.seq));
                pane.frame_shown(frame.seq);
            }
            Some(_) => {}
            None => {
                self.picture.set_paintable(None::<&gdk::Paintable>);
                self.shown_seq.set(None);
            }
        }
        match &pane.said {
            Some(said) if !out => {
                self.said.set_label(&said.text);
                self.said.set_tooltip_text(said.tip.as_deref());
                self.said.set_visible(true);
            }
            _ => self.said.set_visible(false),
        }
        if let Some(text) = pane.clipboard.clone() {
            self.picture.clipboard().set_text(&text);
        }
        drop(pane_ref);
        self.with(|p| p.clipboard = None);
        if self.window
            && let Some(window) = self.root.root().and_downcast::<adw::Window>()
        {
            let title = self.with(|p| p.window_title()).unwrap_or_default();
            window.set_title(Some(&title));
        }
        self.kick();
    }

    /// The stand-ins for the browser's tabs (in the strip): one for each, named, loading, in order, the one in front
    /// picked; the tab the Bot's at glowing.
    fn sync_mirror(&self, tabs: &[core::Tab], out: bool) {
        let tabs: &[core::Tab] = if out { &[] } else { tabs };
        self.syncing.set(true);
        let ids: Vec<&String> = tabs.iter().map(|t| &t.id).collect();
        let gone: Vec<String> = self
            .mirrored
            .borrow()
            .keys()
            .filter(|k| !ids.contains(k))
            .cloned()
            .collect();
        for id in gone {
            if let Some(page) = self.mirrored.borrow_mut().remove(&id) {
                self.mirror.close_page(&page);
            }
        }
        for (i, t) in tabs.iter().enumerate() {
            let page = self.mirrored.borrow().get(&t.id).cloned();
            let page = page.unwrap_or_else(|| {
                let page = self
                    .mirror
                    .append(&gtk::Box::new(gtk::Orientation::Vertical, 0));
                self.mirrored
                    .borrow_mut()
                    .insert(t.id.clone(), page.clone());
                page
            });
            page.set_title(&t.title);
            page.set_tooltip(&t.url);
            page.set_loading(t.loading);
            page.set_needs_attention(t.acting);
            if self.mirror.page_position(&page) != i as i32 {
                self.mirror.reorder_page(&page, i as i32);
            }
            if t.selected && self.mirror.selected_page().as_ref() != Some(&page) {
                self.mirror.set_selected_page(&page);
            }
        }
        self.syncing.set(false);
    }

    /// What the pages wait on, each a card: answered here, or by the Bot.
    fn show_prompts(self: &Rc<Self>, cards: &[Card]) {
        while let Some(child) = self.prompts.first_child() {
            self.prompts.remove(&child);
        }
        for card in cards {
            let boxed = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(4)
                .margin_top(4)
                .css_classes(["card"])
                .build();
            boxed.append(
                &gtk::Label::builder()
                    .label(&card.text)
                    .wrap(true)
                    .xalign(0.)
                    .margin_start(8)
                    .margin_end(8)
                    .margin_top(6)
                    .build(),
            );
            let mut fields: Vec<(&'static str, gtk::Editable)> = Vec::new();
            if let Some(default) = &card.text_field {
                fields.push(("text", gtk::Entry::builder().text(default).build().upcast()));
            }
            if card.sign_in {
                fields.push((
                    "user",
                    gtk::Entry::builder()
                        .placeholder_text(say("browser.user_name", &[]))
                        .build()
                        .upcast(),
                ));
                fields.push((
                    "password",
                    gtk::PasswordEntry::builder()
                        .placeholder_text(say("browser.password", &[]))
                        .show_peek_icon(true)
                        .build()
                        .upcast(),
                ));
            }
            for (_, f) in &fields {
                f.set_margin_start(8);
                f.set_margin_end(8);
                boxed.append(f);
            }
            let row = gtk::Box::builder()
                .spacing(6)
                .halign(gtk::Align::End)
                .margin_end(8)
                .margin_bottom(6)
                .build();
            let mut buttons = vec![];
            if card.cancel {
                buttons.push((say("common.cancel", &[]), false));
            }
            buttons.push((say("common.ok", &[]), true));
            let fields = Rc::new(fields);
            for (label, accept) in buttons {
                let b = gtk::Button::with_label(&label);
                if accept {
                    b.add_css_class("suggested-action");
                    b.set_sensitive(!card.ok_disabled);
                }
                let (weak, id, fields) = (Rc::downgrade(self), card.id.clone(), Rc::clone(&fields));
                b.connect_clicked(move |_| {
                    let Some(inner) = weak.upgrade() else { return };
                    let values: Vec<(&str, String)> = fields
                        .iter()
                        .map(|(k, f)| (*k, f.text().to_string()))
                        .collect();
                    inner.with(|p| p.answer_prompt(&id, accept, &values));
                });
                row.append(&b);
            }
            boxed.append(&row);
            self.prompts.append(&boxed);
        }
    }

    /// Drawn each frame while the Bot's pointer or glow moves.
    fn kick(self: &Rc<Self>) {
        self.presence.queue_draw();
        let busy = self
            .with(|p| p.pointer.busy() && p.presence_wanted())
            .unwrap_or(false);
        if !busy || self.ticking.borrow().is_some() || !self.presence.is_mapped() {
            return;
        }
        let weak = Rc::downgrade(self);
        let id = self.presence.add_tick_callback(move |area, _| {
            area.queue_draw();
            let Some(inner) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if inner.with(|p| p.pointer.busy()).unwrap_or(false) {
                glib::ControlFlow::Continue
            } else {
                inner.ticking.borrow_mut().take();
                glib::ControlFlow::Break
            }
        });
        *self.ticking.borrow_mut() = Some(id);
    }

    /// The glow and the Bot's pointer over the frame (Presence.do_snapshot), never taking a click.
    fn draw_presence(&self, area: &gtk::DrawingArea, cr: &cairo::Context) {
        // (the accent as @accent_bg_color has it: a theme's own, else the one picked: widgets.accent_rgba)
        let accent = crate::widgets::accent_rgba(area);
        let rgb = (
            f64::from(accent.red()),
            f64::from(accent.green()),
            f64::from(accent.blue()),
        );
        let mut pane_ref = self.pane.borrow_mut();
        let Some(pane) = pane_ref.as_mut() else {
            return;
        };
        if !pane.presence_wanted() {
            return;
        }
        // (the area's the picture's own: the frame placed in it as it's drawn now)
        pane.set_picture(
            f64::from(area.width()),
            f64::from(area.height()),
            f64::from(area.scale_factor()),
        );
        let Some((x, y, w, h, sx, sy)) = pane.frame_rect() else {
            return;
        };
        // (the picture's own place in the overlay: the same as the area's)
        let look = pane.pointer.look();
        drop(pane_ref);
        let k = area.scale_factor().max(1);
        let kf = f64::from(k);
        let (cx, cy) = ((x * kf).round() / kf, (y * kf).round() / kf);
        let (cw, ch) = (
            ((x + w) * kf).round() / kf - cx,
            ((y + h) * kf).round() / kf - cy,
        );
        cr.save().ok();
        cr.rectangle(cx, cy, cw, ch);
        cr.clip();
        if look.glow > 0. {
            let key = (
                (cw * kf).round() as i32,
                (ch * kf).round() as i32,
                rgb_key(rgb),
            );
            if key.0 > 0 && key.1 > 0 {
                let mut cache = self.glow.borrow_mut();
                if cache.as_ref().map(|(k, _)| *k) != Some(key) {
                    let px = pointer::glow_frame(key.0 as usize, key.1 as usize, rgb, kf);
                    *cache = surface(&px, key.0, key.1).map(|s| (key, s));
                }
                if let Some((_, glow)) = cache.as_ref() {
                    cr.save().ok();
                    cr.translate(cx, cy);
                    cr.scale(1. / kf, 1. / kf);
                    let _ = cr.set_source_surface(glow, 0., 0.);
                    let _ = cr.paint_with_alpha(look.glow);
                    cr.restore().ok();
                }
            }
        }
        draw_pointer(cr, &look, rgb, x, y, sx, sy);
        cr.restore().ok();
    }
}

fn rgb_key(rgb: (f64, f64, f64)) -> u32 {
    ((rgb.0 * 255.) as u32) << 16 | ((rgb.1 * 255.) as u32) << 8 | (rgb.2 * 255.) as u32
}

/// RGBA premultiplied bytes as a cairo surface (ARGB32: BGRA in memory on little-endian).
fn surface(px: &[u8], w: i32, h: i32) -> Option<cairo::ImageSurface> {
    let stride = cairo::Format::ARgb32.stride_for_width(w as u32).ok()?;
    let mut data = vec![0u8; (stride * h) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let s = (y * w as usize + x) * 4;
            let d = y * stride as usize + x * 4;
            let argb = u32::from(px[s + 3]) << 24
                | u32::from(px[s]) << 16
                | u32::from(px[s + 1]) << 8
                | u32::from(px[s + 2]);
            data[d..d + 4].copy_from_slice(&argb.to_ne_bytes());
        }
    }
    cairo::ImageSurface::create_for_data(data, cairo::Format::ARgb32, w, h, stride).ok()
}

/// The rings, chevrons and pointer (emissionpointer's shapes), the page's point (x, y) at (ox + x sx, oy + y sy).
fn draw_pointer(
    cr: &cairo::Context,
    look: &pointer::Look,
    rgb: (f64, f64, f64),
    ox: f64,
    oy: f64,
    sx: f64,
    sy: f64,
) {
    let t = pointer::tokens();
    let a = look.alpha;
    cr.set_line_join(cairo::LineJoin::Round);
    cr.set_line_cap(cairo::LineCap::Round);
    for &(x, y, r, ra) in &look.rings {
        cr.new_path();
        cr.arc(ox + x * sx, oy + y * sy, r, 0., std::f64::consts::TAU);
        cr.set_source_rgba(rgb.0, rgb.1, rgb.2, (0.22 * ra * a).clamp(0., 1.));
        let _ = cr.fill_preserve();
        cr.set_source_rgba(rgb.0, rgb.1, rgb.2, (ra * a).clamp(0., 1.));
        cr.set_line_width(t.ring_edge);
        let _ = cr.stroke();
    }
    for &(x, y, dx, dy, k, ha) in &look.hints {
        let ((ux, uy), (cx, cy)) = pointer::hint_at(ox + x * sx, oy + y * sy, dx, dy, k);
        let lines = pointer::chevrons(cx, cy, ux, uy);
        for (width, color) in [(t.hint_halo, (1., 1., 1.)), (t.hint_edge, rgb)] {
            cr.new_path();
            for line in &lines {
                cr.move_to(line[0].0, line[0].1);
                cr.line_to(line[1].0, line[1].1);
                cr.line_to(line[2].0, line[2].1);
            }
            cr.set_source_rgba(color.0, color.1, color.2, (ha * a).clamp(0., 1.));
            cr.set_line_width(width);
            let _ = cr.stroke();
        }
    }
    if let Some((px, py)) = look.at
        && a > 0.
    {
        let (tx, ty) = (ox + px * sx, oy + py * sy);
        let path = |x: f64, y: f64| {
            cr.new_path();
            for (i, (qx, qy)) in pointer::arrow_at(x, y, look.scale).into_iter().enumerate() {
                if i == 0 {
                    cr.move_to(qx, qy);
                } else {
                    cr.line_to(qx, qy);
                }
            }
            cr.close_path();
        };
        path(tx + t.arrow_shadow.0, ty + t.arrow_shadow.1);
        cr.set_source_rgba(0., 0., 0., 0.28 * a);
        let _ = cr.fill();
        path(tx, ty);
        cr.set_source_rgba(rgb.0, rgb.1, rgb.2, a);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(1., 1., 1., a);
        cr.set_line_width(t.arrow_edge);
        let _ = cr.stroke();
    }
}

fn mods(state: gdk::ModifierType) -> Mods {
    Mods {
        shift: state.contains(gdk::ModifierType::SHIFT_MASK),
        ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
        alt: state.contains(gdk::ModifierType::ALT_MASK),
        cmd: state.intersects(gdk::ModifierType::META_MASK | gdk::ModifierType::SUPER_MASK),
    }
}

/// The browser out in a window of its own (BrowserWindow): Emission's bar and tab strip over the same page, 1180 by 820,
/// titled "<page> — <Bot>"; closed, its browser back in the panel.
pub(crate) fn remote_profile(shell: &Rc<Shell>, host: String) {
    remote_profile_in(shell.network.clone(), shell.window.application(), Rc::downgrade(shell), host);
}

/// Another host's browser (its default profile) in a window of its own, from any app's window (Record's ☰: C-781).
pub fn remote_profile_on(network: client_core::network::Network, app: Option<gtk::Application>, host: String) {
    remote_profile_in(network, app, Weak::new(), host);
}

fn remote_profile_in(network: client_core::network::Network, app: Option<gtk::Application>, shell: Weak<Shell>, host: String) {
    let (window, pane) = open_window(network, app, shell, core::ProfileTarget::Default(host), Weak::new());
    window.connect_destroy(move |_| { pane.with(|p| p.set_shown(false)); });
}

fn open_window(
    network: client_core::network::Network,
    app: Option<gtk::Application>,
    shell: Weak<Shell>,
    target: core::ProfileTarget,
    panel: Weak<Inner>,
) -> (adw::Window, Rc<Inner>) {
    let inner = Inner::build(true);
    inner.start(network);
    *inner.shell.borrow_mut() = shell;
    inner.with(|p| p.show_profile(target));
    let window = adw::Window::builder()
        .name("browser-window")
        .default_width(1180)
        .default_height(820)
        .content(&inner.root)
        .build();
    if let Some(app) = app {
        window.set_application(Some(&app));
    }
    window.set_transient_for(None::<&gtk::Window>);
    // (Ctrl/Cmd+T a new tab, W closes the tab, L the address, R reloads)
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(&inner);
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(inner) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let m = mods(state);
        if !(m.ctrl || m.cmd) || m.shift || m.alt {
            return glib::Propagation::Proceed;
        }
        match key.to_lower() {
            gdk::Key::t => inner.with(Pane::new_tab),
            gdk::Key::w => inner.with(|p| {
                if let Some(t) = p.selected() {
                    p.close_tab(&t.id);
                }
            }),
            gdk::Key::l => {
                inner.address.grab_focus();
                inner.address.select_region(0, -1);
                Some(())
            }
            gdk::Key::r => inner.with(Pane::reload),
            _ => return glib::Propagation::Proceed,
        };
        glib::Propagation::Stop
    });
    window.add_controller(keys);
    // (the listing looked at now and then, while the window's in sight: the glow as the Bot's turn is)
    let weak = Rc::downgrade(&inner);
    crate::widgets::while_mapped(&window, Duration::from_secs(1), move || {
        if let Some(inner) = weak.upgrade() {
            inner.with(Pane::presence_check);
            inner.kick();
        }
    });
    window.connect_close_request(move |_| {
        if let Some(panel) = panel.upgrade() {
            panel.out_window.borrow_mut().take();
            panel.with(|p| p.set_out(false));
            panel.draw();
        }
        glib::Propagation::Proceed
    });
    window.present();
    (window, inner)
}

impl View {
    /// Whether what the scenes asked of the page is drawn (Pane::scene_settled), for --snapshot.
    pub fn scene_settled(&self) -> bool {
        let inner = &self.inner;
        let panel = inner.with(|p| p.scene_settled()).unwrap_or(true);
        let window = inner
            .out_window
            .borrow()
            .as_ref()
            .is_none_or(|(_, pane)| pane.with(|p| p.scene_settled()).unwrap_or(true));
        panel && window
    }
}

/// The browser's own window, if one's shown (--snapshot draws it for the scenes that ask: browser-window).
pub fn window_shown() -> Option<gtk::Window> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .find(|w| w.widget_name() == "browser-window" && w.is_mapped())
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.inner.root.clone().upcast()
    }

    fn connect(&self, shell: &Rc<Shell>) {
        *self.inner.shell.borrow_mut() = Rc::downgrade(shell);
        self.inner.start(shell.network.clone());
        // (Cmd+L / Ctrl+L: the address focused and selected while the page is shown)
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&self.inner);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(inner) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let m = mods(state);
            if key.to_lower() == gdk::Key::l
                && (m.ctrl || m.cmd)
                && !m.shift
                && !m.alt
                && inner.root.is_mapped()
                && gtk::prelude::WidgetExt::is_visible(&inner.address)
                && inner.address.is_sensitive()
            {
                inner.address.grab_focus();
                inner.address.select_region(0, -1);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        shell.window.add_controller(keys);
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        let inner = &self.inner;
        let chat = shell.view.borrow().selected_chat.clone();
        inner.with(|p| p.show_chat(chat));
        // (the scenes' asks, once the chat's browser is shown)
        if !inner.scened.get() && inner.with(|p| p.whose.is_some()).unwrap_or(false) {
            inner.scened.set(true);
            for ask in &shell.scene {
                inner.with(|p| p.scene(ask));
            }
            if shell.scene.iter().any(|s| s == "browser-window") {
                inner.disembody(true);
            }
        }
        inner.draw();
    }
}
