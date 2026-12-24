//! Signal (signalnames.Signal, windowsignal.WindowSignal): the names Claude's replies mention (files, code, commits,
//! branches, env vars, routes, Kubernetes objects, tools…) looked up in the chat's repository on a worker thread, kept
//! in its glossary (glossary.rs), drawn as links in replies (links.rs), listed on the side panel's Signal page and
//! opened by a click (page.rs). Each chat has its own two switches: Show links (on for a new chat) and Activate
//! Signal (off for a new chat).

pub mod glossary;
pub mod links;
pub mod live;
pub mod lsp;
pub mod names;
pub mod page;
pub mod reader;
pub mod refs;
pub mod resolve;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
    sync::{Arc, LazyLock, Mutex, mpsc},
};

// Free-form settings.json user preferences (signal_chats and toggles).
use tokio::sync::watch;

pub use refs::{Loc, Ref};

use crate::{copy::say, side_panel::files, state::ChatSwitches};

pub use crate::when::{now, time_ago as ago};

// ------------------------------------------------------------------------------------------ each chat's switches --

/// Chats whose switches are kept (the most recently changed: SIGNAL_CHATS).
pub const SIGNAL_CHATS: usize = 500;

/// A chat's two switches, (on, links): its own if it has some, else a new chat's (not activated, links shown)
/// (WindowSignal.chat_signal, settings' signal_chats, shared with the Python app).
pub fn chat_switches(chat: Option<&str>) -> (bool, bool) {
    let kept = chat.and_then(|id| {
        files::settings()
            .signal_chats?
            .0
            .into_iter()
            .find(|c| c.chat == id)
            .map(|c| (c.on, c.links))
    });
    kept.unwrap_or((false, true))
}

/// A chat's switches kept (keep_chat_signal): the last SIGNAL_CHATS chats'.
pub fn keep_chat_switches(chat: &str, on: bool, links: bool) {
    files::change_settings(|settings| {
        let chats = &mut settings.signal_chats.get_or_insert_default().0;
        chats.retain(|c| c.chat != chat);
        chats.push(ChatSwitches {
            chat: chat.to_owned(),
            on,
            links,
        });
        let start = chats.len().saturating_sub(SIGNAL_CHATS);
        chats.drain(..start);
    });
}

// --------------------------------------------------------------------------------------------- one folder's Signal --

/// What a reply's lookups were asked with: the chat, the reply's hash, when it was written.
#[derive(Clone, Debug, Default)]
pub struct Mention {
    pub session: String,
    pub message: String,
    pub written_at: Option<f64>,
}

