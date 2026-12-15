//! The Tasks page (schema/ui/Tasks.panel.json, taskspage.TasksPage): the open Bot's tasks and the scripts it ran once,
//! a task's page, a run's, and their dialogs. What it reads, sends and says is client_core::side_panel::tasks's.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    time::Duration,
};

use adw::prelude::*;
use client_core::{
    copy::say,
    desktop::{Dot, chat_title},
    side_panel::{
        memory::working,
        tasks::{self as core, Ask, Binding, FormValue, NewTrigger, Shown, Task, TaskChange, TasksView},
    },
};
use gtk::{glib, pango};
use gtk4 as gtk;
use libadwaita as adw;

use super::{PanelPage, widgets};
use crate::{app::Shell, host_ask, widgets::px};

const CSS: &str = "
list.tasks-rows > row { min-height: 36px; padding-top: 1px; padding-bottom: 1px; }
list.tasks-rows > row > box.header { min-height: 36px; }
list.tasks-rows > row > box.header > box.title { margin-top: 0; margin-bottom: 0; }
list.tasks-rows > row button { min-height: 24px; min-width: 24px; padding: 0; }
";

struct Inner {
    view: RefCell<TasksView>,
    shell: RefCell<Option<std::rc::Weak<Shell>>>,
    stack: gtk::Stack,
    list: gtk::ListBox,
    /// Finished runs (inline and the tasks' own), newest first, under their heading (BaudeInternal#654).
    finished: gtk::ListBox,
    finished_head: gtk::Label,
    task_title: gtk::Label,
    task_head: gtk::Box,
    task_back: gtk::Button,
    task_body: gtk::Box,
    run_title: gtk::Label,
    run_head: gtk::Box,
    run_back: gtk::Button,
    run_body: gtk::Box,
    said: gtk::Label,
    wrap: Cell<bool>,
    drawn: RefCell<Option<u64>>,
    busy: Cell<bool>,
    scene: RefCell<Vec<String>>,
}

pub struct View {
    root: gtk::Box,
    inner: Rc<Inner>,
}

fn flat(icon: &str, tip: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tip)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build()
}

fn dim(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .css_classes(["dim-label"])
        .build()
}

/// A run's state as its icon: a spinner while it's running, the hourglass in the warning colour while it waits.
fn status_icon(status: Option<&str>) -> gtk::Widget {
    let Some(status) = status else {
        return gtk::Box::builder().width_request(16).build().upcast();
    };
    let w: gtk::Widget = match core::status_icon(status) {
        None => gtk::Spinner::builder()
            .spinning(true)
            .width_request(16)
            .height_request(16)
            .valign(gtk::Align::Center)
            .build()
            .upcast(),
        Some((icon, class)) => {
            let image = gtk::Image::from_icon_name(icon);
            if let Some(class) = class {
                image.add_css_class(class);
            }
            image.upcast()
        }
    };
    w.set_tooltip_text(Some(&core::status_said(status)));
    w
}

fn warning_icon(tip: Option<&str>) -> gtk::Image {
    let image = gtk::Image::builder()
        .icon_name("dialog-warning-symbolic")
        .valign(gtk::Align::Center)
        .css_classes(["warning"])
        .build();
    image.set_tooltip_text(tip);
    image
}

fn listbox() -> gtk::ListBox {
    gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list", "tasks-rows"])
        .build()
}

fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// A detail page's header row and what scrolls under it (taskspage._sub).
fn sub(stack: &gtk::Stack, name: &str) -> (gtk::Box, gtk::Label, gtk::Button, gtk::Box) {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let head = gtk::Box::builder()
        .spacing(4)
        .margin_start(6)
        .margin_end(6)
        .margin_top(6)
        .margin_bottom(4)
        .build();
    let back = flat("go-previous-symbolic", "");
    head.append(&back);
    let title = gtk::Label::builder()
        .xalign(0.)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    head.append(&title);
    page.append(&head);
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(14)
        .margin_start(10)
        .margin_end(10)
        .margin_bottom(12)
        .build();
    page.append(
        &gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&body)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .build(),
    );
    stack.add_named(&page, Some(name));
    (head, title, back, body)
}

impl View {
    pub fn new() -> Self {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let stack = gtk::Stack::builder()
            .vexpand(true)
            .transition_type(gtk::StackTransitionType::SlideLeftRight)
            .build();
        root.append(&stack);
        // (edge to edge on its left, a gap on its right, as the side panel's other lists are: BaudeInternal#355)
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .margin_start(0)
            .margin_end(px("gap.inside"))
            .margin_top(10)
            .valign(gtk::Align::Start)
            .css_classes(["boxed-list"])
            .build();
        list.set_placeholder(Some(&widgets::empty(&say("tasks.no_tasks", &[]))));
        let finished_head = gtk::Label::builder()
            .label(say("tasks.finished_runs", &[]))
            .xalign(0.)
            .margin_top(18)
            .css_classes(["heading"])
            .visible(false)
            .build();
        let finished = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .margin_end(px("gap.inside"))
            .margin_top(6)
            .margin_bottom(10)
            .valign(gtk::Align::Start)
            .css_classes(["boxed-list"])
            .visible(false)
            .build();
        let lists = gtk::Box::new(gtk::Orientation::Vertical, 0);
        lists.append(&list);
        lists.append(&finished_head);
        lists.append(&finished);
        stack.add_named(
            &gtk::ScrolledWindow::builder()
                .vexpand(true)
                .child(&lists)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .build(),
            Some("list"),
        );
        let (task_head, task_title, task_back, task_body) = sub(&stack, "task");
        let (run_head, run_title, run_back, run_body) = sub(&stack, "run");
        let said = gtk::Label::builder()
            .wrap(true)
            .xalign(0.)
            .visible(false)
            .margin_start(10)
            .margin_end(10)
            .margin_top(6)
            .margin_bottom(6)
            .css_classes(["dim-label"])
            .build();
        root.append(&said);
        let inner = Rc::new(Inner {
            view: RefCell::default(),
            shell: RefCell::default(),
            stack,
            list,
            finished,
            finished_head,
            task_title,
            task_head,
            task_back,
            task_body,
            run_title,
            run_head,
            run_back,
            run_body,
            said,
            wrap: Cell::new(true),
            drawn: RefCell::default(),
            busy: Cell::new(false),
            scene: RefCell::default(),
        });
        for back in [&inner.task_back, &inner.run_back] {
            let weak = Rc::downgrade(&inner);
            back.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    let asks = inner.view.borrow_mut().back();
                    inner.send(asks);
                    inner.draw(true);
                }
            });
        }
        let weak = Rc::downgrade(&inner);
        glib::timeout_add_seconds_local(1, move || {
            let Some(inner) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if inner.stack.is_mapped() {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0., |d| d.as_secs_f64());
                let asks = inner.view.borrow_mut().tick(now);
                inner.send(asks);
            }
            glib::ControlFlow::Continue
        });
        Self { root, inner }
    }
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn connect(&self, shell: &Rc<Shell>) {
        *self.inner.shell.borrow_mut() = Some(Rc::downgrade(shell));
        self.inner.wrap.set(
            shell.settings.current().task_log_wrap != Some(false),
        );
        *self.inner.scene.borrow_mut() = shell
            .scene
            .iter()
            .filter(|a| {
                ["task:", "run:", "bind:", "dialog:", "open-started:"]
                    .iter()
                    .any(|p| a.starts_with(p))
            })
            .cloned()
            .collect();
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        let inner = &self.inner;
        let item = shell.view.borrow().selected_chat.clone();
        let chat = shell.current_chat();
        let bot = chat
            .as_ref()
            .and_then(|c| c.bot.clone().flatten())
            .map(|b| b.name);
        let target = match (&item, bot.is_some()) {
            (Some(item), true) => Some((item.host.clone(), item.id.clone())),
            _ => None,
        };
        let busy = chat.as_ref().is_some_and(working);
        let asks = if inner.view.borrow().target() != target.as_ref() {
            inner.view.borrow_mut().show(target, bot)
        } else if inner.busy.get() && !busy {
            inner.view.borrow_mut().refresh()
        } else {
            Vec::new()
        };
        inner.busy.set(busy);
        inner.send(asks);
        inner.draw(false);
    }
}

