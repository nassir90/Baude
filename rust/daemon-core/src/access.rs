//! What each operator may do on this host, and who its chats are shared with.
//!
//! One ladder. Each level has all of those before it, because it can reach it anyway: a transcript is a file, an agent
//! reads the machine for whoever it works for, and a shell can do all of it and edit these rules. A chat's shares add
//! to what the host's level gives, for that chat. There are no denials and no order: the most that applies counts.
//!
//! explain() answers from the same functions that enforce, so what it says is what happens.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use baude_wire::{Outgoing, Request, types as wire};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    given::Lenient,
    server::{Origin, Req, Server, failed},
    state::{Session, is_id, new_id, now, number, shorten},
    wording::{say, say_with},
};

/// What somebody may do on a host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Level {
    #[default]
    None,
    BaudeRead,
    HostRead,
    BaudeWrite,
    HostWrite,
}

const LEVELS: [Level; 5] = [Level::None, Level::BaudeRead, Level::HostRead, Level::BaudeWrite, Level::HostWrite];

/// What somebody may do with one chat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Right {
    #[default]
    None,
    Read,
    Ask,
    Write,
}

const RIGHTS: [Right; 4] = [Right::None, Right::Read, Right::Ask, Right::Write];

/// t as another of the wire's enums of the same names (each field's is a type of its own there).
fn same<T: DeserializeOwned>(t: &impl Serialize) -> Option<T> {
    serde_json::to_value(t).ok().and_then(|v| serde_json::from_value(v).ok())
}

impl Level {
    /// One of the wire's level enums as a Level.
    pub fn of(given: &impl Serialize) -> Level {
        same(given).unwrap_or_default()
    }

    /// It as one of the wire's level enums.
    pub fn wire<T: DeserializeOwned>(self) -> Option<T> {
        same(&self)
    }

    pub fn id(self) -> String {
        crate::state::tag(&self)
    }

    /// Its name, as the apps show it.
    pub fn label(self) -> String {
        say(&format!("access.level_{}", self.id()), &[])
    }

    /// What it lets one do, each in words.
    fn can(self) -> Vec<String> {
        LEVELS.iter().filter(|l| **l <= self).map(|l| if *l == Level::None { "see".into() } else { l.id() }).map(can).collect()
    }
}

impl Right {
    pub fn id(self) -> String {
        crate::state::tag(&self)
    }

    fn can(self) -> Vec<String> {
        RIGHTS.iter().filter(|r| **r <= self && **r != Right::None).map(|r| can(format!("share_{}", r.id()))).collect()
    }
}

fn can(what: String) -> String {
    say(&format!("access.can_{what}"), &[])
}

/// Who a grant or a share is to: an operator, one machine, or every operator admitted here.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub(crate) enum Who {
    Operator(String),
    Machine(String),
    Operators,
}

impl From<Who> for String {
    fn from(who: Who) -> String {
        match who {
            Who::Operator(id) => format!("operator:{id}"),
            Who::Machine(id) => format!("machine:{id}"),
            Who::Operators => "operators".into(),
        }
    }
}

impl TryFrom<String> for Who {
    type Error = String;

    fn try_from(text: String) -> Result<Who, String> {
        match text.split_once(':') {
            Some(("operator", id)) if is_id(id) => Ok(Who::Operator(id.to_owned())),
            Some(("machine", id)) if is_id(id) => Ok(Who::Machine(id.to_owned())),
            None if text == "operators" => Ok(Who::Operators),
            _ => Err(say("access.bad_change", &[])),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Grant {
    who: Who,
    level: Level,
    #[serde(default)]
    by: Option<String>,
    #[serde(default)]
    at: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Share {
    who: Who,
    level: Right,
    #[serde(default)]
    by: Option<String>,
    #[serde(default)]
    at: Option<f64>,
}

/// Who a chat's shared with.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ChatAccess {
    pub shares: Vec<Share>,
    /// Only they, and whoever may read the host's files.
    pub only: bool,
}

impl ChatAccess {
    fn of(session: &Session) -> Self {
        Self { shares: session.meta.shares.clone(), only: session.meta.only }
    }

    fn shown(&self) -> wire::AccessChat {
        wire::AccessChat {
            shares: self
                .shares
                .iter()
                .filter_map(|s| Some(wire::Share { who: s.who.clone().into(), level: same(&s.level)?, by: Some(s.by.clone()), at: Some(s.at.map(number)) }))
                .collect(),
            only: Some(self.only),
        }
    }

    pub fn wire_shares(meta: &crate::meta::SessionMeta) -> Vec<wire::Share> {
        Self { shares: meta.shares.clone(), only: meta.only }.shown().shares
    }
}

/// access.json.
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    grants: Vec<Grant>,
}

/// One change made, as access-log.jsonl keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Change {
    id: String,
    at: f64,
    #[serde(default)]
    by: Option<String>,
    #[serde(default)]
    session: Option<String>,
    #[serde(default)]
    title: Option<String>,
    /// None: whether only those the chat's shared with may use it.
    #[serde(default)]
    who: Option<Who>,
    #[serde(default)]
    was: Option<String>,
    #[serde(default)]
    now: Option<String>,
    #[serde(default)]
    undoes: Option<String>,
}

impl Change {
    fn shown(&self) -> wire::AccessChange {
        wire::AccessChange {
            id: self.id.clone(),
            at: number(self.at),
            by: Some(self.by.clone()),
            session: Some(self.session.clone()),
            title: Some(self.title.clone()),
            who: self.who.clone().map(String::from).unwrap_or_default(),
            was: Some(self.was.clone()),
            now: Some(self.now.clone()),
            undoes: Some(self.undoes.clone()),
            only: Some(self.who.is_none()),
        }
    }
}

/// One change's log, no longer than this many lines read back.
const LOG_SHOWN: usize = 200;

#[derive(Clone)]
pub(crate) struct Access {
    dir: PathBuf,
    /// The operator whose machine this is: never refused.
    pub owner: Option<String>,
    grants: Vec<Grant>,
}

/// One of those a connection acts for: the operator, or the machine where it has none.
#[derive(Clone, Copy)]
struct Party<'a> {
    operator: Option<&'a str>,
    member: Option<&'a str>,
}

impl Party<'_> {
    fn is(&self, who: &Who, admitted: bool) -> bool {
        match who {
            Who::Operator(id) => self.operator == Some(id),
            Who::Machine(id) => self.member == Some(id),
            Who::Operators => admitted,
        }
    }
}

