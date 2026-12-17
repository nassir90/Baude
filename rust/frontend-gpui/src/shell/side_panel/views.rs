//! The views Signal and the Files page open that live elsewhere (a code tab, the Kubernetes view, a database's schema
//! diagram), one hook each, so their builders plug in here without touching those pages. Until a view is built its
//! hook says so (false) or does what the app can without it.

use gpui::Context;

use super::super::Shell;

/// A file at a line in a code tab beside the chat (markdownview.open_code). Until the code tab is built: the file in
/// its own app (a picture in the large view).
pub fn open_code(shell: &mut Shell, path: &str, line: Option<i64>, cx: &mut Context<Shell>) {
    // (a Markdown file, no line asked: shown rendered over the window, its editor a click away (BaudeInternal#642);
    // one that can't be (too big, not a file) opened as any other)
    if line.is_none() && client_core::side_panel::files::is_markdown(path) {
        let (handle, editor, path, files) = (shell.window, shell.area.settings.editor.clone(), path.to_owned(), shell.side.files.clone());
        cx.defer(move |cx| {
            let shown = handle
                .update(cx, |_, window, cx| frontend_gpui::markdown_file::open(&path, editor, window, cx))
                .unwrap_or(false);
            if !shown {
                files.update(cx, |files, _| files.open_file(&path));
            }
        });
        return;
    }
    // (in a code tab, at its line (windowsignal.open_code: show_code); code_viewer off: the Files page's way)
    if !shell.want_code(path, line.and_then(|l| usize::try_from(l).ok()), cx) {
        shell.side.files.update(cx, |files, _| files.open_file(path));
    }
}

/// The Kubernetes view on a context (and namespace, and an object in it: kind, name). False: it isn't in this app yet.
pub fn open_kubernetes(
    _shell: &mut Shell,
    _context: &str,
    _namespace: Option<&str>,
    _kind: Option<&str>,
    _name: Option<&str>,
) -> bool {
    false
}

/// A database's schema diagram (container, database), a table (and column) picked in it. False: it isn't in this app
/// yet (Signal shows the name's popover instead).
pub fn open_database(
    _shell: &mut Shell,
    _container: &str,
    _database: &str,
    _schema: &str,
    _table: Option<&str>,
    _column: Option<&str>,
) -> bool {
    false
}
