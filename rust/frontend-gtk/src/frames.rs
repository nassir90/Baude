//! Windows owned by the desktop. Each split keeps its own host and native view.
use crate::app::Shell;
use adw::prelude::*;
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// A frame's browser pane: Emission's window (built on macOS only, as Emission is).
#[cfg(target_os = "macos")]
type Browser = emission_gtk::Window;
/// (no Emission here: a frame can't have a browser pane)
#[cfg(not(target_os = "macos"))]
struct Browser;
#[cfg(not(target_os = "macos"))]
impl Browser {
    fn let_go(&self) {}
    fn preview_activity(&self) {}
}

/// Where a pane goes beside another, as Meta's window tool says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl Side {
    /// side ("left", "right", "above", "below"), else direction ("vertical": below), else right.
    pub(crate) fn of(args: &Value) -> Self {
        match args["side"].as_str() {
            Some("left") => Side::Left,
            Some("above") | Some("top") => Side::Above,
            Some("below") | Some("bottom") => Side::Below,
            Some("right") => Side::Right,
            _ if args["direction"] == "vertical" => Side::Below,
            _ => Side::Right,
        }
    }
}

/// A window's panes, laid out as split: each split of one pane makes it and the new one share its room, side by side
/// or one over the other, and closing one gives its room back. The main window's (its chat the first) and every
/// frame's alike: one tiling.
enum Node {
    Leaf(String),
    Split { vertical: bool, first: Box<Node>, second: Box<Node> },
}

impl Node {
    fn split(&mut self, of: &str, new: &str, side: Side) -> bool {
        match self {
            Node::Leaf(id) if id == of => {
                let old = Node::Leaf(id.clone());
                let added = Node::Leaf(new.to_owned());
                let vertical = matches!(side, Side::Above | Side::Below);
                let (first, second) = if matches!(side, Side::Left | Side::Above) { (added, old) } else { (old, added) };
                *self = Node::Split { vertical, first: Box::new(first), second: Box::new(second) };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { first, second, .. } => first.split(of, new, side) || second.split(of, new, side),
        }
    }

    /// The leaf id taken out, its sibling in its parent's place; false if it isn't here (or it's the only one).
    fn close(&mut self, id: &str) -> bool {
        let Node::Split { first, second, .. } = self else { return false };
        let keep = match (&**first, &**second) {
            (Node::Leaf(a), _) if a == id => Some(std::mem::replace(&mut **second, Node::Leaf(String::new()))),
            (_, Node::Leaf(b)) if b == id => Some(std::mem::replace(&mut **first, Node::Leaf(String::new()))),
            _ => None,
        };
        match keep {
            Some(node) => {
                *self = node;
                true
            }
            None => first.close(id) || second.close(id),
        }
    }

    /// Leaves a and b swapped in place.
    fn swap(&mut self, a: &str, b: &str) {
        match self {
            Node::Leaf(id) if id == a => *id = b.to_owned(),
            Node::Leaf(id) if id == b => *id = a.to_owned(),
            Node::Leaf(_) => {}
            Node::Split { first, second, .. } => {
                first.swap(a, b);
                second.swap(a, b);
            }
        }
    }

    fn leaves(&self, out: &mut Vec<String>) {
        match self {
            Node::Leaf(id) => out.push(id.clone()),
            Node::Split { first, second, .. } => {
                first.leaves(out);
                second.leaves(out);
            }
        }
    }
}

pub(crate) struct Tiles {
    pub(crate) body: gtk::Box,
    tree: RefCell<Option<Node>>,
    wells: RefCell<std::collections::HashMap<String, gtk::Widget>>,
    /// The splits it's made, let go of as it's laid out again.
    paneds: RefCell<Vec<gtk::Paned>>,
    /// Each split's divider as it was, by the panes either side of it (their first): kept as it's laid out again.
    kept: RefCell<std::collections::HashMap<String, i32>>,
    /// The main window's: its splits' gutters its panes' own margins (as its chat's), not a separator's width.
    main: std::cell::Cell<bool>,
}

impl Tiles {
    pub(crate) fn new() -> Self {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.set_hexpand(true);
        body.set_vexpand(true);
        Self { body, tree: RefCell::default(), wells: RefCell::default(), paneds: RefCell::default(), kept: RefCell::default(), main: std::cell::Cell::new(false) }
    }

    /// Its panes' ids, in reading order.
    pub(crate) fn ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(tree) = self.tree.borrow().as_ref() {
            tree.leaves(&mut out);
        }
        out
    }

    /// widget as pane id, beside of (none: beside the last) at side; the first pane alone.
    pub(crate) fn split(&self, id: &str, widget: gtk::Widget, of: Option<&str>, side: Side) -> Result<(), String> {
        {
            let mut tree = self.tree.borrow_mut();
            match tree.as_mut() {
                None => *tree = Some(Node::Leaf(id.to_owned())),
                Some(node) => {
                    let mut all = Vec::new();
                    node.leaves(&mut all);
                    let of = of.map(str::to_owned).or_else(|| all.last().cloned()).unwrap_or_default();
                    if !node.split(&of, id, side) {
                        return Err(format!("No pane {of}: they're {}", all.join(", ")));
                    }
                }
            }
        }
        self.wells.borrow_mut().insert(id.to_owned(), widget);
        self.layout();
        Ok(())
    }

    /// Panes a and b swapped (Alt-dragged one onto the other's middle).
    pub(crate) fn swap(&self, a: &str, b: &str) {
        // (both there, else one's id would be given to the other)
        let ids = self.ids();
        if a == b || !ids.iter().any(|i| i == a) || !ids.iter().any(|i| i == b) {
            return;
        }
        if let Some(tree) = self.tree.borrow_mut().as_mut() {
            tree.swap(a, b);
        }
        self.layout();
    }

    /// Pane a moved beside b, on side (Alt-dragged onto its edge): taken out where it was, split in there.
    pub(crate) fn move_beside(&self, a: &str, b: &str, side: Side) {
        let ids = self.ids();
        if a == b || !ids.iter().any(|i| i == a) || !ids.iter().any(|i| i == b) {
            return;
        }
        {
            let mut tree = self.tree.borrow_mut();
            let Some(node) = tree.as_mut() else { return };
            if !node.close(a) {
                return;
            }
            if !node.split(b, a, side) {
                // (b gone with it: a put back at the end)
                let mut all = Vec::new();
                node.leaves(&mut all);
                if let Some(last) = all.last().cloned() {
                    node.split(&last, a, Side::Right);
                }
            }
        }
        self.layout();
    }