enum Job {
    Load,
    Resolve {
        names: Vec<(String, &'static str, bool)>,
        mention: Option<Mention>,
        touched: Vec<String>,
        keep: bool,
    },
    Stale(String),
    /// The catalogue read again (the host's), and the replies shown while it isn't running linked from it.
    Catalogue,
    Tables(std::sync::Weak<live::Discovery>),
}

/// What it's doing and has found, shared by the worker and the windows.
#[derive(Default)]
pub struct State {
    pub refs: BTreeMap<String, Ref>,
    /// Names shown (as pending) before they're found: backticked ones, the shapes rarely ordinary words.
    pub strong: BTreeSet<String>,
    /// Stopped (Activate Signal off): the worker drops what it's doing; links from what's known stay.
    pub halted: bool,
    /// What it's doing now (None: idle), replies waiting, read.
    pub activity: Option<String>,
    pub waiting: usize,
    pub read: usize,
    pub log: Vec<(f64, String)>,
    /// Each chat's names, in the order its replies named them (WindowSignal.ref_surfaces).
    pub chat_names: HashMap<String, Vec<String>>,
    /// The replies drawn while it isn't running, linked again from the glossary once it's read.
    pub generation: u64,
    /// The names given up on this run (not looked up again till Refresh).
    looked: BTreeSet<String>,
    /// The reader: its chat, its decisions, its spending.
    pub reader: reader::ReaderState,
    /// The replies queued (their texts): linked again from the catalogue once it's in.
    pub tables_revision: u64,
    pub shown_texts: Vec<String>,
    /// The chat shown's events (your messages, its tool calls and results, its replies): its tool cards' calls.
    pub chat_events: Vec<reader::Event>,
}

/// A palette only needs to reload on the completed schema snapshot,
/// not for each name a chat looks up.
pub struct TableWatch {
    signal: Arc<Signal>,
    changes: watch::Receiver<u64>,
    revision: u64,
}

impl TableWatch {
    pub async fn changed(&mut self) {
        while self.changes.changed().await.is_ok() {
            let revision = self.signal.with(|s| s.tables_revision);
            if revision != self.revision {
                self.revision = revision;
                return;
            }
        }
    }
}

pub struct Signal {
    pub folder: String,
    pub root: String,
    pub glossary_dir: String,
    pub agents: resolve::Agents,
    state: Mutex<State>,
    jobs: Mutex<mpsc::Sender<Job>>,
    changed: watch::Sender<u64>,
    /// The reader's Claude Code session, and the socket its tools are asked over.
    session: Mutex<Option<reader::Session>>,
    tools_socket: Mutex<Option<std::path::PathBuf>>,
    /// The host its chats run on (what it asks about databases and the catalogue), and what it said.
    discovery: Mutex<Arc<live::Discovery>>,
    /// The language servers (lsp.rs), started as code names need them.
    code: Mutex<lsp::Code>,
}

static SIGNALS: LazyLock<Mutex<HashMap<String, Arc<Signal>>>> = LazyLock::new(Default::default);

impl Signal {
    fn place_key(place: &glossary::Place) -> String {
        format!(
            "{}\u{1}{}\u{1}{}",
            place.store.display(),
            place.checkout,
            place.scope
        )
    }

    /// The already loaded catalogue, without starting Signal or asking the host.
    pub(crate) fn cached(place: &glossary::Place) -> Option<Arc<Self>> {
        SIGNALS.lock().unwrap().get(&Self::place_key(place)).cloned()
    }


    /// The Signal that searches folder (one a repository's checkout and package: signal_place), made halted (only
    /// what's known drawn) if it's new and halted.
    pub fn for_folder(folder: &str, halted: bool) -> Arc<Signal> {
        Self::for_place(folder, glossary::place(folder), halted)
    }

    pub fn for_place(folder: &str, place: glossary::Place, halted: bool) -> Arc<Signal> {
        let key = Self::place_key(&place);
        let mut all = SIGNALS.lock().unwrap();
        if let Some(found) = all.get(&key) {
            return found.clone();
        }
        let signal = Signal::start_new(folder, place, halted);
        all.insert(key, signal.clone());
        signal
    }

    fn start_new(folder: &str, place: glossary::Place, halted: bool) -> Arc<Signal> {
        let (tx, rx) = mpsc::channel();
        let root = place.top.clone().unwrap_or_else(|| folder.to_owned());
        let signal = Arc::new(Signal {
            folder: folder.to_owned(),
            agents: resolve::Agents::read(&root),
            root,
            glossary_dir: place.store.to_string_lossy().into_owned(),
            state: Mutex::new(State {
                halted,
                ..State::default()
            }),
            jobs: Mutex::new(tx),
            changed: watch::channel(0).0,
            session: Mutex::new(None),
            tools_socket: Mutex::new(None),
            discovery: Mutex::default(),
            code: Mutex::new(lsp::Code::default()),
        });
        let worker = Arc::downgrade(&signal);
        let folder = folder.to_owned();
        std::thread::Builder::new()
            .name("baude-signal".into())
            .spawn(move || work(worker, folder, place, rx))
            .ok();
        signal.post(Job::Load);
        signal
    }

    fn post(&self, job: Job) {
        let _ = self.jobs.lock().unwrap().send(job);
    }

    /// f given what it knows now.
    pub fn with<R>(&self, f: impl FnOnce(&State) -> R) -> R {
        f(&self.state.lock().unwrap())
    }

    fn update(&self, f: impl FnOnce(&mut State)) {
        let generation = {
            let mut st = self.state.lock().unwrap();
            f(&mut st);
            st.generation += 1;
            st.generation
        };
        self.changed.send_replace(generation);
    }

