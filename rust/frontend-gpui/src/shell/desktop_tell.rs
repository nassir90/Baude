//! Desktop notifications (GTK's Shell::tell_desktop): a chat
//! opened in this window whose turn ends, or that starts waiting on you, while you aren't looking at it, said by the
//! desktop. client_core::notify watches and words them; this posts them: macOS's Notification Center through
//! Baude's own notifier (notifier), Windows' toasts through gpui (desktop_toast), elsewhere notify-send; a click on it
//! brings the window up with the chat.

use client_core::{copy::say, notify, prefs::GeneralSettings, state::HostItem};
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
        // (a scene's: said on stderr, never posted, so a render doesn't announce on the desktop)
        if self.scene_still {
            eprintln!("notification: {title} — {body} ({})", notify::Watch::key(&item));
            return;
        }
        if cfg!(windows) {
            let (weak, handle) = (cx.weak_entity(), self.window);
            let key = notify::Watch::key(&item);
            super::desktop_toast::post(title, body, key, cx, move |cx| Self::open_told(&weak, handle, item.clone(), cx));
            return;
        }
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
        // (macOS shows Baude's logo itself: the picture goes without it)
        #[cfg(target_os = "macos")]
        super::notifier::post(super::notifier::Post { title, body, chat: item, picture: face.and_then(|face| notify::picture(face, None)) }, self.window, cx);
        #[cfg(not(target_os = "macos"))]
        self.notify_send(title, body, item, face, cx);
    }

    #[cfg(not(target_os = "macos"))]
    fn notify_send(&mut self, title: String, body: String, item: HostItem, face: Option<image::RgbaImage>, cx: &mut Context<Self>) {
        use std::process::{Command, Stdio};
        // (elsewhere: notify-send, waited on for its Open; one per chat, a newer one taking its place (its hint))
        let open = say("common.open", &[]);
        let accent = self.area.settings.accent().map(str::to_owned);
        let key = notify::Watch::key(&item);
        // (on a thread of its own: --wait holds till it's clicked or closed, which may be never; not the executor's)
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let id = client_core::app_list::BAUDE_DESKTOP_ID;
            let logo = face.and_then(|face| notify::picture(face, Some(&client_core::app_list::baude_logo(accent.as_deref()))))
                .or_else(|| client_core::app_list::notification_logo(accent.as_deref()).ok().flatten());
            let icon = logo.as_ref().and_then(|f| f.path().to_str()).unwrap_or(id);
            let clicked = Command::new("notify-send")
                .args([format!("--icon={icon}"), format!("--hint=string:desktop-entry:{id}")])
                .args(["--app-name=Baude", "--wait", &format!("--action=open={open}"), &format!("--hint=string:x-canonical-private-synchronous:{key}"), "--"])
                .arg(&title)
                .arg(notify::literal_body(&body))
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()
                .is_some_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "open");
            let _ = tx.send(clicked);
        });
        let handle = self.window;
        cx.spawn(async move |weak, cx| {
            let clicked = loop {
                match rx.try_recv() {
                    Ok(clicked) => break clicked,
                    Err(std::sync::mpsc::TryRecvError::Empty) => cx.background_executor().timer(std::time::Duration::from_millis(500)).await,
                    Err(_) => break false,
                }
                if weak.upgrade().is_none() {
                    return;
                }
            };
            if !clicked {
                return;
            }
            cx.update(|cx| Self::open_told(&weak, handle, item, cx));
        })
        .detach();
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
                        cx.activate(true);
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