    /// The pane under (x, y) of the body, and where in it: None its middle (a swap), else the edge nearest.
    fn drop_at(&self, x: f64, y: f64) -> Option<(String, Option<Side>)> {
        for (id, well) in self.wells.borrow().iter() {
            let Some(b) = well.compute_bounds(&self.body) else { continue };
            let (fx, fy) = ((x - f64::from(b.x())) / f64::from(b.width()), (y - f64::from(b.y())) / f64::from(b.height()));
            if !(0.0..=1.0).contains(&fx) || !(0.0..=1.0).contains(&fy) {
                continue;
            }
            // (its middle: a swap; nearer an edge than a quarter of the way in: that side)
            let edges = [(fx, Side::Left), (1.0 - fx, Side::Right), (fy, Side::Above), (1.0 - fy, Side::Below)];
            let (near, side) = edges.iter().copied().fold((f64::MAX, Side::Right), |a, e| if e.0 < a.0 { e } else { a });
            return Some((id.clone(), (near < 0.25).then_some(side)));
        }
        None
    }

    /// Pane id taken away, its room given to the one beside it; its widget, to let go of.
    pub(crate) fn close(&self, id: &str) -> Result<gtk::Widget, String> {
        let closed = self.tree.borrow_mut().as_mut().is_some_and(|t| t.close(id));
        if !closed {
            return Err(format!("No pane {id} to close: they're {}", self.ids().join(", ")));
        }
        let widget = self.wells.borrow_mut().remove(id).ok_or("no such pane")?;
        self.layout();
        Ok(widget)
    }

    /// Laid out again from its tree: every split let go of, its panes put in new ones.
    fn layout(&self) {
        for paned in self.paneds.borrow_mut().drain(..) {
            // (its divider kept, by the panes it's between: a split or a close elsewhere doesn't reset it)
            if let Some(key) = unsafe { paned.data::<String>("tiles-key") }.map(|k| unsafe { k.as_ref() }.clone()) {
                if paned.position() > 0 {
                    self.kept.borrow_mut().insert(key, paned.position());
                }
            }
            paned.set_start_child(None::<&gtk::Widget>);
            paned.set_end_child(None::<&gtk::Widget>);
        }
        while let Some(child) = self.body.first_child() {
            self.body.remove(&child);
        }
        for well in self.wells.borrow().values() {
            if let Some(parent) = well.parent() {
                if let Some(b) = parent.downcast_ref::<gtk::Box>() {
                    b.remove(well);
                }
            }
        }
        let tree = self.tree.borrow();
        let Some(tree) = tree.as_ref() else { return };
        if let Some(root) = self.build(tree) {
            self.body.append(&root);
        }
    }

    fn build(&self, node: &Node) -> Option<gtk::Widget> {
        match node {
            Node::Leaf(id) => self.wells.borrow().get(id).cloned(),
            Node::Split { vertical, first, second } => {
                let (a, b) = (self.build(first)?, self.build(second)?);
                let (mut fa, mut fb) = (Vec::new(), Vec::new());
                first.leaves(&mut fa);
                second.leaves(&mut fb);
                let key = format!("{}|{}|{vertical}", fa.first().cloned().unwrap_or_default(), fb.first().cloned().unwrap_or_default());
                let split = pair_at(&a, &b, *vertical, self.kept.borrow().get(&key).copied());
                unsafe { split.set_data("tiles-key", key) };
                if self.main.get() {
                    split.add_css_class("main-tiles");
                }
                self.paneds.borrow_mut().push(split.clone());
                Some(split.upcast())
            }
        }
    }
}

/// What a pane brought: its header (in its window's header stack), its browser or terminal, if it's one.
struct Part {
    header: Option<gtk::Widget>,
    browser: Option<Rc<Browser>>,
    #[cfg(not(windows))]
    terminal: Option<Rc<crate::terminal::view::TerminalView>>,
    /// A chat split in beside the window's (or another frame's) own.
    /// A chat well of the window's (the chat column itself, once more: Shell::add_well), and whose.
    chat_well: Option<(std::rc::Weak<Shell>, client_core::wells::WellId)>,
    well: gtk::Widget,
}

pub(crate) struct Frame {
    id: u32,
    window: adw::ApplicationWindow,
    tiles: Tiles,
    headers: gtk::Stack,
    host: RefCell<Option<String>>,
    /// The main window's (its chat the first pane, never closed), not a frame window of its own.
    main: bool,
    /// How many of each kind it's had: its panes' ids (terminal-1, terminal-2…).
    made: RefCell<std::collections::HashMap<String, u32>>,
    /// Each pane's header and what it runs: let go of as it's closed.
    parts: RefCell<std::collections::HashMap<String, Part>>,
    kinds: RefCell<Vec<String>>,
    /// The chat the next chat pane shows (add's caller names it), and the tile it made, till add takes it.
    chat_wanted: RefCell<Option<client_core::state::HostItem>>,
    well_made: RefCell<Option<(std::rc::Weak<Shell>, client_core::wells::WellId)>>,
    browsers: RefCell<Vec<Rc<Browser>>>,
    #[cfg(not(windows))]
    resources: RefCell<Vec<crate::resources::Pane>>,
    #[cfg(not(windows))]
    terminals: RefCell<Vec<Rc<crate::terminal::view::TerminalView>>>,
}
thread_local! {
    static FRAMES:RefCell<Vec<Rc<Frame>>>=const{RefCell::new(Vec::new())};
    static NEXT:Cell<u32>=const{Cell::new(1)};
}
const VIEWS: [(&str, &str); 5] = [
    ("chat", "Baude"),
    ("terminal", "Multiplex"),
    ("browser", "Emission"),
    ("kubernetes", "Kubernetes"),
    ("docker", "Docker"),
];

pub fn headers() -> gtk::Stack {
    gtk::Stack::builder()
        .hhomogeneous(false)
        .hexpand(true)
        .build()
}