impl Origin {
    /// Is it this machine's own user's, through a chat of theirs here?
    fn own_users(&self) -> bool {
        self.chat && self.ours && self.verified
    }

    /// Those whose rights it needs: its machine's, and the operator a chat there acts for, if that's another.
    fn parties(&self) -> impl Iterator<Item = Party<'_>> {
        let machine = Party { operator: self.operator.as_deref(), member: Some(self.member.as_str()) };
        // (a chat's tools here act for its operator alone: the machine is this one)
        let machine = (!self.chat).then_some(machine);
        let acting = self.acting.as_deref().map(|id| Party { operator: Some(id), member: None });
        let nobody = (machine.is_none() && acting.is_none()).then_some(Party { operator: None, member: Some(self.member.as_str()) });
        machine.into_iter().chain(acting).chain(nobody)
    }
}

impl Access {
    /// The rules kept, or those an older host kept, as the levels they really reached: known, the members pinned.
    pub fn load(dir: &Path, known: &[String]) -> (Self, Option<old::Rules>) {
        let path = dir.join("access.json");
        let mut access = Self { dir: dir.to_owned(), owner: None, grants: Vec::new() };
        let text = match fs::read(&path) {
            Ok(text) => text,
            // (no rules yet: as a host from before had it)
            Err(issue) if issue.kind() == std::io::ErrorKind::NotFound => b"{}".to_vec(),
            Err(issue) => {
                eprintln!("access: {}: {issue}: nobody else has access here", path.display());
                return (access, None);
            }
        };
        if let Ok(kept) = serde_json::from_slice::<Lenients>(&text) {
            access.grants = kept.grants.into_iter().filter_map(|Lenient(g)| g).collect();
            return (access, None);
        }
        // (one that's there and can't be read: nobody but this machine's owner, till it's mended or set again. As no
        // rules, it would be everybody's)
        if !serde_json::from_slice::<serde_json::Value>(&text).is_ok_and(|v| v.is_object()) {
            eprintln!("access: {} can't be read: nobody else has access here", path.display());
            return (access, None);
        }
        // (an older host's rules, or none: everybody, but for changing the rules)
        let rules = old::Rules::read(&text);
        access.grants = known
            .iter()
            .map(|m| Grant { who: Who::Machine(m.clone()), level: rules.level(m), by: None, at: Some(now()) })
            // (one those rules left with nothing is kept as that: linking over ssh gives what isn't said)
            .collect();
        if path.exists() {
            let _ = crate::state::write_atomic(&dir.join("access-before-operators.json"), &text);
        }
        if let Err(issue) = access.save() {
            eprintln!("access: {issue}");
        }
        (access, Some(rules))
    }

    fn save(&self) -> Result<(), String> {
        // strict: a rule that couldn't be kept wasn't set.
        crate::atomic::write_json(
            &self.dir.join("access.json"),
            &Kept { grants: self.grants.clone() },
            Some(1),
            crate::atomic::Options { mode: None, strict: true },
        )
        .map(|_| ())
        .map_err(|issue| format!("access.json: {issue}"))
    }

    /// Is a member named by a rule (its pin is kept, then: whoever took its id later would have its level)?
    pub fn names(&self, member: &str) -> bool {
        self.grants.iter().any(|g| g.who == Who::Machine(member.to_owned()))
    }

    fn admitted(&self, operator: Option<&str>) -> bool {
        operator.is_some_and(|id| Some(id) == self.owner.as_deref() || self.grants.iter().any(|g| g.who == Who::Operator(id.to_owned())))
    }

