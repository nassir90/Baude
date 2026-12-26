//! What's opened in the person's own programs: a page in their browser, a file in its app, a folder in the file manager.
//! The system's own way, by GPUI, on every system.

use std::path::{Path, PathBuf};

use gpui::App;

/// A web page in the person's browser.
pub fn page(url: &str, cx: &App) {
    match client_core::links::kept_in() {
        Some(why) => eprintln!("{why}: {url}"),
        None => cx.open_url(url),
    }
}

/// A folder in the file manager; a file in the app it opens with.
pub fn open(path: &str, cx: &App) {
    match client_core::links::kept_in() {
        Some(why) => eprintln!("{why}: {path}"),
        None => cx.open_with_system(&named(path)),
    }
}

/// A folder in the file manager; a file shown in the folder it's in.
pub fn reveal(path: &str, cx: &App) {
    let there = named(path);
    if there.is_dir() {
        return open(path, cx);
    }
    match client_core::links::kept_in() {
        Some(why) => eprintln!("{why}: {path}"),
        None => cx.reveal_path(&there),
    }
}

/// path as the system has it: Files writes Windows' with /, which its shell doesn't take.
fn named(path: &str) -> PathBuf {
    if cfg!(windows) { path.replace('/', r"\").into() } else { Path::new(path).into() }
}
