//! Multiplex in gtk-rs (multiplex.py): its window (frontend_gtk's terminal window: the frame, "Multiplex" over the
//! picked terminal's host, a New tab button), its tabs (the same tabs as Baude's ☰ → Terminal: an Adw.TabBar only with
//! more than one), a VTE terminal each, run here; and the requests of Bots' terminal tools, answered from its terminals.

use std::{cell::RefCell, path::PathBuf, process::ExitCode, rc::Rc};

use frontend_gtk::{
    style::Style,
    terminal::{self, Pane, Run, Term, bots, view::OutWindow},
};
use gtk::{gio, glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

use crate::{APP_ID, Launch};

struct App {
    app: adw::Application,
    launch: Launch,
    window: RefCell<Option<(Rc<OutWindow>, Rc<Pane>)>>,
    _style: RefCell<Option<Style>>,
}

pub fn run(launch: Launch) -> ExitCode {
    client_core::fonts::setup_fontconfig("JetBrains Mono");
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::NON_UNIQUE).build();
    let state: Rc<RefCell<Option<Rc<App>>>> = Rc::default();
    {
        let state = Rc::clone(&state);
        let launch = launch.clone();
        app.connect_startup(move |app| {
            glib::set_application_name("Multiplex");
            let me = Rc::new(App {
                app: app.clone(),
                launch: launch.clone(),
                window: RefCell::new(None),
                _style: RefCell::new(None),
            });
            me.startup();
            *state.borrow_mut() = Some(me);
        });
    }
    {
        let state = Rc::clone(&state);
        app.connect_activate(move |_| {
            if let Some(me) = &*state.borrow()
                && !me.launch.empty
            {
                let launch = me.launch.clone();
                me.open((!launch.command.is_empty()).then_some(launch.command), Some(launch.cwd), launch.title, true);
            }
        });
    }
    let code = app.run_with_args::<&str>(&[]);
    if code == glib::ExitCode::SUCCESS { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

impl App {
    fn startup(self: &Rc<Self>) {
        match Style::new(self.launch.theme.as_deref(), self.launch.dark) {
            Ok(style) => *self._style.borrow_mut() = Some(style),
            Err(error) => eprintln!("multiplex: the theme: {error}"),
        }
        terminal::set_themed(self.launch.theme.is_some());
        if let Some(display) = gtk::gdk::Display::default() {
            frontend_gtk::widgets::app_icon(&display, APP_ID, &[
                ("scalable", include_str!("../../../../schema/icons/apps/multiplex.svg")),
                ("16x16", include_str!("../../../../schema/icons/apps/multiplex-16.svg")),
            ]);
        }
        // (started for a Bot with nothing in it yet: kept till its first tab, and its last's closing)
        std::mem::forget(self.app.hold());
        let me = Rc::downgrade(self);
        let opener: bots::Opener = Rc::new(move |argv, cwd, title, show| {
            let me = me.upgrade().expect("Multiplex's app outlives its terminals' socket");
            me.open(argv, cwd, title, show)
        });
        let terminals = bots::terminals();
        terminals.set_app("multiplex", Some(opener));
        terminals.listen();
        if self.launch.empty {
            let me = Rc::downgrade(self);
            glib::timeout_add_seconds_local_once(60, move || {
                if let Some(me) = me.upgrade()
                    && me.window.borrow().is_none()
                {
                    me.app.quit();
                }
            });
        }
    }

    /// Its window, made the first time: the tabs, out in a window of Multiplex's look; its last tab's closing quits.
    fn window(self: &Rc<Self>) -> (Rc<OutWindow>, Rc<Pane>) {
        if let Some((window, pane)) = &*self.window.borrow() {
            return (Rc::clone(window), Rc::clone(pane));
        }
        let cwd = self.launch.cwd.clone();
        let pane = Pane::new(move || Some((Run::Local { argv: Vec::new(), cwd: cwd.clone() }, None)), false);
        let window = OutWindow::new(&self.app, &pane, self.launch.size);
        let me = Rc::downgrade(self);
        *pane.empty.borrow_mut() = Some(Rc::new(move || {
            if let Some(me) = me.upgrade() {
                me.quit();
            }
        }));
        let out = Rc::downgrade(&window);
        *pane.changed.borrow_mut() = Some(Rc::new(move || {
            if let Some(out) = out.upgrade() {
                out.show_host();
            }
        }));
        let me = Rc::downgrade(self);
        window.window.connect_close_request(move |_| {
            if let Some(me) = me.upgrade() {
                me.quit();
            }
            glib::Propagation::Proceed
        });
        *self.window.borrow_mut() = Some((Rc::clone(&window), Rc::clone(&pane)));
        (window, pane)
    }

    /// Every terminal's program ended, the socket gone, and Multiplex with them.
    fn quit(&self) {
        if let Some((_, pane)) = &*self.window.borrow() {
            *pane.empty.borrow_mut() = None;
            *pane.changed.borrow_mut() = None;
        }
        bots::terminals().close();
        self.app.quit();
    }

    /// A new tab running argv (the user's shell if none) in cwd: its terminal.
    fn open(self: &Rc<Self>, argv: Option<Vec<String>>, cwd: Option<PathBuf>, title: Option<String>, show: bool) -> Rc<Term> {
        let (window, pane) = self.window();
        let cwd = cwd.unwrap_or_else(|| self.launch.cwd.clone());
        let term = pane.open_run(Run::Local { argv: argv.unwrap_or_default(), cwd }, title);
        if show || !window.window.is_visible() {
            window.window.present();
        }
        term
    }
}
