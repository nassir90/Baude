//! An ask, as every head draws it (schema/ui/InboxAsk.page.json): its pictures
//! (fetched from its host by name, a cut ask's previews, the numbers tying a preview to its picture button), its
//! body as drawn (a stopped ask's first heading struck through), what was written to its latest version, its
//! thread (each earlier version and what was written between, oldest first), the Bots Forward… offers, and what it
//! asks of its host: a picture, Forward…, Send now, and words written back with what's attached.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use base64::Engine;
use baude_wire::types::{
    InboxAskCommentsItem, InboxDone, InboxPicture, InboxPictureGet, InboxPictureGetOp,
    InboxPictureReply, InboxRoute, InboxRouteOp, InboxSay, InboxSayOp, InboxSendNow,
    InboxAskStatus, InboxProposal, InboxProposalStatus, InboxSendNowOp, InboxVersion,
};
use regex_lite::Regex;
use serde::Deserialize;

use crate::{
    connection::{Client, Error},
    desktop,
    copy::say,
    inbox::AskRef,
    side_panel::tasks::{Field, FormValue},
    state::AppState,
};

/// A Markdown picture, ![alt](name), as a task's ask names one of its pictures.
/// The pictures being fetched to be kept, by where they're kept (Client::keep_inbox_picture): one at a time each.
#[cfg(not(target_arch = "wasm32"))]
static FETCHING: std::sync::Mutex<BTreeMap<std::path::PathBuf, std::sync::Arc<tokio::sync::Mutex<()>>>> = std::sync::Mutex::new(BTreeMap::new());

static IMAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\(([^)\s]+)\)").expect("a regex"));

/// One of a version's pictures, as a cut ask previews it: its name, what it shows (its alt text, a picture
/// button's label), and its size as listed.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub name: String,
    pub alt: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// Its picture button's number (numbered), if it's a picture button's.
    pub number: Option<usize>,
}

/// A version's pictures, as a cut ask previews them: each in its body, then its picture buttons', in the order
/// they come, each once.
pub fn previewed(version: &InboxVersion) -> Vec<Preview> {
    let numbers = numbered(version);
    let mut seen = std::collections::BTreeSet::new();
    let body = IMAGE
        .captures_iter(&version.body)
        .map(|c| (c[1].to_owned(), c[2].to_owned()));
    let buttons = version
        .buttons
        .iter()
        .filter_map(|b| Some((b.label.clone(), b.picture.clone().flatten()?)));
    body.chain(buttons)
        .filter_map(|(alt, name)| {
            let listed = picture(version, &name)?;
            seen.insert(name.clone()).then(|| Preview {
                alt: if alt.is_empty() { name.clone() } else { alt },
                width: listed.width.clone().flatten().and_then(|w| w.as_i64()),
                height: listed.height.clone().flatten().and_then(|h| h.as_i64()),
                number: numbers.iter().find(|(n, _)| *n == name).map(|(_, i)| *i),
                name,
            })
        })
        .collect()
}

/// Every picture of an ask's latest version, as the Inbox's Pictures show them: those its body and picture
/// buttons show, in their order, then the rest it lists.
pub fn gallery_pictures(version: &InboxVersion) -> Vec<Preview> {
    let mut out = previewed(version);
    for p in &version.pictures {
        if !out.iter().any(|seen| seen.name == p.name) {
            out.push(Preview {
                name: p.name.clone(),
                alt: p.name.clone(),
                width: p.width.clone().flatten().and_then(|w| w.as_i64()),
                height: p.height.clone().flatten().and_then(|h| h.as_i64()),
                number: None,
            });
        }
    }
    out
}

/// The version's picture of that name, as listed.
pub fn picture<'a>(version: &'a InboxVersion, name: &str) -> Option<&'a InboxPicture> {
    version.pictures.iter().find(|p| p.name == name)
}

/// Each picture button's picture and its number, 1, 2, 3 as they come: what ties a preview to its plain button
/// while the ask's cut.
pub fn numbered(version: &InboxVersion) -> Vec<(String, usize)> {
    version
        .buttons
        .iter()
        .filter_map(|b| b.picture.clone().flatten())
        .zip(1..)
        .collect()
}

