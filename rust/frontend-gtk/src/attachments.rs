//! What's attached to the message being written (chatinput.Attachment, attachment_widget): its chips over the box
//! (an image's thumbnail, a PDF's icon and name, each with ✕), filled by the box's + (a file dialog), by pasting an
//! image or files, and by dropping files on the box. Sent with the message (Shell::send). A file that isn't an image
//! or a PDF goes as its path, put in what's written.

use std::{path::PathBuf, rc::Rc};

use client_core::{attach::Picked, copy::say, inboxask::Attachment};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::prelude::*;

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
    shell.chat.attach.connect_clicked(move |button| {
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
    shell.chat.input.connect_paste_clipboard(move |view| {
        let Some(shell) = weak.upgrade() else { return };
        let clipboard = view.clipboard();
        let formats = clipboard.formats();
        if formats.contains_type(gdk::FileList::static_type()) {
            view.stop_signal_emission_by_name("paste-clipboard");
            let weak = Rc::downgrade(&shell);
            clipboard.read_value_async(gdk::FileList::static_type(), glib::Priority::DEFAULT, gio::Cancellable::NONE, move |value| {
                let (Some(shell), Ok(value)) = (weak.upgrade(), value) else { return };
                if let Ok(files) = value.get::<gdk::FileList>() {
                    add_paths(&shell, files.files().iter().filter_map(|f| f.path()).collect());
                }
            });
        } else if formats.contains_type(gdk::Texture::static_type())
            || formats.mime_types().iter().any(|m| m.starts_with("image/"))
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
                    Err(error) => shell.failed(error.to_string()),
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
    shell.chat.composer.add_controller(drop);
}

pub(crate) fn add_paths(shell: &Rc<Shell>, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    add(shell, move || paths.iter().map(|p| Ok(client_core::attach::from_path(p))).collect());
}

/// What's picked, read and made ready off the window's thread (an image scaled down takes a while), then attached.
fn add(shell: &Rc<Shell>, pick: impl FnOnce() -> Vec<Result<Picked, String>> + Send + 'static) {
    let task = tokio::spawn(async move {
        let picked = tokio::task::spawn_blocking(pick).await.unwrap_or_default();
        Ok::<_, client_core::connection::Error>(picked)
    });
    shell.finish(task, |shell, picked| {
        for picked in picked {
            match picked {
                Ok(Picked::Attached(attachment)) => {
                    let mut held = shell.attachments.borrow_mut();
                    if held.len() < Attachment::MOST {
                        held.push(attachment);
                    }
                }
                // (a file that isn't one: its path in what's written, at the caret)
                Ok(Picked::Path(path)) => {
                    let buffer = shell.chat.input.buffer();
                    buffer.insert_at_cursor(&format!("{} ", path.display()));
                }
                Err(error) => shell.failed(error),
            }
        }
        redraw(shell);
    });
}

/// Taken to send: the strip emptied.
pub fn take(shell: &Rc<Shell>) -> Vec<Attachment> {
    let taken = std::mem::take(&mut *shell.attachments.borrow_mut());
    redraw(shell);
    taken
}

/// The chips drawn again from what's attached.
pub fn redraw(shell: &Rc<Shell>) {
    let strip = &shell.chat.attached;
    while let Some(child) = strip.first_child() {
        strip.remove(&child);
    }
    let held = shell.attachments.borrow();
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
                let mut held = shell.attachments.borrow_mut();
                if at < held.len() {
                    held.remove(at);
                }
            }
            redraw(&shell);
        });
        chip.append(&remove);
        strip.append(&chip);
    }
}
