//! Terminals in gtk-rs windows: a VTE terminal ([`term::Term`], here or on a host), tabs of them ([`pane::Pane`]:
//! Multiplex's window and Baude's ☰ → Terminal are the same tabs), the view over Baude's window and the window they
//! move out to ([`view`]), and what lets a Bot's terminal tools reach every one this process has ([`bots`]).

pub mod bots;
pub mod pane;
pub mod term;
pub mod view;

use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, Ordering},
};

pub use pane::Pane;
pub use term::{Hosted, Run, Term, shortcuts};

static THEMED: AtomicBool = AtomicBool::new(false);

/// A theme other than Default is drawn (its window colours are the terminals' then).
pub fn themed() -> bool {
    THEMED.load(Ordering::Relaxed)
}

pub fn set_themed(themed: bool) {
    THEMED.store(themed, Ordering::Relaxed);
}

thread_local! {
    static MADE: Cell<u32> = const { Cell::new(0) };
}

/// A new terminal's id, by which a Bot's tools reach it: this process's, then its count.
pub fn next_id() -> String {
    let n = MADE.with(|m| {
        m.set(m.get() + 1);
        m.get()
    });
    format!("{}.{n}", std::process::id())
}

/// The terminals' own look, once for the display.
pub fn styled() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    if let Some(display) = gtk4::gdk::Display::default() {
        let css = gtk4::CssProvider::new();
        css.load_from_string("vte-terminal { padding: 6px 10px; }");
        gtk4::style_context_add_provider_for_display(&display, &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}
