//! A host's notebooks as Record lists them: any host's, through its connection (op notes), and its
//! Bots' docs among them, each a notebook of its own (ids "bot:SESSION", shown under the left bar's Bots tab apart from
//! the notebooks; this machine's own notebooks are records.json's, and only its Bots' docs come from its host). A
//! change goes back through the same op, each page with its text as it was, so one made there meanwhile is merged
//! rather than overwritten.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use baude_wire::types::{Notebook as WireNotebook, NotebookChange, Notes, NotesOp, NotesReply, Session};

use super::store::Notebook;
use crate::connection::Client;
use crate::markdown_page::{self, Proposal, Tracked};

/// A Bot's docs' notebook's id: then its session's.
pub const BOT_BOOK: &str = "bot:";
/// The Shared notebook's (the host's Shared docs): listed among the notebooks, not the Bots.
pub const SHARED_BOOK: &str = "bot:shared";

/// Is this notebook a Bot's docs (its host process's)?
pub fn is_bot_book(id: &str) -> bool {
    id.starts_with(BOT_BOOK)
}

/// A Bot's docs' notebook by its Bot's name: under Bots, the host's " (Bot)" says nothing more.
pub fn bot_name(notebook: &Notebook) -> String {
    let name = notebook.full_name();
    name.strip_suffix(" (Bot)").map(str::to_owned).unwrap_or(name)
}

fn notebook(book: WireNotebook) -> Option<Notebook> {
    let id = book.id.flatten().filter(|id| !id.is_empty())?;
    Some(Notebook {
        id,
        name: book.name.unwrap_or_default(),
        pages: book.pages.unwrap_or_default(),
        fresh: false,
        host: None,
        page: None,
        open: Vec::new(),
        created: None,
        messages: Vec::new(),
        rest: Default::default(),
    })
}

async fn ask(client: &Client, request: Notes) -> Result<NotesReply, String> {
    let reply: NotesReply = crate::host_ask::call(Some(client.clone()), &request).await?;
    match reply.error.clone() {
        Some(error) => Err(error),
        None => Ok(reply),
    }
}

/// A Bot as the Bots tab lists it: its docs' notebook, its name, how far it's nested (a sub-Bot under the Bot that
/// started it, as Baude's left bar has it) and its picture's stamp, if it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct BotRow {
    pub book: String,
    pub session: String,
    pub name: String,
    pub depth: usize,
    pub picture: Option<String>,
}

/// What a host gave: its notebooks (its Bots' docs among them), its Bots in tree order, and the pictures asked for
/// (session, stamp, PNG).
#[derive(Default)]
pub struct Listing {
    pub books: Vec<Notebook>,
    pub rows: Vec<BotRow>,
    pub pictures: Vec<(String, String, Vec<u8>)>,
}

/// A Bot session as the tree's built from it: its id, name, picture stamp and the chat that started it.
pub struct BotSession {
    pub id: String,
    pub name: String,
    pub picture: Option<String>,
    pub parent: Option<String>,
}

/// A listing may omit pictures advertised at the start of that read.
/// Clearing them invalidates the reply even after switching back to that host.
pub struct Drawer<P> {
    generation: u64,
    pub faces: std::collections::HashMap<(String, String), P>,
    pub rows: Vec<BotRow>,
}

impl<P> Default for Drawer<P> {
    fn default() -> Self {
        Self { generation: 0, faces: Default::default(), rows: Vec::new() }
    }
}

impl<P> Drawer<P> {
    /// Whether a notebook has a row in the drawer, Bots or Notebooks shown (bots); here: this machine's own notebooks
    /// are, not the host's.
    pub fn lists(&self, id: &str, bots: bool, here: bool) -> bool {
        if bots { self.rows.iter().any(|r| r.book == id) } else { id == SHARED_BOOK || !here && !is_bot_book(id) }
    }

    pub fn switch_host(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.faces.clear();
        self.rows.clear();
    }

    pub fn request(&self) -> (u64, BTreeSet<(String, String)>) {
        (self.generation, self.faces.keys().cloned().collect())
    }

    pub fn accepts(&self, generation: u64) -> bool {
        generation == self.generation
    }
}

#[test]
fn cleared_pictures_require_a_fresh_listing_after_switching_back() {
    let mut drawer = Drawer::default();
    let picture = ("forecast".to_owned(), "v1".to_owned());
    drawer.faces.insert(picture.clone(), 42);
    drawer.rows = tree(&[], &[BotSession {
        id: "forecast".into(), name: "Forecast".into(), picture: Some("v1".into()), parent: None,
    }]);
    let (a, had) = drawer.request();
    assert!(drawer.accepts(a) && had.contains(&picture));
    drawer.switch_host();
    assert!(!drawer.accepts(a));
    assert!(drawer.rows.is_empty() && drawer.faces.is_empty());
    let (b, _) = drawer.request();
    drawer.switch_host();
    assert!(!drawer.accepts(a) && !drawer.accepts(b));
    let (again, had) = drawer.request();
    assert!(drawer.accepts(again) && had.is_empty());
}

/// Only show rows the selected host can open, including its new empty Bot books.
pub fn drawer_bots<'a>(books: &[Notebook], rows: &'a [BotRow]) -> Vec<&'a BotRow> {
    if rows.is_empty() { return Vec::new(); }
    let ids: BTreeSet<_> = books.iter().map(|b| b.id.as_str()).collect();
    rows.iter().filter(|row| ids.contains(row.book.as_str())).collect()
}

#[test]
fn drawer_uses_only_the_selected_hosts_bot_books_and_pictures() {
    let sessions = [BotSession {
        id: "rain".into(), name: "Rain".into(), picture: Some("12".into()), parent: None,
    }];
    let rows = tree(&[], &sessions);
    let mut books = vec![Notebook::new("Studio")];
    let mut shared = Notebook::new("Shared");
    shared.id = SHARED_BOOK.into();
    books.push(shared);
    assert!(drawer_bots(&books, &rows).is_empty());
    let mut bot = Notebook::new("Rain");
    bot.id = rows[0].book.clone();
    books.push(bot);
    let shown = drawer_bots(&books, &rows);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].picture.as_deref(), Some("12"));
    assert!(drawer_bots(&books, &[]).is_empty());
}

