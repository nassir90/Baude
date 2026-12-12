//! What's attached to the message being written (GTK's attachments.rs, chatinput.Attachment and attachment_widget):
//! its chips over the box (an image's thumbnail, a PDF's icon and name, each with ✕), filled by the box's + (a file
//! dialog), by pasting an image or files, and by dropping files on the box. Sent with the message (Shell::send). A file
//! that isn't an image or a PDF goes as its path, put in what's written. What a file is made into (an image scaled to
//! what the API takes) is client-core's (attach.rs).

use std::{path::PathBuf, sync::Arc};

use client_core::{attach::Picked, copy::say, inboxask::Attachment, state::HostItem};
use gpui::{
    AnyElement, ClipboardEntry, Context, InteractiveElement, IntoElement, ParentElement, PathPromptOptions, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, px,
};
use gpui_kit::ActiveTheme;

use super::{
    Shell,
    lightbox::Shown,
    view::{row, tinted},
};

/// One thing attached, its bytes shared with the large view.
#[derive(Clone)]
pub(super) struct Held {
    name: String,
    media_type: String,
    data: Arc<[u8]>,
}

impl Held {
    fn of(attachment: Attachment) -> Self {
        Held { name: attachment.name, media_type: attachment.media_type, data: attachment.data.into() }
    }

    pub(super) fn attachment(&self) -> Attachment {
        Attachment { name: self.name.clone(), media_type: self.media_type.clone(), data: self.data.to_vec() }
    }

    fn shown(&self) -> Shown {
        Shown { data: self.data.clone(), name: self.name.clone(), path: None }
    }

    fn picture(&self) -> bool {
        self.media_type != "application/pdf"
    }
}