// Select on user input, never on a background load, hover, or focus grab.
pub fn track(pane: &impl IsA<gtk::Widget>, stack: &gtk::Stack, header: &impl IsA<gtk::Widget>) {
    let (stack, header) = (stack.downgrade(), header.as_ref().downgrade());
    let select = gtk::gio::SimpleAction::new("select", None);
    select.connect_activate(move |_, _| {
        if let (Some(stack), Some(header)) = (stack.upgrade(), header.upgrade()) {
            if stack.visible_child().as_ref() != Some(&header) && header.parent().is_some() {
                stack.set_visible_child(&header);
            }
        }
    });
    let group = gtk::gio::SimpleActionGroup::new();
    group.add_action(&select);
    pane.insert_action_group("pane", Some(&group));
    let events = gtk::EventControllerLegacy::new();
    events.set_propagation_phase(gtk::PropagationPhase::Capture);
    events.connect_event(move |_, event| {
        use gtk::gdk::EventType;
        if matches!(
            event.event_type(),
            EventType::ButtonPress | EventType::TouchBegin | EventType::KeyPress
        ) {
            select.activate(None);
        }
        glib::Propagation::Proceed
    });
    pane.add_controller(events);
}

pub fn choose(shell: &Rc<Shell>, app: &adw::Application) {
    let dialog = adw::Dialog::builder()
        .title("New Frame")
        .content_width(340)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.append(&adw::HeaderBar::new());
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_start(16)
        .margin_end(16)
        .margin_bottom(16)
        .build();
    for (kind, title) in VIEWS
        .into_iter()
        .chain([("quad", "Toggle chat, browser and two terminals")])
    {
        let row = adw::ActionRow::builder()
            .title(title)
            .activatable(true)
            .build();
        let icon = match kind {
            "terminal" => "utilities-terminal-symbolic",
            "browser" => "web-browser-symbolic",
            "docker" => "package-x-generic-symbolic",
            "kubernetes" => "network-server-symbolic",
            _ => "window-new-symbolic",
        };
        row.add_prefix(&gtk::Image::from_icon_name(icon));
        let (weak, dialog, app) = (Rc::downgrade(shell), dialog.downgrade(), app.clone());
        row.connect_activated(move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
            if kind == "chat" {
                crate::app::new_window(&app)
            } else if let Some(shell) = weak.upgrade()
                && let Err(e) = if kind == "quad" {
                    quad(&shell, None)
                } else {
                    open(&shell, kind, None).map(|_| ())
                }
            {
                crate::dialogs::toast(&shell.window, &e);
            }
        });
        list.append(&row)
    }
    content.append(&list);
    dialog.set_child(Some(&content));
    dialog.present(Some(&shell.window));
}
pub fn open(shell: &Rc<Shell>, kind: &str, host: Option<String>) -> Result<String, String> {
    let app = shell
        .window
        .application()
        .and_downcast::<adw::Application>()
        .ok_or("No application")?;
    if kind == "chat" {
        crate::app::new_window(&app);
        return Ok("Opened Baude".into());
    }
    let id = NEXT.with(|n| n.replace(n.get() + 1));
    let window = adw::ApplicationWindow::builder()
        .application(&app)
        .default_width(960)
        .default_height(640)
        .build();
    let tiles = Tiles::new();
    let body = tiles.body.clone();
    let gap = crate::widgets::px("gap.inside");
    crate::widgets::margins(&body, gap, gap);
    body.add_css_class("frame-grid");
    let toolbar = adw::ToolbarView::new();
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let headers = headers();
    let idle = adw::HeaderBar::new();
    idle.set_title_widget(Some(&gtk::Label::new(Some("Emission"))));
    headers.add_named(&idle, Some("idle"));
    bar.append(&headers);
    toolbar.add_top_bar(&bar);
    let workspace = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_vexpand(true);
    workspace.append(&body);
    toolbar.add_css_class("baude-frame");
    toolbar.set_content(Some(&workspace));
    window.set_content(Some(&toolbar));
    #[cfg(not(windows))]
    let host = host.or_else(|| crate::terminal::view::picked_host(shell));
    let frame = Rc::new(Frame {
        id,
        window,
        tiles,
        headers,
        host: RefCell::new(host.or_else(|| shell.here())),
        main: false,
        made: RefCell::default(),
        parts: RefCell::default(),
        kinds: RefCell::default(),
        chat_wanted: RefCell::default(),
        well_made: RefCell::default(),
        #[cfg(not(windows))]
        resources: Default::default(),
        browsers: RefCell::default(),
        #[cfg(not(windows))]
        terminals: RefCell::default(),
    });
    frame.add(shell, kind, None, Side::Right)?;
    alt_drag(&frame);
    let menu = gtk::MenuButton::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Split frame")
        .build();
    let pop = gtk::Popover::new();
    let options = gtk::Box::new(gtk::Orientation::Vertical, 2);
    for (kind, title) in VIEWS {
        let title = if kind == "chat" { "Chat" } else { title };
        let button = gtk::Button::builder()
            .label(title)
            .css_classes(["flat"])
            .build();
        let (f, weak, p) = (Rc::downgrade(&frame), Rc::downgrade(shell), pop.downgrade());
        button.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.popdown()
            }
            if let (Some(f), Some(shell)) = (f.upgrade(), weak.upgrade())
                && let Err(e) = f.add(&shell, kind, None, Side::Right)
            {
                crate::dialogs::toast(&f.window, &e)
            }
        });
        options.append(&button)
    }
    pop.set_child(Some(&options));
    menu.set_popover(Some(&pop));
    menu.set_valign(gtk::Align::Center);
    menu.set_margin_end(8);
    bar.append(&menu);
    let weak_owner = Rc::downgrade(shell);
    let dock = workspace.clone();
    frame.window.connect_close_request(move |_| {
        if let Some(owner) = weak_owner.upgrade()
            && owner.meta_in(&dock)
        {
            owner.dock_meta(&dock, false);
        }
        let frame =
            FRAMES.with_borrow_mut(|fs| fs.iter().position(|f| f.id == id).map(|i| fs.remove(i)));
        if let Some(f) = frame {
            for browser in f.browsers.take() {
                browser.let_go()
            }
        }
        glib::Propagation::Proceed
    });
    shell.wire_voice_keys(frame.window.upcast_ref());
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let previous = RefCell::new(None::<glib::WeakRef<gtk::Widget>>);
    let weak = Rc::downgrade(shell);
    keys.connect_key_pressed(move |keys, key, _, state| {
        let Some(owner) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let shortcut = state
            .intersects(gtk::gdk::ModifierType::META_MASK | gtk::gdk::ModifierType::CONTROL_MASK);
        let open = owner.meta_in(&workspace);
        if (shortcut && key == gtk::gdk::Key::slash) || (open && key == gtk::gdk::Key::Escape) {
            if !open {
                *previous.borrow_mut() = keys
                    .widget()
                    .and_downcast::<gtk::Window>()
                    .and_then(|w| gtk::prelude::GtkWindowExt::focus(&w))
                    .map(|w| w.downgrade());
            }
            owner.dock_meta(&workspace, !open);
            if open && let Some(w) = previous.take().and_then(|weak| weak.upgrade()) {
                w.grab_focus();
            }
            return glib::Propagation::Stop;
        }
        if shortcut {
            if matches!(key, gtk::gdk::Key::n | gtk::gdk::Key::N)
                && let Some(app) = owner
                    .window
                    .application()
                    .and_downcast::<adw::Application>()
            {
                if state.contains(gtk::gdk::ModifierType::SHIFT_MASK) {
                    owner.window.present();
                    choose(&owner, &app);
                } else {
                    crate::app::new_window(&app)
                }
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    });
    frame.window.add_controller(keys);
    frame.window.present();
    FRAMES.with_borrow_mut(|fs| fs.push(frame));
    Ok(format!("Opened frame {id}"))
}

impl Frame {
    fn pane(
        &self,
        shell: &Rc<Shell>,
        kind: &str,
        url: Option<&str>,
    ) -> Result<gtk::Widget, String> {
        let (child, header): (gtk::Widget, gtk::Widget) = match kind {
            "chat" => {
                // (the window's own chat well once more, its chat the one named, else the window's open one; its
                // header the window's, following whichever well is active)
                let chat = self.chat_wanted.borrow_mut().take().map_or_else(|| chat_named(shell, None), Ok)?;
                let (id, child) = shell.add_well(Some(chat));
                *self.well_made.borrow_mut() = Some((Rc::downgrade(shell), id));
                let well = gtk::Box::new(gtk::Orientation::Vertical, 0);
                well.add_css_class("frame-well");
                well.set_hexpand(true);
                well.set_vexpand(true);
                child.set_hexpand(true);
                child.set_vexpand(true);
                well.append(&child);
                return Ok(well.upcast());
            }
            #[cfg(not(windows))]
            "terminal" => {
                use crate::terminal::view::{Hosts, TerminalView, hosted};
                let key = self.host.borrow().clone().ok_or("Choose a connected host first")?;
                let weak = Rc::downgrade(shell);
                let hosts = Hosts {
                    picked: Box::new(move || Some(key.clone())),
                    run: Box::new(move |k, a| hosted(&*weak.upgrade()?, k, a)),
                };
                let view = TerminalView::new(&self.window, hosts, || {});
                let widget = view.root.clone();
                self.terminals.borrow_mut().push(view.clone());
                view.open(None);
                (widget.upcast(), view.take_frame_header().upcast())
            }
            #[cfg(not(target_os = "macos"))]
            "browser" => return Err("Emission's browser runs on macOS only".into()),
            #[cfg(target_os = "macos")]
            "browser" => {
                use client_core::emission::profiles::*;
                let app = self
                    .window
                    .application()
                    .and_downcast::<adw::Application>()
                    .ok_or("Application closed")?;
                // Preview captures should never open new tabs in a user's regular frame.
                let profile = if url.is_some() {
                    "Frame preview".to_owned()
                } else {
                    format!("Frame {} · {}", self.id, self.browsers.borrow().len() + 1)
                };
                let pid = profile_id(&profile).unwrap_or_else(|| add_profile(&profile));
                if !lock_profile(&pid) {
                    return Err("Emission profile in use".into());
                }
                let launch = emission_gtk::Open {
                    url: url
                        .filter(|wanted| {
                            let (urls, index, _) = open_pages(&pid);
                            urls.get(index).map(String::as_str) != Some(*wanted)
                        })
                        .map(str::to_owned),
                    profile,
                    agent: false,
                    size: None,
                    hosted: true,
                };
                let browser = emission_gtk::Window::new(&app, &launch, None);
                browser.host(move || {
                    let key = pid.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
                        unlock_profile(&key)
                    });
                });
                let Some(content) = browser.take_content() else {
                    browser.let_go();
                    return Err("Emission could not open".into());
                };
                let header = browser.take_frame_header();
                self.browsers.borrow_mut().push(browser);
                (content, header.upcast())
            }
            #[cfg(windows)]
            "docker" | "kubernetes" => return Err("Docker and Kubernetes panes aren't on Windows yet".into()),
            #[cfg(not(windows))]
            "docker" | "kubernetes" => {
                let host = self.host.borrow().clone().ok_or("Choose a connected host first")?;
                let pane = crate::resources::Pane::open(shell, host, kind == "docker");
                let content = pane.frame().root.clone();
                let header = adw::HeaderBar::new();
                let controls = gtk::ScrolledWindow::builder()
                    .hscrollbar_policy(gtk::PolicyType::Automatic)
                    .vscrollbar_policy(gtk::PolicyType::Never)
                    .hexpand(true)
                    .child(pane.frame().bar())
                    .build();
                header.set_title_widget(Some(&controls));
                self.resources.borrow_mut().push(pane);
                (content.upcast(), header.upcast())
            }
            _ => return Err("Unsupported frame view".into()),
        };
        self.headers.add_child(&header);
        // Keep native web content inside the same rule as the chat well.
        let well = gtk::Box::new(gtk::Orientation::Vertical, 0);
        well.add_css_class("frame-well");
        well.set_hexpand(true);
        well.set_vexpand(true);
        well.append(&child);
        track(&well, &self.headers, &header);
        if kind != "browser" && self.headers.visible_child_name().as_deref() == Some("idle") {
            self.headers.set_visible_child(&header);
        }
        child.set_hexpand(true);
        child.set_vexpand(true);
        Ok(well.upcast())
    }
    /// A pane of kind added beside of (none: beside the last) at side: its id.
    pub(crate) fn add(&self, shell: &Rc<Shell>, kind: &str, of: Option<&str>, side: Side) -> Result<String, String> {
        let (browsers, terminals) = (self.browsers.borrow().len(), self.terminal_count());
        let child = self.pane(shell, kind, None)?;
        // (in the main window: inset as its chat is, each pane's own edge and the window's gap round it)
        if self.main {
            let gap = crate::widgets::px("gap.inside");
            child.add_css_class("baude-inside");
            child.set_margin_end(gap);
            child.set_margin_bottom(gap);
        }
        let chat_well = self.well_made.borrow_mut().take();
        let part = Part {
            // (a chat well has none of its own: the window's header follows whichever well's active)
            header: if kind == "chat" { None } else { self.headers.last_child().filter(|h| self.headers.page(h).name().is_none()) },
            browser: self.browsers.borrow().get(browsers).cloned(),
            #[cfg(not(windows))]
            terminal: self.terminals.borrow().get(terminals).cloned(),
            chat_well: chat_well.clone(),
            well: child.clone(),
        };
        let _ = terminals;
        let n = {
            let mut made = self.made.borrow_mut();
            let n = made.entry(kind.to_owned()).or_insert(0);
            *n += 1;
            *n
        };
        let id = format!("{kind}-{n}");
        if let Err(e) = self.tiles.split(&id, child, of, side) {
            // (not put in: the chat well made for it let go of too)
            if let Some((shell, well)) = chat_well.as_ref().and_then(|(s, w)| Some((s.upgrade()?, *w))) {
                let _ = shell.close_well(well);
            }
            return Err(e);
        }
        self.parts.borrow_mut().insert(id.clone(), part);
        if !self.main {
            let mut names = self.kinds.borrow_mut();
            names.push(VIEWS.iter().find(|p| p.0 == kind).map_or(kind, |v| v.1).into());
            self.window.set_title(Some(&format!("{} · Frame {}", names.join(" / "), self.id)));
        }
        Ok(id)
    }

    /// Pane id closed (the main window's chat stays).
    pub(crate) fn close(&self, id: &str) -> Result<(), String> {
        if self.main && id == "chat" {
            return Err("The chat stays: close another pane".into());
        }
        self.tiles.close(id)?;
        // (what it ran let go of: its header out of the window's bar, its browser given back, its terminal closed)
        if let Some(part) = self.parts.borrow_mut().remove(id) {
            if let Some(h) = part.header {
                if self.headers.visible_child().as_ref() == Some(&h) {
                    let back = if self.main { "chat" } else { "idle" };
                    if self.headers.child_by_name(back).is_some() {
                        self.headers.set_visible_child_name(back);
                    }
                }
                self.headers.remove(&h);
            }
            if let Some(b) = part.browser {
                b.let_go();
                self.browsers.borrow_mut().retain(|x| !Rc::ptr_eq(x, &b));
            }
            #[cfg(not(windows))]
            if let Some(t) = part.terminal {
                self.terminals.borrow_mut().retain(|x| !Rc::ptr_eq(x, &t));
            }
            #[cfg(not(windows))]
            self.resources.borrow_mut().retain(|r| !r.frame().root.is_ancestor(&part.well));
            if let Some((shell, well)) = part.chat_well.as_ref().and_then(|(s, w)| Some((s.upgrade()?, *w))) {
                shell.close_well(well)?;
            }
        }
        Ok(())
    }

    fn terminal_count(&self) -> usize {
        #[cfg(not(windows))]
        return self.terminals.borrow().len();
        #[cfg(windows)]
        0
    }

    /// Its panes, as list says them.
    fn panes(&self) -> Vec<Value> {
        self.tiles.ids().into_iter().map(|id| json!({"pane": id})).collect()
    }
}

