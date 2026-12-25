//! The running databases' tables, read from a chat's host: its servers' databases listed, then each one's tables
//! asked for, a few at a time, each waited for a while and no longer. What was read stays while it's read again, and
//! each database's tables count as they come, but always in the databases' own order (their server's, then their
//! name's): a name two of them have is found in the same one, whichever answered first.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use baude_wire::types::{Databases, DatabasesOp, DatabasesReply, DatabasesWhat};

use super::live::{TTL, Table};
use crate::connection::Error;

/// One that couldn't be read (or the list of them), asked again no sooner.
const AGAIN: Duration = Duration::from_secs(30);
/// How long the list's waited for (an older host asks its servers in turn), one's tables, and theirs where they didn't
/// come in that time.
const LIST: Duration = Duration::from_secs(30);
const EACH: Duration = Duration::from_secs(10);
const LATE: Duration = Duration::from_secs(30);
/// Databases asked at once.
const AT_ONCE: usize = 4;

/// Asks the host, waiting that long at most: its answer, or why there's none.
pub type Ask = Arc<dyn Fn(&Databases, Duration) -> Result<DatabasesReply, Error> + Send + Sync>;

/// A database of a running server. Its name's empty for a server whose databases couldn't be listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Database {
    pub container: String,
    pub engine: String,
    pub name: String,
}

/// A database's tables, or why they couldn't be read.
pub type Read = Result<Arc<Vec<Table>>, String>;

/// A database, and what's known of it.
#[derive(Clone, Debug)]
pub struct Known {
    pub db: Database,
    /// What came of asking for its tables (None: nothing yet). Those read stay when they can't be read again.
    pub read: Option<Read>,
    /// Known before the read that's on: what it has counts, whichever before it is still to answer.
    before: bool,
    /// When it's asked again (None: at once).
    due: Option<Instant>,
}

impl Known {
    fn new(db: Database) -> Self {
        Self { db, read: None, before: false, due: None }
    }

    fn is_due(&self, now: Instant) -> bool {
        self.due.is_none_or(|due| now >= due)
    }
}

/// The databases as they're known now.
#[derive(Clone, Debug, Default)]
pub struct Found {
    /// In order.
    pub databases: Vec<Known>,
    /// Still being read: a name not here may yet be.
    pub coming: bool,
    /// Why there's no list of them, when their host didn't answer.
    pub unlisted: Option<String>,
}

impl Found {
    /// The tables, in order: those known before, and of those read since, as far as every database before has answered.
    pub fn tables(&self) -> impl Iterator<Item = &Table> {
        let mut waits = false;
        self.databases.iter().filter(move |known| {
            waits |= known.read.is_none();
            !waits || known.before
        }).flat_map(Known::tables)
    }

    /// Those of the databases asked about, whatever's become of the others.
    pub fn tables_of(&self, wanted: impl Fn(&Database) -> bool) -> impl Iterator<Item = &Table> {
        self.databases.iter().filter(move |known| wanted(&known.db)).flat_map(Known::tables)
    }

    /// The databases that couldn't be read, and why.
    pub fn unread(&self) -> impl Iterator<Item = (&Database, &str)> {
        self.databases.iter().filter_map(|known| Some((&known.db, known.read.as_ref()?.as_ref().err()?.as_str())))
    }

    /// Nothing before this database went unread: what's found in it first is, for good.
    pub fn sure_of(&self, container: &str, name: &str) -> bool {
        self.databases.iter().take_while(|k| k.db.container != container || k.db.name != name).all(|k| matches!(k.read, Some(Ok(_))))
    }
}

