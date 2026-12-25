//! The large view (frontend_gpui::large_view) as Baude has it: the pictures and linked files of the chat, a host's
//! brought here, the voice card over it, and Files' pictures opened in it.

use std::{path::{Path, PathBuf}, sync::{Arc, atomic::AtomicU64}};

use client_core::{copy::say, linked_media::Kind};
use frontend_gpui::media::{File, Media, play::Playing};
use gpui::{AnyElement, App, Context, Entity, FocusHandle, Task, WeakEntity, Window};

pub use frontend_gpui::large_view::*;
use super::{Shell, linked_media::{self, InView as _}};

/// A folder's pictures, videos, sounds and PDFs (paths) as the large view goes through them, each read as it's shown.
pub(super) fn files(paths: &[String]) -> Vec<Shown> {
    paths
        .iter()
        .map(|p| {
            let other = Kind::of(p).filter(|k| *k != Kind::Image).and_then(|_| File::here(p.as_ref()));
            other.map_or_else(
                || Shown { data: Arc::default(), name: client_core::side_panel::files::base(p), path: Some(p.clone()), ..Shown::default() },
                |file| file.shown(),
            )
        })
        .collect()
}

impl LargeViewHost for Shell {
    type Panel = super::voice::ViewerCard;

    fn large(&self) -> &Option<Lightbox<Self::Panel>> {
        &self.lightbox
    }
    fn large_mut(&mut self) -> &mut Option<Lightbox<Self::Panel>> {
        &mut self.lightbox
    }
    fn large_said(&mut self, said: String, cx: &mut Context<Self>) {
        self.toast(said, cx);
    }
    fn large_failed(&mut self, why: String, _: &mut Window, cx: &mut Context<Self>) {
        self.failure = Some(why);
        cx.notify();
    }

    /// Every picture of what's drawn, in order, and the files its replies link (the large view steps through them).
    fn pictures(&self) -> Vec<Shown> {
        let mut out = Vec::new();
        // (this chat's own: what's drawn last may be another's, on another host)
        let base = self.link_base();
        for block in self.shown.iter() {
            if let client_core::history::ChatBlock::Reply(text) = block.as_ref() {
                // (a reply's linked files among them, where it links them)
                out.extend(linked_media::of_reply(text, base.as_ref()).iter().map(File::shown));
            }
            client_core::pictures::visit_chat_images(std::slice::from_ref(block), |tool, image| {
                out.push(match tool {
                    Some(tool) => shown_from(tool, image, base.as_ref()),
                    None => shown_sent(image),
                });
            });
        }
        out
    }

    fn light_file(&self, from: (String, String), path: PathBuf, cx: &mut Context<Self>) -> Task<Option<PathBuf>> {
        Shell::light_file(self, from, path, cx)
    }
    fn media(&self, file: &File, got: Arc<AtomicU64>, cx: &mut Context<Self>) -> Task<Result<Media, String>> {
        Shell::media(self, file, got, cx)
    }
    /// (a sound's the same one its card plays: it goes on from there)
    fn player(file: &File, media: Media, shell: &WeakEntity<Self>, cx: &mut App) -> Entity<Playing> {
        if file.kind == Kind::Audio { linked_media::sound(file, shell, cx) } else { linked_media::playing(file, Some(media), shell, cx) }
    }
    fn peaks(file: &File) -> Vec<f32> {
        linked_media::peaks(file)
    }
    fn preview(file: &File) -> Option<Arc<client_core::encoded::Encoded>> {
        linked_media::preview_of(file)
    }
    fn need_picture(&mut self, path: &str, cx: &mut Context<Self>) -> Option<bool> {
        Shell::need_picture(self, path, cx)
    }
    /// What to give the focus back to once a view opened now closes: what has it, or, where that's only what a press
    /// falls on (the transcript, the window), the box the press took it from.
    fn focus_before(&mut self, window: &Window, cx: &App) -> Option<FocusHandle> {
        let focused = window.focused(cx);
        let fell = focused.as_ref().is_some_and(|f| *f == self.chat_focus || *f == self.root_focus);
        self.pressed_from.take().and_then(|f| f.upgrade()).filter(|_| fell).or(focused)
    }
    fn large_escape(&mut self, held: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.escape_spent = true;
        if !held {
            self.escape_viewer(window, cx);
        }
    }
    fn large_corner(&self, button: impl FnOnce() -> gpui::Stateful<gpui::Div>, bottom: f32, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.viewer_voice(button, bottom, window, cx)
    }
    fn open_outside(&mut self, shown: &Shown, cx: &mut Context<Self>) {
        match (&shown.media, &shown.from, &shown.path) {
            (Some(file), ..) => self.open_file_outside(file, cx),
            (None, Some(from), Some(path)) => self.open_picture_outside(from.clone(), path.into(), Arc::clone(&shown.data), cx),
            _ => launch(shown, false, cx),
        }
    }
    fn show_in_files(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.open_in_files(path, false, cx);
    }
}