impl Inner {
    fn shell(&self) -> Option<Rc<Shell>> {
        self.shell.borrow().as_ref()?.upgrade()
    }

    fn send(self: &Rc<Self>, asks: Vec<Ask>) {
        let Some(shell) = self.shell() else { return };
        for ask in asks {
            let weak = Rc::downgrade(self);
            let token = ask.token;
            let request = ask.request;
            host_ask::send(
                &shell.network,
                &ask.host,
                move |client| async move { request.send(&client).await },
                move |reply| {
                    let reply = reply.unwrap_or_else(core::TaskReply::Error);
                    if let Some(inner) = weak.upgrade() {
                        let asks = inner.view.borrow_mut().took(token, reply);
                        inner.send(asks);
                        inner.draw(false);
                    }
                },
            );
        }
    }

    /// A chat's title on the Bot's host, if it lists it (a run's Started rows and its log's cards).
    fn chat_name(&self, id: &str) -> Option<(String, Dot)> {
        let shell = self.shell()?;
        let host = self.view.borrow().target()?.0.clone();
        shell.network.read(|app| {
            let chat = app
                .hosts
                .remotes
                .get(&host)?
                .chats
                .iter()
                .find(|c| c.id == id)?;
            let dot = match Dot::of(chat, false) {
                Dot::Working => Dot::Working,
                Dot::Waiting => Dot::Waiting,
                _ => Dot::Done,
            };
            Some((chat_title(chat), dot))
        })
    }

    /// The page drawn from the view (each part again only when what it shows changed).
    fn draw(self: &Rc<Self>, force: bool) {
        let key = {
            use std::hash::{Hash, Hasher};
            let v = self.view.borrow();
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!(
                "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
                v.shown,
                v.tasks,
                v.inline,
                v.task,
                v.runs,
                v.run,
                v.log.len(),
                v.said
            )
            .hash(&mut h);
            self.wrap.get().hash(&mut h);
            h.finish()
        };
        if !force && *self.drawn.borrow() == Some(key) {
            return;
        }
        *self.drawn.borrow_mut() = Some(key);
        let shown = self.view.borrow().shown;
        match &self.view.borrow().said {
            Some((line, tip)) => {
                self.said.set_label(line);
                self.said.set_tooltip_text(tip.as_deref());
                self.said.set_visible(true);
            }
            None => self.said.set_visible(false),
        }
        self.draw_list();
        self.draw_task();
        self.draw_run();
        self.stack.set_visible_child_name(match shown {
            Shown::List => "list",
            Shown::Task => "task",
            Shown::Run => "run",
        });
        self.act_scene();
    }

    /// What the scenes ask, once the data it needs is in.
    fn act_scene(self: &Rc<Self>) {
        let Some(ask) = self.scene.borrow().first().cloned() else {
            return;
        };
        if let Some(n) = ask.strip_prefix("open-started:") {
            // (the run's Nth Started row clicked, once it lists the chats it started: that chat opened)
            let run = self.view.borrow().run.clone();
            let host = self.view.borrow().target().map(|t| t.0.clone());
            let listed: Vec<String> = run
                .and_then(|r| r.chats)
                .unwrap_or_default()
                .into_iter()
                .filter(|c| self.chat_name(c).is_some())
                .collect();
            if let (Some(id), Some(host), Some(shell)) = (
                listed.get(n.parse::<usize>().unwrap_or(0)).cloned(),
                host,
                self.shell(),
            ) {
                self.scene.borrow_mut().remove(0);
                let shell = shell.clone();
                glib::timeout_add_local_once(Duration::from_millis(800), move || {
                    shell.open(client_core::state::HostItem { host, id });
                });
            }
            return;
        }
        let (ok, asks) = {
            let mut v = self.view.borrow_mut();
            if let Some(name) = ask.strip_prefix("task:") {
                match v
                    .tasks
                    .iter()
                    .find(|t| t.name == name)
                    .map(|t| t.id.clone())
                {
                    Some(id) => (true, v.open_task(&id)),
                    None => (false, Vec::new()),
                }
            } else if let Some(name) = ask.strip_prefix("run:") {
                let run = v
                    .tasks
                    .iter()
                    .find(|t| t.name == name)
                    .and_then(|t| t.last.clone())
                    .or_else(|| {
                        v.inline
                            .iter()
                            .find(|r| r.name.as_deref() == Some(name))
                            .cloned()
                    });
                match run {
                    Some(run) => (true, v.open_run(run)),
                    None => (false, Vec::new()),
                }
            } else if v.task.is_some() && (v.shown == Shown::Task) && !v.runs.is_empty()
                || ask.starts_with("dialog:run") && v.task.is_some()
            {
                (true, Vec::new())
            } else {
                (false, Vec::new())
            }
        };
        if !ok {
            return;
        }
        self.scene.borrow_mut().remove(0);
        self.send(asks);
        let task = self.view.borrow().task.clone();
        if let (Some(name), Some(task)) = (ask.strip_prefix("bind:"), task.clone()) {
            if let Some(v) = task.variables().iter().find(|v| v.name == name).cloned() {
                self.bind(&task, &v);
            }
        } else if let (Some(kind), Some(task)) = (ask.strip_prefix("dialog:"), task) {
            match kind {
                "change" => self.change(&task),
                "inputs" => self.edit_form(&task),
                "trigger" => self.add_trigger(&task),
                "run" => self.run_form(&task),
                "delete" => self.delete(&task),
                _ => {}
            }
        }
    }

