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

struct Frame {
    id: u32,
    window: adw::ApplicationWindow,
    body: gtk::Box,
    headers: gtk::Stack,
    host: Option<String>,
    kinds: RefCell<Vec<String>>,
    browsers: RefCell<Vec<Rc<emission_gtk::Window>>>,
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
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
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
    toolbar.set_content(Some(&body));
    window.set_content(Some(&toolbar));
    #[cfg(not(windows))]
    let host = host.or_else(|| crate::terminal::view::picked_host(shell));
    let frame = Rc::new(Frame {
        id,
        window,
        body,
        headers,
        host: host.or_else(|| shell.here()),
        kinds: RefCell::default(),
        browsers: RefCell::default(),
        #[cfg(not(windows))]
        terminals: RefCell::default(),
    });
    frame.add(shell, kind, false)?;
    let menu = gtk::MenuButton::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Split frame")
        .build();
    let pop = gtk::Popover::new();
    let options = gtk::Box::new(gtk::Orientation::Vertical, 2);
    for (kind, title) in VIEWS.into_iter().skip(1) {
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
                && let Err(e) = f.add(&shell, kind, false)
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
    frame.window.connect_close_request(move |_| {
        let frame =
            FRAMES.with_borrow_mut(|fs| fs.iter().position(|f| f.id == id).map(|i| fs.remove(i)));
        if let Some(f) = frame {
            for browser in f.browsers.take() {
                browser.let_go()
            }
        }
        glib::Propagation::Proceed
    });
    let keys = gtk::EventControllerKey::new();
    let weak = Rc::downgrade(shell);
    keys.connect_key_pressed(move |_, key, _, state| {
        if let Some(owner) = weak.upgrade()
            && state.intersects(
                gtk::gdk::ModifierType::META_MASK | gtk::gdk::ModifierType::CONTROL_MASK,
            )
        {
            if key == gtk::gdk::Key::slash {
                owner.window.present();
                owner.meta_shell(true);
                return glib::Propagation::Stop;
            }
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
            #[cfg(not(windows))]
            "terminal" => {
                use crate::terminal::view::{Hosts, TerminalView, hosted};
                let key = self.host.clone().ok_or("Choose a connected host first")?;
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
            "docker" | "kubernetes" => resources(
                shell,
                self.host.clone().ok_or("Choose a connected host first")?,
                kind == "docker",
            ),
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
    fn add(&self, shell: &Rc<Shell>, kind: &str, vertical: bool) -> Result<(), String> {
        let child = self.pane(shell, kind, None)?;
        if let Some(previous) = self.body.first_child() {
            self.body.remove(&previous);
            let split = pair(&previous, &child, vertical);
            self.body.append(&split);
        } else {
            self.body.append(&child)
        }
        let mut names = self.kinds.borrow_mut();
        names.push(VIEWS.iter().find(|p| p.0 == kind).unwrap().1.into());
        self.window
            .set_title(Some(&format!("{} · Frame {}", names.join(" / "), self.id)));
        Ok(())
    }
}

pub fn command(shell: &Rc<Shell>, args: &Value) -> Result<String, String> {
    let action = args["action"].as_str().ok_or("Missing action")?;
    let kind = args["view"].as_str().unwrap_or("chat");
    if action == "open" {
        return open(shell, kind, None);
    }
    if action == "list" {
        let mut rows:Vec<_>=crate::app::desktops().into_iter().map(|s|
            json!({"id":(1u64<<32)+s.serial as u64,"view":"Baude","title":s.window.title().as_deref(),"current":Rc::ptr_eq(&s,shell)})
        ).collect();
        FRAMES.with_borrow(|fs| {
            rows.extend(
                fs.iter()
                    .map(|f| json!({"id":f.id,"views":*f.kinds.borrow(),"host":f.host})),
            )
        });
        return Ok(Value::Array(rows).to_string());
    }
    let id = args["id"].as_u64().ok_or("Specify a frame id from list")?;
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
        "split" => frame.as_ref().ok_or("Split a content frame")?.add(
            shell,
            kind,
            args["direction"] == "vertical",
        )?,
        _ => return Err("Unknown frame action".into()),
    }
    Ok(format!("{action} requested for frame {id}"))
}

fn resources(shell: &Rc<Shell>, host: String, docker: bool) -> (gtk::Widget, gtk::Widget) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    controls.set_margin_start(12);
    controls.set_margin_end(12);
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&controls));
    let pages = client_core::frame::pages(docker);
    let page = gtk::DropDown::from_strings(pages);
    let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
    controls.append(&gtk::Label::new(Some(&shell.host_name(&host))));
    controls.append(&page);
    controls.append(&refresh);

    let scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
    root.append(&scroll);
    let network = shell.network.clone();
    let version = Rc::new(Cell::new(0));
    let load = move |index: u32| {
        let Some(&key) = pages.get(index as usize) else {
            return;
        };
        let client = network.client(&host);
        let seq = version.get() + 1;
        version.set(seq);
        let spinner = gtk::Spinner::new();
        spinner.start();
        scroll.set_child(Some(&spinner));
        let (scroll, version) = (scroll.downgrade(), version.clone());
        glib::spawn_future_local(async move {
            let response = tokio::spawn(client_core::frame::resources(client, docker, key))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let Some(scroll) = scroll.upgrade().filter(|_| version.get() == seq) else {
                return;
            };
            let data = response.unwrap_or_else(|e| json!({"error":e}));
            let table = gtk::Grid::builder()
                .column_spacing(20)
                .row_spacing(8)
                .margin_top(12)
                .margin_start(12)
                .margin_end(12)
                .build();
            let cell = |text: &str, col: i32, row: i32| {
                let label = gtk::Label::builder()
                    .label(text)
                    .selectable(true)
                    .xalign(0.)
                    .build();
                if row == 0 {
                    label.add_css_class("heading")
                }
                table.attach(&label, col, row, 1, 1);
            };
            if let Some(rows) = data["rows"].as_array()
                && !rows.is_empty()
            {
                for (i, c) in data["columns"].as_array().into_iter().flatten().enumerate() {
                    cell(c["title"].as_str().unwrap_or_default(), i as i32, 0)
                }
                for (j, row) in rows.iter().enumerate() {
                    if let Some(cells) = row["cells"].as_array() {
                        for (i, c) in cells.iter().enumerate() {
                            cell(c.as_str().unwrap_or("—"), i as i32, j as i32 + 1)
                        }
                    } else {
                        cell(row["name"].as_str().unwrap_or("—"), 0, j as i32 + 1)
                    }
                }
            } else {
                let msg = data["error"]
                    .as_str()
                    .or_else(|| data["fault"]["message"].as_str())
                    .or_else(|| data["missing"]["name"].as_str())
                    .unwrap_or("No resources");
                cell(msg, 0, 0)
            }
            scroll.set_child(Some(&table));
        });
    };
    load(0);
    let run = load.clone();
    page.connect_selected_notify(move |p| run(p.selected()));
    refresh.connect_clicked(move |_| load(page.selected()));
    (root.upcast(), header.upcast())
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
    let split = gtk::Paned::new(if vertical {
        gtk::Orientation::Vertical
    } else {
        gtk::Orientation::Horizontal
    });
    split.set_start_child(Some(previous));
    split.set_end_child(Some(child));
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
        split.set_position(extent / 2);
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
    let column = shell
        .main_stack
        .parent()
        .and_downcast::<gtk::Box>()
        .ok_or("Missing chat")?;
    let split = column
        .parent()
        .and_downcast::<gtk::Paned>()
        .ok_or("Missing panel")?;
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
        host: shell.here(),
        body: gtk::Box::new(gtk::Orientation::Vertical, 0),
        kinds: Default::default(),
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