    /// Whose doing a connection's is: the operator a chat's tools act for, where it's a chat here or its machine could do
    /// it all here anyway (one with less could name anybody), or else its machine's.
    pub fn who<'a>(&self, origin: &'a Origin) -> Option<&'a str> {
        let machine = Party { operator: origin.operator.as_deref(), member: Some(&origin.member) };
        let believed = origin.chat || origin.verified && self.level_of(machine) == Level::HostWrite;
        origin.acting.as_deref().filter(|_| believed).or(origin.operator.as_deref())
    }

    fn level_of(&self, party: Party) -> Level {
        if party.operator.is_some() && party.operator == self.owner.as_deref() {
            return Level::HostWrite;
        }
        let admitted = self.admitted(party.operator);
        self.grants.iter().filter(|g| party.is(&g.who, admitted)).map(|g| g.level).max().unwrap_or_default()
    }

    /// What a connection may do on the host (origin None: its own user, who could do it all anyway).
    pub fn level(&self, origin: Option<&Origin>) -> Level {
        let Some(origin) = origin else { return Level::HostWrite };
        if !origin.verified {
            return Level::None;
        }
        let least = if origin.own_users() {
            Level::HostWrite
        } else {
            origin.parties().map(|p| self.level_of(p)).min().unwrap_or_default()
        };
        origin.most.map_or(least, |most| least.min(most))
    }

    fn right_of(&self, party: Party, session: &Session) -> Right {
        let level = self.level_of(party);
        if level == Level::HostWrite {
            return Right::Write;
        }
        let own = ChatAccess::of(session);
        let shared = own
            .shares
            .iter()
            .filter(|s| party.is(&s.who, self.admitted(party.operator)))
            .map(|s| s.level)
            .max()
            .unwrap_or_default();
        let hidden = own.only && level < Level::HostRead;
        let hosts = match level {
            Level::BaudeWrite if self.started(party, session) => Right::Write,
            // (a copy that only answers: whoever asked for it writes to it, on a share alone too)
            _ if session.meta.asks && self.started(party, session) => Right::Write,
            _ if hidden => Right::None,
            Level::None => Right::None,
            Level::BaudeWrite => Right::Ask,
            _ => Right::Read,
        };
        shared.max(hosts)
    }

    /// Is a chat one a party started?
    fn started(&self, party: Party, session: &Session) -> bool {
        match (&session.meta.operator, &session.meta.started_by) {
            (Some(theirs), _) => party.operator == Some(theirs),
            (None, Some(by)) => party.member == Some(&by.id),
            (None, None) => false,
        }
    }

    /// What a connection may do with a chat.
    pub fn right(&self, origin: Option<&Origin>, session: &Session) -> Right {
        let Some(origin) = origin else { return Right::Write };
        if !origin.verified {
            return Right::None;
        }
        // (a chat's own tools on itself: its docs, its asks)
        if origin.chat && origin.session.as_deref() == Some(session.session_id()) {
            return Right::Write;
        }
        let own = origin.own_users();
        let by = session.meta.started_by.as_ref();
        let least = if own {
            Right::Write
        } else if origin.acting.is_some()
            && by.is_some_and(|by| by.id == origin.member && by.acting == origin.acting)
            && self.level(Some(origin)) >= Level::BaudeWrite
        {
            // (one a chat of the same operator's, on the same machine, started here)
            Right::Write
        } else {
            origin.parties().map(|p| self.right_of(p, session)).min().unwrap_or_default()
        };
        let most = match origin.most {
            Some(Level::None) => Right::None,
            Some(Level::BaudeRead | Level::HostRead) => Right::Read,
            // (a sandboxed agent of somebody's with Host Write: writing in a chat with no sandbox would be its way out)
            Some(Level::BaudeWrite) if own || origin.parties().all(|p| self.level_of(p) == Level::HostWrite) => {
                let kept_in = by.and_then(|by| by.most).is_some_and(|most| most <= Level::BaudeWrite);
                if kept_in { Right::Write } else { Right::Ask }
            }
            Some(Level::BaudeWrite | Level::HostWrite) | None => Right::Write,
        };
        least.min(most)
    }

    /// May a connection do what needs a level; of a chat, reading or writing it by its shares too?
    pub fn allows(&self, origin: Option<&Origin>, needs: Level, session: Option<&Session>) -> bool {
        match (session, needs) {
            (Some(session), Level::BaudeRead) => self.right(origin, session) >= Right::Read,
            (Some(session), Level::BaudeWrite) => self.right(origin, session) >= Right::Write,
            _ => self.level(origin) >= needs,
        }
    }

    /// The level that would let somebody refused do what needs one: writing in a chat they didn't start takes Host
    /// Write (or a share of it), as Baude Write only asks of others'.
    pub fn lacking(&self, origin: Option<&Origin>, needs: Level, session: Option<&Session>) -> Level {
        match (origin, session) {
            (Some(origin), Some(session)) if needs == Level::BaudeWrite && !origin.parties().all(|p| self.started(p, session)) => {
                Level::HostWrite
            }
            _ => needs,
        }
    }

    /// A level given by an invitation as it's used.
    pub fn invited(&mut self, operator: &str, level: Level, by: Option<String>) -> Result<(), String> {
        let who = Who::Operator(operator.to_owned());
        let was = self.grants.iter().find(|g| g.who == who).map(|g| g.level);
        // (somebody who has more here already keeps it)
        if was.is_none_or(|was| was < level) {
            self.put(&who, Some(level), by.clone())?;
            self.log(&Change::new(by, None, Some(who), was.map(Level::id), Some(level.id())));
        }
        Ok(())
    }

    /// A machine whose user has an account on this one (it linked over ssh): it has a shell here anyway.
    pub fn has_shell(&mut self, member: &str) {
        let who = Who::Machine(member.to_owned());
        if !self.grants.iter().any(|g| g.who == who) {
            if let Err(issue) = self.put(&who, Some(Level::HostWrite), self.owner.clone()) {
                eprintln!("access: {issue}");
                return;
            }
            self.log(&Change::new(self.owner.clone(), None, Some(who), None, Some(Level::HostWrite.id())));
        }
    }

    fn unlinked(&mut self, member: &str, by: Option<String>) {
        let who = Who::Machine(member.to_owned());
        let Some(was) = self.grants.iter().find(|g| g.who == who).map(|g| g.level) else { return };
        match self.put(&who, None, by.clone()) {
            Ok(()) => self.log(&Change::new(by, None, Some(who), Some(was.id()), None)),
            Err(issue) => eprintln!("access: {issue}"),
        }
    }

    fn put(&mut self, who: &Who, level: Option<Level>, by: Option<String>) -> Result<(), String> {
        let before = self.grants.clone();
        self.set(who, level, by);
        self.save().inspect_err(|_| self.grants = before)
    }

    fn set(&mut self, who: &Who, level: Option<Level>, by: Option<String>) {
        self.grants.retain(|g| g.who != *who);
        if let Some(level) = level {
            self.grants.push(Grant { who: who.clone(), level, by, at: Some(now()) });
        }
    }

    fn log(&self, change: &Change) {
        use std::io::Write;
        let line = serde_json::to_string(change).unwrap_or_default();
        let wrote = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("access-log.jsonl"))
            .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()));
        if let Err(issue) = wrote {
            eprintln!("access: access-log.jsonl: {issue}");
        }
    }

    /// The changes made, the latest first.
    fn changes(&self) -> Vec<Change> {
        let text = fs::read_to_string(self.dir.join("access-log.jsonl")).unwrap_or_default();
        text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }
}

#[derive(Deserialize)]
struct Lenients {
    grants: Vec<Lenient<Option<Grant>>>,
}

impl Change {
    fn new(by: Option<String>, session: Option<&Session>, who: Option<Who>, was: Option<String>, now_: Option<String>) -> Self {
        Self {
            id: new_id(),
            at: now(),
            by,
            session: session.map(|s| s.session_id().to_owned()),
            title: session.and_then(Session::title),
            who,
            was,
            now: now_,
            undoes: None,
        }
    }
}

/// A machine unlinked: what its own id was given goes too, on the host and in each chat, as another could come by the id.
pub(crate) fn unlinked(server: &mut Server, conn: u64, member: &str) {
    let by = operator_of(server, conn);
    server.access.unlinked(member, by.clone());
    let set = Set::Share(Who::Machine(member.to_owned()), None);
    for session in server.sessions.values_mut().filter(|s| lent_to(s, member)) {
        let mut own = ChatAccess::of(session);
        let (who, was, now_) = apply(&mut own, &set, by.clone());
        session.meta.shares = own.shares;
        if let Err(issue) = session.save(&server.dir) {
            eprintln!("access: {}: {issue}", session.session_id());
        }
        server.access.log(&Change::new(by.clone(), Some(session), who, was, now_));
    }
}

/// Is a chat shared with a machine by its id?
pub(crate) fn lent_to(session: &Session, member: &str) -> bool {
    session.meta.shares.iter().any(|s| matches!(&s.who, Who::Machine(id) if id == member))
}

/// Who a connection acts for, as what it does is recorded: an operator, if one's known.
pub(crate) fn operator_of(server: &Server, conn: u64) -> Option<String> {
    match server.connections.get(&conn).map(|c| &c.origin) {
        Some(Some(origin)) => server.access.who(origin).map(str::to_owned),
        // (its own user's, or the host itself)
        _ => server.operators.own(),
    }
}