/// Every Bot in tree order: each under the Bot that started it (spawned_by), at its depth; one whose starter isn't a
/// Bot here at the top. Those with docs in the order their books came, then those with none yet (a sub-Bot that
/// hasn't written any: its notebook empty till something's written in it).
pub fn tree(books: &[Notebook], sessions: &[BotSession]) -> Vec<BotRow> {
    let by_id: BTreeMap<&str, &BotSession> = sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut listed: Vec<&BotSession> = books
        .iter()
        .filter(|b| is_bot_book(&b.id) && b.id != SHARED_BOOK)
        .filter_map(|b| by_id.get(&b.id[BOT_BOOK.len()..]).copied())
        .collect();
    let with_books: BTreeSet<&str> = listed.iter().map(|s| s.id.as_str()).collect();
    listed.extend(sessions.iter().filter(|s| !with_books.contains(s.id.as_str())));
    let ids: BTreeSet<&str> = listed.iter().map(|s| s.id.as_str()).collect();
    // (each Bot's starter, if it's a Bot listed here)
    let parents: BTreeMap<&str, &str> = listed
        .iter()
        .filter_map(|s| s.parent.as_deref().filter(|p| *p != s.id && ids.contains(p)).map(|p| (s.id.as_str(), p)))
        .collect();
    fn walk(
        at: &BotSession,
        depth: usize,
        listed: &[&BotSession],
        parents: &BTreeMap<&str, &str>,
        seen: &mut BTreeSet<String>,
        out: &mut Vec<BotRow>,
    ) {
        if !seen.insert(at.id.clone()) {
            return;
        }
        out.push(BotRow {
            book: format!("{BOT_BOOK}{}", at.id),
            session: at.id.clone(),
            name: at.name.clone(),
            depth,
            picture: at.picture.clone(),
        });
        for child in listed.iter().filter(|c| parents.get(c.id.as_str()) == Some(&at.id.as_str())) {
            walk(child, depth + 1, listed, parents, seen, out);
        }
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for root in listed.iter().filter(|s| !parents.contains_key(s.id.as_str())) {
        walk(root, 0, &listed, &parents, &mut seen, &mut out);
    }
    out
}

/// A host's notebooks (its Bots' docs among them), its Bots' tree from its chats (sessions: as the network lists
/// them), and the pictures whose (session, stamp) isn't among those already had.
pub async fn list(client: &Client, sessions: &[Session], had: BTreeSet<(String, String)>) -> Result<Listing, String> {
    let reply = ask(
        client,
        Notes {
            op: NotesOp::Value,
            req: None,
            trace: None,
            action: None,
            have: Some(BTreeMap::new()),
            changes: None,
            moved: None,
        },
    )
    .await?;
    let books: Vec<Notebook> = reply.notebooks.unwrap_or_default().into_iter().filter_map(notebook).collect();
    let bots: Vec<BotSession> = sessions
        .iter()
        .filter(|s| s.archived != Some(true))
        .filter_map(|s| {
            let bot = s.bot.clone().flatten()?;
            Some(BotSession {
                id: s.id.clone(),
                name: bot.name,
                picture: bot.picture.flatten().map(|n| n.to_string()),
                parent: s.spawned_by.clone().flatten(),
            })
        })
        .collect();
    let rows = tree(&books, &bots);
    let mut pictures = Vec::new();
    for row in &rows {
        if let Some(stamp) = &row.picture
            && !had.contains(&(row.session.clone(), stamp.clone()))
            && let Ok(Some(png)) = client.bot_picture(&row.session).await
        {
            pictures.push((row.session.clone(), stamp.clone(), png));
        }
    }
    Ok(Listing { books, rows, pictures })
}

/// A change to one of a host's notebooks: pages written ({name: text}, None: deleted) with each one's text as it was
/// there (was).
pub fn pages_change(id: String, pages: BTreeMap<String, Option<String>>, was: BTreeMap<String, String>) -> NotebookChange {
    NotebookChange { id, name: None, pages: Some(Some(pages)), was: Some(Some(was)), new: None, drop: None }
}

/// Check whether a lost reply hid an accepted or merged write.
pub async fn retry_base(client: &Client, change: &mut NotebookChange, previous: &History) -> Result<(), String> {
    let reply = ask(client, Notes {
        op: NotesOp::Value, req: None, trace: None, action: None,
        have: Some(BTreeMap::new()), changes: None, moved: None,
    }).await?;
    if let Some(book) = reply.notebooks.into_iter().flatten().filter_map(notebook).find(|b| b.id == change.id) {
        advance_base(change, previous, &book.pages);
    }
    Ok(())
}

fn advance_base(change: &mut NotebookChange, previous: &History, current: &BTreeMap<String, String>) {
    if let Some(Some(base)) = &mut change.was {
        for (page, revisions) in previous {
            let Some(here) = current.get(page) else { continue };
            if page.is_empty() { continue; }
            let text = if revisions.contains(here) {
                here.clone()
            } else {
                let Some(old) = base.get(page) else { continue };
                let Some(sent) = revisions.texts().find(|sent| {
                    sent != old && baude_notesync::clean_merge(old, here, sent).as_ref() == Some(here)
                }) else { continue };
                sent
            };
            if let Some(Some(edit)) = change.pages.as_mut().and_then(Option::as_mut).and_then(|p| p.get_mut(page)) {
                let Some(merged) = baude_notesync::clean_merge(&text, here, edit) else { continue };
                *edit = merged;
            } else if *here != text {
                continue;
            }
            base.insert(page.clone(), here.clone());
        }
    }
}

#[derive(Debug)]
pub enum Failure {
    Connection(String),
    Refused(String, Vec<String>),
    Local,
}

impl From<String> for Failure {
    fn from(why: String) -> Self { Self::Connection(why) }
}

async fn write(client: &Client, change: NotebookChange, host: &str, back: &std::sync::mpsc::Sender<Progress>, wake: &tokio::sync::mpsc::UnboundedSender<()>) -> Result<(), Failure> {
    let id = change.id.clone();
    let dropping = change.drop.flatten() == Some(true);
    let mut pages: Vec<String> = change.pages.as_ref().and_then(Option::as_ref)
        .map(|p| p.keys().cloned().collect()).unwrap_or_default();
    if change.name.is_some() && change.new.flatten() != Some(true) { pages.push(String::new()); }
    let request = Notes {
        op: NotesOp::Value, req: None, trace: None, action: Some("write".into()),
        have: None, changes: Some(vec![change]), moved: None,
    };
    let mut local = false;
    let reply = crate::host_ask::call_after(Some(client.clone()), &request, || async {
        let change = &request.changes.as_ref().unwrap()[0];
        let mut changes = change.pages.clone().flatten().unwrap_or_default();
        if let Some(Some(name)) = &change.name { changes.insert(String::new(), Some(name.clone())); }
        if changes.is_empty() { return true; }
        let (ack, wait) = tokio::sync::oneshot::channel();
        if back.send(Progress::Prepare(host.to_owned(), id.clone(), changes, ack)).is_err() { return false; }
        // Cancellation while the writer is preparing the file must restore the
        // previous history. Once ready, the reserved slot is filled without yielding.
        local = true;
        let _ = wake.send(());
        local = !wait.await.unwrap_or(false);
        !local
    }).await;
    if local { return Err(Failure::Local); }
    let reply: NotesReply = reply?;
    check_temporary(&id, &reply)?;
    if dropping && acknowledged(&id, &reply).is_err() && reply.conflicts.is_none() {
        let listing = ask(client, Notes {
            op: NotesOp::Value, req: None, trace: None, action: None,
            have: Some(BTreeMap::new()), changes: None, moved: None,
        }).await?;
        if absent(&id, &listing) { return Ok(()); }
    }
    acknowledged(&id, &reply).map_err(|why| Failure::Refused(why, pages))
}

fn check_temporary(id: &str, reply: &NotesReply) -> Result<(), Failure> {
    if let Some(why) = &reply.error && !reply.conflicts.as_ref().is_some_and(|c| c.contains_key(id)) {
        return Err(Failure::Connection(why.clone()));
    }
    Ok(())
}

fn absent(id: &str, listing: &NotesReply) -> bool {
    listing.ids.as_ref().is_some_and(|ids| !ids.iter().any(|i| i == id))
}

fn acknowledged(id: &str, reply: &NotesReply) -> Result<(), String> {
    if let Some(page) = reply.conflicts.as_ref().and_then(|pages| pages.get(id)) {
        return Err(crate::copy::say("hosts.page_conflict", &[("page", page.as_str().into())]));
    }
    if !reply.done.iter().flatten().any(|done| done == id) {
        return Err(crate::copy::say("hosts.notebook_missing", &[]));
    }
    Ok(())
}

/// A Bot or Shared document can conflict independently of the other pages.
/// Keep one writer per notebook, but acknowledge each accepted page separately.
pub type Receipt = (String, String, Option<(String, BTreeMap<String, String>)>, Result<(), Failure>, Vec<String>);

/// What's been sent of a page with no answer yet: the last whole, and each one before it as what differs from the one
/// after it, so a large page's are remembered as a small one's are. A write whose reply was lost is found again among
/// them. Past what's kept (PAGE_HISTORY, HISTORY), the oldest are only told by their hashes: an exact copy on the host
/// is still known, one merged there isn't.
#[derive(Debug, Clone, Default)]
pub struct Revisions {
    latest: String,
    /// Oldest first.
    older: Vec<Edits>,
    hashes: Vec<[u8; 32]>,
}

/// What makes one text of another: (what's replaced of it, with what), from its start on.
type Edits = Vec<(std::ops::Range<usize>, String)>;

/// How much is kept of a page's earlier texts, and of all a host's pages' together, in bytes.
const PAGE_HISTORY: usize = 256 * 1024;
const HISTORY: usize = 4 * 1024 * 1024;

/// What makes before of now again. Compared line by line only if few of them differ: that takes seconds on a long page
/// rewritten whole, and this is done as it's sent.
fn undoing(now: &str, before: &str) -> Edits {
    let (range, put) = markdown_page::difference(now, before);
    if range.len() + put.len() <= 4096 {
        return vec![(range, put.to_owned())];
    }
    let mut lines = std::collections::HashMap::<&str, i64>::new();
    now.lines().for_each(|l| *lines.entry(l).or_default() += 1);
    before.lines().for_each(|l| *lines.entry(l).or_default() -= 1);
    if lines.values().map(|n| n.unsigned_abs()).sum::<u64>() <= 1000 {
        return markdown_page::edits(now, before);
    }
    vec![(range, put.to_owned())]
}

fn edited(text: &str, edits: &Edits) -> Option<String> {
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for (range, put) in edits {
        out.push_str(text.get(at..range.start)?);
        out.push_str(put);
        at = range.end;
    }
    out.push_str(text.get(at..)?);
    Some(out)
}

impl Revisions {
    fn fingerprint(text: &str) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        Sha256::digest(text.as_bytes()).into()
    }

    /// The newest first.
    fn texts(&self) -> impl Iterator<Item = String> + '_ {
        let mut older = self.older.iter().rev();
        std::iter::successors(Some(self.latest.clone()), move |text| edited(text, older.next()?))
    }

    fn contains(&self, text: &str) -> bool {
        self.texts().any(|t| t == text) || (!self.hashes.is_empty() && self.hashes.contains(&Self::fingerprint(text)))
    }

    /// The bytes its earlier texts take.
    fn size(&self) -> usize {
        self.older.iter().map(|edits| 32 + edits.iter().map(|(_, put)| 32 + put.len()).sum::<usize>()).sum()
    }

    fn push(&mut self, text: &str) {
        if self.latest == text { return; }
        let before = std::mem::replace(&mut self.latest, text.into());
        self.older.push(undoing(text, &before));
        while self.older.len() > 2 && (self.size() > PAGE_HISTORY || self.older.len() > 256) {
            self.forget_oldest();
        }
    }

    fn forget_oldest(&mut self) {
        if let Some(oldest) = self.texts().last() { self.hashes.push(Self::fingerprint(&oldest)); }
        self.older.remove(0);
        if self.hashes.len() > 16 { self.hashes.remove(0); }
    }
}

pub type History = BTreeMap<String, Revisions>;

// attempted is a list of texts, oldest first, as older builds read and write it: now only the last. Those before it are
// in fields of their own, which older builds ignore.
mod history_file {
    use super::*;
    use serde::{Deserialize, Serialize};
    type Pages<T> = BTreeMap<String, BTreeMap<String, T>>;

    pub fn serialize<S: serde::Serializer>(books: &BTreeMap<String, History>, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct File<'a> {
            attempted: BTreeMap<&'a str, BTreeMap<&'a str, [&'a str; 1]>>,
            attempted_edits: BTreeMap<&'a str, BTreeMap<&'a str, &'a Vec<Edits>>>,
            attempted_hashes: BTreeMap<&'a str, BTreeMap<&'a str, &'a Vec<[u8; 32]>>>,
        }
        let mut file = File { attempted: BTreeMap::new(), attempted_edits: BTreeMap::new(), attempted_hashes: BTreeMap::new() };
        for (id, pages) in books {
            for (p, r) in pages {
                file.attempted.entry(id).or_default().insert(p, [&r.latest]);
                if !r.older.is_empty() { file.attempted_edits.entry(id).or_default().insert(p, &r.older); }
                if !r.hashes.is_empty() { file.attempted_hashes.entry(id).or_default().insert(p, &r.hashes); }
            }
        }
        file.serialize(serializer)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<String, History>, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved { One(String), Many(Vec<String>), Preview { latest: String, older: Vec<[u8; 32]> } }
        #[derive(Deserialize)]
        struct File {
            #[serde(default)]
            attempted: Pages<Saved>,
            #[serde(default)]
            attempted_edits: Pages<Vec<Edits>>,
            #[serde(default)]
            attempted_hashes: Pages<Vec<[u8; 32]>>,
        }
        let mut file = File::deserialize(d)?;
        let mut books = BTreeMap::<String, History>::new();
        for (id, pages) in file.attempted {
            for (p, saved) in pages {
                let alone = matches!(saved, Saved::Many(_));
                let (mut texts, older) = match saved {
                    Saved::One(text) => (vec![text], None),
                    Saved::Many(texts) => (texts, None),
                    Saved::Preview { latest, older } => (vec![latest], Some(older)),
                };
                if texts.is_empty() { continue; }
                let mut r = Revisions { latest: texts.remove(0), ..Default::default() };
                // (made from the one text beside them: another build's list hasn't them)
                if texts.is_empty() && alone {
                    r.older = file.attempted_edits.get_mut(&id).and_then(|m| m.remove(&p)).unwrap_or_default();
                }
                let hashes = file.attempted_hashes.get_mut(&id).and_then(|m| m.remove(&p));
                r.hashes = older.or(hashes).unwrap_or_default();
                for text in texts { r.push(&text); }
                books.entry(id.clone()).or_default().insert(p, r);
            }
        }
        Ok(books)
    }
}

pub enum Progress {
    Prepare(String, String, BTreeMap<String, Option<String>>, tokio::sync::oneshot::Sender<bool>),
    Finished(Receipt),
}

pub async fn send(client: &Client, host: String, mut out: Outgoing, back: &std::sync::mpsc::Sender<Progress>, wake: &tokio::sync::mpsc::UnboundedSender<()>) -> Receipt {
    let mut accepted = Vec::new();
    let result = async {
        if let Some(previous) = &out.previous {
            retry_base(client, &mut out.change, previous).await?;
        }
        let pages = out.change.pages.as_ref().and_then(Option::as_ref);
        if is_bot_book(&out.id) && pages.is_some_and(|p| p.len() > 1) {
            let mut first = None;
            let mut refused = Vec::new();
            let base = out.change.was.as_ref().and_then(Option::as_ref);
            for (page, text) in pages.unwrap() {
                let was = base.and_then(|m| m.get(page)).map(|t| (page.clone(), t.clone())).into_iter().collect();
                let change = pages_change(out.id.clone(), BTreeMap::from([(page.clone(), text.clone())]), was);
                match write(client, change, &host, back, wake).await {
                    Ok(()) => accepted.push(page.clone()),
                    Err(Failure::Refused(why, pages)) => {
                        first.get_or_insert(why);
                        refused.extend(pages);
                    }
                    Err(other) => return Err(other),
                }
            }
            return first.map_or(Ok(()), |why| Err(Failure::Refused(why, refused)));
        }
        write(client, out.change, &host, back, wake).await
    }.await;
    (host, out.id, out.now, result, accepted)
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Refusal {
    text: Option<String>,
    reason: String,
    #[serde(default)]
    observed: bool,
    remote: Option<String>,
    /// The page with the host's lines where both changed the same ones, once it's been read: what differs from the
    /// page here is still to be decided (conflict), and till it is the page isn't sent. Its base is remote then.
    #[serde(default)]
    theirs: Option<String>,
}

/// One host's notebooks as Record holds them while it shows them (and after, till what was written in them is sent):
/// each as the host last had it (was), the writes on their way, those deleted here still to be deleted there, and how
/// many writes have come back, so a listing asked for before a write came back isn't taken over what was written.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Books {
    /// The host's key (HERE for this machine's own host process).
    pub key: String,
    pub books: Vec<Notebook>,
    was: BTreeMap<String, (String, BTreeMap<String, String>)>,
    #[serde(flatten, with = "history_file")]
    attempted: BTreeMap<String, History>,
    #[serde(default)]
    refused: BTreeMap<String, BTreeMap<String, Refusal>>,
    #[serde(skip)]
    retry: BTreeMap<String, (u32, std::time::Instant, Option<BTreeMap<String, String>>)>,
    #[serde(skip)]
    preparing: BTreeMap<String, Option<History>>,
    #[serde(skip)]
    sending: BTreeSet<String>,
    dropping: BTreeSet<String>,
    /// Those deleted here that their host kept, by name: listed again, marked till that row's picked (looked_at) or they're
    /// deleted again.
    #[serde(default)]
    undeleted: BTreeMap<String, String>,
    #[serde(skip)]
    writes: u64,
}