    fn draw_list(self: &Rc<Self>) {
        widgets::clear(&self.list);
        let v = self.view.borrow();
        for t in &v.tasks {
            let row = adw::ActionRow::builder()
                .title(t.title())
                .use_markup(false)
                .activatable(true)
                .build();
            row.add_prefix(&status_icon(t.last.as_ref().map(|r| r.status.as_str())));
            if let Some(tip) = t.warnings_said() {
                row.add_suffix(&warning_icon(Some(&tip)));
            }
            let on = gtk::Switch::builder()
                .active(!t.paused.unwrap_or(false))
                .valign(gtk::Align::Center)
                .tooltip_text(say("tasks.turn_off", &[]))
                .build();
            let (weak, task) = (Rc::downgrade(self), t.clone());
            on.connect_active_notify(move |sw| {
                if let Some(inner) = weak.upgrade() {
                    let asks = inner
                        .view
                        .borrow_mut()
                        .save(&task, TaskChange::Paused(!sw.is_active()));
                    inner.send(asks);
                }
            });
            row.add_suffix(&on);
            let run = flat("media-playback-start-symbolic", &say("tasks.run", &[]));
            let (weak, task) = (Rc::downgrade(self), t.clone());
            run.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.start(&task);
                }
            });
            row.add_suffix(&run);
            let (weak, id) = (Rc::downgrade(self), t.id.clone());
            row.connect_activated(move |_| {
                if let Some(inner) = weak.upgrade() {
                    let asks = inner.view.borrow_mut().open_task(&id);
                    inner.send(asks);
                    inner.draw(true);
                }
            });
            self.list.append(&row);
        }
        for r in v.inline_going() {
            self.list.append(&self.run_row(&core::run_title(r, None), r, &v, false));
        }
        widgets::clear(&self.finished);
        let done = v.finished();
        self.finished.set_visible(!done.is_empty());
        self.finished_head.set_visible(!done.is_empty());
        // ("No tasks" only when there's nothing at all: finished runs alone show without it)
        self.list
            .set_visible(done.is_empty() || !v.tasks.is_empty() || v.inline_going().next().is_some());
        for (title, r) in &done {
            self.finished.append(&self.run_row(title, r, &v, true));
        }
    }

    /// A run's row: its state's icon, what it does, when it started (or, finished, when it ended); a click opens
    /// the run, and a finished run asked for from a chat has a button that opens that chat.
    fn run_row(self: &Rc<Self>, title: &str, r: &core::Run, v: &TasksView, finished: bool) -> adw::ActionRow {
        let row = adw::ActionRow::builder()
            .title(title)
            .use_markup(false)
            .activatable(true)
            .build();
        row.add_prefix(&status_icon(Some(&r.status)));
        row.add_suffix(&dim(&if finished {
            core::ended_at(r, v.clock.as_ref())
        } else {
            core::ran_at(r, v.clock.as_ref(), true)
        }));
        if finished
            && let Some(from) = r.from.clone().filter(|f| !f.is_empty())
        {
            let jump = flat("go-jump-symbolic", &say("tasks.open_from", &[]));
            let weak = Rc::downgrade(self);
            jump.connect_clicked(move |_| {
                let Some(inner) = weak.upgrade() else { return };
                // (the view's borrow let go before opening: open redraws this panel)
                let host = inner.view.borrow().target().map(|t| t.0.clone());
                if let (Some(shell), Some(host)) = (inner.shell(), host) {
                    shell.open(client_core::state::HostItem {
                        host,
                        id: from.clone(),
                    });
                }
            });
            row.add_suffix(&jump);
        }
        let (weak, run) = (Rc::downgrade(self), r.clone());
        row.connect_activated(move |_| {
            if let Some(inner) = weak.upgrade() {
                let asks = inner.view.borrow_mut().open_run(run.clone());
                inner.send(asks);
                inner.draw(true);
            }
        });
        row
    }

    fn start(self: &Rc<Self>, task: &Task) {
        let (form, asks) = self.view.borrow_mut().start(task);
        if form {
            self.run_form(task);
        }
        self.send(asks);
    }

    fn group(&self, title: &str, suffix: Option<gtk::Button>) -> gtk::Box {
        let g = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        head.append(
            &gtk::Label::builder()
                .label(title)
                .xalign(0.)
                .hexpand(true)
                .css_classes(["heading"])
                .build(),
        );
        if let Some(s) = suffix {
            head.append(&s);
        }
        g.append(&head);
        self.task_body.append(&g);
        g
    }

    fn draw_task(self: &Rc<Self>) {
        clear(&self.task_body);
        while let Some(c) = self.task_head.last_child() {
            if c == self.task_title.clone().upcast::<gtk::Widget>() {
                break;
            }
            self.task_head.remove(&c);
        }
        let v = self.view.borrow();
        let Some(t) = v.task.clone() else { return };
        self.task_title.set_label(&t.title());
        self.task_back
            .set_tooltip_text(Some(&say("tasks.title", &[])));
        let button = |icon: &str, tip: &str, f: fn(&Rc<Inner>, &Task)| {
            let b = flat(icon, tip);
            let (weak, task) = (Rc::downgrade(self), t.clone());
            b.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    f(&inner, &task);
                }
            });
            self.task_head.append(&b);
        };
        button(
            "media-playback-start-symbolic",
            &say("tasks.run", &[]),
            |i, t| i.start(t),
        );
        button(
            "document-edit-symbolic",
            &say("tasks.change", &[]),
            |i, t| i.change(t),
        );
        button("user-trash-symbolic", &say("common.delete", &[]), |i, t| {
            i.delete(t)
        });
        // (notify: none for a task given to its Bot as a turn)
        if t.runtime != "bot" {
            let lb = listbox();
            lb.set_margin_top(2);
            for (notify_exit, title, active) in [
                (
                    false,
                    say("tasks.notify_failure", &[]),
                    t.notify_failure.unwrap_or(true),
                ),
                (
                    true,
                    say("tasks.notify_exit", &[]),
                    t.notify_exit.unwrap_or(false),
                ),
            ] {
                let row = adw::SwitchRow::builder()
                    .title(title)
                    .use_markup(false)
                    .active(active)
                    .build();
                let (weak, task) = (Rc::downgrade(self), t.clone());
                row.connect_active_notify(move |r| {
                    if let Some(inner) = weak.upgrade() {
                        let change = if notify_exit {
                            TaskChange::NotifyExit(r.is_active())
                        } else {
                            TaskChange::NotifyFailure(r.is_active())
                        };
                        let asks = inner.view.borrow_mut().save(&task, change);
                        inner.send(asks);
                    }
                });
                lb.append(&row);
            }
            self.task_body.append(&lb);
        }
        // triggers
        let add = flat("list-add-symbolic", &say("tasks.add_trigger", &[]));
        let (weak, task) = (Rc::downgrade(self), t.clone());
        add.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.add_trigger(&task);
            }
        });
        let g = self.group(&say("tasks.triggers", &[]), Some(add));
        let home = self.shell().and_then(|s| {
            let host = v.target()?.0.clone();
            s.network
                .read(|app| app.hosts.remotes.get(&host)?.info.as_ref()?.home.clone())
        });
        if t.triggers().is_empty() {
            g.append(&dim(&say("tasks.by_hand", &[])));
        } else {
            let lb = listbox();
            for tr in t.triggers() {
                let row = adw::ActionRow::builder()
                    .title(core::trigger_said(tr, home.as_deref()))
                    .use_markup(false)
                    .build();
                if let Some(icon) = core::kind_icon(&tr.kind) {
                    row.add_prefix(&gtk::Image::from_icon_name(crate::widgets::themed_icon(
                        icon,
                        if icon == "vcs-branch-symbolic" {
                            "media-playlist-shuffle-symbolic"
                        } else {
                            icon
                        },
                    )));
                }
                if let Some(error) = &tr.error {
                    row.add_suffix(&warning_icon(Some(error)));
                }
                let remove = flat("list-remove-symbolic", &say("tasks.remove_trigger", &[]));
                let (weak, task, id) = (Rc::downgrade(self), t.clone(), tr.id.clone());
                remove.connect_clicked(move |_| {
                    if let Some(inner) = weak.upgrade() {
                        let left: Vec<core::Trigger> = task
                            .triggers()
                            .iter()
                            .filter(|x| x.id != id)
                            .cloned()
                            .collect();
                        let asks = inner
                            .view
                            .borrow_mut()
                            .save(&task, TaskChange::Triggers(left));
                        inner.send(asks);
                    }
                });
                row.add_suffix(&remove);
                lb.append(&row);
            }
            g.append(&lb);
        }
        // inputs
        let change = flat("document-edit-symbolic", &say("tasks.change", &[]));
        let (weak, task) = (Rc::downgrade(self), t.clone());
        change.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.edit_form(&task);
            }
        });
        let g = self.group(&say("signal_card.inputs", &[]), Some(change));
        if t.form().is_empty() {
            g.append(&dim(&say("signal_card.no_inputs", &[])));
        } else {
            let lb = listbox();
            for f in t.form() {
                let row = adw::ActionRow::builder()
                    .title(f.title())
                    .use_markup(false)
                    .build();
                row.add_suffix(&dim(&core::field_type(&f.kind)));
                lb.append(&row);
            }
            g.append(&lb);
        }
        // variables
        if !t.variables().is_empty() {
            let g = self.group(&say("tasks.variables", &[]), None);
            let lb = listbox();
            for var in t.variables() {
                let b = t.binding(&var.name);
                let row = adw::ActionRow::builder()
                    .title(&var.name)
                    .use_markup(false)
                    .activatable(true)
                    .build();
                row.set_tooltip_text(var.description.as_deref());
                if let (Some(w), Some(_)) = (t.warning(&var.name), b) {
                    row.add_suffix(&warning_icon(Some(w)));
                }
                let said = dim(&core::bound_text(b));
                said.set_ellipsize(pango::EllipsizeMode::End);
                said.set_max_width_chars(28);
                if let Some(b) = b
                    && b.label.as_ref().is_some_and(|l| *l != b.value)
                {
                    said.set_tooltip_text(Some(&b.value));
                }
                row.add_suffix(&said);
                let (weak, task, var) = (Rc::downgrade(self), t.clone(), var.clone());
                row.connect_activated(move |_| {
                    if let Some(inner) = weak.upgrade() {
                        inner.bind(&task, &var);
                    }
                });
                lb.append(&row);
            }
            g.append(&lb);
        }
        // runs
        let g = self.group(&say("tasks.runs", &[]), None);
        if v.runs.is_empty() {
            g.append(&dim(&say("tasks.no_runs", &[])));
        } else {
            let lb = listbox();
            for r in &v.runs {
                let row = adw::ActionRow::builder()
                    .title(core::ran_at(r, v.clock.as_ref(), true))
                    .use_markup(false)
                    .activatable(true)
                    .build();
                row.add_prefix(&status_icon(Some(&r.status)));
                if let Some(icon) = core::kind_icon(&r.kind) {
                    row.add_suffix(&gtk::Image::from_icon_name(crate::widgets::themed_icon(
                        icon,
                        if icon == "vcs-branch-symbolic" {
                            "media-playlist-shuffle-symbolic"
                        } else {
                            icon
                        },
                    )));
                }
                let version = dim(r.version.as_deref().unwrap_or(""));
                version.add_css_class("mono");
                row.add_suffix(&version);
                let (weak, run) = (Rc::downgrade(self), r.clone());
                row.connect_activated(move |_| {
                    if let Some(inner) = weak.upgrade() {
                        let asks = inner.view.borrow_mut().open_run(run.clone());
                        inner.send(asks);
                        inner.draw(true);
                    }
                });
                lb.append(&row);
            }
            g.append(&lb);
        }
    }

    fn draw_run(self: &Rc<Self>) {
        clear(&self.run_body);
        while let Some(c) = self.run_head.last_child() {
            if c == self.run_title.clone().upcast::<gtk::Widget>() {
                break;
            }
            self.run_head.remove(&c);
        }
        let v = self.view.borrow();
        let Some(r) = v.run.clone() else { return };
        let name = r
            .name
            .clone()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| say("tasks.task", &[]));
        self.run_title.set_label(&format!(
            "{name} · {}",
            core::ran_at(&r, v.clock.as_ref(), false)
        ));
        self.run_back.set_tooltip_text(Some(&name));
        let wrap = gtk::ToggleButton::builder()
            .icon_name("baude-wrap-symbolic")
            .tooltip_text(say("code_view.wrap", &[]))
            .active(self.wrap.get())
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let weak = Rc::downgrade(self);
        wrap.connect_toggled(move |b| {
            if let Some(inner) = weak.upgrade() {
                inner.wrap.set(b.is_active());
                if let Some(shell) = inner.shell() {
                    let on = b.is_active();
                    let _ = shell.settings.update(|s| s.task_log_wrap = Some(on));
                }
                let inner2 = inner.clone();
                glib::idle_add_local_once(move || inner2.draw(true));
            }
        });
        self.run_head.append(&wrap);
        if core::going(&r.status) {
            let stop = flat("media-playback-stop-symbolic", &say("common.stop", &[]));
            let (weak, run) = (Rc::downgrade(self), r.clone());
            stop.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    let asks = inner.view.borrow_mut().stop(&run);
                    inner.send(asks);
                }
            });
            self.run_head.append(&stop);
        }
        // its state, why it failed, what started it, how long it took (its version under the pointer)
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        line.append(&status_icon(Some(&r.status)));
        let facts = dim(&core::run_facts(&r));
        facts.set_wrap(true);
        line.append(&facts);
        line.set_tooltip_text(r.version.as_deref());
        self.run_body.append(&line);
        let chats: Vec<(String, String, Dot)> = r
            .chats
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|c| {
                let (title, dot) = self.chat_name(&c)?;
                Some((c, title, dot))
            })
            .collect();
        if !chats.is_empty() {
            let g = gtk::Box::new(gtk::Orientation::Vertical, 6);
            g.append(
                &gtk::Label::builder()
                    .label(say("tasks.started_chats", &[]))
                    .xalign(0.)
                    .css_classes(["heading"])
                    .build(),
            );
            let lb = listbox();
            for (id, title, dot) in chats {
                let row = adw::ActionRow::builder()
                    .title(title)
                    .use_markup(false)
                    .activatable(true)
                    .build();
                row.add_prefix(
                    &gtk::Image::builder()
                        .icon_name("baude-dot-symbolic")
                        .valign(gtk::Align::Center)
                        .css_classes(["status-dot", dot.css()])
                        .build(),
                );
                row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                let weak = Rc::downgrade(self);
                row.connect_activated(move |_| {
                    if let Some(inner) = weak.upgrade()
                        && let Some(shell) = inner.shell()
                        && let Some((host, _)) = inner.view.borrow().target().cloned()
                    {
                        shell.open(client_core::state::HostItem {
                            host,
                            id: id.clone(),
                        });
                    }
                });
                lb.append(&row);
            }
            g.append(&lb);
            self.run_body.append(&g);
        }
        let names = |id: &str| self.chat_name(id).map(|(t, _)| t);
        let (parts, output) = core::log_parts(&v.log, v.bot.as_deref(), &names);
        let spoke = parts.iter().any(|p| matches!(p, core::Part::Said(_)));
        for part in parts {
            let w: gtk::Widget = match part {
                core::Part::Said(text) => crate::chat::markdown(&text).upcast(),
                core::Part::Warning(text) => {
                    let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                    b.append(&warning_icon(None));
                    b.append(
                        &gtk::Label::builder()
                            .label(text)
                            .xalign(0.)
                            .wrap(true)
                            .selectable(true)
                            .hexpand(true)
                            .wrap_mode(pango::WrapMode::WordChar)
                            .build(),
                    );
                    b.upcast()
                }
                core::Part::Card { head, text } => {
                    let card = gtk::Box::builder()
                        .orientation(gtk::Orientation::Vertical)
                        .spacing(4)
                        .css_classes(["card"])
                        .build();
                    let inner = gtk::Box::builder()
                        .orientation(gtk::Orientation::Vertical)
                        .spacing(4)
                        .margin_start(10)
                        .margin_end(10)
                        .margin_top(8)
                        .margin_bottom(8)
                        .build();
                    inner.append(
                        &gtk::Label::builder()
                            .label(head)
                            .xalign(0.)
                            .css_classes(["heading"])
                            .build(),
                    );
                    inner.append(
                        &gtk::Label::builder()
                            .label(text)
                            .xalign(0.)
                            .wrap(true)
                            .selectable(true)
                            .wrap_mode(pango::WrapMode::WordChar)
                            .build(),
                    );
                    card.append(&inner);
                    card.upcast()
                }
                core::Part::Line(text) => gtk::Label::builder()
                    .label(text)
                    .xalign(0.)
                    .wrap(true)
                    .selectable(true)
                    .wrap_mode(pango::WrapMode::WordChar)
                    .build()
                    .upcast(),
            };
            self.run_body.append(&w);
        }
        if output.lines > 0 {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
            for (err, text) in &output.blocks {
                let block = crate::chat::code_block("", text);
                if self.wrap.get() {
                    wrap_block(&block);
                }
                if *err {
                    error_block(&block);
                }
                column.append(&block);
            }
            let by_hand = v
                .output_set
                .as_ref()
                .filter(|(id, _)| *id == r.id)
                .map(|(_, open)| *open);
            let expander = gtk::Expander::builder()
                .label(output.label())
                .child(&column)
                .expanded(core::output_open(&r, spoke, by_hand))
                .css_classes(["task-output"])
                .build();
            let (weak, id) = (Rc::downgrade(self), r.id.clone());
            expander.connect_expanded_notify(move |e| {
                if let Some(inner) = weak.upgrade() {
                    inner.view.borrow_mut().output_set = Some((id.clone(), e.is_expanded()));
                }
            });
            self.run_body.append(&expander);
        }
    }

    // ---- dialogs

    fn alert(
        &self,
        heading: &str,
        child: &impl IsA<gtk::Widget>,
        responses: &[(&str, String, bool)],
    ) -> adw::AlertDialog {
        let fits = gtk::ScrolledWindow::builder()
            .child(child)
            .propagate_natural_height(true)
            .max_content_height(520)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .focusable(false)
            .build();
        let dlg = adw::AlertDialog::builder()
            .heading(heading)
            .extra_child(&fits)
            .close_response("cancel")
            .default_response(responses.last().map_or("cancel", |r| r.0))
            .build();
        for (id, label, suggested) in responses {
            dlg.add_response(id, label);
            if *suggested {
                dlg.set_response_appearance(id, adw::ResponseAppearance::Suggested);
            }
        }
        if let Some(shell) = self.shell() {
            dlg.present(Some(&shell.window));
        }
        dlg
    }

    fn change(self: &Rc<Self>, t: &Task) {
        let name = gtk::Entry::builder()
            .placeholder_text(say("common.name", &[]))
            .text(&t.name)
            .valign(gtk::Align::Center)
            .build();
        let dlg = self.alert(
            &say("tasks.change_heading", &[]),
            &name,
            &[
                ("cancel", say("common.cancel", &[]), false),
                ("save", say("common.save", &[]), true),
            ],
        );
        let (weak, task) = (Rc::downgrade(self), t.clone());
        dlg.connect_response(None, move |_, r| {
            if r == "save"
                && let Some(inner) = weak.upgrade()
            {
                let asks = inner
                    .view
                    .borrow_mut()
                    .save(&task, TaskChange::Name(name.text().to_string()));
                inner.send(asks);
            }
        });
    }

    fn delete(self: &Rc<Self>, t: &Task) {
        let dlg = adw::AlertDialog::builder()
            .heading(say("tasks.delete_heading", &[("name", t.title().into())]))
            .close_response("cancel")
            .default_response("cancel")
            .build();
        dlg.add_response("cancel", &say("common.cancel", &[]));
        dlg.add_response("delete", &say("common.delete", &[]));
        dlg.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let (weak, task) = (Rc::downgrade(self), t.clone());
        dlg.connect_response(None, move |_, r| {
            if r == "delete"
                && let Some(inner) = weak.upgrade()
            {
                let asks = inner.view.borrow_mut().delete(&task);
                inner.send(asks);
            }
        });
        if let Some(shell) = self.shell() {
            dlg.present(Some(&shell.window));
        }
    }

    /// Run t, its inputs filled here first, each a row as the settings have them (P488).
    fn run_form(self: &Rc<Self>, t: &Task) {
        let group = adw::PreferencesGroup::new();
        let values: Rc<RefCell<Vec<FormValue>>> = Rc::new(RefCell::new(core::form_start(t.form())));
        let entries: Rc<RefCell<Vec<gtk::Entry>>> = Rc::default();
        let dlg_cell: Rc<RefCell<Option<adw::AlertDialog>>> = Rc::default();
        let fields = t.form().to_vec();
        let check_valid = {
            let (values, dlg_cell, fields) = (values.clone(), dlg_cell.clone(), fields.clone());
            Rc::new(move || {
                let ok = core::form_valid(&fields, &values.borrow());
                if let Some(dlg) = dlg_cell.borrow().as_ref() {
                    dlg.set_response_enabled("run", ok);
                }
                ok
            })
        };
        for (i, f) in fields.iter().enumerate() {
            match f.kind.as_str() {
                "bool" => {
                    let check = gtk::CheckButton::builder()
                        .active(matches!(values.borrow()[i], FormValue::Bool(true)))
                        .valign(gtk::Align::Center)
                        .build();
                    let row = adw::ActionRow::builder()
                        .title(f.title())
                        .use_markup(false)
                        .activatable_widget(&check)
                        .build();
                    row.add_prefix(&check);
                    let values = values.clone();
                    check.connect_toggled(move |c| {
                        values.borrow_mut()[i] = FormValue::Bool(c.is_active())
                    });
                    group.add(&row);
                }
                "choice" => {
                    let choices = f.choices.clone().unwrap_or_default();
                    let model = gtk::StringList::new(
                        &choices.iter().map(String::as_str).collect::<Vec<_>>(),
                    );
                    let row = adw::ComboRow::builder()
                        .title(f.title())
                        .use_markup(false)
                        .model(&model)
                        .build();
                    if let FormValue::Choice(c) = &values.borrow()[i]
                        && let Some(at) = choices.iter().position(|x| x == c)
                    {
                        row.set_selected(at as u32);
                    }
                    let values = values.clone();
                    row.connect_selected_notify(move |r| {
                        values.borrow_mut()[i] = FormValue::Choice(
                            choices
                                .get(r.selected() as usize)
                                .cloned()
                                .unwrap_or_default(),
                        );
                    });
                    group.add(&row);
                }
                _ => {
                    let number = f.kind == "number";
                    let entry = gtk::Entry::builder()
                        .valign(gtk::Align::Center)
                        .width_request(150)
                        .hexpand(false)
                        .text(core::default_text(f))
                        .input_purpose(if number {
                            gtk::InputPurpose::Number
                        } else {
                            gtk::InputPurpose::FreeForm
                        })
                        .build();
                    let row = adw::ActionRow::builder()
                        .title(f.title())
                        .use_markup(false)
                        .activatable_widget(&entry)
                        .build();
                    row.add_suffix(&entry);
                    let field = f.clone();
                    let mark = move |e: &gtk::Entry| {
                        if number && !core::number_valid(&field, &e.text()) {
                            e.add_css_class("error");
                        } else {
                            e.remove_css_class("error");
                        }
                    };
                    mark(&entry);
                    let (values, check) = (values.clone(), check_valid.clone());
                    entry.connect_changed(move |e| {
                        values.borrow_mut()[i] = FormValue::Text(e.text().to_string());
                        mark(e);
                        check();
                    });
                    entries.borrow_mut().push(entry);
                    group.add(&row);
                }
            }
        }
        let dlg = self.alert(
            &say("tasks.run_heading", &[("name", t.name.as_str().into())]),
            &group,
            &[
                ("cancel", say("common.cancel", &[]), false),
                ("run", say("tasks.run", &[]), true),
            ],
        );
        dlg.set_size_request(420, -1);
        *dlg_cell.borrow_mut() = Some(dlg.clone());
        check_valid();
        let (weak, task) = (Rc::downgrade(self), t.clone());
        let run = Rc::new(move |values: &[FormValue]| {
            if let Some(inner) = weak.upgrade() {
                let inputs = core::form_inputs(task.form(), values);
                let asks = inner.view.borrow_mut().run_with(&task, inputs);
                inner.send(asks);
            }
        });
        let (r, v) = (run.clone(), values.clone());
        dlg.connect_response(None, move |_, resp| {
            if resp == "run" {
                r(&v.borrow());
            }
        });
        for entry in entries.borrow().iter() {
            let (r, v, check, d) = (
                run.clone(),
                values.clone(),
                check_valid.clone(),
                dlg.clone(),
            );
            entry.connect_activate(move |_| {
                if check() {
                    d.close();
                    r(&v.borrow());
                }
            });
        }
    }

    /// A trigger added to t: a schedule or a git push, and which of its payload's keys fills each input.
    fn add_trigger(self: &Rc<Self>, t: &Task) {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let kind = gtk::DropDown::from_strings(&[
            &say("tasks.schedule", &[]),
            &say("tasks.git_push", &[]),
        ]);
        column.append(&kind);
        let sched = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let how =
            gtk::DropDown::from_strings(&[&say("tasks.every", &[]), &say("tasks.at_a_time", &[])]);
        sched.append(&how);
        let every = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let amount = gtk::SpinButton::with_range(1., (core::MAX_EVERY / 60) as f64, 1.);
        amount.set_value(1.);
        let unit =
            gtk::DropDown::from_strings(&[&say("tasks.minutes", &[]), &say("tasks.hours", &[])]);
        unit.set_selected(1);
        let a = amount.clone();
        unit.connect_selected_notify(move |u| {
            if u.selected() == 1 {
                a.set_range(1., (core::MAX_EVERY / 60) as f64);
            } else {
                a.set_range(core::MIN_EVERY as f64, core::MAX_EVERY as f64);
            }
        });
        every.append(&amount);
        every.append(&unit);
        sched.append(&every);
        let daily = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let zone = self
            .view
            .borrow()
            .clock
            .as_ref()
            .and_then(|c| c.zone.clone());
        daily.append(
            &gtk::Label::builder()
                .label(match zone {
                    Some(z) => say("tasks.times_in", &[("zone", z.into())]),
                    None => say("tasks.host_clock", &[]),
                })
                .xalign(0.)
                .build(),
        );
        let at = gtk::Entry::builder()
            .placeholder_text("HH:MM")
            .text("09:00")
            .max_width_chars(6)
            .build();
        daily.append(&at);
        let days_row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let days: Vec<gtk::ToggleButton> = core::day_names()
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let b = gtk::ToggleButton::builder().label(d).active(i < 5).build();
                days_row.append(&b);
                b
            })
            .collect();
        daily.append(&days_row);
        sched.append(&daily);
        column.append(&sched);
        let push = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let repo = gtk::Entry::builder()
            .placeholder_text(say("tasks.repo", &[]))
            .build();
        let branch = gtk::Entry::builder()
            .placeholder_text(say("lookup.branch", &[]))
            .text("main")
            .build();
        push.append(
            &gtk::Label::builder()
                .label(say("tasks.repo", &[]))
                .xalign(0.)
                .build(),
        );
        push.append(&repo);
        push.append(
            &gtk::Label::builder()
                .label(say("lookup.branch", &[]))
                .xalign(0.)
                .build(),
        );
        push.append(&branch);
        column.append(&push);
        let fills_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        column.append(&fills_box);
        let fills: Rc<RefCell<Vec<(String, gtk::DropDown, &'static [&'static str])>>> =
            Rc::default();
        let form = t.form().to_vec();
        let shown = {
            let (kind, how, sched, push, every, daily, fills_box, fills) = (
                kind.clone(),
                how.clone(),
                sched.clone(),
                push.clone(),
                every.clone(),
                daily.clone(),
                fills_box.clone(),
                fills.clone(),
            );
            Rc::new(move || {
                let k = if kind.selected() == 1 {
                    "git_push"
                } else {
                    "schedule"
                };
                sched.set_visible(k == "schedule");
                push.set_visible(k == "git_push");
                every.set_visible(how.selected() == 0);
                daily.set_visible(how.selected() == 1);
                clear(&fills_box);
                fills.borrow_mut().clear();
                if !form.is_empty() {
                    fills_box.append(
                        &gtk::Label::builder()
                            .label(say("tasks.fills", &[]))
                            .xalign(0.)
                            .css_classes(["heading"])
                            .build(),
                    );
                }
                let keys = core::payload(k);
                for f in &form {
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    row.append(
                        &gtk::Label::builder()
                            .label(say("tasks.fills_field", &[("field", f.title().into())]))
                            .xalign(0.)
                            .hexpand(true)
                            .build(),
                    );
                    let mut names = vec![say("tasks.nothing", &[])];
                    names.extend(keys.iter().map(|k| k.to_string()));
                    let dd = gtk::DropDown::from_strings(
                        &names.iter().map(String::as_str).collect::<Vec<_>>(),
                    );
                    if let Some(at) = keys.iter().position(|k| *k == f.name) {
                        dd.set_selected(at as u32 + 1);
                    }
                    row.append(&dd);
                    fills_box.append(&row);
                    fills.borrow_mut().push((f.name.clone(), dd, keys));
                }
            })
        };
        for dd in [&kind, &how] {
            let s = shown.clone();
            dd.connect_selected_notify(move |_| s());
        }
        shown();
        let dlg = self.alert(
            &say("tasks.trigger_heading", &[]),
            &column,
            &[
                ("cancel", say("common.cancel", &[]), false),
                ("save", say("common.save", &[]), true),
            ],
        );
        let (weak, task) = (Rc::downgrade(self), t.clone());
        dlg.connect_response(None, move |_, r| {
            if r != "save" {
                return;
            }
            let Some(inner) = weak.upgrade() else { return };
            let new = if kind.selected() == 1 {
                NewTrigger::Push {
                    repo: repo.text().to_string(),
                    branch: branch.text().to_string(),
                }
            } else if how.selected() == 0 {
                NewTrigger::Every(amount.value() as i64 * if unit.selected() == 1 { 60 } else { 1 })
            } else {
                NewTrigger::At {
                    at: at.text().to_string(),
                    days: days
                        .iter()
                        .enumerate()
                        .filter(|(_, b)| b.is_active())
                        .map(|(i, _)| i as i64)
                        .collect(),
                }
            };
            let map: BTreeMap<String, String> = fills
                .borrow()
                .iter()
                .filter(|(_, dd, _)| dd.selected() > 0)
                .map(|(n, dd, keys)| (n.clone(), keys[dd.selected() as usize - 1].to_owned()))
                .collect();
            let mut all: Vec<core::Trigger> = task.triggers().to_vec();
            all.push(core::Trigger::from_new(&new, &map));
            let asks = inner
                .view
                .borrow_mut()
                .save(&task, TaskChange::Triggers(all));
            inner.send(asks);
        });
    }

    /// t's inputs changed: each a name, a type, its choices and its default.
    fn edit_form(self: &Rc<Self>, t: &Task) {
        type Row = (gtk::Box, gtk::Entry, gtk::DropDown, gtk::Entry, gtk::Entry);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let fields = gtk::Box::new(gtk::Orientation::Vertical, 12);
        column.append(&fields);
        let rows: Rc<RefCell<Vec<Row>>> = Rc::default();
        let types = core::field_types();
        let add: Rc<dyn Fn(Option<&core::Field>)> = {
            let (fields, rows, types) = (fields.clone(), rows.clone(), types.clone());
            Rc::new(move |f| {
                let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                let name = gtk::Entry::builder()
                    .placeholder_text(say("common.name", &[]))
                    .text(f.map_or("", |f| f.name.as_str()))
                    .hexpand(true)
                    .build();
                let kind = gtk::DropDown::from_strings(
                    &types.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(),
                );
                let at = types
                    .iter()
                    .position(|(k, _)| Some(*k) == f.map(|f| f.kind.as_str()))
                    .unwrap_or(0);
                kind.set_selected(at as u32);
                line.append(&name);
                line.append(&kind);
                let choices = gtk::Entry::builder()
                    .placeholder_text(say("tasks.choices", &[]))
                    .text(
                        f.and_then(|f| f.choices.clone())
                            .unwrap_or_default()
                            .join(", "),
                    )
                    .build();
                let default = gtk::Entry::builder()
                    .placeholder_text(say("meta_settings.effort_default", &[]))
                    .text(f.map(core::default_text).unwrap_or_default())
                    .build();
                let remove = flat("list-remove-symbolic", &say("tasks.remove_input", &[]));
                let (fields2, rows2, card2) = (fields.clone(), rows.clone(), card.clone());
                remove.connect_clicked(move |_| {
                    rows2.borrow_mut().retain(|r: &Row| r.0 != card2);
                    fields2.remove(&card2);
                });
                line.append(&remove);
                card.append(&line);
                card.append(&choices);
                card.append(&default);
                let c = choices.clone();
                kind.connect_selected_notify(move |k| c.set_visible(k.selected() == 3));
                choices.set_visible(kind.selected() == 3);
                fields.append(&card);
                rows.borrow_mut().push((card, name, kind, choices, default));
            })
        };
        for f in t.form() {
            add(Some(f));
        }
        let more = gtk::Button::builder()
            .label(say("tasks.add_input", &[]))
            .halign(gtk::Align::Start)
            .build();
        let a = add.clone();
        more.connect_clicked(move |_| a(None));
        column.append(&more);
        let dlg = self.alert(
            &say("tasks.inputs_heading", &[]),
            &column,
            &[
                ("cancel", say("common.cancel", &[]), false),
                ("save", say("common.save", &[]), true),
            ],
        );
        let (weak, task) = (Rc::downgrade(self), t.clone());
        dlg.connect_response(None, move |_, r| {
            if r != "save" {
                return;
            }
            let Some(inner) = weak.upgrade() else { return };
            let given: Vec<(String, String, String, String)> = rows
                .borrow()
                .iter()
                .map(|(_, name, kind, choices, default)| {
                    (
                        name.text().to_string(),
                        types[kind.selected() as usize].0.to_owned(),
                        choices.text().to_string(),
                        default.text().to_string(),
                    )
                })
                .collect();
            let asks = inner
                .view
                .borrow_mut()
                .save(&task, TaskChange::Form(core::form_fields(&given)));
            inner.send(asks);
        });
    }

    /// t's variable bound: to one of what its host has of its type (each word typed found in its name or where it is),
    /// picked from the list under what's typed, or to whatever's typed; a model's effort beside it. Clear unbinds it.
    fn bind(self: &Rc<Self>, t: &Task, var: &core::Variable) {
        let bound = t.binding(&var.name).cloned();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let entry = gtk::Entry::builder()
            .placeholder_text(core::variable_type(&var.kind))
            .hexpand(true)
            .text(
                bound
                    .as_ref()
                    .map(|b| {
                        core::bound_text(Some(&core::Binding {
                            effort: None,
                            ..b.clone()
                        }))
                    })
                    .unwrap_or_default(),
            )
            .build();
        column.append(&entry);
        let listed = listbox();
        let scroll = gtk::ScrolledWindow::builder()
            .child(&listed)
            .propagate_natural_height(true)
            .max_content_height(260)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .visible(false)
            .build();
        column.append(&scroll);
        let effort_row = gtk::Box::builder()
            .spacing(8)
            .visible(var.kind == "model")
            .build();
        effort_row.append(
            &gtk::Label::builder()
                .label(say("meta_settings.effort", &[]))
                .xalign(0.)
                .hexpand(true)
                .build(),
        );
        let effort = gtk::DropDown::from_strings(&[&say("meta_settings.effort_default", &[])]);
        effort_row.append(&effort);
        column.append(&effort_row);
        let picked: Rc<RefCell<Option<Binding>>> = Rc::new(RefCell::new(bound.clone()));
        let efforts: Rc<RefCell<Vec<String>>> = Rc::default();
        let set_efforts = {
            let (efforts, effort, picked) = (efforts.clone(), effort.clone(), picked.clone());
            Rc::new(move |levels: Vec<String>| {
                let mut levels = levels;
                let have = picked.borrow().as_ref().and_then(|p| p.effort.clone());
                if let Some(h) = &have
                    && !levels.contains(h)
                {
                    levels.push(h.clone());
                }
                let mut names = vec![say("meta_settings.effort_default", &[])];
                names.extend(levels.iter().cloned());
                effort.set_model(Some(&gtk::StringList::new(
                    &names.iter().map(String::as_str).collect::<Vec<_>>(),
                )));
                effort.set_selected(
                    have.and_then(|h| levels.iter().position(|l| *l == h))
                        .map_or(0, |i| i as u32 + 1),
                );
                *efforts.borrow_mut() = levels;
            })
        };
        set_efforts(Vec::new());
        let fill: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
        let f = {
            let (inner, listed, scroll, entry, picked, fill_ref, set_efforts) = (
                Rc::downgrade(self),
                listed.clone(),
                scroll.clone(),
                entry.clone(),
                picked.clone(),
                fill.clone(),
                set_efforts.clone(),
            );
            Rc::new(move || {
                let Some(inner) = inner.upgrade() else { return };
                widgets::clear(&listed);
                let text = entry.text().to_string();
                let mut words: Vec<String> = text
                    .to_lowercase()
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect();
                let picked_now = picked.borrow().clone();
                if picked_now
                    .as_ref()
                    .is_some_and(|p| core::bound_label(p) == text)
                {
                    words.clear();
                }
                let choices = inner
                    .view
                    .borrow()
                    .choices
                    .as_ref()
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default();
                let hits: Vec<core::Choice> = choices
                    .into_iter()
                    .filter(|c| core::matches(c, &words))
                    .take(100)
                    .collect();
                for c in &hits {
                    let row = adw::ActionRow::builder()
                        .title(c.shown())
                        .use_markup(false)
                        .activatable(true)
                        .build();
                    if picked_now
                        .as_ref()
                        .is_some_and(|p| p.value == c.binding.value)
                    {
                        row.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
                    }
                    if let Some(d) = &c.detail {
                        let l = dim(d);
                        l.set_ellipsize(pango::EllipsizeMode::End);
                        l.set_max_width_chars(24);
                        row.add_suffix(&l);
                    }
                    let (picked, entry, c2, fill_ref, set_efforts) = (
                        picked.clone(),
                        entry.clone(),
                        c.clone(),
                        fill_ref.clone(),
                        set_efforts.clone(),
                    );
                    row.connect_activated(move |_| {
                        *picked.borrow_mut() = Some(c2.binding.clone());
                        entry.set_text(&c2.shown());
                        set_efforts(c2.efforts.clone().unwrap_or_default());
                        if let Some(f) = fill_ref.borrow().clone() {
                            f();
                        }
                    });
                    listed.append(&row);
                }
                scroll.set_visible(!hits.is_empty());
            })
        };
        *fill.borrow_mut() = Some(f.clone());
        let (picked2, f2) = (picked.clone(), f.clone());
        entry.connect_changed(move |e| {
            if picked2
                .borrow()
                .as_ref()
                .is_some_and(|p| core::bound_label(p) != e.text().as_str())
            {
                *picked2.borrow_mut() = None;
            }
            f2();
        });
        let asks = self.view.borrow_mut().choices_for(&var.kind);
        // (the choices, once they're in: the list filled, the bound one's efforts offered)
        for ask in asks {
            let Some(shell) = self.shell() else { break };
            let (weak, token, request, f3, set_efforts, bound_match) = (
                Rc::downgrade(self),
                ask.token,
                ask.request,
                f.clone(),
                set_efforts.clone(),
                bound.clone(),
            );
            host_ask::send(
                &shell.network,
                &ask.host,
                move |client| async move { request.send(&client).await },
                move |reply| {
                    let reply = reply.unwrap_or_else(core::TaskReply::Error);
                    if let Some(inner) = weak.upgrade() {
                        inner.view.borrow_mut().took(token, reply);
                        let hit = inner.view.borrow().choices.as_ref().and_then(|(_, c)| {
                            let wanted = bound_match.as_ref()?.value.as_str();
                            c.iter().find(|c| c.binding.value == wanted).cloned()
                        });
                        set_efforts(hit.and_then(|h| h.efforts).unwrap_or_default());
                        f3();
                    }
                },
            );
        }
        let mut responses = vec![("cancel", say("common.cancel", &[]), false)];
        if bound.is_some() {
            responses.push(("clear", say("common.clear", &[]), false));
        }
        responses.push(("save", say("common.save", &[]), true));
        let dlg = self.alert(
            &say("tasks.bind_heading", &[("name", var.name.as_str().into())]),
            &column,
            &responses,
        );
        dlg.set_size_request(420, -1);
        let done = {
            let (weak, task, name, model) = (
                Rc::downgrade(self),
                t.clone(),
                var.name.clone(),
                var.kind == "model",
            );
            let (entry, picked, effort, efforts) = (
                entry.clone(),
                picked.clone(),
                effort.clone(),
                efforts.clone(),
            );
            Rc::new(move |r: &str| {
                let Some(inner) = weak.upgrade() else { return };
                let binding = if r == "clear" {
                    None
                } else {
                    let choices = inner
                        .view
                        .borrow()
                        .choices
                        .as_ref()
                        .map(|(_, c)| c.clone())
                        .unwrap_or_default();
                    let e = effort.selected();
                    let level = (e > 0)
                        .then(|| efforts.borrow().get(e as usize - 1).cloned())
                        .flatten();
                    core::binding_for(
                        &entry.text(),
                        picked.borrow().as_ref(),
                        &choices,
                        level.as_deref(),
                        model,
                    )
                };
                let asks = inner.view.borrow_mut().bind(&task, &name, binding);
                inner.send(asks);
            })
        };
        let d = done.clone();
        dlg.connect_response(None, move |_, r| {
            if r != "cancel" {
                d(r);
            }
        });
        let d2 = dlg.clone();
        entry.connect_activate(move |_| {
            d2.close();
            done("save");
        });
        let _ = Duration::ZERO;
    }
}

fn wrap_block(block: &gtk::Overlay) {
    let mut stack = vec![block.clone().upcast::<gtk::Widget>()];
    while let Some(w) = stack.pop() {
        if let Some(label) = w.downcast_ref::<gtk::Label>() {
            label.set_wrap(true);
            label.set_wrap_mode(pango::WrapMode::WordChar);
        }
        if let Some(scroll) = w.downcast_ref::<gtk::ScrolledWindow>() {
            scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            c = x.next_sibling();
            stack.push(x);
        }
    }
}

fn error_block(block: &gtk::Overlay) {
    let mut stack = vec![block.clone().upcast::<gtk::Widget>()];
    while let Some(w) = stack.pop() {
        if w.is::<gtk::Label>() {
            w.add_css_class("error");
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            c = x.next_sibling();
            stack.push(x);
        }
    }
}