/// The main window's header's split menu: a terminal, Emission, Kubernetes or Docker beside the chat, as a frame's
/// + splits a frame.
pub(crate) fn split_menu() -> gtk::MenuButton {
    let menu = gtk::MenuButton::builder()
        .icon_name("view-dual-symbolic")
        .tooltip_text("Split the window")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    let pop = gtk::Popover::new();
    let options = gtk::Box::new(gtk::Orientation::Vertical, 2);
    for (kind, title) in VIEWS {
        let title = if kind == "chat" { "Chat" } else { title };
        let button = gtk::Button::builder().label(title).css_classes(["flat"]).build();
        let p = pop.downgrade();
        button.connect_clicked(move |b| {
            if let Some(p) = p.upgrade() {
                p.popdown()
            }
            if let Some(shell) = crate::app::shell_for(b).or_else(crate::app::active_shell)
                && let Err(e) = shell.main_frame.split_main(&shell, kind, None, Side::Right)
            {
                crate::dialogs::toast(&shell.window, &e)
            }
        });
        options.append(&button)
    }
    pop.set_child(Some(&options));
    menu.set_popover(Some(&pop));
    menu
}

/// A frame's panes dragged with Alt (Option) held: onto another's middle swaps them, onto its edge moves it beside it
/// there; where it'd go shaded as it's dragged (drop-swap, drop-left…). A plain drag stays the pane's own.
fn alt_drag(frame: &Rc<Frame>) {
    let drag = gtk::GestureDrag::new();
    drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    let shaded: Rc<RefCell<Option<gtk::Widget>>> = Rc::default();
    let unshade = {
        let shaded = Rc::clone(&shaded);
        Rc::new(move || {
            if let Some(w) = shaded.borrow_mut().take() {
                for c in ["drop-swap", "drop-left", "drop-right", "drop-above", "drop-below"] {
                    w.remove_css_class(c);
                }
            }
        })
    };
    // (the pane it started on, held while it's dragged)
    let from: Rc<RefCell<Option<String>>> = Rc::default();
    {
        let (weak, from) = (Rc::downgrade(frame), Rc::clone(&from));
        drag.connect_drag_begin(move |g, x, y| {
            let alt = g.current_event_state().contains(gtk::gdk::ModifierType::ALT_MASK);
            let start = weak.upgrade().filter(|_| alt).and_then(|f| f.tiles.drop_at(x, y)).map(|(id, _)| id);
            // (only with Alt and more than one pane)
            let many = weak.upgrade().is_some_and(|f| f.tiles.ids().len() > 1);
            // (claimed only once it moves (drag_update): an Alt-click stays the pane's own)
            if start.is_none() || !many {
                g.set_state(gtk::EventSequenceState::Denied);
            }
            *from.borrow_mut() = start.filter(|_| many);
        });
    }
    let at = |f: &Frame, g: &gtk::GestureDrag, dx: f64, dy: f64, from: &Option<String>| {
        let (sx, sy) = g.start_point()?;
        f.tiles.drop_at(sx + dx, sy + dy).filter(|(t, _)| Some(t) != from.as_ref())
    };
    {
        let (weak, from, shaded, unshade) = (Rc::downgrade(frame), Rc::clone(&from), Rc::clone(&shaded), Rc::clone(&unshade));
        drag.connect_drag_update(move |g, dx, dy| {
            unshade();
            let Some(f) = weak.upgrade() else { return };
            if from.borrow().is_none() {
                return;
            }
            if dx.hypot(dy) < 8.0 {
                return;
            }
            g.set_state(gtk::EventSequenceState::Claimed);
            let Some((target, side)) = at(&f, g, dx, dy, &from.borrow()) else { return };
            let Some(w) = f.tiles.wells.borrow().get(&target).cloned() else { return };
            w.add_css_class(match side {
                None => "drop-swap",
                Some(Side::Left) => "drop-left",
                Some(Side::Right) => "drop-right",
                Some(Side::Above) => "drop-above",
                Some(Side::Below) => "drop-below",
            });
            *shaded.borrow_mut() = Some(w);
        });
    }
    {
        let (weak, from, unshade) = (Rc::downgrade(frame), Rc::clone(&from), Rc::clone(&unshade));
        drag.connect_drag_end(move |g, dx, dy| {
            unshade();
            let Some(me) = from.borrow_mut().take() else { return };
            let Some(f) = weak.upgrade() else { return };
            let Some((target, side)) = at(&f, g, dx, dy, &Some(me.clone())) else { return };
            match side {
                None => f.tiles.swap(&me, &target),
                Some(side) => f.tiles.move_beside(&me, &target, side),
            }
        });
    }
    // (a drag cut short (a grab taken, the window gone from under it): its shading let go too)
    drag.connect_cancel(move |_, _| {
        unshade();
        from.borrow_mut().take();
    });
    frame.tiles.body.add_controller(drag);
}

