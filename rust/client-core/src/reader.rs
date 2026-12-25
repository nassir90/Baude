//! A transcript as a page shows it, held from its newest back to where its reader's scrolled up to: what's come of it
//! taken in as it comes, what's longer to read (its first pages, or all that's held again as an earlier page has come)
//! for whoever shows it to read apart from its window. A subagent's (side_panel::work) and Meta's (meta_talk).

use std::{
    sync::{Arc, Weak},
    time::Duration,
};

use crate::{
    history::{ChatBlock, ChatHistory, HistoryUpdate, share},
    network::Network,
    rt::Instant,
    state::{HostItem, Transcript},
};

/// How long after a page that didn't come it's asked for again.
const AGAIN: Duration = Duration::from_secs(5);

pub struct Reader {
    item: HostItem,
    /// What its user said, of a message as it was sent (None: as it is).
    said_of: Option<fn(&str) -> String>,
    history: ChatHistory,
    /// What of the transcript the history has.
    has: Option<Has>,
    blocks: Vec<Arc<ChatBlock>>,
    /// blocks have changed since that was last asked (changed): Some(true), what's in front of them may have.
    changed: Option<bool>,
    /// What's come is being read apart (Reading).
    reading: Option<Arc<()>>,
    /// Where the page before what's held was last asked for from, and when one last failed to come.
    earlier: Option<u64>,
    failed: Option<Instant>,
}

#[derive(Clone)]
struct Has {
    revision: Weak<()>,
    pages: usize,
    held: Option<(u64, u64)>,
    size: u64,
    live: usize,
}

impl Has {
    fn of(t: &Transcript) -> Self {
        Self { revision: Arc::downgrade(&t.revision), pages: t.chunks.len(), held: t.held(), size: t.size, live: t.live.len() }
    }

    fn same(&self, other: &Self) -> bool {
        self.revision.ptr_eq(&other.revision)
            && (self.pages, self.held, self.size, self.live) == (other.pages, other.held, other.size, other.live)
    }
}

/// What reading it came to.
pub enum Came {
    /// Nothing's new, or what is waits for the reading that's under way.
    Nothing,
    /// None of it's held any more, its chat gone from its host's list for a while. What was read of it stays.
    Gone,
    Read,
    /// To be run apart from the window, and given back (Reader::come).
    Apart(Reading),
}

/// What's come of a transcript, for its history to be read (run) apart from the window.
pub struct Reading {
    token: Arc<()>,
    has: Has,
    history: ChatHistory,
    update: Option<HistoryUpdate>,
    blocks: Vec<Arc<ChatBlock>>,
    said_of: Option<fn(&str) -> String>,
}

impl Reading {
    pub fn run(mut self) -> Self {
        if let Some(update) = self.update.take() {
            self.history.apply_snapshot(update);
            keep(&mut self.blocks, &self.history, None, self.said_of);
        }
        self
    }
}

/// The page before what's held.
#[derive(Debug, PartialEq)]
pub enum Earlier {
    /// To be asked for now (ask_before), and what came of it told (Reader::earlier_came).
    Ask { item: HostItem, before: u64 },
    /// It can't be had now: its host's out of reach, or it has just failed to come.
    Away,
    /// It's on its way, or there's none.
    Nothing,
}

/// blocks brought up to what's been read: `share`, your messages as you said them.
fn keep(blocks: &mut Vec<Arc<ChatBlock>>, history: &ChatHistory, settled: Option<usize>, said_of: Option<fn(&str) -> String>) {
    share(blocks, history, settled, |block| match (block, said_of) {
        (ChatBlock::User(text), Some(said_of)) => Some(said_of(text)).filter(|said| said != text).map(ChatBlock::User),
        _ => None,
    });
}

impl Reader {
    pub fn new(item: HostItem, said_of: Option<fn(&str) -> String>) -> Self {
        Self {
            history: ChatHistory::of(&item.id),
            item,
            said_of,
            has: None,
            blocks: Vec::new(),
            changed: None,
            reading: None,
            earlier: None,
            failed: None,
        }
    }

    pub fn item(&self) -> &HostItem {
        &self.item
    }

    pub fn history(&self) -> &ChatHistory {
        &self.history
    }

    pub fn blocks(&self) -> &[Arc<ChatBlock>] {
        &self.blocks
    }

    /// What's come of the transcript since it was last read taken in, or to be read apart first.
    pub fn read(&mut self, network: &Network) -> Came {
        if self.reading.is_some() {
            return Came::Nothing;
        }
        let new = network.read(|app| Some(self.new_of(app.hosts.remotes.get(&self.item.host)?.transcripts.get(&self.item.id)?)));
        self.came(new.unwrap_or(New::Empty))
    }