impl Known {
    fn tables(&self) -> impl Iterator<Item = &Table> {
        self.read.iter().flatten().flat_map(|tables| tables.iter())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Run {
    /// All of it: there was no list, or it's too old.
    Whole,
    /// Only what couldn't be read is asked for again: a name's no less missing meanwhile.
    Unread,
}

type Then = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    databases: Vec<Known>,
    /// Why the list didn't come, if it didn't, and when it's asked for again (None: it hasn't been).
    unlisted: Option<String>,
    due: Option<Instant>,
    run: Option<Run>,
    then: Vec<Then>,
}

impl State {
    fn due(&self, now: Instant) -> Option<Run> {
        match self.due {
            _ if self.run.is_some() => None,
            Some(due) if now < due => self.databases.iter().any(|known| known.is_due(now)).then_some(Run::Unread),
            _ => Some(Run::Whole),
        }
    }

    fn found(&self) -> Found {
        Found { databases: self.databases.clone(), coming: self.run == Some(Run::Whole), unlisted: self.unlisted.clone() }
    }
}

/// A host's databases, kept.
#[derive(Default)]
pub struct Scan {
    state: Mutex<State>,
    came: Condvar,
}

impl Scan {
    /// Reads them if it's time to, on threads of its own (read: done, told whether any table's another; those that
    /// didn't answer in time are given longer then, and it's told as each one's come, and once that's done).
    pub fn start(self: &Arc<Self>, ask: Ask, now: Instant, read: impl Fn(bool) + Send + Sync + 'static) {
        let mut state = self.state.lock().unwrap();
        let Some(mut run) = state.due(now) else { return };
        state.run = Some(run);
        drop(state);
        let me = self.clone();
        std::thread::spawn(move || {
            let began = Instant::now();
            // (what came when: the time it's asked again goes by that)
            let clock = || now + began.elapsed();
            loop {
                if !me.read(&ask, run, &clock, &read) {
                    return;
                }
                run = Run::Unread;
            }
        });
    }

    /// What's known now.
    pub fn found(&self) -> Found {
        self.state.lock().unwrap().found()
    }

    /// What's known once that's enough, all of it's read, or it's been waited for this long.
    pub fn wait(&self, most: Duration, enough: impl Fn(&Found) -> bool) -> Found {
        let state = self.state.lock().unwrap();
        let waits = |state: &mut State| state.run == Some(Run::Whole) && !enough(&state.found());
        self.came.wait_timeout_while(state, most, waits).unwrap().0.found()
    }

    /// Does it once nothing more's coming: now, if that's so.
    pub fn then(&self, what: impl FnOnce() + Send + 'static) {
        let mut state = self.state.lock().unwrap();
        if state.run == Some(Run::Whole) {
            state.then.push(Box::new(what));
        } else {
            drop(state);
            what();
        }
    }

    /// No use to anyone now (another host's asked instead): what waits for it goes on.
    pub fn leave(&self) {
        let then = std::mem::take(&mut self.state.lock().unwrap().then);
        then.into_iter().for_each(|what| what());
    }