    /// Told each time what it knows or is doing changes.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    pub fn watch_tables(self: &Arc<Self>) -> TableWatch {
        TableWatch { signal: self.clone(), changes: self.subscribe(), revision: self.with(|s| s.tables_revision) }
    }

    pub fn generation(&self) -> u64 {
        self.with(|s| s.generation)
    }

    pub fn halted(&self) -> bool {
        self.with(|s| s.halted)
    }

    /// Look up the names in a reply (Signal.queue): new ones show as pending at once. look false (Signal not
    /// activated for the chat): only what's known is drawn, and the names found here aren't kept.
    pub fn queue(
        &self,
        text: &str,
        mention: Mention,
        touched: Vec<String>,
        look: bool,
    ) -> Vec<String> {
        let mut hints = BTreeMap::new();
        let agents = self.agents.agent_names();
        let skills = self.agents.skill_names();
        let mut cands = names::candidates(text, &agents, &skills, &mut hints);
        // (and the names the catalogue has: the folder's files, branches, Kubernetes objects, databases' tables…)
        let catalogue = self.catalogue_now();
        let catalogued = |n: &str| -> Option<&'static str> {
            catalogue.get(n).map(|e| match e.kind.as_str() {
                "file" => "file",
                "branch" => "branch",
                "k8s" => "k8s",
                _ => "symbol",
            })
        };
        for (s, c) in names::catalogue_hits(text, &catalogued) {
            cands.entry(s).or_insert(c);
        }
        cands.retain(|s, _| !names::cloud_provider(s));
        // (nothing drawn is of these, so nobody's told: a redraw for each reply scrolled into sight otherwise)
        remember_shown(&mut self.state.lock().unwrap().shown_texts, text);
        if self
            .discovery().live
            .lock()
            .unwrap()
            .catalogue
            .as_ref()
            .is_none_or(|c| c.0.elapsed() > live::TTL)
        {
            self.discovery().live.lock().unwrap().catalogue =
                Some((std::time::Instant::now(), self.catalogue_now()));
            self.post(Job::Catalogue);
        }
        if cands.is_empty() {
            return Vec::new();
        }
        // (in the order the reply names them: the page lists a chat's names so)
        let mut surfaces: Vec<String> = cands.keys().cloned().collect();
        surfaces.sort_by_key(|s| text.find(s.as_str()).unwrap_or(usize::MAX));
        let halted = self.halted();
        let mut todo = Vec::new();
        self.update(|st| {
            let list = st.chat_names.entry(mention.session.clone()).or_default();
            for s in &surfaces {
                if !list.contains(s) {
                    list.push(s.clone());
                }
            }
            for (s, c) in &cands {
                if c.strong {
                    st.strong.insert(s.clone());
                }
                let known = st.refs.get(s);
                let local = known.is_some_and(|r| r.data.local.unwrap_or(false));
                if known.is_none() || (local && look && !halted) {
                    if look && !halted {
                        st.refs.insert(s.clone(), Ref::new(s, c.kind, "pending"));
                    }
                    if !st.looked.contains(s) || (local && look && !halted) {
                        todo.push((s.clone(), c.kind, false));
                    }
                }
            }
            if look && !halted {
                st.waiting += 1; // (each reply looked at is one read, its names known already or not)
            }
        });
        if !todo.is_empty() || (look && !halted) {
            self.state.lock().unwrap().looked.extend(todo.iter().map(|(s, _, _)| s.clone()));
            self.post(Job::Resolve {
                names: todo,
                mention: Some(mention),
                touched,
                keep: look && !halted,
            });
        }
        surfaces
    }

    /// Search again, whatever was found or given up on before (Signal.refresh).
    pub fn refresh(&self, surfaces: &[String]) {
        let mut todo = Vec::new();
        self.update(|st| {
            for s in surfaces {
                let kind = st
                    .refs
                    .get(s)
                    .map(|r| {
                        if matches!(r.kind.as_str(), "tool" | "subagent" | "skill") {
                            static_kind(&r.kind)
                        } else {
                            names::kind(s).unwrap_or(static_kind(&r.kind))
                        }
                    })
                    .unwrap_or("file");
                st.refs.insert(s.clone(), Ref::new(s, kind, "pending"));
                todo.push((s.clone(), kind, true));
            }
        });
        if !todo.is_empty() {
            self.post(Job::Resolve {
                names: todo,
                mention: None,
                touched: Vec::new(),
                keep: !self.halted(),
            });
        }
    }

    pub fn mark_stale(&self, surface: &str) {
        self.post(Job::Stale(surface.to_owned()));
    }

    /// Turned on again after stop: the glossary read again (Signal.start).
    pub fn start(&self) {
        if self.halted() {
            self.update(|st| {
                st.halted = false;
                st.looked.clear();
                st.reader.stopped = false;
            });
            self.post(Job::Load);
        }
    }

    /// Turned off: what's waiting dropped, the lookup in progress let go. What's found stays. What was stopped (for
    /// a toast) (Signal.stop).
    pub fn stop(&self) -> Vec<String> {
        let mut stopped = Vec::new();
        let reading = self.with(|st| st.reader.part);
        *self.session.lock().unwrap() = None;
        self.update(|st| {
            st.halted = true;
            if st.waiting > 0 {
                stopped.push(format!(
                    "{} {} waiting",
                    st.waiting,
                    if st.waiting == 1 { "reply" } else { "replies" }
                ));
            }
            if let Some((_, a, b)) = reading {
                stopped.push(format!(
                    "{}'s reading (replies {a} to {b})",
                    refs::capitalise(&st.reader.model)
                ));
            }
            st.reader.stopped = true;
            st.reader.part = None;
            let servers = self
                .code
                .try_lock()
                .map(|mut c| {
                    let n = c.running();
                    c.stop();
                    n
                })
                .unwrap_or(0);
            if servers > 0 {
                stopped.push(format!(
                    "{servers} language server{}",
                    if servers == 1 { "" } else { "s" }
                ));
            }
            st.waiting = 0;
            st.activity = None;
            let entry = format!(
                "Turned off{}",
                if stopped.is_empty() {
                    String::new()
                } else {
                    format!(": stopped {}", stopped.join(", "))
                }
            );
            st.log.push((now(), entry));
        });
        stopped
    }

    /// Whether it's working: a lookup, or replies waiting (ref_busy).
    pub fn busy(&self) -> bool {
        self.with(|s| {
            s.activity.is_some() || s.waiting > 0 || (!s.halted && s.reader.part.is_some())
        })
    }

    /// One line on what it's doing: the Signal page's, and the header button's tooltip (status_text).
    pub fn status_text(&self) -> String {
        self.with(|s| {
            if s.halted {
                return say("common.not_running", &[]);
            }
            let now = s.activity.clone().unwrap_or_else(|| {
                if s.waiting > 0 {
                    "Waiting to start".into()
                } else {
                    String::new()
                }
            });
            let more = if s.waiting > 0 {
                format!(
                    "{} {} waiting",
                    s.waiting,
                    if s.waiting == 1 { "reply" } else { "replies" }
                )
            } else {
                String::new()
            };
            let read = format!(
                "{} {} read",
                s.read,
                if s.read == 1 { "reply" } else { "replies" }
            );
            [now, more, read]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        })
    }

    /// Where a location is now (Signal.locate): its full path, its line, and how ("same", "moved", "lost").
    pub fn locate(&self, loc: &Loc) -> (String, Option<i64>, &'static str) {
        locate(&self.root, loc)
    }

    /// A location opened where it is now: moved, it's anchored again; lost, the name's marked stale. None if lost.
    pub fn open_location(&self, surface: &str, index: usize) -> Option<(String, Option<i64>)> {
        let loc = self.with(|s| {
            s.refs
                .get(surface)
                .and_then(|r| r.locations.get(index).cloned())
        })?;
        let (full, line, how) = self.locate(&loc);
        match how {
            "lost" => {
                self.mark_stale(surface);
                None
            }
            "moved" => {
                self.update(|st| {
                    if let Some(l) = st
                        .refs
                        .get_mut(surface)
                        .and_then(|r| r.locations.get_mut(index))
                    {
                        l.line = line;
                    }
                });
                Some((full, line))
            }
            _ => Some((full, line)),
        }
    }
}

