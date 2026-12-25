//! What's attached to the message being written:
//! its chips over the box (an image's thumbnail, a PDF's icon and name, each with ✕), filled by the box's + (a file
//! dialog), by pasting an image or files, and by dropping files on the box. Sent with the message (Shell::send). A file
//! that isn't an image or a PDF the model reads, of any size, goes to the chat's host as a file (client_core::filesend),
//! its chip saying how much of it is there. What a file is made into (an image scaled to what the API takes) is
//! client-core's (attach.rs).

use std::{path::PathBuf, sync::Arc};

use client_core::{
    attach::Picked,
    copy::say,
    filesend::{GivenFile, Progress},
    inboxask::Attachment,
    resend::Attached,
    state::HostItem,
};
use gpui::{
    AnyElement, ClipboardEntry, Context, InteractiveElement, IntoElement, ParentElement, PathPromptOptions, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_kit::ActiveTheme;

use super::{
    Shell,
    lightbox::Shown,
    view::{row, tinted},
};

/// A picture's thumbnail fits in this square.
const THUMB: f32 = 48.;

/// One thing attached.
#[derive(Clone)]
pub(super) struct Held {
    /// Which one it is: what a send took off, and what ✕ removes (an index goes stale as others come and go).
    pub(super) id: u64,
    what: What,
}

#[derive(Clone)]
enum What {
    /// In the message itself, its bytes shared with the large view.
    Inline { name: String, media_type: String, data: Arc<client_core::encoded::Encoded> },
    /// Sent to the chat's host as a file, read from where it is as it goes.
    File(GivenFile, Progress),
}

impl Held {
    pub(super) fn of(attached: Attached) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let what = match attached {
            Attached::Inline(a) => What::Inline { name: a.name, media_type: a.media_type, data: Arc::new(a.data.into()) },
            Attached::File(file) => What::File(file, Progress::default()),
        };
        Held { id, what }
    }

    pub(super) fn attached(&self) -> Attached {
        match &self.what {
            What::Inline { .. } => Attached::Inline(self.inline().expect("inline")),
            What::File(file, _) => Attached::File(file.clone()),
        }
    }

    /// As it goes in the message itself, if it does.
    pub(super) fn inline(&self) -> Option<Attachment> {
        match &self.what {
            What::Inline { name, media_type, data } => Some(Attachment { name: name.clone(), media_type: media_type.clone(), data: data.to_vec() }),
            What::File(..) => None,
        }
    }

    /// As its chat's host is sent it, if it's a file, and how much of it is there.
    pub(super) fn file(&self) -> Option<(GivenFile, Progress)> {
        match &self.what {
            What::Inline { .. } => None,
            What::File(file, done) => Some((file.clone(), done.clone())),
        }
    }

    fn name(&self) -> &str {
        match &self.what {
            What::Inline { name, .. } => name,
            What::File(file, _) => &file.name,
        }
    }

    /// A picture's, as the large view has it.
    fn picture(&self) -> Option<Shown> {
        match &self.what {
            What::Inline { name, media_type, data } if media_type != "application/pdf" => Some(Shown { data: data.clone(), name: name.clone(), ..Default::default() }),
            _ => None,
        }
    }
}

/// A file on its way to its chat's host with a message, under it: its chip, a line along its foot for how much is there.
pub(super) fn going_chip(file: &GivenFile, done: &Progress, cx: &gpui::App) -> AnyElement {
    let (theme, done) = (cx.theme(), done.get().min(file.size));
    let said = client_core::filesend::progress_said(&middle(&file.name, 40), done, file.size);
    let part = if file.size == 0 { 1. } else { done as f32 / file.size as f32 };
    div()
        .relative()
        .overflow_hidden()
        .max_w_full()
        .rounded(px(8.))
        .bg(theme.foreground.opacity(0.06))
        .child(row().gap(px(6.)).pl(px(6.)).pr(px(10.)).pt(px(4.)).pb(px(6.))
            .child(tinted("adwaita/x-office-document-symbolic.svg", theme.foreground))
            .child(div().min_w_0().child(said)))
        .child(div().absolute().left_0().bottom_0().h(px(2.)).w_full().bg(theme.foreground.opacity(0.1)))
        .child(div().absolute().left_0().bottom_0().h(px(2.)).w(gpui::relative(part)).bg(theme.primary))
        .into_any_element()
}

