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
    // (a Markdown file an agent's left (a plan, notes, a report): read as it's meant to be, rendered; its editor a
    // click away (BaudeInternal#642))
    if line.is_none() && client_core::side_panel::files::is_markdown(path) && open_markdown(widget, path) {
        return;
    }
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

/// A Markdown file shown rendered in a window of its own over the app's, its name its title, Open in your editor on its
/// bar. False: it couldn't be read (too big, not text, gone).
fn open_markdown(widget: &impl gtk::prelude::IsA<gtk::Widget>, path: &str) -> bool {
    use gtk::prelude::*;
    use libadwaita as adw;
    use libadwaita::prelude::*;
    const MOST: u64 = 2 * 1024 * 1024;
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if meta.len() > MOST {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(path) else { return false };
    let page = crate::chat::markdown(&text);
    page.set_margin_start(24);
    page.set_margin_end(24);
    page.set_margin_top(16);
    page.set_margin_bottom(24);
    let clamp = adw::Clamp::builder().maximum_size(crate::widgets::px("gap.chat-max")).child(&page).build();
    let scroller = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&clamp).build();
    let head = adw::HeaderBar::new();
    let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_owned());
    let title = gtk::Label::builder().label(&name).tooltip_text(path).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["heading"]).build();
    head.set_title_widget(Some(&title));
    let edit = gtk::Button::builder().icon_name("document-edit-symbolic").tooltip_text(client_core::copy::say("code_view.open_in_editor", &[])).css_classes(["flat"]).build();
    head.pack_end(&edit);
    let view = adw::ToolbarView::builder().content(&scroller).build();
    view.add_top_bar(&head);
    let dialog = adw::Dialog::builder().title(&name).content_width(820).content_height(680).child(&view).build();
    {
        let (path, d) = (path.to_owned(), dialog.downgrade());
        edit.connect_clicked(move |b| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
            open_in_editor(b, &path);
        });
    }
    let root = widget.as_ref().root().and_downcast::<gtk::Window>();
    dialog.present(root.as_ref());
    true
}

/// path in the person's editor (Settings' editor), else in its own app.
fn open_in_editor(widget: &impl gtk::prelude::IsA<gtk::Widget>, path: &str) {
    let template = client_core::state::Settings::load_default().ok().and_then(|s| s.editor);
    if let Some(cmd) = client_core::links::editor_command(template.as_deref(), path, None)
        && let Ok(mut child) = std::process::Command::new(&cmd[0])
            .args(&cmd[1..])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    {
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
