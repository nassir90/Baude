//! Emission's gtk-rs frontend: the app, its look (Baude's frame, its theme's scene, its icon), and its one window
//! (emission_gtk's: its tabs, pages and profile).

use std::{cell::RefCell, process::ExitCode, rc::Rc};

use adw::prelude::*;
use client_core::emission::APP_ID;
use frontend_gtk::style::Style;
use gtk::{gio, glib};
use gtk4 as gtk;
use libadwaita as adw;

use crate::Launch;

pub fn run(launch: Launch) -> ExitCode {
    client_core::fonts::setup_fontconfig("JetBrains Mono");
    #[cfg(target_os = "macos")]
    if launch.agent {
        emission_gtk::stay_offscreen(); // (before GTK starts: a Bot's browser is on no one's screen)
    }
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::NON_UNIQUE).build();
    let style: Rc<RefCell<Option<Style>>> = Rc::default();
    let window: Rc<RefCell<Option<Rc<emission_gtk::Window>>>> = Rc::default();
    {
        let style = Rc::clone(&style);
        let launch = launch.clone();
        app.connect_startup(move |_| {
            glib::set_application_name("Emission");
            if launch.agent {
                return; // (never seen: no logo, no look)
            }
            match Style::new(launch.theme.as_deref(), launch.dark) {
                Ok(s) => *style.borrow_mut() = Some(s),
                Err(why) => eprintln!("emission: the look: {why}"),
            }
            if let Some(display) = gtk::gdk::Display::default() {
                frontend_gtk::widgets::app_icon(
                    &display,
                    APP_ID,
                    &[
                        ("scalable", include_str!("../../../schema/icons/apps/emission.svg")),
                        ("16x16", include_str!("../../../schema/icons/apps/emission-16.svg")),
                    ],
                );
            }
        });
    }
    {
        let window = Rc::clone(&window);
        app.connect_activate(move |app| {
            let open = emission_gtk::Open { url: launch.url.clone(), profile: launch.profile.clone(), agent: launch.agent, size: launch.size, hosted: false };
            let decor = emission_gtk::Decor { inside: frontend_gtk::widgets::inside, scene: |w, f, b| frontend_gtk::scene::window(w, f, b).upcast() };
            let w = emission_gtk::Window::new(app, &open, Some(&decor));
            w.window.present();
            *window.borrow_mut() = Some(w);
        });
    }
    let status = app.run_with_args::<&str>(&[]);
    drop(style);
    if status == glib::ExitCode::SUCCESS { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
