//! What ☰ → Docker and ☰ → Kubernetes are both made of (kubeview.ResourceView), over the window as ☰'s views are: the
//! top bar (the title, the host, the view's pickers, a filter (Ctrl+F), Refresh, close), the sidebar of pages, a page's
//! objects in a table (column filters, sorted by any column, its status line; or why it can't be read, or what's
//! missing on the host), the object selected shown beside it, logs and shells in the dock under them. Esc closes the
//! picked dock tab, then what's beside the table, then the view. The view (docker.rs) fills it and acts on its hooks.

pub mod code_view;
pub mod databases;
pub mod dock;
pub mod docker;
pub mod kube;
pub mod kube_home;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant},
};

use gtk::{gdk, gio, glib, pango, prelude::*};
use gtk4 as gtk;

use client_core::{
    copy::say,
    resources::{self, Column, Filters, Row},
    wire::types::Dep,
};

/// What a resource view (Kubernetes, Databases) is shown in: Baude's window, or Record's (B-67). Its views ask it for
/// the network, the window, the host they open on, where the keys go as they close, and toasts; one that can't open
/// a view in a frame of its own says so (pop_out: None).
pub trait ResourceHost {
    fn network(&self) -> Option<client_core::network::Network>;
    fn window(&self) -> Option<gtk::Window>;
    /// The host a view opens on: the window's host dropdown's, else this machine's.
    fn picked_host(&self) -> Option<String>;
    /// This machine's host.
    fn here(&self) -> Option<String>;
    /// Where the keys go as a view closes.
    fn focus_back(&self);
    fn toast(&self, text: &str);
    /// The view opened in a frame window of its own (Baude's frames); None where there are none.
    fn pop_out(&self, _view: &str, _host: Option<String>) -> Option<Result<(), String>> {
        None
    }
    /// Whether it opens views in frame windows of their own (pop_out does something).
    fn can_pop_out(&self) -> bool {
        false
    }
}

/// Baude's window as its resource views' host.
pub(crate) struct ShellResources(std::rc::Weak<crate::app::Shell>);

impl ResourceHost for ShellResources {
    fn network(&self) -> Option<client_core::network::Network> {
        self.0.upgrade().map(|s| s.network.clone())
    }
    fn window(&self) -> Option<gtk::Window> {
        self.0.upgrade().map(|s| s.window.clone().upcast())
    }
    fn picked_host(&self) -> Option<String> {
        let shell = self.0.upgrade()?;
        shell.sidebar.new_host().or_else(|| shell.here())
    }
    fn here(&self) -> Option<String> {
        self.0.upgrade()?.here()
    }
    fn focus_back(&self) {
        if let Some(shell) = self.0.upgrade() {
            shell.chat().input.grab_focus();
        }
    }
    fn toast(&self, text: &str) {
        if let Some(shell) = self.0.upgrade() {
            crate::dialogs::toast(&shell.window, text);
        }
    }
    fn can_pop_out(&self) -> bool {
        true
    }
    fn pop_out(&self, view: &str, host: Option<String>) -> Option<Result<(), String>> {
        let shell = self.0.upgrade()?;
        Some(crate::frames::open(&shell, view, host).map(|_| ()))
    }
}

/// Baude's window as a resource view's host.
pub(crate) fn shell_resources(shell: &std::rc::Rc<crate::app::Shell>) -> std::rc::Rc<dyn ResourceHost> {
    std::rc::Rc::new(ShellResources(std::rc::Rc::downgrade(shell)))
}

/// A host's name as its views say it: this machine's own name, else its label.
pub fn host_name_on(network: &client_core::network::Network, key: &str) -> String {
    network
        .read(|app| {
            let remote = app.hosts.remotes.get(key)?;
            Some(if remote.mine() { client_core::terminal::this_name() } else { remote.label().unwrap_or(&remote.key).to_owned() })
        })
        .unwrap_or_else(|| key.to_owned())
}

/// A view's own handle on settings.json (each window's views keep one, as each window does).
pub(crate) fn settings_file() -> Option<client_core::state::SettingsFile> {
    client_core::state::SettingsFile::open_default().ok()
}

use code_view::CodeView;
use dock::Dock;

/// A row of the sidebar: a category's heading, or a page (nested under a heading, or a category of its own).
pub enum Side {
    /// folds: whether a click on it folds its pages away (and whether they are now).
    Head { title: String, icon: String, folds: Option<bool> },
    /// section: the heading it's under (folded with it); off: dimmed, with why (a kind the cluster doesn't serve).
    Page { key: String, title: String, icon: Option<String>, nested: bool, section: Option<String>, off: Option<String> },
}

/// A pod's container as its square shows it: its name, look (ok, starting, restarted, bad, done), state in words,
/// and whether it's an init container.
pub struct Square {
    pub name: String,
    pub look: String,
    pub words: String,
    pub init: bool,
}

type Hook<T> = RefCell<Option<Rc<dyn Fn(T)>>>;

/// What the view does as the frame's asked (each set by the view).
#[derive(Default)]
pub struct Hooks {
    /// Another page picked in the sidebar.
    pub page: Hook<String>,
    /// A row selected (its id).
    pub select: Hook<String>,
    /// Refresh, clicked; Try Again; the timer (quiet).
    pub reload: Hook<bool>,
    pub try_again: Hook<()>,
    /// A page's column filters changed: (page, as the settings keep them).
    pub filters: Hook<(String, BTreeMap<String, Vec<String>>)>,
    /// The view closed.
    pub closed: Hook<()>,
    /// Out to a window of its own, asked for.
    pub out: Hook<()>,
    /// What's beside the table hidden (its object no longer shown).
    pub hidden: Hook<()>,
    /// A row's last column: its buttons, put in the box for the row.
    pub buttons: RefCell<Option<Rc<dyn Fn(&gtk::Box, &Row)>>>,
    /// A category folded or unfolded: (its title, folded).
    pub folded: Hook<(String, bool)>,
    /// A namespace cell clicked (its namespace); an owner cell clicked (its row's id).
    pub namespace: Hook<String>,
    pub owner: Hook<String>,
    /// A row activated (double-click, Enter): its id.
    pub activate: Hook<String>,
    /// A row's containers, for its squares.
    pub squares: RefCell<Option<Rc<dyn Fn(&str) -> Vec<Square>>>>,
    /// Whether the view's own filters (the namespaces shown) keep a row.
    pub keeps: RefCell<Option<Rc<dyn Fn(&Row) -> bool>>>,
    /// The status line's count, as the view words it ("12 pods in shop").
    pub counted: RefCell<Option<Rc<dyn Fn(String) -> String>>>,
}