    #[cfg(test)]
    pub(crate) fn read_all(&mut self, transcript: &Transcript) {
        if let Came::Apart(reading) = self.came(self.new_of(transcript)) {
            assert!(self.come(reading.run()));
        }
    }

    fn came(&mut self, new: New) -> Came {
        match new {
            New::Same => Came::Nothing,
            New::Come { has, whole, update } => self.take(has, whole, update),
            New::Empty => {
                self.earlier = None;
                if self.has.take().is_some() { Came::Gone } else { Came::Nothing }
            }
        }
    }

    fn new_of(&self, t: &Transcript) -> New {
        let has = Has::of(t);
        if has.held.is_none() && has.live == 0 {
            return New::Empty;
        }
        if self.has.as_ref().is_some_and(|had| had.same(&has)) {
            return New::Same;
        }
        // (a page of it come after what was said live: all of it, in its order)
        let whole = self.history.page_after_live(t);
        let update = if whole { ChatHistory::of(&self.item.id).snapshot(t) } else { self.history.snapshot(t) };
        New::Come { has, whole, update }
    }

    fn take(&mut self, has: Has, whole: bool, update: HistoryUpdate) -> Came {
        // (its file replaced: its pages are others)
        if self.has.as_ref().is_some_and(|had| !had.revision.ptr_eq(&has.revision)) {
            self.earlier = None;
        }
        let apart = if whole { ChatHistory::of(&self.item.id).page_reader(&update) } else { self.history.page_reader(&update) };
        if let Some(history) = apart {
            let token = Arc::new(());
            self.reading = Some(Arc::clone(&token));
            return Came::Apart(Reading { token, has, history, update: Some(update), blocks: self.blocks.clone(), said_of: self.said_of });
        }
        let (settled, rebuilds) = (self.history.settled(), self.history.rebuilds);
        self.history.apply_snapshot(update);
        self.has = Some(has);
        let settled = (self.history.rebuilds == rebuilds).then_some(settled);
        keep(&mut self.blocks, &self.history, settled, self.said_of);
        self.again(settled.is_none());
        Came::Read
    }

    /// That reading, if it's this one's: whether it was. Read again then, for what's come meanwhile.
    pub fn come(&mut self, read: Reading) -> bool {
        if !self.reading.as_ref().is_some_and(|token| Arc::ptr_eq(token, &read.token)) {
            return false;
        }
        self.reading = None;
        (self.history, self.blocks, self.has) = (read.history, read.blocks, Some(read.has));
        self.again(true);
        true
    }

    /// What's shown of it to be made again, all of it or only what's at its end.
    pub fn again(&mut self, all: bool) {
        self.changed = Some(all || self.changed == Some(true));
    }

    /// Whether what's shown has changed since this was last asked: Some(true), all of it read again (an earlier page's
    /// come in front).
    pub fn changed(&mut self) -> Option<bool> {
        self.changed.take()
    }

    /// Whether what it opens with is still being read.
    pub fn opening(&self) -> bool {
        self.reading.is_some() && self.has.is_none()
    }

    fn first(&self) -> u64 {
        self.has.as_ref().and_then(|has| has.held).map_or(0, |(first, _)| first)
    }

    /// Whether there's more of it before what's held.
    pub fn has_earlier(&self) -> bool {
        self.first() > 0
    }

    /// The page before what's held, wanted as it's scrolled up to: once per place, one that didn't come again in a while.
    pub fn earlier(&mut self, network: &Network) -> Earlier {
        self.earlier_from(network.client(&self.item.host).is_some())
    }

    /// there: its host's in reach.
    pub(crate) fn earlier_from(&mut self, there: bool) -> Earlier {
        let first = self.first();
        if first == 0 || self.earlier == Some(first) {
            return Earlier::Nothing;
        }
        if !there || self.failed.is_some_and(|at| at.elapsed() < AGAIN) {
            return Earlier::Away;
        }
        self.earlier = Some(first);
        Earlier::Ask { item: self.item.clone(), before: first }
    }

    /// What came of the page asked for of that transcript.
    pub fn earlier_came(&mut self, item: &HostItem, came: bool) {
        if *item != self.item {
            return;
        }
        self.failed = (!came).then(Instant::now);
        if !came {
            self.earlier = None;
        }
    }
}

/// The page of a transcript before there read from its host: whether it came.
pub async fn ask_before(network: &Network, item: &HostItem, before: u64) -> bool {
    match network.client(&item.host) {
        Some(client) => client.read_chat_before(&item.id, before).await.is_ok(),
        None => false,
    }
}

enum New {
    Same,
    Empty,
    Come { has: Has, whole: bool, update: HistoryUpdate },
}
