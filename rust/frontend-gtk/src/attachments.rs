//! What's attached to the message being written (chatinput.Attachment, attachment_widget): its chips over the box
//! (an image's thumbnail, a PDF's icon and name, each with ✕), filled by the box's + (a file dialog), by pasting an
//! image or files, and by dropping files on the box. Sent with the message (Shell::send). A file that isn't an image
//! or a PDF goes as its path, put in what's written.

use std::{path::PathBuf, rc::Rc};

use client_core::{attach::Picked, copy::say, inboxask::Attachment};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::prelude::*;

use client_core::state::HostItem;

use crate::app::Shell;

/// The strip of chips over the box: hidden while nothing's attached.
pub fn strip() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .visible(false)
        .css_classes(["attach-strip"])
        .build()
}

/// The + button, pasting into the box and dropping on it, made to attach.
pub fn wire(shell: &Rc<Shell>) {
    let weak = Rc::downgrade(shell);
    shell.chat().attach.connect_clicked(move |button| {
        let Some(shell) = weak.upgrade() else { return };
        let dialog = gtk::FileDialog::builder().title(say("attachments.attach_tip", &[])).modal(true).build();
        let window = button.root().and_downcast::<gtk::Window>();
        let weak = Rc::downgrade(&shell);
        dialog.open_multiple(window.as_ref(), gio::Cancellable::NONE, move |picked| {
            let (Some(shell), Ok(files)) = (weak.upgrade(), picked) else { return };
            let paths = (0..files.n_items())
                .filter_map(|i| files.item(i).and_downcast::<gio::File>()?.path())
                .collect();
            add_paths(&shell, paths);
        });
    });
    // (an image pasted: attached, not pasted as text; files copied in Finder: attached as dropped ones are)
    let weak = Rc::downgrade(shell);
    shell.chat().input.connect_paste_clipboard(move |view| {
        let Some(shell) = weak.upgrade() else { return };
        let clipboard = view.clipboard();
        let formats = clipboard.formats();
        // (anything with text in it pasted as text, as ever: a browser's or a sheet's copy lists a picture too)
        let text = formats.contains_type(glib::Type::STRING)
            || formats.mime_types().iter().any(|m| m.starts_with("text/plain"));
        if formats.contains_type(gdk::FileList::static_type()) {
            view.stop_signal_emission_by_name("paste-clipboard");
            let weak = Rc::downgrade(&shell);
            clipboard.read_value_async(gdk::FileList::static_type(), glib::Priority::DEFAULT, gio::Cancellable::NONE, move |value| {
                let (Some(shell), Ok(value)) = (weak.upgrade(), value) else { return };
                if let Ok(files) = value.get::<gdk::FileList>() {
                    add_paths(&shell, files.files().iter().filter_map(|f| f.path()).collect());
                }
            });
        } else if let Some(html_type) = formats.mime_types().iter().find(|m| m.starts_with("text/html")).map(|m| m.to_string()).filter(|_| text) {
            // (a copy with HTML (a web page's, a chat app's, a document's): its lists and marks kept as Markdown, which
            // its plain text drops; plain text if its HTML has none of that: client_core::paste)
            view.stop_signal_emission_by_name("paste-clipboard");
            let view = view.clone();
            glib::spawn_future_local(async move {
                let html = async {
                    let (stream, _) = clipboard.read_future(&[html_type.as_str()], glib::Priority::DEFAULT).await.ok()?;
                    let mut bytes = Vec::new();
                    loop {
                        let chunk = stream.read_bytes_future(64 * 1024, glib::Priority::DEFAULT).await.ok()?;
                        if chunk.is_empty() {
                            break;
                        }
                        bytes.extend_from_slice(&chunk);
                    }
                    Some(String::from_utf8_lossy(&bytes).into_owned())
                }
                .await;
                let text = match html.as_deref().and_then(client_core::paste::html_to_markdown) {
                    Some(markdown) => Some(markdown),
                    None => clipboard.read_text_future().await.ok().flatten().map(|t| t.to_string()),
                };
                if let Some(text) = text {
                    let buffer = view.buffer();
                    buffer.begin_user_action();
                    buffer.delete_selection(true, view.is_editable());
                    buffer.insert_at_cursor(&text);
                    buffer.end_user_action();
                    view.scroll_mark_onscreen(&buffer.get_insert());
                }
            });
        } else if !text
            && (formats.contains_type(gdk::Texture::static_type())
                || formats.mime_types().iter().any(|m| m.starts_with("image/")))
        {
            view.stop_signal_emission_by_name("paste-clipboard");
            let weak = Rc::downgrade(&shell);
            clipboard.read_texture_async(gio::Cancellable::NONE, move |texture| {
                let Some(shell) = weak.upgrade() else { return };
                match texture {
                    Ok(Some(texture)) => {
                        let png = texture.save_to_png_bytes().to_vec();
                        let name = say("attachments.pasted", &[]);
                        add(&shell, move || vec![client_core::attach::image(name, png).map(Picked::Attached)]);
                    }
                    Ok(None) => {}
                    Err(error) => shell.noted(error.to_string()),
                }
            });
        }
    });
    let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    let weak = Rc::downgrade(shell);
    drop.connect_drop(move |_, value, _, _| {
        let (Some(shell), Ok(files)) = (weak.upgrade(), value.get::<gdk::FileList>()) else { return false };
        add_paths(&shell, files.files().iter().filter_map(|f| f.path()).collect());
        true
    });
    shell.chat().composer.add_controller(drop);
}

