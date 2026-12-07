//! The Kubernetes and Docker views (kubeview.ResourceView, KubeView, kubehome.KubeHome, dockerview.DockerView), over
//! the whole window as ☰ opens them: client-core's models (kube::Kube, docker::Docker, kubehome) drawn, their
//! requests sent to this machine's host and its replies given back. Nothing here decides what's shown.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use client_core::{
    copy::say,
    docker::Docker,
    kube::{self, Kube},
    kubehome::{self, Card, HomeState, Shares},
    resources::{Act, Ask, Confirm, ResourceView, RowButtons, Screen, SideRow, Step},
};
use gtk::{gdk, gio, glib, pango};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use serde_json::{Map, Value, json};

use crate::{
    app::{Shell, inside},
    widgets::*,
};

/// How long a request waits for the host's answer.
const WAIT: Duration = Duration::from_secs(60);
/// The list read again this often while it isn't watched (KUBE_REFRESH_S).
const REFRESH_S: u32 = 10;

pub enum Model {
    Kube(Kube),
    Docker(Docker),
}

impl Model {
    fn view(&self) -> &dyn ResourceView {
        match self {
            Model::Kube(k) => k,
            Model::Docker(d) => d,
        }
    }

    fn view_mut(&mut self) -> &mut dyn ResourceView {
        match self {
            Model::Kube(k) => k,
            Model::Docker(d) => d,
        }
    }
}

struct Fault {
    root: gtk::Box,
    title: gtk::Label,
    why: gtk::Label,
    fix_row: gtk::Box,
    fix: gtk::Label,
    said: gtk::Label,
    said_box: gtk::Expander,
}

pub struct ResourcePage {
    pub root: gtk::Box,
    shell: RefCell<Weak<Shell>>,
    model: RefCell<Model>,
    home_state: RefCell<HomeState>,
    host: RefCell<Option<String>>,
    started: Cell<bool>,
    syncing: Cell<bool>,
    watching: Cell<u64>,
    /// Bumped as the host changes: what was followed on the one before is let go.
    host_gen: Cell<u64>,
    host_label: gtk::Label,
    contexts: gtk::DropDown,
    context_names: RefCell<Vec<String>>,
    namespaces: Option<(gtk::MenuButton, gtk::Label, gtk::ListBox)>,
    search: gtk::SearchEntry,
    side: gtk::ListBox,
    side_keys: RefCell<Vec<Option<(String, bool)>>>,
    stack: gtk::Stack,
    view: gtk::ColumnView,
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    laid: RefCell<(String, Vec<String>)>,
    filters: RefCell<Vec<(usize, gtk::MenuButton, gtk::ListBox)>>,
    status: gtk::Label,
    details: gtk::Box,
    details_title: gtk::Label,
    details_text: gtk::TextView,
    yaml: Option<gtk::ToggleButton>,
    dock: gtk::Notebook,
    fault: Fault,
    missing: adw::StatusPage,
    empty: adw::StatusPage,
    home: gtk::Box,
}

impl ResourcePage {
    pub fn kube(settings: &Map<String, Value>) -> Rc<Self> {
        let page = Self::new(Model::Kube(Kube::new(settings)));
        page.root.set_widget_name("kube");
        page
    }

    pub fn docker(settings: &Map<String, Value>) -> Rc<Self> {
        let page = Self::new(Model::Docker(Docker::new(settings)));
        page.root.set_widget_name("docker");
        page
    }

    fn new(model: Model) -> Rc<Self> {
        let is_kube = matches!(model, Model::Kube(_));
        let title = model.view().title();
        let root = column(0);
        root.add_css_class("baude-frame");
        root.set_focusable(true);
        // the bar
        let bar = gtk::Box::builder().spacing(6).margin_start(12).margin_end(10).margin_top(6).margin_bottom(6).build();
        let heading = label(&title);
        heading.add_css_class("heading");
        bar.append(&heading);
        let host_label = gtk::Label::builder().xalign(0.).ellipsize(pango::EllipsizeMode::End).max_width_chars(24).build();
        host_label.add_css_class("dim-label");
        bar.append(&host_label);
        let contexts = gtk::DropDown::builder().model(&gtk::StringList::new(&[])).tooltip_text(model.view().context_tip()).build();
        bar.append(&contexts);
        let namespaces = is_kube.then(|| {
            let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["navigation-sidebar"]).build();
            let face = gtk::Label::new(Some(&say("kube.all_namespaces", &[])));
            let button = gtk::MenuButton::builder()
                .child(&face)
                .popover(&gtk::Popover::builder().child(&scrolled_list(&list)).build())
                .tooltip_text(say("kube.namespaces_tip", &[]))
                .build();
            bar.append(&button);
            (button, face, list)
        });
        let search = gtk::SearchEntry::builder()
            .placeholder_text(say("kube.filter", &[]))
            .width_chars(22)
            .tooltip_text(say("kube.filter_tip", &[]))
            .build();
        bar.append(&search);
        bar.append(&gtk::Box::builder().hexpand(true).build());
        let refresh = icon_button("view-refresh-symbolic", &say("common.read_again", &[]));
        bar.append(&refresh);
        let close = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(say("images.close", &[])).css_classes(["circular"]).build();
        let out = icon_button("window-new-symbolic", &say("common.move_out", &[]));
        bar.append(&out);
        bar.append(&close);
        root.append(&gtk::WindowHandle::builder().child(&bar).build());