    /// The list, then each one's tables that are due: whether to go on to those that didn't answer in time.
    fn read(&self, ask: &Ask, run: Run, clock: &(impl Fn() -> Instant + Sync), tell: &(impl Fn(bool) + Sync)) -> bool {
        let told = Mutex::new(self.found());
        let another = |found: Found| {
            let mut told = told.lock().unwrap();
            let another = !found.tables().eq(told.tables());
            *told = found;
            another
        };
        // (nothing waits for a second read: it's given longer, and the next is a while on)
        let (each, late) = match run {
            Run::Whole => (EACH, None),
            Run::Unread => (LATE, Some(AGAIN)),
        };
        let listed = ask(&question(DatabasesWhat::Servers, None), LIST);
        let mut ask_for: VecDeque<Database> = VecDeque::new();
        {
            let (mut state, now) = (self.state.lock().unwrap(), clock());
            let mut keep = AGAIN;
            state.unlisted = None;
            // (with no server running, or no Docker, the host says so as an error: there are none, and it's asked again
            // soon. Not answering is another thing: those known stay)
            let reply = match listed {
                Ok(reply) if reply.error.is_none() || reply.servers.is_some() => {
                    keep = TTL;
                    Some(reply)
                }
                Ok(_) | Err(Error::Refused { .. }) => Some(DatabasesReply::default()),
                Err(why) => {
                    state.unlisted = Some(why.to_string());
                    None
                }
            };
            state.due = Some(now + keep);
            if let Some(reply) = reply {
                let why = reply.error.clone().unwrap_or_else(|| crate::copy::say("lookup.database_no_list", &[]));
                let mut had = std::mem::take(&mut state.databases);
                state.databases = list(reply, &had).into_iter().map(|db| match had.iter().position(|known| known.db == db) {
                    // (a server with no list: it's that which couldn't be read)
                    _ if db.name.is_empty() => Known { read: Some(Err(why.clone())), due: late.map(|late| now + late), ..Known::new(db) },
                    Some(at) => had.swap_remove(at),
                    None => Known::new(db),
                }).collect();
                ask_for = state.databases.iter().filter(|known| !known.db.name.is_empty() && known.is_due(now)).map(|known| known.db.clone()).collect();
            }
        }
        self.came.notify_all();
        let ask_for = Mutex::new(ask_for);
        std::thread::scope(|threads| {
            for _ in 0..AT_ONCE.min(ask_for.lock().unwrap().len()) {
                threads.spawn(|| {
                    loop {
                        let Some(db) = ask_for.lock().unwrap().pop_front() else { return };
                        let (read, again) = match ask(&question(DatabasesWhat::Schema, Some(&db)), each) {
                            Ok(DatabasesReply { error: Some(why), .. }) => (Err(why), Some(AGAIN)),
                            Ok(reply) => (Ok(Arc::new(tables(&db, reply))), Some(TTL)),
                            Err(why) => (Err(why.to_string()), if matches!(why, Error::Timeout) { late } else { Some(AGAIN) }),
                        };
                        let mut state = self.state.lock().unwrap();
                        if let Some(known) = state.databases.iter_mut().find(|known| known.db == db) {
                            known.due = again.map(|again| clock() + again);
                            if read.is_ok() || !matches!(known.read, Some(Ok(_))) {
                                known.read = Some(read);
                            }
                        }
                        let found = (run == Run::Unread).then(|| state.found());
                        drop(state);
                        self.came.notify_all();
                        if found.is_some_and(another) {
                            tell(true);
                        }
                    }
                });
            }
        });
        let mut state = self.state.lock().unwrap();
        state.databases.iter_mut().for_each(|known| known.before = known.read.is_some());
        state.run = None;
        state.run = state.due(clock()).filter(|next| run == Run::Whole && *next == Run::Unread && state.unlisted.is_none());
        let more = state.run.is_some();
        let then = std::mem::take(&mut state.then);
        let changed = another(state.found());
        drop(state);
        self.came.notify_all();
        then.into_iter().for_each(|what| what());
        tell(changed);
        more
    }
}

fn question(what: DatabasesWhat, of: Option<&Database>) -> Databases {
    Databases {
        op: DatabasesOp::Value,
        req: None,
        trace: None,
        what: Some(what),
        container: of.map(|db| db.container.clone()),
        database: of.map(|db| db.name.clone()),
        schema: None,
        table: None,
        sql: None,
    }
}

/// The databases of a list, by server and then name: one with no name for a server that couldn't list its own, before
/// those it had.
fn list(reply: DatabasesReply, had: &[Known]) -> Vec<Database> {
    let mut names = reply.databases.unwrap_or_default();
    let mut servers: BTreeMap<String, String> = names.keys().map(|c| (c.clone(), "postgres".into())).collect();
    servers.extend(reply.servers.unwrap_or_default().into_iter().map(|s| (s.container, s.engine.unwrap_or_else(|| "postgres".into()))));
    servers.into_iter().flat_map(|(container, engine)| {
        let mut names = names.remove(&container).unwrap_or_else(|| {
            let known = had.iter().filter(|known| known.db.container == container && !known.db.name.is_empty());
            std::iter::once(String::new()).chain(known.map(|known| known.db.name.clone())).collect()
        });
        names.sort();
        names.into_iter().map(move |name| Database { container: container.clone(), engine: engine.clone(), name })
    }).collect()
}

fn tables(db: &Database, reply: DatabasesReply) -> Vec<Table> {
    reply.tables.unwrap_or_default().into_iter().map(|t| Table {
        container: db.container.clone(),
        engine: db.engine.clone(),
        database: db.name.clone(),
        schema: t.schema,
        name: t.name,
        columns: t.columns.unwrap_or_default().into_iter().map(|c| c.name).collect(),
    }).collect()
}

#[cfg(test)]
impl Scan {
    /// Read already: each one's server, name and what came of it (None: nothing yet).
    pub fn of<const N: usize>(databases: [(&str, &str, Option<Result<Vec<Table>, &str>>); N]) -> Arc<Self> {
        let at = Instant::now();
        let databases = databases.into_iter().map(|(container, name, read)| {
            let db = Database { container: container.into(), engine: "postgres".into(), name: name.into() };
            Known { read: read.map(|read| read.map(Arc::new).map_err(str::to_owned)), due: Some(at + TTL), ..Known::new(db) }
        }).collect();
        Arc::new(Self { state: Mutex::new(State { databases, due: Some(at + TTL), ..State::default() }), ..Self::default() })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A host that answers when it's told to: "" is its list, else a database's name.
    #[derive(Default)]
    pub struct Slow {
        answers: Mutex<Vec<(String, Result<DatabasesReply, Error>)>>,
        given: Condvar,
        /// What it was asked, and how long it was given.
        pub asked: Mutex<Vec<(String, Duration)>>,
    }

    impl Slow {
        pub fn ask(self: &Arc<Self>) -> Ask {
            let me = self.clone();
            Arc::new(move |request, most| {
                let what = request.database.clone().unwrap_or_default();
                me.asked.lock().unwrap().push((what.clone(), most));
                let mut answers = me.given.wait_while(me.answers.lock().unwrap(), |a| !a.iter().any(|(of, _)| *of == what)).unwrap();
                let at = answers.iter().position(|(of, _)| *of == what).unwrap();
                answers.remove(at).1
            })
        }

        pub fn say(&self, of: &str, answer: Result<serde_json::Value, Error>) {
            let answer = answer.map(|mut fields| {
                fields["op"] = "databases".into();
                serde_json::from_value(fields).unwrap()
            });
            self.answers.lock().unwrap().push((of.into(), answer));
            self.given.notify_all();
        }

        /// One server's databases.
        pub fn list(&self, names: &[&str]) {
            self.say("", Ok(serde_json::json!({ "servers": [{ "container": "pg", "engine": "postgres" }], "databases": { "pg": names } })));
        }

        pub fn tables(&self, of: &str, names: &[&str]) {
            let tables: Vec<_> = names.iter().map(|name| serde_json::json!({ "schema": "public", "name": name, "columns": [] })).collect();
            self.say(of, Ok(serde_json::json!({ "tables": tables })));
        }
    }

    const LONG: Duration = Duration::from_secs(3600);
    /// More than a read in a test takes.
    const SOON: Duration = Duration::from_secs(5);

    fn names(found: &Found) -> Vec<String> {
        found.tables().map(|t| format!("{}.{}", t.database, t.name)).collect()
    }

    fn read(found: &Found, name: &str) -> bool {
        found.databases.iter().any(|known| known.db.name == name && known.read.is_some())
    }

    #[test]
    fn a_name_two_databases_have_is_the_firsts_whichever_answers_first() {
        let (host, scan) = (Arc::new(Slow::default()), Arc::new(Scan::default()));
        let (tx, rx) = std::sync::mpsc::channel();
        scan.start(host.ask(), Instant::now(), move |changed| tx.send(changed).unwrap());
        assert!(scan.found().coming);
        host.list(&["shop", "attic"]); // (listed by name, however they come)
        host.tables("shop", &["orders"]);
        let found = scan.wait(LONG, |f| read(f, "shop"));
        assert!(found.coming && names(&found).is_empty(), "attic may have it too");
        assert_eq!(found.tables_of(|db| db.name == "shop").count(), 1, "but asked for by its database, it's there");
        let (told, then) = std::sync::mpsc::channel();
        scan.then(move || told.send(()).unwrap());
        assert!(then.try_recv().is_err());
        host.tables("attic", &["orders", "boxes"]);
        let found = scan.wait(LONG, |_| false);
        assert_eq!(names(&found), ["attic.orders", "attic.boxes", "shop.orders"]);
        assert!(!found.coming && rx.recv().unwrap(), "read, and told of");
        then.recv().unwrap();
    }

    #[test]
    fn one_that_never_answers_holds_up_nothing_known() {
        let (host, scan, start) = (Arc::new(Slow::default()), Arc::new(Scan::default()), Instant::now());
        scan.start(host.ask(), start, |_| ());
        host.list(&["attic", "shop"]);
        host.tables("attic", &["boxes"]);
        host.tables("shop", &["orders"]);
        scan.wait(LONG, |_| false);
        scan.start(host.ask(), start + TTL / 2, |_| ());
        assert!(!scan.found().coming, "read a moment ago");
        // (read again: neither the list nor attic has answered)
        scan.start(host.ask(), start + TTL + SOON, |_| ());
        assert!(scan.found().coming);
        assert_eq!(names(&scan.wait(LONG, |f| f.tables().any(|t| t.name == "orders"))), ["attic.boxes", "shop.orders"]);
        // (nor has barn, new since: what's in shed, new too, may yet be its)
        host.list(&["attic", "barn", "shed", "shop"]);
        host.tables("shed", &["rakes"]);
        host.tables("shop", &["orders", "returns"]);
        let found = scan.wait(LONG, |f| f.tables().any(|t| t.name == "returns") && read(f, "shed"));
        assert!(found.coming);
        assert_eq!(names(&found), ["attic.boxes", "shop.orders", "shop.returns"]);
        host.tables("barn", &["hay"]);
        assert_eq!(names(&scan.wait(LONG, |f| read(f, "barn"))), ["attic.boxes", "barn.hay", "shed.rakes", "shop.orders", "shop.returns"]);
    }

    #[test]
    fn one_that_couldnt_be_read_is_said_so_and_asked_again_later_not_on_every_use() {
        let (host, scan, start) = (Arc::new(Slow::default()), Arc::new(Scan::default()), Instant::now());
        let (tx, rx) = std::sync::mpsc::channel();
        let told = tx.clone();
        scan.start(host.ask(), start, move |changed| told.send(changed).unwrap());
        host.list(&["attic", "shop"]);
        host.say("attic", Err(Error::Timeout));
        host.tables("shop", &["orders"]);
        let found = scan.wait(LONG, |_| false);
        assert!(!found.coming, "read, as far as it could be");
        assert_eq!(names(&found), ["shop.orders"]);
        let unread: Vec<_> = found.unread().map(|(db, why)| (db.name.as_str(), why)).collect();
        assert_eq!(unread, [("attic", "the host did not answer in time")]);
        assert!(!found.sure_of("pg", "shop") && found.sure_of("pg", "attic"));
        assert!(rx.recv().unwrap());
        // (it's given longer, once, with nothing waiting for it)
        host.list(&["attic", "shop"]);
        host.say("attic", Err(Error::Timeout));
        assert!(!rx.recv().unwrap());
        let asked = |of: &str| host.asked.lock().unwrap().iter().filter(|(what, _)| what == of).map(|(_, most)| *most).collect::<Vec<_>>();
        scan.start(host.ask(), start + AGAIN / 2, |_| ());
        assert_eq!(asked("attic"), [EACH, LATE]);
        scan.start(host.ask(), start + AGAIN + SOON, move |changed| tx.send(changed).unwrap());
        assert!(!scan.found().coming, "a name neither has is no less missing while it's tried again");
        host.list(&["attic", "shop"]);
        host.tables("attic", &["boxes"]);
        assert!(rx.recv().unwrap());
        assert_eq!(names(&scan.found()), ["attic.boxes", "shop.orders"]);
        assert_eq!(asked("shop").len(), 1, "only the one that couldn't be");
    }

    #[test]
    fn tables_that_cant_be_read_again_stay() {
        let (host, scan, start) = (Arc::new(Slow::default()), Arc::new(Scan::default()), Instant::now());
        let (tx, rx) = std::sync::mpsc::channel();
        let read = |at: Instant| {
            let tx = tx.clone();
            scan.start(host.ask(), at, move |changed| tx.send(changed).unwrap());
        };
        read(start);
        host.list(&["shop"]);
        host.tables("shop", &["orders"]);
        assert!(rx.recv().unwrap());
        read(start + TTL + SOON);
        host.list(&["shop"]);
        host.say("shop", Ok(serde_json::json!({ "error": "too many clients" })));
        assert!(!rx.recv().unwrap());
        assert_eq!(names(&scan.found()), ["shop.orders"]);
        read(start + TTL + AGAIN / 2);
        assert!(scan.state.lock().unwrap().run.is_none(), "not at every use");
        read(start + TTL + AGAIN + SOON * 2);
        host.list(&["shop"]);
        host.tables("shop", &["orders", "returns"]);
        assert!(rx.recv().unwrap(), "asked again half a minute on");
        assert!(!rx.recv().unwrap(), "that was all");
        // (nor when its server can't say which it has)
        read(start + TTL * 2 + AGAIN + SOON * 3);
        for _ in 0..2 {
            host.say("", Ok(serde_json::json!({ "servers": [{ "container": "pg" }], "databases": {}, "error": "docker: no answer" })));
            host.tables("shop", &["orders", "returns"]);
        }
        assert!(!rx.recv().unwrap());
        assert_eq!(names(&scan.found()), ["shop.orders", "shop.returns"]);
        assert_eq!(scan.found().unread().collect::<Vec<_>>().iter().map(|(db, why)| (db.name.as_str(), *why)).collect::<Vec<_>>(), [("", "docker: no answer")]);
    }

    #[test]
    fn a_host_with_no_server_has_none_and_one_that_doesnt_answer_keeps_those_known() {
        let (host, scan, start) = (Arc::new(Slow::default()), Arc::new(Scan::default()), Instant::now());
        let read = |at: Instant| {
            let (tx, rx) = std::sync::mpsc::channel();
            scan.start(host.ask(), at, move |changed| {
                let _ = tx.send(changed);
            });
            assert!(scan.found().coming, "a name may be in what's not listed yet");
            rx.recv().unwrap()
        };
        host.say("", Ok(serde_json::json!({ "error": "No Postgres is running" })));
        assert!(!read(start));
        let found = scan.found();
        assert!(found.databases.is_empty() && !found.coming && found.unlisted.is_none());
        host.list(&["shop"]);
        host.tables("shop", &["orders"]);
        assert!(read(start + AGAIN + SOON), "one started since");
        host.say("", Err(Error::Timeout));
        assert!(!read(start + AGAIN + TTL + SOON * 2));
        let found = scan.found();
        assert_eq!(names(&found), ["shop.orders"]);
        assert!(found.unlisted.is_some());
        // (a server whose databases couldn't be listed is one that couldn't be read)
        host.say("", Ok(serde_json::json!({ "servers": [{ "container": "pg" }, { "container": "qg" }], "databases": { "pg": ["shop"] } })));
        host.tables("shop", &["orders"]);
        read(start + AGAIN * 2 + TTL + SOON * 3);
        assert_eq!(scan.found().unread().map(|(db, _)| db.container.as_str()).collect::<Vec<_>>(), ["qg"]);
    }
}