/// Whose drafts and unread marks a connection's are: None for this machine's own user's (till it has an operator, whoever
/// has Host Write here is them), or an operator, or a machine with none.
pub(crate) fn reader(server: &Server, conn: u64) -> Option<String> {
    let origin = server.connections.get(&conn)?.origin.as_ref()?;
    let who = server.access.who(origin);
    let own = match server.operators.own() {
        Some(own) => who == Some(&own),
        None => server.access.level(Some(origin)) == Level::HostWrite,
    };
    (!own).then(|| who.unwrap_or(&origin.member).to_owned())
}

/// The request numbered req refused: the level its asker needs here.
pub(crate) fn denied(server: &Server, req: Req, needs: Level) -> wire::Error {
    let detail = say_with("access.needs", &[("level", needs.label().into()), ("host", server.name().into())]);
    wire::Error {
        req,
        error: "access denied".into(),
        code: Some(wire::ErrorCode::AccessDenied),
        detail: Some(detail),
        denied: needs.wire(),
        ..Default::default()
    }
}

/// A request to do with a chat refused: the level its asker needs, or that the chat be shared with them, where that would
/// do as well.
pub(crate) fn denied_chat(server: &Server, conn: u64, req: Req, needs: Level, session: &Session) -> wire::Error {
    let level = server.lacking(conn, needs, session);
    let mut refused = denied(server, req, level);
    if level != needs {
        refused.detail = Some(say_with("access.needs_share", &[("level", level.label().into()), ("host", server.name().into())]));
    }
    refused
}

/// Is a chat conn's own: whoever started it, or anybody with Host Write? They share it, move it and delete it.
pub(crate) fn owns(server: &Server, conn: u64, session: &Session) -> bool {
    let origin = server.connections.get(&conn).and_then(|c| c.origin.as_ref());
    server.access.level(origin) == Level::HostWrite
        || origin.is_some_and(|o| {
            !o.chat && server.access.level(Some(o)) >= Level::BaudeWrite && o.parties().all(|p| server.access.started(p, session))
        })
}

pub(crate) fn handle(server: &mut Server, conn: u64, request: &Request) -> Outgoing {
    let req = Some(request.req().cloned());
    let error = |issue: String| failed(req.clone(), issue).into();
    let sid = match request {
        Request::AccessSet(set) => set.session.clone().flatten(),
        Request::Access(a) => a.session.clone().flatten(),
        Request::AccessExplain(a) => a.session.clone().flatten().or_else(|| a.set.as_ref().and_then(|s| s.session.clone().flatten())),
        _ => None,
    };
    if let Some(sid) = &sid
        && server.sessions.get(sid).is_none_or(|s| !server.allowed(conn, Level::BaudeRead, Some(s)))
    {
        return failed(req, format!("no session {sid}")).into();
    }
    let change = match request {
        Request::AccessExplain(asked) => return explain(server, req.clone(), sid.as_deref(), asked).unwrap_or_else(error),
        Request::AccessSet(set) => match change(server, conn, sid.as_deref(), set) {
            Ok(change) => {
                crate::policy::hold(server);
                server.dirty = true;
                server.info_dirty.set();
                Some(change)
            }
            Err(Refused::Needs(level)) => return denied(server, req, level).into(),
            Err(Refused::Because(why)) => return error(why),
        },
        _ => None,
    };
    let chat = sid.as_ref().and_then(|sid| server.sessions.get(sid)).map(|s| ChatAccess::of(s).shown());
    let state = state(server, conn);
    match (request, change) {
        (Request::AccessSet(_), Some(change)) => {
            wire::AccessSetReply { req, state, session: Some(sid), chat: Some(chat), change: Some(change.shown()), ..Default::default() }.into()
        }
        _ => {
            let log = matches!(request, Request::Access(a) if a.log == Some(true)).then(|| {
                let sees = |c: &Change| {
                    c.session.as_ref().is_none_or(|sid| {
                        server.sessions.get(sid).is_some_and(|s| server.allowed(conn, Level::BaudeRead, Some(s)))
                    })
                };
                server.access.changes().iter().filter(|c| sees(c)).take(LOG_SHOWN).map(Change::shown).collect()
            });
            wire::AccessReply { req, state, session: Some(sid), chat: Some(chat), log, ..Default::default() }.into()
        }
    }
}

/// The machines a rule can name: those reached, lately or by a rule, that no operator has claimed.
fn machines(server: &Server) -> Vec<wire::AccessMember> {
    let view = server.mesh.state().view();
    let reached = view.members.iter().flatten().map(|m| (Some(m.id.clone()), m.name.clone()));
    let gone = view.gone.iter().flatten().map(|g| (g.id.clone(), g.name.clone()));
    let named = server.access.grants.iter().filter_map(|g| match &g.who {
        Who::Machine(id) => Some((Some(id.clone()), None)),
        _ => None,
    });
    let mut listed = BTreeSet::from([server.id().to_owned()]);
    let mut all = Vec::new();
    for (id, name) in reached.chain(gone).chain(named) {
        if let Some(id) = id.filter(|id| is_id(id) && server.operators.of_member(id).is_none())
            && listed.insert(id.clone())
        {
            let name = name.unwrap_or_else(|| server.mesh.state().name(server.id(), server.name(), &id));
            all.push(wire::AccessMember { id, name });
        }
    }
    all
}

fn state(server: &Server, conn: u64) -> wire::AccessState {
    let level = server.level(conn);
    wire::AccessState {
        host: server.name().to_owned(),
        owner: Some(server.access.owner.clone()),
        grants: server
            .access
            .grants
            .iter()
            .filter_map(|g| Some(wire::Grant { who: g.who.clone().into(), level: g.level.wire()?, by: Some(g.by.clone()), at: Some(g.at.map(number)) }))
            .collect(),
        operators: Some(server.operators.roster()),
        machines: Some(machines(server)),
        level: level.wire().unwrap_or(wire::AccessStateLevel::None),
        editable: level == Level::HostWrite,
    }
}

enum Refused {
    Needs(Level),
    Because(String),
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Refused::Because(why)
    }
}

/// What a request asks to set.
enum Set {
    Level(Who, Option<Level>),
    Share(Who, Option<Right>),
    Only(bool),
}

