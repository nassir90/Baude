//! The dock under ☰ → Docker's and ☰ → Kubernetes' tables (kubedock.KubeDock), as Freelens docks them: a tab per log
//! followed (LogsTab) or shell (ShellTab), any number of each, on a strip in the frame's grey; the picked tab's
//! controls at the strip's end, its log or terminal inside under it. Closing a tab stops what it runs; closing the last
//! hides the dock. A middle click on a tab closes it, as a browser's.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::{gdk, pango, prelude::*};
use gtk4 as gtk;

use client_core::copy::say;

use super::code_view::CodeView;

/// The newest lines a log keeps (KUBE_LOG_LINES).
pub const LOG_LINES: i32 = 5000;

/// A tab's inside and controls, and what it does as it's stopped and focused.
pub struct Tab {
    /// What it's found again by (a log's or a shell's of one object).
    pub key: String,
    /// The context (a cluster's, Docker's) it runs on.
    pub context: String,
    pub icon: &'static str,
    pub title: String,
    pub tip: String,
    pub controls: gtk::Box,
    pub body: gtk::Widget,
    pub stop: Box<dyn Fn()>,
    pub focus: Box<dyn Fn()>,
    /// A log's (wrap, kept alike in every log tab).
    pub logs: Option<Rc<LogsTab>>,
}

pub struct Dock {
    pub root: gtk::Box,
    strip: gtk::Box,
    controls: gtk::Stack,
    body: gtk::Stack,
    tabs: RefCell<Vec<(Rc<Tab>, gtk::Box)>>,
    picked: RefCell<Option<Rc<Tab>>>,
    /// The dock opened or closed (its place under the table made or given back).
    pub shown: RefCell<Option<Rc<dyn Fn(bool)>>>,
}