/// A change to send, the notebook's id, and what it'll be once the host's taken it (its name and pages).
pub struct Outgoing {
    pub id: String,
    pub change: NotebookChange,
    pub previous: Option<History>,
    pub now: Option<(String, BTreeMap<String, String>)>,
}

impl Books {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn restore(path: &std::path::Path) -> std::io::Result<(Vec<Self>, Option<std::path::PathBuf>)> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((vec![], None)),
            Err(e) => return Err(e),
        };
        if let Ok(books) = serde_json::from_slice(&bytes) {
            return Ok((books, None));
        }
        let aside = path.with_extension(format!("unreadable-{}.json", jiff::Timestamp::now().as_nanosecond()));
        std::fs::rename(path, &aside)?;
        Ok((vec![], Some(aside)))
    }

    #[cfg(test)]
    fn attempting(&mut self, o: &Outgoing) {
        if let Some(Some(changes)) = &o.change.pages { self.dispatched(&o.id, changes); }
    }

    pub fn prepare(&mut self, id: &str, changes: &BTreeMap<String, Option<String>>) {
        self.preparing.insert(id.into(), self.attempted.get(id).cloned());
        self.dispatched(id, changes);
    }

    fn dispatched(&mut self, id: &str, changes: &BTreeMap<String, Option<String>>) {
        for (page, value) in changes {
            let Some(text) = value else { continue };
            match self.attempted.entry(id.into()).or_default().entry(page.clone()) {
                Entry::Occupied(mut sent) => sent.get_mut().push(text),
                Entry::Vacant(first) => { first.insert(Revisions { latest: text.clone(), ..Default::default() }); }
            }
        }
        // (the page with the most of them gives up its oldest first)
        let mut kept: usize = self.attempted.values().flat_map(BTreeMap::values).map(Revisions::size).sum();
        while kept > HISTORY {
            let Some(most) = self.attempted.values_mut().flat_map(BTreeMap::values_mut).max_by_key(|r| r.size()) else { break };
            kept -= most.size();
            most.forget_oldest();
            kept += most.size();
        }
    }

    pub fn failure(&mut self, id: &str, sent: Option<&BTreeMap<String, String>>, failure: &Failure) {
        if matches!(failure, Failure::Local) && let Some(previous) = self.preparing.remove(id) {
            match previous {
                Some(history) => { self.attempted.insert(id.into(), history); }
                None => { self.attempted.remove(id); }
            }
        }
        if matches!(failure, Failure::Refused(..)) && sent.is_none() && self.dropping.remove(id) {
            let name = self.was.get(id).map(|(name, _)| name.clone()).unwrap_or_default();
            self.undeleted.insert(id.into(), name);
            // (it's back as its host has it: nothing sent of it before is still to be, or a page of the same name made
            // there since would be taken for one deleted here)
            self.attempted.remove(id);
            self.refused.remove(id);
            self.retry.remove(id);
            return;
        }
        if let (Failure::Refused(why, pages), Some(sent)) = (failure, sent) {
            for page in pages {
                let text = if page.is_empty() { self.find(id).map(|n| n.name.clone()) } else { sent.get(page).cloned() };
                self.refused.entry(id.into()).or_default().insert(page.clone(), Refusal {
                    text, reason: why.clone(), observed: false, remote: None, theirs: None,
                });
            }
        }
        let count = self.retry.get(id).map_or(1, |(count, ..)| (count + 1).min(6));
        self.retry.insert(id.into(), (count, std::time::Instant::now() + std::time::Duration::from_secs(5 << count), sent.cloned()));
    }

    // An empty page key represents a notebook rename, never a document.
    pub fn review_text(&self, id: &str, page: &str) -> Option<&String> {
        let n = self.find(id)?;
        if page.is_empty() { Some(&n.name) } else { n.pages.get(page) }
    }

    pub fn refusal(&self, id: &str, page: &str) -> Option<&str> {
        let r = self.refused.get(id)?.get(page)?;
        (r.theirs.is_some() || self.review_text(id, page) == r.text.as_ref()).then_some(&r.reason)
    }

    /// Deletions and renames have no page row. Closed books also need a mark.
    pub fn book_refusal(&self, id: &str, visible_pages: &[String]) -> Option<&str> {
        self.refused.get(id)?.keys().find_map(|page| {
            if !page.is_empty() && self.review_text(id,page).is_some() && visible_pages.contains(page) { return None; }
            self.refusal(id,page)
        })
    }

    /// A notebook that was deleted here and its host kept, said; host: what the window calls it.
    pub fn undeleted(&self, id: &str, host: &str) -> Option<String> {
        let name = self.undeleted.get(id).filter(|name| !name.is_empty())?;
        Some(crate::copy::say("hosts.not_deleted", &[("host", host.into()), ("name", name.as_str().into())]))
    }

    /// The notebook's row is picked: that it's still there is known.
    pub fn looked_at(&mut self, id: &str) {
        self.undeleted.remove(id);
    }

    /// What a notebook's row is marked with, called label there, if anything of it was refused that isn't marked on one
    /// of the pages listed.
    pub fn mark(&self, id: &str, label: &str, host: &str, visible_pages: &[String]) -> Option<String> {
        self.undeleted(id, host).or_else(|| self.book_refusal(id, visible_pages).map(|why| unsent_mark(label, why)))
    }

    /// What's said as the app starts with changes here its host hasn't taken: what was refused and isn't marked on a row
    /// (marked: whether a notebook's is), or else that the rest is still to be sent; None if marks say it all.
    pub fn launch_notice(&self, host: &str, marked: impl Fn(&str) -> bool) -> Option<String> {
        let hidden = self.pending_ids().filter(|id| !marked(id)).find_map(|id| {
            let refused = |why: &str| crate::copy::say("hosts.pending_refused", &[("host", host.into()), ("why", why.into())]);
            self.undeleted(id, host).or_else(|| self.book_refusal(id, &[]).map(refused))
        });
        let waits = |id: &String| {
            let pages = self.review_pages(id);
            self.dropping.contains(id) || self.dirty(id) && (pages.is_empty() || pages.iter().any(|p| self.refusal(id, p).is_none()))
        };
        hidden.or_else(|| self.pending_ids().any(waits).then(|| crate::copy::say("hosts.pending_notes", &[("host", host.into())])))
    }

    /// A page typed in: text now, made from given. If the page has become another meanwhile (the host's was taken in) and
    /// its box hadn't got that yet, what was typed goes into that, and where it's about the same lines, those are to be
    /// decided (conflict).
    pub fn typed(&mut self, id: &str, page: &str, given: &str, text: String) {
        let Some(here) = self.books.iter_mut().find(|n| n.id == id).map(|n| n.pages.entry(page.to_owned()).or_default())
        else { return };
        if here == given {
            *here = text;
            return self.follow(id);
        }
        let refused = self.refused.entry(id.to_owned()).or_default();
        let r = refused.remove(page);
        let theirs = markdown_page::merge_over(given, r.as_ref().and_then(|r| r.theirs.as_ref()).unwrap_or(here), &text);
        *here = markdown_page::merge_over(given, &text, here);
        refused.insert(page.to_owned(), Refusal {
            text: Some(here.clone()),
            reason: r.map_or_else(|| crate::copy::say("hosts.page_conflict", &[("page", page.into())]), |r| r.reason),
            observed: true,
            remote: self.was.get(id).and_then(|(_, base)| base.get(page)).cloned(),
            theirs: Some(theirs),
        });
        self.follow(id);
    }

    /// The host's changes to a page to be decided: what was written there and here on the same lines, each as what it'd
    /// make of the page here.
    pub fn conflict(&self, id: &str, page: &str) -> Vec<Proposal> {
        let theirs = self.refused.get(id).and_then(|r| r.get(page)?.theirs.as_ref());
        let ours = self.find(id).and_then(|n| n.pages.get(page));
        ours.zip(theirs).map(|(ours, theirs)| markdown_page::changes(ours, theirs)).unwrap_or_default()
    }

    /// A notebook's pages with changes to decide.
    pub fn conflicts(&self, id: &str) -> Vec<String> {
        let pages = self.refused.get(id).into_iter().flatten().filter(|(_, r)| r.theirs.is_some());
        pages.map(|(page, _)| page.clone()).collect()
    }

    /// One of a page's changes (conflict's) rejected: what's written here stays. (One accepted is put in the page.)
    pub fn keep_ours(&mut self, id: &str, page: &str, change: &Proposal) {
        self.follow(id);
        let mut proposals = self.conflict(id, page);
        proposals.retain(|p| (p.start, &p.old, &p.new) != (change.start, &change.old, &change.new));
        let Some(kept) = self.find(id).and_then(|n| n.pages.get(page)).cloned() else { return };
        if let Some(r) = self.refused.get_mut(id).and_then(|r| r.get_mut(page)).filter(|r| r.theirs.is_some()) {
            r.theirs = Some(Tracked { kept, proposals }.written());
        }
        self.follow(id);
    }

    /// The pages refused as listed now: where both changed other lines, both's; the same lines, ours, with the host's to
    /// be decided. Its text there is what ours is made from from here on.
    fn compare(&mut self, listed: &Notebook) {
        let id = &listed.id;
        if self.sending.contains(id) { return; }
        self.follow(id);
        let Some(refused) = self.refused.get_mut(id) else { return };
        let Some(ours) = self.books.iter_mut().find(|n| n.id == *id) else { return };
        let Some((_, base)) = self.was.get_mut(id) else { return };
        for (page, r) in refused.iter_mut().filter(|(page, _)| !page.is_empty()) {
            let (Some(there), Some(here)) = (listed.pages.get(page), ours.pages.get_mut(page)) else { continue };
            let from = base.get(page).cloned().unwrap_or_default();
            if *there == from { continue; }
            let theirs = markdown_page::merge_over(&from, there, r.theirs.as_ref().unwrap_or(here));
            *here = markdown_page::merge_over(&from, here, there);
            base.insert(page.clone(), there.clone());
            if let Some(sent) = self.attempted.get_mut(id) { sent.remove(page); }
            *r = Refusal { text: Some(here.clone()), reason: std::mem::take(&mut r.reason), observed: true, remote: Some(there.clone()), theirs: Some(theirs) };
        }
        self.follow(id);
    }

    /// What's written in a page with changes to decide is written in the host's side of it too, so only those are left
    /// to decide; once none is, the page is sent.
    fn follow(&mut self, id: &str) {
        let Some(refused) = self.refused.get_mut(id) else { return };
        let ours = self.books.iter().find(|n| n.id == id);
        let mut base = self.was.get_mut(id).map(|(_, base)| base);
        let undecided = refused.len();
        refused.retain(|page, r| {
            let Some(theirs) = &mut r.theirs else { return true };
            let Some(here) = ours.and_then(|n| n.pages.get(page)) else {
                // (deleted here, or named another, undecided: from the page as it was here, so its host, whose page
                // that never was, doesn't delete its own)
                if let (Some(base), Some(text)) = (&mut base, r.text.take()) { base.insert(page.clone(), text); }
                return false;
            };
            if let Some(before) = r.text.replace(here.clone()).filter(|before| before != here) {
                *theirs = markdown_page::merge_over(&before, theirs, here);
            }
            here != theirs && base.as_ref().and_then(|base| base.get(page)) != Some(here)
        });
        if refused.len() != undecided { self.retry.remove(id); }
    }

    pub fn review_pages(&self, id: &str) -> Vec<String> {
        let Some(n) = self.find(id) else { return vec![] };
        let mut pages: BTreeSet<_> = n.pages.iter().filter(|(p, t)| {
            self.was.get(id).and_then(|(_, base)| base.get(*p)) != Some(*t)
                || self.attempted.get(id).is_some_and(|sent| sent.contains_key(*p))
        }).map(|(p, _)| p.clone()).collect();
        if let Some((name, base)) = self.was.get(id) {
            if name != &n.name || self.attempted.get(id).is_some_and(|m| m.contains_key("")) { pages.insert(String::new()); }
            pages.extend(base.keys().filter(|p| !n.pages.contains_key(*p)).cloned());
        }
        pages.into_iter().collect()
    }

    pub fn can_discard(&self, id: &str, page: &str, reviewed: &Option<String>) -> bool {
        !self.sending.contains(id) && self.refusal(id, page).is_some()
            && self.review_text(id, page) == reviewed.as_ref()
    }

    pub fn menu_discard(&self, id: &str, page: &str, active: (&str, Option<&String>),
                        reviewed: Option<&(String, String, String, Option<String>)>) -> bool {
        active.0 == self.key && active.1.is_some_and(|current| current == id)
            && reviewed.is_some_and(|(k, i, p, text)|
                k == &self.key && i == id && p == page && self.can_discard(id, page, text))
    }

    pub fn discard_page(&mut self, id: &str, page: &str) -> bool {
        if self.sending.contains(id) || self.refusal(id, page).is_none() { return false; }
        let original = self.was.get(id).and_then(|(name, pages)| if page.is_empty() { Some(name) } else { pages.get(page) }).cloned();
        if let Some(n) = self.find_mut(id) {
            match original {
                Some(t) if page.is_empty() => n.name = t,
                Some(t) => { n.pages.insert(page.to_owned(), t); }
                None => { n.pages.remove(page); }
            }
        }
        if let Some(sent) = self.attempted.get_mut(id) {
            sent.remove(page);
            if sent.is_empty() { self.attempted.remove(id); }
        }
        if let Some(refused) = self.refused.get_mut(id) { refused.remove(page); }
        self.retry.remove(id);
        true
    }

    pub fn changed_page(&self, id: &str) -> Option<String> {
        let original = self.was.get(id);
        self.find(id)?.pages.iter().find(|(page, text)| {
            original.and_then(|(_, pages)| pages.get(*page)) != Some(*text)
        }).map(|(page, _)| page.clone())
    }

    pub fn pending_ids(&self) -> impl Iterator<Item = &String> {
        let kept = self.undeleted.keys().filter(|id| !(self.has(id) && self.dirty(id)));
        self.dropping.iter().chain(kept).chain(self.books.iter().filter(|n| self.dirty(&n.id)).map(|n| &n.id))
    }

    pub fn sending(&self) -> bool {
        !self.sending.is_empty()
    }

    /// Keep only outstanding notebooks and their merge bases. A new process has no in-flight requests.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn keep<'a>(path: &std::path::Path, hosts: impl Iterator<Item = &'a Self>) -> std::io::Result<bool> {
        Self::persist(path, &Self::pending(hosts))
    }

    pub fn pending<'a>(hosts: impl Iterator<Item = &'a Self>) -> Vec<Self> {
        let mut pending = Vec::new();
        for host in hosts.filter(|h| h.unsent()) {
            let mut save = Self::new(&host.key);
            save.dropping = host.dropping.clone();
            save.undeleted = host.undeleted.clone();
            // (by name, should the host keep it)
            for (id, (name, _)) in host.was.iter().filter(|(id, _)| host.dropping.contains(*id)) {
                save.was.insert(id.clone(), (name.clone(), BTreeMap::new()));
            }
            save.attempted = host.attempted.clone();
            save.refused = host.refused.clone();
            for book in host.books.iter().filter(|n| host.dirty(&n.id)) {
                save.books.push(book.clone());
                if let Some(base) = host.was.get(&book.id) {
                    save.was.insert(book.id.clone(), base.clone());
                }
            }
            pending.push(save);
        }
        pending
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn persist(path: &std::path::Path, pending: &[Self]) -> std::io::Result<bool> {
        if pending.is_empty() {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => return Ok(false),
            }
        }
        super::store::write_whole(path, &serde_json::to_vec(&pending)?, Some(0o600))?;
        Ok(true)
    }

    pub fn new(key: &str) -> Self {
        Self { key: key.to_owned(), ..Default::default() }
    }

    pub fn find(&self, id: &str) -> Option<&Notebook> {
        self.books.iter().find(|n| n.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Notebook> {
        self.books.iter_mut().find(|n| n.id == id)
    }

    pub fn has(&self, id: &str) -> bool {
        self.find(id).is_some()
    }

    /// What a listing asked for now is stamped with (took drops it if a write came back meanwhile).
    pub fn stamp(&self) -> u64 {
        self.writes
    }

    /// A page made empty here only (a link's page opened): not a change, as it's never sent.
    fn same(was: &BTreeMap<String, String>, now: &BTreeMap<String, String>) -> bool {
        let kept = |p: &BTreeMap<String, String>, other: &BTreeMap<String, String>| -> BTreeMap<String, String> {
            p.iter().filter(|(k, v)| !v.is_empty() || other.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        kept(was, now) == kept(now, was)
    }

    /// Made here and not yet named (New, its name being asked): not sent till it is.
    fn unnamed(n: &Notebook) -> bool {
        n.fresh && n.pages.values().all(|t| t.trim().is_empty())
    }

    /// Whether a notebook has anything here its host hasn't taken.
    pub fn dirty(&self, id: &str) -> bool {
        if self.sending.contains(id) || self.dropping.contains(id) || self.attempted.get(id).is_some_and(|p| !p.is_empty()) {
            return true;
        }
        let Some(n) = self.find(id) else { return false };
        match self.was.get(id) {
            None => !Self::unnamed(n),
            Some((name, pages)) => *name != n.name || !Self::same(pages, &n.pages),
        }
    }

    /// Whether anything here is still to reach the host.
    pub fn unsent(&self) -> bool {
        !self.dropping.is_empty() || !self.undeleted.is_empty() || !self.sending.is_empty() || self.books.iter().any(|n| self.dirty(&n.id))
    }

    /// The host's listing taken in, unless a write came back since it was asked for (stamp: then false, and it's
    /// to be asked for again). A notebook with changes here not yet taken there keeps them; one deleted here stays
    /// gone; one made here, or the one shown (keep), stays though the host doesn't list it.
    pub fn took(&mut self, listed: Vec<Notebook>, stamp: u64, keep: Option<&str>) -> bool {
        if stamp != self.writes {
            return false;
        }
        self.undeleted.retain(|id, _| listed.iter().any(|b| b.id == *id));
        let mut books = Vec::new();
        for b in listed {
            if let Some(name) = self.undeleted.get_mut(&b.id) { name.clone_from(&b.name); }
            if self.dropping.contains(&b.id) {
                // (its name, should the host keep it: a pending file of an older build hasn't it)
                self.was.entry(b.id).or_insert_with(|| (b.name, BTreeMap::new()));
                continue;
            }
            self.compare(&b);
            if let Some(refused) = self.refused.get_mut(&b.id) {
                let old = refused.len();
                refused.retain(|page, r| {
                    if r.theirs.is_some() { return true; }
                    let remote = if page.is_empty() { Some(&b.name) } else { b.pages.get(page) };
                    if !r.observed {
                        r.observed = true;
                        r.remote = remote.cloned();
                    }
                    r.remote.as_ref() == remote
                });
                if refused.len() != old { self.retry.remove(&b.id); }
            }
            if self.dirty(&b.id) {
                if let Some(local) = self.find(&b.id) {
                    let mut pages = local.pages.clone();
                    let name = local.name.clone();
                    if !self.sending.contains(&b.id) && let Some((_, base)) = self.was.get_mut(&b.id) {
                        // Only the locally edited pages keep their old merge bases.
                        let names: BTreeSet<_> = base.keys().chain(b.pages.keys()).cloned().collect();
                        for page in names {
                            if pages.get(&page) == base.get(&page) && !self.attempted.get(&b.id).is_some_and(|p| p.contains_key(&page)) {
                                match b.pages.get(&page) {
                                    Some(text) => {
                                        pages.insert(page.clone(), text.clone());
                                        base.insert(page, text.clone());
                                    }
                                    None => { pages.remove(&page); base.remove(&page); }
                                }
                            }
                        }
                    }
                    books.push(Notebook { pages, name, ..b });
                    continue;
                }
            }
            self.was.insert(b.id.clone(), (b.name.clone(), b.pages.clone()));
            books.push(b);
        }
        for o in &self.books {
            let mine = self.dirty(&o.id) || !self.was.contains_key(&o.id) || keep == Some(o.id.as_str());
            if mine && !books.iter().any(|b| b.id == o.id) && !self.dropping.contains(&o.id) {
                books.push(o.clone());
            }
        }
        self.books = books;
        true
    }

    /// A notebook its host has (as listed) with nothing in it yet: a Bot's with no docs.
    pub fn known_empty(&mut self, n: Notebook) {
        if !self.has(&n.id) {
            self.was.insert(n.id.clone(), (n.name.clone(), BTreeMap::new()));
            self.books.push(n);
        }
    }

    /// The changes to send now, each marked on its way: a notebook deleted, made (once named), renamed, its pages
    /// written, added and deleted, each page with its text as the host had it.
    pub fn outgoing(&mut self) -> Vec<Outgoing> {
        for id in self.refused.keys().cloned().collect::<Vec<_>>() { self.follow(&id); }
        let mut out = Vec::new();
        for id in self.dropping.clone() {
            if self.sending.insert(id.clone()) {
                let change =
                    NotebookChange { id: id.clone(), name: None, pages: None, was: None, new: None, drop: Some(Some(true)) };
                out.push(Outgoing { id, change, previous: None, now: None });
            }
        }
        for n in &self.books {
            if self.sending.contains(&n.id) || !self.dirty(&n.id) {
                continue;
            }
            let had = self.was.get(&n.id);
            let (was_name, was) = had.cloned().unwrap_or_default();
            let mut pages: BTreeMap<String, Option<String>> = n
                .pages
                .iter()
                .filter(|(k, v)| was.get(*k).map_or(!v.is_empty(), |w| w != *v))
                .map(|(k, v)| (k.clone(), Some(v.clone())))
                .collect();
            pages.extend(was.keys().filter(|k| !n.pages.contains_key(*k)).map(|k| (k.clone(), None)));
            if let Some(attempted) = self.attempted.get(&n.id) {
                for page in attempted.keys().filter(|p| !p.is_empty()) {
                    pages.insert(page.clone(), n.pages.get(page).cloned());
                }
            }
            if let Some(refused) = self.refused.get_mut(&n.id) {
                refused.retain(|page, r| r.theirs.is_some() || (if page.is_empty() { Some(&n.name) } else { n.pages.get(page) }) == r.text.as_ref());
                pages.retain(|page, _| !refused.contains_key(page));
            }
            if had.is_none() && self.refused.get(&n.id).is_some_and(|r| !r.is_empty()) { continue; }
            let rename = (was_name != n.name || self.attempted.get(&n.id).is_some_and(|m| m.contains_key(""))) && !self.refused.get(&n.id).is_some_and(|r| r.contains_key(""));
            if pages.is_empty() && !rename { continue; }
            // (those held back stay as the host has them)
            let mut now = (n.name.clone(), n.pages.clone());
            for page in self.refused.get(&n.id).into_iter().flat_map(|r| r.keys()) {
                match was.get(page) {
                    _ if page.is_empty() => now.0.clone_from(&was_name),
                    Some(text) => { now.1.insert(page.clone(), text.clone()); }
                    None => { now.1.remove(page); }
                }
            }
            if let Some((_, until, sent)) = self.retry.get(&n.id) {
                if sent.as_ref() != Some(&now.1) { self.retry.remove(&n.id); }
                else if std::time::Instant::now() < *until { continue; }
            }
            let before: BTreeMap<String, String> =
                pages.keys().filter_map(|k| was.get(k).map(|w| (k.clone(), w.clone()))).collect();
            let mut change = pages_change(n.id.clone(), pages, before);
            if had.is_none() || rename {
                change.name = Some(Some(n.name.clone()));
            }
            if had.is_none() {
                change.new = Some(Some(true));
            }
            out.push(Outgoing { id: n.id.clone(), change, previous: self.attempted.get(&n.id).cloned(), now: Some(now) });
        }
        for o in &out {
            self.sending.insert(o.id.clone());
        }
        out
    }

    pub fn received(&mut self, id: &str, now: Option<(String, BTreeMap<String, String>)>, ok: bool, accepted: &[String]) {
        if !ok && let (Some((_, sent)), Some((_, base))) = (&now, self.was.get_mut(id)) {
            for page in accepted {
                if let Some(attempted) = self.attempted.get_mut(id) { attempted.remove(page); }
                match sent.get(page) {
                    Some(text) => { base.insert(page.clone(), text.clone()); }
                    None => { base.remove(page); }
                }
            }
        }
        self.wrote(id, now, ok);
    }

    /// A write's come back: taken (the host's copy is what was sent; a delete's done), or not (sent again next time).
    pub fn wrote(&mut self, id: &str, now: Option<(String, BTreeMap<String, String>)>, ok: bool) {
        self.preparing.remove(id);
        self.sending.remove(id);
        self.writes += 1;
        if !ok {
            return;
        }
        self.retry.remove(id);
        // (those held back are still to be sent)
        if let Some(attempted) = self.attempted.get_mut(id) {
            attempted.retain(|page, _| self.refused.get(id).is_some_and(|r| r.contains_key(page)));
            if attempted.is_empty() { self.attempted.remove(id); }
        }
        match now {
            Some(now) => {
                self.was.insert(id.to_owned(), now);
            }
            None => {
                self.dropping.remove(id);
                self.was.remove(id);
            }
        }
    }

    /// A notebook deleted here: gone from the list, and from its host once it's had it (a delete of one never sent
    /// sends nothing; one whose first write is on its way is deleted once that's come back).
    pub fn delete(&mut self, id: &str) {
        self.books.retain(|n| n.id != id);
        self.undeleted.remove(id);
        if self.was.contains_key(id) || self.sending.contains(id) {
            self.dropping.insert(id.to_owned());
        }
    }

    /// The notebooks made here and never named (New, then its name not given): let go of.
    pub fn forget_unnamed(&mut self, except: Option<&str>) {
        let was = &self.was;
        self.books.retain(|n| was.contains_key(&n.id) || !Self::unnamed(n) || except == Some(n.id.as_str()));
    }
}

/// A row's mark's tip, and what a screen reader says of it: what's called label has changes its host refused.
pub fn unsent_mark(label: &str, why: &str) -> String {
    crate::copy::say("hosts.unsent_mark", &[("name", label.into()), ("why", why.into())])
}

/// What's said over the notebooks while the host whose they are can't be read: deactivated,
/// looked for still, or out of reach (and why it was, as the last try said); None while it's there. name: what the
/// window calls it.
pub fn host_said(remote: Option<&crate::hosts::Remote>, name: &str) -> Option<String> {
    match remote {
        Some(r) => r.in_the_way(name),
        None => Some(crate::copy::say("hosts.looking", &[("host", name.into())])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bots_name_without_its_suffix() {
        let book = |id: &str| WireNotebook { id: Some(Some(id.into())), name: Some("Juniper (Bot)".into()), pages: None };
        assert!(notebook(WireNotebook { id: None, name: None, pages: None }).is_none());
        let n = notebook(book("bot:abc")).unwrap();
        assert_eq!(bot_name(&n), "Juniper");
        assert!(is_bot_book(&n.id) && !is_bot_book("acme"));
    }

    #[test]
    fn sub_bots_under_their_starter() {
        let book = |id: &str| notebook(WireNotebook { id: Some(Some(format!("bot:{id}"))), name: None, pages: None }).unwrap();
        // (e has no docs yet: listed after those that have, under its starter)
        let mut books = vec![book("a"), book("b"), book("c"), book("d")];
        // (a host's own notebook: not a Bot's)
        books.push(notebook(WireNotebook { id: Some(Some("acme".into())), name: None, pages: None }).unwrap());
        let s = |id: &str, parent: Option<&str>| BotSession {
            id: id.into(),
            name: id.to_uppercase(),
            picture: None,
            parent: parent.map(String::from),
        };
        // (c under a, b under c; d's starter isn't a Bot here: at the top)
        let rows =
            tree(&books, &[s("a", None), s("b", Some("c")), s("c", Some("a")), s("d", Some("zz")), s("e", Some("a"))]);
        let got: Vec<(&str, usize)> = rows.iter().map(|r| (r.session.as_str(), r.depth)).collect();
        assert_eq!(got, vec![("a", 0), ("c", 1), ("b", 2), ("e", 1), ("d", 0)]);
    }

    fn nb(id: &str, pages: &[(&str, &str)]) -> Notebook {
        let mut n = Notebook::new(id);
        n.id = id.into();
        n.fresh = false;
        n.pages = pages.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        n
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn pending_survives_truncation_kill_refusal_and_missing_notebook() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pending.json");
        std::fs::write(&path, b"[{").unwrap();
        let (empty, bad) = Books::restore(&path).unwrap();
        assert!(empty.is_empty());
        assert_eq!(std::fs::read(bad.unwrap()).unwrap(), b"[{");
        let mut b = Books::new("remote");
        b.took(vec![nb("a", &[("Home", "original")])], 0, None);
        b.books[0].pages.insert("Home".into(), "unsent".into());
        let o = b.outgoing().pop().unwrap();
        b.attempting(&o);
        Books::keep(&path, [&b].into_iter()).unwrap();
        drop(b); // No exit handler.
        for _ in 0..2 {
            let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
            let o = b.outgoing().pop().unwrap();
            b.wrote("a", o.now, false);
            b.took(vec![], b.stamp(), None);
            assert_eq!(b.books[0].pages["Home"], "unsent");
            assert!(Books::keep(&path, [&b].into_iter()).unwrap());
        }
        let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
        assert_eq!(b.changed_page("a").as_deref(), Some("Home"));
        let o = b.outgoing().pop().unwrap();
        assert!(!b.discard_page("a","Home"));
        b.wrote("a", o.now, true);
        assert!(!Books::keep(&path, [&b].into_iter()).unwrap());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn applied_without_ack_then_edited_again_uses_the_actual_host_base() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pending.json");
        let mut b = Books::new("remote");
        b.took(vec![nb("a", &[("Home", "Meet at")])], 0, None);
        b.books[0].pages.insert("Home".into(), "Meet at 3pm".into());
        let o = b.outgoing().pop().unwrap();
        b.attempting(&o);
        let mut remote = vec![baude_notesync::Book {
            id: "a".into(), pages: Some(o.now.unwrap().1), ..Default::default()
        }];
        b.books[0].pages.insert("Home".into(), "Meet at 4pm".into());
        Books::keep(&path, [&b].into_iter()).unwrap();
        let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
        let mut next = b.outgoing().pop().unwrap();
        advance_base(&mut next.change, &next.previous.unwrap(), remote[0].pages());
        baude_notesync::apply_changes(&mut remote, &[next.change]);
        assert_eq!(remote[0].pages()["Home"], "Meet at 4pm");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn restart_retries_the_latest_text_and_preserves_its_merge_base() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pending.json");
        let mut b = Books::new("remote");
        b.took(vec![nb("a", &[("Home", "old")]), nb("b", &[("Home", "private")])], 0, None);
        b.books[0].pages.insert("Home".into(), "first".into());
        let first = b.outgoing().pop().unwrap();
        b.books[0].pages.insert("Home".into(), "latest".into());
        assert!(Books::keep(&path, [&b].into_iter()).unwrap());
        let mut recovered: Vec<Books> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut retry = recovered.pop().unwrap();
        assert_eq!(retry.books.len(), 1);
        assert!(!retry.sending());
        retry.took(vec![], 0, None);
        assert_eq!(retry.was["a"].1["Home"], "old");
        let next = retry.outgoing().pop().unwrap();
        assert_eq!(next.now.as_ref().unwrap().1["Home"], "latest");
        retry.wrote("a", next.now, true);
        assert!(!Books::keep(&path, [&retry].into_iter()).unwrap());
        assert!(!path.exists());
        b.wrote("a", first.now, true);
        assert_eq!(b.outgoing().pop().unwrap().now.unwrap().1["Home"], "latest");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn one_conflicted_page_does_not_hold_other_pages_back() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pending.json");
        let mut b = Books::new("remote");
        let id = "bot:studio";
        b.took(vec![nb(id, &[("A","old"),("B","old"),("C","old")])], 0, None);
        b.books[0].pages.insert("A".into(),"mine".into());
        b.books[0].pages.insert("B".into(),"accepted".into());
        let o = b.outgoing().pop().unwrap();
        b.received(id, o.now, false, &["B".into()]);
        Books::keep(&path, [&b].into_iter()).unwrap();
        let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
        b.took(vec![nb(id, &[("A","theirs"),("B","accepted"),("C","fresh")])], 0, None);
        assert_eq!(b.books[0].pages["C"], "fresh");
        let pages = b.outgoing().pop().unwrap().change.pages.flatten().unwrap();
        assert_eq!(pages, BTreeMap::from([("A".into(),Some("mine".into()))]));
        b.wrote(id, None, false);
        assert!(!b.discard_page(id,"A"));
        let sent = b.books[0].pages.clone();
        b.failure(id, Some(&sent), &Failure::Refused("changed".into(),vec!["A".into()]));
        assert!(b.discard_page(id,"A"));
        assert!(!b.unsent());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn lost_then_offline_then_reverted_or_edited() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending");
        for id in ["bot:test", "ordinary"] {
            for last in ["Meet at", "Meet at 5pm"] {
                for attempts in [1, 4] {
                    let mut b = Books::new("remote");
                    b.took(vec![nb(id,&[("Home","Meet at")])],0,None);
                    for i in 0..attempts {
                        b.books[0].pages.insert("Home".into(),format!("Meet at {}pm",3+i));
                        let o = b.outgoing().pop().unwrap();
                        b.attempting(&o);
                        b.wrote(id,o.now,false);
                    }
                    b.books[0].pages.insert("Home".into(),"Meet at 4pm".into());
                    let offline = b.outgoing().pop().unwrap();
                    // retry_base failed, so no dispatch.
                    b.failure(id,Some(&offline.now.as_ref().unwrap().1),&Failure::Connection("offline".into()));
                    b.wrote(id,offline.now,false);
                    assert!(b.outgoing().is_empty());
                    assert_eq!(b.attempted[id]["Home"].texts().count(), attempts);
                    b.books[0].pages.insert("Home".into(),last.into());
                    assert!(!b.outgoing().is_empty());
                    assert!(Books::keep(&path,[&b].into_iter()).unwrap());
                    let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
                    let mut o = b.outgoing().pop().unwrap();
                    let current = BTreeMap::from([("Home".into(),"Meet at 3pm".to_owned())]);
                    advance_base(&mut o.change,&o.previous.unwrap(),&current);
                    let base = o.change.was.flatten().unwrap();
                    let pages = o.change.pages.flatten().unwrap();
                    let edit = pages["Home"].as_deref().unwrap();
                    assert_eq!(base["Home"],current["Home"]);
                    let result = if is_bot_book(id) {
                        baude_notesync::clean_merge(&base["Home"],&current["Home"],edit).unwrap()
                    } else { baude_notesync::merge3(&base["Home"],&current["Home"],edit) };
                    assert_eq!(result,last);
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn refused_creation_survives_and_review_is_scoped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending");
        let mut b = Books::new("remote");
        b.books.push(nb("a",&[("Home","mine")]));
        let o = b.outgoing().pop().unwrap();
        b.attempting(&o);
        let text = Some("mine".to_owned());
        assert!(!b.can_discard("a","Home",&text));
        b.failure("a",Some(&o.now.as_ref().unwrap().1),&Failure::Refused("missing".into(),vec!["Home".into()]));
        b.wrote("a",o.now,false);
        Books::keep(&path,[&b].into_iter()).unwrap();
        let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
        assert!(b.outgoing().is_empty());
        assert!(b.can_discard("a","Home",&text));
        assert!(!b.can_discard("a","Home",&None));
        assert!(b.unsent());
        b.took(vec![nb("a",&[("Home","old")])],0,None);
        assert!(b.outgoing().is_empty());
        b.took(vec![nb("a",&[("Home","changed")])],0,None);
        assert!(!b.outgoing().is_empty());
    }

    #[test]
    fn rename_back_is_clean_and_deletion_can_be_reviewed() {
        let mut b = Books::new("remote");
        b.took(vec![nb("a",&[("Plan","old")])],0,None);
        b.books[0].name = "renamed".into();
        let o = b.outgoing().pop().unwrap();
        b.attempting(&o);
        b.wrote("a",o.now,false);
        assert_eq!(b.review_pages("a"),vec![""]);
        b.books[0].name = "a".into();
        assert!(!b.unsent());
        b.books[0].pages.clear();
        b.failure("a",Some(&BTreeMap::new()),&Failure::Refused("missing".into(),vec!["Plan".into()]));
        assert_eq!(b.review_pages("a"),vec!["Plan"]);
        assert!(b.can_discard("a","Plan",&None));
        assert!(b.discard_page("a","Plan"));
        assert!(!b.unsent());
    }

    #[test]
    fn history_reads_both_old_forms_and_caps_unique_revisions() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct MainBooks {
            key: String,
            books: Vec<Notebook>,
            was: BTreeMap<String, (String, BTreeMap<String, String>)>,
            #[serde(default)]
            attempted: BTreeMap<String, BTreeMap<String, Vec<String>>>,
            #[serde(default)]
            refused: BTreeMap<String, BTreeMap<String, Refusal>>,
            dropping: BTreeSet<String>,
        }
        let mut b = Books::new("remote");
        b.books.push(nb("a",&[("Home","draft")]));
        let text = |i| format!("{i}{}", "x".repeat(100_000));
        for i in 0..6 {
            let change = BTreeMap::from([("Home".into(), Some(text(i)))]);
            b.dispatched("a", &change);
            b.dispatched("a", &change);
        }
        let file = tempfile::tempdir().unwrap();
        let path = file.path().join("pending.json");
        Books::keep(&path,[&b].into_iter()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let mut main = serde_json::from_slice::<Vec<MainBooks>>(&bytes).unwrap();
        assert_eq!(main[0].books[0].pages["Home"], "draft");
        assert_eq!(main[0].attempted["a"]["Home"], vec![text(5)]);
        let restored = Books::restore(&path).unwrap().0.pop().unwrap();
        let r = &restored.attempted["a"]["Home"];
        assert_eq!(r.texts().collect::<Vec<_>>(), (0..6).rev().map(text).collect::<Vec<_>>());
        assert!(r.hashes.is_empty() && r.size() < 1000);
        main[0].attempted.get_mut("a").unwrap().insert("Home".into(),vec!["first".into(),"last".into()]);
        std::fs::write(&path,serde_json::to_vec(&main).unwrap()).unwrap();
        let restored = Books::restore(&path).unwrap().0.pop().unwrap();
        assert_eq!(restored.attempted["a"]["Home"].texts().collect::<Vec<_>>(),["last","first"]);
        let mut data = serde_json::to_value(&restored).unwrap();
        data["attempted"]["a"]["Home"] = "first".into();
        assert_eq!(serde_json::from_value::<Books>(data).unwrap().attempted["a"]["Home"].texts().collect::<Vec<_>>(),["first"]);
    }

    /// A long page's write merged on its host, the reply lost, and more sent after it that never got there: taken back
    /// here, it's taken back there, and what the host has beside it stays.
    #[test]
    fn a_long_pages_merged_write_is_known_however_many_were_sent_since() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending");
        let page = |head: &str, meet: &str| format!("{head}\n{}{meet}\n", "a line of the page\n".repeat(6000));
        for last in ["Meet", "Meet 9pm"] {
            let mut b = Books::new("remote");
            b.took(vec![nb("a",&[("Home",&page("plan","Meet"))])],0,None);
            for hour in 3..9 {
                b.books[0].pages.insert("Home".into(),page("plan",&format!("Meet {hour}pm")));
                let out = b.outgoing().pop().unwrap();
                b.attempting(&out);
                b.wrote("a",out.now,false);
            }
            b.books[0].pages.insert("Home".into(),page("plan",last));
            Books::keep(&path,[&b].into_iter()).unwrap();
            let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
            let mut out = b.outgoing().pop().unwrap();
            let host = BTreeMap::from([("Home".into(),page("revised","Meet 3pm"))]);
            advance_base(&mut out.change,&out.previous.unwrap(),&host);
            assert!(out.change.was.flatten().unwrap() == host);
            assert!(out.change.pages.flatten().unwrap()["Home"] == Some(page("revised",last)));
        }
    }

    /// Many long pages rewritten whole at each of many sends that fail: what's kept of the earlier ones stays within its
    /// bounds, and the last sent and the drafts are all there.
    #[test]
    fn whats_kept_of_failed_sends_is_bounded() {
        let mut b = Books::new("remote");
        let text = |page: usize, n: usize| format!("{page} {n} ").repeat(12_000);
        for n in 0..6 {
            let pages = (0..40).map(|page| (page.to_string(), Some(text(page,n)))).collect();
            b.dispatched("a",&pages);
        }
        let kept = b.attempted["a"].values().map(Revisions::size).sum::<usize>();
        assert!(kept <= HISTORY, "{kept}");
        for (page, r) in &b.attempted["a"] {
            let page = page.parse().unwrap();
            assert_eq!(r.latest, text(page,5));
            assert!((0..6).all(|n| r.contains(&text(page,n))));
        }
    }

    #[test]
    fn merged_older_attempt_survives_a_later_failed_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending");
        for last in ["Meet 5pm", "Meet"] {
            let mut b = Books::new("remote");
            b.took(vec![nb("a",&[("Home","plan\nMeet")])],0,None);
            let host = BTreeMap::from([("Home".into(),"revised\nMeet 3pm".to_owned())]);
            for edit in ["Meet 3pm","Meet 4pm"] {
                b.books[0].pages.insert("Home".into(),format!("plan\n{edit}"));
                let mut out = b.outgoing().pop().unwrap();
                if let Some(previous) = &out.previous {
                    advance_base(&mut out.change,previous,&host);
                    assert_eq!(out.change.pages.as_ref().unwrap().as_ref().unwrap()["Home"].as_deref(),Some("revised\nMeet 4pm"));
                }
                b.attempting(&out);
                b.wrote("a",out.now,false);
            }
            b.books[0].pages.insert("Home".into(),format!("plan\n{last}"));
            Books::keep(&path,[&b].into_iter()).unwrap();
            let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
            let mut out = b.outgoing().pop().unwrap();
            advance_base(&mut out.change,&out.previous.unwrap(),&host);
            assert_eq!(out.change.was.flatten().unwrap(),host);
            assert_eq!(out.change.pages.flatten().unwrap()["Home"],Some(format!("revised\n{last}")));
        }
    }

    #[test]
    fn notebook_marks_survive_relaunch_and_clear_on_discard_or_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending");
        for page in ["","Plan"] {
            let mut b = Books::new("remote");
            b.took(vec![nb("a",&[("Plan","old")])],0,None);
            if page.is_empty() { b.books[0].name = "changed".into(); }
            else { b.books[0].pages.clear(); }
            let sent = b.books[0].pages.clone();
            b.failure("a",Some(&sent),&Failure::Refused("missing".into(),vec![page.into()]));
            Books::keep(&path,[&b].into_iter()).unwrap();
            let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
            assert_eq!(b.book_refusal("a",&[]),Some("missing"));
            assert!(b.discard_page("a",page));
            assert_eq!(b.book_refusal("a",&[]),None);
        }
        let mut b = Books::new("remote");
        b.took(vec![nb("a",&[("Plan","old")])],0,None);
        b.books[0].pages.insert("Plan".into(),"mine".into());
        let sent = b.books[0].pages.clone();
        b.failure("a",Some(&sent),&Failure::Refused("conflict".into(),vec!["Plan".into()]));
        assert_eq!(b.book_refusal("a",&["Plan".into()]),None);
        assert!(b.refusal("a","Plan").is_some());
        b.books[0].pages.insert("Plan".into(),"resolved".into());
        let o = b.outgoing().pop().unwrap();
        b.wrote("a",o.now,true);
        assert!(b.refusal("a","Plan").is_none());
        assert!(b.book_refusal("a",&[]).is_none());
    }

    /// A notebook deleted here that its host keeps: listed again, marked, over a restart too; not deleted again by
    /// itself, and as it was once it's opened or deleted again.
    #[test]
    fn a_notebook_its_host_wont_delete_is_back_with_a_mark() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending");
        let listed = || vec![nb("a",&[("Plan","old")]), nb("b",&[("Plan","old")])];
        for then in ["opened", "again", "gone"] {
            let mut b = Books::new("remote");
            b.took(listed(),0,None);
            b.delete("a");
            Books::keep(&path,[&b].into_iter()).unwrap();
            let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
            let out = b.outgoing().pop().unwrap();
            assert_eq!(out.change.drop, Some(Some(true)));
            b.failure("a",None,&Failure::Refused("no".into(),vec![]));
            b.received("a",out.now,false,&[]);
            assert_eq!(b.undeleted("a","Studio").as_deref(),Some("Studio didn’t delete a."));
            assert!(b.outgoing().is_empty() && b.unsent());
            Books::keep(&path,[&b].into_iter()).unwrap();
            let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
            let said = Some("Studio didn’t delete a.".to_owned());
            assert_eq!(b.launch_notice("Studio",|_| false),said);
            assert_eq!(b.launch_notice("Studio",|id| id == "a"),None);
            b.took(listed(),b.stamp(),None);
            assert!(b.has("a"));
            assert_eq!((b.mark("a","a","Studio",&[]),b.mark("b","b","Studio",&[])),(said,None));
            match then {
                "opened" => b.looked_at("a"),
                "again" => { b.delete("a"); assert!(b.outgoing().pop().unwrap().change.drop.is_some()); continue; }
                _ => { b.took(vec![nb("b",&[("Plan","old")])],b.stamp(),None); assert!(!b.has("a")); }
            }
            assert!(!b.unsent() && b.mark("a","a","Studio",&[]).is_none() && b.outgoing().is_empty());
        }
    }

    /// A page sent before the deletion, its answer lost, is forgotten with it: one of that name made on the host since is
    /// its own, never deleted from here.
    #[test]
    fn a_page_made_on_a_host_that_kept_a_notebook_stays() {
        let mut b = Books::new("remote");
        b.took(vec![nb("a",&[("Plan","old")])],0,None);
        b.find_mut("a").unwrap().pages.insert("Trip".into(),"mine".into());
        let out = b.outgoing().pop().unwrap();
        b.attempting(&out);
        b.failure("a",out.now.as_ref().map(|(_,p)| p),&Failure::Connection("offline".into()));
        b.wrote("a",out.now,false);
        b.delete("a");
        let out = b.outgoing().pop().unwrap();
        b.failure("a",None,&Failure::Refused("no".into(),vec![]));
        b.received("a",out.now,false,&[]);
        assert_eq!(b.launch_notice("Studio",|_| false).as_deref(),Some("Studio didn’t delete a."));
        b.took(vec![nb("a",&[("Plan","old")])],b.stamp(),None);
        assert!(b.outgoing().is_empty());
        b.took(vec![nb("a",&[("Plan","old"),("Trip","theirs")])],b.stamp(),None);
        assert_eq!(b.find("a").unwrap().pages["Trip"],"theirs");
        assert!(b.outgoing().is_empty());
    }

    /// A deletion left waiting by an older build, whose file hasn't the notebook's name: it's had from the listing.
    #[test]
    fn a_deletion_an_older_build_left_is_said_by_name() {
        for listed in [true,false] {
            let mut b = Books::new("remote");
            b.dropping.insert("a".into());
            if listed { b.took(vec![nb("a",&[("Plan","old")])],0,None); }
            b.outgoing();
            b.failure("a",None,&Failure::Refused("no".into(),vec![]));
            b.received("a",None,false,&[]);
            assert_eq!(b.undeleted("a","Studio").as_deref(),listed.then_some("Studio didn’t delete a."));
            b.took(vec![nb("a",&[("Plan","old")])],b.stamp(),None);
            assert_eq!(b.undeleted("a","Studio").as_deref(),Some("Studio didn’t delete a."));
        }
    }

    /// As the app starts: what's refused and has no mark is said, or else that the rest waits; nothing if marks say it all.
    #[test]
    fn the_launch_notice_says_what_no_mark_does() {
        let mut b = Books::new("remote");
        b.took(vec![nb("a",&[("Plan","old"),("Trip","old")]),nb("b",&[("Plan","old")])],0,None);
        assert_eq!(b.launch_notice("Studio",|_| true),None);
        let refuse = |b: &mut Books, id: &str, page: &str| {
            b.find_mut(id).unwrap().pages.insert(page.into(),"mine".into());
            let sent = b.find(id).unwrap().pages.clone();
            b.failure(id,Some(&sent),&Failure::Refused("Someone else changed it.".into(),vec![page.into()]));
        };
        refuse(&mut b,"a","Plan");
        let refused = crate::copy::say("hosts.pending_refused",&[("host","Studio".into()),("why","Someone else changed it.".into())]);
        let waiting = crate::copy::say("hosts.pending_notes",&[("host","Studio".into())]);
        assert_eq!(b.launch_notice("Studio",|_| true),None);
        assert_eq!(b.launch_notice("Studio",|_| false).as_ref(),Some(&refused));
        // (one marked, another only waiting: another notebook, another page of it, a deletion)
        for wait in [
            (|b: &mut Books| { b.find_mut("b").unwrap().pages.insert("Plan".into(),"mine".into()); }) as fn(&mut Books),
            |b| { b.find_mut("b").unwrap().pages.insert("Plan".into(),"old".into()); b.find_mut("a").unwrap().pages.insert("Trip".into(),"mine".into()); },
            |b| { b.find_mut("a").unwrap().pages.insert("Trip".into(),"old".into()); b.delete("b"); },
        ] {
            wait(&mut b);
            assert_eq!(b.launch_notice("Studio",|_| true).as_ref(),Some(&waiting));
            assert_eq!(b.launch_notice("Studio",|_| false).as_ref(),Some(&refused));
        }
        // (two refused, one marked)
        b.took(vec![nb("a",&[("Plan","old"),("Trip","old")]),nb("c",&[("Plan","old")])],b.stamp(),None);
        refuse(&mut b,"c","Plan");
        assert_eq!(b.launch_notice("Studio",|id| id == "a").as_ref(),Some(&refused));
    }

    #[test]
    fn a_mark_shows_only_where_the_notebook_has_a_row() {
        let mut drawer = Drawer::<()>::default();
        drawer.rows = tree(&[],&[BotSession { id: "rain".into(), name: "Rain".into(), picture: None, parent: None }]);
        let lists = |id: &str| [(false,false),(false,true),(true,false)].map(|(bots,here)| drawer.lists(id,bots,here));
        assert_eq!(lists("trip"),[true,false,false]);
        assert_eq!(lists(SHARED_BOOK),[true,true,false]);
        assert_eq!(lists("bot:rain"),[false,false,true]);
        assert_eq!(lists("bot:gone"),[false,false,false]);
    }

    #[test]
    fn original_is_not_evidence_of_a_merge_and_local_failures_rollback() {
        let mut b = Books::new("remote");
        b.took(vec![nb("a",&[("Home","old")])],0,None);
        b.dispatched("a",&BTreeMap::from([("Home".into(),Some("old".into()))]));
        b.prepare("a",&BTreeMap::from([("Home".into(),Some("never".into()))]));
        b.failure("a",None,&Failure::Local);
        assert!(!b.attempted["a"]["Home"].contains("never"));
        b.books[0].pages.insert("Home".into(),"new".into());
        let mut o = b.outgoing().pop().unwrap();
        advance_base(&mut o.change,&o.previous.unwrap(),&BTreeMap::from([("Home".into(),"other".into())]));
        assert_eq!(o.change.was.flatten().unwrap()["Home"],"old");
    }

    #[test]
    fn lost_rename_replays_the_original_name() {
        for host_name in ["changed","a"] {
        let mut b = Books::new("remote");
        b.took(vec![nb("a",&[("Home","old")])],0,None);
        b.books[0].name = "changed".into();
        let o = b.outgoing().pop().unwrap();
        b.prepare("a",&BTreeMap::from([(String::new(),o.change.name.flatten())]));
        b.wrote("a",o.now,false);
        b.books[0].name = "a".into();
        b.took(vec![Notebook { name:host_name.into(), ..nb("a",&[("Home","old")]) }],b.stamp(),None);
        let retry = b.outgoing().pop().unwrap();
        assert_eq!(retry.change.name.flatten().as_deref(),Some("a"));
        assert!(!retry.change.pages.flatten().unwrap().contains_key(""));
        b.wrote("a",retry.now,true);
        assert!(!b.unsent());
        }
    }

    #[test]
    fn temporary_error_and_menu_gating() {
        let mut reply = NotesReply { error: Some("busy".into()), ..Default::default() };
        assert!(matches!(check_temporary("a",&reply),Err(Failure::Connection(_))));
        reply.conflicts = Some(BTreeMap::from([("a".into(),"Home".into())]));
        assert!(check_temporary("a",&reply).is_ok());
        let mut b = Books::new("remote");
        b.took(vec![nb("a",&[("Home","old")])],0,None);
        b.books[0].pages.insert("Home".into(),"mine".into());
        let sent = b.books[0].pages.clone();
        let reviewed = ("remote".into(),"a".into(),"Home".into(),Some("mine".into()));
        let id = String::from("a");
        let active = ("remote",Some(&id));
        assert!(!b.menu_discard("a","Home",active,Some(&reviewed)));
        b.failure("a",Some(&sent),&Failure::Refused("changed".into(),vec!["Home".into()]));
        assert!(!b.menu_discard("a","Home",active,None));
        assert!(!b.menu_discard("a","Home",("other",Some(&id)),Some(&reviewed)));
        assert!(b.menu_discard("a","Home",active,Some(&reviewed)));
    }

    #[test]
    fn only_a_named_acknowledgement_completes_the_write() {
        let mut reply = NotesReply::default();
        assert!(acknowledged("a", &reply).is_err());
        reply.done = Some(vec!["b".into()]);
        assert!(acknowledged("a", &reply).is_err());
        reply.done = Some(vec!["a".into()]);
        assert!(acknowledged("a", &reply).is_ok());
        reply.conflicts = Some(BTreeMap::from([("a".into(), "Plan".into())]));
        assert!(acknowledged("a", &reply).is_err());
    }

    #[test]
    fn old_host_drop_requires_a_positive_listing() {
        let mut listing = NotesReply::default();
        assert!(!absent("a", &listing));
        listing.ids = Some(vec!["a".into()]);
        assert!(!absent("a", &listing));
        listing.ids = Some(vec![]);
        assert!(absent("a", &listing));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn replay_after_the_host_merged_a_write_keeps_both_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending.json");
        for last in ["E2", "later"] {
            let mut b = Books::new("remote");
            b.took(vec![nb("bot:a", &[("Home","L1\nL2")])],0,None);
            b.books[0].pages.insert("Home".into(),"L1\nE2".into());
            let o = b.outgoing().pop().unwrap();
            b.attempting(&o);
            let host = baude_notesync::clean_merge("L1\nL2","H1\nL2","L1\nE2").unwrap();
            b.books[0].pages.insert("Home".into(),format!("L1\n{last}"));
            Books::keep(&path,[&b].into_iter()).unwrap();
            let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
            let mut retry = b.outgoing().pop().unwrap();
            advance_base(&mut retry.change,&retry.previous.unwrap(),&BTreeMap::from([("Home".into(),host.clone())]));
            let base = retry.change.was.flatten().unwrap();
            let pages = retry.change.pages.flatten().unwrap();
            let merged = baude_notesync::clean_merge(&base["Home"], &host, pages["Home"].as_ref().unwrap()).unwrap();
            assert_eq!(merged,format!("H1\n{last}"));
            b.wrote("bot:a",retry.now,true);
            assert!(!Books::keep(&path,[&b].into_iter()).unwrap());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn failed_then_lost_reply_and_revert_both_survive_the_pending_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending.json");
        for id in ["bot:test", "ordinary"] {
            for final_text in ["Meet at 5pm", "Meet at"] {
                let mut b = Books::new("remote");
                b.took(vec![nb(id,&[("Home","Meet at")])],0,None);
                b.books[0].pages.insert("Home".into(),"Meet at 3pm".into());
                let first = b.outgoing().pop().unwrap();
                b.attempting(&first);
                b.wrote(id,first.now,false);
                b.books[0].pages.insert("Home".into(),"Meet at 4pm".into());
                let second = b.outgoing().pop().unwrap();
                b.attempting(&second);
                let current = second.now.unwrap().1;
                b.books[0].pages.insert("Home".into(),final_text.into());
                b.wrote(id,None,false);
                assert!(Books::keep(&path,[&b].into_iter()).unwrap());
                let mut b = Books::restore(&path).unwrap().0.pop().unwrap();
                b.took(vec![nb(id,&[("Home","Meet at 4pm")])],0,None);
                let mut out = b.outgoing().pop().unwrap();
                advance_base(&mut out.change,&out.previous.unwrap(),&current);
                let was = out.change.was.flatten().unwrap();
                let new = out.change.pages.flatten().unwrap();
                let edit = new["Home"].as_deref().unwrap();
                let value = if is_bot_book(id) {
                    baude_notesync::clean_merge(&was["Home"],&current["Home"],edit).unwrap()
                } else {
                    baude_notesync::merge3(&was["Home"],&current["Home"],edit)
                };
                assert_eq!(value,final_text);
            }
        }
    }

    #[test]
    fn only_a_refused_unchanged_page_can_be_discarded() {
        let mut b = Books::new("remote");
        b.took(vec![nb("a",&[("Home","old"),("Plan","old")])],0,None);
        b.books[0].pages.insert("Home".into(),"new".into());
        b.books[0].pages.insert("Plan".into(),"keep".into());
        let sent = b.books[0].pages.clone();
        assert!(!b.discard_page("a","Home"));
        b.failure("a",Some(&sent),&Failure::Connection("offline".into()));
        assert!(!b.discard_page("a","Home"));
        b.failure("a",Some(&sent),&Failure::Refused("changed".into(),vec!["Home".into()]));
        assert!(b.refusal("a","Home").is_some());
        assert!(!b.discard_page("a","Plan"));
        b.retry.clear();
        let o = b.outgoing().pop().unwrap();
        assert!(!o.change.pages.flatten().unwrap().contains_key("Home"));
        b.wrote("a",o.now,true);
        assert!(b.outgoing().is_empty());
        b.books[0].pages.insert("Home".into(),"newer".into());
        assert!(!b.discard_page("a","Home"));
        assert!(!b.outgoing().is_empty());
    }

    /// The host takes what's sent, as another machine's Record or its Bots' docs do.
    fn sent_to(host: &mut Notebook, b: &mut Books, strict: bool) -> bool {
        b.retry.clear();
        for o in b.outgoing() {
            let was = o.change.was.clone().flatten().unwrap_or_default();
            for (page, text) in o.change.pages.clone().flatten().unwrap() {
                let (base, here, text) = (was[&page].clone(), host.pages[&page].clone(), text.unwrap());
                if strict && baude_notesync::clean_merge(&base, &here, &text).is_none() {
                    let sent = o.now.as_ref().map(|(_, p)| p.clone());
                    b.failure(&o.id, sent.as_ref(), &Failure::Refused("changed".into(), vec![page]));
                    b.received(&o.id, o.now, false, &[]);
                    return false;
                }
                host.pages.insert(page, baude_notesync::merge3(&base, &here, &text));
            }
            b.received(&o.id, o.now, true, &[]);
        }
        true
    }

    fn listed(host: &Notebook, b: &mut Books) {
        assert!(b.took(vec![host.clone()], b.stamp(), None));
    }

    const PAGE: &str = "a map\n\nTuesday\n\neight";

    #[test]
    fn whats_typed_before_the_hosts_page_is_shown_goes_into_it() {
        let mut host = nb("a", &[("Plan", PAGE)]);
        let mut b = Books::new("remote");
        listed(&host, &mut b);
        host.pages.insert("Plan".into(), PAGE.replace("eight", "nine"));
        listed(&host, &mut b);
        b.typed("a", "Plan", PAGE, PAGE.replace("Tuesday", "Tuesday!"));
        assert_eq!(b.was["a"].1, host.pages, "the base is what the host has");
        assert_eq!(b.books[0].pages["Plan"], PAGE.replace("Tuesday", "Tuesday!").replace("eight", "nine"));
        // (another change there, and more typed, before it's sent)
        host.pages.insert("Plan".into(), host.pages["Plan"].replace("a map", "a map, a torch"));
        listed(&host, &mut b);
        b.typed("a", "Plan", &PAGE.replace("Tuesday", "Tuesday!"), PAGE.replace("Tuesday", "Tuesday!?"));
        assert!(sent_to(&mut host, &mut b, true));
        assert_eq!(host.pages["Plan"], "a map, a torch\n\nTuesday!?\n\nnine");
        listed(&host, &mut b);
        assert_eq!(b.books[0].pages, host.pages);
        assert!(!b.unsent());
        // (the same line: neither's is lost)
        let shown = host.pages["Plan"].clone();
        host.pages.insert("Plan".into(), shown.replace("nine", "ten"));
        listed(&host, &mut b);
        b.typed("a", "Plan", &shown, shown.replace("nine", "nine!"));
        assert!(b.books[0].pages["Plan"].ends_with("nine!"));
        assert_eq!(b.conflict("a", "Plan").iter().map(|c| &*c.new).collect::<Vec<_>>(), ["ten"]);
        assert!(b.outgoing().is_empty());
    }

    /// Typed in a page put together with its host's, before its box shows that.
    #[test]
    fn whats_typed_as_a_page_is_put_together_loses_nothing() {
        let mut host = nb("bot:a", &[("Plan", "a map\n\nTuesday\n\neight\n\nfoot")]);
        let mut b = Books::new("remote");
        listed(&host, &mut b);
        let shown = "two maps\n\nThursday\n\neight\n\nfoot".to_owned();
        b.typed("bot:a", "Plan", &host.pages["Plan"].clone(), shown.clone());
        host.pages.insert("Plan".into(), "a map\n\nWednesday\n\nnine\n\nfoot".into());
        assert!(!sent_to(&mut host, &mut b, true));
        listed(&host, &mut b);
        b.typed("bot:a", "Plan", &shown, shown.replace("foot", "foot!"));
        for _ in 0..2 {
            assert_eq!(b.books[0].pages["Plan"], "two maps\n\nThursday\n\nnine\n\nfoot!");
            let change = b.conflict("bot:a", "Plan");
            assert_eq!(change.iter().map(|c| (&*c.old, &*c.new)).collect::<Vec<_>>(), [("Thursday\n", "Wednesday\n")]);
            listed(&host, &mut b);
        }
        let change = b.conflict("bot:a", "Plan").pop().unwrap();
        b.keep_ours("bot:a", "Plan", &change);
        assert!(sent_to(&mut host, &mut b, true));
        assert_eq!(host.pages["Plan"], "two maps\n\nThursday\n\nnine\n\nfoot!");
    }

    /// Decided while another page is on its way: still sent after it.
    #[test]
    fn a_page_decided_during_a_write_is_sent_next() {
        let (mut host, mut b) = clash();
        host.pages.insert("Trip".into(), "one".into());
        listed(&host, &mut b);
        b.typed("bot:a", "Trip", "one", "two".into());
        b.retry.clear();
        let out = b.outgoing().pop().unwrap();
        assert_eq!(out.change.pages.clone().flatten().unwrap().into_keys().collect::<Vec<_>>(), ["Trip"]);
        let change = b.conflict("bot:a", "Plan").pop().unwrap();
        b.keep_ours("bot:a", "Plan", &change);
        host.pages.insert("Trip".into(), "two".into());
        b.received("bot:a", out.now, true, &[]);
        assert!(b.dirty("bot:a"));
        listed(&host, &mut b);
        assert!(sent_to(&mut host, &mut b, true));
        assert!(host.pages["Plan"].contains("Thursday") && !b.unsent());
    }

    /// Tuesday changed on both, and other lines on each.
    fn clash() -> (Notebook, Books) {
        let mut host = nb("bot:a", &[("Plan", PAGE)]);
        let mut b = Books::new("remote");
        listed(&host, &mut b);
        host.pages.insert("Plan".into(), PAGE.replace("Tuesday", "Wednesday").replace("eight", "nine"));
        b.typed("bot:a", "Plan", PAGE, PAGE.replace("Tuesday", "Thursday").replace("a map", "two maps"));
        assert!(!sent_to(&mut host, &mut b, true));
        listed(&host, &mut b);
        assert_eq!(b.books[0].pages["Plan"], "two maps\n\nThursday\n\nnine");
        assert_eq!(b.conflicts("bot:a"), ["Plan"]);
        (host, b)
    }

    #[test]
    fn a_page_changed_on_the_same_line_waits_till_its_decided() {
        for accept in [true, false] {
            let (mut host, mut b) = clash();
            let there = host.pages.clone();
            let changes = b.conflict("bot:a", "Plan");
            assert_eq!(changes.iter().map(|c| (&*c.old, &*c.new)).collect::<Vec<_>>(), [("Thursday\n", "Wednesday\n")]);
            assert!(b.refusal("bot:a", "Plan").is_some());
            // (written on elsewhere in the page, kept through a restart, listed again: nothing's sent meanwhile)
            let now = b.books[0].pages["Plan"].clone();
            b.typed("bot:a", "Plan", &now, now.replace("nine", "nine sharp"));
            let mut b: Books = serde_json::from_slice(&serde_json::to_vec(&Books::pending([&b].into_iter())[0]).unwrap()).unwrap();
            listed(&host, &mut b);
            assert!(sent_to(&mut host, &mut b, true) && host.pages == there);
            let change = b.conflict("bot:a", "Plan").pop().unwrap();
            assert_eq!(change.old, "Thursday\n");
            if accept {
                let now = b.books[0].pages["Plan"].replace("Thursday", "Wednesday");
                b.books[0].pages.insert("Plan".into(), now);
            } else {
                b.keep_ours("bot:a", "Plan", &change);
            }
            assert!(sent_to(&mut host, &mut b, true));
            let day = if accept { "Wednesday" } else { "Thursday" };
            assert_eq!(host.pages["Plan"], format!("two maps\n\n{day}\n\nnine sharp"));
            assert!(b.conflicts("bot:a").is_empty() && b.refusal("bot:a", "Plan").is_none() && !b.unsent());
        }
    }

    #[test]
    fn a_page_waiting_to_be_decided_follows_its_host() {
        let (mut host, mut b) = clash();
        host.pages.insert("Plan".into(), "a map\n\nFriday\n\nnine\n\nten".into());
        listed(&host, &mut b);
        assert_eq!(b.books[0].pages["Plan"], "two maps\n\nThursday\n\nnine\n\nten");
        let changes = b.conflict("bot:a", "Plan");
        assert_eq!((changes.len(), &*changes[0].new), (1, "Friday\n"));
        // (written the same here: nothing's left to decide)
        let now = b.books[0].pages["Plan"].clone();
        b.typed("bot:a", "Plan", &now, now.replace("Thursday", "Friday"));
        assert!(b.conflicts("bot:a").is_empty());
        assert!(sent_to(&mut host, &mut b, true));
        assert_eq!(host.pages["Plan"], "two maps\n\nFriday\n\nnine\n\nten");
        // (discarded: the host's page is what's left)
        let (host, mut b) = clash();
        assert!(b.discard_page("bot:a", "Plan"));
        assert_eq!(b.books[0].pages, host.pages);
        assert!(!b.unsent());
        // (the page renamed here, undecided: its host isn't told to delete what it wrote there)
        let (host, mut b) = clash();
        let text = b.books[0].pages.remove("Plan").unwrap();
        b.books[0].pages.insert("Trip".into(), text);
        b.retry.clear();
        let change = b.outgoing().pop().unwrap().change;
        assert_eq!(change.pages.flatten().unwrap()["Plan"], None);
        assert_ne!(change.was.flatten().unwrap()["Plan"], host.pages["Plan"], "so it's refused");
        assert!(b.conflicts("bot:a").is_empty());
    }

    #[test]
    fn listing_alone_sends_nothing_and_an_empty_opened_page_isnt_a_change() {
        let mut b = Books::new("h");
        assert!(b.took(vec![nb("a", &[("Home", "hi")])], 0, None));
        assert!(b.outgoing().is_empty());
        b.find_mut("a").unwrap().pages.insert("Link".into(), String::new());
        assert!(!b.dirty("a") && b.outgoing().is_empty());
        // (the host's change taken, as nothing's waiting here)
        assert!(b.took(vec![nb("a", &[("Home", "bye")])], 0, None));
        assert_eq!(b.find("a").unwrap().pages["Home"], "bye");
    }

    #[test]
    fn a_listing_asked_before_a_write_came_back_isnt_taken() {
        let mut b = Books::new("h");
        b.took(vec![nb("a", &[("Home", "hi")])], 0, None);
        let stamp = b.stamp();
        b.find_mut("a").unwrap().pages.insert("Home".into(), "typed".into());
        let out = b.outgoing();
        assert_eq!(out.len(), 1);
        b.wrote("a", out[0].now.clone(), true);
        assert!(!b.took(vec![nb("a", &[("Home", "hi")])], stamp, None));
        assert_eq!(b.find("a").unwrap().pages["Home"], "typed");
    }

    #[test]
    fn a_failed_write_is_sent_again_and_typing_kept_over_a_listing() {
        let mut b = Books::new("h");
        b.took(vec![nb("a", &[("Home", "hi")])], 0, None);
        b.find_mut("a").unwrap().pages.insert("Home".into(), "typed".into());
        let out = b.outgoing();
        b.wrote("a", out[0].now.clone(), false);
        let s = b.stamp();
        assert!(b.took(vec![nb("a", &[("Home", "hi")])], s, None));
        assert_eq!(b.find("a").unwrap().pages["Home"], "typed");
        let again = b.outgoing();
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].change.was.clone().flatten().unwrap()["Home"], "hi");
    }

    #[test]
    fn a_new_notebook_waits_for_its_name_and_a_delete_follows_its_first_write() {
        let mut b = Books::new("h");
        let mut n = Notebook::new("Untitled");
        let id = n.id.clone();
        n.pages.clear();
        b.books.push(n);
        assert!(b.outgoing().is_empty());
        b.find_mut(&id).unwrap().fresh = false;
        let out = b.outgoing();
        assert_eq!(out[0].change.new, Some(Some(true)));
        // (deleted while its first write's on its way: deleted there once it's come back)
        b.delete(&id);
        b.wrote(&id, out[0].now.clone(), true);
        let out = b.outgoing();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].change.drop, Some(Some(true)));
        b.wrote(&id, None, true);
        assert!(!b.unsent());
        // (a listing still with it doesn't bring it back while it's being deleted)
        let mut c = Books::new("h");
        c.took(vec![nb("x", &[])], 0, None);
        c.delete("x");
        let s = c.stamp();
        c.took(vec![nb("x", &[])], s, None);
        assert!(!c.has("x"));
    }

    #[test]
    fn a_host_out_of_reach_or_deactivated_is_said_over_the_notebooks() {
        use crate::{hosts::{FoundBy, Remote}, state::LinkState};
        let mut r = Remote::new(0, "k".into(), crate::wire::types::Where::default(), FoundBy::Local);
        r.link = LinkState::Connected;
        assert_eq!(host_said(Some(&r), "lab"), None);
        r.link = LinkState::Connecting;
        assert_eq!(host_said(Some(&r), "lab").as_deref(), Some("Looking for lab on the network…"));
        r.link = LinkState::Disconnected("refused".into());
        assert_eq!(host_said(Some(&r), "lab").as_deref(), Some("Can't connect to lab at the moment: refused"));
        r.deactivated = true;
        assert_eq!(host_said(Some(&r), "lab").as_deref(), Some("lab is deactivated"));
        assert_eq!(host_said(None, "lab").as_deref(), Some("Looking for lab on the network…"));
    }
}
