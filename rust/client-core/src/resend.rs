//! A message sent till its host says whether it's taken it (BaudeInternal#743). A connection that goes, or an answer
//! that doesn't come in time, leaves that unknown: put back in its box then, one its host did take was sent twice. So
//! it's sent again by its own id, which its host takes once however often it comes (its chat's `taken`, a queue's ids,
//! an ask's, a start's start_key), and only what the host answers is said to its sender.

use std::{future::Future, time::Duration};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::{
    connection::{Client, Error},
    filesend::GivenFile,
    network::Network,
    state::HostItem,
};

/// The longest an answer's waited for before it's asked for again on the same connection.
const LONGEST: Duration = Duration::from_secs(480);

/// A message on its way to a host.
#[derive(Clone, Copy, Debug)]
pub struct Sent<'a> {
    pub host: &'a str,
    pub id: &'a str,
    /// Sent before now (by this app before it restarted), and never answered: it waits for its host, not refused for
    /// want of a connection.
    pub again: bool,
    /// One an older host would take twice (Info's takes_once): sent it once, as before.
    pub needs_once: bool,
}

/// What's said under the message with this id while its host hasn't confirmed it has it, and whether the host is there.
/// kept: the host's name as the message has it (Unanswered::named), till the app, started again, has heard from it.
pub fn unconfirmed(app: &crate::state::AppState, host: &str, id: &str, kept: &str) -> Option<(String, bool)> {
    if !app.unanswered.contains(id) { return None; }
    let remote = app.hosts.known(host);
    let there = remote.is_some_and(|r| r.client.is_some());
    let heard = remote.filter(|r| r.info.is_some() || kept.is_empty()).and_then(|r| r.label());
    let name = heard.unwrap_or(if kept.is_empty() { host } else { kept });
    Some((crate::copy::say(if there { "unanswered.slow" } else { "unanswered.lost" }, &[("host", name.into())]), there))
}

/// A message its host may or may not have: as a draft it could be sent twice, so it's sent again as itself
/// (Network::answered, BaudeInternal#743).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unanswered {
    pub id: String,
    pub to: SentTo,
    pub text: String,
    /// For its chat's queue (crate::outbox::Message::queued).
    #[serde(default)]
    pub queued: bool,
    /// A reply's: the chat whose box has its words if its ask won't take them.
    #[serde(default)]
    pub chat: Option<HostItem>,
    #[serde(default)]
    pub files: Vec<KeptFile>,
    /// Its host's name, to say while the app, started again, hasn't heard from it.
    #[serde(default)]
    pub named: String,
    /// Cancelled, or deleted, with its host away: its host's queue may have it, and is told to drop it.
    #[serde(default)]
    pub cancelled: bool,
    /// How long its chat's transcript was as it was first given to its host (Network::length).
    #[serde(default)]
    pub after: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SentTo {
    Chat(HostItem),
    /// An ask in the Inbox.
    Ask(HostItem),
}

/// What's attached to one, kept with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptFile {
    name: String,
    media_type: String,
    /// Its bytes, base64.
    data: String,
    /// A file sent to its host as one (crate::filesend), read from where it is: none of its bytes here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<GivenFile>,
}

/// Something attached: what goes in the message itself, or a file for its chat's host.
#[derive(Clone, Debug, PartialEq)]
pub enum Attached {
    Inline(crate::inboxask::Attachment),
    File(GivenFile),
}

impl Attached {
    pub fn name(&self) -> &str {
        match self {
            Self::Inline(a) => &a.name,
            Self::File(f) => &f.name,
        }
    }
}

impl From<Attached> for KeptFile {
    fn from(a: Attached) -> Self {
        match a {
            Attached::Inline(a) => a.into(),
            Attached::File(file) => Self { name: file.name.clone(), media_type: String::new(), data: String::new(), file: Some(file) },
        }
    }
}

impl From<crate::inboxask::Attachment> for KeptFile {
    fn from(a: crate::inboxask::Attachment) -> Self {
        Self { name: a.name, media_type: a.media_type, data: BASE64.encode(a.data), file: None }
    }
}

