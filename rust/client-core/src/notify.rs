//! Desktop notifications for chats (ChatNotification.element; windowsignal.tell_desktop, widgets.desktop_notify,
//! notification_picture): a chat's turn ending, or it asking something, while it isn't in front of you (its window not
//! the one you're in, another chat open, its tab not shown) and not in front of you on any machine of the mesh (each
//! host's info's front). Titled by the chat (a Bot by its name), the body on two lines at most, a Bot's picture round
//! with the app's logo cut into its corner (Linux), and taken back once its turn's end is seen on any head. Posted
//! through notify-rust: freedesktop's notifications on Linux (Baude's logo and desktop-entry hint), the notification
//! centre on macOS (Open; a click opens the chat).

use std::collections::{BTreeMap, BTreeSet};

use crate::copy::say;
use crate::state::HostItem;
use crate::wire::types::{Session, SessionState};

/// What happened in a chat.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Happened {
    /// Its turn ended: the reply's first words, if any.
    Finished(Option<String>),
    /// Waiting for a permission answer on a tool.
    Waiting(Option<String>),
    /// It asks a question.
    Question,
}

impl Happened {
    pub fn body(&self, name: &str) -> String {
        let text = match self {
            Self::Finished(Some(words)) if !words.trim().is_empty() => words.clone(),
            Self::Finished(_) => say("meta.finished", &[]),
            Self::Waiting(Some(tool)) => {
                say("asks.waiting_for_tool", &[("tool", tool.as_str().into())])
            }
            Self::Waiting(None) => say("asks.waiting", &[]),
            Self::Question => say("asks.has_question_for_you", &[("name", name.into())]),
        };
        trim_body(&text)
    }
}

/// The body as posted: one line of its words, cut to 160 characters (two lines of a notification).
pub fn trim_body(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > 160 {
        format!("{}…", text.chars().take(157).collect::<String>())
    } else {
        text
    }
}

/// A chat's name in a notification: a Bot's name, else its title, else "(untitled)". Never the app's.
pub fn title(chat: &Session) -> String {
    chat.bot
        .as_ref()
        .and_then(Option::as_ref)
        .map(|bot| bot.name.clone())
        .or_else(|| chat.title.clone().flatten())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| say("common.untitled", &[]))
}

/// One notification's key: the chat's (a newer one takes the older's place).
pub fn key(item: &HostItem) -> String {
    format!("chat:{}/{}", item.host, item.id)
}

/// Where you are, for whether to post.
#[derive(Clone, Debug, Default)]
pub struct Looking {
    /// The window you're in shows this chat on its chat tab.
    pub here: Option<HostItem>,
    /// Chats in front of you on machines of the mesh: (host id, session id), from each host's info's front.
    pub fronts: BTreeSet<(String, String)>,
    /// Settings → Notifications.
    pub on: bool,
}

/// Whether to post for item (on host id host_id).
pub fn should_post(looking: &Looking, item: &HostItem, host_id: &str) -> bool {
    looking.on
        && looking.here.as_ref() != Some(item)
        && !looking
            .fronts
            .contains(&(host_id.to_owned(), item.id.clone()))
}

/// What's watched of each chat to see a turn end or an ask come.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    state: Option<SessionState>,
    ended: Option<String>,
}

fn ended_key(chat: &Session) -> Option<String> {
    chat.ended
        .as_ref()
        .and_then(Option::as_ref)
        .map(|end| format!("{}:{:?}", end.uuid, end.size))
}

fn seen_key(chat: &Session) -> Option<String> {
    chat.seen
        .as_ref()
        .and_then(Option::as_ref)
        .map(|end| format!("{}:{:?}", end.uuid, end.size))
}

/// Each chat's turns, watched across listings: what to post, and what to take back.
#[derive(Debug, Default)]
pub struct Watch {
    chats: BTreeMap<HostItem, Seen>,
    /// Posted, by key: the turn's end it's of (taken back once that's seen).
    pub posted: BTreeMap<String, Option<String>>,
    primed: BTreeSet<String>,
}

/// A notification to post, or one to take back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tell {
    Post {
        item: HostItem,
        happened: Happened,
        title: String,
    },
    Withdraw(String),
}

impl Watch {
    /// A host's listing heard: its chats' changes since the last (none the first time a host's heard: what was
    /// there before isn't news).
    pub fn listed(&mut self, host: &str, chats: &[Session]) -> Vec<Tell> {
        let first = self.primed.insert(host.to_owned());
        let mut out = Vec::new();
        for chat in chats {
            let item = HostItem {
                host: host.to_owned(),
                id: chat.id.clone(),
            };
            let now = Seen {
                state: chat.state,
                ended: ended_key(chat),
            };
            let was = self.chats.insert(item.clone(), now.clone());
            let key = key(&item);
            if let (Some(posted), Some(seen)) = (self.posted.get(&key), seen_key(chat))
                && posted.as_ref() == Some(&seen)
            {
                self.posted.remove(&key);
                out.push(Tell::Withdraw(key.clone()));
            }
            if first && !self.posted.is_empty() || was.is_none() && first {
                continue;
            }
            let was = was.unwrap_or(Seen {
                state: None,
                ended: None,
            });
            let asking = now.state == Some(SessionState::Waiting)
                && was.state != Some(SessionState::Waiting);
            let finished =
                now.ended.is_some() && now.ended != was.ended && now.ended != seen_key(chat);
            if asking {
                let tool = chat
                    .asks
                    .as_ref()
                    .and_then(|asks| asks.first())
                    .and_then(|ask| {
                        serde_json::to_value(ask)
                            .ok()?
                            .get("tool")?
                            .as_str()
                            .map(str::to_owned)
                    });
                out.push(Tell::Post {
                    item,
                    happened: Happened::Waiting(tool),
                    title: title(chat),
                });
            } else if finished {
                self.posted.insert(key, now.ended.clone());
                out.push(Tell::Post {
                    item,
                    happened: Happened::Finished(None),
                    title: title(chat),
                });
            }
        }
        out
    }
}