/// Where asks' pictures are kept: the cache's baude/inbox. The one folder a head draws a Markdown picture of a file
/// from (an ask's, pointed there by with_kept_pictures); never anywhere else on the machine.
pub fn kept_root() -> std::path::PathBuf {
    crate::folders::cache().join("baude/inbox")
}

/// Whether path is one of the kept pictures (in kept_root, once links and ".." are followed): what a Markdown
/// picture of a file may be.
pub fn is_kept_picture(path: &std::path::Path) -> bool {
    let (Ok(root), Ok(path)) = (kept_root().canonicalize(), path.canonicalize()) else { return false };
    path.starts_with(&root) && path.is_file()
}

/// Where an ask's picture is kept once fetched from its host (its version n, 1 the first): the cache's
/// baude/inbox/<host>/<ask>/<n>/<name>, a name made safe (a folder of it, or "..", is no way out).
pub fn kept_picture(host: &str, ask: &str, version: usize, name: &str) -> std::path::PathBuf {
    let safe = |s: &str| -> String {
        let s: String = s.chars().map(|c| if c == '/' || c == '\\' || c == ':' { '_' } else { c }).collect();
        if s.is_empty() || s.chars().all(|c| c == '.') { "_".into() } else { s }
    };
    kept_root()
        .join(safe(host))
        .join(safe(ask))
        .join(version.to_string())
        .join(safe(name))
}

/// The Markdown with each listed picture pointing at where it's kept, once it is (file://, drawn where it stands,
/// as the ask is drawn); and the names not kept yet, to fetch (inbox_picture). One not listed is left as written.
pub fn with_kept_pictures(
    text: &str,
    version: &InboxVersion,
    kept: impl FnMut(&str) -> Option<std::path::PathBuf>,
) -> (String, Vec<String>) {
    pointed(text, |name| picture(version, name).is_some(), kept)
}

