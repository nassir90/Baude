//! Desktop notifications for chats that finish or ask while out of sight (windowsignal.WindowSignal.tell_desktop):
//! client_core::notify says what, posted through GLib's notifications where they reach the desktop (the app's desktop
//! entry installed), else client_core::banner's (org.freedesktop.Notifications; macOS's notifier). A click brings the
//! window up with that chat open. schema/ui ChatNotification.element.

use std::{cell::RefCell, rc::Rc};

use client_core::{
    banner::{self, APP_ID, Banners},
    notify::{self, Change, Notice, Sight},
    state::{HostItem, MainPage},
};
use gtk::{gio, glib, prelude::*};
use gtk4 as gtk;
use serde_json::Value;

use crate::app::Shell;

#[derive(Default)]
pub struct Notifier {
    core: RefCell<notify::Notifier>,
    banners: RefCell<Option<Banners>>,
}

/// Whether GLib's notifications reach the desktop for the app (widgets._gio_notifies): it's registered, unique, and
/// its desktop entry's installed (GNOME's org.gtk.Notifications turns away an app without one). Not on macOS.
fn gio_notifies(app: &gio::Application) -> bool {
    if cfg!(target_os = "macos") || !app.is_registered() || app.flags().contains(gio::ApplicationFlags::NON_UNIQUE) {
        return false;
    }
    let name = format!("{APP_ID}.desktop");
    std::iter::once(glib::user_data_dir())
        .chain(glib::system_data_dirs())
        .any(|d| d.join("applications").join(&name).exists())
}

impl Notifier {
    /// Looks at the hosts' state after every change and posts or withdraws what it says.
    pub fn refresh(&self, shell: &Rc<Shell>) {
        let open = shell.view.borrow().selected_chat.clone();
        let looking = shell.window.is_active() && shell.view.borrow().main == MainPage::Chat;
        let changes = shell
            .network
            .read(|app| self.core.borrow_mut().update(app, Sight { open: open.as_ref(), looking }));
        if changes.is_empty() {
            return;
        }
        let on = shell.setting("notify") != Value::Bool(false);
        for change in changes {
            match change {
                Change::Post(notice) if on => self.post(shell, &notice),
                Change::Post(_) => {}
                Change::Withdraw(chat) => self.withdraw(shell, &chat),
            }
        }
    }

    fn app(shell: &Shell) -> Option<gio::Application> {
        shell.window.application().map(|a| a.upcast())
    }

    /// Meta's notification (client_core::meta::notice), in place of its last; taken back as Meta's seen.
    pub fn post_meta(&self, shell: &Rc<Shell>, said: &str) {
        self.post(shell, &client_core::meta::notice(said));
    }

    pub fn withdraw_meta(&self, shell: &Shell) {
        self.withdraw(shell, &client_core::meta::notice_chat());
    }

    fn banners(&self, shell: &Rc<Shell>) -> Banners {
        if let Some(b) = self.banners.borrow().as_ref() {
            return b.clone();
        }
        let (banners, mut clicks) = Banners::new();
        let weak = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            while let Some(chat) = clicks.recv().await {
                let Some(shell) = weak.upgrade() else { break };
                clicked(&shell, chat);
            }
        });
        self.banners.replace(Some(banners.clone()));
        banners
    }

    fn post(&self, shell: &Rc<Shell>, notice: &Notice) {
        let picture = notice.picture.as_ref().and_then(|key| shell.picture(key));
        match Self::app(shell).filter(gio_notifies) {
            Some(app) => {
                if app.lookup_action("notification-clicked").is_none() {
                    let act = gio::SimpleAction::new("notification-clicked", Some(glib::VariantTy::STRING));
                    let weak = Rc::downgrade(shell);
                    act.connect_activate(move |_, v| {
                        if let (Some(shell), Some(chat)) =
                            (weak.upgrade(), v.and_then(|v| v.str()).and_then(banner::chat_of))
                        {
                            clicked(&shell, chat);
                        }
                    });
                    app.add_action(&act);
                }
                let key = notify::key(&notice.chat);
                let n = gio::Notification::new(&notice.title);
                let file = picture.and_then(|bytes| banner::picture_file(&bytes)).or_else(banner::logo_file);
                if let Some(path) = file {
                    n.set_icon(&gio::FileIcon::new(&gio::File::for_path(path)));
                }
                n.set_body(Some(&banner::body(&notice.body)));
                n.set_default_action_and_target_value("app.notification-clicked", Some(&key.to_variant()));
                app.send_notification(Some(&key), &n);
            }
            None => self.banners(shell).post(notice, picture),
        }
    }

    fn withdraw(&self, shell: &Shell, chat: &HostItem) {
        if let Some(app) = Self::app(shell).filter(gio_notifies) {
            app.withdraw_notification(&notify::key(chat));
        }
        if let Some(b) = self.banners.borrow().as_ref() {
            b.withdraw(chat);
        }
    }
}

/// A click on one: the window up, with that chat open.
fn clicked(shell: &Rc<Shell>, chat: HostItem) {
    shell.window.present();
    if client_core::meta::is_notice_chat(&chat) {
        shell.show_main(MainPage::Meta.name());
        shell.meta.input.grab_focus();
    } else {
        shell.open(chat);
    }
}