/// The main window's frame: its chat area (the main column) the first pane of its tiles, split as any frame's.
pub(crate) fn main_frame(window: &adw::ApplicationWindow, headers: &gtk::Stack, chat: &gtk::Widget) -> Rc<Frame> {
    let frame = Rc::new(Frame {
        id: 0,
        window: window.clone(),
        tiles: Tiles::new(),
        headers: headers.clone(),
        host: RefCell::new(None),
        main: true,
        made: RefCell::default(),
        parts: RefCell::default(),
        kinds: RefCell::default(),
        chat_wanted: RefCell::default(),
        well_made: RefCell::default(),
        #[cfg(not(windows))]
        resources: Default::default(),
        browsers: RefCell::default(),
        #[cfg(not(windows))]
        terminals: RefCell::default(),
    });
    frame.tiles.main.set(true);
    // (the gap at the window's left edge the tiles', so a pane split to the chat's left has it too, and every gutter
    // is one gap: each pane's end and bottom margins, as the chat's)
    let gap = crate::widgets::px("gap.inside");
    frame.tiles.body.set_margin_start(gap);
    if let Some(stack) = chat.first_child() {
        let mut page = stack.first_child();
        while let Some(p) = page {
            if p.has_css_class("baude-inside") {
                p.set_margin_start(0);
            }
            page = p.next_sibling();
        }
    }
    let _ = frame.tiles.split("chat", chat.clone(), None, Side::Right);
    alt_drag(&frame);
    frame
}