/// A path as a file:// URL's: every byte but the unreserved ones and / percent-encoded (a %, #, ?, ( or ) in a name
/// or the cache's folder read back as the path it is).
fn file_url_path(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn pointed(
    text: &str,
    listed: impl Fn(&str) -> bool,
    mut kept: impl FnMut(&str) -> Option<std::path::PathBuf>,
) -> (String, Vec<String>) {
    let mut missing = Vec::new();
    let out = IMAGE
        .replace_all(text, |c: &regex_lite::Captures| {
            let name = &c[2];
            if !listed(name) {
                return c[0].to_owned();
            }
            match kept(name) {
                Some(path) => format!("![{}](file://{})", &c[1], file_url_path(&path.to_string_lossy())),
                None => {
                    if !missing.iter().any(|m| m == name) {
                        missing.push(name.to_owned());
                    }
                    c[0].to_owned()
                }
            }
        })
        .into_owned();
    (out, missing)
}

/// The Markdown with its listed pictures taken out (a table's cell of one left empty).
pub fn without_pictures(text: &str, version: &InboxVersion) -> String {
    IMAGE
        .replace_all(text, |c: &regex_lite::Captures| {
            if picture(version, &c[2]).is_some() {
                String::new()
            } else {
                c[0].to_owned()
            }
        })
        .into_owned()
}

/// An ask's body as drawn: a card's without the heading its title says (under_title), a stopped ask's first
/// heading struck through.
pub fn body(ask: &AskRef, version: &InboxVersion, cut: bool) -> String {
    let text = if cut {
        crate::inbox::under_title(version)
    } else {
        version.body.clone()
    };
    if !ask.stopped() || text != version.body {
        return text;
    }
    static HEADING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^(#{1,6})\s+(.+)$").expect("a regex"));
    HEADING
        .replacen(&text, 1, |c: &regex_lite::Captures| {
            format!("{} ~~{}~~", &c[1], c[2].trim())
        })
        .into_owned()
}

/// What the person wrote to its latest version (the rest's in its thread), with Send now on one its model has
/// yet to take.
pub fn comments_now(ask: &AskRef) -> Vec<InboxAskCommentsItem> {
    let since = ask.latest().and_then(|v| v.at.as_f64()).unwrap_or(0.0);
    ask.ask
        .comments
        .iter()
        .flatten()
        .filter(|c| c.at.as_f64().unwrap_or(0.0) >= since)
        .cloned()
        .collect()
}

/// One of an ask's thread's items, oldest first.
#[derive(Clone, Debug, PartialEq)]
pub enum ThreadItem {
    /// An earlier version, by its number (1 the first).
    Version(usize),
    Comment(InboxAskCommentsItem),
}

/// Its thread: each earlier version and what was written back between them, oldest first (AskPage.draw_thread);
/// empty with no earlier version or comment.
pub fn thread(ask: &AskRef) -> Vec<ThreadItem> {
    let versions = &ask.ask.versions;
    let earlier = versions.len().saturating_sub(1);
    let mut items: Vec<(f64, ThreadItem)> = versions[..earlier]
        .iter()
        .enumerate()
        .map(|(i, v)| (v.at.as_f64().unwrap_or(0.0), ThreadItem::Version(i + 1)))
        .chain(
            ask.ask
                .comments
                .iter()
                .flatten()
                .map(|c| (c.at.as_f64().unwrap_or(0.0), ThreadItem::Comment(c.clone()))),
        )
        .collect();
    items.sort_by(|a, b| a.0.total_cmp(&b.0));
    items.into_iter().map(|(_, item)| item).collect()
}

/// A Bot Forward… offers: on any host the head sees.
#[derive(Clone, Debug, PartialEq)]
pub struct ForwardBot {
    pub host: String,
    /// Its host's id, as another host names it (bot_host).
    pub host_id: String,
    pub host_label: String,
    pub session: String,
    pub name: String,
    /// Its picture's stamp, if it has one (the picture as its host keeps it, fetched by it).
    pub picture: Option<String>,
}

impl ForwardBot {
    /// What it's picked by: no other Bot's, on any host.
    pub fn key(&self) -> String {
        format!("{}/{}", self.host, self.session)
    }

    /// What a search matches: its name and its host.
    pub fn words(&self) -> String {
        format!("{} {}", self.name, self.host_label).to_lowercase()
    }
}

/// Every Bot in the mesh, by name (forward_popover's list), not archived.
pub fn forward_bots(app: &AppState) -> Vec<ForwardBot> {
    let mut bots: Vec<ForwardBot> = app
        .hosts
        .remotes
        .iter()
        .flat_map(|(key, remote)| {
            remote
                .chats
                .iter()
                .filter(|c| c.bot.as_ref().is_some_and(Option::is_some) && c.archived != Some(true))
                .map(move |chat| ForwardBot {
                    host: key.clone(),
                    host_id: remote.id().unwrap_or(key).to_owned(),
                    host_label: remote.label().unwrap_or(key).to_owned(),
                    session: chat.id.clone(),
                    name: desktop::chat_title(chat),
                    picture: chat.bot.clone().flatten().and_then(|b| b.picture.flatten()).map(|p| p.to_string()),
                })
        })
        .collect();
    bots.sort_by_key(|b| b.name.to_lowercase());
    bots
}

/// An image or PDF attached to what's written back (BaudeInternal#546): a chat box's content block.
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub media_type: String,
    pub data: Vec<u8>,
}

/// A typed attachment content block (`image` or `document`) for Claude stream-json and `inbox_say`.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct AttachmentBlock {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub source: AttachmentSource,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct AttachmentSource {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub media_type: String,
    pub data: String,
}

impl Attachment {
    /// At most this many go with one message, each at most ATTACHMENT_BYTES (InboxSay's).
    pub const MOST: usize = 10;
    pub const BYTES: usize = 10 * 1024 * 1024;

    /// Its typed content block: `{type: image|document, source: {type: base64, media_type, data}, title}`.
    pub fn typed_block(&self) -> AttachmentBlock {
        let kind = if self.media_type == "application/pdf" {
            "document"
        } else {
            "image"
        };
        AttachmentBlock {
            kind,
            source: AttachmentSource {
                kind: "base64",
                media_type: self.media_type.clone(),
                data: base64::engine::general_purpose::STANDARD.encode(&self.data),
            },
            title: self.name.clone(),
        }
    }