fn static_kind(kind: &str) -> &'static str {
    match kind {
        "file" => "file",
        "commit" => "commit",
        "branch" => "branch",
        "pr" => "pr",
        "env" => "env",
        "constant" => "constant",
        "symbol" => "symbol",
        "config" => "config",
        "service" => "service",
        "k8s" => "k8s",
        "package" => "package",
        "cli" => "cli",
        "external" => "external",
        "tool" => "tool",
        "subagent" => "subagent",
        "skill" => "skill",
        "route" => "route",
        _ => "symbol",
    }
}

/// The lines around a location's, as read when it was looked up (signaltools._anchor's snippet: three each side).
fn anchor(root: &str, loc: &mut Loc) {
    loc.resolved_at = Some(now());
    loc.state = Some("committed".into());
    let Some(line) = loc.line else { return };
    let full = Path::new(root).join(&loc.path);
    let Ok(bytes) = std::fs::read(&full) else {
        return;
    };
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(resolve::BLOB_LIMIT)]).into_owned();
    let lines: Vec<&str> = text.lines().collect();
    let start = (line - 3).max(1) as usize;
    let end = ((line + 3) as usize).min(lines.len());
    if start <= end && start >= 1 {
        loc.snippet = Some(lines[start - 1..end].join("\n"));
        loc.snippet_start = Some(start as i64);
    }
}

