//! What GPUI's Markdown draws with that the app decides (client-core's choices, as GTK's): code blocks coloured as
//! their language (side_panel::code::spans), paths and addresses in replies linked (links::find, against the open
//! chat's folder when it's on this machine; else only web addresses), a file's link opened at its line in the
//! person's editor (links::editor_command), else in its own app.

use std::{cell::RefCell, path::PathBuf};

use gpui::{App, Window};

thread_local! {
    /// The open chat's folder on this machine: what paths in replies are looked for against. None: a chat on another
    /// host (its files aren't here to link).
    static BASE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// The folder paths are linked against (the open chat's, if it's on this machine).
pub(super) fn set_base(folder: Option<PathBuf>) {
    BASE.with_borrow_mut(|b| *b = folder);
}

/// The hooks given to gpui-kit's Markdown; editor: settings.json's "editor" command, read as a link's opened.
pub(super) fn install(shell: gpui::WeakEntity<super::Shell>, window: gpui::WindowId) {
    gpui_kit::text::set_code_colours(|code, lang, dark| {
        // (a huge block left plain, as GTK's: coloured whole it held the window up)
        if code.len() > 100_000 {
            return Vec::new();
        }
        client_core::side_panel::code::spans(code, lang, dark)
            .into_iter()
            .map(|(a, b, [r, g, bl])| (a..b, gpui::rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(bl)).into()))
            .collect()
    });
    gpui_kit::text::set_link_finder(find);
    // (pictures clicked: the Inbox's large among theirs, the web's fetched and shown large)
    super::inbox::install_picture_opener();
    // (each window's own shell: a link clicked opens through the window it's in, ⌘N's windows each theirs)
    SHELLS.with_borrow_mut(|all| {
        all.retain(|(_, s)| s.upgrade().is_some());
        all.push((window, shell));
    });
    gpui_kit::text::set_link_opener(|url, window: &mut Window, cx: &mut App| {
        let here = window.window_handle().window_id();
        let shell = SHELLS.with_borrow(|all| all.iter().find(|(w, _)| *w == here).map(|(_, s)| s.clone()));
        shell.is_some_and(|shell| open_file(&shell, url, cx))
    });
}

thread_local! {
    /// Every window's shell, by its window.
    static SHELLS: RefCell<Vec<(gpui::WindowId, gpui::WeakEntity<super::Shell>)>> = RefCell::default();
}


/// Paths and addresses in text, as links: (byte range, address).
/// Kept per text and folder: Markdown's drawn every frame, and finding paths looks at the disk for each candidate.
type Found = Vec<(std::ops::Range<usize>, String)>;
thread_local! {
    static FOUND: RefCell<std::collections::HashMap<(Option<PathBuf>, String), Found>> = RefCell::default();
    /// The file links find made: the only ones opened (a reply writing its own baude-file: link opens nothing).
    static MADE: RefCell<std::collections::HashSet<String>> = RefCell::default();
}

pub(super) fn find(text: &str) -> Found {
    let base = BASE.with_borrow(Clone::clone);
    let key = (base, text.to_owned());
    if let Some(found) = FOUND.with_borrow(|f| f.get(&key).cloned()) {
        return found;
    }
    let found: Found = match &key.0 {
        Some(base) => client_core::links::find(text, base),
        None => client_core::links::find_web(text),
    }
    .into_iter()
    .map(|f| (f.start..f.end, f.target.href()))
    .collect();
    FOUND.with_borrow_mut(|f| {
        // (a long session's texts let go of now and then: they're found again as they're drawn)
        if f.len() > 4000 {
            f.clear();
        }
        f.insert(key, found.clone());
    });
    MADE.with_borrow_mut(|m| m.extend(found.iter().map(|(_, href)| href.clone()).filter(|h| h.starts_with("baude-file:"))));
    found
}

/// The window's own shell.
pub(super) fn shell_of(window: gpui::WindowId) -> Option<gpui::WeakEntity<super::Shell>> {
    SHELLS.with_borrow(|all| all.iter().find(|(w, _)| *w == window).map(|(_, s)| s.clone()))
}

/// A link of find's opened: a file's at its line in the person's editor (else its own app); an address in the browser.
pub(super) fn open(shell: &gpui::WeakEntity<super::Shell>, url: &str, cx: &mut App) {
    if !open_file(shell, url, cx) {
        cx.open_url(url);
    }
}

/// A file's link opened; false if url isn't one. Only a link find made (a path that's there) or a Markdown link to a
/// file of the open chat's folder ([text](src/a.rs:12)) is one; a file only opened if it's there.
fn open_file(shell: &gpui::WeakEntity<super::Shell>, url: &str, cx: &mut App) -> bool {
    let target = if MADE.with_borrow(|m| m.contains(url)) {
        client_core::links::parse_href(url)
    } else if url.starts_with("baude-file:") {
        // (one a reply wrote itself: not opened, nor sent on as an address)
        return true;
    } else if url.contains("://") && !url.starts_with("file://") {
        None
    } else {
        BASE.with_borrow(|base| base.as_deref().and_then(|b| client_core::links::resolve_link(url, b)))
    };
    let Some((path, line)) = target.filter(|(p, _)| p.is_absolute() && p.exists()) else {
        return url.starts_with("baude-file:");
    };
    let template = shell.upgrade().and_then(|s| s.read(cx).area.settings.editor.clone());
    let path_text = path.to_string_lossy().into_owned();
    match client_core::links::editor_command(template.as_deref(), &path_text, line) {
        Some(cmd) if !cmd.is_empty() => {
            // (on its own, as GTK's: no window of ours its output, reaped when it goes)
            let started = std::process::Command::new(&cmd[0])
                .args(&cmd[1..])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            match started {
                Ok(mut child) => {
                    std::thread::spawn(move || child.wait());
                }
                Err(error) => {
                    eprintln!("baude: the editor ({}) didn't start: {error}", cmd[0]);
                    cx.open_with_system(&path);
                }
            }
        }
        _ => cx.open_with_system(&path),
    }
    true
}