    /// Its wire map representation for `InboxSay.attachments` (schema items are open objects).
    fn wire_map(&self) -> BTreeMap<String, serde_json::Value> {
        // Schema InboxSay.attachments items are open `type: object` content blocks.
        match serde_json::to_value(self.typed_block()).expect("attachment block serializes") {
            serde_json::Value::Object(map) => map.into_iter().collect(),
            _ => unreachable!(),
        }
    }

    /// Is it a kind an ask's box takes: an image, or a PDF?
    pub fn taken(media_type: &str) -> bool {
        media_type == "application/pdf"
            || matches!(
                media_type,
                "image/png" | "image/jpeg" | "image/gif" | "image/webp"
            )
    }
}

/// How much of an ask's picture is asked for at a time.
const PICTURE_PART: u64 = 1 << 20;

/// One of an ask's pictures on its host, a video read a part at a time as it's played (host_stream): client gives the
/// connection to the host there is at the time.
#[cfg(not(target_arch = "wasm32"))]
pub struct PictureThere<C> {
    pub client: C,
    pub ask: String,
    pub version: usize,
    pub name: String,
}

#[cfg(not(target_arch = "wasm32"))]
impl<C: Fn() -> Option<Client> + Send + Sync + 'static> crate::host_stream::Source for PictureThere<C> {
    fn part(&self, offset: u64, most: u64) -> crate::host_stream::Coming {
        use crate::host_stream::{Part, Trouble};
        let (client, ask, version, name) = ((self.client)(), self.ask.clone(), self.version, self.name.clone());
        Box::pin(async move {
            let got = client.ok_or(Trouble::Away)?.inbox_picture_part(&ask, version, &name, offset, most).await;
            match got {
                Ok((bytes, Some(size))) => Ok(Part { bytes, size }),
                Ok((_, None)) => Err(Trouble::Whole),
                Err(Error::Refused { error, .. }) => Err(Trouble::Refused(error)),
                Err(_) => Err(Trouble::Away),
            }
        })
    }
}

impl Client {
    /// One part of one of an ask's pictures: its bytes from `at` on (`most` of them), and how big all of it is (None: an
    /// older host's, which sends all of it, whatever's asked for).
    async fn inbox_picture_part(&self, ask: &str, version: usize, name: &str, at: u64, most: u64) -> Result<(Vec<u8>, Option<u64>), Error> {
        let reply: InboxPictureReply = self
            .call(&InboxPictureGet {
                op: InboxPictureGetOp::Value,
                req: None,
                trace: None,
                ask: ask.to_owned(),
                version: (version as i64).into(),
                name: name.to_owned(),
                offset: Some((at as i64).into()),
                limit: Some((most as i64).into()),
            })
            .await?;
        let data = base64::engine::general_purpose::STANDARD
            .decode(&reply.data)
            .map_err(|why| Error::Frame(why.to_string()))?;
        Ok((data, reply.size.as_ref().and_then(|n| u64::try_from(n.as_i64()?).ok())))
    }

    /// One of an ask's pictures (its version n, 1 the first), from `at` on, a part at a time, each given to `keep` as it
    /// comes: a video's never held whole. How big all of it is.
    async fn inbox_picture_parts(
        &self,
        ask: &str,
        version: usize,
        name: &str,
        mut at: u64,
        mut keep: impl FnMut(Vec<u8>) -> Result<(), Error>,
    ) -> Result<u64, Error> {
        loop {
            let (data, size) = self.inbox_picture_part(ask, version, name, at, PICTURE_PART).await?;
            let come = data.len() as u64;
            // (an older host sends all of it, whatever's asked for)
            let data = if size.is_none() { data.get(at as usize..).unwrap_or_default().to_vec() } else { data };
            at += come;
            keep(data)?;
            match size {
                None => return Ok(come),
                Some(size) if come == 0 || at >= size => return Ok(size),
                Some(_) => {}
            }
        }
    }