/// The table as it's built for a page.
struct Table {
    page: String,
    what: String,
    columns: Vec<Column>,
    store: gio::ListStore,
    filter: gtk::CustomFilter,
    selection: gtk::SingleSelection,
    funnels: Vec<(usize, gtk::MenuButton)>,
}

pub struct Frame {
    pub root: gtk::Box,
    bar: gtk::Box,
    /// Out to a window of its own (hidden where there are none: Record's).
    out: gtk::Button,
    picker_at: gtk::Box,
    pub host_label: gtk::Label,
    pub search: gtk::SearchEntry,
    refresh: gtk::Button,
    refresh_icons: gtk::Stack,
    side: gtk::ListBox,
    side_pages: RefCell<Vec<(gtk::ListBoxRow, String)>>,
    /// The headings that fold (row, title, its caret) and the pages under each (row, section).
    side_heads: RefCell<Vec<(gtk::ListBoxRow, String, gtk::Image)>>,
    side_sections: RefCell<Vec<(gtk::ListBoxRow, String)>>,
    /// The table's columns, by title (one hidden: Node, on a cluster of one node).
    made: RefCell<Vec<(String, gtk::ColumnViewColumn)>>,
    /// The object selected once its page's rows are in (an owner or a link clicked), by id.
    pending: RefCell<Option<String>>,
    view: RefCell<Option<gtk::ColumnView>>,
    table_scroll: gtk::ScrolledWindow,
    table_stack: gtk::Stack,
    missing_holder: gtk::Box,
    error_title: gtk::Label,
    error_why: gtk::Label,
    error_fix: gtk::Label,
    error_fix_row: gtk::Box,
    error_said: gtk::Label,
    error_more: gtk::Expander,
    status: gtk::Label,
    pub details: CodeView,
    details_box: gtk::Box,
    details_title: gtk::Label,
    pub details_extras: gtk::Box,
    right: gtk::Paned,
    pub dock: Rc<Dock>,
    dock_split: gtk::Paned,
    table: RefCell<Option<Table>>,
    filters: RefCell<Filters>,
    note: RefCell<Option<(String, Instant)>>,
    /// The status line's last count's extra (Kubernetes' metrics), after the count.
    pub extra: RefCell<String>,
    syncing: Cell<bool>,
    /// A read's under way (the timer waits for it).
    loading: Cell<bool>,
    pub hooks: Hooks,
    focus_back: RefCell<Option<Box<dyn Fn()>>>,
    timer: RefCell<Option<glib::SourceId>>,
    /// Its widest cells' characters (a name's, another's).
    docker: bool,
    embedded: bool,
}

impl Frame {
    /// title, output: the view's name and what its tool wrote (copy keys). docker: Docker's cell widths.
    pub fn new(title: &str, output: &str, docker: bool, embedded: bool) -> Rc<Self> {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).visible(false).focusable(true).build();
        root.add_css_class("baude-frame");
        root.add_css_class("over-scene");
        let bar = gtk::Box::builder().spacing(6).margin_start(12).margin_end(10).margin_top(6).margin_bottom(6).build();
        if !embedded && cfg!(target_os = "macos") {
            bar.append(&gtk::Box::builder().width_request(80).build());
        }
        let heading = gtk::Label::new(Some(&say(title, &[])));
        heading.add_css_class("heading");
        bar.append(&heading);
        let host_label = gtk::Label::builder().xalign(0.).ellipsize(pango::EllipsizeMode::End).css_classes(["dim-label"]).build();
        bar.append(&host_label);
        let picker_at = gtk::Box::builder().spacing(6).build();
        bar.append(&picker_at);
        let search = gtk::SearchEntry::builder()
            .placeholder_text(say("kube.filter", &[]))
            .width_chars(22)
            .tooltip_text(say("kube.filter_tip", &[]))
            .build();
        bar.append(&search);
        bar.append(&gtk::Box::builder().hexpand(true).build());
        let refresh_icons = gtk::Stack::new();
        refresh_icons.add_named(&gtk::Image::from_icon_name("view-refresh-symbolic"), Some("icon"));
        refresh_icons.add_named(&gtk::Spinner::builder().spinning(true).build(), Some("spinner"));
        let refresh = gtk::Button::builder().child(&refresh_icons).tooltip_text(say("common.read_again", &[])).css_classes(["flat"]).build();
        bar.append(&refresh);
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(say("images.close", &[]))
            .css_classes(["circular"])
            .build();
        // (out to a window of its own, as ☰ → Terminal's goes: viewwindow.Out)
        let out = gtk::Button::builder().icon_name("window-new-symbolic").tooltip_text(say("common.move_out", &[])).css_classes(["flat"]).build();
        if !embedded {
            bar.append(&out);
            bar.append(&close);
            root.append(&gtk::WindowHandle::builder().child(&bar).build());
        }

