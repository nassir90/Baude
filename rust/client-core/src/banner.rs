//! Posting a window's notifications ([`crate::notify::Notice`]) as the system's own banners, and taking them back
//! (widgets.desktop_notify, notification_picture, withdraw_notification, baudelib/notifier.Client): on Linux through
//! org.freedesktop.Notifications, with Baude's logo, its desktop entry's hint and a Bot's picture; on macOS through
//! Baude's own notifier app (tools/notifier, built and signed by the Python app: baudelib/notifier.py), else osascript's.
//! A click comes back as the chat it's of. schema/ui ChatNotification.element.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use tokio::sync::mpsc;

use crate::{
    copy::say,
    notify::{self, Notice},
    state::{HostItem, Settings},
};

/// The app's logo, drawn in a Bot's picture's corner and as its notifications' icon.
const LOGO: &str = include_str!("../../../schema/icons/apps/baude.svg");
pub const APP_ID: &str = "dev.baude.Baude";
/// A notification's picture (tokens notification.*).
const PICTURE_PX: u32 = 128;
const BADGE_PX: u32 = 52;
const BADGE_GAP: f32 = 4.;

/// Whether Settings → Notifications is on.
pub fn on(settings: &Settings) -> bool {
    settings.0.get("notify") != Some(&serde_json::Value::Bool(false))
}

/// A body as banners show it: one line of words, 160 characters at most.
pub fn body(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > 160 {
        format!("{}…", text.chars().take(157).collect::<String>())
    } else {
        text
    }
}

fn cache_dir() -> Option<PathBuf> {
    let strategy = etcetera::choose_base_strategy().ok()?;
    use etcetera::BaseStrategy;
    Some(strategy.cache_dir().join("baude").join("notifications"))
}

fn rasterize(svg: &str, px: u32) -> Option<resvg::tiny_skia::Pixmap> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px)?;
    let size = tree.size();
    let k = px as f32 / size.width().max(size.height());
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut pixmap.as_mut());
    Some(pixmap)
}

/// The logo as a PNG file (the icon of a notification with no Bot's picture), in the cache.
pub fn logo_file() -> Option<PathBuf> {
    let path = cache_dir()?.join("logo.png");
    if !path.exists() {
        std::fs::create_dir_all(path.parent()?).ok()?;
        rasterize(LOGO, PICTURE_PX)?.save_png(&path).ok()?;
    }
    Some(path)
}

/// A Bot's picture as its notifications show it (notification_picture): round, the logo in its bottom-right corner, cut
/// out of it. A PNG file's path, in the cache (None: it couldn't be drawn).
pub fn picture_file(bytes: &[u8]) -> Option<PathBuf> {
    use sha1::{Digest, Sha1};
    let digest = Sha1::digest([bytes, LOGO.as_bytes()].concat());
    let name: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    let path = cache_dir()?.join(format!("{name}.png"));
    if path.exists() {
        return Some(path);
    }
    let pic = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = PICTURE_PX as f32;
    let side = pic.width().min(pic.height());
    let crop = image::imageops::crop_imm(&pic, (pic.width() - side) / 2, (pic.height() - side) / 2, side, side)
        .to_image();
    let filled = image::imageops::resize(&crop, PICTURE_PX, PICTURE_PX, image::imageops::FilterType::Lanczos3);
    let badge = rasterize(LOGO, BADGE_PX)?;
    let at = size - BADGE_PX as f32;
    let (bx, by, br) = (at + BADGE_PX as f32 / 2., at + BADGE_PX as f32 / 2., BADGE_PX as f32 / 2. + BADGE_GAP);
    let mut out = image::RgbaImage::new(PICTURE_PX, PICTURE_PX);
    for (x, y, px) in out.enumerate_pixels_mut() {
        let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
        // (the circle's edge and the gap's, a pixel's width soft)
        let inside = (size / 2. - ((cx - size / 2.).powi(2) + (cy - size / 2.).powi(2)).sqrt() + 0.5).clamp(0., 1.);
        let gap = (((cx - bx).powi(2) + (cy - by).powi(2)).sqrt() - br + 0.5).clamp(0., 1.);
        let mut p = *filled.get_pixel(x, y);
        p.0[3] = (p.0[3] as f32 * inside * gap).round() as u8;
        if x as f32 >= at && y as f32 >= at {
            let b = badge.pixel(x - at as u32, y - at as u32)?.demultiply();
            let a = b.alpha() as f32 / 255.;
            let under_a = p.0[3] as f32 / 255.;
            let out_a = a + under_a * (1. - a);
            if out_a > 0. {
                let mix = |top: u8, under: u8| {
                    ((top as f32 * a + under as f32 * under_a * (1. - a)) / out_a).round() as u8
                };
                p = image::Rgba([mix(b.red(), p.0[0]), mix(b.green(), p.0[1]), mix(b.blue(), p.0[2]), (out_a * 255.).round() as u8]);
            }
        }
        *px = p;
    }
    std::fs::create_dir_all(path.parent()?).ok()?;
    let part = path.with_extension("png.part");
    out.save_with_format(&part, image::ImageFormat::Png).ok()?;
    std::fs::rename(&part, &path).ok()?;
    Some(path)
}