impl Frame {
    /// What holds its panes, to put in its window.
    pub(crate) fn body(&self) -> gtk::Widget {
        self.tiles.body.clone().upcast()
    }

    /// Split from the main window (its header's menu, Meta): on the chat's host, beside pane (the chat by default).
    /// The next chat pane added shows chat (none: the window's own).
    pub(crate) fn want_chat(&self, chat: Option<client_core::state::HostItem>) {
        *self.chat_wanted.borrow_mut() = chat;
    }

    pub(crate) fn split_main(&self, shell: &Rc<Shell>, kind: &str, pane: Option<&str>, side: Side) -> Result<String, String> {
        let host = shell.selection_host().or_else(|| shell.here());
        *self.host.borrow_mut() = host;
        self.add(shell, kind, pane.or(Some("chat")), side)
    }
}

/// The chat a chat pane's to show: named (its session id, or a title it contains) or else the window's own.
pub(crate) fn chat_named(shell: &Rc<Shell>, named: Option<&str>) -> Result<client_core::state::HostItem, String> {
    let selected = shell.view.borrow().selected_chat.clone();
    shell.network.read(|app| client_core::chat_tiles::named(app, selected.as_ref(), named))
}

pub fn command(shell: &Rc<Shell>, args: &Value) -> Result<String, String> {
    let action = args["action"].as_str().ok_or("Missing action")?;
    let kind = args["view"].as_str().unwrap_or("chat");
    if action == "open" {
        return open(shell, kind, None);
    }
    if action == "list" {
        // (each Baude window with its panes (its chat, and what's been split beside it), each frame with its own)
        let mut rows:Vec<_>=crate::app::desktops().into_iter().map(|s|
            json!({"id":(1u64<<32)+s.serial as u64,"view":"Baude","title":s.window.title().as_deref(),"current":Rc::ptr_eq(&s,shell),"panes":s.main_frame.panes()})
        ).collect();
        FRAMES.with_borrow(|fs| {
            rows.extend(
                fs.iter()
                    .map(|f| json!({"id":f.id,"views":*f.kinds.borrow(),"host":*f.host.borrow(),"panes":f.panes()})),
            )
        });
        return Ok(Value::Array(rows).to_string());
    }
    // (no id: the window Meta's asked in, its main frame)
    let id = args["id"].as_u64().unwrap_or((1u64 << 32) + shell.serial as u64);
    let frame = FRAMES.with_borrow(|fs| fs.iter().find(|f| u64::from(f.id) == id).cloned());
    let desktop = crate::app::desktops()
        .into_iter()
        .find(|s| (1u64 << 32) + s.serial as u64 == id);
    let window = if let Some(s) = &desktop {
        &s.window
    } else {
        &frame.as_ref().ok_or("Frame not found")?.window
    };
    match action {
        "focus" => window.present(),
        "minimize" => window.minimize(),
        "maximize" => window.maximize(),
        "restore" => {
            window.unmaximize();
            window.unminimize();
            window.present()
        }
        "resize" => {
            let dimension = |k: &str| {
                args[k]
                    .as_i64()
                    .filter(|v| (240..=8192).contains(v))
                    .map(|n| n as i32)
                    .ok_or("Specify width and height in 240..8192")
            };
            let (w, h) = (dimension("width")?, dimension("height")?);
            window.unmaximize();
            window.set_default_size(w, h);
        }
        // (one tiling for both: a Baude window's panes, its chat among them, as a frame's)
        "split" => {
            if args["view"].as_str().is_none() {
                return Err("Say what the new pane shows: view terminal, browser, kubernetes, docker or chat".into());
            }
            let side = Side::of(args);
            let pane = args["pane"].as_str();
            // (a chat pane: the chat named (its id or title), else the window's own)
            if kind == "chat" {
                let chat = chat_named(shell, args["chat"].as_str())?;
                match (&desktop, &frame) {
                    (Some(s), _) => s.main_frame.want_chat(Some(chat)),
                    (None, Some(f)) => f.want_chat(Some(chat)),
                    _ => {}
                }
            }
            let made = match (&desktop, &frame) {
                (Some(s), _) => s.main_frame.split_main(s, kind, pane, side)?,
                (None, Some(f)) => f.add(shell, kind, pane, side)?,
                (None, None) => return Err("No window with that id: list gives them".into()),
            };
            return Ok(format!("Split: {made} added {} {}", match side {
                Side::Left => "left of",
                Side::Right => "right of",
                Side::Above => "above",
                Side::Below => "below",
            }, pane.unwrap_or(if desktop.is_some() { "chat" } else { "the last pane" })));
        }
        "close" => {
            let pane = args["pane"].as_str().ok_or("Name the pane to close (list gives them)")?;
            match (&desktop, &frame) {
                (Some(s), _) => s.main_frame.close(pane)?,
                (None, Some(f)) => f.close(pane)?,
                (None, None) => return Err("No window with that id: list gives them".into()),
            }
            return Ok(format!("Closed {pane}"));
        }
        _ => return Err("Unknown frame action".into()),
    }
    Ok(format!("{action} requested for frame {id}"))
}