impl Set {
    /// (a field given as null: set to nothing; left out: not what's asked)
    fn read(
        chat: bool,
        who: Option<&str>,
        level: Option<Option<Level>>,
        share: Option<Option<Right>>,
        only: Option<bool>,
    ) -> Result<Set, String> {
        let bad = || say("access.bad_change", &[]);
        let who = who.map(|w| Who::try_from(w.to_owned())).transpose()?;
        match (chat, who, level, share, only) {
            (false, Some(who), Some(level), None, None) => Ok(Set::Level(who, level)),
            (true, Some(who), None, Some(share), None) => Ok(Set::Share(who, share)),
            (true, None, None, None, Some(only)) => Ok(Set::Only(only)),
            _ => Err(bad()),
        }
    }

    /// Is who it names somebody known here, and not the owner?
    fn check(&self, server: &Server) -> Result<(), String> {
        let (Set::Level(who, _) | Set::Share(who, _)) = self else { return Ok(()) };
        let known = match who {
            Who::Operator(id) if server.access.owner.as_ref() == Some(id) => {
                return Err(say_with("access.owner_set", &[("name", server.operators.name(id).into())]));
            }
            Who::Operator(id) => server.operators.profile(id).is_some(),
            Who::Machine(id) => server.mesh.state().pinned(id).is_some() || server.access.names(id),
            Who::Operators => true,
        };
        known.then_some(()).ok_or_else(|| say("access.not_known", &[]))
    }
}

pub(crate) fn of_text<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(text.to_owned())).ok()
}

fn change(server: &mut Server, conn: u64, sid: Option<&str>, asked: &wire::AccessSet) -> Result<Change, Refused> {
    let (sid, set, undoes) = if let Some(id) = &asked.undo {
        let past = server.access.changes().into_iter().find(|c| c.id == *id).ok_or_else(|| say("access.no_change_id", &[]))?;
        let was = past.was.as_deref();
        let set = match (&past.session, past.who) {
            (None, Some(who)) => Set::Level(who, was.and_then(of_text)),
            (Some(_), Some(who)) => Set::Share(who, was.and_then(of_text)),
            (_, None) => Set::Only(was.is_some()),
        };
        (past.session, set, Some(past.id))
    } else {
        let level = asked.level.as_ref().map(|l| l.as_ref().map(Level::of));
        let share = asked.share.as_ref().map(|s| s.as_ref().and_then(same));
        let set = Set::read(sid.is_some(), asked.who.as_deref(), level, share, asked.only)?;
        set.check(server)?;
        (sid.map(str::to_owned), set, None)
    };
    let by = operator_of(server, conn);
    let Some(sid) = sid else {
        if server.level(conn) < Level::HostWrite {
            return Err(Refused::Needs(Level::HostWrite));
        }
        let Set::Level(who, level) = set else { return Err(say("access.bad_change", &[]).into()) };
        let was = server.access.grants.iter().find(|g| g.who == who).map(|g| g.level.id());
        server.access.put(&who, level, by.clone())?;
        let change = Change { undoes, ..Change::new(by, None, Some(who), was, level.map(Level::id)) };
        server.access.log(&change);
        return Ok(change);
    };
    let session = server.sessions.get(&sid).ok_or_else(|| format!("no session {sid}"))?;
    if !owns(server, conn, session) {
        return Err(Refused::Needs(Level::HostWrite));
    }
    let dir = server.dir.clone();
    let session = server.sessions.get_mut(&sid).unwrap();
    let mut own = ChatAccess::of(session);
    let (who, was, now_) = apply(&mut own, &set, by.clone());
    let before = session.meta.clone();
    (session.meta.shares, session.meta.only) = (own.shares, own.only);
    if let Err(issue) = session.save(&dir) {
        session.meta = before;
        return Err(issue.to_string().into());
    }
    let change = Change { undoes, ..Change::new(by, Some(session), who, was, now_) };
    server.access.log(&change);
    Ok(change)
}

/// A chat's shares with a change made to them: who it's to, what they had, what they have.
fn apply(own: &mut ChatAccess, set: &Set, by: Option<String>) -> (Option<Who>, Option<String>, Option<String>) {
    match set {
        Set::Share(who, level) => {
            let was = own.shares.iter().find(|s| s.who == *who).map(|s| s.level.id());
            own.shares.retain(|s| s.who != *who);
            let level = level.filter(|l| *l != Right::None);
            own.shares.extend(level.map(|level| Share { who: who.clone(), level, by, at: Some(now()) }));
            (Some(who.clone()), was, level.map(Right::id))
        }
        Set::Only(only) => {
            let said = |on: bool| on.then(|| "only".to_owned());
            let was = said(std::mem::replace(&mut own.only, *only));
            (None, was, said(*only))
        }
        Set::Level(..) => (None, None, None),
    }
}

/// One of those explain speaks of.
struct Person {
    who: Who,
    name: String,
    /// As a connection of theirs would come.
    origin: Origin,
}

fn people(server: &Server) -> Vec<Person> {
    let come = |operator: Option<&str>, member: &str| Origin {
        member: member.to_owned(),
        verified: true,
        operator: operator.map(str::to_owned),
        ..Default::default()
    };
    let operators = server.operators.roster().into_iter().map(|o| Person {
        origin: come(Some(&o.id), server.operators.machines(&o.id).first().map_or("", String::as_str)),
        who: Who::Operator(o.id),
        name: o.name,
    });
    let machines = machines(server).into_iter().map(|m| Person { origin: come(None, &m.id), who: Who::Machine(m.id), name: m.name });
    operators.chain(machines).collect()
}

fn why(access: &Access, person: &Person, session: Option<&Session>) -> String {
    let party = Party { operator: person.origin.operator.as_deref(), member: Some(person.origin.member.as_str()) };
    if party.operator.is_some() && party.operator == access.owner.as_deref() {
        return say("access.why_owner", &[]);
    }
    let level = access.level_of(party);
    if let Some(session) = session {
        let right = access.right_of(party, session);
        let own = ChatAccess::of(session);
        let admitted = access.admitted(party.operator);
        return if right == Right::None {
            say("access.why_none", &[])
        } else if level == Level::BaudeWrite && access.started(party, session) {
            say("access.why_started", &[])
        } else if level < Level::HostWrite && own.shares.iter().any(|s| s.level == right && party.is(&s.who, admitted)) {
            say("access.why_share", &[])
        } else {
            say_with("access.why_host", &[("level", level.label().into())])
        };
    }
    let from = access.grants.iter().filter(|g| party.is(&g.who, access.admitted(party.operator)) && g.level == level).map(|g| &g.who).min();
    say(
        match from {
            Some(Who::Operators) => "access.why_every",
            Some(_) => "access.why_grant",
            None => "access.why_none",
        },
        &[],
    )
}