    /// The same, its bytes in the parts they came in (a page's, with no disk to keep them on).
    pub async fn inbox_picture(&self, ask: &str, version: usize, name: &str) -> Result<Vec<Vec<u8>>, Error> {
        let mut parts = Vec::new();
        self.inbox_picture_parts(ask, version, name, 0, |part| {
            parts.push(part);
            Ok(())
        })
        .await?;
        Ok(parts)
    }

    /// One of an ask's pictures fetched and kept where kept_picture says (written whole, then put in place: a
    /// half-written file is never drawn), for a head to draw from there (with_kept_pictures). One cut short goes on, asked
    /// for again, from what came of it.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn keep_inbox_picture(&self, host: &str, ask: &str, version: usize, name: &str) -> Result<(), Error> {
        self.keep_picture_at(kept_picture(host, ask, version, name), ask, version, name).await
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn keep_picture_at(&self, path: std::path::PathBuf, ask: &str, version: usize, name: &str) -> Result<(), Error> {
        use std::io::Write as _;
        let io = |why: std::io::Error| Error::Frame(why.to_string());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        // (another window of this app may be fetching it: waited for, then it's here)
        let fetching = {
            let mut all = FETCHING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            all.retain(|_, one| std::sync::Arc::strong_count(one) > 1);
            std::sync::Arc::clone(all.entry(path.clone()).or_default())
        };
        let _fetching = fetching.lock().await;
        if path.is_file() {
            return Ok(());
        }
        let mut part = path.clone().into_os_string();
        // (this program's own: another may be fetching the same one)
        part.push(format!(".{}.part", std::process::id()));
        let part = std::path::PathBuf::from(part);
        let mut file = std::fs::OpenOptions::new().append(true).create(true).open(&part).map_err(io)?;
        let had = file.metadata().map_err(io)?.len();
        let size = self.inbox_picture_parts(ask, version, name, had, |data| file.write_all(&data).map_err(io)).await?;
        drop(file);
        if std::fs::metadata(&part).map_err(io)?.len() != size {
            // (what was here wasn't the start of it: begun again when next asked for)
            std::fs::remove_file(&part).map_err(io)?;
            return Err(Error::Frame(format!("{name}: not all of it came")));
        }
        std::fs::rename(&part, &path).map_err(io)
    }

    /// The ask forwarded to a Bot, with a message (Forward…, BaudeInternal#436). A Bot on the ask's host is told
    /// by that host; one on another, by this head: the ask's host gives what to tell it (deliver), sent to its
    /// chat here, by `to`, that Bot's host's client.
    pub async fn inbox_forward(
        &self,
        ask: &str,
        bot: &ForwardBot,
        note: &str,
        to: Option<&Client>,
    ) -> Result<(), Error> {
        let trimmed = note.trim();
        let reply: InboxDone = self
            .call(&InboxRoute {
                op: InboxRouteOp::Value,
                req: None,
                trace: None,
                ask: ask.to_owned(),
                bot: Some(Some(bot.session.clone())),
                bot_host: to.map(|_| bot.host_id.clone()),
                bot_name: to.map(|_| bot.name.clone()),
                note: (!trimmed.is_empty()).then(|| trimmed.to_owned()),
                model: None,
                effort: None,
            })
            .await?;
        match (reply.deliver, to) {
            (Some(deliver), Some(to)) => to.send_chat(&bot.session, &deliver).await.map(drop),
            _ => Ok(()),
        }
    }

    /// A model's proposed answer put away, the ask sent to nobody (inbox_route with no Bot).
    pub async fn inbox_route_off(&self, ask: &str) -> Result<(), Error> {
        let _: InboxDone = self
            .call(&InboxRoute {
                op: InboxRouteOp::Value,
                req: None,
                trace: None,
                ask: ask.to_owned(),
                bot: None,
                bot_host: None,
                bot_name: None,
                note: None,
                model: None,
                effort: None,
            })
            .await?;
        Ok(())
    }