impl KeptFile {
    pub fn attached(self) -> Option<Attached> {
        if let Some(file) = self.file { return Some(Attached::File(file)); }
        let data = BASE64.decode(self.data).ok()?;
        Some(Attached::Inline(crate::inboxask::Attachment { name: self.name, media_type: self.media_type, data }))
    }
}

/// How its host is reached now.
pub(crate) enum Reach {
    /// Let go of here: there's nobody to ask.
    Removed,
    Away,
    /// Its connection's number, and whether it takes one sent again once.
    At(u64, Client, bool),
}

impl Error {
    /// Whether what was sent may have been taken all the same: nothing was heard of it. (A refusal is an answer.)
    pub fn unanswered(&self) -> bool {
        matches!(self, Self::Io(_) | Self::Timeout | Self::Closed)
    }
}

impl Network {
    /// What its host answered to `sent`, sent (`send`: by the client given, with its id if told the host takes one) as
    /// often as that takes. Shown as unanswered (AppState::unanswered) from the first time it isn't.
    pub async fn answered<T, F: Future<Output = Result<T, Error>>>(
        &self,
        sent: Sent<'_>,
        send: impl Fn(Client, bool) -> F,
    ) -> Result<T, Error> {
        let changes = self.changes();
        let shown = Shown { network: self, id: sent.id };
        till_answered(
            sent,
            || self.reach(sent),
            changes,
            || shown.unanswered(),
            send,
        )
        .await
    }

    fn reach(&self, sent: Sent) -> Reach {
        self.read(|app| {
            let Some(remote) = app.hosts.known(sent.host) else {
                // (as the app starts, a host's known by its id only once it's been reached)
                return if sent.again && !app.hosts.is_removed(sent.host, None) { Reach::Away } else { Reach::Removed };
            };
            let once = remote.info.as_ref().is_some_and(|i| i.takes_once == Some(true));
            remote.client.clone().map_or(Reach::Away, |client| Reach::At(remote.connection, client, once))
        })
    }
}

/// Said unanswered till it's let go of, however that comes.
struct Shown<'a> {
    network: &'a Network,
    id: &'a str,
}

impl Shown<'_> {
    fn unanswered(&self) {
        self.network.set_unanswered(self.id, true);
    }
}

impl Drop for Shown<'_> {
    fn drop(&mut self) {
        self.network.set_unanswered(self.id, false);
    }
}

