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
/// How long the list's waited for (a host with many servers, or an older one, asks each in turn), and one's tables.
const LIST: Duration = Duration::from_secs(30);
const EACH: Duration = Duration::from_secs(10);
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
type Read = Result<Arc<Vec<Table>>, String>;

/// The databases as they're known now.
#[derive(Clone, Debug, Default)]
pub struct Found {
    /// In order, each with what came of asking for its tables (None: nothing yet).
    pub databases: Vec<(Database, Option<Read>)>,
    /// Still being read: a name not here may yet be.
    pub coming: bool,
    /// Why there's no list of them, when their host didn't answer.
    pub unlisted: Option<String>,
}

impl Found {
    /// The tables, in order, as far as every database before has answered: more only ever come after these.
    pub fn tables(&self) -> impl Iterator<Item = &Table> {
        self.databases.iter().map_while(|(_, read)| read.as_ref()).flatten().flat_map(|tables| tables.iter())
    }

    /// Those of the databases asked about, whatever's become of the others.
    pub fn tables_of(&self, wanted: impl Fn(&Database) -> bool) -> impl Iterator<Item = &Table> {
        self.databases.iter().filter(move |(db, _)| wanted(db)).filter_map(|(_, read)| read.as_ref()?.as_ref().ok()).flat_map(|tables| tables.iter())
    }

    /// The databases that couldn't be read, and why.
    pub fn unread(&self) -> impl Iterator<Item = (&Database, &str)> {
        self.databases.iter().filter_map(|(db, read)| Some((db, read.as_ref()?.as_ref().err()?.as_str())))
    }

    /// Nothing before this database went unread: what's found in it first is, for good.
    pub fn sure_of(&self, container: &str, name: &str) -> bool {
        self.databases.iter().take_while(|(db, _)| db.container != container || db.name != name).all(|(_, read)| matches!(read, Some(Ok(_))))
    }
}

struct Answer {
    at: Instant,
    read: Read,
}

#[derive(Clone, Copy, PartialEq)]
enum Run {
    /// The list's too old, or there was none.
    Whole,
    /// Only what couldn't be read is asked for again (them, or a list there wasn't): a name's no less missing meanwhile.
    Unread,
}

type Then = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    databases: Vec<(Database, Option<Answer>)>,
    /// When the list last came and whether the host had one, or why it didn't come.
    listed: Option<(Instant, Result<bool, String>)>,
    run: Option<Run>,
    then: Vec<Then>,
}

impl State {
    fn due(&self, now: Instant) -> Option<Run> {
        let older = |at: Instant, than| now.saturating_duration_since(at) >= than;
        match &self.listed {
            _ if self.run.is_some() => None,
            None => Some(Run::Whole),
            Some((at, Ok(true))) if older(*at, TTL) => Some(Run::Whole),
            Some((at, listed)) if *listed != Ok(true) && older(*at, AGAIN) => Some(Run::Unread),
            _ => self.databases.iter().flat_map(|(_, a)| a).any(|a| a.read.is_err() && older(a.at, AGAIN)).then_some(Run::Unread),
        }
    }

    fn found(&self) -> Found {
        Found {
            databases: self.databases.iter().map(|(db, a)| (db.clone(), a.as_ref().map(|a| a.read.clone()))).collect(),
            coming: self.run == Some(Run::Whole),
            unlisted: self.listed.as_ref().and_then(|(_, listed)| listed.as_ref().err().cloned()),
        }
    }
}

/// A host's databases, kept.
#[derive(Default)]
pub struct Scan {
    state: Mutex<State>,
    came: Condvar,
}

