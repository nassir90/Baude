//! Desktop notifications (GTK's Shell::tell_desktop): a chat
//! opened in this window whose turn ends, or that starts waiting on you, while you aren't looking at it, said by the
//! desktop. client_core::notify watches and words them; frontend_gpui::notices posts them; a click on one brings the
//! window up with the chat.

use client_core::{copy::say, notify, prefs::GeneralSettings, state::HostItem};
use frontend_gpui::notices;
use gpui::{AnyWindowHandle, App, AppContext, Context, WeakEntity};

use super::Shell;

impl Shell {
    /// Watched from the open chat's first sight on; what's happened since said, unless you're looking at it (this
    /// window in front, that chat shown, no other page over it) or Settings → Notifications is off.
    pub(super) fn tell_desktop(&mut self, cx: &mut Context<Self>) {
        let open = self.view.selected_chat.clone();
        let meta = self.meta.chat();
        let watch = &mut self.turn_watch;
        let tells = self.network.read(|app| {
            if let Some(item) = &open {
                watch.watch(app, item);
            }
            if let Some(item) = &meta {
                watch.watch(app, item);
            }
            watch.changes(app)
        });
        if tells.is_empty() || !self.area.settings.notify() {
            return;
        }
        // (as the window last said: refresh runs inside the window's own updates too, where it can't be asked)
        let active = self.window_active;
        let meta_page = active && self.aside == Some(super::Aside::Meta);
        // The drawer shows the last reply, but no permission cards.
        let drawer = self.voice.drawer && self.voice.drawer_frame.map_or(active, |frame| cx.active_window() == Some(frame));
        let chat_shown = !self.view.inbox_open && self.aside.is_none();
        // (a chat shown in another of the window's wells is looked at too)
        let mut panes = self.wells_in(None);
        panes.push(super::wells::MAIN);
        let in_pane: Vec<_> = panes.into_iter().filter(|id| *id != self.active_well()).filter_map(|id| self.well_chat(id)).collect();
        for tell in tells {
            let is_meta = meta.as_ref() == Some(&tell.item);
            if is_meta && (meta_page || (drawer && !tell.waiting)) {
                continue;
            }
            if active && ((chat_shown && open.as_ref() == Some(&tell.item)) || in_pane.contains(&tell.item)) {
                continue;
            }
            let body = notify::one_line(&tell.body);
            let title = if is_meta { "Meta".to_owned() } else if tell.title.is_empty() { say("common.untitled", &[]) } else { tell.title.clone() };
            self.post_notification(title, body, tell.item, cx);
        }
    }

    /// Meta's asking something, said if its page isn't being looked at.
    pub(super) fn meta_asks_told(&mut self, question: &str, cx: &mut Context<Self>) {
        if !self.area.settings.notify() {
            return;
        }
        if let Some(item) = self.meta.chat().filter(|_| !(self.window_active && self.aside == Some(super::Aside::Meta))) {
            self.post_notification("Meta".to_owned(), notify::one_line(question), item, cx);
        }
    }

    fn post_notification(&mut self, title: String, body: String, item: HostItem, cx: &mut Context<Self>) {
        let stamp = self.network.read(|app| {
            let bot = app.session(&item)?.bot.as_ref()?.as_ref()?;
            Some(bot.picture.as_ref()?.as_ref()?.to_string())
        });
        let face = stamp.and_then(|stamp| self.bot_pictures.get(&(item.host.clone(), item.id.clone(), stamp)).cloned());
        // (scene::render_image stores BGRA for GPUI.)
        let face = face.and_then(|face| {
            let size = face.size(0);
            let mut rgba = image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, face.as_bytes(0)?.to_vec())?;
            for pixel in rgba.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Some(rgba)
        });
        let (weak, handle) = (cx.weak_entity(), self.window);
        let accent = self.area.settings.accent().map(str::to_owned);
        let notice = notices::Notice { title, body, chat: item.clone(), face };
        notices::post(&notices::BAUDE, notice, accent.as_deref(), self.scene_still, handle, cx, move |cx| {
            Self::open_told(&weak, handle, item.clone(), cx);
        });
    }

    /// A chat picked in this machine's host's menu bar item: shown by one window, Meta's answering one, brought to
    /// the front.
    pub(super) fn show_picked_chats(&mut self, cx: &mut Context<Self>) {
        use tokio::sync::broadcast::error::RecvError;
        let (mut picked, handle) = (self.network.shown_chats(), self.window);
        cx.spawn(async move |weak, cx| {
            loop {
                let item = match picked.recv().await {
                    Ok(item) => item,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                };
                let Ok(ours) = weak.update(cx, |this, cx| this.meta_answers(cx)) else { return };
                if ours {
                    cx.update(|cx| {
                        frontend_gpui::app_window::activate(cx);
                        Self::open_told(&weak, handle, item, cx);
                    });
                }
            }
        })
        .detach();
    }

    /// A notification clicked: the window brought up with its chat.
    pub(super) fn open_told(weak: &WeakEntity<Self>, handle: AnyWindowHandle, item: HostItem, cx: &mut App) {
        let _ = cx.update_window(handle, |_, window, cx| {
            window.activate_window();
            let _ = weak.update(cx, |this, cx| {
                if this.meta.chat().as_ref() == Some(&item) {
                    this.show_aside(super::Aside::Meta, cx);
                    return;
                }
                this.view.inbox_open = false;
                this.aside = None;
                this.open_chat(item, window, cx);
            });
        });
    }
}