/// Exercise the same commands as the MCP relay without a live model or microphone.
pub(crate) fn snapshot_frame(shell: &Rc<Shell>) -> Result<(), String> {
    command(shell, &json!({"action":"open","view":"docker"}))?;
    let id = FRAMES
        .with_borrow(|fs| fs.last().map(|f| f.id))
        .ok_or("Missing frame")?;
    command(
        shell,
        &json!({"action":"split","id":id,"view":"kubernetes"}),
    )?;
    command(
        shell,
        &json!({"action":"resize","id":id,"width":940,"height":620}),
    )?;
    Ok(())
}
pub(crate) fn snapshot_window() -> Option<gtk::Window> {
    FRAMES.with_borrow(|fs| fs.last().map(|f| f.window.clone().upcast()))
}

fn pair(
    previous: &impl IsA<gtk::Widget>,
    child: &impl IsA<gtk::Widget>,
    vertical: bool,
) -> gtk::Paned {
    pair_at(previous, child, vertical, None)
}

/// pair, its divider at position (none: the middle, once it has a size); its panes never squeezed past their least,
/// so none's cut off at an edge.
fn pair_at(
    previous: &impl IsA<gtk::Widget>,
    child: &impl IsA<gtk::Widget>,
    vertical: bool,
    position: Option<i32>,
) -> gtk::Paned {
    let split = gtk::Paned::new(if vertical {
        gtk::Orientation::Vertical
    } else {
        gtk::Orientation::Horizontal
    });
    split.set_start_child(Some(previous));
    split.set_end_child(Some(child));
    split.set_shrink_start_child(false);
    split.set_shrink_end_child(false);
    // Meta can split a window before the compositor gives it a size.
    // Set the midpoint once, after allocation, then leave it to the user.
    split.set_wide_handle(false);
    split.add_css_class("frame-split");
    split.add_tick_callback(move |split, _| {
        let extent = if vertical {
            split.height()
        } else {
            split.width()
        };
        if extent <= 1 {
            return glib::ControlFlow::Continue;
        }
        split.set_position(position.unwrap_or(extent / 2));
        glib::ControlFlow::Break
    });

    split
}
struct Grid {
    frame: Frame,
    column: gtk::Box,
    split: gtk::Paned,
    sidebar: gtk::Widget,
    visible: bool,
    insets: Vec<(gtk::Widget, i32, i32, i32)>,
    targets: [gtk::Widget; 2],
}
thread_local! {static GRIDS:RefCell<Vec<Grid>>=const{RefCell::new(Vec::new())};}
fn remove_grid(id: u32) -> bool {
    let Some(grid) =
        GRIDS.with_borrow_mut(|g| g.iter().position(|v| v.frame.id == id).map(|i| g.remove(i)))
    else {
        return false;
    };
    grid.frame.headers.set_visible_child_name("chat");
    while let Some(h) = grid
        .frame
        .headers
        .last_child()
        .filter(|h| Some(h) != grid.frame.headers.child_by_name("chat").as_ref())
    {
        grid.frame.headers.remove(&h);
    }
    for (child, start, end, bottom) in grid.insets {
        child.set_margin_start(start);
        child.set_margin_end(end);
        child.set_margin_bottom(bottom);
    }
    for b in grid.frame.browsers.take() {
        b.let_go()
    }
    if let Some(row) = grid.column.parent().and_downcast::<gtk::Overlay>() {
        row.remove_overlay(&grid.column);
    }
    grid.split.set_start_child(Some(&grid.column));
    grid.sidebar.set_visible(grid.visible);
    true
}
pub fn quad(shell: &Rc<Shell>, url: Option<&str>) -> Result<(), String> {
    let existing = GRIDS.with_borrow(|g| {
        g.iter()
            .find(|v| v.frame.window == shell.window)
            .map(|v| v.frame.id)
    });
    if let Some(id) = existing {
        remove_grid(id);
        return Ok(());
    }
    let chat_column = shell
        .main_stack
        .parent()
        .and_downcast::<gtk::Box>()
        .ok_or("Missing chat")?;
    // (the main split, the side panel's: above the window's tiles, whatever's been split beside the chat)
    let mut up = chat_column.parent();
    let split = loop {
        match up {
            Some(w) if w.has_css_class("inside-before") => break w.downcast::<gtk::Paned>().map_err(|_| "Missing panel")?,
            Some(w) => up = w.parent(),
            None => return Err("Missing panel".into()),
        }
    };
    // (what the quad grid takes the place of, and gives it back once it's let go of: the window's tiles, its chat and
    // all that's split beside it)
    let column = split.start_child().and_downcast::<gtk::Box>().ok_or("Missing chat")?;
    let sidebar = split
        .parent()
        .and_downcast::<gtk::Paned>()
        .and_then(|p| p.start_child())
        .ok_or("Missing sidebar")?;
    let id = NEXT.with(|n| n.replace(n.get() + 1));
    let frame = Frame {
        id,
        window: shell.window.clone(),
        headers: shell.frame_headers.clone(),
        host: RefCell::new(shell.here()),
        tiles: Tiles::new(),
        main: false,
        made: RefCell::default(),
        parts: RefCell::default(),
        kinds: Default::default(),
        chat_wanted: Default::default(),
        well_made: Default::default(),
        #[cfg(not(windows))]
        resources: Default::default(),
        browsers: Default::default(),
        #[cfg(not(windows))]
        terminals: Default::default(),
    };
    let left = frame.pane(shell, "terminal", None)?;
    let right = frame.pane(shell, "terminal", None)?;
    let browser = frame.pane(shell, "browser", url)?;
    let targets = [browser.clone(), left.clone()];
    let mut insets = Vec::new();
    let mut next = shell.main_stack.first_child();
    while let Some(child) = next {
        next = child.next_sibling();
        if child.has_css_class("baude-inside") {
            insets.push((
                child.clone(),
                child.margin_start(),
                child.margin_end(),
                child.margin_bottom(),
            ));
            child.set_margin_start(0);
            child.set_margin_end(0);
            child.set_margin_bottom(0);
        }
    }
    let visible = sidebar.is_visible();
    sidebar.set_visible(false);
    split.set_start_child(None::<&gtk::Widget>);
    let rows = crate::frame_grid::make([column.clone().upcast(), browser, left, right]);
    split.set_start_child(Some(&rows));
    shell.window.connect_close_request(move |_| {
        remove_grid(id);
        glib::Propagation::Proceed
    });
    GRIDS.with_borrow_mut(|g| {
        g.push(Grid {
            frame,
            column,
            split,
            sidebar,
            visible,
            insets,
            targets,
        })
    });
    Ok(())
}