/// The chat a notification's key is of (notify::key's).
pub fn chat_of(key: &str) -> Option<HostItem> {
    let (host, id) = key.strip_prefix("chat:")?.rsplit_once('/')?;
    Some(HostItem { host: host.to_owned(), id: id.to_owned() })
}

/// Posts and takes back the banners; clicks come back on the receiver new gives.
#[derive(Clone)]
pub struct Banners {
    inner: Arc<Mutex<Inner>>,
    clicks: mpsc::UnboundedSender<HostItem>,
}

#[derive(Default)]
struct Inner {
    /// Linux: each chat's notification's id, to replace or close it.
    #[cfg(target_os = "linux")]
    ids: std::collections::HashMap<String, u32>,
    #[cfg(target_os = "macos")]
    notifier: Option<mac::Notifier>,
}

impl Banners {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<HostItem>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { inner: Arc::default(), clicks: tx }, rx)
    }

    /// Posts notice (in place of the chat's last), picture: a Bot's picture's bytes. Off the calling thread.
    pub fn post(&self, notice: &Notice, picture: Option<Arc<Vec<u8>>>) {
        let (this, notice) = (self.clone(), notice.clone());
        std::thread::spawn(move || {
            let picture = picture.and_then(|bytes| picture_file(&bytes));
            this.post_now(&notice, picture);
        });
    }

    pub fn withdraw(&self, chat: &HostItem) {
        let (this, key) = (self.clone(), notify::key(chat));
        std::thread::spawn(move || this.withdraw_now(&key));
    }

    #[cfg(target_os = "linux")]
    fn post_now(&self, notice: &Notice, picture: Option<PathBuf>) {
        let key = notify::key(&notice.chat);
        let replaces = self.inner.lock().unwrap().ids.get(&key).copied().unwrap_or(0);
        let Some(id) = linux::notify(notice, &body(&notice.body), picture, replaces, &self.clicks) else {
            return;
        };
        self.inner.lock().unwrap().ids.insert(key, id);
    }

    #[cfg(target_os = "linux")]
    fn withdraw_now(&self, key: &str) {
        if let Some(id) = self.inner.lock().unwrap().ids.remove(key) {
            linux::close(id);
        }
    }

    #[cfg(target_os = "macos")]
    fn post_now(&self, notice: &Notice, picture: Option<PathBuf>) {
        let key = notify::key(&notice.chat);
        let body = body(&notice.body);
        let mut inner = self.inner.lock().unwrap();
        if inner.notifier.is_none() {
            inner.notifier = mac::Notifier::start(self.clicks.clone());
        }
        let sent = inner.notifier.as_mut().is_some_and(|n| n.post(&key, &notice.title, &body, picture.as_deref()));
        drop(inner);
        if !sent {
            mac::osascript(&notice.title, &body);
        }
    }

    #[cfg(target_os = "macos")]
    fn withdraw_now(&self, key: &str) {
        if let Some(n) = self.inner.lock().unwrap().notifier.as_mut() {
            n.withdraw(key);
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn post_now(&self, _notice: &Notice, _picture: Option<PathBuf>) {}

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn withdraw_now(&self, _key: &str) {}
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{collections::HashMap, path::PathBuf, sync::OnceLock};

    use tokio::sync::mpsc;
    use zbus::{blocking::Connection, zvariant::Value};

    use super::{APP_ID, Notice, chat_of, logo_file, say};
    use crate::{notify, state::HostItem};

    const NAME: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";

    fn bus() -> Option<&'static Connection> {
        static BUS: OnceLock<Option<Connection>> = OnceLock::new();
        BUS.get_or_init(|| Connection::session().ok()).as_ref()
    }

    /// The server's clicks heard (once, for the app): ActionInvoked's "default" on one of ours, its chat sent on.
    fn listen(ids: std::sync::Arc<std::sync::Mutex<HashMap<u32, String>>>, clicks: mpsc::UnboundedSender<HostItem>) {
        let Some(bus) = bus() else { return };
        let Ok(proxy) = zbus::blocking::Proxy::new(bus, NAME, PATH, NAME) else { return };
        let Ok(signals) = proxy.receive_signal("ActionInvoked") else { return };
        std::thread::spawn(move || {
            for signal in signals {
                let Ok((id, action)) = signal.body().deserialize::<(u32, String)>() else { continue };
                let key = ids.lock().unwrap().get(&id).cloned();
                if let Some(chat) = key.as_deref().and_then(chat_of)
                    && (action == "default" || action == "open")
                {
                    let _ = clicks.send(chat);
                }
            }
        });
    }

    fn keys() -> &'static std::sync::Arc<std::sync::Mutex<HashMap<u32, String>>> {
        static KEYS: OnceLock<std::sync::Arc<std::sync::Mutex<HashMap<u32, String>>>> = OnceLock::new();
        KEYS.get_or_init(Default::default)
    }

    /// Notify, its id (None: no server to post to).
    pub(super) fn notify(
        notice: &Notice,
        body: &str,
        picture: Option<PathBuf>,
        replaces: u32,
        clicks: &mpsc::UnboundedSender<HostItem>,
    ) -> Option<u32> {
        static LISTENING: OnceLock<()> = OnceLock::new();
        LISTENING.get_or_init(|| listen(keys().clone(), clicks.clone()));
        let bus = bus()?;
        let icon = logo_file().map(|p| format!("file://{}", p.display())).unwrap_or_else(|| APP_ID.to_owned());
        let mut hints: HashMap<&str, Value> = HashMap::new();
        hints.insert("urgency", Value::U8(1));
        hints.insert("desktop-entry", Value::from(APP_ID));
        let picture = picture.map(|p| format!("file://{}", p.display()));
        if let Some(p) = &picture {
            hints.insert("image-path", Value::from(p.as_str()));
        }
        let open = say("common.open", &[]);
        let actions = vec!["default", open.as_str()];
        let reply = bus
            .call_method(
                Some(NAME),
                PATH,
                Some(NAME),
                "Notify",
                &("Baude", replaces, icon.as_str(), notice.title.as_str(), body, actions, hints, -1i32),
            )
            .ok()?;
        let id: u32 = reply.body().deserialize().ok()?;
        keys().lock().unwrap().insert(id, notify::key(&notice.chat));
        Some(id)
    }

    pub(super) fn close(id: u32) {
        if let Some(bus) = bus() {
            let _ = bus.call_method(Some(NAME), PATH, Some(NAME), "CloseNotification", &(id,));
        }
        keys().lock().unwrap().remove(&id);
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::{
        io::{BufRead, BufReader, Write},
        path::{Path, PathBuf},
        process::{Child, ChildStdin, Command, Stdio},
    };

    use serde_json::json;
    use tokio::sync::mpsc;

    use super::{chat_of, say};
    use crate::state::HostItem;

    /// Baude's notifier app, as the Python app builds it (baudelib/notifier.bundle, executable).
    fn executable() -> Option<PathBuf> {
        let home = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
        let app = home.join("baude/notifier/Baude Notifier.app");
        let exe = app.join("Contents/MacOS/notifier");
        (app.join("Contents/Resources/built").exists() && exe.exists()).then_some(exe)
    }

    /// The notifier run (--serve) for this process: post and withdraw sent one JSON object a line; clicks read back.
    pub(super) struct Notifier {
        child: Child,
        stdin: ChildStdin,
    }

    impl Notifier {
        pub(super) fn start(clicks: mpsc::UnboundedSender<HostItem>) -> Option<Self> {
            let mut child = Command::new(executable()?)
                .arg("--serve")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let stdin = child.stdin.take()?;
            let stdout = child.stdout.take()?;
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    let Ok(said) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                    match said["event"].as_str() {
                        Some("clicked") => {
                            if let Some(chat) = said["key"].as_str().and_then(chat_of) {
                                let _ = clicks.send(chat);
                            }
                        }
                        Some("refused") => eprintln!("baude: the notifier can't post: {}", said["error"]),
                        _ => {}
                    }
                }
            });
            Some(Self { child, stdin })
        }

        fn send(&mut self, msg: serde_json::Value) -> bool {
            matches!(self.child.try_wait(), Ok(None)) && writeln!(self.stdin, "{msg}").is_ok() && self.stdin.flush().is_ok()
        }

        pub(super) fn post(&mut self, key: &str, title: &str, body: &str, picture: Option<&Path>) -> bool {
            let mut msg = json!({"op": "post", "key": key, "title": title, "body": body,
                                 "open_label": say("common.open", &[])});
            if let Some(p) = picture {
                msg["picture"] = json!(p.display().to_string());
            }
            self.send(msg)
        }

        pub(super) fn withdraw(&mut self, key: &str) {
            self.send(json!({"op": "withdraw", "key": key}));
        }
    }

    impl Drop for Notifier {
        fn drop(&mut self) {
            let _ = self.child.kill();
        }
    }

    /// A notification osascript posts (credited to Script Editor) where the notifier can't.
    pub(super) fn osascript(title: &str, body: &str) {
        let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
        let script = format!("display notification {} with title {}", quote(body), quote(title));
        let _ = Command::new("osascript").args(["-e", &script]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_and_keys() {
        assert_eq!(body(" a\n\n b  "), "a b");
        assert_eq!(body(&"x".repeat(200)).chars().count(), 158);
        let chat = HostItem { host: "h:1".into(), id: "c".into() };
        assert_eq!(chat_of(&notify::key(&chat)), Some(chat));
    }

    #[test]
    fn bot_picture_badged() {
        let mut png = vec![];
        image::RgbaImage::from_pixel(64, 40, image::Rgba([200, 30, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        // (the cache in a dir of the test's own)
        unsafe { std::env::set_var("XDG_CACHE_HOME", dir.path()) };
        let path = picture_file(&png).unwrap();
        let out = image::open(path).unwrap().to_rgba8();
        assert_eq!(out.dimensions(), (PICTURE_PX, PICTURE_PX));
        assert_eq!(out.get_pixel(0, 0).0[3], 0); // (outside the circle)
        assert_eq!(out.get_pixel(64, 30).0, [200, 30, 30, 255]); // (the picture)
    }
}