async fn till_answered<T, F: Future<Output = Result<T, Error>>>(
    sent: Sent<'_>,
    reach: impl Fn() -> Reach,
    // (whenever how its host's reached may have changed)
    mut changes: watch::Receiver<u64>,
    unanswered: impl Fn(),
    send: impl Fn(Client, bool) -> F,
) -> Result<T, Error> {
    // (the connection it was lost on, and how long its next answer's waited for)
    let (mut lost, mut wait) = (None, None::<Duration>);
    let mut why = sent.again.then_some(Error::Closed);
    if sent.again { unanswered(); }
    loop {
        match reach() {
            Reach::At(connection, client, once) if lost != Some(connection) => {
                if why.is_some() && sent.needs_once && !once {
                    return Err(why.unwrap_or(Error::Closed));
                }
                let client = match wait {
                    Some(wait) => client.answered_within(wait),
                    None => client,
                };
                let within = client.waits();
                match send(client, once).await {
                    Err(e) if e.unanswered() => {
                        // (still connected, and slow: asked again there, and given longer, as what's sent may be what
                        // takes the time)
                        if matches!(e, Error::Timeout) {
                            wait = Some((within * 2).min(LONGEST));
                        } else {
                            lost = Some(connection);
                        }
                        why = Some(e);
                        if sent.needs_once && !once { return Err(why.unwrap_or(Error::Closed)); }
                        unanswered();
                    }
                    answer => return answer,
                }
            }
            // (never sent at all: nothing to wait for)
            Reach::Away | Reach::At(..) if why.is_some() => {
                if changes.changed().await.is_err() { return Err(why.unwrap_or(Error::Closed)); }
            }
            _ => return Err(why.unwrap_or(Error::Closed)),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::{Arc, Mutex};

    use futures_util::{SinkExt, StreamExt};
    use tokio_util::codec::{Framed, LinesCodec};

    use super::*;
    use crate::connection::{Connection, Endpoint, Identity};

    /// What a host does with a message sent it.
    #[derive(Clone, Copy, PartialEq)]
    enum Does {
        Answers,
        Refuses,
        /// Takes it, the connection gone before it's said so.
        TakesAndGoes,
        /// Gone before it's read.
        Goes,
        TakesAndSaysNothing,
    }

    #[derive(Default)]
    struct Heard {
        /// Each message sent it, by its id, and those it took: once each, as the daemon does.
        sent: Vec<String>,
        taken: Vec<String>,
    }

    /// A host connected to anew each time it goes, doing with each message sent it what's next in `does`.
    struct Host {
        dir: tempfile::TempDir,
        heard: Arc<Mutex<Heard>>,
        now: Arc<Mutex<Option<(u64, Client)>>>,
        changes: watch::Sender<u64>,
        told: Mutex<bool>,
        once: bool,
    }

    impl Host {
        fn that(does: &[Does], once: bool) -> Self {
            let dir = tempfile::tempdir_in("/tmp").unwrap();
            let listener = tokio::net::UnixListener::bind(dir.path().join("host.sock")).unwrap();
            let heard = Arc::<Mutex<Heard>>::default();
            let (mut does, book) = (does.to_vec().into_iter(), heard.clone());
            tokio::spawn(async move {
                while let Ok((socket, _)) = listener.accept().await {
                    let mut lines = Framed::new(socket, LinesCodec::new());
                    while let Some(Ok(line)) = lines.next().await {
                        #[derive(serde::Deserialize)]
                        struct Asked {
                            op: String,
                            #[serde(default)]
                            req: Option<i64>,
                            #[serde(default)]
                            msg: Option<Said>,
                        }
                        #[derive(serde::Deserialize)]
                        struct Said {
                            uuid: String,
                        }
                        let asked: Asked = serde_json::from_str(&line).unwrap();
                        if asked.op == "hello" {
                            lines.send(r#"{"op":"hello","server":{"id":"studio"}}"#).await.unwrap();
                        }
                        let (Some(said), Some(req)) = (asked.msg, asked.req) else { continue };
                        let act = does.next().expect("one message too many");
                        if act == Does::Goes { break; }
                        {
                            let mut heard = book.lock().unwrap();
                            heard.sent.push(said.uuid.clone());
                            if act != Does::Refuses && !heard.taken.contains(&said.uuid) { heard.taken.push(said.uuid); }
                        }
                        match act {
                            Does::Answers => lines.send(format!(r#"{{"op":"accepted","req":{req},"session":"chat"}}"#)).await.unwrap(),
                            Does::Refuses => lines.send(format!(r#"{{"op":"error","req":{req},"error":"no"}}"#)).await.unwrap(),
                            Does::TakesAndSaysNothing => {}
                            Does::TakesAndGoes | Does::Goes => break,
                        }
                    }
                }
            });
            Self { dir, heard, now: Default::default(), changes: watch::channel(0).0, told: Default::default(), once }
        }

        /// Connected to, and again each time the connection goes.
        async fn connect(&self) {
            let (socket, now, changes) = (self.dir.path().join("host.sock"), self.now.clone(), self.changes.clone());
            let mut changed = self.changes.subscribe();
            tokio::spawn(async move {
                for number in 1.. {
                    let Ok(mut connection) = Connection::connect(&Endpoint::Unix(socket.clone()), &Identity::default()).await else { return };
                    *now.lock().unwrap() = Some((number, connection.client.clone().answered_within(Duration::from_millis(200))));
                    changes.send_modify(|n| *n += 1);
                    let _ = connection.disconnected.changed().await;
                }
            });
            changed.changed().await.unwrap();
        }

        /// One message sent it.
        async fn send(&self, sent: Sent<'_>) -> Result<(), Error> {
            till_answered(
                sent,
                || match &*self.now.lock().unwrap() {
                    Some((n, client)) => Reach::At(*n, client.clone(), self.once),
                    None => Reach::Away,
                },
                self.changes.subscribe(),
                || *self.told.lock().unwrap() = true,
                |client, _| {
                    let id = sent.id.to_owned();
                    async move { client.send_chat_as("chat", &id, "buy milk", &[]).await }
                },
            )
            .await
        }

        fn counts(&self) -> (usize, usize) {
            let heard = self.heard.lock().unwrap();
            assert!(heard.sent.iter().all(|id| id == "m1"), "always by its own id");
            (heard.sent.len(), heard.taken.len())
        }
    }

    #[test]
    fn a_file_is_kept_as_where_it_is_and_one_kept_before_is_read() {
        let file = Attached::File(GivenFile::new("room.mp4".into(), 104_000_000, "/here/room.mp4".into()));
        let kept = serde_json::to_string(&KeptFile::from(file.clone())).unwrap();
        assert!(kept.len() < 300, "{kept}");
        assert_eq!(serde_json::from_str::<KeptFile>(&kept).unwrap().attached(), Some(file));
        let before = r#"{"name":"a.png","media_type":"image/png","data":"AAA="}"#;
        assert!(matches!(serde_json::from_str::<KeptFile>(before).unwrap().attached(), Some(Attached::Inline(a)) if a.data == [0, 0]));
    }

    const MESSAGE: Sent = Sent { host: "studio", id: "m1", again: false, needs_once: false };

    #[tokio::test]
    async fn one_answered_goes_once_and_is_never_said_unanswered() {
        let host = Host::that(&[Does::Answers], true);
        host.connect().await;
        host.send(MESSAGE).await.unwrap();
        assert_eq!((host.counts(), *host.told.lock().unwrap()), ((1, 1), false));
    }

    #[tokio::test]
    async fn one_taken_whose_answer_was_lost_is_sent_again_by_its_id_and_taken_once() {
        let host = Host::that(&[Does::TakesAndGoes, Does::TakesAndGoes, Does::Answers], true);
        host.connect().await;
        host.send(MESSAGE).await.unwrap();
        assert_eq!((host.counts(), *host.told.lock().unwrap()), ((3, 1), true));
    }

    #[tokio::test]
    async fn one_that_never_got_there_arrives_once_its_host_is_back() {
        let host = Host::that(&[Does::Goes, Does::Answers], true);
        host.connect().await;
        host.send(MESSAGE).await.unwrap();
        assert_eq!(host.counts(), (1, 1));
    }

    #[tokio::test]
    async fn one_answered_too_late_is_asked_after_on_the_same_connection() {
        let host = Host::that(&[Does::TakesAndSaysNothing, Does::Answers], true);
        host.connect().await;
        host.send(MESSAGE).await.unwrap();
        assert_eq!(host.counts(), (2, 1));
        assert_eq!(host.now.lock().unwrap().as_ref().unwrap().0, 1);
    }

    #[tokio::test]
    async fn a_refusal_is_an_answer_at_first_and_after() {
        for does in [vec![Does::Refuses], vec![Does::Goes, Does::Refuses]] {
            let host = Host::that(&does, true);
            host.connect().await;
            let why = host.send(MESSAGE).await.unwrap_err();
            assert!(matches!(why, Error::Refused { .. }), "{why:?}");
            assert_eq!(host.counts(), (1, 0));
        }
    }

    #[tokio::test]
    async fn an_older_host_is_sent_what_it_would_take_twice_only_once() {
        let host = Host::that(&[Does::TakesAndGoes], false);
        host.connect().await;
        let why = host.send(Sent { needs_once: true, ..MESSAGE }).await.unwrap_err();
        assert!(why.unanswered(), "{why:?}");
        assert_eq!(host.counts(), (1, 1));
    }

    #[tokio::test]
    async fn only_one_sent_before_waits_for_a_host_not_there() {
        let host = Host::that(&[Does::Answers], true);
        assert!(matches!(host.send(MESSAGE).await, Err(Error::Closed)));
        assert_eq!(host.counts(), (0, 0));
        let (sent, ()) = tokio::join!(host.send(Sent { again: true, ..MESSAGE }), host.connect());
        sent.unwrap();
        assert_eq!((host.counts(), *host.told.lock().unwrap()), ((1, 1), true));
    }
}
