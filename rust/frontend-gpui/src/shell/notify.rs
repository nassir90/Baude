//! Desktop notifications for chats that finish or ask while out of sight (windowsignal.WindowSignal.tell_desktop):
//! client_core::notify says what, client_core::banner posts it (org.freedesktop.Notifications; macOS's notifier). A
//! click brings the window up with that chat open. schema/ui ChatNotification.element.

use client_core::{
    banner::Banners,
    notify::{self, Change, Sight},
    state::MainPage,
};
use gpui::{AppContext, Context, Window};

use super::Shell;

#[derive(Default)]
pub(super) struct NotifyState {
    core: notify::Notifier,
    pub(super) banners: Option<Banners>,
    /// The window's in front (as it was last activated or left).
    pub(super) active: bool,
}

impl Shell {
    /// Its window coming in front or going behind: a chat looked at, its notification taken back.
    pub(super) fn notify_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notify.active = window.is_window_active();
        self.notify_refresh(cx);
    }

    pub(super) fn banners(&mut self, cx: &mut Context<Self>) -> Banners {
        if let Some(b) = &self.notify.banners {
            return b.clone();
        }
        let (banners, mut clicks) = Banners::new();
        let handle = self.window;
        cx.spawn(async move |weak, cx| {
            while let Some(chat) = clicks.recv().await {
                let gone = cx
                    .update_window(handle, |_, window, cx| {
                        window.activate_window();
                        let _ = weak.update(cx, |this, cx| {
                            // (Meta's: Meta shown)
                            if client_core::meta::is_notice_chat(&chat) {
                                this.show_main(MainPage::Meta, cx);
                                this.meta.input.update(cx, |i, cx| i.focus(window, cx));
                            } else {
                                this.open_chat(chat, window, cx)
                            }
                        });
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        })
        .detach();
        self.notify.banners = Some(banners.clone());
        banners
    }

    /// Looks at the hosts' state after every change and posts or withdraws what it says.
    pub(super) fn notify_refresh(&mut self, cx: &mut Context<Self>) {
        let open = self.view.selected_chat.clone();
        let looking = self.notify.active && self.view.main == MainPage::Chat;
        let core = &mut self.notify.core;
        let changes = self.network.read(|app| core.update(app, Sight { open: open.as_ref(), looking }));
        if changes.is_empty() {
            return;
        }
        let on = self.setting_value("notify") != serde_json::Value::Bool(false);
        for change in changes {
            match change {
                Change::Post(notice) if on => {
                    let picture = notice.picture.as_ref().and_then(|key| self.picture(key));
                    self.banners(cx).post(&notice, picture);
                }
                Change::Post(_) => {}
                Change::Withdraw(chat) => {
                    if let Some(b) = &self.notify.banners {
                        b.withdraw(&chat);
                    }
                }
            }
        }
    }
}
