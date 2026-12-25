//! A chat's notifications on the desktop, Baude's and Record's (each under its own name and logo): macOS's Notification
//! Center through a notifier app of the app's own (notifier), Windows' toasts through gpui (toast), elsewhere
//! notify-send. One per chat, a newer one taking its place; a click on it opens the chat.

#[cfg(target_os = "macos")]
mod notifier;
mod toast;

use client_core::{app_list, notify, state::HostItem};
use gpui::{AnyWindowHandle, App};

#[cfg(target_os = "macos")]
pub use notifier::join;
pub use toast::identify;

/// The app notifications are from.
pub struct Sender {
    pub name: &'static str,
    /// Its desktop entry's, launcher's and Windows' id.
    pub id: &'static str,
    /// Its logo (schema/icons/apps) and its command.
    icon: &'static str,
    /// What its command opens a chat by, if it does.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    chat_flag: Option<&'static str>,
}

pub static BAUDE: Sender = Sender { name: "Baude", id: app_list::BAUDE_DESKTOP_ID, icon: "baude", chat_flag: Some("--session") };
pub static RECORD: Sender = Sender { name: "Record", id: client_core::record::APP_ID, icon: "record", chat_flag: None };

/// One notification.
pub struct Notice {
    pub title: String,
    pub body: String,
    pub chat: HostItem,
    /// The Bot's picture.
    pub face: Option<image::RgbaImage>,
}

/// Posted for a window. accent: the one its logo's drawn in; open: what a click does (macOS: what the window joined
/// with). still: a scene's, said on stderr and never posted, so a render doesn't announce on the desktop.
pub fn post(
    by: &'static Sender, notice: Notice, accent: Option<&str>, still: bool, window: AnyWindowHandle, cx: &mut App,
    open: impl Fn(&mut App) + 'static,
) {
    let Notice { title, body, chat, face } = notice;
    let key = notify::Watch::key(&chat);
    if still {
        eprintln!("notification: {title} — {body} ({key})");
        return;
    }
    if cfg!(windows) {
        toast::post(title, body, key, cx, open);
        return;
    }
    // (macOS shows the app's logo itself: the picture goes without it)
    #[cfg(target_os = "macos")]
    {
        let _ = (accent, open);
        let picture = face.and_then(|face| notify::picture(face, None));
        notifier::post(notifier::Post { title, body, open: notifier::opens(by, &chat), chat, picture }, window, cx);
    }
    #[cfg(not(target_os = "macos"))]
    notify_send(by, (title, body), key, face, accent.map(str::to_owned), window, cx, open);
}

/// notify-send, waited on for its Open; one per chat, a newer one taking its place (its hint).
#[cfg(not(target_os = "macos"))]
#[allow(clippy::too_many_arguments)]
fn notify_send(
    by: &'static Sender, (title, body): (String, String), key: String, face: Option<image::RgbaImage>, accent: Option<String>,
    window: AnyWindowHandle, cx: &mut App, open: impl Fn(&mut App) + 'static,
) {
    use std::process::{Command, Stdio};
    let label = client_core::copy::say("common.open", &[]);
    // (on a thread of its own: --wait holds till it's clicked or closed, which may be never; not the executor's)
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (id, accent) = (by.id, accent.as_deref());
        let logo = face.and_then(|face| notify::picture(face, Some(&app_list::logo(by.icon, accent))))
            .or_else(|| app_list::notification_logo(id, accent).ok().flatten());
        let icon = logo.as_ref().and_then(|f| f.path().to_str()).unwrap_or(id);
        let clicked = Command::new("notify-send")
            .args([format!("--icon={icon}"), format!("--hint=string:desktop-entry:{id}"), format!("--app-name={}", by.name)])
            .args(["--wait", &format!("--action=open={label}"), &format!("--hint=string:x-canonical-private-synchronous:{key}"), "--"])
            .arg(&title)
            .arg(notify::literal_body(&body))
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .is_some_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "open");
        let _ = tx.send(clicked);
    });
    cx.spawn(async move |cx| {
        let clicked = loop {
            match rx.try_recv() {
                Ok(clicked) => break clicked,
                Err(std::sync::mpsc::TryRecvError::Empty) => cx.background_executor().timer(std::time::Duration::from_millis(500)).await,
                Err(_) => break false,
            }
            if !cx.update(|cx| cx.windows().contains(&window)) {
                return;
            }
        };
        if clicked {
            cx.update(|cx| open(cx));
        }
    })
    .detach();
}
