//! A Markdown file an agent's left (a plan, notes, a report) opened: shown rendered in a dialog, as it's meant to be
//! read, its name its title and the editor a click away (BaudeInternal#642, as GTK's views::open_markdown); and a
//! file opened in the person's editor (Settings' editor), at a line if one's given, else in its own app.

use gpui::{App, InteractiveElement as _, IntoElement, ParentElement, SharedString, StatefulInteractiveElement as _, Styled, Window, div, prelude::FluentBuilder as _, px};
use gpui_kit::{ActiveTheme, WindowExt};

/// What's drawn whole without holding the window up: a longer one opens in the editor.
const MOST: u64 = 400 * 1024;

/// path shown rendered, if it's a Markdown file that can be (a file, not too big, text): false, it isn't, and the
/// caller opens it as it did. editor: Settings' editor command, for the dialog's Edit.
pub fn open(path: &str, editor: Option<String>, window: &mut Window, cx: &mut App) -> bool {
    if !client_core::side_panel::files::is_markdown(path) {
        return false;
    }
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if !meta.is_file() || meta.len() > MOST {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(path) else { return false };
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned());
    let (path, text): (String, SharedString) = (path.to_owned(), text.into());
    window.open_dialog(cx, move |dialog, window, cx| {
        let theme = cx.theme().clone();
        let view_id = SharedString::from(format!("markdown-file:{path}"));
        let (path, editor) = (path.clone(), editor.clone());
        let edit = div()
            .id("markdown-file-edit")
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(theme.foreground.opacity(0.08)))
            .child(gpui::svg().path("adwaita/document-edit-symbolic.svg").size(px(16.)).text_color(theme.foreground))
            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(client_core::copy::say("code_view.open_in_editor", &[])).build(window, cx))
            .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                open_in_editor(editor.as_deref(), &path, None, cx);
            });
        let page = gpui_kit::text::TextView::markdown(view_id, text.clone(), window, cx)
            .selectable(true);
        dialog
            .title(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .w_full()
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .child(edit),
            )
            .width(px(820.))
            .child(
                div()
                    .id("markdown-file-page")
                    .max_h(px(640.))
                    .overflow_y_scroll()
                    .px(px(8.))
                    .pb(px(16.))
                    .when(true, |d| d.child(page)),
            )
    });
    true
}

/// path in the person's editor (its command: Settings' editor), at line if one's given; with none, or one that
/// won't start, in its own app.
pub fn open_in_editor(editor: Option<&str>, path: &str, line: Option<u32>, cx: &mut App) {
    if let Some(why) = client_core::links::kept_in() {
        return eprintln!("{why}: {path}");
    }
    match client_core::links::editor_command(editor, path, line) {
        Some(cmd) if !cmd.is_empty() => {
            // (on its own, as GTK's: no window of ours its output, reaped when it goes)
            let started = std::process::Command::new(&cmd[0])
                .args(&cmd[1..])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            match started {
                Ok(child) => baude_children::leave(child),
                Err(error) => {
                    eprintln!("baude: the editor ({}) didn't start: {error}", cmd[0]);
                    cx.open_with_system(std::path::Path::new(path));
                }
            }
        }
        _ => cx.open_with_system(std::path::Path::new(path)),
    }
}