impl Shell {
    /// The box's +: files picked in a dialog, attached.
    pub(super) fn attach_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(say("attachments.attach_tip", &[]).into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = weak.update(cx, |this, cx| this.attach_paths(paths, cx));
            }
        })
        .detach();
    }

    pub(super) fn attach_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.attach_with(move || paths.iter().map(|p| Ok(client_core::attach::from_path(p))).collect(), cx);
    }

    /// A paste into the box: files copied (in Finder) attached as dropped ones are, an image with no text beside it
    /// attached rather than pasted; true if it took the paste (anything else is pasted as text, as ever).
    pub(super) fn paste_attach(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else { return false };
        let entries = item.entries();
        let paths: Vec<PathBuf> = entries
            .iter()
            .filter_map(|e| match e {
                ClipboardEntry::ExternalPaths(p) => Some(p.paths().to_vec()),
                _ => None,
            })
            .flatten()
            .collect();
        if !paths.is_empty() {
            self.attach_paths(paths, cx);
            return true;
        }
        // (anything with text in it pasted as text: a browser's or a sheet's copy lists a picture too)
        if entries.iter().any(|e| matches!(e, ClipboardEntry::String(_))) {
            return false;
        }
        let Some(bytes) = entries.iter().find_map(|e| match e {
            ClipboardEntry::Image(image) => Some(image.bytes.clone()),
            _ => None,
        }) else {
            return false;
        };
        let name = say("attachments.pasted", &[]);
        self.attach_with(move || vec![client_core::attach::image(name, bytes).map(Picked::Attached)], cx);
        true
    }

    /// What's picked, read and made ready off the window's thread (an image scaled down takes a while), then attached
    /// to the chat it was picked in, even if another's opened before it's ready.
    fn attach_with(&mut self, pick: impl FnOnce() -> Vec<Result<Picked, String>> + Send + 'static, cx: &mut Context<Self>) {
        let chat = self.view.selected_chat.clone();
        let task = self.runtime.spawn_blocking(pick);
        cx.spawn(async move |weak, cx| {
            let picked = task.await.unwrap_or_default();
            let _ = weak.update(cx, |this, cx| this.attach_picked(chat, picked, cx));
        })
        .detach();
    }

    fn attach_picked(&mut self, chat: Option<HostItem>, picked: Vec<Result<Picked, String>>, cx: &mut Context<Self>) {
        let here = self.view.selected_chat == chat;
        let mut paths = String::new();
        for picked in picked {
            match picked {
                Ok(Picked::Attached(attachment)) => {
                    let held = self.attachments.entry(chat.clone()).or_default();
                    if held.len() < Attachment::MOST {
                        held.push(Held::of(attachment));
                    } else {
                        self.failure =
                            Some(say("attachments.too_many", &[("most", (Attachment::MOST as i64).into())]));
                    }
                }
                // (a file that isn't one: its path in what's written, at the caret, while its chat's still open)
                Ok(Picked::Path(path)) if here => paths.push_str(&format!("{} ", path.display())),
                Ok(Picked::Path(_)) => {}
                Err(error) => self.failure = Some(error),
            }
        }
        if !paths.is_empty() {
            let composer = self.composer.clone();
            let _ = self.window.update(cx, |_, window, cx| {
                composer.update(cx, |input, cx| input.insert(paths, window, cx));
            });
        }
        cx.notify();
    }

    /// Sent: the first `count` of chat's taken off (any attached since stay).
    pub(super) fn attachments_sent(&mut self, chat: &Option<HostItem>, count: usize) {
        if let Some(held) = self.attachments.get_mut(chat) {
            held.drain(..count.min(held.len()));
            if held.is_empty() {
                self.attachments.remove(chat);
            }
        }
    }

    /// The chips over the box, while anything's attached: an image's thumbnail (clicked, the large view stepping
    /// through what's attached), a PDF's icon and name; each with ✕.
    pub(super) fn attach_strip(&self, card_radius: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let held = self.attachments.get(&self.view.selected_chat).filter(|h| !h.is_empty())?;
        let theme = cx.theme().clone();
        let pictures: Vec<Shown> = held.iter().filter(|h| h.picture()).map(Held::shown).collect();
        let shell = cx.entity().downgrade();
        let chips = held.iter().enumerate().map(|(at, h)| {
            let remove = div()
                .id(("attach-remove", at))
                .size(px(24.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(|s| s.bg(theme.foreground.opacity(0.1)))
                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("common.remove", &[])).build(window, cx))
                .child(tinted("adwaita/window-close-symbolic.svg", theme.foreground))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let chat = this.view.selected_chat.clone();
                    if let Some(held) = this.attachments.get_mut(&chat)
                        && at < held.len()
                    {
                        held.remove(at);
                    }
                    cx.notify();
                }));
            let name: SharedString = h.name.clone().into();
            let chip = row().id(("attach-chip", at)).gap(px(4.)).flex_shrink_0();
            if h.picture() {
                // (.attach-chip.image: no plate, the thumbnail fitted in 48 px, rounded)
                let (w, h_) = super::lightbox::dims(&h.data);
                let scale = (48. / w).min(48. / h_);
                let me = h.shown();
                let thumb = div()
                    .id(("attach-thumb", at))
                    .w(px(w * scale))
                    .h(px(h_ * scale))
                    .rounded(px(6.))
                    .overflow_hidden()
                    .child(img(super::lightbox::image_of(&me)).size_full().rounded(px(6.)));
                let key = format!("attach:{at}");
                chip.child(super::lightbox::interactive_among(thumb, key, me, Some(pictures.clone()), shell.clone()))
                    .child(remove)
                    .into_any_element()
            } else {
                // (.attach-chip: the raised plate, a document's icon and its name, middle-ellipsized at 22 letters)
                chip.pl(px(4.))
                    .pr(px(2.))
                    .py(px(2.))
                    .rounded(px(card_radius))
                    // (baude.raised: the code block's fill)
                    .bg(theme.foreground.opacity(0.06))
                    .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(name.clone()).build(window, cx))
                    .child(tinted("adwaita/x-office-document-symbolic.svg", theme.foreground))
                    .child(div().child(middle(&h.name, 22)))
                    .child(remove)
                    .into_any_element()
            }
        });
        Some(row().gap(px(6.)).flex_wrap().children(chips).into_any_element())
    }
}

/// text cut to n letters in its middle (Pango's middle ellipsizing: a file's name keeps its start and its extension).
fn middle(text: &str, n: usize) -> String {
    let letters: Vec<char> = text.chars().collect();
    if letters.len() <= n {
        return text.to_owned();
    }
    let head = (n - 1).div_ceil(2);
    let tail = n - 1 - head;
    letters[..head].iter().chain(['…'].iter()).chain(letters[letters.len() - tail..].iter()).collect()
}