        let side = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).css_classes(["navigation-sidebar", "kube-side"]).build();
        let side_scroll = gtk::ScrolledWindow::builder()
            .child(&side)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .width_request(crate::widgets::px("kube.sidebar-width"))
            .build();
        let table_scroll = gtk::ScrolledWindow::builder().vexpand(true).hexpand(true).build();
        let status = gtk::Label::builder().xalign(0.).ellipsize(pango::EllipsizeMode::End).css_classes(["kube-status-line"]).build();
        let table_stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        table_stack.add_named(&table_scroll, Some("table"));
        // why it can't be read: what went wrong, the command that fixes it to copy, Try Again, all its tool wrote
        let error = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .margin_start(24)
            .margin_end(24)
            .margin_top(24)
            .margin_bottom(24)
            .css_classes(["kube-error"])
            .build();
        error.append(&gtk::Image::builder().icon_name("dialog-warning-symbolic").pixel_size(32).css_classes(["dim-label"]).build());
        let error_title = gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).css_classes(["title-3"]).build();
        error.append(&error_title);
        let error_why = gtk::Label::builder()
            .wrap(true)
            .selectable(true)
            .justify(gtk::Justification::Center)
            .max_width_chars(72)
            .css_classes(["dim-label"])
            .build();
        error.append(&error_why);
        let error_fix = gtk::Label::builder().selectable(true).xalign(0.).css_classes(["mono"]).build();
        let error_fix_row = gtk::Box::builder().spacing(4).halign(gtk::Align::Center).css_classes(["kube-error-fix"]).build();
        error_fix_row.append(&error_fix);
        let copy = gtk::Button::builder().icon_name("edit-copy-symbolic").tooltip_text(say("common.copy", &[])).css_classes(["flat"]).build();
        error_fix_row.append(&copy);
        error.append(&error_fix_row);
        let again = gtk::Button::builder().label(say("common.try_again", &[])).halign(gtk::Align::Center).css_classes(["pill"]).build();
        error.append(&again);
        let error_said = gtk::Label::builder().selectable(true).xalign(0.).yalign(0.).wrap(true).wrap_mode(pango::WrapMode::WordChar).css_classes(["mono"]).build();
        let error_more = gtk::Expander::builder()
            .label(say(output, &[]))
            .child(
                &gtk::ScrolledWindow::builder()
                    .child(&error_said)
                    .propagate_natural_height(true)
                    .max_content_height(220)
                    .hscrollbar_policy(gtk::PolicyType::Never)
                    .build(),
            )
            .build();
        error.append(&error_more);
        table_stack.add_named(&gtk::ScrolledWindow::builder().child(&error).hscrollbar_policy(gtk::PolicyType::Never).build(), Some("error"));
        let missing_holder = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).valign(gtk::Align::Center).build();
        table_stack.add_named(&missing_holder, Some("missing"));
        let table_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        table_box.append(&table_stack);
        table_box.append(&status);

        let details = CodeView::new();
        let head = gtk::Box::builder().spacing(6).css_classes(["resource-details-head"]).build();
        let details_title = gtk::Label::builder().xalign(0.).hexpand(true).ellipsize(pango::EllipsizeMode::Middle).css_classes(["heading"]).build();
        head.append(&details_title);
        let details_extras = gtk::Box::builder().spacing(6).build();
        head.append(&details_extras);
        let hide = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(say("kube.hide", &[])).css_classes(["flat"]).build();
        head.append(&hide);
        let details_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).visible(false).width_request(360).build();
        details_box.append(&head);
        details_box.append(&details.root);
        let right = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&table_box)
            .end_child(&details_box)
            .resize_start_child(true)
            .resize_end_child(false)
            .shrink_end_child(false)
            .build();
        crate::side_panel::slide::paned_grip(&right);
        let lower = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).build();
        lower.append(&right);
        crate::widgets::inside(&lower);
        let dock = Dock::new();
        let dock_split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Vertical)
            .start_child(&lower)
            .end_child(&dock.root)
            .resize_start_child(true)
            .resize_end_child(false)
            .shrink_end_child(false)
            .css_classes(["main-split"])
            .build();
        crate::side_panel::slide::paned_grip(&dock_split);
        let body = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&side_scroll)
            .end_child(&dock_split)
            .resize_start_child(false)
            .shrink_start_child(false)
            .vexpand(true)
            .css_classes(["main-split"])
            .build();
        crate::side_panel::slide::paned_grip(&body);
        root.append(&body);

        let frame = Rc::new(Self {
            out: out.clone(),
            root,
            bar,
            picker_at,
            host_label,
            search,
            refresh,
            refresh_icons,
            side,
            side_pages: RefCell::new(Vec::new()),
            side_heads: RefCell::new(Vec::new()),
            side_sections: RefCell::new(Vec::new()),
            made: RefCell::new(Vec::new()),
            pending: RefCell::new(None),
            view: RefCell::new(None),
            table_scroll,
            table_stack,
            missing_holder,
            error_title,
            error_why,
            error_fix,
            error_fix_row,
            error_said,
            error_more,
            status,
            details,
            details_box,
            details_title,
            details_extras,
            right,
            dock,
            dock_split,
            table: RefCell::new(None),
            filters: RefCell::new(Filters::default()),
            note: RefCell::new(None),
            extra: RefCell::new(String::new()),
            syncing: Cell::new(false),
            loading: Cell::new(false),
            hooks: Hooks::default(),
            focus_back: RefCell::new(None),
            timer: RefCell::new(None),
            docker,
            embedded,
        });
        let weak = Rc::downgrade(&frame);
        frame.search.connect_search_changed(move |_| {
            if let Some(f) = weak.upgrade() {
                f.refilter();
            }
        });
        let weak = Rc::downgrade(&frame);
        frame.search.connect_stop_search(move |e| {
            if !e.text().is_empty() {
                e.set_text("");
            } else if let Some(f) = weak.upgrade() {
                f.escape();
            }
        });
        let weak = Rc::downgrade(&frame);
        frame.refresh.connect_clicked(move |_| {
            if let Some(f) = weak.upgrade() {
                f.fire_reload(false);
            }
        });
        let weak = Rc::downgrade(&frame);
        out.connect_clicked(move |_| {
            if let Some(f) = weak.upgrade() {
                let hook = f.hooks.out.borrow().clone();
                if let Some(hook) = hook {
                    hook(());
                }
            }
        });
        let weak = Rc::downgrade(&frame);
        close.connect_clicked(move |_| {
            if let Some(f) = weak.upgrade() {
                f.close();
            }
        });
        let weak = Rc::downgrade(&frame);
        again.connect_clicked(move |_| {
            if let Some(f) = weak.upgrade() {
                let hook = f.hooks.try_again.borrow().clone();
                if let Some(hook) = hook {
                    hook(());
                }
            }
        });
        let fix = frame.error_fix.clone();
        let weak = Rc::downgrade(&frame);
        copy.connect_clicked(move |b| {
            b.clipboard().set_text(&fix.text());
            if let Some(f) = weak.upgrade() {
                f.set_note(&say("kube.copied_try_again", &[]));
            }
        });
        let weak = Rc::downgrade(&frame);
        hide.connect_clicked(move |_| {
            if let Some(f) = weak.upgrade() {
                f.hide_details();
            }
        });
        let weak = Rc::downgrade(&frame);
        frame.side.connect_row_selected(move |_, row| {
            let (Some(f), Some(row)) = (weak.upgrade(), row) else { return };
            if f.syncing.get() {
                return;
            }
            let key = f.side_pages.borrow().iter().find(|(r, _)| r == row).map(|(_, k)| k.clone());
            if let Some(key) = key {
                f.hide_details();
                let hook = f.hooks.page.borrow().clone();
                if let Some(hook) = hook {
                    hook(key);
                }
            }
        });
        let weak = Rc::downgrade(&frame);
        frame.side.connect_row_activated(move |_, row| {
            let Some(f) = weak.upgrade() else { return };
            let head = f.side_heads.borrow().iter().find(|(r, _, _)| r == row).map(|(_, t, _)| t.clone());
            if let Some(title) = head {
                let folded = !f.is_folded(&title);
                f.fold(&title, folded);
                let hook = f.hooks.folded.borrow().clone();
                if let Some(hook) = hook {
                    hook((title, folded));
                }
            }
        });
        let weak = Rc::downgrade(&frame);
        *frame.dock.shown.borrow_mut() = Some(Rc::new(move |on| {
            if let Some(f) = weak.upgrade()
                && on
            {
                f.dock_split.set_position((f.dock_split.height() / 2).max(160));
            }
        }));
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&frame);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(f) = weak.upgrade() else { return glib::Propagation::Proceed };
            if key == gdk::Key::Escape {
                f.escape();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::f && state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK) && !f.details.view.has_focus() {
                f.search.grab_focus();
                f.search.select_region(0, -1);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        frame.root.add_controller(keys);
        frame
    }

    /// The bar's widgets between the host and the filter (a view's pickers).
    /// Its out-to-a-window button shown, or not where its window has no frame windows to open.
    pub fn show_out(&self, on: bool) {
        self.out.set_visible(on);
    }

    pub fn add_picker(&self, widget: &impl IsA<gtk::Widget>) {
        self.picker_at.append(widget);
    }

    pub fn on_close(&self, back: impl Fn() + 'static) {
        *self.focus_back.borrow_mut() = Some(Box::new(back));
    }

    fn fire_reload(&self, quiet: bool) {
        let hook = self.hooks.reload.borrow().clone();
        if let Some(hook) = hook {
            hook(quiet);
        }
    }

    pub fn is_open(&self) -> bool {
        self.root.is_visible()
    }

    /// Shown, its timer (the list read again every so often, quietly, while it's open and nothing's being read).
    pub fn present(self: &Rc<Self>, every: Duration) {
        self.root.set_visible(true);
        self.root.grab_focus();
        if self.timer.borrow().is_none() {
            let weak = Rc::downgrade(self);
            let id = glib::timeout_add_local(every, move || {
                let Some(f) = weak.upgrade() else { return glib::ControlFlow::Break };
                if f.root.is_visible() && !f.loading.get() {
                    f.fire_reload(true);
                }
                glib::ControlFlow::Continue
            });
            *self.timer.borrow_mut() = Some(id);
        }
    }

    pub fn close(&self) {
        self.root.set_visible(false);
        self.dock.close_all();
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
        let hook = self.hooks.closed.borrow().clone();
        if let Some(hook) = hook {
            hook(());
        }
        if !self.embedded && let Some(back) = &*self.focus_back.borrow() {
            back();
        }
    }

    pub fn escape(&self) {
        if self.dock.is_open() {
            self.dock.close_current();
        } else if self.details_box.is_visible() {
            self.hide_details();
        } else if !self.embedded {
            self.close();
        }
    }

    // ---- the sidebar

    pub fn set_side(self: &Rc<Self>, rows: Vec<Side>, picked: &str) {
        self.syncing.set(true);
        while let Some(row) = self.side.first_child() {
            self.side.remove(&row);
        }
        let (mut pages, mut heads, mut sections) = (Vec::new(), Vec::new(), Vec::new());
        for entry in rows {
            match entry {
                Side::Head { title, icon, folds } => {
                    let head = gtk::Box::builder().spacing(8).margin_start(6).margin_end(4).css_classes(["kube-side-head"]).build();
                    if !icon.is_empty() {
                        head.append(&gtk::Image::from_icon_name(&icon));
                    }
                    head.append(&gtk::Label::builder().label(&title).xalign(0.).hexpand(true).build());
                    let row = gtk::ListBoxRow::builder().child(&head).activatable(folds.is_some()).selectable(false).css_classes(["kube-side-head-row"]).build();
                    if let Some(folded) = folds {
                        let caret = gtk::Image::from_icon_name(if folded { "pan-end-symbolic" } else { "pan-down-symbolic" });
                        head.append(&caret);
                        heads.push((row.clone(), title.clone(), caret));
                    }
                    self.side.append(&row);
                }
                Side::Page { key, title, icon, nested, section, off } => {
                    let child = gtk::Box::builder().spacing(8).margin_start(if nested { 30 } else { 6 }).build();
                    if let Some(icon) = icon.filter(|i| !i.is_empty()) {
                        child.append(&gtk::Image::from_icon_name(&icon));
                    }
                    child.append(&gtk::Label::builder().label(&title).xalign(0.).ellipsize(pango::EllipsizeMode::End).build());
                    let row = gtk::ListBoxRow::builder().child(&child).sensitive(off.is_none()).build();
                    row.set_tooltip_text(off.as_deref());
                    self.side.append(&row);
                    if let Some(section) = section {
                        if heads.iter().any(|(_, t, c): &(gtk::ListBoxRow, String, gtk::Image)| *t == section && c.icon_name().as_deref() == Some("pan-end-symbolic")) {
                            row.set_visible(false);
                        }
                        sections.push((row.clone(), section));
                    }
                    pages.push((row, key));
                }
            }
        }
        *self.side_pages.borrow_mut() = pages;
        *self.side_heads.borrow_mut() = heads;
        *self.side_sections.borrow_mut() = sections;
        self.syncing.set(false);
        self.select_page(picked);
    }

    fn is_folded(&self, section: &str) -> bool {
        self.side_heads.borrow().iter().any(|(_, t, c)| t == section && c.icon_name().as_deref() == Some("pan-end-symbolic"))
    }

    /// A category's pages folded away (folded) or shown again.
    pub fn fold(&self, section: &str, folded: bool) {
        for (_, t, caret) in self.side_heads.borrow().iter() {
            if t == section {
                caret.set_icon_name(Some(if folded { "pan-end-symbolic" } else { "pan-down-symbolic" }));
            }
        }
        for (row, s) in self.side_sections.borrow().iter() {
            if s == section {
                row.set_visible(!folded);
            }
        }
    }

    /// A page's row shown or not (Nodes, only on a cluster of more than one node).
    pub fn show_page_row(&self, key: &str, on: bool) {
        if let Some((row, _)) = self.side_pages.borrow().iter().find(|(_, k)| k == key) {
            row.set_visible(on);
        }
    }

    /// A page of the view's own in the table's place (Home, a removed cluster's).
    pub fn add_page(&self, name: &str, widget: &impl IsA<gtk::Widget>) {
        self.table_stack.add_named(widget, Some(name));
    }

    pub fn show_page(&self, name: &str) {
        self.read();
        self.table_stack.set_visible_child_name(name);
    }

    /// What's in the table's place now: table, error, missing, or a view's own.
    pub fn shown_page(&self) -> String {
        self.table_stack.visible_child_name().map(|n| n.to_string()).unwrap_or_default()
    }

    /// The object to select once its page's rows are in, by id.
    pub fn pick_when_read(&self, id: Option<String>) {
        *self.pending.borrow_mut() = id;
    }

    /// Another cluster or host: its rows, its note and an object waiting to be picked let go of.
    pub fn clear(&self) {
        *self.note.borrow_mut() = None;
        *self.pending.borrow_mut() = None;
        if let Some(t) = self.table.borrow().as_ref() {
            t.store.remove_all();
        }
    }

    /// The object asked to be picked once the rows are in, if one is.
    pub fn pick_pending(&self) -> Option<String> {
        self.pending.borrow().clone()
    }

    /// A column shown or not, by its title (and its filter with it).
    pub fn show_column(&self, title: &str, on: bool) {
        let changed = self.made.borrow().iter().any(|(t, c)| t == title && c.is_visible() != on);
        for (t, c) in self.made.borrow().iter() {
            if t == title {
                c.set_visible(on);
            }
        }
        if changed {
            self.refilter();
        }
    }

    /// The table sorted by a column (the latest events first: by Last Seen).
    pub fn sort_by(&self, title: &str) {
        let view = self.view.borrow();
        if let (Some(view), Some((_, c))) = (view.as_ref(), self.made.borrow().iter().find(|(t, _)| t == title)) {
            view.sort_by_column(Some(c), gtk::SortType::Ascending);
        }
    }

    pub fn select_page(&self, key: &str) {
        let row = self.side_pages.borrow().iter().find(|(_, k)| k == key).map(|(r, _)| r.clone());
        self.syncing.set(true);
        self.side.select_row(row.as_ref());
        self.syncing.set(false);
    }

    // ---- reading

    /// A read begun: the spinner (unless quiet), the table faded if it's another context or page (switch).
    pub fn reading(&self, quiet: bool, switch: bool, said: &str) {
        self.loading.set(true);
        if switch {
            self.table_scroll.set_opacity(0.4);
        }
        if !quiet {
            self.say(said);
            self.refresh_icons.set_visible_child_name("spinner");
        }
    }

    /// A read done (whatever it brought).
    pub fn read(&self) {
        self.loading.set(false);
        self.refresh_icons.set_visible_child_name("icon");
        self.table_scroll.set_opacity(1.);
    }

    pub fn say(&self, text: &str) {
        self.status.set_label(text);
    }

    /// Said first in the status line for a while, through the refreshes meanwhile (what an action did).
    pub fn set_note(&self, text: &str) {
        *self.note.borrow_mut() = Some((text.to_owned(), Instant::now() + Duration::from_secs(30)));
        if self.table.borrow().is_some() {
            self.update_status();
        } else {
            self.say(text);
        }
    }

    pub fn update_status(&self) {
        let table = self.table.borrow();
        let Some(t) = table.as_ref() else { return };
        let note = self.note.borrow();
        let fresh = note.as_ref().filter(|(_, until)| *until > Instant::now()).map(|(n, _)| n.as_str());
        let counted = self.hooks.counted.borrow().clone();
        let (shown, total) = (t.selection.n_items() as usize, t.store.n_items() as usize);
        let count = resources::status(None, shown, total, &t.what, "");
        let count = counted.map_or(count.clone(), |c| c(count));
        self.say(&[fresh.unwrap_or(""), &count, &self.extra.borrow()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "));
    }

    /// The page can't be read: why, instead of the table, and its title in the status line.
    pub fn show_error(&self, context: &str, title: &str, why: &str, fix: &str, said: &str) {
        self.read();
        self.error_title.set_label(title);
        self.error_why.set_label(why);
        self.error_why.set_visible(!why.is_empty());
        self.error_fix.set_label(fix);
        self.error_fix_row.set_visible(!fix.is_empty());
        self.error_said.set_label(said);
        self.error_more.set_visible(!said.is_empty() && said.trim() != why);
        self.table_stack.set_visible_child_name("error");
        self.say(&format!("{context}: {title}"));
    }

    /// Its tool isn't on the host: what's missing and how it's installed, in the table's place.
    pub fn show_missing(&self, dep: &Dep, feature: &str) {
        self.read();
        if let Some(t) = self.table.borrow().as_ref() {
            t.store.remove_all();
        }
        while let Some(c) = self.missing_holder.first_child() {
            self.missing_holder.remove(&c);
        }
        self.missing_holder.append(&crate::settings::telemetry::missing(dep, feature));
        self.table_stack.set_visible_child_name("missing");
        self.say("");
    }

    /// Another host: nothing of the last one's kept.
    pub fn forget(&self) {
        self.clear();
        self.dock.close_all();
        self.hide_details();
        if let Some(t) = self.table.borrow().as_ref() {
            t.store.remove_all();
        }
        self.table_stack.set_visible_child_name("table");
    }

    // ---- the table

    /// The rows read for a page (what: what it lists, for the count): its table built anew if its columns changed;
    /// the row selected kept selected.
    /// Whether the object asked to be picked (pick_when_read) wasn't among them.
    pub fn show_rows(self: &Rc<Self>, page: &str, what: &str, columns: Vec<Column>, rows: Vec<Row>, saved: Option<&BTreeMap<String, Vec<String>>>) -> bool {
        self.read();
        self.table_stack.set_visible_child_name("table");
        let rebuild = self.table.borrow().as_ref().is_none_or(|t| t.page != page || t.columns != columns);
        if rebuild {
            self.build_table(page, what, columns, saved);
        }
        let pending = self.pending.borrow_mut().take();
        let asked = pending.is_some();
        let picked = pending.or_else(|| self.selected_id());
        let mut found = false;
        let table = self.table.borrow();
        let Some(t) = table.as_ref() else { return false };
        let items: Vec<glib::Object> = rows.into_iter().map(|r| glib::BoxedAnyObject::new(Rc::new(r)).upcast()).collect();
        t.store.splice(0, t.store.n_items(), &items);
        if let Some(id) = picked {
            for i in 0..t.selection.n_items() {
                if row_at(&t.selection, i).is_some_and(|r| r.id == id) {
                    t.selection.set_selected(i);
                    if asked && let Some(view) = self.view.borrow().as_ref() {
                        view.scroll_to(i, None, gtk::ListScrollFlags::NONE, None);
                    }
                    found = true;
                    break;
                }
            }
        }
        drop(table);
        self.update_funnels();
        self.update_status();
        asked && !found
    }

    fn build_table(self: &Rc<Self>, page: &str, what: &str, columns: Vec<Column>, saved: Option<&BTreeMap<String, Vec<String>>>) {
        *self.filters.borrow_mut() = Filters::new(columns.clone(), saved);
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let weak = Rc::downgrade(self);
        let filter = gtk::CustomFilter::new(move |obj| {
            let Some(f) = weak.upgrade() else { return true };
            let Some(row) = row_of(obj) else { return true };
            let own = f.hooks.keeps.borrow().clone();
            row.shows(&f.query()) && f.filters.borrow().keeps(&row, None) && own.is_none_or(|k| k(&row))
        });
        let view = gtk::ColumnView::builder().show_row_separators(false).show_column_separators(false).css_classes(["data-table", "kube-table"]).build();
        let made: Vec<gtk::ColumnViewColumn> = columns.iter().enumerate().map(|(i, c)| self.column(i, c)).collect();
        for c in &made {
            view.append_column(c);
        }
        let buttons = self.hooks.buttons.borrow().clone();
        if let Some(buttons) = buttons {
            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(|_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                item.set_child(Some(&gtk::Box::builder().spacing(2).halign(gtk::Align::End).build()));
            });
            factory.connect_bind(move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                let (Some(cell), Some(row)) = (item.child().and_downcast::<gtk::Box>(), item.item().as_ref().and_then(row_of)) else { return };
                while let Some(c) = cell.first_child() {
                    cell.remove(&c);
                }
                buttons(&cell, &row);
            });
            view.append_column(&gtk::ColumnViewColumn::builder().title("").factory(&factory).resizable(false).build());
        }
        let sorted = gtk::SortListModel::new(Some(gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()))), view.sorter());
        let selection = gtk::SingleSelection::builder().model(&sorted).autoselect(false).can_unselect(true).build();
        selection.set_selected(gtk::INVALID_LIST_POSITION);
        let weak = Rc::downgrade(self);
        selection.connect_selected_item_notify(move |sel| {
            let (Some(f), Some(row)) = (weak.upgrade(), sel.selected_item().as_ref().and_then(row_of)) else { return };
            f.show_details(&row.name);
            let hook = f.hooks.select.borrow().clone();
            if let Some(hook) = hook {
                hook(row.id.clone());
            }
        });
        view.set_model(Some(&selection));
        let weak = Rc::downgrade(self);
        view.connect_activate(move |_, i| {
            let Some(f) = weak.upgrade() else { return };
            let id = f.table.borrow().as_ref().and_then(|t| row_at(&t.selection, i)).map(|r| r.id.clone());
            let hook = f.hooks.activate.borrow().clone();
            if let (Some(id), Some(hook)) = (id, hook) {
                hook(id);
            }
        });
        *self.made.borrow_mut() = columns.iter().map(|c| c.title.clone()).zip(made.iter().cloned()).collect();
        *self.view.borrow_mut() = Some(view.clone());
        if let Some(first) = columns.iter().position(|c| c.kind.as_deref() == Some("name")).or((!made.is_empty()).then_some(0)) {
            view.sort_by_column(Some(&made[first]), gtk::SortType::Ascending);
        }
        self.table_scroll.set_child(Some(&view));
        let funnels = self.funnels(&view, &columns);
        *self.table.borrow_mut() = Some(Table { page: page.to_owned(), what: what.to_owned(), columns, store, filter, selection, funnels });
    }

    fn column(self: &Rc<Self>, i: usize, col: &Column) -> gtk::ColumnViewColumn {
        match col.kind.as_deref() {
            Some("namespace" | "owner") => return self.link_column(i, col),
            Some("containers") => return self.squares_column(i, col),
            _ => {}
        }
        let factory = gtk::SignalListItemFactory::new();
        let kind = col.kind.clone();
        let widest = resources::widest(kind.as_deref(), self.docker);
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            item.set_child(Some(&gtk::Label::builder().xalign(0.).ellipsize(pango::EllipsizeMode::End).max_width_chars(widest).build()));
        });
        let tipped = kind.clone();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            let (Some(label), Some(row)) = (item.child().and_downcast::<gtk::Label>(), item.item().as_ref().and_then(row_of)) else { return };
            label.set_label(row.text(i));
            label.set_tooltip_text(row.tip(i, tipped.as_deref()).as_deref());
            for t in ["ok", "warn", "bad"] {
                label.remove_css_class(&format!("kube-{t}"));
            }
            if let Some(tone) = row.tone(i) {
                label.add_css_class(&format!("kube-{tone}"));
            }
        });
        let title = col.title.as_str();
        let c = gtk::ColumnViewColumn::builder()
            .title(title)
            .factory(&factory)
            .resizable(true)
            .expand(kind.as_deref() == Some("name") || title == "Message" || title == "Rules")
            .build();
        let fixed = match kind.as_deref() {
            Some("name") => crate::widgets::px("kube.name-width"),
            Some("namespace") => crate::widgets::px("kube.namespace-width"),
            _ => match title {
                "Message" => 420,
                "Rules" => 320,
                "Involved Object" => 260,
                _ => 0,
            },
        };
        if fixed > 0 {
            c.set_fixed_width(fixed);
        }
        c.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| {
            match (row_of(a), row_of(b)) {
                (Some(a), Some(b)) => resources::order(a.key(i), b.key(i)).into(),
                _ => gtk::Ordering::Equal,
            }
        })));
        c
    }

    /// A namespace (a link: only its objects) or an owner (a link: it, or what controls it in turn).
    fn link_column(self: &Rc<Self>, i: usize, col: &Column) -> gtk::ColumnViewColumn {
        let factory = gtk::SignalListItemFactory::new();
        let owner = col.kind.as_deref() == Some("owner");
        let weak = Rc::downgrade(self);
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            let label = gtk::Label::builder().xalign(0.).ellipsize(pango::EllipsizeMode::End).build();
            let button = gtk::Button::builder().halign(gtk::Align::Start).child(&label).css_classes(["flat", "kube-link"]).build();
            let weak = weak.clone();
            button.connect_clicked(move |b| {
                let Some(f) = weak.upgrade() else { return };
                // SAFETY: "target" is only set by bind below, always a String.
                let Some(target) = (unsafe { b.data::<String>("target").map(|t| t.as_ref().clone()) }) else { return };
                let hook = if owner { f.hooks.owner.borrow().clone() } else { f.hooks.namespace.borrow().clone() };
                if let Some(hook) = hook {
                    hook(target);
                }
            });
            item.set_child(Some(&button));
        });
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            let (Some(button), Some(row)) = (item.child().and_downcast::<gtk::Button>(), item.item().as_ref().and_then(row_of)) else { return };
            let text = row.text(i).to_owned();
            if let Some(label) = button.child().and_downcast::<gtk::Label>() {
                label.set_label(&text);
            }
            button.set_sensitive(!text.is_empty());
            button.set_tooltip_text((!owner && !text.is_empty()).then(|| say("kube.only_namespace", &[("namespace", text.as_str().into())])).as_deref());
            // SAFETY: "target" is read back only as a String, by the click above.
            unsafe { button.set_data("target", if owner { row.id.clone() } else { text }) };
        });
        let c = gtk::ColumnViewColumn::builder().title(col.title.as_str()).factory(&factory).resizable(true).build();
        if !owner {
            c.set_fixed_width(crate::widgets::px("kube.namespace-width"));
        }
        c.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| match (row_of(a), row_of(b)) {
            (Some(a), Some(b)) => resources::order(a.key(i), b.key(i)).into(),
            _ => gtk::Ordering::Equal,
        })));
        c
    }

    /// A pod's containers, a small square each, as Freelens draws them (KubeSquares): solid green, running and ready;
    /// orange, getting ready; green ringed with orange, restarted lately; red, crashed or failed; grey, done. Its
    /// tooltip names each and its state.
    fn squares_column(self: &Rc<Self>, i: usize, col: &Column) -> gtk::ColumnViewColumn {
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            item.set_child(Some(&gtk::DrawingArea::builder().halign(gtk::Align::Start).valign(gtk::Align::Center).build()));
        });
        let weak = Rc::downgrade(self);
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            let (Some(area), Some(row), Some(f)) = (item.child().and_downcast::<gtk::DrawingArea>(), item.item().as_ref().and_then(row_of), weak.upgrade()) else { return };
            let squares = f.hooks.squares.borrow().clone().map(|s| s(&row.id)).unwrap_or_default();
            draw_squares(&area, squares);
        });
        let c = gtk::ColumnViewColumn::builder().title(col.title.as_str()).factory(&factory).resizable(true).build();
        c.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| match (row_of(a), row_of(b)) {
            (Some(a), Some(b)) => resources::order(a.key(i), b.key(i)).into(),
            _ => gtk::Ordering::Equal,
        })));
        c
    }

    /// A funnel at the end of each column's heading: seen while the heading's hovered and kept while it filters (CSS);
    /// shown only on columns that offer a filter. Its list: the column's values, a click picks one, Shift, Ctrl or ⌘
    /// adds one; none picked, all shown.
    fn funnels(self: &Rc<Self>, view: &gtk::ColumnView, columns: &[Column]) -> Vec<(usize, gtk::MenuButton)> {
        let mut out = Vec::new();
        let Some(header) = view.first_child().filter(|h| h.css_name() == "header") else { return out };
        let mut title = header.first_child();
        for (i, column) in columns.iter().enumerate() {
            let Some(t) = title else { break };
            title = t.next_sibling();
            let Some(holder) = t.first_child().and_downcast::<gtk::Box>() else { continue };
            let pop = crate::host_list::popover();
            let button = gtk::MenuButton::builder()
                .icon_name("baude-filter-symbolic")
                .popover(&pop)
                .visible(false)
                .valign(gtk::Align::Center)
                .tooltip_text(say("kube.filter_column", &[("column", column.title.as_str().into())]))
                .css_classes(["flat", "kube-col-filter"])
                .build();
            // (the heading's own click sorts on release and its drag moves the column: the funnel's press is taken
            // on the way down, before either sees it)
            let press = gtk::GestureClick::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
            let b = button.clone();
            press.connect_pressed(move |g, _, _, _| {
                g.set_state(gtk::EventSequenceState::Claimed);
                b.popup();
            });
            button.add_controller(press);
            let weak = Rc::downgrade(self);
            let b = button.clone();
            pop.connect_show(move |pop| {
                if let Some(f) = weak.upgrade() {
                    f.fill_funnel(i, pop);
                }
                b.add_css_class("kube-col-open");
            });
            let b = button.clone();
            pop.connect_closed(move |_| b.remove_css_class("kube-col-open"));
            holder.append(&gtk::Box::builder().hexpand(true).build());
            holder.append(&button);
            out.push((i, button));
        }
        out
    }

    fn rows(&self) -> Vec<Rc<Row>> {
        let table = self.table.borrow();
        let Some(t) = table.as_ref() else { return Vec::new() };
        (0..t.store.n_items()).filter_map(|n| t.store.item(n).as_ref().and_then(row_of)).collect()
    }

    fn update_funnels(&self) {
        let rows = self.rows();
        let refs: Vec<&Row> = rows.iter().map(|r| &**r).collect();
        let filters = self.filters.borrow();
        if let Some(t) = self.table.borrow().as_ref() {
            for (i, b) in &t.funnels {
                b.set_visible(filters.offers(*i, &refs));
                if filters.filtering(*i) {
                    b.add_css_class("kube-col-filtering");
                } else {
                    b.remove_css_class("kube-col-filtering");
                }
            }
        }
    }

    fn fill_funnel(self: &Rc<Self>, i: usize, pop: &gtk::Popover) {
        let rows = self.rows();
        let refs: Vec<&Row> = rows.iter().map(|r| &**r).collect();
        let (values, picked) = {
            let filters = self.filters.borrow();
            let title = filters.columns.get(i).map(|c| c.title.clone()).unwrap_or_default();
            let picked: Vec<String> = filters.picked.get(&title).into_iter().flatten().cloned().collect();
            (filters.values(i, &refs, &self.query()), picked)
        };
        let items = values
            .iter()
            .map(|(v, n)| crate::host_list::Item { key: v.clone(), name: resources::value_label(v, *n), icon: String::new() })
            .collect();
        let weak = Rc::downgrade(self);
        let popover = pop.downgrade();
        let on_pick: Rc<dyn Fn(String, bool)> = Rc::new(move |value, additive| {
            let Some(f) = weak.upgrade() else { return };
            f.filters.borrow_mut().pick(i, &value, additive);
            let (page, saved) = {
                let table = f.table.borrow();
                (table.as_ref().map(|t| t.page.clone()).unwrap_or_default(), f.filters.borrow().saved())
            };
            let hook = f.hooks.filters.borrow().clone();
            if let Some(hook) = hook {
                hook((page, saved));
            }
            f.refilter();
            let Some(popover) = popover.upgrade() else { return };
            if additive {
                f.fill_funnel(i, &popover);
            } else {
                popover.popdown();
            }
        });
        pop.set_child(Some(&crate::host_list::list(items, &picked, &say("kube.filter", &[]), true, on_pick)));
    }

    fn query(&self) -> String {
        self.search.text().trim().to_lowercase()
    }

    pub fn refilter(&self) {
        if let Some(t) = self.table.borrow().as_ref() {
            t.filter.changed(gtk::FilterChange::Different);
        }
        self.update_funnels();
        self.update_status();
    }

    pub fn selected_id(&self) -> Option<String> {
        let table = self.table.borrow();
        let t = table.as_ref()?;
        t.selection.selected_item().as_ref().and_then(row_of).map(|r| r.id.clone())
    }

    /// The first row shown (scenes).
    pub fn first_id(&self) -> Option<String> {
        let table = self.table.borrow();
        row_at(&table.as_ref()?.selection, 0).map(|r| r.id.clone())
    }

    /// Column i's filter list opened (scenes).
    pub fn open_funnel(&self, i: usize) {
        if let Some(t) = self.table.borrow().as_ref()
            && let Some((_, b)) = t.funnels.iter().find(|(n, _)| *n == i)
        {
            b.popup();
        }
    }

    /// The first row shown, selected (scenes).
    pub fn select_first(&self) {
        if let Some(t) = self.table.borrow().as_ref() {
            t.selection.set_selected(0);
        }
    }

    /// The page the table's built for.
    pub fn table_page(&self) -> Option<String> {
        self.table.borrow().as_ref().map(|t| t.page.clone())
    }

    // ---- an object, beside the table

    pub fn show_details(&self, title: &str) {
        self.details_title.set_label(title);
        let was = self.details_box.is_visible();
        self.details_box.set_visible(true);
        let (pos, width) = (self.right.position(), self.right.width());
        if !was || pos < 200 || pos > width - 200 {
            // (the table keeps its share: its columns that matter stay in sight)
            let share = if self.docker { 0.62 } else { 0.65 };
            self.right.set_position(((f64::from(width) * share) as i32).max(320));
        }
    }

    pub fn hide_details(&self) {
        self.details_box.set_visible(false);
        let hook = self.hooks.hidden.borrow().clone();
        if let Some(hook) = hook {
            hook(());
        }
        if let Some(t) = self.table.borrow().as_ref() {
            t.selection.set_selected(gtk::INVALID_LIST_POSITION);
        }
    }

    pub fn details_shown(&self) -> bool {
        self.details_box.is_visible()
    }

    /// The bar (a view's scene shots).
    pub fn bar(&self) -> &gtk::Box {
        &self.bar
    }
}