impl Dock {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .visible(false)
            .vexpand(true)
            .height_request(crate::widgets::px("kube.logs-min"))
            .build();
        let strip = gtk::Box::builder().spacing(2).valign(gtk::Align::End).build();
        let strip_scroll = gtk::ScrolledWindow::builder()
            .child(&strip)
            .hexpand(true)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .build();
        let controls = gtk::Stack::builder().hhomogeneous(false).valign(gtk::Align::Center).build();
        let gap = crate::widgets::px("gap.inside");
        let bar = gtk::Box::builder().spacing(6).margin_start(gap).margin_end(gap).css_classes(["kube-dock-bar"]).build();
        bar.append(&strip_scroll);
        bar.append(&controls);
        root.append(&bar);
        let body = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        let holder = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).build();
        holder.append(&body);
        crate::widgets::inside(&holder);
        root.append(&holder);
        Rc::new(Self { root, strip, controls, body, tabs: RefCell::new(Vec::new()), picked: RefCell::new(None), shown: RefCell::new(None) })
    }

    pub fn find(&self, key: &str) -> Option<Rc<Tab>> {
        self.tabs.borrow().iter().find(|(t, _)| t.key == key).map(|(t, _)| Rc::clone(t))
    }

    pub fn current(&self) -> Option<Rc<Tab>> {
        self.picked.borrow().clone()
    }

    pub fn is_open(&self) -> bool {
        self.root.is_visible()
    }

    /// tab on the strip, picked.
    pub fn add(self: &Rc<Self>, tab: Tab) -> Rc<Tab> {
        let tab = Rc::new(tab);
        let head = gtk::Box::builder().spacing(6).build();
        head.append(&gtk::Image::from_icon_name(tab.icon));
        head.append(&gtk::Label::builder().label(&tab.title).ellipsize(pango::EllipsizeMode::Middle).max_width_chars(40).build());
        let pick = gtk::Button::builder().child(&head).tooltip_text(&tab.tip).css_classes(["flat"]).build();
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(say("common.close", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        let button = gtk::Box::builder().css_classes(["kube-dock-tab"]).build();
        button.append(&pick);
        button.append(&close);
        let (weak, t) = (Rc::downgrade(self), Rc::downgrade(&tab));
        pick.connect_clicked(move |_| {
            if let (Some(dock), Some(t)) = (weak.upgrade(), t.upgrade()) {
                dock.show(&t);
            }
        });
        let (weak, t) = (Rc::downgrade(self), Rc::downgrade(&tab));
        close.connect_clicked(move |_| {
            if let (Some(dock), Some(t)) = (weak.upgrade(), t.upgrade()) {
                dock.close(&t);
            }
        });
        let middle = gtk::GestureClick::builder().button(gdk::BUTTON_MIDDLE).build();
        let (weak, t) = (Rc::downgrade(self), Rc::downgrade(&tab));
        middle.connect_released(move |_, _, _, _| {
            if let (Some(dock), Some(t)) = (weak.upgrade(), t.upgrade()) {
                dock.close(&t);
            }
        });
        button.add_controller(middle);
        self.strip.append(&button);
        self.controls.add_child(&tab.controls);
        self.body.add_child(&tab.body);
        self.tabs.borrow_mut().push((Rc::clone(&tab), button));
        if !self.root.is_visible() {
            self.root.set_visible(true);
            self.fire_shown(true);
        }
        self.show(&tab);
        tab
    }

    fn fire_shown(&self, on: bool) {
        let shown = self.shown.borrow().clone();
        if let Some(shown) = shown {
            shown(on);
        }
    }

    /// The tab picked: its inside and controls shown, its button joined to them.
    pub fn show(&self, tab: &Rc<Tab>) {
        *self.picked.borrow_mut() = Some(Rc::clone(tab));
        for (t, button) in self.tabs.borrow().iter() {
            if Rc::ptr_eq(t, tab) {
                button.add_css_class("picked");
            } else {
                button.remove_css_class("picked");
            }
        }
        self.body.set_visible_child(&tab.body);
        self.controls.set_visible_child(&tab.controls);
        (tab.focus)();
    }

    /// A tab closed: what it ran stopped; the one beside it picked (the dock hidden with the last).
    pub fn close(&self, tab: &Rc<Tab>) {
        let at = self.tabs.borrow().iter().position(|(t, _)| Rc::ptr_eq(t, tab));
        let Some(at) = at else { return };
        let (_, button) = self.tabs.borrow_mut().remove(at);
        (tab.stop)();
        self.strip.remove(&button);
        self.controls.remove(&tab.controls);
        self.body.remove(&tab.body);
        let was_picked = self.picked.borrow().as_ref().is_some_and(|p| Rc::ptr_eq(p, tab));
        if was_picked {
            *self.picked.borrow_mut() = None;
            let next = {
                let tabs = self.tabs.borrow();
                (!tabs.is_empty()).then(|| Rc::clone(&tabs[at.min(tabs.len() - 1)].0))
            };
            if let Some(next) = next {
                self.show(&next);
            }
        }
        if self.tabs.borrow().is_empty() {
            self.root.set_visible(false);
            self.fire_shown(false);
        }
    }

    pub fn close_current(&self) {
        let picked = self.picked.borrow().clone();
        if let Some(tab) = picked {
            self.close(&tab);
        }
    }

    pub fn close_all(&self) {
        let all: Vec<Rc<Tab>> = self.tabs.borrow().iter().map(|(t, _)| Rc::clone(t)).collect();
        for t in all {
            self.close(&t);
        }
    }

    /// A context's cluster gone: its tabs' runs stopped, each saying why (kept to read back).
    pub fn gone(&self, context: &str, said: &str) {
        for (t, _) in self.tabs.borrow().iter() {
            if t.context == context {
                (t.stop)();
                if let Some(state) = t.controls.first_child().and_downcast::<gtk::Label>() {
                    state.set_label(said);
                }
            }
        }
    }

    /// Wrap, remembered, is every log's: the others follow the one toggled.
    pub fn wrap_all(&self, on: bool) {
        for (t, _) in self.tabs.borrow().iter() {
            if let Some(logs) = &t.logs {
                logs.set_wrap(on);
            }
        }
    }
}

/// A log followed: follow (kept to the newest line; scrolling up stops it, scrolling back to the end goes on), wrap,
/// find, its state (following, how it ended) at the controls' start.
pub struct LogsTab {
    pub code: CodeView,
    pub controls: gtk::Box,
    pub state: gtk::Label,
    follow: gtk::ToggleButton,
    wrap: gtk::ToggleButton,
    following: Cell<bool>,
    syncing: Cell<bool>,
    dragging: Rc<Cell<bool>>,
}

impl LogsTab {
    /// wrap: its first state; wrapped(on): wrap toggled here (kept, and every log's).
    pub fn new(wrap_on: bool, wrapped: impl Fn(bool) + 'static) -> Rc<Self> {
        let controls = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).margin_end(4).build();
        let state = gtk::Label::builder()
            .xalign(1.)
            .ellipsize(pango::EllipsizeMode::End)
            .max_width_chars(28)
            .css_classes(["dim-label", "caption"])
            .build();
        controls.append(&state);
        let follow = gtk::ToggleButton::builder()
            .icon_name("go-bottom-symbolic")
            .active(true)
            .tooltip_text(say("kube.follow_tip", &[]))
            .css_classes(["flat"])
            .build();
        let wrap = gtk::ToggleButton::builder()
            .icon_name("baude-wrap-symbolic")
            .active(wrap_on)
            .tooltip_text(say("code_view.wrap", &[]))
            .css_classes(["flat"])
            .build();
        let find = gtk::Button::builder()
            .icon_name("edit-find-symbolic")
            .tooltip_text(say("code_view.find_tip", &[]))
            .css_classes(["flat"])
            .build();
        for b in [follow.upcast_ref::<gtk::Widget>(), wrap.upcast_ref(), find.upcast_ref()] {
            controls.append(b);
        }
        let code = CodeView::new();
        code.set_wrap(wrap_on);
        let tab = Rc::new(Self {
            code,
            controls,
            state,
            follow,
            wrap,
            following: Cell::new(true),
            syncing: Cell::new(false),
            dragging: Rc::new(Cell::new(false)),
        });
        let weak = Rc::downgrade(&tab);
        tab.follow.connect_toggled(move |b| {
            if let Some(tab) = weak.upgrade()
                && !tab.syncing.get()
            {
                tab.follow_logs(b.is_active());
            }
        });
        let weak = Rc::downgrade(&tab);
        tab.wrap.connect_toggled(move |b| {
            if let Some(tab) = weak.upgrade()
                && !tab.syncing.get()
            {
                wrapped(b.is_active());
            }
        });
        let weak = Rc::downgrade(&tab);
        find.connect_clicked(move |_| {
            if let Some(tab) = weak.upgrade() {
                tab.code.open_search();
            }
        });
        // (following stops when you scroll up: the wheel, the scrollbar, the keys; not whenever the view moves)
        let adj = tab.code.scroll.vadjustment();
        for signal in ["changed", "value-changed"] {
            let weak = Rc::downgrade(&tab);
            adj.connect_local(signal, false, move |args| {
                if let (Some(tab), Ok(adj)) = (weak.upgrade(), args[0].get::<gtk::Adjustment>()) {
                    tab.moved(&adj);
                }
                None
            });
        }
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&tab);
        wheel.connect_scroll(move |_, _, dy| {
            if dy < 0.
                && let Some(tab) = weak.upgrade()
            {
                tab.follow_logs(false);
            }
            gtk::glib::Propagation::Proceed
        });
        tab.code.scroll.add_controller(wheel);
        let drag = gtk::GestureDrag::new();
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let d = Rc::clone(&tab.dragging);
        drag.connect_drag_begin(move |_, _, _| d.set(true));
        let d = Rc::clone(&tab.dragging);
        drag.connect_drag_end(move |_, _, _| d.set(false));
        tab.code.scroll.vscrollbar().add_controller(drag);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&tab);
        keys.connect_key_pressed(move |_, key, _, _| {
            use gdk::Key;
            if matches!(key, Key::Up | Key::Page_Up | Key::Home | Key::KP_Up | Key::KP_Page_Up | Key::KP_Home)
                && let Some(tab) = weak.upgrade()
            {
                tab.follow_logs(false);
            }
            gtk::glib::Propagation::Proceed
        });
        tab.code.view.add_controller(keys);
        tab
    }

    /// Lines come in.
    pub fn text(&self, text: &str) {
        self.code.append(text, LOG_LINES);
    }

    /// Emptied, to follow from the start.
    pub fn restart(&self) {
        self.code.load("", "pod.log");
        self.follow_logs(true);
    }

    pub fn set_wrap(&self, on: bool) {
        self.code.set_wrap(on);
        if self.wrap.is_active() != on {
            self.syncing.set(true);
            self.wrap.set_active(on);
            self.syncing.set(false);
        }
    }

    /// Keep to the newest line as lines come (on), or stay where you've scrolled to.
    pub fn follow_logs(&self, on: bool) {
        self.following.set(on);
        self.syncing.set(true);
        self.follow.set_active(on);
        self.syncing.set(false);
        if on {
            let adj = self.code.scroll.vadjustment();
            adj.set_value(adj.upper() - adj.page_size());
        }
    }

    fn moved(&self, adj: &gtk::Adjustment) {
        let end = adj.upper() - adj.page_size();
        if adj.value() >= end - 2. {
            if !self.following.get() {
                self.follow_logs(true);
            }
        } else if self.following.get() {
            if self.dragging.get() {
                self.follow_logs(false);
            } else {
                adj.set_value(end);
            }
        }
    }
}
