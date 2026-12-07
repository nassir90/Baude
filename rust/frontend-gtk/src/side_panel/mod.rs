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
pub mod shelf;
pub mod side_questions;
pub mod signal;
pub mod slide;
pub mod subagents;
pub mod tasks;
pub mod views;
pub mod widgets;

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

use adw::prelude::*;
use client_core::side_panel::{self as core, Page, RunningTask, width};
use gtk::{gdk, gio, glib};
use libadwaita as adw;
use serde_json::{Map, Value};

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
    /// The app gone light or dark: what it draws in the theme's code colours drawn again (sidepanel.repaint_commands).
    fn repaint(&self, _shell: &Rc<Shell>) {}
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
    /// The window's splits it and the sessions sidebar slide in (attach).
    pub frame: OnceCell<Frame>,
    /// The theme's shelf of presents for the switcher (shelf::css).
    shelf: gtk::CssProvider,
    /// A page asked for (show) that the open chat may not have till it's in: --page memory before the Bot's chat is.
    wanted: Cell<Option<Page>>,
}

/// The window's frame round the chat (baudewindow, windowdrafts): the split the panel's the end of and its slide,
/// the sessions sidebar's, the width a drag gave the panel and its save waiting, and what Maximise put away.
pub struct Frame {
    pub split: gtk::Paned,
    pub slide: slide::PaneSlide,
    pub sidebar_slide: slide::PaneSlide,
    panel_width: Cell<Option<i32>>,
    save: RefCell<Option<glib::SourceId>>,
    maximised: Cell<Option<Vec<bool>>>,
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
            frame: OnceCell::new(),
            wanted: Cell::new(None),
            shelf: {
                let provider = gtk::CssProvider::new();
                if let Some(display) = gdk::Display::default() {
                    gtk::style_context_add_provider_for_display(
                        &display,
                        &provider,
                        gtk::STYLE_PROVIDER_PRIORITY_USER + 1,
                    );
                }
                provider
            },
        }
    }

    /// The panel the end of split, sliding as toggle or anything else opens it; the sessions sidebar the start of
    /// outer, sliding as sidebar_toggle has it (baudewindow: PaneSlide, place_split, split_dragged).
    pub fn attach(
        &self,
        shell: &Rc<Shell>,
        split: &gtk::Paned,
        toggle: &gtk::ToggleButton,
        outer: &gtk::Paned,
        sidebar: &gtk::Widget,
        sidebar_toggle: &gtk::ToggleButton,
    ) {
        // (narrower than its switcher, which scrolls; narrower still where its page allows: PR #748)
        self.root.set_size_request(width::LEAST, -1);
        let slide = slide::PaneSlide::new(split, &self.root, &[toggle.clone()], true);
        let sidebar_slide = slide::PaneSlide::new(outer, sidebar, &[sidebar_toggle.clone()], false);
        let remembered = shell
            .settings
            .current()
            .0
            .get(width::KEY)
            .and_then(Value::as_i64)
            .map(|w| w as i32);
        let weak = Rc::downgrade(shell);
        slide.0.closed_by_drag.replace(Some(Box::new(move |was| {
            // (dragged on past its least and closed: what's kept is the width it was, not that)
            if let Some(shell) = weak.upgrade() {
                let frame = shell.panel.frame();
                frame.panel_width.set(Some(was));
                save_width(&shell, was);
            }
        })));
        let _ = self.frame.set(Frame {
            split: split.clone(),
            slide,
            sidebar_slide,
            panel_width: Cell::new(remembered),
            save: RefCell::default(),
            maximised: Cell::new(None),
        });
        let weak = Rc::downgrade(shell);
        split.connect_position_notify(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.panel.split_dragged(&shell);
            }
        });
        let weak = Rc::downgrade(shell);
        self.root.connect_visible_notify(move |root| {
            if let Some(shell) = weak.upgrade() {
                shell.view.borrow_mut().side_panel_open = root.is_visible();
                if root.is_visible() {
                    shell.panel.place_split(&shell);
                    shell.panel.refresh(&shell);
                }
            }
        });
        // (light or dark: the pages' code colours again, repaint_commands)
        let weak = Rc::downgrade(shell);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(shell) = weak.upgrade() {
                for page in Page::ALL {
                    shell.panel.pages.get(page).repaint(&shell);
                }
            }
        });
        // (☰ → Maximise and Ctrl+Shift+Enter, before the focused widget: a text box takes it as Send otherwise)
        let maximise = gio::SimpleAction::new_stateful("maximise", None, &false.to_variant());
        let weak = Rc::downgrade(shell);
        maximise.connect_activate(move |action, _| {
            if let Some(shell) = weak.upgrade() {
                action.set_state(&shell.panel.toggle_maximised().to_variant());
            }
        });
        shell.window.add_action(&maximise);
        let keys = gtk::EventControllerKey::builder()
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        keys.connect_key_pressed(move |_, key, _, state| {
            let mods = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                && state & (mods | gdk::ModifierType::ALT_MASK) == mods
            {
                maximise.activate(None);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        shell.window.add_controller(keys);
        // (open at launch: placed once the window has its width)
        let weak = Rc::downgrade(shell);
        self.root.connect_map(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(shell) = weak.upgrade() {
                    shell.panel.place_split(&shell);
                    shell.panel.scene_asks(&shell);
                }
            });
        });
    }

    /// The switcher as the theme's shelf of presents, dealt over the pages shown (themeskin.dress_shelf), or as
    /// Baude's own.
    fn dress_shelf(&self, shell: &Rc<Shell>) {
        let pages: Vec<(usize, Page, bool)> = Page::ALL
            .into_iter()
            .enumerate()
            .map(|(index, page)| (index, page, self.stack_pages[&page].is_visible()))
            .collect();
        let theme = shell.style.theme();
        if !shell.changed("shelf", (&theme.name, &pages)) {
            return;
        }
        let css = shelf::css(&theme, &pages);
        shelf::dress(&self.switcher, css.is_some(), theme.artwork().is_some());
        let scene = shelf::scene_css(&theme);
        let all: Vec<&str> = [css.as_deref(), scene.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        self.shelf.load_from_string(&all.join("\n"));
    }

    /// What the scenes ask of the panel itself (--scene panel:shut, panel:narrow, panel:widest, panel:<width>), once
    /// it's placed: core::scene_width.
    fn scene_asks(&self, shell: &Rc<Shell>) {
        let frame = self.frame();
        for ask in &shell.scene {
            match core::scene_width(ask) {
                Some(core::SceneWidth::Shut) => self.root.set_visible(false),
                // (the paned stops it at the panel's least and at the chat's)
                Some(core::SceneWidth::Narrowest) => frame.split.set_position(frame.split.width()),
                Some(core::SceneWidth::Widest) => frame.split.set_position(0),
                Some(core::SceneWidth::Width(w)) => {
                    frame.split.set_position(frame.split.width() - w)
                }
                None => {}
            }
        }
    }

    pub fn frame(&self) -> &Frame {
        self.frame
            .get()
            .expect("the side panel attached to its window")
    }

    /// The panel the width it was dragged to as it opens, else about a third of the window (place_split); never
    /// squeezing the chat under its least.
    pub fn place_split(&self, shell: &Rc<Shell>) {
        let frame = self.frame();
        let mut split = frame.split.width();
        if split <= 0 {
            split = shell.window.width();
        }
        if split > 0 {
            let chat = frame
                .split
                .start_child()
                .map_or(0, |child| child.measure(gtk::Orientation::Horizontal, -1).0);
            frame
                .split
                .set_position(split - width::open(split, frame.panel_width.get(), chat));
        }
    }

    /// The rule between the chat and the panel moved while it's held: the panel's width is yours from now on, saved
    /// once the dragging stops (split_dragged).
    fn split_dragged(&self, shell: &Rc<Shell>) {
        let frame = self.frame();
        if !frame.slide.following() || !self.root.is_visible() || frame.split.width() == 0 {
            return;
        }
        let was = frame.split.width() - frame.split.position();
        frame.panel_width.set(Some(was));
        if let Some(source) = frame.save.take() {
            source.remove();
        }
        let weak = Rc::downgrade(shell);
        frame.save.replace(Some(glib::timeout_add_local_once(
            std::time::Duration::from_millis(width::SAVE_AFTER_MS),
            move || {
                if let Some(shell) = weak.upgrade() {
                    let frame = shell.panel.frame();
                    frame.save.take();
                    if let Some(was) = frame.panel_width.get() {
                        save_width(&shell, was);
                    }
                }
            },
        )));
    }

    /// The panel slid open (on page, or the default one: show_default) or shut (windowdrafts.show_panel).
    pub fn show_panel(&self, shell: &Rc<Shell>, show: bool, page: Option<Page>) {
        self.frame().slide.set_shown(show);
        if show {
            match page {
                Some(page) => self.show(page),
                None => self.show_default(shell),
            }
        }
    }

    /// Ctrl+Alt+B: the panel opened on its default page, or shut.
    pub fn toggle_panel(&self, shell: &Rc<Shell>) {
        self.show_panel(shell, !self.frame().slide.target(), None);
    }

    /// The chat alone in the window (Ctrl+Shift+Enter, ☰ → Maximise), or the side bars back as they were. True:
    /// maximised now.
    pub fn toggle_maximised(&self) -> bool {
        let frame = self.frame();
        slide::toggle_maximised(
            &frame.maximised,
            &[frame.sidebar_slide.clone(), frame.slide.clone()],
        )
    }

    /// What the open chat's agent runs in the background, for the status bar's button (its count and tooltip). The
    /// Subagents page may say its subagents' descriptions here.
    pub fn running_tasks(&self, shell: &Rc<Shell>) -> Vec<RunningTask> {
        // (the subagents and processes the Subagents and Processes pages list, by their names; the listing's if the
        // chat's stream hasn't told of any)
        let listed = lists::with(shell, |chat, listing, _| chat.work.running_tasks(listing))
            .unwrap_or_default();
        if !listed.is_empty() {
            return listed;
        }
        shell
            .current_chat()
            .map(|chat| core::running_tasks(&chat))
            .unwrap_or_default()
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
        self.wanted.set(Some(page));
        self.stack.set_visible_child_name(page.key());
    }

    /// The page the panel opens on when what opens it names none (the status bar's ⚙ button): Subagents while a
    /// subagent runs, else Processes.
    pub fn show_default(&self, shell: &Rc<Shell>) {
        let subagent = self.pages.subagents.running(shell)
            || self.running_tasks(shell).iter().any(|task| task.subagent);
        self.show(core::default_page(subagent));
    }

    /// The switcher's buttons for the open chat (Memory, Browser and Tasks only for the chats that have them), and the
    /// page shown drawn.
    pub fn refresh(&self, shell: &Rc<Shell>) {
        let chat = shell.current_chat();
        // (the page to show worked out from the one shown before its button's hidden: GTK shows the first page left
        // as soon as the shown one's hidden, and that one, Memory, is a Bot's chat's too)
        let was = self.page();
        for (page, added) in &self.stack_pages {
            added.set_visible(page.shown_for(chat.as_ref()));
        }
        let after = core::page_for(chat.as_ref(), was);
        if after != self.page() {
            self.stack.set_visible_child_name(after.key());
        }
        self.dress_shelf(shell);
        if chat.is_some()
            && let Some(want) = self.wanted.take()
            && want.shown_for(chat.as_ref())
        {
            self.stack.set_visible_child_name(want.key());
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
    let at = adj.value();
    let start = bounds.x() as f64 + at;
    let stop = (bounds.x() + bounds.width()) as f64 + at;
    if let Some(to) = core::page_in_view(at, adj.page_size(), end, start, stop) {
        adj.set_value(to);
    }
}

fn save_width(shell: &Rc<Shell>, was: i32) {
    let mut changes = Map::new();
    changes.insert(width::KEY.into(), Value::from(was));
    if let Err(error) = shell.settings.update(changes) {
        eprintln!("baude: the panel's width not saved: {error}");
    }
}