/// Whose box a tray is: a chat's (the open one, or None: a new chat's), or an Inbox ask's box (its host's, its id),
/// whose replies take images and PDFs as the chat's box does (P837-1).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Tray {
    Chat(Option<HostItem>),
    Ask(HostItem),
}

impl Shell {
    /// Whose box it is: the open chat, or None, a new chat's (a chat no host has is sent as a new one).
    pub(super) fn box_key(&self) -> Option<HostItem> {
        self.view.selected_chat.clone().filter(|chat| !chat.host.is_empty())
    }

    /// What's attached to that box, if anything.
    pub(super) fn tray_held(&self, tray: &Tray) -> Option<&Vec<Held>> {
        match tray {
            Tray::Chat(chat) => self.attachments.get(chat),
            Tray::Ask(ask) => self.ask_attachments.get(ask),
        }
    }

    fn tray_held_mut(&mut self, tray: &Tray) -> &mut Vec<Held> {
        match tray {
            Tray::Chat(chat) => self.attachments.entry(chat.clone()).or_default(),
            Tray::Ask(ask) => self.ask_attachments.entry(ask.clone()).or_default(),
        }
    }

    /// The inbox-ask:attached scene's: a picture (a gradient made here) and a PDF on an ask's box.
    pub(super) fn scene_attach(&mut self, ask: HostItem) {
        let picture = image::RgbaImage::from_fn(320, 200, |x, y| image::Rgba([(60 + x / 2) as u8, 110, (140 + y / 2) as u8, 255]));
        let mut png = Vec::new();
        let _ = image::DynamicImage::ImageRgba8(picture).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png);
        let held = self.ask_attachments.entry(ask).or_default();
        held.push(Held::of(Attached::Inline(Attachment { name: "mockup.png".into(), media_type: "image/png".into(), data: png })));
        held.push(Held::of(Attached::Inline(Attachment { name: "release-checklist.pdf".into(), media_type: "application/pdf".into(), data: b"%PDF-1.4\n%scene\n".to_vec() })));
    }

    /// The box's +: files picked in a dialog, attached.
    pub(super) fn attach_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tray = Tray::Chat(self.box_key());
        self.attach_dialog_to(tray, window, cx);
    }

    /// A box's +: files picked in a dialog, attached to it.
    pub(super) fn attach_dialog_to(&mut self, tray: Tray, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(say("attachments.attach_tip", &[]).into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = weak.update(cx, |this, cx| this.attach_paths_to(tray, paths, cx));
            }
        })
        .detach();
    }

    pub(super) fn attach_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let tray = Tray::Chat(self.box_key());
        self.attach_paths_to(tray, paths, cx);
    }

    pub(super) fn attach_paths_to(&mut self, tray: Tray, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.attach_with(tray, move || paths.iter().map(|p| client_core::attach::from_path(p)).collect(), cx);
    }

    /// A paste into the box: files copied (in Finder) attached as dropped ones are, an image with no text beside it
    /// attached rather than pasted; true if it took the paste (anything else is pasted as text, as ever).
    pub(super) fn paste_attach(&mut self, cx: &mut Context<Self>) -> bool {
        let tray = Tray::Chat(self.box_key());
        self.paste_attach_to(tray, cx)
    }

    /// A paste into a box (paste_attach's), what's attached going to it.
    pub(super) fn paste_attach_to(&mut self, tray: Tray, cx: &mut Context<Self>) -> bool {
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
            self.attach_paths_to(tray, paths, cx);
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
        self.attach_with(tray, move || vec![client_core::attach::image(name, bytes).map(Picked::Attached)], cx);
        true
    }

    /// A paste of a copy with HTML (a web page's, a chat app's, a document's): its lists and marks kept as Markdown,
    /// which its plain text drops (client_core::paste, as GTK's); true if it took the paste (none of that in its HTML,
    /// or no HTML: pasted as plain text, as ever).
    pub(super) fn paste_html(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(markdown) = clipboard_html().and_then(|html| client_core::paste::html_to_markdown(&html)) else {
            return false;
        };
        // (in place of what's selected, as a paste is: no / or @ list opened by what's in it, the cursor kept in view)
        self.composer.update(cx, |input, cx| input.paste_text(&markdown, window, cx));
        true
    }

    /// What's picked, read and made ready off the window's thread (an image scaled down takes a while), then attached
    /// to the chat it was picked in, even if another's opened before it's ready.
    fn attach_with(&mut self, tray: Tray, pick: impl FnOnce() -> Vec<Result<Picked, String>> + Send + 'static, cx: &mut Context<Self>) {
        let task = self.runtime.spawn_blocking(pick);
        cx.spawn(async move |weak, cx| {
            let picked = task.await.unwrap_or_default();
            let _ = weak.update(cx, |this, cx| this.attach_picked(tray, picked, cx));
        })
        .detach();
    }

    fn attach_picked(&mut self, tray: Tray, picked: Vec<Result<Picked, String>>, cx: &mut Context<Self>) {
        let mut paths = String::new();
        let mut over = false;
        for picked in picked {
            let attached = match picked {
                Ok(Picked::Attached(attachment)) => Attached::Inline(attachment),
                Ok(Picked::File(file)) => Attached::File(file),
                // (a folder's never sent: its path's in what's written, for an agent on this machine alone)
                Ok(Picked::Folder(path)) => {
                    match self.away(&tray) {
                        None => paths.push_str(&format!("{} ", path.display())),
                        Some(host) => {
                            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
                            self.failure = Some(say("attachments.folder", &[("name", name.into()), ("host", host.into())]));
                        }
                    }
                    continue;
                }
                Err(error) => {
                    self.failure = Some(error);
                    continue;
                }
            };
            let held = self.tray_held_mut(&tray);
            if held.len() < Attachment::MOST { held.push(Held::of(attached)) } else { over = true }
        }
        if over {
            self.failure = Some(say("attachments.too_many", &[("most", (Attachment::MOST as i64).into())]));
        }
        if !paths.is_empty() { self.write_paths(&tray, paths, cx); }
        cx.notify();
    }

    /// Paths put in a box: at its caret, or, its chat no longer the open one, after its draft.
    fn write_paths(&mut self, tray: &Tray, paths: String, cx: &mut Context<Self>) {
        let input = match tray {
            Tray::Chat(chat) if self.box_key() == *chat => Some(self.composer.clone()),
            Tray::Chat(Some(chat)) => {
                let draft = self.drafts.get(chat).map(|t| t.to_string()).unwrap_or_default();
                self.drafts.insert(chat.clone(), super::outgoing::after(&draft, &paths).into());
                None
            }
            Tray::Chat(None) => None,
            Tray::Ask(ask) => self.inbox_inputs.writes.get(ask).cloned(),
        };
        let Some(input) = input else { return };
        let _ = self.window.update(cx, |_, window, cx| input.update(cx, |input, cx| input.insert(paths, window, cx)));
    }

    /// The name of the host a box's chat is on, if it isn't this machine.
    fn away(&self, tray: &Tray) -> Option<String> {
        let host = match tray {
            Tray::Chat(Some(item)) | Tray::Ask(item) => item.host.clone(),
            Tray::Chat(None) => self.host_for_new()?,
        };
        let here = self.network.read(|app| app.hosts.remotes.get(&host).is_some_and(|r| r.is_local()));
        (!here).then(|| self.new_host_name(&host))
    }

    /// ✕ on a chip: what its host has of a file already sent some of is let go of there.
    fn detach(&mut self, tray: &Tray, id: u64) {
        let gone: Vec<_> = self.tray_held_mut(tray).extract_if(.., |h| h.id == id).collect();
        let chat = match tray {
            Tray::Chat(chat) => chat.clone(),
            Tray::Ask(ask) => self.asking(ask),
        };
        let Some(chat) = chat else { return };
        for (file, _) in gone.iter().filter_map(Held::file).filter(|(_, done)| done.get() > 0) {
            let (network, chat) = (self.network.clone(), chat.clone());
            self.runtime.spawn(async move { network.drop_file(&chat, &file).await });
        }
    }

    /// The chips over the box, while anything's attached: an image's thumbnail (clicked, the large view stepping
    /// through what's attached), a document's icon and name, a file's size too; each with ✕.
    pub(super) fn attach_strip(&self, card_radius: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.attach_strip_of(&Tray::Chat(self.box_key()), card_radius, cx)
    }

    /// A box's chips (attach_strip's), over the chat's box or an ask's.
    pub(super) fn attach_strip_of(&self, tray: &Tray, card_radius: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let held = self.tray_held(tray).filter(|h| !h.is_empty())?;
        let ids = match tray {
            Tray::Chat(_) => String::from("chat"),
            Tray::Ask(ask) => format!("ask-{}-{}", ask.host, ask.id),
        };
        let theme = cx.theme().clone();
        let pictures: Vec<Shown> = held.iter().filter_map(Held::picture).collect();
        let shell = cx.entity().downgrade();
        let chips = held.iter().enumerate().map(|(at, h)| {
            let id = h.id;
            let tray = tray.clone();
            let remove = div()
                .id(SharedString::from(format!("attach-remove-{ids}-{at}")))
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
                // (the box keeps the keyboard: Space, Enter and Escape are its own while it's dictated into)
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.detach(&tray, id);
                    cx.notify();
                }));
            let name: SharedString = h.name().to_owned().into();
            let chip = row().id(SharedString::from(format!("attach-chip-{ids}-{at}"))).gap(px(4.)).flex_shrink_0();
            if let Some(me) = h.picture() {
                // (.attach-chip.image: no plate, the thumbnail fitted in 48 px, rounded)
                let (w, h_) = super::lightbox::dims(&me.data);
                let scale = (THUMB / w).min(THUMB / h_);
                let thumb = div()
                    .id(SharedString::from(format!("attach-thumb-{ids}-{at}")))
                    .w(px(w * scale))
                    .h(px(h_ * scale))
                    .rounded(px(6.))
                    .overflow_hidden()
                    .child(frontend_gpui::picture::rounded_thumbnail(&me.data, px(THUMB), gpui::ObjectFit::Contain, px(6.)).size_full());
                let key = format!("attach:{ids}:{at}");
                chip.child(super::lightbox::interactive_among(thumb, key, me, Some(pictures.clone()), shell.clone()))
                    .child(remove)
                    .into_any_element()
            } else {
                // (.attach-chip: the raised plate, a document's icon and its name, middle-ellipsized at 22 letters)
                chip.pl(px(4.))
                    .pr(px(2.))
                    .py(px(2.))
                    .rounded(px(card_radius))
                    // (the code block's fill)
                    .bg(theme.foreground.opacity(0.06))
                    .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(name.clone()).build(window, cx))
                    .child(tinted("adwaita/x-office-document-symbolic.svg", theme.foreground))
                    .child(div().child(middle(h.name(), 22)))
                    .children(h.file().map(|(file, _)| {
                        let size = client_core::size::said(Some(file.size as f64), client_core::size::Bytes::Decimal);
                        div().text_color(theme.muted_foreground).child(size)
                    }))
                    .child(remove)
                    .into_any_element()
            }
        });
        Some(row().gap(px(6.)).flex_wrap().children(chips).into_any_element())
    }
}

/// text cut to n letters in its middle (Pango's middle ellipsizing: a file's name keeps its start and its extension).
pub(super) use frontend_gpui::ref_list::middle;

/// The clipboard's HTML, if a copy put some there (macOS's pasteboard: gpui's clipboard reads its plain text only).
#[cfg(target_os = "macos")]
fn clipboard_html() -> Option<String> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeHTML};
    let board = NSPasteboard::generalPasteboard();
    // (unsafe for the extern static's read, not the call)
    let html = unsafe { board.stringForType(NSPasteboardTypeHTML) }?;
    Some(html.to_string())
}

#[cfg(not(target_os = "macos"))]
fn clipboard_html() -> Option<String> {
    None
}
