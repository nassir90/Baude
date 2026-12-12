//! The tabs (terminalpane.TerminalPane): a terminal each, the strip only with more than one (as Emission's). Multiplex's
//! window and Baude's ☰ → Terminal (over the window, or out in a window of its own) are the same tabs. A tab's program
//! ending closes it, unless a Bot was at it since its user last typed (kept to be read, "(ended)"); the last tab's
//! closing empties the pane (its view or window closes then).

use std::{cell::RefCell, rc::Rc};

use gtk::{glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

use super::{Run, Term, bots};

/// (called with no borrow held: one may set them again, as a window closing does)
type Hook = RefCell<Option<Rc<dyn Fn()>>>;

pub struct Pane {
    pub root: gtk::Box,
    pub tabs: adw::TabView,
    terms: RefCell<Vec<Rc<Term>>>,
    /// What a new tab runs (New tab, ⌘T): None if there's nothing to open one on.
    make: Box<dyn Fn() -> Option<(Run, Option<String>)>>,
    /// A tab's come, gone or been picked.
    pub changed: Hook,
    /// The last tab's closed.
    pub empty: Hook,
}

impl Pane {
    /// window_keys: the window has keys of its own (Baude's): the tabs' own (Ctrl+Tab…) are off.
    pub fn new(make: impl Fn() -> Option<(Run, Option<String>)> + 'static, window_keys: bool) -> Rc<Self> {
        super::styled();
        let tabs = adw::TabView::builder().hexpand(true).vexpand(true).build();
        if window_keys {
            tabs.set_shortcuts(adw::TabViewShortcuts::NONE);
        }
        // (on what's behind it, not a bar's shade: as Emission's tabs on the Browser page)
        let bar = adw::TabBar::builder().view(&tabs).autohide(true).css_classes(["inline"]).build();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.append(&bar);
        root.append(&tabs);
        let pane = Rc::new(Self {
            root,
            tabs,
            terms: RefCell::new(Vec::new()),
            make: Box::new(make),
            changed: RefCell::new(None),
            empty: RefCell::new(None),
        });
        let weak = Rc::downgrade(&pane);
        let new_tab = move || {
            if let Some(pane) = weak.upgrade() {
                pane.open();
            }
        };
        let weak = Rc::downgrade(&pane);
        let close_current = move || {
            if let Some(pane) = weak.upgrade() {
                pane.close_current();
            }
        };
        super::shortcuts(&pane.root, vec![("t", Box::new(new_tab)), ("w", Box::new(close_current))]);
        let weak = Rc::downgrade(&pane);
        pane.tabs.connect_close_page(move |tabs, page| {
            if let Some(pane) = weak.upgrade() {
                pane.closing(tabs, page);
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(&pane);
        pane.tabs.connect_selected_page_notify(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.focus();
                pane.fire_changed();
            }
        });
        pane
    }

    fn fire_changed(&self) {
        let changed = self.changed.borrow().clone();
        if let Some(changed) = changed {
            changed();
        }
    }

    /// A new tab, as New tab makes one: its terminal.
    pub fn open(self: &Rc<Self>) -> Option<Rc<Term>> {
        let (run, title) = (self.make)()?;
        Some(self.open_run(run, title))
    }

    /// A new tab running run: its terminal.
    pub fn open_run(self: &Rc<Self>, run: Run, title: Option<String>) -> Rc<Term> {
        self.add(Term::new(super::next_id(), run, title))
    }

    /// term in a tab of its own, picked: its end, title and closing this pane's; a Bot's tools reach it.
    pub fn add(self: &Rc<Self>, term: Rc<Term>) -> Rc<Term> {
        {
            let mut hooks = term.hooks.borrow_mut();
            let weak = Rc::downgrade(self);
            hooks.exited = Some(Rc::new(move |term| {
                if let Some(pane) = weak.upgrade() {
                    if term.kept_to_read() { pane.titled(term) } else { pane.finish(term) }
                }
            }));
            let weak = Rc::downgrade(self);
            hooks.titled = Some(Rc::new(move |term| {
                if let Some(pane) = weak.upgrade() {
                    pane.titled(term);
                }
            }));
            let weak = Rc::downgrade(self);
            hooks.closed = Some(Rc::new(move |term| {
                if let Some(pane) = weak.upgrade() {
                    pane.finish(term);
                }
            }));
        }
        self.terms.borrow_mut().push(Rc::clone(&term));
        bots::terminals().add(&term);
        let page = self.tabs.append(&term.root);
        page.set_title(&term.label());
        page.set_tooltip(&term.host_label());
        self.tabs.set_selected_page(&page);
        term.vte.grab_focus();
        self.fire_changed();
        term
    }

    pub fn terms(&self) -> Vec<Rc<Term>> {
        self.terms.borrow().clone()
    }

    fn page_of(&self, term: &Term) -> Option<adw::TabPage> {
        let child = term.root.clone().upcast::<gtk::Widget>();
        (0..self.tabs.n_pages()).map(|i| self.tabs.nth_page(i)).find(|p| p.child() == child)
    }

    /// term's tab picked.
    pub fn pick(&self, term: &Term) {
        if let Some(page) = self.page_of(term) {
            self.tabs.set_selected_page(&page);
        }
    }

    fn titled(&self, term: &Term) {
        if let Some(page) = self.page_of(term) {
            page.set_title(&term.label());
        }
    }

    fn finish(&self, term: &Term) {
        if let Some(page) = self.page_of(term) {
            self.tabs.close_page(&page);
        }
    }

    pub fn close_current(&self) {
        if let Some(page) = self.tabs.selected_page() {
            self.tabs.close_page(&page);
        }
    }

    /// Every tab closed (their programs ended).
    pub fn close_all(&self) {
        for i in (0..self.tabs.n_pages()).rev() {
            self.tabs.close_page(&self.tabs.nth_page(i));
        }
    }

    fn closing(&self, tabs: &adw::TabView, page: &adw::TabPage) {
        let child = page.child();
        let found = self.terms.borrow().iter().position(|t| t.root.clone().upcast::<gtk::Widget>() == child);
        if let Some(at) = found {
            let term = self.terms.borrow_mut().remove(at);
            *term.hooks.borrow_mut() = super::term::Hooks::default();  // (gone from here: its end isn't this pane's)
            term.stop();
            bots::terminals().remove(&term);
        }
        tabs.close_page_finish(page, true);
        self.fire_changed();
        let empty = self.empty.borrow().clone();
        if tabs.n_pages() == 0
            && let Some(empty) = empty
        {
            empty();
        }
    }

    pub fn current(&self) -> Option<Rc<Term>> {
        let child = self.tabs.selected_page()?.child();
        self.terms.borrow().iter().find(|t| t.root.clone().upcast::<gtk::Widget>() == child).cloned()
    }

    /// The picked one has the keys.
    pub fn focus(&self) {
        if let Some(term) = self.current() {
            term.vte.grab_focus();
        }
    }

    /// The host of the terminal picked, as a bar names it ("" with none).
    pub fn host_shown(&self) -> String {
        self.current().map(|t| t.host_label()).unwrap_or_default()
    }
}