        // the sidebar, the table (or Home, or why it can't be read) and its status line, what's selected beside it
        let side = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).css_classes(["navigation-sidebar", "kube-side"]).build();
        let side_scroll = gtk::ScrolledWindow::builder()
            .child(&side)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .width_request(px("kube.sidebar-width"))
            .build();
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::SingleSelection::builder().model(&store).autoselect(false).can_unselect(true).build();
        let view = gtk::ColumnView::builder().model(&selection).show_row_separators(false).show_column_separators(false).build();
        view.add_css_class("data-table");
        view.add_css_class("kube-table");
        let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        stack.add_named(&gtk::ScrolledWindow::builder().child(&view).vexpand(true).hexpand(true).build(), Some("table"));
        let fault = fault_page();
        stack.add_named(&fault.root, Some("error"));
        let missing = adw::StatusPage::builder().icon_name("dialog-information-symbolic").build();
        stack.add_named(&missing, Some("missing"));
        let empty = adw::StatusPage::builder().icon_name("baude-kube-symbolic").build();
        stack.add_named(&empty, Some("empty"));
        let reading = adw::StatusPage::builder().child(&gtk::Spinner::builder().spinning(true).width_request(32).height_request(32).build()).build();
        stack.add_named(&reading, Some("reading"));
        let removed = adw::StatusPage::builder().icon_name("dialog-information-symbolic").title(say("kube.removed", &[])).build();
        stack.add_named(&removed, Some("removed"));
        let home = column(0);
        margins(&home, 22, 18);
        stack.add_named(
            &gtk::ScrolledWindow::builder().child(&home).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).hexpand(true).build(),
            Some("home"),
        );
        let status = gtk::Label::builder().xalign(0.).ellipsize(pango::EllipsizeMode::End).css_classes(["kube-status-line"]).build();
        let table_box = column(0);
        table_box.append(&stack);
        table_box.append(&status);
        let details_text = gtk::TextView::builder().editable(false).monospace(true).wrap_mode(gtk::WrapMode::None).build();
        margins(&details_text, 10, 6);
        let head = gtk::Box::builder().spacing(6).margin_start(10).margin_end(6).margin_top(6).build();
        let details_title = gtk::Label::builder().xalign(0.).hexpand(true).ellipsize(pango::EllipsizeMode::Middle).css_classes(["heading"]).build();
        head.append(&details_title);
        let yaml = (!is_kube).then(|| {
            let toggle = gtk::ToggleButton::builder().label("YAML").css_classes(["flat"]).build();
            head.append(&toggle);
            toggle
        });
        let hide = icon_button("window-close-symbolic", &say("kube.hide", &[]));
        head.append(&hide);
        let details = column(0);
        details.set_visible(false);
        details.set_width_request(360);
        details.append(&head);
        details.append(&gtk::ScrolledWindow::builder().child(&details_text).vexpand(true).build());
        let right = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&table_box)
            .end_child(&details)
            .resize_start_child(true)
            .resize_end_child(false)
            .shrink_end_child(false)
            .build();
        let dock = gtk::Notebook::builder().scrollable(true).visible(false).height_request(200).build();
        let lower = gtk::Paned::builder()
            .orientation(gtk::Orientation::Vertical)
            .start_child(&inside(&right, true))
            .end_child(&dock)
            .resize_start_child(true)
            .resize_end_child(false)
            .shrink_end_child(false)
            .css_classes(["main-split"])
            .build();
        let body = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&side_scroll)
            .end_child(&lower)
            .resize_start_child(false)
            .shrink_start_child(false)
            .vexpand(true)
            .css_classes(["main-split"])
            .build();
        root.append(&body);

        let page = Rc::new(Self {
            root,
            shell: RefCell::new(Weak::new()),
            model: RefCell::new(model),
            home_state: RefCell::default(),
            host: RefCell::default(),
            started: Cell::new(false),
            syncing: Cell::new(false),
            watching: Cell::new(0),
            host_gen: Cell::new(0),
            host_label,
            contexts,
            context_names: RefCell::default(),
            namespaces,
            search,
            side,
            side_keys: RefCell::default(),
            stack,
            view,
            store,
            selection,
            laid: RefCell::default(),
            filters: RefCell::default(),
            status,
            details,
            details_title,
            details_text,
            yaml,
            dock,
            fault,
            missing,
            empty,
            home,
        });
        page.connect(&refresh, &close, &hide);
        let weak = Rc::downgrade(&page);
        out.connect_clicked(move |b| {
            if let Some(page) = weak.upgrade()
                && let Some(shell) = page.shell()
            {
                shell.move_out(page.root.upcast_ref(), &page.model.borrow().view().title());
                b.set_visible(false);
                let b = b.clone();
                page.root.connect_map(move |r| b.set_visible(r.root().and_downcast::<adw::ApplicationWindow>().is_some()));
            }
        });
        page
    }

    fn connect(self: &Rc<Self>, refresh: &gtk::Button, close: &gtk::Button, hide: &gtk::Button) {
        let weak = Rc::downgrade(self);
        let with = move |f: fn(&Rc<Self>)| {
            let weak = weak.clone();
            move || {
                if let Some(page) = weak.upgrade() {
                    f(&page)
                }
            }
        };
        let reload = with(|p| {
            let ask = p.model.borrow_mut().view_mut().reload();
            if let Some(ask) = ask {
                p.send(ask);
            }
        });
        refresh.connect_clicked(move |_| reload());
        let shut = with(|p| p.close());
        close.connect_clicked(move |_| shut());
        let hidden = with(|p| {
            p.model.borrow_mut().view_mut().hide_details();
            p.draw();
        });
        hide.connect_clicked(move |_| hidden());
        let searched = with(|p| {
            let text = p.search.text().to_string();
            p.model.borrow_mut().view_mut().table_mut().query = text;
            p.draw();
        });
        self.search.connect_search_changed(move |_| searched());
        let escape = with(|p| p.escape());
        self.search.connect_stop_search(move |entry| {
            if entry.text().is_empty() {
                escape()
            } else {
                entry.set_text("")
            }
        });
        let weak = Rc::downgrade(self);
        self.contexts.connect_selected_notify(move |dd| {
            let Some(page) = weak.upgrade() else { return };
            if page.syncing.get() {
                return;
            }
            let Some(name) = page.context_names.borrow().get(dd.selected() as usize).cloned() else { return };
            let (ask, change) = page.model.borrow_mut().view_mut().switch(&name);
            page.save(change);
            page.draw();
            page.send(ask);
        });
        let weak = Rc::downgrade(self);
        self.side.connect_row_activated(move |_, row| {
            let Some(page) = weak.upgrade() else { return };
            let Some(Some((key, head))) = page.side_keys.borrow().get(row.index() as usize).cloned() else { return };
            if head {
                let change = page.model.borrow_mut().view_mut().fold(&key);
                if let Some(change) = change {
                    page.save(change);
                }
                page.draw();
                return;
            }
            let ask = page.model.borrow_mut().view_mut().pick_page(&key);
            page.draw();
            if let Some(ask) = ask {
                page.send(ask);
            }
        });
        let weak = Rc::downgrade(self);
        self.selection.connect_selected_notify(move |sel| {
            let Some(page) = weak.upgrade() else { return };
            if page.syncing.get() {
                return;
            }
            let Some(item) = sel.selected_item().and_downcast::<glib::BoxedAnyObject>() else { return };
            let row = *item.borrow::<usize>();
            let ask = page.model.borrow_mut().view_mut().select(row);
            page.draw();
            if let Some(ask) = ask {
                page.send(ask);
            }
        });
        if let Some(yaml) = &self.yaml {
            let weak = Rc::downgrade(self);
            yaml.connect_toggled(move |t| {
                let Some(page) = weak.upgrade() else { return };
                if page.syncing.get() {
                    return;
                }
                let (change, ask) = match &mut *page.model.borrow_mut() {
                    Model::Docker(d) => d.set_yaml(t.is_active()),
                    Model::Kube(_) => return,
                };
                page.save(change);
                page.draw();
                if let Some(ask) = ask {
                    page.send(ask);
                }
            });
        }
        let keys = gtk::EventControllerKey::new();
        let escape = with(|p| p.escape());
        keys.connect_key_pressed(move |_, key, _, state| {
            if key == gdk::Key::Escape {
                escape();
                return glib::Propagation::Stop;
            }
            let _ = state;
            glib::Propagation::Proceed
        });
        self.root.add_controller(keys);
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(REFRESH_S, move || {
            let Some(page) = weak.upgrade() else { return glib::ControlFlow::Break };
            if page.root.is_mapped() && page.watching.get() == 0 {
                let ask = page.model.borrow_mut().view_mut().reload();
                if let Some(ask) = ask {
                    page.send(ask);
                }
            }
            glib::ControlFlow::Continue
        });
    }

    pub fn attach(&self, shell: &Rc<Shell>) {
        *self.shell.borrow_mut() = Rc::downgrade(shell);
    }

    fn shell(&self) -> Option<Rc<Shell>> {
        self.shell.borrow().upgrade()
    }

    fn settings(&self) -> Map<String, Value> {
        self.shell().map(|s| s.settings.current().0).unwrap_or_default()
    }

    fn save(&self, change: Map<String, Value>) {
        if let Some(shell) = self.shell()
            && let Err(error) = shell.settings.update(change)
        {
            eprintln!("baude: settings: {error}");
        }
    }

    /// The view opened: this machine's host's contexts read, the first time.
    pub fn open(self: &Rc<Self>) {
        self.root.grab_focus();
        let Some(shell) = self.shell() else { return };
        let host = shell.picked_host();
        if self.started.replace(true) {
            if *self.host.borrow() == host {
                self.draw();
                return;
            }
            // another host picked in the left pane: the view read from it, afresh
            let settings = self.settings();
            let fresh = match &*self.model.borrow() {
                Model::Kube(_) => Model::Kube(Kube::new(&settings)),
                Model::Docker(_) => Model::Docker(Docker::new(&settings)),
            };
            *self.model.borrow_mut() = fresh;
            self.watching.set(0);
            self.host_gen.set(self.host_gen.get() + 1);
            *self.laid.borrow_mut() = Default::default();
        }
        self.host_label.set_text(&host.as_deref().map(|h| shell.host_name(h)).unwrap_or_default());
        *self.host.borrow_mut() = host.clone();
        let ask = self.model.borrow_mut().view_mut().read_contexts(&shell.host_name(host.as_deref().unwrap_or_default()));
        self.draw();
        self.send(ask);
        if matches!(&*self.model.borrow(), Model::Kube(_)) {
            self.follow(Kube::contexts_follow(), Follow::Contexts);
        }
    }

    fn close(&self) {
        if let Some(shell) = self.shell() {
            shell.close_view(self.root.upcast_ref());
        }
    }

    /// Esc: the dock's tab picked closed, else what's beside the table, else the view.
    fn escape(self: &Rc<Self>) {
        if let Some(n) = self.dock.current_page() {
            self.dock.remove_page(Some(n));
            self.dock.set_visible(self.dock.n_pages() > 0);
            return;
        }
        if self.model.borrow().view().details().is_some() {
            self.model.borrow_mut().view_mut().hide_details();
            self.draw();
            return;
        }
        self.close();
    }

    fn client(&self) -> Option<client_core::connection::Client> {
        let shell = self.shell()?;
        let host = self.host.borrow().clone()?;
        shell.network.client(&host)
    }

    /// A request sent; its answer given to the model, the view drawn, and the next request sent.
    fn send(self: &Rc<Self>, ask: Ask) {
        let Some(client) = self.client() else {
            let reply = json!({"error": say("kube.no_host", &[])});
            let settings = self.settings();
            self.model.borrow_mut().view_mut().answer(&ask, &reply, &settings);
            self.draw();
            return;
        };
        let request = ask.request.clone();
        let task = tokio::spawn(async move { client.ask(request, WAIT).await });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = match task.await {
                Ok(Ok(reply)) => reply,
                Ok(Err(error)) => json!({"error": error.to_string()}),
                Err(error) => json!({"error": error.to_string()}),
            };
            let Some(page) = weak.upgrade() else { return };
            let settings = page.settings();
            let next = page.model.borrow_mut().view_mut().answer(&ask, &reply, &settings);
            if ask.step == Step::List {
                page.watch();
            }
            page.draw();
            if let Some(next) = next {
                page.send(next);
            }
        });
    }

    /// The page's objects watched (kube_follow watch) once listed: the table kept as they change.
    fn watch(self: &Rc<Self>) {
        let request = match &*self.model.borrow() {
            Model::Kube(k) => k.watch_request(),
            Model::Docker(_) => None,
        };
        if let Some(request) = request {
            self.follow(request, Follow::Watch);
        }
    }

    /// A request answered again and again (kube_follow, docker_follow) until it ends or another takes its place.
    fn follow(self: &Rc<Self>, request: Value, what: Follow) {
        let Some(client) = self.client() else { return };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
        tokio::spawn(async move {
            let Ok(mut replies) = client.request(request).await else { return };
            while let Ok(reply) = replies.recv().await {
                let end = reply["op"].as_str().is_some_and(|op| op.ends_with("_end") || op == "error");
                if tx.send(reply).is_err() || end {
                    break;
                }
            }
        });
        let token = match what {
            Follow::Watch => {
                let token = self.watching.get().wrapping_add(1).max(1);
                self.watching.set(token);
                token
            }
            _ => 0,
        };
        let weak = Rc::downgrade(self);
        let host_gen = self.host_gen.get();
        glib::spawn_future_local(async move {
            while let Some(reply) = rx.recv().await {
                let Some(page) = weak.upgrade() else { return };
                if page.host_gen.get() != host_gen {
                    return;
                }
                match &what {
                    Follow::Watch if page.watching.get() != token => return,
                    Follow::Log(view) if view.root().is_none() => return,
                    _ => {}
                }
                match (&what, reply["op"].as_str().unwrap_or_default()) {
                    (Follow::Contexts, "kube_contexts") => {
                        if let Model::Kube(k) = &mut *page.model.borrow_mut() {
                            k.contexts_changed(&reply);
                        }
                        page.draw();
                    }
                    (Follow::Watch, "kube_rows") => {
                        if let Model::Kube(k) = &mut *page.model.borrow_mut() {
                            k.watched(&reply);
                        }
                        page.draw();
                    }
                    (Follow::Log(view), "kube_text" | "docker_text") => {
                        let buffer = view.buffer();
                        buffer.insert(&mut buffer.end_iter(), reply["text"].as_str().unwrap_or_default());
                        view.scroll_to_iter(&mut buffer.end_iter(), 0., false, 0., 1.);
                    }
                    (Follow::Log(view), _) => {
                        if let Some(said) = reply["said"].as_str().or(reply["error"].as_str()).filter(|s| !s.is_empty()) {
                            let buffer = view.buffer();
                            buffer.insert(&mut buffer.end_iter(), &format!("\n{said}\n"));
                        }
                    }
                    _ => {}
                }
            }
            if let (Some(page), Follow::Watch) = (weak.upgrade(), &what)
                && page.watching.get() == token
            {
                page.watching.set(0);
            }
        });
    }

    /// The view as the model has it now.
    pub fn draw(self: &Rc<Self>) {
        self.syncing.set(true);
        self.draw_bar();
        self.draw_side();
        let screen = self.model.borrow().view().screen();
        match &screen {
            Screen::Reading => self.stack.set_visible_child_name("reading"),
            Screen::Table => {
                self.draw_table();
                self.stack.set_visible_child_name("table");
            }
            Screen::Home => {
                self.draw_home();
                self.stack.set_visible_child_name("home");
            }
            Screen::Fault(f) => {
                self.fault.title.set_text(&f.title);
                self.fault.why.set_text(&f.why);
                self.fault.fix_row.set_visible(f.fix.is_some());
                self.fault.fix.set_text(f.fix.as_deref().unwrap_or_default());
                self.fault.said.set_text(&f.said);
                self.fault.said_box.set_visible(!f.said.is_empty());
                self.stack.set_visible_child_name("error");
            }
            Screen::Removed => self.stack.set_visible_child_name("removed"),
            Screen::Missing(dep) => {
                self.missing.set_title(dep["title"].as_str().or(dep["name"].as_str()).unwrap_or_default());
                self.missing.set_description(dep["why"].as_str().or(dep["install"].as_str()));
                self.stack.set_visible_child_name("missing");
            }
            Screen::Empty(said) => {
                self.empty.set_title(said);
                self.stack.set_visible_child_name("empty");
            }
        }
        self.status.set_text(&self.model.borrow().view().status());
        self.draw_details();
        self.syncing.set(false);
    }

    fn draw_bar(self: &Rc<Self>) {
        let (names, current) = self.model.borrow().view().contexts();
        if *self.context_names.borrow() != names {
            self.contexts.set_model(Some(&gtk::StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>())));
            *self.context_names.borrow_mut() = names.clone();
        }
        self.contexts.set_visible(!names.is_empty());
        if let Some(i) = current.and_then(|c| names.iter().position(|n| *n == c)) {
            self.contexts.set_selected(i as u32);
        }
        if let (Some((button, face, list)), Model::Kube(k)) = (&self.namespaces, &*self.model.borrow()) {
            face.set_text(&k.ns_summary());
            button.set_tooltip_text(Some(&k.ns_tip()));
            button.set_visible(k.context.is_some());
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let (all, checks) = k.ns_checks();
            for check in checks {
                let row = gtk::ListBoxRow::builder().child(&label(&check.name)).build();
                if check.on && !all {
                    row.add_css_class("picked");
                }
                let name = check.name.clone();
                let weak = Rc::downgrade(self);
                let click = gtk::GestureClick::new();
                click.connect_released(move |g, _, _, _| {
                    let Some(page) = weak.upgrade() else { return };
                    let add = g.current_event_state().intersects(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
                    let ask = match &mut *page.model.borrow_mut() {
                        Model::Kube(k) => k.ns_pick(&name, add),
                        Model::Docker(_) => None,
                    };
                    page.draw();
                    if let Some(ask) = ask {
                        page.send(ask);
                    }
                });
                row.add_controller(click);
                list.append(&row);
            }
        }
    }

    fn draw_side(self: &Rc<Self>) {
        let rows = self.model.borrow().view().side_rows();
        let keys: Vec<Option<(String, bool)>> = rows
            .iter()
            .map(|r| match r {
                SideRow::Head { title, folded: Some(_), .. } => Some((title.clone(), true)),
                SideRow::Head { .. } => None,
                SideRow::Page { key, .. } => Some((key.clone(), false)),
            })
            .collect();
        let laid = format!("{rows:?}");
        if self.side.widget_name() == laid.as_str() {
            return;
        }
        self.side.set_widget_name(&laid);
        while let Some(child) = self.side.first_child() {
            self.side.remove(&child);
        }
        let mut picked = None;
        for (i, r) in rows.iter().enumerate() {
            let line = gtk::Box::builder().spacing(8).build();
            let row = gtk::ListBoxRow::builder().child(&line).build();
            match r {
                SideRow::Head { title, icon, folded } => {
                    if !icon.is_empty() {
                        line.append(&gtk::Image::from_icon_name(icon));
                    }
                    let l = label(title);
                    l.add_css_class("kube-side-head");
                    l.set_hexpand(true);
                    line.append(&l);
                    if let Some(folded) = folded {
                        line.append(&gtk::Image::from_icon_name(if *folded { "pan-end-symbolic" } else { "pan-down-symbolic" }));
                    }
                    row.add_css_class("kube-side-head-row");
                    row.set_selectable(false);
                    row.set_activatable(folded.is_some());
                }
                SideRow::Page { title, nested, icon, enabled, tip, selected, .. } => {
                    if let Some(icon) = icon {
                        line.append(&gtk::Image::from_icon_name(icon));
                    }
                    line.append(&label(title));
                    if *nested {
                        line.set_margin_start(26);
                    }
                    row.set_sensitive(*enabled);
                    row.set_tooltip_text(tip.as_deref());
                    if *selected {
                        picked = Some(i);
                    }
                }
            }
            self.side.append(&row);
        }
        *self.side_keys.borrow_mut() = keys;
        self.side.select_row(picked.and_then(|i| self.side.row_at_index(i as i32)).as_ref());
    }

    fn draw_table(self: &Rc<Self>) {
        let (key, titles, shown, selected) = {
            let model = self.model.borrow();
            let view = model.view();
            let key = match &*model {
                Model::Kube(k) => k.page().key(),
                Model::Docker(d) => d.page().key,
            };
            (key, view.table().columns.iter().map(|c| c.title.clone()).collect::<Vec<_>>(), view.shown(), view.selected_row())
        };
        if *self.laid.borrow() != (key.clone(), titles.clone()) {
            self.lay_columns();
            *self.laid.borrow_mut() = (key, titles);
        }
        {
            let model = self.model.borrow();
            let view = model.view();
            let columns = self.view.columns();
            for i in 0..view.table().columns.len() {
                if let Some(c) = columns.item(i as u32).and_downcast::<gtk::ColumnViewColumn>() {
                    c.set_visible(view.column_shown(i));
                }
            }
        }
        let items: Vec<glib::BoxedAnyObject> = shown.iter().map(|&i| glib::BoxedAnyObject::new(i)).collect();
        self.store.splice(0, self.store.n_items(), &items);
        let at = selected.and_then(|s| shown.iter().position(|&i| i == s)).map_or(gtk::INVALID_LIST_POSITION, |p| p as u32);
        self.selection.set_selected(at);
        self.draw_filters();
    }

    /// The table's columns built for the page's: a cell each as its kind draws it, then the row's buttons.
    fn lay_columns(self: &Rc<Self>) {
        let columns = self.view.columns();
        while let Some(c) = columns.item(0).and_downcast::<gtk::ColumnViewColumn>() {
            self.view.remove_column(&c);
        }
        let (cols, name_w, ns_w) = {
            let model = self.model.borrow();
            (model.view().table().columns.clone(), px("kube.name-width") as f32, px("kube.namespace-width") as f32)
        };
        for (i, col) in cols.iter().enumerate() {
            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(|_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().unwrap();
                item.set_child(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
            });
            let weak = Rc::downgrade(self);
            factory.connect_bind(move |_, item| {
                let Some(page) = weak.upgrade() else { return };
                let item = item.downcast_ref::<gtk::ListItem>().unwrap();
                let (Some(cell), Some(row)) = (
                    item.child().and_downcast::<gtk::Box>(),
                    item.item().and_downcast::<glib::BoxedAnyObject>(),
                ) else {
                    return;
                };
                while let Some(child) = cell.first_child() {
                    cell.remove(&child);
                }
                cell.append(&page.cell(*row.borrow::<usize>(), i));
            });
            let c = gtk::ColumnViewColumn::builder().title(&col.title).factory(&factory).resizable(true).build();
            c.set_expand(col.expands());
            if let Some(w) = col.fixed_width(name_w, ns_w) {
                c.set_fixed_width(w as i32);
            }
            // a click on the heading sorts by it (again: the other way), as client-core's Table sorts
            let sorter = gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal);
            c.set_sorter(Some(&sorter));
            self.view.append_column(&c);
        }
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            item.set_child(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
        });
        let weak = Rc::downgrade(self);
        factory.connect_bind(move |_, item| {
            let Some(page) = weak.upgrade() else { return };
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let (Some(cell), Some(row)) = (item.child().and_downcast::<gtk::Box>(), item.item().and_downcast::<glib::BoxedAnyObject>())
            else {
                return;
            };
            while let Some(child) = cell.first_child() {
                cell.remove(&child);
            }
            let row = *row.borrow::<usize>();
            let buttons = page.model.borrow().view().row_buttons(row);
            page.row_buttons(&cell, row, buttons);
        });
        self.view.append_column(&gtk::ColumnViewColumn::builder().title("").factory(&factory).build());
        if let Some(sorter) = self.view.sorter() {
            let sort = self.model.borrow().view().table().sort;
            if let Some((c, reversed)) = sort
                && let Some(column) = self.view.columns().item(c as u32).and_downcast::<gtk::ColumnViewColumn>()
            {
                self.view.sort_by_column(Some(&column), if reversed { gtk::SortType::Descending } else { gtk::SortType::Ascending });
            }
            let weak = Rc::downgrade(self);
            sorter.connect_changed(move |sorter, _| {
                let Some(page) = weak.upgrade() else { return };
                if page.syncing.get() {
                    return;
                }
                let Some(sorter) = sorter.downcast_ref::<gtk::ColumnViewSorter>() else { return };
                let column = sorter.primary_sort_column();
                let columns = page.view.columns();
                let at = (0..columns.n_items()).find(|&n| columns.item(n).and_downcast::<gtk::ColumnViewColumn>() == column);
                page.model.borrow_mut().view_mut().table_mut().sort =
                    at.map(|c| (c as usize, sorter.primary_sort_order() == gtk::SortType::Descending));
                page.draw();
            });
        }
        self.add_filters();
    }

    /// A cell as its column's kind draws it: a pod's containers a square each, a namespace a link, a status coloured.
    fn cell(self: &Rc<Self>, row: usize, column: usize) -> gtk::Widget {
        let model = self.model.borrow();
        let view = model.view();
        let table = view.table();
        let (Some(r), Some(col)) = (table.rows.get(row), table.columns.get(column)) else {
            return gtk::Label::new(None).upcast();
        };
        if col.kind.as_deref() == Some("containers") {
            let (looks, tip) = kube::squares(r);
            return self.squares(looks, tip).upcast();
        }
        let text = r.cell(column).to_owned();
        let tip = r.tip(column, col);
        if view.cell_link(column) && !text.is_empty() {
            let b = gtk::Button::builder()
                .child(&gtk::Label::builder().label(&text).xalign(0.).ellipsize(pango::EllipsizeMode::End).build())
                .halign(gtk::Align::Start)
                .tooltip_text(say("kube.only_namespace", &[("namespace", text.as_str().into())]))
                .css_classes(["flat", "kube-link"])
                .build();
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                let Some(page) = weak.upgrade() else { return };
                let ask = page.model.borrow_mut().view_mut().link(row, column);
                page.draw();
                if let Some(ask) = ask {
                    page.send(ask);
                }
            });
            return b.upcast();
        }
        let l = gtk::Label::builder().label(&text).xalign(0.).ellipsize(pango::EllipsizeMode::End).max_width_chars(col.chars() as i32).build();
        l.set_tooltip_text(tip.as_deref());
        if let Some(tone) = r.tone(column) {
            l.add_css_class(match tone {
                client_core::resources::Tone::Ok => "kube-ok",
                client_core::resources::Tone::Warn => "kube-warn",
                client_core::resources::Tone::Bad => "kube-bad",
            });
        }
        l.upcast()
    }

    /// A pod's containers, a small square each (KubeSquares).
    fn squares(&self, looks: Vec<String>, tip: String) -> gtk::DrawingArea {
        let (size, gap) = (px("kube.square") as f64, px("kube.square-gap") as f64);
        let n = looks.len() as f64;
        let area = gtk::DrawingArea::builder()
            .content_width((n * size + (n - 1.).max(0.) * gap) as i32)
            .content_height(size as i32)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Start)
            .build();
        area.set_tooltip_text((!tip.is_empty()).then_some(tip.as_str()));
        let colors: Vec<Option<gdk::RGBA>> = {
            let shell = self.shell();
            looks
                .iter()
                .map(|look| {
                    let name = match look.as_str() {
                        "ok" => "kube.ok",
                        "starting" | "restarted" => "kube.starting",
                        "bad" => "kube.bad",
                        _ => return None,
                    };
                    shell.as_ref().and_then(|s| s.token_color(name))
                })
                .collect()
        };
        let ok = self.shell().and_then(|s| s.token_color("kube.ok"));
        area.set_draw_func(move |area, cr, _w, h| {
            let y = ((h as f64 - size) / 2.).round();
            for (i, look) in looks.iter().enumerate() {
                let x = i as f64 * (size + gap);
                rounded(cr, x, y, size, size, 2.);
                let fg = area.color();
                let c = colors[i].unwrap_or(gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), fg.alpha() * 0.35));
                if look == "restarted" {
                    let fill = ok.unwrap_or(c);
                    cr.set_source_rgba(fill.red() as f64, fill.green() as f64, fill.blue() as f64, fill.alpha() as f64);
                    let _ = cr.fill_preserve();
                    cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64);
                    cr.set_line_width(2.);
                    cr.save().ok();
                    cr.clip();
                    rounded(cr, x, y, size, size, 2.);
                    let _ = cr.stroke();
                    cr.restore().ok();
                } else {
                    cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64);
                    let _ = cr.fill();
                }
            }
        });
        area
    }

    /// A row's buttons: its logs, then ⋮ with the rest (a shell needs a terminal, which this app hasn't: left out).
    fn row_buttons(self: &Rc<Self>, cell: &gtk::Box, row: usize, buttons: RowButtons) {
        let row_box = gtk::Box::builder().spacing(2).css_classes(["kube-row-btn"]).build();
        if buttons.logs {
            let b = icon_button("baude-logs-symbolic", &say("kube.logs", &[]));
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.act(row, "logs");
                }
            });
            row_box.append(&b);
        }
        if !buttons.menu.is_empty() {
            let list = column(0);
            let popover = gtk::Popover::builder().child(&list).has_arrow(false).build();
            popover.add_css_class("menu");
            for (action, label) in buttons.menu {
                let b = gtk::Button::builder().label(&label).css_classes(["flat"]).build();
                if let Some(child) = b.child().and_downcast::<gtk::Label>() {
                    child.set_xalign(0.);
                }
                let weak = Rc::downgrade(self);
                let pop = popover.clone();
                b.connect_clicked(move |_| {
                    pop.popdown();
                    if let Some(page) = weak.upgrade() {
                        page.act(row, &action);
                    }
                });
                list.append(&b);
            }
            let menu = gtk::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .popover(&popover)
                .css_classes(["flat"])
                .tooltip_text(say("common.more", &[]))
                .build();
            row_box.append(&menu);
        }
        cell.append(&row_box);
    }

    fn act(self: &Rc<Self>, row: usize, action: &str) {
        let act = self.model.borrow_mut().view_mut().act(row, action);
        match act {
            Act::Send(ask, note) => {
                self.model.borrow_mut().view_mut().table_mut().set_note(note);
                self.draw();
                self.send(ask);
            }
            Act::Confirm(confirm) => self.confirm(confirm),
            Act::Logs(title, request) => self.dock_log(&title, request),
            Act::Shell(..) | Act::Nothing => {}
        }
    }

    /// Delete, Remove: asked first (Adw.AlertDialog, as kubeview asks).
    fn confirm(self: &Rc<Self>, confirm: Confirm) {
        let dialog = adw::AlertDialog::new(Some(&confirm.heading), Some(&confirm.body));
        dialog.add_response("cancel", &say("common.cancel", &[]));
        dialog.add_response("go", &confirm.response);
        dialog.set_response_appearance("go", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            let Some(page) = weak.upgrade() else { return };
            if response != "go" {
                return;
            }
            let ask = page.model.borrow_mut().view_mut().confirmed(&confirm);
            page.model.borrow_mut().view_mut().table_mut().set_note(confirm.doing.clone());
            page.draw();
            page.send(ask);
        });
        if let Some(shell) = self.shell() {
            dialog.present(Some(&shell.window));
        }
    }

    /// A log followed in a tab of the dock under the table.
    fn dock_log(self: &Rc<Self>, title: &str, request: Value) {
        let text = gtk::TextView::builder().editable(false).monospace(true).build();
        margins(&text, 8, 4);
        let tab = gtk::Box::builder().spacing(4).css_classes(["kube-dock-tab"]).build();
        tab.append(&gtk::Label::new(Some(title)));
        let close = gtk::Button::builder().icon_name("window-close-symbolic").css_classes(["flat", "circular"]).build();
        tab.append(&close);
        let page = gtk::ScrolledWindow::builder().child(&text).vexpand(true).build();
        let n = self.dock.append_page(&page, Some(&tab));
        self.dock.set_current_page(Some(n));
        self.dock.set_visible(true);
        let dock = self.dock.clone();
        close.connect_clicked(move |_| {
            if let Some(n) = dock.page_num(&page) {
                dock.remove_page(Some(n));
            }
            dock.set_visible(dock.n_pages() > 0);
        });
        self.follow(request, Follow::Log(text));
    }

    /// The headings' funnels (kubeview.ColumnFilters): put into each heading's button, at its end.
    fn add_filters(self: &Rc<Self>) {
        self.filters.borrow_mut().clear();
        let Some(header) = self.view.first_child().filter(|h| h.css_name() == "header") else { return };
        let mut title = header.first_child();
        let n = self.model.borrow().view().table().columns.len();
        for i in 0..n {
            let Some(t) = title else { break };
            title = t.next_sibling();
            let Some(inner) = t.first_child().and_downcast::<gtk::Box>() else { continue };
            let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["navigation-sidebar"]).build();
            let name = self.model.borrow().view().table().columns[i].title.clone();
            let btn = gtk::MenuButton::builder()
                .icon_name("baude-filter-symbolic")
                .popover(&gtk::Popover::builder().child(&scrolled_list(&list)).build())
                .visible(false)
                .valign(gtk::Align::Center)
                .tooltip_text(say("kube.filter_column", &[("column", name.into())]))
                .css_classes(["flat", "kube-col-filter"])
                .build();
            let press = gtk::GestureClick::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
            let b = btn.clone();
            press.connect_pressed(move |g, _, _, _| {
                g.set_state(gtk::EventSequenceState::Claimed);
                b.popup();
            });
            btn.add_controller(press);
            inner.append(&gtk::Box::builder().hexpand(true).build());
            inner.append(&btn);
            self.filters.borrow_mut().push((i, btn, list));
        }
    }

    fn draw_filters(self: &Rc<Self>) {
        let model = self.model.borrow();
        let view = model.view();
        for (i, btn, list) in self.filters.borrow().iter() {
            let filtering = view.table().filtering(*i);
            btn.set_visible(filtering || view.table().filterable(*i));
            if filtering {
                btn.add_css_class("kube-col-filtering");
            } else {
                btn.remove_css_class("kube-col-filtering");
            }
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            for choice in view.choices(*i) {
                let l = label(&choice.label);
                if choice.dim {
                    l.add_css_class("dim-label");
                }
                let row = gtk::ListBoxRow::builder().child(&l).build();
                if filtering && choice.on {
                    row.add_css_class("picked");
                }
                let (weak, i, value) = (Rc::downgrade(self), *i, choice.value.clone());
                let click = gtk::GestureClick::new();
                click.connect_released(move |g, _, _, _| {
                    let Some(page) = weak.upgrade() else { return };
                    let add = g.current_event_state().intersects(
                        gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK,
                    );
                    let settings = page.settings();
                    let change = {
                        let mut model = page.model.borrow_mut();
                        let setting = model.view().hidden_setting();
                        model.view_mut().table_mut().pick_one(i, &value, add, &settings, setting)
                    };
                    page.save(change);
                    glib::idle_add_local_once(move || page.draw());
                });
                row.add_controller(click);
                list.append(&row);
            }
        }
    }

    fn draw_details(&self) {
        let model = self.model.borrow();
        let Some(d) = model.view().details() else {
            self.details.set_visible(false);
            return;
        };
        self.details.set_visible(true);
        self.details_title.set_text(&d.title);
        let text = d.text.as_deref().unwrap_or_default();
        if self.details_text.buffer().text(&self.details_text.buffer().start_iter(), &self.details_text.buffer().end_iter(), false) != text {
            self.details_text.buffer().set_text(text);
        }
        self.details_text.set_opacity(if d.text.is_some() { 1. } else { 0.5 });
        if let (Some(t), Model::Docker(docker)) = (&self.yaml, &*model) {
            t.set_active(docker.yaml);
        }
    }

    /// Kubernetes Home (kubehome.KubeHome): CPU and memory, each a card; the namespaces' (and nodes') shares.
    fn draw_home(self: &Rc<Self>) {
        let home = {
            let model = self.model.borrow();
            let Model::Kube(k) = &*model else { return };
            let Some(summary) = &k.summary else { return };
            kubehome::home(summary, &self.search.text(), &mut self.home_state.borrow_mut())
        };
        while let Some(child) = self.home.first_child() {
            self.home.remove(&child);
        }
        let cards = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .max_children_per_line(2)
            .min_children_per_line(1)
            .column_spacing(18)
            .row_spacing(18)
            .build();
        for card in [&home.cpu, &home.memory] {
            cards.append(&self.card(card));
        }
        self.home.append(&cards);
        let ns = self.shares(&home.namespaces, true, 0);
        self.home.append(&ns);
        if let Some(nodes) = &home.nodes {
            self.home.append(&self.shares(nodes, false, 1));
        }
    }

    fn card(&self, card: &Card) -> gtk::Box {
        let root = column(4);
        root.set_hexpand(true);
        root.add_css_class("kube-home-card");
        let head = gtk::Box::builder().spacing(8).margin_bottom(4).build();
        let title = label(&card.title);
        title.add_css_class("heading");
        title.set_hexpand(true);
        head.append(&title);
        let alloc = gtk::Label::builder().label(&card.allocatable).xalign(1.).tooltip_text(&card.allocatable_tip).css_classes(["dim-label"]).build();
        head.append(&alloc);
        root.append(&head);
        let grid = gtk::Grid::builder().column_spacing(10).row_spacing(7).build();
        for (i, bar) in card.bars.iter().enumerate() {
            let i = i as i32;
            grid.attach(&gtk::Label::builder().label(&bar.label).xalign(0.).tooltip_text(&bar.tip).build(), 0, i, 1, 1);
            if card.bars_shown {
                grid.attach(&kube_bar(bar), 1, i, 1, 1);
            } else {
                grid.attach(&gtk::Box::builder().hexpand(true).build(), 1, i, 1, 1);
            }
            grid.attach(&gtk::Label::builder().label(&bar.amount).xalign(1.).width_chars(9).css_classes(["numeric"]).build(), 2, i, 1, 1);
            grid.attach(&gtk::Label::builder().label(&bar.share).xalign(1.).width_chars(5).css_classes(["numeric", "dim-label"]).build(), 3, i, 1, 1);
        }
        root.append(&grid);
        if let Some(over) = &card.over {
            let l = label(over);
            l.add_css_class("kube-warn");
            l.set_margin_top(2);
            root.append(&l);
        }
        root.append(&self.spark(card));
        root
    }

    /// How the measure went (KubeSpark): used solid, requested dashed in the accent, allocatable and limits dashed.
    fn spark(&self, card: &Card) -> gtk::DrawingArea {
        let spark = card.spark.clone();
        let area = gtk::DrawingArea::builder().content_height(px("kube.spark-h").max(42)).hexpand(true).css_classes(["kube-spark"]).build();
        area.set_tooltip_text(Some(&spark.tip()));
        let accent = self.shell().and_then(|s| s.token_color("color.accent"));
        let (limits, alloc) = (card.limits, card.allocatable_value);
        let tips = spark.clone();
        area.set_has_tooltip(true);
        area.connect_query_tooltip(move |a, x, _, _, tooltip| {
            match tips.at(x as f64 / a.width().max(1) as f64, limits, alloc) {
                Some((_, text)) => tooltip.set_text(Some(&text)),
                None => tooltip.set_text(Some(&tips.tip())),
            }
            true
        });
        area.set_draw_func(move |a, cr, w, h| {
            if !spark.drawn() {
                return;
            }
            let (w, h) = (w as f64, h as f64);
            let y = |v: f64| h - 2. - (h - 4.) * v;
            let fg = a.parent().map_or(a.color(), |p| p.color());
            for (value, alpha, dash, width) in [(spark.allocatable, 0.6, [4., 3.], 1.2), (spark.limits, 0.45, [6., 3.], 1.5)] {
                if let Some(v) = value {
                    cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, alpha);
                    cr.set_line_width(width);
                    cr.set_dash(&dash, 0.);
                    cr.move_to(1., y(v));
                    cr.line_to(w - 1., y(v));
                    let _ = cr.stroke();
                }
            }
            let used = a.color();
            let acc = accent.unwrap_or(used);
            for (runs, c, dash) in [(&spark.used, used, &[][..]), (&spark.requested, acc, &[3., 3.][..])] {
                cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 0.9);
                cr.set_line_width(1.5);
                cr.set_dash(dash, 0.);
                for run in runs {
                    for (k, (x, v)) in run.iter().enumerate() {
                        if k == 0 {
                            cr.move_to(x * w, y(*v));
                        } else {
                            cr.line_to(x * w, y(*v));
                        }
                    }
                    let _ = cr.stroke();
                }
            }
        });
        area
    }

    /// A Home table (KubeShares): headings that sort, a namespace a link, numbers to the right.
    fn shares(self: &Rc<Self>, shares: &Shares, links: bool, which: usize) -> gtk::ScrolledWindow {
        let grid = gtk::Grid::builder().column_spacing(22).row_spacing(6).margin_top(18).css_classes(["kube-home-table"]).build();
        for (i, column) in shares.columns.iter().enumerate() {
            let head = gtk::Box::builder().spacing(2).halign(if i == 0 { gtk::Align::Start } else { gtk::Align::End }).build();
            head.append(&gtk::Label::new(Some(&column.title)));
            if let Some((c, most)) = shares.sort
                && c == i
            {
                head.append(&gtk::Image::builder().icon_name(if most { "pan-down-symbolic" } else { "pan-up-symbolic" }).pixel_size(10).build());
            }
            let b = gtk::Button::builder().child(&head).hexpand(i == 0).halign(gtk::Align::Fill).css_classes(["flat", "kube-home-head"]).build();
            let (weak, kind, sort) = (Rc::downgrade(self), column.kind.clone(), shares.sort);
            b.connect_clicked(move |_| {
                let Some(page) = weak.upgrade() else { return };
                {
                    let mut state = page.home_state.borrow_mut();
                    let next = kubehome::sort_by(sort, i, &kind);
                    if which == 0 {
                        state.namespaces_sort = Some(next);
                    } else {
                        state.nodes_sort = Some(next);
                    }
                }
                page.draw();
            });
            grid.attach(&b, i as i32, 0, 1, 1);
        }
        for (r, row) in shares.rows.iter().enumerate() {
            for (i, text) in row.cells.iter().enumerate() {
                let cell: gtk::Widget = if i == 0 && links && !row.other {
                    let b = gtk::Button::builder()
                        .child(&gtk::Label::builder().label(text).xalign(0.).ellipsize(pango::EllipsizeMode::End).build())
                        .halign(gtk::Align::Start)
                        .tooltip_text(say("kube.only_namespace", &[("namespace", text.as_str().into())]))
                        .css_classes(["flat", "kube-link"])
                        .build();
                    let (weak, ns) = (Rc::downgrade(self), row.name.clone());
                    b.connect_clicked(move |_| {
                        let Some(page) = weak.upgrade() else { return };
                        let ask = match &mut *page.model.borrow_mut() {
                            Model::Kube(k) => k.set_namespace(&ns),
                            Model::Docker(_) => None,
                        };
                        page.draw();
                        if let Some(ask) = ask {
                            page.send(ask);
                        }
                    });
                    b.upcast()
                } else {
                    let l = gtk::Label::builder().label(text).xalign(if i == 0 { 0. } else { 1. }).css_classes(["numeric"]).build();
                    if row.other && i == 0 {
                        l.add_css_class("dim-label");
                    }
                    l.upcast()
                };
                grid.attach(&cell, i as i32, r as i32 + 1, 1, 1);
            }
        }
        gtk::ScrolledWindow::builder().child(&grid).vscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).build()
    }
}

