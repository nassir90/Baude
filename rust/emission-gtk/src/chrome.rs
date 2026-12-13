//! An Emission window's bars (emissiongtk.Chrome): back, forward, reload, the address (what's been to before offered
//! as it's typed: Up and Down pick one, Enter goes to it, Escape lets it be), a new tab, its profile (who), its menu
//! (Save as PDF…), and its tabs' strip (one tab: no strip), a page's progress along the strip's foot.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use client_core::{
    copy::say,
    emission::{address::domain, history::Suggestion},
};
use gtk::{gdk, gio, glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

pub struct Chrome {
    pub back: gtk::Button,
    pub fwd: gtk::Button,
    pub reload: gtk::Button,
    pub entry: gtk::Entry,
    pub new: gtk::Button,
    pub who: gtk::MenuButton,
    pub exit_node: gtk::MenuButton,
    #[allow(dead_code)] // (kept with the bar it's in: its popover lives as long as it)
    pub menu: gtk::MenuButton,
    pub bar: adw::HeaderBar,
    pub tab_bar: adw::TabBar,
    pub strip: gtk::Overlay,
    pub head: gtk::Overlay,
    pub progress: gtk::ProgressBar,
    /// What's been to before that has what's typed: set by its window.
    pub suggest: RefCell<Option<Box<dyn Fn(&str) -> Vec<Suggestion>>>>,
    showing: Cell<bool>,
    offers: gtk::ListBox,
    drop: gtk::Popover,
    leaving: RefCell<Option<glib::SourceId>>,
    hovered: Cell<bool>,
    urls: RefCell<Vec<String>>,
}

impl Chrome {
    pub fn new(profile: &str) -> Rc<Self> {
        let back = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text(say("browser.back", &[]))
            .build();
        let fwd = gtk::Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text(say("browser.forward", &[]))
            .build();
        let reload = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text(say("browser.reload", &[]))
            .build();
        let entry = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text(say("browser.address", &[]))
            .build();
        entry.add_css_class("skin-address"); // (a theme's art for it: skin.rs's)
        let new = gtk::Button::builder()
            .icon_name("tab-new-symbolic")
            .tooltip_text(say("browser.new_tab_shortcut", &[]))
            .build();
        let exit_node = gtk::MenuButton::builder()
            .label("Exit Node")
            .tooltip_text("Exit Node")
            .build();
        let who = gtk::MenuButton::builder()
            .label(profile)
            .tooltip_text("Profile")
            .build();
        let page = gio::Menu::new(); // (what's done with the page in front: its window's actions)
        page.append(Some("Import Credentials"), Some("win.import-credentials"));
        page.append(Some("Fill saved password…"), Some("win.fill-password"));
        page.append(Some("Import password CSV…"), Some("win.import-password-csv"));
        page.append(Some("Clear history…"), Some("win.clear-history"));
        page.append(Some(&say("browser.save_pdf", &[])), Some("win.save-pdf"));
        let menu = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text(say("chat_header.menu", &[]))
            .menu_model(&page)
            .build();
        let bar = adw::HeaderBar::new();
        for w in [&back, &fwd, &reload] {
            bar.pack_start(w);
        }
        bar.set_title_widget(Some(&entry));
        bar.pack_end(&menu);
        bar.pack_end(&exit_node);
        bar.pack_end(&who);
        bar.pack_end(&new);
        let tab_bar = adw::TabBar::builder().autohide(true).build(); // (one tab: no strip, as Multiplex's window)
        tab_bar.add_css_class("tab-agent-glow"); // (the tab a Bot's at, glowing)
        let strip = gtk::Overlay::builder().child(&tab_bar).build();
        strip.add_css_class("skin-tabs"); // (a theme's art for its tabs: skin.rs's)
        let head = gtk::Overlay::builder().child(&bar).build();
        let progress = gtk::ProgressBar::builder()
            .visible(false)
            .valign(gtk::Align::End)
            .can_target(false)
            .build();
        progress.add_css_class("osd");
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
        drop.set_parent(&entry);
        let me = Rc::new(Self {
            back,
            fwd,
            reload,
            entry,
            new,
            who,
            exit_node,
            menu,
            bar,
            tab_bar,
            strip,
            head,
            progress,
            suggest: RefCell::new(None),
            showing: Cell::new(false),
            offers,
            drop,
            leaving: RefCell::new(None),
            hovered: Cell::new(false),
            urls: RefCell::new(Vec::new()),
        });
        me.place_progress();
        let weak = Rc::downgrade(&me);
        me.tab_bar.connect_tabs_revealed_notify(move |_| {
            if let Some(me) = weak.upgrade() {
                me.place_progress();
            }
        });
        let weak = Rc::downgrade(&me);
        me.offers.connect_row_activated(move |_, row| {
            if let Some(me) = weak.upgrade() {
                let url = me.urls.borrow().get(row.index() as usize).cloned();
                if let Some(url) = url {
                    me.go_to(&url);
                }
            }
        });
        let weak = Rc::downgrade(&me);
        me.entry.connect_changed(move |_| {
            if let Some(me) = weak.upgrade() {
                me.offer();
            }
        });
        let weak = Rc::downgrade(&me);
        me.entry.connect_activate(move |_| {
            if let Some(me) = weak.upgrade() {
                me.take_picked();
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        keys.connect_key_pressed(move |_, key, _, _| {
            weak.upgrade()
                .map_or(glib::Propagation::Proceed, |me| me.offer_key(key))
        });
        me.entry.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(&me);
        focus.connect_leave(move |_| {
            if let Some(me) = weak.upgrade() {
                me.left();
            }
        });
        let weak = Rc::downgrade(&me);
        focus.connect_enter(move |_| {
            if let Some(me) = weak.upgrade() {
                me.stay();
            }
        });
        me.entry.add_controller(focus);
        let hover = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&me);
        hover.connect_enter(move |_, _, _| {
            if let Some(me) = weak.upgrade() {
                me.hovered.set(true);
            }
        });
        let weak = Rc::downgrade(&me);
        hover.connect_leave(move |_| {
            if let Some(me) = weak.upgrade() {
                me.hovered.set(false);
            }
        });
        me.offers.add_controller(hover);
        me
    }

    fn left(self: &Rc<Self>) {
        self.stay();
        let weak = Rc::downgrade(self);
        *self.leaving.borrow_mut() = Some(glib::timeout_add_local_once(
            std::time::Duration::from_millis(150),
            move || {
                if let Some(me) = weak.upgrade() {
                    me.leaving.borrow_mut().take();
                    if !me.hovered.get() {
                        me.drop.popdown();
                    }
                }
            },
        ));
    }

    fn stay(&self) {
        if let Some(source) = self.leaving.borrow_mut().take() {
            source.remove();
        }
    }

    /// Whether someone's typing in the address bar (not merely holding its focus).
    pub fn typing(&self) -> bool {
        self.entry.delegate().is_some_and(|d| d.has_focus())
    }

    fn offer(&self) {
        if self.showing.get() || !self.typing() {
            return self.drop.popdown();
        }
        let got = self
            .suggest
            .borrow()
            .as_ref()
            .map(|s| s(&self.entry.text()))
            .unwrap_or_default();
        while let Some(row) = self.offers.first_child() {
            self.offers.remove(&row);
        }
        for item in &got {
            let column = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .margin_top(2)
                .margin_bottom(2)
                .build();
            let first = gtk::Label::builder()
                .label(if item.title.is_empty() {
                    &item.url
                } else {
                    &item.title
                })
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            if !item.title.is_empty() {
                first.add_css_class("heading");
            }
            column.append(&first);
            if !item.title.is_empty() {
                // (the site's domain tells same-titled pages apart; the address in full under the pointer)
                column.append(
                    &gtk::Label::builder()
                        .label(domain(&item.url))
                        .xalign(0.0)
                        .ellipsize(gtk::pango::EllipsizeMode::Middle)
                        .css_classes(["caption", "dim-label"])
                        .build(),
                );
            }
            let row = gtk::ListBoxRow::builder()
                .child(&column)
                .can_focus(false)
                .tooltip_text(&item.url)
                .build();
            self.offers.append(&row);
        }
        *self.urls.borrow_mut() = got.iter().map(|s| s.url.clone()).collect();
        if got.is_empty() {
            self.drop.popdown();
        } else {
            self.drop.set_size_request(self.entry.width().max(300), -1);
            self.drop.popup();
        }
    }

    fn offer_key(&self, key: gdk::Key) -> glib::Propagation {
        if !self.drop.is_visible() {
            return glib::Propagation::Proceed;
        }
        if key == gdk::Key::Down || key == gdk::Key::Up {
            let n = self.urls.borrow().len() as i32;
            let at = self.offers.selected_row().map_or(-1, |r| r.index());
            let at = if key == gdk::Key::Down {
                (at + 1).min(n - 1)
            } else {
                (at - 1).max(-1)
            };
            match self.offers.row_at_index(at) {
                Some(row) if at >= 0 => self.offers.select_row(Some(&row)),
                _ => self.offers.unselect_all(),
            }
            return glib::Propagation::Stop;
        }
        if key == gdk::Key::Escape {
            self.drop.popdown();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    }

    /// Enter: the one picked in what's offered, if one is, in the address bar for its window to go to.
    fn take_picked(&self) {
        if self.drop.is_visible()
            && let Some(row) = self.offers.selected_row()
            && let Some(url) = self.urls.borrow().get(row.index() as usize)
        {
            self.showing.set(true);
            self.entry.set_text(url);
            self.showing.set(false);
        }
        self.drop.popdown();
    }

    fn go_to(&self, url: &str) {
        self.showing.set(true);
        self.entry.set_text(url);
        self.showing.set(false);
        self.drop.popdown();
        self.entry.emit_activate();
    }

    fn place_progress(&self) {
        let want = if self.tab_bar.is_tabs_revealed() {
            &self.strip
        } else {
            &self.head
        };
        if self.progress.parent().as_ref() != Some(want.upcast_ref()) {
            if let Some(was) = self.progress.parent().and_downcast::<gtk::Overlay>() {
                was.remove_overlay(&self.progress);
            }
            want.add_overlay(&self.progress);
        }
    }

    /// The page in front's state shown; address: its address put in the entry too (not while something's typed).
    pub fn show(
        &self,
        url: &str,
        back: bool,
        forward: bool,
        loading: bool,
        progress: f64,
        address: bool,
    ) {
        if address {
            self.showing.set(true);
            self.entry.set_text(url);
            self.showing.set(false);
        }
        self.back.set_sensitive(back);
        self.fwd.set_sensitive(forward);
        self.reload.set_icon_name(if loading {
            "process-stop-symbolic"
        } else {
            "view-refresh-symbolic"
        });
        self.progress.set_visible(loading);
        self.progress.set_fraction(progress);
    }

    /// Give the address bar keyboard focus and select its text.
    pub fn clear_suggestions(&self) {
        self.drop.popdown();
        while let Some(row) = self.offers.first_child() { self.offers.remove(&row); }
    }

    pub fn focus_address(&self) {
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
    }
}
