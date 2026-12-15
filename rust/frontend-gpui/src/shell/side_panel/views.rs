//! The views Signal and the Files page open that live elsewhere (a code tab, the Kubernetes view, a database's schema
//! diagram), one hook each, so their builders plug in here without touching those pages. Until a view is built its
//! hook says so (false) or does what the app can without it.

use gpui::Context;

use super::super::Shell;

/// A file at a line in a code tab beside the chat (markdownview.open_code). Until the code tab is built: the file in
/// its own app (a picture in the large view).
pub fn open_code(shell: &mut Shell, path: &str, _line: Option<i64>, cx: &mut Context<Shell>) {
    shell.side.files.update(cx, |files, _| files.open_file(path));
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