    /// A comment its chat's model hasn't taken yet given to it now (BaudeInternal#509).
    pub async fn inbox_send_now(&self, ask: &str, comment: &str) -> Result<(), Error> {
        let _: InboxDone = self
            .call(&InboxSendNow {
                op: InboxSendNowOp::Value,
                req: None,
                trace: None,
                ask: ask.to_owned(),
                comment: comment.to_owned(),
            })
            .await?;
        Ok(())
    }

    /// Words written to whoever asked, with what's attached.
    pub async fn inbox_say(&self, ask: &str, text: &str, attachments: &[Attachment]) -> Result<(), Error> {
        self.inbox_say_as(ask, None, text, attachments).await
    }

    /// inbox_say, by the id the message already has (outbox), for a host that takes one (Info's takes_once).
    pub async fn inbox_say_as(
        &self,
        ask: &str,
        id: Option<&str>,
        text: &str,
        attachments: &[Attachment],
    ) -> Result<(), Error> {
        let _: InboxDone = self
            .call(&InboxSay {
                op: InboxSayOp::Value,
                req: None,
                trace: None,
                ask: ask.to_owned(),
                text: text.to_owned(),
                id: id.map(str::to_owned),
                attachments: (!attachments.is_empty())
                    .then(|| attachments.iter().map(Attachment::wire_map).collect()),
            })
            .await?;
        Ok(())
    }
}

/// The tools a chat's model asks the person with: their calls are shown in the chat as the Inbox shows the ask
pub const ASKS_PERSON: [&str; 2] = ["mcp__chat__ask_user", "mcp__chat__revise_ask"];

/// The ask an ask_user or revise_ask call made or put anew: its result's ask id.
pub fn ask_made(output: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct AskPart {
        #[serde(default)]
        text: Option<String>,
    }
    #[derive(Deserialize)]
    struct AskEnvelope {
        #[serde(default)]
        ask: Option<String>,
        #[serde(default)]
        content: Option<Vec<AskPart>>,
    }
    let mut got: AskEnvelope = serde_json::from_str(output).ok()?;
    if let Some(content) = got.content {
        let text: String = content.into_iter().filter_map(|c| c.text).collect();
        got = serde_json::from_str(&text).ok()?;
    }
    got.ask.filter(|id| !id.is_empty())
}

/// Every host's asks waiting on the person (waiting, or stopped), as the Inbox has them: what a chat finds the asks
/// its calls made among, once for all of them.
pub fn live_asks(app: &AppState) -> Vec<AskRef> {
    let none = Default::default();
    let filters = crate::inbox::Filters {
        query: "",
        bots: &none,
        hosts: &none,
    };
    crate::inbox::inbox(app, &filters, crate::rt::now()).asks
}

/// A host's ask while it waits on the person (waiting, or stopped), as the Inbox has it: what a chat shows under the
/// call that made it (AskInChat.find).
pub fn live_ask(app: &AppState, host: &str, id: &str) -> Option<AskRef> {
    let none = Default::default();
    let filters = crate::inbox::Filters {
        query: "",
        bots: &none,
        hosts: &none,
    };
    crate::inbox::inbox(app, &filters, crate::rt::now())
        .asks
        .into_iter()
        .find(|a| a.host == host && a.ask.id == id)
}

/// A model's (or the asking Bot's) answer, there for the person to confirm: only while
/// the ask waits.
pub fn proposal(ask: &AskRef) -> Option<&InboxProposal> {
    ask.ask.proposal.as_ref().and_then(Option::as_ref).filter(|_| ask.ask.status == InboxAskStatus::Waiting)
}

/// The button its answer would press (lit as suggested), once it's answered and that button's still there.
pub fn proposed_button(ask: &AskRef) -> Option<usize> {
    let p = proposal(ask).filter(|p| p.status == InboxProposalStatus::Ready)?;
    let i = usize::try_from(p.button.clone().flatten()?.as_i64()?).ok()?;
    (i < ask.latest()?.buttons.len()).then_some(i)
}