/// What a person may do, on the host or with a chat: its name, and each thing in words.
fn does(access: &Access, person: &Person, session: Option<&Session>) -> (usize, String, Vec<String>) {
    match session {
        Some(session) => {
            let right = access.right(Some(&person.origin), session);
            (right as usize, right.id(), right.can())
        }
        None => {
            let level = access.level(Some(&person.origin));
            (level as usize, level.id(), level.can())
        }
    }
}

fn explain(server: &Server, req: Req, sid: Option<&str>, asked: &wire::AccessExplain) -> Result<Outgoing, String> {
    let session = sid.and_then(|sid| server.sessions.get(sid));
    let only = asked.who.clone().flatten().map(Who::try_from).transpose()?;
    let everything = if session.is_some() { Right::Write.can() } else { Level::HostWrite.can() };
    let all: Vec<Person> = people(server);
    let mut rows: Vec<(usize, wire::AccessWho)> = all
        .iter()
        .filter(|p| only.as_ref().is_none_or(|o| *o == p.who))
        .map(|p| {
            let (rank, level, can) = does(&server.access, p, session);
            let cannot = everything.iter().filter(|c| !can.contains(c)).cloned().collect();
            let row = wire::AccessWho {
                who: p.who.clone().into(),
                name: p.name.clone(),
                level,
                why: why(&server.access, p, session),
                can: Some(can),
                cannot: Some(cannot),
            };
            (rank, row)
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase())));
    let mut warnings = Vec::new();
    let mut changes = None;
    if let Some(given) = &asked.set {
        let level = given.level.as_ref().map(|l| l.as_ref().map(Level::of));
        let share = given.share.as_ref().map(|s| s.as_ref().and_then(same));
        let set = Set::read(session.is_some(), given.who.as_deref(), level, share, given.only)?;
        set.check(server)?;
        let mut access = server.access.clone();
        let mut tried = None;
        match (&set, session) {
            (Set::Level(who, level), _) => access.set(who, *level, None),
            (_, Some(session)) => {
                let mut own = ChatAccess::of(session);
                apply(&mut own, &set, None);
                let mut meta = session.meta.clone();
                (meta.shares, meta.only) = (own.shares, own.only);
                tried = Some(Session { meta, ..Session::default() });
            }
            _ => {}
        }
        changes = Some(all.iter().filter_map(|p| differs(p, &server.access, &access, session, tried.as_ref())).collect::<Vec<_>>());
        if let Set::Level(who, Some(level)) = &set
            && *level >= Level::BaudeWrite
        {
            if let Some(owner) = &server.access.owner {
                warnings.push(say_with("access.warn_payer", &[("owner", server.operators.name(owner).into())]));
            }
            if let Who::Machine(id) = who {
                let name = server.mesh.state().name(server.id(), server.name(), id);
                warnings.push(say_with("access.warn_machine", &[("name", name.into())]));
            }
        }
    }
    if let Some(session) = session
        && !crate::policy::contained(server, session)
    {
        let chat = session.title().unwrap_or_else(|| shorten(session.session_id(), 8));
        warnings.push(say_with("access.warn_no_sandbox", &[("chat", chat.into())]));
    }
    Ok(wire::AccessExplained {
        req,
        host: Some(server.name().to_owned()),
        people: rows.into_iter().map(|(_, row)| row).collect(),
        changes,
        warnings: Some(warnings),
        ..Default::default()
    }
    .into())
}

/// What a change does to one person: None, nothing. (tried: the chat with the change made to it)
fn differs(p: &Person, now_: &Access, then: &Access, session: Option<&Session>, tried: Option<&Session>) -> Option<wire::AccessDiff> {
    let (_, was, could) = does(now_, p, session);
    let (_, now_, can) = does(then, p, tried.or(session));
    (was != now_).then(|| wire::AccessDiff {
        who: p.who.clone().into(),
        name: p.name.clone(),
        session: Some(session.map(|s| s.session_id().to_owned())),
        title: Some(session.and_then(Session::title)),
        gains: Some(can.iter().filter(|c| !could.contains(c)).cloned().collect()),
        loses: Some(could.iter().filter(|c| !can.contains(c)).cloned().collect()),
        was,
        now: now_,
    })
}

/// The 17 capabilities hosts had before operators, read once to make grants and shares of them.
pub(crate) mod old {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(tag = "who", rename_all = "lowercase")]
    pub(crate) enum Rule {
        Everybody,
        Nobody,
        Chosen {
            #[serde(default)]
            members: Vec<String>,
        },
    }

    /// A chat's rules as its file kept them: both sides, or one rule for both.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(untagged)]
    pub(crate) enum ChatRules {
        One(Rule),
        Sides {
            #[serde(default)]
            manage_read: Option<Rule>,
            #[serde(default)]
            manage_write: Option<Rule>,
        },
    }

    #[derive(Default)]
    pub(crate) struct Rules {
        rules: BTreeMap<String, Rule>,
        groups: BTreeMap<String, Vec<String>>,
    }

    impl Rules {
        pub fn read(text: &[u8]) -> Self {
            #[derive(Default, Deserialize)]
            struct Saved {
                #[serde(default)]
                rules: BTreeMap<String, Lenient<Option<Rule>>>,
                #[serde(default)]
                groups: BTreeMap<String, Lenient<Option<Vec<String>>>>,
            }
            let saved: Saved = serde_json::from_slice(text).unwrap_or_default();
            Self {
                // (one that isn't a rule: nobody's)
                rules: saved.rules.into_iter().map(|(name, Lenient(r))| (name, r.unwrap_or(Rule::Nobody))).collect(),
                groups: saved.groups.into_iter().filter_map(|(name, Lenient(m))| Some((name, m?))).collect(),
            }
        }

        fn lets(&self, rule: &Rule, member: &str) -> bool {
            match rule {
                Rule::Everybody => true,
                Rule::Nobody => false,
                Rule::Chosen { members } => members.iter().any(|m| {
                    m == member || m.strip_prefix("group:").and_then(|g| self.groups.get(g)).is_some_and(|ms| ms.iter().any(|m| m == member))
                }),
            }
        }

        /// Did a capability let a member (one not set: everybody, but for changing the rules)?
        fn allowed(&self, name: &str, member: &str) -> bool {
            let whole = name.rsplit_once('_').filter(|(cap, side)| matches!(*side, "read" | "write") && *cap != "access").map(|(cap, _)| cap);
            match self.rules.get(name).or_else(|| whole.and_then(|cap| self.rules.get(cap))) {
                Some(rule) => self.lets(rule, member),
                None => name != "access_write",
            }
        }

        /// The most a member's capabilities really reached.
        pub fn level(&self, member: &str) -> Level {
            let any = |names: &[&str]| names.iter().any(|n| self.allowed(n, member));
            if any(&["shell", "access_write"]) {
                Level::HostWrite
            } else if any(&["spawn", "manage_write", "providers"]) {
                Level::BaudeWrite
            } else if any(&["kube_read", "docker_read", "databases"]) {
                Level::HostRead
            } else if any(&["manage_read", "browser_read", "subscriptions_read", "access_read"]) {
                Level::BaudeRead
            } else {
                Level::None
            }
        }

        /// A chat's own rules as shares: whoever they chose may still use it, and nobody else by their level alone.
        pub fn shares(&self, rules: &ChatRules, known: &[String]) -> ChatAccess {
            let (read, write) = match rules {
                ChatRules::One(rule) => (Some(rule), Some(rule)),
                ChatRules::Sides { manage_read, manage_write } => (manage_read.as_ref(), manage_write.as_ref()),
            };
            let shares = known
                .iter()
                .filter_map(|m| {
                    let reads = read.is_some_and(|r| *r != Rule::Everybody && self.lets(r, m));
                    let writes = write.is_some_and(|r| *r != Rule::Everybody && self.lets(r, m)) && read.is_none_or(|r| self.lets(r, m));
                    let level = if writes { Right::Write } else if reads { Right::Read } else { return None };
                    Some(Share { who: Who::Machine(m.clone()), level, by: None, at: Some(now()) })
                })
                .collect();
            ChatAccess { shares, only: read.is_some_and(|r| *r != Rule::Everybody) }
        }
    }
}