/// Where a location is now: the line it cited if it reads as it did, else where that line's gone, else lost.
pub fn locate(root: &str, loc: &Loc) -> (String, Option<i64>, &'static str) {
    let full = if loc.path.starts_with('/') {
        loc.path.clone()
    } else {
        Path::new(root)
            .join(&loc.path)
            .to_string_lossy()
            .into_owned()
    };
    let (Some(line), Some(snippet), Some(start)) =
        (loc.line, loc.snippet.as_ref(), loc.snippet_start)
    else {
        return (
            full.clone(),
            loc.line,
            if Path::new(&full).exists() {
                "same"
            } else {
                "lost"
            },
        );
    };
    let Some(want) = snippet.lines().nth((line - start) as usize) else {
        return (full, Some(line), "same");
    };
    let Ok(text) = std::fs::read_to_string(&full) else {
        return (full, Some(line), "lost");
    };
    let lines: Vec<&str> = text.lines().collect();
    if lines
        .get((line - 1) as usize)
        .is_some_and(|l| l.trim() == want.trim())
    {
        return (full, Some(line), "same");
    }
    if want.trim().is_empty() {
        return (full, Some(line), "same");
    }
    let hits: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.trim() == want.trim())
        .map(|(i, _)| i)
        .collect();
    match hits.iter().min_by_key(|i| (**i as i64 - (line - 1)).abs()) {
        Some(i) => (full, Some(*i as i64 + 1), "moved"),
        None => (full, Some(line), "lost"),
    }
}