/// What the proposal says, its headline then why (a ready one's reason, on a line of its own): it's answering,
/// it would press …, or why it failed.
pub fn proposal_said(ask: &AskRef) -> Option<(String, Option<String>)> {
    let p = proposal(ask)?;
    let model = p.name.clone();
    let why = p.text.clone().flatten().filter(|t| !t.trim().is_empty());
    Some(match p.status {
        InboxProposalStatus::Answering => (say("inbox.model_answering", &[("model", model.into())]), None),
        InboxProposalStatus::Failed => (
            say("inbox.model_failed", &[("model", model.into()), ("why", why.unwrap_or_default().into())]),
            None,
        ),
        InboxProposalStatus::Ready => {
            let button = proposed_button(ask)
                .and_then(|i| Some(ask.latest()?.buttons[i].label.clone()))
                .unwrap_or_default();
            (say("inbox.model_would_press", &[("model", model.into()), ("button", button.into())]), why)
        }
    })
}

/// The form's values as a ready proposal fills them, field by field: None where it said nothing, or something the
/// field can't hold (a choice it doesn't offer). Filled once, as it comes: what's typed after, kept.
pub fn proposed_values(fields: &[Field], p: &InboxProposal) -> Vec<Option<FormValue>> {
    let values = p.values.clone().flatten().unwrap_or_default();
    fields
        .iter()
        .map(|f| {
            let v = values.get(&f.name)?;
            match f.kind.as_str() {
                "bool" => v.as_bool().map(FormValue::Bool),
                "choice" => v
                    .as_str()
                    .filter(|c| f.choices.as_ref().is_some_and(|cs| cs.iter().any(|x| x == c)))
                    .map(|c| FormValue::Choice(c.to_owned())),
                _ => match v {
                    serde_json::Value::String(t) => Some(FormValue::Text(t.clone())),
                    serde_json::Value::Number(n) => Some(FormValue::Text(n.to_string())),
                    _ => None,
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    #[test]
    fn an_asks_pictures_point_at_where_theyre_kept() {
        let listed = |n: &str| n == "a.png";
        let text = "see ![the dialog](a.png) and ![x](https://e.com/b.png)";
        let (out, missing) = pointed(text, listed, |_| None);
        assert_eq!(out, text);
        assert_eq!(missing, vec!["a.png".to_owned()]);
        let (out, missing) = pointed(text, listed, |n| Some(std::path::PathBuf::from(format!("/k/my {n}"))));
        assert_eq!(out, "see ![the dialog](file:///k/my%20a.png) and ![x](https://e.com/b.png)");
        assert!(missing.is_empty());
        let (out, _) = pointed("![a](a.png)", listed, |_| Some(std::path::PathBuf::from("/k/100%#?(1).png")));
        assert_eq!(out, "![a](file:///k/100%25%23%3F%281%29.png)");
        let p = kept_picture("h", "../x", 2, "../../etc");
        assert!(p.ends_with("baude/inbox/h/.._x/2/.._.._etc"));
    }

    #[test]
    fn a_proposal_fills_only_what_its_fields_can_hold() {
        let field = |name: &str, kind: &str, choices: Option<Vec<&str>>| Field {
            name: name.into(),
            kind: kind.into(),
            choices: choices.map(|c| c.into_iter().map(str::to_owned).collect()),
            ..Field::default()
        };
        let fields = [
            field("ok", "bool", None),
            field("size", "choice", Some(vec!["S", "M"])),
            field("why", "text", None),
            field("n", "number", None),
            field("colour", "choice", Some(vec!["red"])),
            field("left", "text", None),
        ];
        let p: InboxProposal = serde_json::from_value(serde_json::json!({
            "model": "m", "name": "M", "status": "ready", "button": 1,
            "values": {"ok": true, "size": "M", "why": "because", "n": 3, "colour": "blue"},
        }))
        .unwrap();
        assert_eq!(
            proposed_values(&fields, &p),
            vec![
                Some(FormValue::Bool(true)),
                Some(FormValue::Choice("M".into())),
                Some(FormValue::Text("because".into())),
                Some(FormValue::Text("3".into())),
                None,
                None,
            ]
        );
    }

    /// A host with one picture: in parts as asked for, its connection gone after `cut` answers.
    #[cfg(unix)]
    async fn picture_host(dir: &std::path::Path, picture: Vec<u8>, mut cut: usize) -> std::sync::Arc<std::sync::Mutex<Vec<i64>>> {
        use futures_util::{SinkExt as _, StreamExt as _};
        use tokio_util::codec::{Framed, LinesCodec};
        let listener = tokio::net::UnixListener::bind(dir.join("host.sock")).unwrap();
        let asked = std::sync::Arc::<std::sync::Mutex<Vec<i64>>>::default();
        let offsets = asked.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let mut lines = Framed::new(socket, LinesCodec::new());
                while let Some(Ok(line)) = lines.next().await {
                    let asked: serde_json::Value = serde_json::from_str(&line).unwrap();
                    let mut answer = match asked["op"].as_str() {
                        Some("hello") => serde_json::json!({"op": "hello", "server": {"id": "studio"}}),
                        Some("inbox_picture") => {
                            let (at, most) = (asked["offset"].as_i64().unwrap(), asked["limit"].as_i64().unwrap() as usize);
                            offsets.lock().unwrap().push(at);
                            let part = &picture[(at as usize).min(picture.len())..(at as usize + most).min(picture.len())];
                            serde_json::json!({"op": "inbox_picture_data", "mime": "image/png", "size": picture.len(),
                                "data": base64::engine::general_purpose::STANDARD.encode(part)})
                        }
                        _ => continue,
                    };
                    answer["req"] = asked["req"].clone();
                    if answer["op"] == "inbox_picture_data" {
                        cut = cut.wrapping_sub(1);
                        if cut == 0 { break; }
                        // (long enough for two askers' parts to come in turn)
                        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    }
                    lines.send(answer.to_string()).await.unwrap();
                }
            }
        });
        asked
    }

    #[cfg(unix)]
    async fn picture_client(dir: &std::path::Path) -> crate::connection::Connection {
        crate::connection::Connection::connect(&crate::connection::Endpoint::Unix(dir.join("host.sock")), &crate::connection::Identity::default()).await.unwrap()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn two_windows_after_one_picture_keep_it_whole() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let picture: Vec<u8> = (0..3_500_000).map(|n| (n * 31 % 251) as u8).collect();
        let asked = picture_host(dir.path(), picture.clone(), 0).await;
        let link = picture_client(dir.path()).await;
        let kept = dir.path().join("room.png");
        let keep = || link.client.keep_picture_at(kept.clone(), "a", 1, "room.png");
        let (one, other) = tokio::join!(keep(), keep());
        assert!(one.is_ok() && other.is_ok());
        assert!(std::fs::read(&kept).unwrap() == picture);
        assert_eq!(asked.lock().unwrap().len(), 4, "fetched once");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_picture_cut_short_goes_on_and_one_that_doesnt_fit_begins_again() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let picture: Vec<u8> = (0..3_500_000).map(|n| (n * 31 % 251) as u8).collect();
        let asked = picture_host(dir.path(), picture.clone(), 3).await;
        let kept = dir.path().join("room.png");
        assert!(picture_client(dir.path()).await.client.keep_picture_at(kept.clone(), "a", 1, "room.png").await.is_err());
        let link = picture_client(dir.path()).await;
        let keep = || link.client.keep_picture_at(kept.clone(), "a", 1, "room.png");
        keep().await.unwrap();
        assert!(std::fs::read(&kept).unwrap() == picture);
        assert_eq!(*asked.lock().unwrap(), [0, PICTURE_PART as i64, 2 * PICTURE_PART as i64, 2 * PICTURE_PART as i64, 3 * PICTURE_PART as i64]);
        // (more here than there is of it: something else's)
        std::fs::remove_file(&kept).unwrap();
        std::fs::write(dir.path().join(format!("room.png.{}.part", std::process::id())), vec![1; 4_000_000]).unwrap();
        assert!(keep().await.is_err() && !kept.exists());
        keep().await.unwrap();
        assert!(std::fs::read(&kept).unwrap() == picture);
    }
}
