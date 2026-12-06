//! The side panel (sidepanel.SidePanel, schema/ui/SidePanel.region.json): a switcher over one page at a time. What
//! pages there are, their order and which show is client_core::side_panel's; each page is drawn by the module named
//! for it here.

pub mod artifacts;
pub mod browser;
pub mod code;
pub mod expand;
pub mod files;
pub mod git;
pub mod lists;
pub mod memory;
pub mod processes;
pub mod side_questions;
pub mod signal;
pub mod subagents;
pub mod tasks;
pub mod widgets;

use std::{collections::BTreeMap, rc::Rc};

use adw::prelude::*;
use client_core::side_panel::{self as core, Page};
use gtk::glib;
use libadwaita as adw;

use crate::app::Shell;
use gtk4 as gtk;

/// One page as the panel holds it: its widget, set up once, and drawn again from the shell when shown.
pub trait PanelPage {
    /// The widget the stack shows.
    fn root(&self) -> gtk::Widget;
    /// Hooked up to the window, once it's made.
    fn connect(&self, _shell: &Rc<Shell>) {}
    /// Drawn again from the window's state (the open chat, its host's data). Called on every change while the page is
    /// shown, and as it's switched to: keep it cheap when nothing it shows changed (Shell::changed).
    fn refresh(&self, shell: &Rc<Shell>);
}

pub struct Pages {
    pub memory: memory::View,
    pub browser: browser::View,
    pub tasks: tasks::View,
    pub subagents: subagents::View,
    pub processes: processes::View,
    pub side_questions: side_questions::View,
    pub artifacts: artifacts::View,
    pub files: files::View,
    pub git: git::View,
    pub signal: signal::View,
}

impl Pages {
    pub fn get(&self, page: Page) -> &dyn PanelPage {
        match page {
            Page::Memory => &self.memory,
            Page::Browser => &self.browser,
            Page::Tasks => &self.tasks,
            Page::Subagents => &self.subagents,
            Page::Processes => &self.processes,
            Page::SideQuestions => &self.side_questions,
            Page::Artifacts => &self.artifacts,
            Page::Files => &self.files,
            Page::Git => &self.git,
            Page::Signal => &self.signal,
        }
    }
}

pub struct SidePanel {
    pub root: gtk::Box,
    pub stack: adw::ViewStack,
    pub switcher: adw::ViewSwitcher,
    pub switcher_scroll: gtk::ScrolledWindow,
    pub pages: Pages,
    stack_pages: BTreeMap<Page, adw::ViewStackPage>,
}

impl SidePanel {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("side-panel");
        // (as wide at least as the page shown, not the widest page: the panel narrows as far as that page goes)
        let stack = adw::ViewStack::builder()
            .vexpand(true)
            .hhomogeneous(false)
            .build();
        stack.add_css_class("side-pages");
        let switcher = adw::ViewSwitcher::builder()
            .stack(&stack)
            .policy(adw::ViewSwitcherPolicy::Narrow)
            .margin_top(6)
            .margin_bottom(6)
            .halign(gtk::Align::Center)
            .build();
        // (its pages in a row that scrolls sideways once the panel's narrower than they are, the page shown kept in
        // view: they never hold the panel wide)
        let switcher_scroll = gtk::ScrolledWindow::builder()
            .child(&switcher)
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .propagate_natural_height(true)
            .build();
        root.append(&switcher_scroll);
        root.append(&stack);
        let pages = Pages {
            memory: memory::View::new(),
            browser: browser::View::new(),
            tasks: tasks::View::new(),
            subagents: subagents::View::new(),
            processes: processes::View::new(),
            side_questions: side_questions::View::new(),
            artifacts: artifacts::View::new(),
            files: files::View::new(),
            git: git::View::new(),
            signal: signal::View::new(),
        };
        let mut stack_pages = BTreeMap::new();
        for page in Page::ALL {
            let (icon, fallback) = page.icon();
            let added = stack.add_titled(&pages.get(page).root(), Some(page.key()), &page.title());
            added.set_icon_name(Some(crate::widgets::themed_icon(icon, fallback)));
            added.set_visible(!page.bot_only());
            stack_pages.insert(page, added);
        }
        stack.set_visible_child_name(Page::default().key());
        let scroll = switcher_scroll.clone();
        let switch = switcher.clone();
        stack.connect_visible_child_notify(move |_| {
            let (scroll, switch) = (scroll.clone(), switch.clone());
            glib::idle_add_local_once(move || page_in_view(&scroll, &switch));
        });
        Self {
            root,
            stack,
            switcher,
            switcher_scroll,
            pages,
            stack_pages,
        }
    }

    pub fn connect(&self, shell: &Rc<Shell>) {
        for page in Page::ALL {
            self.pages.get(page).connect(shell);
        }
        let weak = Rc::downgrade(shell);
        self.stack.connect_visible_child_name_notify(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.panel.refresh(&shell);
            }
        });
    }

    /// The page shown.
    pub fn page(&self) -> Page {
        self.stack
            .visible_child_name()
            .and_then(|name| Page::from_key(&name))
            .unwrap_or_default()
    }

    /// page shown (and the panel opened by the caller, if it's to be).
    pub fn show(&self, page: Page) {
        if let Some(added) = self.stack_pages.get(&page) {
            added.set_visible(true);
        }
        self.stack.set_visible_child_name(page.key());
    }

    /// The page the panel opens on when what opens it names none (the status bar's ⚙ button): Subagents while a
    /// subagent runs, else Processes.
    pub fn show_default(&self, shell: &Rc<Shell>) {
        self.show(core::default_page(self.pages.subagents.running(shell)));
    }

    /// The switcher's buttons for the open chat (Memory, Browser and Tasks only for the chats that have them), and the
    /// page shown drawn.
    pub fn refresh(&self, shell: &Rc<Shell>) {
        let chat = shell.current_chat();
        for (page, added) in &self.stack_pages {
            added.set_visible(page.shown_for(chat.as_ref()));
        }
        let shown = core::page_for(chat.as_ref(), self.page());
        if shown != self.page() {
            self.stack.set_visible_child_name(shown.key());
        }
        if self.root.is_visible() {
            self.pages.get(shown).refresh(shell);
        }
    }
}

/// The switcher scrolled so the page shown's button is in view: only as far as that takes, not at all if it's in view
/// already (BaudeInternal#535).
fn page_in_view(scroll: &gtk::ScrolledWindow, switcher: &adw::ViewSwitcher) {
    let adj = scroll.hadjustment();
    let end = adj.upper() - adj.page_size();
    if end <= 0. {
        return;
    }
    let Some(view) = scroll.child() else { return };
    let mut button = None;
    let mut stack = vec![switcher.clone().upcast::<gtk::Widget>()];
    while let Some(widget) = stack.pop() {
        if let Some(toggle) = widget.downcast_ref::<gtk::ToggleButton>()
            && toggle.is_active()
        {
            button = Some(widget.clone());
            break;
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
    let Some(button) = button else { return };
    let Some(bounds) = button.compute_bounds(&view) else {
        return;
    };
    let (at, page, margin) = (adj.value(), adj.page_size(), 6.);
    let start = bounds.x() as f64 + at - margin;
    let stop = (bounds.x() + bounds.width()) as f64 + at + margin;
    if start < at {
        adj.set_value(start.max(0.));
    } else if stop > at + page {
        adj.set_value(end.min(stop - page));
    }
}