impl Scan {
    /// Reads them if it's time to, on threads of its own (then: done, told whether any table's another).
    pub fn start(self: &Arc<Self>, ask: Ask, now: Instant, then: impl FnOnce(bool) + Send + 'static) {
        let mut state = self.state.lock().unwrap();
        let Some(run) = state.due(now) else { return };
        state.run = Some(run);
        drop(state);
        let me = self.clone();
        std::thread::spawn(move || then(me.read(&ask, now)));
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

    fn read(&self, ask: &Ask, now: Instant) -> bool {
        let before = self.found();
        let listed = ask(&question(DatabasesWhat::Servers, None), LIST);
        let mut ask_for: VecDeque<Database> = VecDeque::new();
        {
            let mut state = self.state.lock().unwrap();
            // (with no server running, or no Docker, the host says so as an error: there are none, and it's asked again
            // soon. Not answering is another thing: those known stay)
            let listed = match listed {
                Ok(reply) if reply.error.is_none() => Ok((reply, true)),
                Ok(_) | Err(Error::Refused { .. }) => Ok((DatabasesReply::default(), false)),
                Err(why) => Err(why.to_string()),
            };
            state.listed = Some((now, listed.as_ref().map(|(_, any)| *any).map_err(Clone::clone)));
            if let Ok((reply, _)) = listed {
                let mut had = std::mem::take(&mut state.databases);
                state.databases = list(reply).into_iter().map(|db| {
                    let kept = had.iter().position(|(d, _)| *d == db).and_then(|at| had.swap_remove(at).1);
                    // (a server with no list: it's that which couldn't be read)
                    let unlisted = || db.name.is_empty().then(|| Answer { at: now, read: Err(crate::copy::say("lookup.database_no_list", &[])) });
                    let answer = unlisted().or(kept);
                    (db, answer)
                }).collect();
                let old = |a: &Answer| now.saturating_duration_since(a.at) >= if a.read.is_ok() { TTL } else { AGAIN };
                ask_for = state.databases.iter().filter(|(db, answer)| !db.name.is_empty() && answer.as_ref().is_none_or(old)).map(|(db, _)| db.clone()).collect();
            }
        }
        self.came.notify_all();
        let ask_for = Mutex::new(ask_for);
        std::thread::scope(|threads| {
            for _ in 0..AT_ONCE.min(ask_for.lock().unwrap().len()) {
                threads.spawn(|| {
                    loop {
                        let Some(db) = ask_for.lock().unwrap().pop_front() else { return };
                        let reply = ask(&question(DatabasesWhat::Schema, Some(&db)), EACH);
                        let read = match reply {
                            Ok(DatabasesReply { error: Some(why), .. }) => Err(why),
                            Ok(reply) => Ok(Arc::new(tables(&db, reply))),
                            Err(why) => Err(why.to_string()),
                        };
                        let mut state = self.state.lock().unwrap();
                        if let Some((_, answer)) = state.databases.iter_mut().find(|(d, _)| *d == db) {
                            *answer = Some(Answer { at: now, read });
                        }
                        drop(state);
                        self.came.notify_all();
                    }
                });
            }
        });
        let mut state = self.state.lock().unwrap();
        state.run = None;
        let then = std::mem::take(&mut state.then);
        let changed = !state.found().tables().eq(before.tables());
        drop(state);
        self.came.notify_all();
        then.into_iter().for_each(|what| what());
        changed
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

/// The databases of a list, by server and then name.
fn list(reply: DatabasesReply) -> Vec<Database> {
    let mut names = reply.databases.unwrap_or_default();
    let mut servers: BTreeMap<String, String> = names.keys().map(|c| (c.clone(), "postgres".into())).collect();
    servers.extend(reply.servers.unwrap_or_default().into_iter().map(|s| (s.container, s.engine.unwrap_or_else(|| "postgres".into()))));
    servers.into_iter().flat_map(|(container, engine)| {
        let mut names = names.remove(&container).unwrap_or_else(|| vec![String::new()]);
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
            (db, read.map(|read| Answer { at, read: read.map(Arc::new).map_err(str::to_owned) }))
        }).collect();
        Arc::new(Self { state: Mutex::new(State { databases, listed: Some((at, Ok(true))), ..State::default() }), ..Self::default() })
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
        pub asked: Mutex<Vec<String>>,
    }

    impl Slow {
        pub fn ask(self: &Arc<Self>) -> Ask {
            let me = self.clone();
            Arc::new(move |request, _| {
                let what = request.database.clone().unwrap_or_default();
                me.asked.lock().unwrap().push(what.clone());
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

    fn names(found: &Found) -> Vec<String> {
        found.tables().map(|t| format!("{}.{}", t.database, t.name)).collect()
    }

    fn read(found: &Found, name: &str) -> bool {
        found.databases.iter().any(|(db, read)| db.name == name && read.is_some())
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
        scan.start(host.ask(), start + TTL, |_| ());
        assert!(scan.found().coming);
        assert_eq!(names(&scan.wait(LONG, |f| f.tables().any(|t| t.name == "orders"))), ["attic.boxes", "shop.orders"]);
        host.list(&["attic", "shop"]);
        host.tables("shop", &["orders", "returns"]);
        let found = scan.wait(LONG, |f| f.tables().any(|t| t.name == "returns"));
        assert!(found.coming);
        assert_eq!(names(&found), ["attic.boxes", "shop.orders", "shop.returns"]);
    }

    #[test]
    fn one_that_couldnt_be_read_is_said_so_and_asked_again_later_not_on_every_use() {
        let (host, scan, start) = (Arc::new(Slow::default()), Arc::new(Scan::default()), Instant::now());
        scan.start(host.ask(), start, |_| ());
        host.list(&["attic", "shop"]);
        host.say("attic", Err(Error::Timeout));
        host.tables("shop", &["orders"]);
        let found = scan.wait(LONG, |_| false);
        assert!(!found.coming, "read, as far as it could be");
        assert_eq!(names(&found), ["shop.orders"]);
        let unread: Vec<_> = found.unread().map(|(db, why)| (db.name.as_str(), why)).collect();
        assert_eq!(unread, [("attic", "the host did not answer in time")]);
        assert!(!found.sure_of("pg", "shop") && found.sure_of("pg", "attic"));
        scan.start(host.ask(), start + AGAIN / 2, |_| ());
        assert_eq!(host.asked.lock().unwrap().iter().filter(|of| *of == "attic").count(), 1);
        let (tx, rx) = std::sync::mpsc::channel();
        scan.start(host.ask(), start + AGAIN, move |changed| tx.send(changed).unwrap());
        assert!(!scan.found().coming, "a name neither has is no less missing while it's tried again");
        host.list(&["attic", "shop"]);
        host.tables("attic", &["boxes"]);
        assert!(rx.recv().unwrap());
        assert_eq!(names(&scan.found()), ["attic.boxes", "shop.orders"]);
        assert_eq!(host.asked.lock().unwrap().iter().filter(|of| *of == "shop").count(), 1, "only the one that couldn't be");
    }

    #[test]
    fn a_host_with_no_server_has_none_and_one_that_doesnt_answer_keeps_those_known() {
        let (host, scan, start) = (Arc::new(Slow::default()), Arc::new(Scan::default()), Instant::now());
        let read = |at: Instant| {
            let (tx, rx) = std::sync::mpsc::channel();
            scan.start(host.ask(), at, move |changed| tx.send(changed).unwrap());
            rx.recv().unwrap()
        };
        host.say("", Ok(serde_json::json!({ "error": "No Postgres is running" })));
        assert!(!read(start));
        let found = scan.found();
        assert!(found.databases.is_empty() && !found.coming && found.unlisted.is_none());
        host.list(&["shop"]);
        host.tables("shop", &["orders"]);
        assert!(read(start + AGAIN), "one started since");
        host.say("", Err(Error::Timeout));
        assert!(!read(start + AGAIN + TTL));
        let found = scan.found();
        assert_eq!(names(&found), ["shop.orders"]);
        assert!(found.unlisted.is_some());
        // (a server whose databases couldn't be listed is one that couldn't be read)
        host.say("", Ok(serde_json::json!({ "servers": [{ "container": "pg" }, { "container": "qg" }], "databases": { "pg": ["shop"] } })));
        host.tables("shop", &["orders"]);
        read(start + AGAIN * 2 + TTL);
        assert_eq!(scan.found().unread().map(|(db, _)| db.container.as_str()).collect::<Vec<_>>(), ["qg"]);
    }
}