/// The worker: the glossary read, names looked up, each kept and posted as it's found (Signal._run).
fn work(
    signal: std::sync::Weak<Signal>,
    folder: String,
    place: glossary::Place,
    rx: mpsc::Receiver<Job>,
) {
    let mut glossary = glossary::Glossary::new(place);
    let mut deferred = BTreeMap::<String, (Ref, bool, Option<Mention>)>::new();
    let mut pending_host = std::sync::Weak::new();
    while let Ok(job) = rx.recv() {
        let Some(signal) = signal.upgrade() else {
            return;
        };
        match job {
            Job::Load => {
                let halted = signal.halted();
                if halted && !glossary.exists() {
                    continue; // (only showing links, and there's no glossary here: none is made)
                }
                signal.update(|st| st.activity = Some("Opening the glossary…".into()));
                let known = glossary.load_all();
                let n = known.len();
                signal.update(|st| {
                    for r in known {
                        let keep = st
                            .refs
                            .get(&r.surface)
                            .is_some_and(|old| old.status == "pending" && !halted);
                        if !keep {
                            st.refs.insert(r.surface.clone(), r);
                        }
                    }
                    st.activity = None;
                    st.log.push((
                        now(),
                        format!("Glossary {}: {n} names known.", glossary.path().display()),
                    ));
                });
            }
            Job::Catalogue | Job::Tables(_) => {
                let current = signal.discovery();
                let late = matches!(&job, Job::Tables(_));
                if let Job::Tables(source) = &job {
                    if !source.ptr_eq(&Arc::downgrade(&current)) { continue; }
                } else {
                    current.live.lock().unwrap().catalogue = None;
                    signal.catalogue();
                }
                if !Arc::ptr_eq(&current, &signal.discovery()) { continue; }
                let cat = signal.catalogue_now();
                let tables = current.live.lock().unwrap().databases.as_ref()
                    .map(|(_, tables, _)| tables.clone()).unwrap_or_default();
                let mut settled = Vec::new();
                if late && !deferred.is_empty() && pending_host.ptr_eq(&Arc::downgrade(&current)) {
                    let snapshot = current.completed();
                    for (surface, (miss, keep, mention)) in std::mem::take(&mut deferred) {
                        let Ok(answer) = Signal::db_answer(&snapshot, &surface) else { continue };
                        let mut answer = answer.unwrap_or(miss);
                        if !keep { answer.data.local = Some(true); }
                        if keep {
                            glossary.save(&answer, true, mention.as_ref().map(|m| (m.session.as_str(), m.message.as_str(), m.written_at)));
                        }
                        settled.push((surface, answer));
                    }
                }
                // (the names the replies shown have that the catalogue knows: linked from what it says, nothing
                // looked up, while Signal isn't running; looked up once it is)
                let texts = signal.with(|s| s.shown_texts.clone());
                let mut found = Vec::new();
                for text in &texts {
                    let has = |n: &str| cat.get(n).map(|_| "symbol");
                    for (name, _) in names::catalogue_hits(text, &has) {
                        if !found.contains(&name) {
                            found.push(name);
                        }
                    }
                }
                signal.update(|st| {
                    if late { st.tables_revision = st.tables_revision.wrapping_add(1); }
                    for (surface, answer) in settled {
                        st.refs.insert(surface, answer);
                    }
                    for name in found {
                        if st.refs.get(&name).is_none_or(|r| r.status == "not_found")
                            && let Some(entry) = cat.get(&name)
                        {
                            st.refs
                                .insert(name.clone(), live::catalogue_ref(&name, entry, &tables));
                            st.strong.insert(name);
                        }
                    }
                });
            }
            Job::Stale(surface) => {
                signal.update(|st| {
                    if let Some(r) = st.refs.get_mut(&surface) {
                        r.status = "stale".into();
                    }
                });
                if let Some(r) = signal.with(|s| s.refs.get(&surface).cloned()) {
                    glossary.save(&r, false, None);
                }
            }
            Job::Resolve {
                names,
                mention,
                touched,
                keep,
            } => {
                let mut repo = resolve::Repo::new(&folder);
                let total = names.len();
                for (i, (surface, kind, force)) in names.into_iter().enumerate() {
                    if keep && signal.halted() {
                        break;
                    }
                    let known = if force || matches!(kind, "tool" | "subagent" | "skill") {
                        None
                    } else {
                        glossary
                            .load(&surface)
                            .filter(|r| r.status != "not_found" && r.status != "pending")
                    };
                    let found = match known {
                        Some(r) => r,
                        None => {
                            signal.update(|st| {
                                st.activity = Some(format!(
                                    "Looking up {surface} ({}), {} of {total}",
                                    refs::kind_word(kind).to_lowercase(),
                                    i + 1
                                ))
                            });
                            let mut r = repo.resolve(&surface, kind, &touched, &signal.agents);
                            // (a code name, through the language servers, when the patterns can't settle it)
                            if r.kind == "symbol"
                                && options().lsp
                                && (r.status != "resolved" || surface.contains('.'))
                                && let Some(better) =
                                    signal.symbol_lsp(&mut repo, &surface, &touched)
                            {
                                r = better;
                            }
                            // (a name no code defines that a running database has: built at run time)
                            if r.status == "not_found"
                                && matches!(kind, "symbol" | "env")
                                && regex::Regex::new(r"^[A-Za-z_]\w{2,}$")
                                    .unwrap()
                                    .is_match(&surface)
                            {
                                let source = Arc::downgrade(&signal.discovery());
                                match signal.live_db_name(&surface) {
                                    Ok(Some(db)) => r = db,
                                    Ok(None) => {}
                                    Err(in_flight) => {
                                        // Completion is queued on this same worker, so even
                                        // a reply racing the deadline sees this pending name.
                                        if in_flight {
                                            if !pending_host.ptr_eq(&source) {
                                                deferred.clear();
                                                pending_host = source;
                                            }
                                            deferred.insert(surface.clone(), (r, keep, mention.clone()));
                                        }
                                        signal.update(|st| {
                                            st.looked.remove(&surface);
                                            if st.refs.get(&surface).is_some_and(|r| r.status == "pending") {
                                                st.refs.remove(&surface);
                                            }
                                        });
                                        continue;
                                    }
                                }
                            }
                            for loc in &mut r.locations {
                                anchor(&repo.root, loc);
                            }
                            if !keep {
                                r.data.local = Some(true);
                            }
                            r
                        }
                    };
                    deferred.remove(&surface);
                    let mut found = found;
                    if let Some(m) = &mention {
                        found.written_at = found.written_at.or(m.written_at);
                    }
                    if keep {
                        glossary.save(
                            &found,
                            true,
                            mention
                                .as_ref()
                                .map(|m| (m.session.as_str(), m.message.as_str(), m.written_at)),
                        );
                    }
                    let entry = format!(
                        "{}: {surface} ({}): {}",
                        match found.status.as_str() {
                            "resolved" => "Found",
                            "ambiguous" => "Several matches",
                            "not_found" => "Not found",
                            other => other,
                        },
                        refs::kind_word(&found.kind).to_lowercase(),
                        found.summary().trim_start_matches("Not found: ")
                    );
                    signal.update(|st| {
                        // (a name not found that isn't shown before it's found stays out of the lists and links)
                        if keep || found.found() || st.strong.contains(&surface) {
                            st.refs.insert(surface.clone(), found);
                        }
                        st.log.push((now(), entry));
                        let cut = st.log.len().saturating_sub(400);
                        st.log.drain(..cut);
                    });
                }
                signal.update(|st| {
                    st.activity = None;
                    if keep && mention.is_some() {
                        st.waiting = st.waiting.saturating_sub(1);
                        st.read += 1;
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_moved_is_found_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        std::fs::write(dir.path().join("a.py"), "x\ny\ndef tick():\n    pass\n").unwrap();
        let mut loc = Loc::new("function", "a.py", Some(3));
        anchor(&root, &mut loc);
        assert_eq!(locate(&root, &loc).2, "same");
        std::fs::write(
            dir.path().join("a.py"),
            "x\nnew\ny\ndef tick():\n    pass\n",
        )
        .unwrap();
        assert_eq!(
            locate(&root, &loc),
            (format!("{root}/a.py"), Some(4), "moved")
        );
        std::fs::write(dir.path().join("a.py"), "x\ny\n").unwrap();
        assert_eq!(locate(&root, &loc).2, "lost");
    }
}

// ------------------------------------------------------------------------------------- the page's options --

/// The options row's three toggles, as settings.json has them (SignalPage): the reader (on by default), language
/// servers (on by default if they're installed already), tool schemas (off).
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub model: String,
    pub reader: bool,
    pub lsp: bool,
    pub tools: bool,
}

pub fn options() -> Options {
    let settings = files::settings();
    let model = settings.signal_model.unwrap_or_else(|| "sonnet".into());
    Options {
        model: refs::capitalise(&model),
        reader: settings.signal_reader.unwrap_or(true),
        lsp: settings.signal_lsp.unwrap_or_else(lsp_installed),
        tools: settings.signal_tool_schemas.unwrap_or(false),
    }
}

/// An option kept: "reader", "lsp" or "tools".
pub fn set_option(which: &str, on: bool) {
    files::change_settings(|settings| {
        *match which {
            "reader" => &mut settings.signal_reader,
            "lsp" => &mut settings.signal_lsp,
            _ => &mut settings.signal_tool_schemas,
        } = Some(on);
    });
    if which == "lsp" && on && lsp::commands().is_empty() {
        std::thread::spawn(lsp::fetch); // (the first time on: the pinned servers fetched once, with npm)
    }
    if which == "tools" && on && resolve::tool_catalog().is_none() {
        std::thread::spawn(resolve::tool_fetch); // (the first time on: fetched once per Claude Code version)
    }
}

/// Whether a language server is here already (lsp_commands): pyright's or typescript-language-server, on PATH.
pub fn lsp_installed() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|d| {
        ["pyright-langserver", "typescript-language-server"]
            .iter()
            .any(|exe| d.join(exe).is_file())
    })
}

/// The header button's tooltip and its look (on_ref_status): ("ref-on" running, "ref-links" links shown only,
/// "ref-working" busy).
pub fn button_state(signal: Option<&Signal>, on: bool, links: bool) -> (String, Vec<&'static str>) {
    let Some(signal) = signal else {
        return (say("signal_menu.tip_off", &[]), Vec::new());
    };
    let running = on && !signal.halted();
    let busy = running && signal.busy();
    let hidden = if links {
        ""
    } else {
        "\nIts links are hidden (Show links)"
    };
    let mut css = Vec::new();
    if busy {
        css.push("ref-working");
    }
    if running {
        css.push("ref-on");
    } else if links {
        css.push("ref-links");
    }
    let tip = if !running {
        say("signal_menu.tip_links", &[])
    } else if busy {
        format!(
            "Signal is working: {}.{hidden}\nClick to stop it (Activate Signal)",
            signal.status_text()
        )
    } else {
        format!(
            "Signal is on: {}.{hidden}\nClick for its switches",
            signal.status_text()
        )
    };
    (tip, css)
}

/// What a toast says as a chat's Activate Signal is switched (set_signal).
pub fn switched_toast(on: bool, links: bool, stopped: &[String]) -> String {
    if on {
        format!(
            "Signal is on for this chat: the names in its replies are looked up{}",
            if links { " and become links" } else { "" }
        )
    } else {
        format!(
            "Signal stopped looking things up{}; its links stay",
            if stopped.is_empty() {
                String::new()
            } else {
                format!(" ({})", stopped.join(", "))
            }
        )
    }
}

/// A reply's text kept among those shown (the last 2000). One streaming in comes again a little longer with each
/// frame: its earlier version, among the last few kept, is replaced rather than kept beside it, or a long reply
/// streamed in was kept hundreds of times over and a chat left open through a long turn grew without end
/// (BaudeInternal#646).
fn remember_shown(shown: &mut Vec<String>, text: &str) {
    let recent = shown.len().saturating_sub(8);
    if shown.iter().any(|t| t == text) {
        return;
    }
    if let Some(at) = shown[recent..].iter().rposition(|t| text.starts_with(t.as_str())) {
        shown[recent + at] = text.to_owned();
        return;
    }
    if shown[recent..].iter().any(|t| t.starts_with(text)) {
        return; // (an earlier version of one kept whole already)
    }
    shown.push(text.to_owned());
    let cut = shown.len().saturating_sub(2000);
    shown.drain(..cut);
}

#[cfg(test)]
mod shown_tests {
    #[test]
    fn a_reply_streaming_in_is_kept_once() {
        let mut shown = vec!["an earlier reply".to_owned()];
        for n in 1..=500 {
            super::remember_shown(&mut shown, &"word ".repeat(n));
        }
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[1], "word ".repeat(500));
        super::remember_shown(&mut shown, "an earlier reply");
        super::remember_shown(&mut shown, "another");
        assert_eq!(shown.len(), 3);
    }
}