pub(crate) fn snapshot_select(shell: &Rc<Shell>, scene: &str) {
    let idx = match scene {
        "quad-browser" => 0,
        "quad-terminal" => 1,
        _ => return,
    };
    let pane = GRIDS.with_borrow(|g| {
        g.iter()
            .find(|grid| grid.frame.window == shell.window)
            .map(|grid| grid.targets[idx].clone())
    });
    if let Some(pane) = pane {
        let _ = gtk::prelude::WidgetExt::activate_action(&pane, "pane.select", None);
    }
}

pub(crate) fn preview_activity(shell: &Rc<Shell>) {
    GRIDS.with_borrow(|grids| {
        if let Some(grid) = grids.iter().find(|grid| grid.frame.window == shell.window) {
            if let Some(browser) = grid.frame.browsers.borrow().first() {
                browser.preview_activity()
            }
            #[cfg(not(windows))]
            if let Some(term) = grid
                .frame
                .terminals
                .borrow()
                .first()
                .and_then(|v| v.pane.current())
            {
                term.touched(None);
            }
        }
    })
}

/// The kinds ⌘P offers, as GPUI's pane picker: each picked by its first letter too.
const PANE_KINDS: [(&str, &str, &str); 5] = [
    ("chat", "Chat", "user-available-symbolic"),
    ("terminal", "Terminal", "utilities-terminal-symbolic"),
    ("browser", "Browser", "web-browser-symbolic"),
    ("kubernetes", "Kubernetes", "network-server-symbolic"),
    ("docker", "Docker", "package-x-generic-symbolic"),
];

impl Frame {
    /// Pane a moved onto b: its middle (side None) swaps them, else beside it at side (as Alt-dragged).
    /// Whether pane id is one of its panes.
    pub(crate) fn has_pane(&self, id: &str) -> bool {
        self.tiles.ids().iter().any(|i| i == id)
    }

    pub(crate) fn move_pane(&self, a: &str, b: &str, side: Option<Side>) {
        match side {
            None => self.tiles.swap(a, b),
            Some(side) => self.tiles.move_beside(a, b, side),
        }
    }

    /// The pane holding the window's focus (where ⌘P puts a new one beside), else its chat.
    fn focused_pane(&self) -> String {
        let focus = gtk::prelude::GtkWindowExt::focus(&self.window);
        focus
            .and_then(|f| {
                self.tiles.wells.borrow().iter().find(|(_, w)| f == **w || f.is_ancestor(*w)).map(|(id, _)| id.clone())
            })
            .unwrap_or_else(|| "chat".into())
    }
}

/// ⌘P / Ctrl+P: a new pane, its kind picked from a small list (↑ ↓ Enter, or a kind's first letter), split in beside
/// the pane with the focus, to its right.
pub(crate) fn pane_picker(shell: &Rc<Shell>) {
    let pane = shell.main_frame.focused_pane();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).css_classes(["boxed-list"]).build();
    for (_, title, icon) in PANE_KINDS {
        let row = adw::ActionRow::builder().title(title).activatable(true).build();
        row.add_prefix(&gtk::Image::from_icon_name(icon));
        let key = gtk::Label::builder().label(&title[..1]).css_classes(["dim-label"]).build();
        row.add_suffix(&key);
        list.append(&row);
    }
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_start(12).margin_end(12).margin_top(12).margin_bottom(12).build();
    column.append(&list);
    let dialog = adw::Dialog::builder().title("New Pane").content_width(280).child(&column).build();
    let pick: Rc<dyn Fn(usize)> = {
        let (weak, d, pane) = (Rc::downgrade(shell), dialog.downgrade(), pane.clone());
        Rc::new(move |i: usize| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
            let (Some(shell), Some((kind, ..))) = (weak.upgrade(), PANE_KINDS.get(i)) else { return };
            if let Err(e) = shell.main_frame.split_main(&shell, kind, Some(&pane), Side::Right) {
                crate::dialogs::toast(&shell.window, &e);
            }
        })
    };
    {
        let pick = Rc::clone(&pick);
        list.connect_row_activated(move |_, row| pick(row.index().max(0) as usize));
    }
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, state| {
        if state.intersects(gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::META_MASK | gtk::gdk::ModifierType::ALT_MASK) {
            return glib::Propagation::Proceed;
        }
        let Some(c) = key.to_unicode().map(|c| c.to_ascii_uppercase()) else { return glib::Propagation::Proceed };
        match PANE_KINDS.iter().position(|(_, title, _)| title.starts_with(c)) {
            Some(i) => {
                pick(i);
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    });
    dialog.add_controller(keys);
    if let Some(first) = list.row_at_index(0) {
        list.select_row(Some(&first));
        first.grab_focus();
    }
    dialog.present(Some(&shell.window));
    if let Some(first) = list.row_at_index(0) {
        first.grab_focus();
    }
}