/// A Bot's picture, round, with the app's logo cut into its bottom-right corner (widgets.notification_picture):
/// PNG bytes, or None if the picture can't be read.
pub fn bot_picture(picture: &[u8], logo: Option<&[u8]>) -> Option<Vec<u8>> {
    use image::{GenericImageView, ImageFormat, Rgba, RgbaImage, imageops};
    const SIZE: u32 = 128;
    let src = image::load_from_memory(picture).ok()?;
    let (w, h) = src.dimensions();
    let side = w.min(h);
    let square = src.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    let mut out: RgbaImage = imageops::resize(
        &square.to_rgba8(),
        SIZE,
        SIZE,
        imageops::FilterType::Lanczos3,
    );
    let r = SIZE as f32 / 2.0;
    let badge = SIZE as f32 * 0.42;
    let (bx, by) = (SIZE as f32 - badge / 2.0, SIZE as f32 - badge / 2.0);
    for (x, y, px) in out.enumerate_pixels_mut() {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let inside = ((fx - r).powi(2) + (fy - r).powi(2)).sqrt() <= r;
        let cut = ((fx - bx).powi(2) + (fy - by).powi(2)).sqrt() <= badge / 2.0 + 3.0;
        if !inside || logo.is_some() && cut {
            *px = Rgba([0, 0, 0, 0]);
        }
    }
    if let Some(logo) = logo.and_then(|bytes| image::load_from_memory(bytes).ok()) {
        let logo = imageops::resize(
            &logo.to_rgba8(),
            badge as u32,
            badge as u32,
            imageops::FilterType::Lanczos3,
        );
        imageops::overlay(
            &mut out,
            &logo,
            (SIZE as f32 - badge) as i64,
            (SIZE as f32 - badge) as i64,
        );
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    out.write_to(&mut bytes, ImageFormat::Png).ok()?;
    Some(bytes.into_inner())
}

/// Post one (off the main loop: it talks to the session bus or the notification centre). icon: a file for Linux's
/// icon (the Bot's picture or Baude's logo). Returns its handle id where the platform gives one (to close it by).
pub fn post(
    key: &str,
    title: &str,
    body: &str,
    icon: Option<&std::path::Path>,
) -> Result<Option<u32>, String> {
    let mut n = notify_rust::Notification::new();
    n.summary(title).body(body).appname("Baude");
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        n.hint(notify_rust::Hint::DesktopEntry("ie.mpts.Baude".into()));
        n.hint(notify_rust::Hint::Category("im.received".into()));
        if let Some(icon) = icon {
            n.icon(&icon.to_string_lossy());
        }
        let _ = key;
        let handle = n.show().map_err(|e| e.to_string())?;
        Ok(Some(handle.id()))
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (key, icon);
        n.show().map_err(|e| e.to_string())?;
        Ok(None)
    }
}

/// Take one back (its turn's end seen on another head): freedesktop's CloseNotification by its id.
pub fn withdraw(id: Option<u32>) {
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(id) = id {
        let _ = notify_rust::Notification::new()
            .id(id)
            .show()
            .map(|h| h.close());
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let _ = id;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn chat(v: serde_json::Value) -> Session {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn titled_by_the_chat_and_trimmed() {
        assert_eq!(
            title(&chat(
                json!({"id": "a", "title": "Fix", "bot": {"name": "Neon"}})
            )),
            "Neon"
        );
        assert_eq!(title(&chat(json!({"id": "a"}))), "(untitled)");
        assert_eq!(Happened::Finished(None).body("x"), "Finished");
        assert_eq!(trim_body(&"a ".repeat(200)).chars().count(), 158);
        assert_eq!(
            Happened::Waiting(Some("Bash".into())).body("x"),
            "Waiting for your answer: Bash"
        );
    }

    #[test]
    fn posts_turn_ends_out_of_sight_and_withdraws_when_seen() {
        let mut watch = Watch::default();
        assert!(
            watch
                .listed("h", &[chat(json!({"id": "a", "state": "working"}))])
                .is_empty()
        );
        let ended = json!({"uuid": "u1", "size": 10});
        let tells = watch.listed(
            "h",
            &[chat(json!({"id": "a", "state": "idle", "ended": ended}))],
        );
        assert!(matches!(
            &tells[0],
            Tell::Post {
                happened: Happened::Finished(None),
                ..
            }
        ));
        let tells = watch.listed(
            "h",
            &[chat(
                json!({"id": "a", "state": "idle", "ended": ended, "seen": ended}),
            )],
        );
        assert_eq!(tells, [Tell::Withdraw("chat:h/a".into())]);
        let item = HostItem {
            host: "h".into(),
            id: "a".into(),
        };
        let mut looking = Looking {
            on: true,
            ..Default::default()
        };
        assert!(should_post(&looking, &item, "hid"));
        looking.fronts.insert(("hid".into(), "a".into()));
        assert!(!should_post(&looking, &item, "hid"));
    }

    #[test]
    fn picture_is_round() {
        let mut img = image::RgbaImage::new(10, 10);
        img.pixels_mut()
            .for_each(|p| *p = image::Rgba([255, 0, 0, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let out = bot_picture(&png.into_inner(), None).unwrap();
        let out = image::load_from_memory(&out).unwrap().to_rgba8();
        assert_eq!(out.get_pixel(0, 0)[3], 0);
        assert_eq!(out.get_pixel(64, 64)[3], 255);
    }
}