/// The squares drawn, sized to them, their tooltip set.
fn draw_squares(area: &gtk::DrawingArea, squares: Vec<Square>) {
    let (size, gap) = (crate::widgets::px("kube.square"), crate::widgets::px("kube.square-gap"));
    let n = squares.len() as i32;
    area.set_content_width(n * size + (n - 1).max(0) * gap);
    area.set_content_height(size);
    let tip: Vec<String> = squares
        .iter()
        .map(|s| {
            let name = if s.init { say("kube.init_container", &[("name", s.name.as_str().into())]) } else { s.name.clone() };
            format!("{name}: {}", s.words)
        })
        .collect();
    area.set_tooltip_text((!tip.is_empty()).then(|| tip.join("\n")).as_deref());
    let looks: Vec<String> = squares.into_iter().map(|s| s.look).collect();
    area.set_draw_func(move |area, cr, _, h| {
        let rgb = |path: &str| crate::widgets::token_color(path).map(|[r, g, b, _]| (f64::from(r) / 255., f64::from(g) / 255., f64::from(b) / 255.));
        let fg = area.color();
        let (size, gap) = (f64::from(size), f64::from(gap));
        let y = (f64::from(h) - size) / 2.;
        for (i, look) in looks.iter().enumerate() {
            let x = i as f64 * (size + gap);
            let rounded = |cr: &gtk::cairo::Context, inset: f64| {
                let (x, y, s, r) = (x + inset, y + inset, size - 2. * inset, 2.);
                cr.new_sub_path();
                cr.arc(x + s - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.);
                cr.arc(x + s - r, y + s - r, r, 0., std::f64::consts::FRAC_PI_2);
                cr.arc(x + r, y + s - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
                cr.arc(x + r, y + r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
                cr.close_path();
            };
            let fill = match look.as_str() {
                "ok" | "restarted" => rgb("kube.ok"),
                "starting" => rgb("kube.starting"),
                "bad" => rgb("kube.bad"),
                _ => None,
            };
            match fill {
                Some((r, g, b)) => cr.set_source_rgb(r, g, b),
                None => cr.set_source_rgba(f64::from(fg.red()), f64::from(fg.green()), f64::from(fg.blue()), f64::from(fg.alpha()) * 0.35),
            }
            rounded(cr, 0.);
            let _ = cr.fill();
            if look == "restarted"
                && let Some((r, g, b)) = rgb("kube.starting")
            {
                // (ready, so green; ringed with orange: it fell over lately)
                cr.set_source_rgb(r, g, b);
                cr.set_line_width(1.);
                rounded(cr, 0.5);
                let _ = cr.stroke();
            }
        }
    });
    area.queue_draw();
}

/// A followed op (a log, a watch, the kubeconfig's contexts): its answers handed to on, here on the main loop, until
/// on says stop (false) or it ends (Err: why, as the app says it). Abort the handle to stop it (a tab closed).
pub fn follow<Q: client_core::wire::Message + Send + Sync + 'static>(
    client: Option<client_core::connection::Client>,
    request: Q,
    mut on: impl FnMut(Result<client_core::connection::Frame, String>) -> bool + 'static,
) -> tokio::task::AbortHandle {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        let Some(client) = client else {
            let _ = tx.send(Err(say("host_status.no_answer", &[])));
            return;
        };
        let mut replies = match client.stream(&request).await {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(Err(client_core::host_ask::conn_error(e)));
                return;
            }
        };
        loop {
            match replies.recv().await {
                Ok(frame) => {
                    if tx.send(Ok(frame)).is_err() {
                        return;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(client_core::host_ask::conn_error(e)));
                    return;
                }
            }
        }
    });
    let abort = task.abort_handle();
    let stop = abort.clone();
    glib::spawn_future_local(async move {
        while let Some(item) = rx.recv().await {
            let ended = item.is_err();
            if !on(item) || ended {
                stop.abort();
                return;
            }
        }
    });
    abort
}

fn row_of(obj: &impl IsA<glib::Object>) -> Option<Rc<Row>> {
    obj.dynamic_cast_ref::<glib::BoxedAnyObject>().and_then(|b| b.try_borrow::<Rc<Row>>().ok().map(|r| Rc::clone(&r)))
}

fn row_at(selection: &gtk::SingleSelection, i: u32) -> Option<Rc<Row>> {
    selection.item(i).as_ref().and_then(row_of)
}

/// Each pane owns its view and refresh timer independently of the menu overlay.
pub(crate) enum Pane {
    Docker(Rc<docker::DockerView>),
    Kubernetes(Rc<kube::KubeView>),
}

impl Pane {
    pub fn open(shell: &Rc<crate::app::Shell>, host: String, docker: bool) -> Self {
        if docker {
            let view = docker::DockerView::new(&shell_resources(shell), true);
            view.open(Some(host), None);
            Self::Docker(view)
        } else {
            let view = kube::KubeView::new(&shell_resources(shell), true);
            view.open(Some(host), None);
            Self::Kubernetes(view)
        }
    }

    pub fn frame(&self) -> &Frame {
        match self {
            Self::Docker(v) => &v.frame,
            Self::Kubernetes(v) => &v.frame,
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.frame().close();
    }
}