/// The chats' older rules made shares, as the host's become grants. One started from a machine that's no longer known is
/// this machine's own from now on: it ran as that till now, and nobody has a level to hold it to.
pub(crate) fn shares_of_old_rules(dir: &Path, sessions: &mut BTreeMap<String, Session>, old: &old::Rules, known: &[String]) {
    for session in sessions.values_mut() {
        let unknown = session.meta.started_by.as_ref().is_some_and(|by| !known.contains(&by.id));
        if unknown {
            session.meta.started_by = None;
        }
        if let Some(rules) = &session.meta.old_access {
            let made = old.shares(rules, known);
            (session.meta.shares, session.meta.only) = (made.shares, made.only);
        } else if !unknown {
            continue;
        }
        if let Err(issue) = session.save(dir) {
            eprintln!("access: {}: {issue}", session.session_id());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: &str = "11111111-1111-4111-8111-111111111111";
    const THEM: &str = "22222222-2222-4222-8222-222222222222";
    const OTHER: &str = "33333333-3333-4333-8333-333333333333";
    const ADA: &str = "aaaaaaaa-aaaa-8aaa-8aaa-aaaaaaaaaaaa";
    const SAM: &str = "bbbbbbbb-bbbb-8bbb-8bbb-bbbbbbbbbbbb";
    const MINA: &str = "cccccccc-cccc-8ccc-8ccc-cccccccccccc";

    fn from(operator: Option<&str>, member: &str) -> Origin {
        Origin { member: member.into(), verified: true, operator: operator.map(str::to_owned), ..Default::default() }
    }

    fn host(grants: &[(Who, Level)]) -> Access {
        let grants = grants.iter().map(|(who, level)| Grant { who: who.clone(), level: *level, by: None, at: None }).collect();
        Access { dir: PathBuf::new(), owner: Some(ADA.into()), grants }
    }

    fn op(id: &str) -> Who {
        Who::Operator(id.into())
    }

    fn chat(started: &str, shares: &[(Who, Right)], only: bool) -> Session {
        let mut session = Session::default();
        session.meta.operator = Some(started.into());
        let shares = shares.iter().map(|(who, level)| Share { who: who.clone(), level: *level, by: None, at: None }).collect();
        (session.meta.shares, session.meta.only) = (shares, only);
        session
    }

    #[test]
    fn a_level_has_all_those_before_it() {
        let access = host(&[(op(SAM), Level::HostRead)]);
        let sam = from(Some(SAM), THEM);
        for (level, may) in [(Level::BaudeRead, true), (Level::HostRead, true), (Level::BaudeWrite, false), (Level::HostWrite, false)] {
            assert_eq!(access.allows(Some(&sam), level, None), may, "{level:?}");
        }
        assert!(access.allows(None, Level::HostWrite, None), "its own user");
        assert!(access.allows(Some(&from(Some(ADA), OTHER)), Level::HostWrite, None), "its operator, from another machine");
    }

    #[test]
    fn nobody_has_anything_until_they_are_named() {
        let access = host(&[(op(SAM), Level::None), (Who::Operators, Level::BaudeRead)]);
        assert_eq!(access.level(Some(&from(Some(SAM), THEM))), Level::BaudeRead, "admitted: every operator's level counts");
        assert_eq!(access.level(Some(&from(Some(MINA), OTHER))), Level::None, "only heard of");
        assert_eq!(access.level(Some(&from(None, OTHER))), Level::None, "a machine with no operator");
        let unsigned = Origin { verified: false, ..from(Some(ADA), MAC) };
        assert_eq!(access.level(Some(&unsigned)), Level::None, "whoever it says it is");
    }

    /// A chat's tools do no more than its operator may, its machine may, and its policy says.
    #[test]
    fn a_chats_tools_have_the_least_of_those_they_act_for() {
        let access = host(&[(op(SAM), Level::BaudeRead)]);
        let ada = from(Some(ADA), OTHER);
        assert_eq!(access.level(Some(&Origin { acting: Some(SAM.into()), ..ada.clone() })), Level::BaudeRead);
        assert_eq!(access.level(Some(&Origin { acting: Some(MINA.into()), ..ada.clone() })), Level::None);
        assert_eq!(access.level(Some(&Origin { most: Some(Level::HostRead), ..ada })), Level::HostRead);
        let sams = Origin { acting: Some(ADA.into()), ..from(Some(SAM), THEM) };
        assert_eq!(access.level(Some(&sams)), Level::BaudeRead, "saying it acts for the owner gains nothing");
    }

    #[test]
    fn a_share_adds_to_the_hosts_level_for_one_chat() {
        let access = host(&[(op(SAM), Level::None), (op(MINA), Level::BaudeWrite)]);
        let (sam, mina) = (from(Some(SAM), THEM), from(Some(MINA), OTHER));
        let shared = chat(ADA, &[(op(SAM), Right::Ask)], false);
        assert_eq!(access.right(Some(&sam), &shared), Right::Ask);
        assert_eq!(access.right(Some(&sam), &chat(ADA, &[], false)), Right::None);
        assert_eq!(access.right(Some(&mina), &shared), Right::Ask, "somebody else's chat, by Baude Write");
        assert_eq!(access.right(Some(&mina), &chat(MINA, &[], false)), Right::Write, "her own");
        assert!(!access.allows(Some(&sam), Level::HostRead, Some(&chat(ADA, &[(op(SAM), Right::Write)], false))), "a chat isn't the host");
    }

    #[test]
    fn only_those_it_is_shared_with_still_leaves_whoever_reads_the_files() {
        let access = host(&[(op(SAM), Level::BaudeRead), (op(MINA), Level::HostRead)]);
        let hidden = chat(ADA, &[], true);
        assert_eq!(access.right(Some(&from(Some(SAM), THEM)), &hidden), Right::None);
        assert_eq!(access.right(Some(&from(Some(MINA), OTHER)), &hidden), Right::Read);
    }

    /// A machine with less than Host Write can say it acts for anybody: what it does is its own operator's all the same.
    #[test]
    fn only_a_machine_that_may_do_it_all_is_believed_about_who_it_acts_for() {
        let access = host(&[(op(SAM), Level::BaudeWrite), (op(MINA), Level::HostWrite)]);
        let says = |operator, member: &str| Origin { acting: Some(ADA.into()), ..from(Some(operator), member) };
        assert_eq!(access.who(&says(SAM, THEM)), Some(SAM));
        assert_eq!(access.who(&says(MINA, OTHER)), Some(ADA));
        let here = Origin { chat: true, acting: Some(SAM.into()), member: MAC.into(), verified: true, ..Default::default() };
        assert_eq!(access.who(&here), Some(SAM), "a chat's here is known");
    }

    /// A sandboxed agent of somebody with Host Write asks of the chats with no sandbox, and writes in those it started.
    #[test]
    fn a_sandboxed_agent_has_no_way_out_through_another_chat() {
        let mut access = host(&[(op(SAM), Level::BaudeWrite)]);
        let agent = Origin { chat: true, acting: Some(ADA.into()), most: Some(Level::BaudeWrite), session: Some("own".into()), ..from(None, MAC) };
        let free = chat(ADA, &[], false);
        let mut kept_in = chat(ADA, &[], false);
        kept_in.meta.started_by = Some(crate::meta::StartedBy::of(&agent));
        assert_eq!(access.right(Some(&agent), &free), Right::Ask);
        assert_eq!(access.right(Some(&agent), &kept_in), Right::Write);
        // (this machine's own user's, before it has an operator)
        access.owner = None;
        let ours = Origin { acting: None, ours: true, ..agent };
        assert_eq!((access.level(Some(&ours)), access.right(Some(&ours), &free)), (Level::BaudeWrite, Right::Ask));
        let reads = Origin { most: Some(Level::HostRead), ..ours };
        assert_eq!((access.level(Some(&reads)), access.right(Some(&reads), &free)), (Level::HostRead, Right::Read));
        // (somebody's with Baude Write: every chat of theirs has a sandbox)
        let sams = Origin { chat: true, acting: Some(SAM.into()), most: Some(Level::BaudeWrite), ..from(None, THEM) };
        assert_eq!(access.right(Some(&sams), &chat(SAM, &[], false)), Right::Write);
    }

    /// Rules that can't be read let nobody in, and the file's left to be mended.
    #[test]
    fn rules_that_cant_be_read_are_nobodys() {
        let dir = tempfile::tempdir().unwrap();
        let known = ["m1".to_owned()];
        for broken in ["{\"grants\": [{\"who\"", "[]", "null", ""] {
            fs::write(dir.path().join("access.json"), broken).unwrap();
            let (access, old) = Access::load(dir.path(), &known);
            assert!(old.is_none() && access.grants.is_empty(), "{broken}");
            assert_eq!(fs::read_to_string(dir.path().join("access.json")).unwrap(), broken);
        }
    }

    /// Older rules become the level they really reached, for the machines known then and no others.
    #[test]
    fn older_rules_become_levels() {
        let dir = tempfile::tempdir().unwrap();
        let rules = serde_json::json!({
            "rules": {
                "shell": {"who": "chosen", "members": ["group:mine"]}, "access_write": {"who": "nobody"},
                "spawn": {"who": "nobody"}, "manage": {"who": "chosen", "members": [MAC]}, "providers": {"who": "nobody"},
                "kube": {"who": "nobody"}, "docker_read": {"who": "chosen", "members": [OTHER]}, "databases": {"who": "nobody"},
            },
            "groups": {"mine": [MAC]},
        });
        fs::write(dir.path().join("access.json"), rules.to_string()).unwrap();
        let known = [MAC.to_owned(), THEM.to_owned(), OTHER.to_owned()];
        let (access, old) = Access::load(dir.path(), &known);
        let level = |m: &str| access.level(Some(&from(None, m)));
        assert_eq!((level(MAC), level(OTHER), level(THEM)), (Level::HostWrite, Level::HostRead, Level::BaudeRead));
        assert_eq!(level("44444444-4444-4444-8444-444444444444"), Level::None, "one met later");
        assert!(dir.path().join("access-before-operators.json").exists());
        let one = old::ChatRules::One(old::Rule::Chosen { members: vec![THEM.into()] });
        let shares = old.unwrap().shares(&one, &known);
        assert!(shares.only && shares.shares.len() == 1 && shares.shares[0].level == Right::Write);
        let (again, old) = Access::load(dir.path(), &known);
        assert!(old.is_none() && again.grants == access.grants, "made once");
        // (one they left with nothing stays so, linked over ssh or not)
        let dir = tempfile::tempdir().unwrap();
        let nobody = |cap: &str| format!("\"{cap}\": {{\"who\": \"nobody\"}}");
        let all = ["shell", "access", "access_write", "spawn", "manage", "providers", "kube", "docker", "databases", "files"].map(nobody);
        fs::write(dir.path().join("access.json"), format!("{{\"rules\": {{{}}}}}", all.join(","))).unwrap();
        let (mut access, _) = Access::load(dir.path(), &known);
        let was = access.level(Some(&from(None, MAC)));
        access.has_shell(MAC);
        assert_eq!(access.level(Some(&from(None, MAC))), was);
        assert!(was < Level::HostWrite);
        access.unlinked(MAC, None);
        assert!(!access.names(MAC));
    }
}