enum Follow {
    Contexts,
    Watch,
    Log(gtk::TextView),
}

fn scrolled_list(list: &gtk::ListBox) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .max_content_height(420)
        .build()
}

/// What's shown when the page can't be read (build_error): what went wrong, the fix to copy, Try Again, all it said.
fn fault_page() -> Fault {
    let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).valign(gtk::Align::Center).halign(gtk::Align::Center).build();
    root.add_css_class("kube-error");
    margins(&root, 24, 24);
    let icon = gtk::Image::builder().icon_name("dialog-warning-symbolic").pixel_size(48).css_classes(["dim-label"]).build();
    root.append(&icon);
    let title = gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).css_classes(["title-3"]).build();
    root.append(&title);
    let why = gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).max_width_chars(60).css_classes(["dim-label"]).build();
    root.append(&why);
    let fix = gtk::Label::builder().selectable(true).xalign(0.).hexpand(true).css_classes(["mono"]).build();
    let fix_row = gtk::Box::builder().spacing(4).css_classes(["kube-error-fix"]).build();
    fix_row.append(&fix);
    let copy = icon_button("edit-copy-symbolic", &say("common.copy", &[]));
    let f = fix.clone();
    copy.connect_clicked(move |b| b.clipboard().set_text(&f.text()));
    fix_row.append(&copy);
    root.append(&fix_row);
    let said = gtk::Label::builder().selectable(true).wrap(true).xalign(0.).css_classes(["mono"]).build();
    let said_box = gtk::Expander::builder().label(say("kube.what_it_said", &[])).child(&said).build();
    root.append(&said_box);
    Fault { root, title, why, fix_row, fix, said, said_box }
}