pub(crate) fn add_paths(shell: &Rc<Shell>, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    add(shell, move || paths.iter().map(|p| Ok(client_core::attach::from_path(p))).collect());
}

/// What's picked, read and made ready off the window's thread (an image scaled down takes a while), then attached.
fn add(shell: &Rc<Shell>, pick: impl FnOnce() -> Vec<Result<Picked, String>> + Send + 'static) {
    // (attached to the chat it was picked in, even if another's opened before it's ready)
    let chat = shell.view.borrow().selected_chat.clone();
    let task = tokio::spawn(async move {
        let picked = tokio::task::spawn_blocking(pick).await.unwrap_or_default();
        Ok::<_, client_core::connection::Error>(picked)
    });
    shell.finish(task, move |shell, picked| {
        let here = shell.view.borrow().selected_chat == chat;
        for picked in picked {
            match picked {
                Ok(Picked::Attached(attachment)) => {
                    let mut all = shell.attachments.borrow_mut();
                    let held = all.entry(chat.clone()).or_default();
                    if held.len() < Attachment::MOST {
                        held.push(attachment);
                    } else {
                        drop(all);
                        shell.noted(say("attachments.too_many", &[("most", (Attachment::MOST as i64).into())]));
                    }
                }
                // (a file that isn't one: its path in what's written, at the caret, while its chat's still open)
                Ok(Picked::Path(path)) if here => {
                    let buffer = shell.chat().input.buffer();
                    buffer.insert_at_cursor(&format!("{} ", path.display()));
                }
                Ok(Picked::Path(_)) => {}
                Err(error) => shell.noted(error),
            }
        }
        redraw(shell);
    });
}

/// What the open chat has attached.
pub fn held(shell: &Rc<Shell>) -> Vec<Attachment> {
    let chat = shell.view.borrow().selected_chat.clone();
    shell.attachments.borrow().get(&chat).cloned().unwrap_or_default()
}

/// Sent: the first `count` of chat's taken off (any attached since stay).
pub fn sent(shell: &Rc<Shell>, chat: &Option<HostItem>, count: usize) {
    if let Some(held) = shell.attachments.borrow_mut().get_mut(chat) {
        held.drain(..count.min(held.len()));
    }
    redraw(shell);
}

/// The chips drawn again from what's attached.
pub fn redraw(shell: &Rc<Shell>) {
    let strip = &shell.chat().attached;
    while let Some(child) = strip.first_child() {
        strip.remove(&child);
    }
    let chat = shell.view.borrow().selected_chat.clone();
    let all = shell.attachments.borrow();
    let held = all.get(&chat).map(Vec::as_slice).unwrap_or_default();
    strip.set_visible(!held.is_empty());
    for (at, attachment) in held.iter().enumerate() {
        let chip = gtk::Box::builder()
            .spacing(4)
            .valign(gtk::Align::Center)
            .tooltip_text(attachment.name.as_str())
            .css_classes(["attach-chip"])
            .build();
        let texture = (attachment.media_type != "application/pdf")
            .then(|| gdk::Texture::from_bytes(&glib::Bytes::from(&attachment.data[..])).ok())
            .flatten();
        match texture {
            Some(texture) => {
                let thumb = gtk::Image::builder().paintable(&texture).pixel_size(48).css_classes(["attach-thumb"]).build();
                // (clicked, the large view, stepping through what's attached)
                let shown = |a: &Attachment| crate::lightbox::Shown { data: a.data.clone().into(), name: a.name.clone(), path: None };
                let all: Vec<crate::lightbox::Shown> = held.iter().map(shown).collect();
                let me = all[at].clone();
                crate::lightbox::interactive(&thumb, Rc::new(move || all.clone()), me);
                chip.append(&thumb);
            }
            None => {
                chip.append(&gtk::Image::from_icon_name("x-office-document-symbolic"));
                chip.append(
                    &gtk::Label::builder()
                        .label(attachment.name.as_str())
                        .ellipsize(gtk::pango::EllipsizeMode::Middle)
                        .max_width_chars(22)
                        .build(),
                );
            }
        }
        let remove = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(say("common.remove", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        let weak = Rc::downgrade(shell);
        remove.connect_clicked(move |_| {
            let Some(shell) = weak.upgrade() else { return };
            {
                let chat = shell.view.borrow().selected_chat.clone();
                if let Some(held) = shell.attachments.borrow_mut().get_mut(&chat)
                    && at < held.len()
                {
                    held.remove(at);
                }
            }
            redraw(&shell);
        });
        chip.append(&remove);
        strip.append(&chip);
    }
}