impl Shell {
    /// Gone from the window of frame (None: the Baude window) with the chat it was over; one over another window stays.
    pub(super) fn lightbox_left(&mut self, frame: Option<u64>) {
        let id = frame.unwrap_or(self.window.window_id().as_u64());
        self.lightbox.take_if(|l| l.window.window_id().as_u64() == id);
        self.row_menu_open.take_if(|m| m.over_id().as_u64() == id);
    }

    /// A press begins in window: what has its focus, before what's pressed takes it (focus_before).
    pub(super) fn press_began(&mut self, window: &Window, cx: &gpui::App) {
        self.pressed_from = window.focused(cx).map(|f| f.downgrade());
        self.escape_spent = false;
    }

    /// Let go of: forgotten once what the click opens has read it, never left for one a key, or a file come later, opens.
    /// One clicked in Files is opened by the next draw: kept for that (lightbox_view).
    pub(super) fn press_ended(shell: gpui::WeakEntity<Self>, cx: &mut gpui::App) {
        cx.defer(move |cx| {
            let _ = shell.update(cx, |this, cx| {
                if !this.side.files.read(cx).opening() {
                    this.pressed_from = None;
                }
            });
        });
    }

    /// The window's part that hears it (an element under an open menu wouldn't).
    pub(super) fn hears_presses_end(shell: gpui::WeakEntity<Self>) -> impl gpui::IntoElement {
        gpui_kit::press::any_release(move |_, cx| Self::press_ended(shell.clone(), cx))
    }

    /// The large view, while it's open (or flying back into its picture): over the dialogs or under them, asked for each.
    pub(super) fn lightbox_view(&mut self, over_dialog: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // (a picture clicked in Files: opened among its folder's, out of the middle)
        let main = !over_dialog && window.window_handle() == self.window;
        let opening = main && self.side.files.read(cx).opening();
        if main && let Some((paths, at)) = self.side.files.update(cx, |files, _| files.take_lightbox()) {
            let items = files(&paths);
            if let Some(me) = items.get(at).cloned() {
                self.open_picture_among(&me, Some(items), None, window, cx);
            }
        }
        // (a host's file clicked there: opened among its folder's, or brought here to be read)
        if main
            && let Some((path, beside)) = self.side.files.update(cx, |files, _| files.take_elsewhere())
            && let Some(chat) = self.view.selected_chat.clone()
        {
            let from = (chat.host, chat.id);
            let beside = beside.iter().filter_map(|(path, item)| linked_media::there(&from, path, item)).collect();
            self.open_there(from, path.into(), beside, window.window_handle(), cx);
        }
        if opening {
            self.pressed_from = None;
        }
        self.large_view(over_dialog, window, cx)
    }
}

/// A picture the person sent, as it's shown (it came with no file's name).
pub fn shown_sent(image: &client_core::history::ToolImage) -> Shown {
    Shown { data: Arc::clone(&image.data), name: say("images.untitled", &[]), ..Shown::default() }
}

/// A tool's picture as the large view shows it, in the chat being drawn.
pub fn shown_of(tool: &client_core::history::ToolCall, image: &client_core::history::ToolImage) -> Shown {
    shown_from(tool, image, super::md_links::base().as_ref())
}

/// A tool's picture in base's chat: named for the file it read, if it read one, which is on that chat's host.
fn shown_from(tool: &client_core::history::ToolCall, image: &client_core::history::ToolImage, base: Option<&super::md_links::Base>) -> Shown {
    let path = client_core::tool_view::read_path(tool);
    let from = match base {
        Some(super::md_links::Base::Remote { host, session, .. }) if path.is_some() => Some((host.clone(), session.clone())),
        _ => None,
    };
    Shown {
        data: Arc::clone(&image.data),
        name: path
            .as_deref()
            .map(|p| p.rsplit('/').next().unwrap_or(p).to_owned())
            .unwrap_or_else(|| say("images.untitled", &[])),
        path,
        from,
        ..Shown::default()
    }
}

#[cfg(test)]
mod tests {
    use super::super::md_links::Base;
    use super::*;
    use client_core::history::{ToolCall, ToolImage};

    #[test]
    fn a_picture_read_on_another_host_is_that_hosts() {
        let tool = |input| ToolCall {
            id: "a".into(), name: "Read".into(), input, description: String::new(), body: String::new(), output: None,
            images: Vec::new(), failed: false, ended: true, interrupted: false, background: None,
        };
        let image = ToolImage { media_type: "image/png".into(), data: Arc::new(vec![1u8].into()) };
        let read = tool(serde_json::json!({"file_path": "/tmp/shot.png"}));
        let there = Base::Remote { host: "other".into(), session: "s".into(), folder: None, home: None };
        let from = |tool: &ToolCall, base: Option<&Base>| {
            let shown = shown_from(tool, &image, base);
            (shown.file().map(std::path::Path::to_path_buf), shown.from)
        };
        // (never the file at that path on this machine)
        assert_eq!(from(&read, Some(&there)), (None, Some(("other".into(), "s".into()))));
        assert_eq!(from(&read, Some(&Base::Here("/tmp".into()))), (Some("/tmp/shot.png".into()), None));
        assert_eq!(from(&tool(serde_json::json!({})), Some(&there)), (None, None));
    }
}
