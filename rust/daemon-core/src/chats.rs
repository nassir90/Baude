//! What the host keeps of each chat (its meta), published as the lock over its state is let go of: what only reads
//! that takes no lock (BaudeInternal#618). A reader has the chats as they were when the lock was last let go of. What's
//! sent from the host's own thread is written out only after that, so an app told of its change finds it. What's sent
//! from another thread that still holds the lock may be heard just before.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};

use arc_swap::ArcSwap;
use baude_wire::{Outgoing, Request, types as wire};
use serde_json::Value;

use crate::{
    meta::SessionMeta,
    sessions::int,
    state::{Session, TranscriptFinder, os_text},
};

/// Some chat's meta may have been written since the chats were last published (meta::Shared, written through).
static WRITTEN: AtomicBool = AtomicBool::new(true);

pub(crate) fn written() {
    // (looked at first: written to many times over a request)
    if !WRITTEN.load(SeqCst) {
        WRITTEN.store(true, SeqCst);
    }
}

/// Every chat's meta, in their ids' order, each shared with its Session's until that's written.
#[derive(Default)]
pub(crate) struct Chats(ArcSwap<Vec<Arc<SessionMeta>>>);

impl Chats {
    pub(crate) fn get(&self, sid: &str) -> Option<Arc<SessionMeta>> {
        let all = self.0.load();
        all.binary_search_by(|chat| chat.id.as_str().cmp(sid)).ok().map(|at| all[at].clone())
    }

    pub(crate) fn all(&self) -> Arc<Vec<Arc<SessionMeta>>> {
        self.0.load_full()
    }

    /// The chats as they are, for who reads from now on: called with the host's lock held, as it's let go of. Looked
    /// through only if one was written, or there are more or fewer.
    pub(crate) fn publish(&self, sessions: &BTreeMap<String, Session>) {
        let was = self.0.load();
        if !WRITTEN.swap(false, SeqCst) && was.len() == sessions.len() {
            return;
        }
        let same = was.len() == sessions.len()
            && was.iter().zip(sessions.values()).all(|(was, is)| Arc::ptr_eq(was, is.meta.shared()));
        if !same {
            self.0.store(Arc::new(sessions.values().map(|s| s.meta.shared().clone()).collect()));
        }
    }
}

/// The answer to one of the requests that read a chat's transcript (transcript, chat_size, subagents) or who sent its
/// messages (senders), made as it's called: files read. None for another request.
pub(crate) fn transcript_op(chat: &SessionMeta, dir: &Path, request: &Request) -> Option<Box<dyn FnOnce() -> Outgoing + Send>> {
    let sid = chat.id.clone();
    let finder = TranscriptFinder::of(chat, dir);
    let req = Some(request.req().cloned());
    Some(match request {
        // (worked out from the transcript as it is: never kept)
        Request::ChatSize(_) => Box::new(move || match crate::sessions::chat_size(finder.find().as_deref()) {
            Ok((bytes, messages, images)) => wire::ChatSizeReply {
                req,
                session: sid,
                bytes: (bytes as i64).into(),
                messages: (messages as i64).into(),
                images: (images as i64).into(),
                ..Default::default()
            }
            .into(),
            Err(issue) => crate::server::failed(req, os_text(&issue, None)).into(),
        }),
        Request::Transcript(asked) => {
            let (offset, limit, exact) = (int(&asked.offset), int(&asked.limit), asked.exact == Some(true));
            let agent = asked.agent.clone();
            Box::new(move || {
                let mut path = finder.find();
                if let Some(agent) = &agent {
                    path = path.and_then(|path| crate::state::subagent_file(&path, agent));
                    // (not as an empty one: what its page has would be let go of, its chat in another conversation since)
                    if path.is_none() {
                        return crate::server::failed(req, format!("No subagent's transcript {agent}")).into();
                    }
                }
                let mut out = crate::state::read_lines(path.as_deref(), offset, limit, exact);
                out.agent = agent;
                out.req = req;
                out.session = sid;
                out.into()
            })
        }
        Request::Subagents(asked) => {
            // (one the host keeps the transcript of has none)
            let finder = Some(finder).filter(|f| matches!(f, TranscriptFinder::Agent { .. }));
            let (have, limit) = (asked.have.clone().unwrap_or_default(), int(&asked.limit));
            let (name, metas, before) = (asked.name.clone(), asked.metas == Some(true), int(&asked.before));
            Box::new(move || {
                let path = finder.and_then(TranscriptFinder::find);
                let mut out = match (&name, before) {
                    (Some(name), Some(before)) => crate::state::count_subagent(path.as_deref(), name, before.max(0) as u64),
                    _ => crate::state::read_subagents(path.as_deref(), name.as_deref(), metas, &have, limit),
                };
                out.req = req;
                out.session = sid;
                out.into()
            })
        }
        Request::SendersOp(_) => {
            let (path, rev) = (crate::sessions::senders_path(dir, &sid), chat.senders);
            Box::new(move || {
                let Some(senders) = senders(&path) else {
                    return crate::server::failed(req, "its sender store couldn't be read: see the host's log").into();
                };
                wire::SendersReply {
                    req,
                    session: sid,
                    senders: Some(senders),
                    rev: Some((rev as i64).into()),
                    ..Default::default()
                }
                .into()
            })
        }
        _ => return None,
    })
}

/// Who sent a chat's messages, by the messages' ids, as its file has them (none, with no file); None if it can't be
/// read. (One a host wrote that isn't a sender, or under no message's id, left out.)
fn senders(path: &Path) -> Option<BTreeMap<String, wire::StoredSender>> {
    if !path.exists() {
        return Some(BTreeMap::new());
    }
    let kept: BTreeMap<String, Value> = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    Some(
        kept.into_iter()
            .filter(|(uuid, _)| crate::state::is_id(uuid))
            .filter_map(|(uuid, s)| Some((uuid, serde_json::from_value(s).ok()?)))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str) -> (String, Session) {
        let mut session = Session::default();
        session.meta.id = id.to_owned();
        (id.to_owned(), session)
    }

    // (one test: whether one was written is the process's, not each Chats')
    #[test]
    fn whats_written_is_there_once_published_and_the_rest_is_shared() {
        let chats = Chats::default();
        let mut sessions: BTreeMap<_, _> = ["b", "a", "c"].map(session).into();
        chats.publish(&sessions);
        assert!(Arc::ptr_eq(&chats.get("a").unwrap(), sessions["a"].meta.shared()), "copied, not shared");
        let before = chats.get("b").unwrap();
        sessions.get_mut("b").unwrap().meta.title = Some("New".into());
        assert_eq!(chats.get("b").unwrap().title, None, "not till it's published");
        chats.publish(&sessions);
        // (what a reader has doesn't change)
        assert_eq!((chats.get("b").unwrap().title.as_deref(), before.title.as_deref()), (Some("New"), None));
        let was = chats.all();
        written();
        chats.publish(&sessions);
        assert!(Arc::ptr_eq(&was, &chats.all()), "published again though nothing changed");
        // (one gone, one new)
        sessions.remove("a");
        chats.publish(&sessions);
        assert!(chats.get("a").is_none());
        sessions.extend([session("d")]);
        chats.publish(&sessions);
        assert_eq!(["b", "c", "d"].map(|id| chats.get(id).unwrap().id.clone()), ["b", "c", "d"]);
    }
}
