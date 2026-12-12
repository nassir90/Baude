//! The views Signal and the Files page open that live elsewhere (a code tab, the Kubernetes view, a database's schema
//! diagram), one hook each, so their builders plug in here without touching those pages. Until a view is built its
//! hook says so (false) or does what the app can without it.

use std::rc::Rc;

use gtk4 as gtk;

use crate::app::Shell;

/// A file at a line in a code tab beside the chat (markdownview.open_code). Until the code tab is built: the file in
/// its own app (a picture in the large view).
pub fn open_code(widget: &impl gtk::prelude::IsA<gtk::Widget>, path: &str, line: Option<i64>) {
    // (no code tabs here yet (ledger B-13): a file at a line opens in the person's editor at it, as Python's did
    // without its code viewer; a picture large; anything else in its own app)
    let line = line.and_then(|l| u32::try_from(l).ok());
    let template = client_core::state::Settings::load_default().ok().and_then(|s| s.editor);
    // (a picture large, in the lightbox; a folder in its own app)
    let text = !std::path::Path::new(path).is_dir() && !client_core::side_panel::files::is_picture(path);
    if text
        && let Some(cmd) = client_core::links::editor_command(template.as_deref(), path, line)
        && let Ok(mut child) = std::process::Command::new(&cmd[0])
            .args(&cmd[1..])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    {
        // (waited for off the window's thread, so it doesn't stay a zombie)
        std::thread::spawn(move || child.wait());
        return;
    }
    super::files::open_file(widget, path);
}

/// The Kubernetes view on a context (and namespace, and an object in it: kind, name). False: it isn't in this app yet.
pub fn open_kubernetes(
    _shell: &Rc<Shell>,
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
    _shell: &Rc<Shell>,
    _container: &str,
    _database: &str,
    _schema: &str,
    _table: Option<&str>,
    _column: Option<&str>,
) -> bool {
    false
}
