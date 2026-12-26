//! What's opened in the person's own programs: a page in their browser, a file in its app, a folder in the file manager.
//! The system's own way, on every system: GPUI's, where that does it.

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
    if let Some(why) = client_core::links::kept_in() {
        return eprintln!("{why}: {path}");
    }
    // (GPUI's holds one of its few background threads till xdg-open ends: where there's no desktop, that's the app's end)
    #[cfg(target_os = "linux")]
    {
        let _ = cx;
        let _ = std::process::Command::new("xdg-open").arg(path).spawn().map(baude_children::leave);
    }
    #[cfg(not(target_os = "linux"))]
    cx.open_with_system(&named(path));
}

/// A folder in the file manager; a file shown in the folder it's in (one that's gone, or can't be read: that folder).
pub fn reveal(path: &str, cx: &App) {
    let there = named(path);
    if there.is_dir() {
        return open(path, cx);
    }
    if std::fs::File::open(&there).is_err()
        && let Some(folder) = there.parent()
    {
        return open(&folder.to_string_lossy(), cx);
    }
    if let Some(why) = client_core::links::kept_in() {
        return eprintln!("{why}: {path}");
    }
    // (GPUI's opened the folder with nothing picked in it, as opened_outside.rs found)
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // (the quotes where Explorer reads them, which arg wouldn't leave there: a path has none of its own)
        let picked = format!("/select,\"{}\"", there.display());
        let _ = std::process::Command::new("explorer").raw_arg(picked).spawn().map(baude_children::leave);
    }
    #[cfg(not(windows))]
    cx.reveal_path(&there);
}

/// path as the system has it.
fn named(path: &str) -> PathBuf {
    if cfg!(windows) { shell_form(path).into() } else { Path::new(path).into() }
}

/// A Windows path as its shell takes it: with \ (Files writes them with /), and not as canonicalize gives it (\\?\).
fn shell_form(path: &str) -> String {
    let path = path.replace('/', r"\");
    match (path.strip_prefix(r"\\?\UNC\"), path.strip_prefix(r"\\?\")) {
        (Some(share), _) => format!(r"\\{share}"),
        (None, Some(plain)) => plain.to_owned(),
        (None, None) => path,
    }
}

#[cfg(test)]
mod tests {
    use super::shell_form;

    #[test]
    fn a_windows_path_is_given_as_its_shell_takes_it() {
        for (path, taken) in [
            ("C:/a b/c.txt", r"C:\a b\c.txt"),
            (r"\\?\C:\a b", r"C:\a b"),
            ("//?/C:/a b", r"C:\a b"),
            (r"\\?\UNC\server\share\a", r"\\server\share\a"),
            ("//server/share/a", r"\\server\share\a"),
        ] {
            assert_eq!(shell_form(path), taken);
        }
    }
}