/// A measure's bar (KubeBar): filled to allocatable in its colour, any part past it orange, a tick at allocatable.
fn kube_bar(bar: &kubehome::Bar) -> gtk::Widget {
    let track = gtk::Overlay::builder().hexpand(true).valign(gtk::Align::Center).build();
    let base = gtk::Box::builder().css_classes(["kube-bar"]).hexpand(true).build();
    track.set_child(Some(&base));
    let fill = gtk::Box::builder().css_classes(["kube-fill", bar.tone]).halign(gtk::Align::Start).build();
    let over = gtk::Box::builder().css_classes(["kube-fill", "kube-over"]).halign(gtk::Align::Start).build();
    let tick = gtk::Box::builder().css_classes(["kube-tick"]).halign(gtk::Align::Start).width_request(2).build();
    if bar.over > 0. {
        fill.add_css_class("kube-joined");
    }
    for part in [&fill, &over, &tick] {
        track.add_overlay(part);
    }
    fill.set_visible(bar.fill > 0.);
    over.set_visible(bar.over > 0.);
    tick.set_visible(bar.tick.is_some());
    let (f, o, t) = (bar.fill, bar.over, bar.tick.unwrap_or(0.));
    track.connect_get_child_position(move |track, child| {
        let (w, h) = (track.width() as f64, track.height().max(10) as f64);
        let rect = |x: f64, y: f64, width: f64, height: f64| {
            Some(gdk::Rectangle::new(x.round() as i32, y as i32, width.round().max(1.) as i32, height as i32))
        };
        if child == fill.upcast_ref::<gtk::Widget>() {
            rect(0., 0., f * w, h)
        } else if child == over.upcast_ref::<gtk::Widget>() {
            rect(f * w, 0., o * w, h)
        } else if child == tick.upcast_ref::<gtk::Widget>() {
            rect(t * w - 1., -3., 2., h + 6.)
        } else {
            None
        }
    });
    track.upcast()
}

/// A rounded rectangle's path.
fn rounded(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2., 0.);
    cr.arc(x + w - r, y + h - r, r, 0., PI / 2.);
    cr.arc(x + r, y + h - r, r, PI / 2., PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}
