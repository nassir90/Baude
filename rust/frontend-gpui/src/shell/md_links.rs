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
pub(super) fn install(shell: gpui::WeakEntity<super::Shell>) {
    gpui_kit::text::set_code_colours(|code, lang, dark| {
        client_core::side_panel::code::spans(code, lang, dark)
            .into_iter()
            .map(|(a, b, [r, g, bl])| (a..b, gpui::rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(bl)).into()))
            .collect()
    });
    gpui_kit::text::set_link_finder(find);
    gpui_kit::text::set_link_opener(move |url, _window: &mut Window, cx: &mut App| open_file(&shell, url, cx));
}

/// Paths and addresses in text, as links: (byte range, address).
/// Kept per text and folder: Markdown's drawn every frame, and finding paths looks at the disk for each candidate.
type Found = Vec<(std::ops::Range<usize>, String)>;
thread_local! {
    static FOUND: RefCell<std::collections::HashMap<(Option<PathBuf>, String), Found>> = RefCell::default();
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
    found
}

/// A link of find's opened: a file's at its line in the person's editor (else its own app); an address in the browser.
pub(super) fn open(shell: &gpui::WeakEntity<super::Shell>, url: &str, cx: &mut App) {
    if !open_file(shell, url, cx) {
        cx.open_url(url);
    }
}

/// A file's link opened; false if url isn't one.
fn open_file(shell: &gpui::WeakEntity<super::Shell>, url: &str, cx: &mut App) -> bool {
    let Some((path, line)) = client_core::links::parse_href(url) else { return false };
    let template = shell.upgrade().and_then(|s| s.read(cx).area.settings.editor.clone());
    let path_text = path.to_string_lossy().into_owned();
    match client_core::links::editor_command(template.as_deref(), &path_text, line) {
        Some(cmd) if !cmd.is_empty() => {
            if let Err(error) = std::process::Command::new(&cmd[0]).args(&cmd[1..]).spawn() {
                eprintln!("baude: the editor ({}) didn't start: {error}", cmd[0]);
                cx.open_with_system(&path);
            }
        }
        _ => cx.open_with_system(&path),
    }
    true
}
