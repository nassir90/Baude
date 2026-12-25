//! Who may do what on a host, and who a chat's shared with: the ladder (Settings → Access), a chat's Share…, a change
//! tried before it's made, the changes made and their Undo, and agents' profiles (docs/operators-design.md). The host
//! decides all of it; the apps show what it says, and offer only what it would allow.

use baude_wire::types::{
    Access, AccessChange, AccessChat, AccessExplain, AccessExplained, AccessReply, AccessSet, AccessSetLevel,
    AccessSetReply, AccessSetShare, AccessState, AccessStateLevel, AccessTry, AccessTryLevel, AccessTryShare,
    AgentPolicy, AgentPolicyLevel, AgentPolicySandbox, AgentPolicySet, AgentProfile, AgentProfiles, GrantLevel, OperatorInviteLevel,
    Session, SessionCan, ShareLevel,
};

use crate::{
    copy::say,
    operators::{Person, Roster},
    state::{AppState, HostItem},
};

/// What somebody may do on a host: each holds all of those before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    #[default]
    None,
    BaudeRead,
    HostRead,
    BaudeWrite,
    HostWrite,
}

/// The wire has the same five words in each place a level's said: one Level for all of them.
macro_rules! levels {
    ($($wire:ident),*) => {$(
        impl From<$wire> for Level {
            fn from(level: $wire) -> Self {
                match level {
                    $wire::None => Self::None,
                    $wire::BaudeRead => Self::BaudeRead,
                    $wire::HostRead => Self::HostRead,
                    $wire::BaudeWrite => Self::BaudeWrite,
                    $wire::HostWrite => Self::HostWrite,
                }
            }
        }
        impl From<Level> for $wire {
            fn from(level: Level) -> Self {
                match level {
                    Level::None => Self::None,
                    Level::BaudeRead => Self::BaudeRead,
                    Level::HostRead => Self::HostRead,
                    Level::BaudeWrite => Self::BaudeWrite,
                    Level::HostWrite => Self::HostWrite,
                }
            }
        }
    )*};
}
levels!(GrantLevel, AccessStateLevel, AccessSetLevel, AccessTryLevel, AgentPolicyLevel, OperatorInviteLevel);

impl Level {
    pub const ALL: [Level; 5] = [Level::None, Level::BaudeRead, Level::HostRead, Level::BaudeWrite, Level::HostWrite];

    /// Its word on the wire.
    pub fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::BaudeRead => "baude_read",
            Self::HostRead => "host_read",
            Self::BaudeWrite => "baude_write",
            Self::HostWrite => "host_write",
        }
    }

    pub fn of(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.key() == key)
    }

    pub fn named(self) -> String {
        say(&format!("access.level_{}", self.key()), &[])
    }

    /// What it lets somebody do beyond the level before it.
    pub fn means(self) -> String {
        say(&format!("access.means_{}", self.key()), &[])
    }
}

/// How far a chat or Bot is shared with somebody: each holds those before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Shared {
    Read,
    Ask,
    Write,
}

macro_rules! shares {
    ($($wire:ident),*) => {$(
        impl From<$wire> for Shared {
            fn from(level: $wire) -> Self {
                match level {
                    $wire::Read => Self::Read,
                    $wire::Ask => Self::Ask,
                    $wire::Write => Self::Write,
                }
            }
        }
        impl From<Shared> for $wire {
            fn from(level: Shared) -> Self {
                match level {
                    Shared::Read => Self::Read,
                    Shared::Ask => Self::Ask,
                    Shared::Write => Self::Write,
                }
            }
        }
    )*};
}
shares!(ShareLevel, SessionCan, AccessSetShare, AccessTryShare);

impl Shared {
    pub const ALL: [Shared; 3] = [Shared::Read, Shared::Ask, Shared::Write];

    pub fn key(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Ask => "ask",
            Self::Write => "write",
        }
    }

    pub fn named(self) -> String {
        match self {
            Self::Ask => say("side_questions.ask", &[]),
            _ => say(&format!("access.share_{}", self.key()), &[]),
        }
    }

    pub fn means(self) -> String {
        say(&format!("access.share_means_{}", self.key()), &[])
    }
}

/// A level or a share by its word, as people read it (the log's, a diff's: either); None's "No Access".
fn level_said(key: Option<&str>) -> String {
    match key {
        None => Level::None.named(),
        Some(key) => Level::of(key)
            .map(Level::named)
            .or_else(|| Shared::ALL.into_iter().find(|s| s.key() == key).map(Shared::named))
            .unwrap_or_else(|| key.to_owned()),
    }
}

/// Who a grant or a share is for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Who {
    Operator(String),
    /// Every operator invited or named on the host.
    Operators,
    /// A machine whose operator isn't known.
    Machine(String),
}

impl Who {
    pub fn parse(who: &str) -> Option<Self> {
        if who == "operators" {
            return Some(Self::Operators);
        }
        let (kind, id) = who.split_once(':')?;
        match kind {
            "operator" => Some(Self::Operator(id.to_owned())),
            "machine" => Some(Self::Machine(id.to_owned())),
            _ => None,
        }
    }

    pub fn key(&self) -> String {
        match self {
            Self::Operator(id) => format!("operator:{id}"),
            Self::Operators => "operators".into(),
            Self::Machine(id) => format!("machine:{id}"),
        }
    }
}

/// A host's access as its page shows it, and a chat's where one was asked of.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub wire: AccessState,
    pub chat: Option<AccessChat>,
    pub log: Vec<AccessChange>,
}

/// Somebody on the page, and what they may do.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub who: Who,
    /// Their face and name; a machine's or everyone's has a name only.
    pub person: Option<Person>,
    pub name: String,
    pub level: Level,
    /// The host's own operator: never refused, nothing to pick.
    pub owner: bool,
    /// Set for them, not only what every operator has.
    pub set: bool,
}

impl From<AccessReply> for State {
    fn from(reply: AccessReply) -> Self {
        Self { wire: reply.state, chat: reply.chat.flatten(), log: reply.log.unwrap_or_default() }
    }
}

impl State {
    /// A change's answer taken: the host's access as it now is, the change at the head of its log.
    pub fn took(&mut self, reply: AccessSetReply) {
        self.wire = reply.state;
        self.chat = reply.chat.flatten();
        if let Some(change) = reply.change {
            self.log.insert(0, change);
        }
    }

    pub fn level(&self) -> Level {
        self.wire.level.into()
    }

    pub fn owner(&self) -> Option<&str> {
        self.wire.owner.as_ref()?.as_deref()
    }

    /// Everyone the host knows by its own list, over what the mesh says of them.
    pub fn roster(&self, all: &Roster) -> Roster {
        all.with(self.wire.operators.iter().flatten())
    }

    fn granted(&self, who: &Who) -> Option<Level> {
        let key = who.key();
        self.wire.grants.iter().find(|g| g.who == key).map(|g| g.level.into())
    }

    fn name_of(&self, who: &Who, people: &Roster) -> String {
        match who {
            Who::Operator(id) => people.person(id).name,
            Who::Operators => say("access.every_operator", &[]),
            Who::Machine(id) => self
                .wire
                .machines
                .iter()
                .flatten()
                .find(|m| &m.id == id)
                .map_or_else(|| id.chars().take(8).collect(), |m| m.name.clone()),
        }
    }

    /// The operators: the host's own first, then each with a level set, by name, then what every operator has.
    /// Those with nothing set aren't rows: Add an Operator offers them (addable).
    pub fn operators(&self, all: &Roster) -> Vec<Row> {
        let people = self.roster(all);
        let mut rows: Vec<Row> = vec![];
        for grant in &self.wire.grants {
            let Some(Who::Operator(id)) = Who::parse(&grant.who) else { continue };
            if Some(id.as_str()) == self.owner() {
                continue;
            }
            let person = people.person(&id);
            rows.push(Row { name: person.name.clone(), person: Some(person), who: Who::Operator(id), level: grant.level.into(), owner: false, set: true });
        }
        rows.sort_by_key(|r| r.name.to_lowercase());
        if let Some(owner) = self.owner() {
            let person = people.person(owner);
            rows.insert(0, Row { name: person.name.clone(), person: Some(person), who: Who::Operator(owner.to_owned()), level: Level::HostWrite, owner: true, set: true });
        }
        let every = self.granted(&Who::Operators);
        rows.push(Row { name: say("access.every_operator", &[]), person: None, who: Who::Operators, level: every.unwrap_or_default(), owner: false, set: every.is_some() });
        rows
    }

    /// Operators the host knows with no level set, by name: who Add an Operator offers.
    pub fn addable(&self, all: &Roster) -> Vec<Person> {
        let people = self.roster(all);
        let mut out: Vec<Person> = people
            .ids()
            .filter(|id| Some(*id) != self.owner() && self.granted(&Who::Operator((*id).to_owned())).is_none())
            .map(|id| people.person(id))
            .collect();
        out.sort_by_key(|p| p.name.to_lowercase());
        out
    }

    /// The machines whose operator isn't known, each with its level.
    pub fn machines(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = self
            .wire
            .machines
            .iter()
            .flatten()
            .map(|m| {
                let who = Who::Machine(m.id.clone());
                let level = self.granted(&who);
                Row { name: m.name.clone(), person: None, who, level: level.unwrap_or_default(), owner: false, set: level.is_some() }
            })
            .collect();
        rows.sort_by_key(|r| r.name.to_lowercase());
        rows
    }

    /// Who a chat's shared with, and how far, by name.
    pub fn shares(&self, all: &Roster) -> Vec<(Who, String, Option<Person>, Shared)> {
        let people = self.roster(all);
        let mut out: Vec<_> = self
            .chat
            .iter()
            .flat_map(|c| &c.shares)
            .filter_map(|s| {
                let who = Who::parse(&s.who)?;
                let person = match &who {
                    Who::Operator(id) => Some(people.person(id)),
                    _ => None,
                };
                Some((who.clone(), self.name_of(&who, &people), person, s.level.into()))
            })
            .collect();
        out.sort_by_key(|(_, name, ..)| name.to_lowercase());
        out
    }

    pub fn only(&self) -> bool {
        self.chat.as_ref().is_some_and(|c| c.only == Some(true))
    }

    /// Its changes, the latest first, in words, each with whether Undo is on it: not one that undid another, or has
    /// been undone.
    pub fn changes(&self, all: &Roster) -> Vec<Change> {
        let people = self.roster(all);
        self.log
            .iter()
            .map(|c| {
                let named = |id: Option<&str>| id.map_or_else(|| say("operators.no_operator", &[]), |id| people.person(id).name);
                let by = named(c.by.as_ref().and_then(Option::as_deref));
                let who = Who::parse(&c.who).map_or_else(|| c.who.clone(), |w| self.name_of(&w, &people));
                let only = |key: &str| say(key, &[("by", by.as_str().into())]);
                let level = level_said(c.now.as_ref().and_then(Option::as_deref));
                let was = c.was.as_ref().and_then(Option::as_deref);
                let said = match was {
                    _ if c.only == Some(true) => only(if c.now.as_ref().is_some_and(Option::is_some) { "access.changed_only" } else { "access.changed_open" }),
                    None => say("access.changed", &[("by", by.as_str().into()), ("who", who.as_str().into()), ("level", level.as_str().into())]),
                    Some(was) => say(
                        "access.changed_from",
                        &[("by", by.as_str().into()), ("who", who.as_str().into()), ("was", level_said(Some(was)).as_str().into()), ("level", level.as_str().into())],
                    ),
                };
                let undone = self.log.iter().any(|o| o.undoes.as_ref().and_then(Option::as_deref) == Some(c.id.as_str()));
                Change {
                    id: c.id.clone(),
                    said,
                    chat: c.title.clone().flatten(),
                    at: c.at.as_f64().unwrap_or(0.),
                    undone,
                    can_undo: !undone && self.wire.editable && c.undoes.as_ref().is_none_or(Option::is_none),
                }
            })
            .collect()
    }
}

/// A change in a host's log, as its row says it.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub id: String,
    pub said: String,
    /// The chat it was to, where it was to one.
    pub chat: Option<String>,
    pub at: f64,
    pub undone: bool,
    pub can_undo: bool,
}

/// What's asked for: a level on a host, how far a chat's shared, or only those it's shared with.
#[derive(Clone, Debug, PartialEq)]
pub enum Wanted {
    Level { who: Who, level: Option<Level> },
    Share { session: String, who: Who, share: Option<Shared> },
    Only { session: String, only: bool },
    Undo(String),
}

impl Wanted {
    pub fn set_msg(&self) -> AccessSet {
        let mut msg = AccessSet {
            op: Default::default(),
            req: None,
            trace: None,
            session: None,
            who: None,
            level: None,
            share: None,
            only: None,
            undo: None,
        };
        match self {
            Self::Level { who, level } => {
                msg.who = Some(who.key());
                msg.level = Some(level.map(Into::into));
            }
            Self::Share { session, who, share } => {
                msg.session = Some(Some(session.clone()));
                msg.who = Some(who.key());
                msg.share = Some(share.map(Into::into));
            }
            Self::Only { session, only } => {
                msg.session = Some(Some(session.clone()));
                msg.only = Some(*only);
            }
            Self::Undo(id) => msg.undo = Some(id.clone()),
        }
        msg
    }

    /// What it would do, asked without doing it. None for an Undo: its row says what it puts back.
    pub fn try_msg(&self) -> Option<AccessExplain> {
        let mut set = AccessTry { session: None, who: None, level: None, share: None, only: None };
        match self {
            Self::Level { who, level } => {
                set.who = Some(who.key());
                set.level = Some(level.map(Into::into));
            }
            Self::Share { session, who, share } => {
                set.session = Some(Some(session.clone()));
                set.who = Some(who.key());
                set.share = Some(share.map(Into::into));
            }
            Self::Only { session, only } => {
                set.session = Some(Some(session.clone()));
                set.only = Some(*only);
            }
            Self::Undo(_) => return None,
        }
        Some(AccessExplain { op: Default::default(), req: None, trace: None, session: set.session.clone(), who: None, set: Some(set) })
    }
}

pub fn read_msg(session: Option<&str>, log: bool) -> Access {
    Access { op: Default::default(), req: None, trace: None, session: session.map(|s| Some(s.to_owned())), log: log.then_some(true) }
}

/// What a change tried would do: a line for each person it gives something or takes something from (Changes nothing
/// for none), then what else to know.
pub fn tried(answer: &AccessExplained) -> Vec<String> {
    let mut out = vec![];
    for d in answer.changes.iter().flatten() {
        for (key, what) in [("access.gains", &d.gains), ("access.loses", &d.loses)] {
            let what = what.iter().flatten().cloned().collect::<Vec<_>>().join(", ");
            if !what.is_empty() {
                out.push(say(key, &[("name", d.name.as_str().into()), ("what", what.as_str().into())]));
            }
        }
    }
    if out.is_empty() {
        out.push(say("access.no_change", &[]));
    }
    out.extend(answer.warnings.iter().flatten().cloned());
    out
}

pub fn failed(why: &str) -> String {
    say("access.failed", &[("why", why.into())])
}

/// What whoever's at this app may do with a chat, as its host lists it: one that doesn't say (an older host) takes
/// everything, as it did.
pub fn can(chat: &Session) -> Shared {
    chat.can.map_or(Shared::Write, Into::into)
}

/// can, of a chat by its place; one not listed yet (just started here) takes everything.
pub fn may(app: &AppState, item: &HostItem) -> Shared {
    app.session(item).map_or(Shared::Write, can)
}

/// Whether a chat is whoever's at this app: they started it and may still start chats there, or they have Host Write.
/// Sharing it, moving it, rewinding it and deleting it are its owner's; a Write share isn't enough.
pub fn owns(app: &AppState, item: &HostItem) -> bool {
    let started = || app.session(item).is_none_or(|c| crate::operators::mine(app, c.operator.as_ref().and_then(Option::as_deref)));
    has(app, &item.host, Level::HostWrite) || (has(app, &item.host, Level::BaudeWrite) && started())
}

/// Whether whoever's at this app has at least this level on a host, as the host last said. One that hasn't said (an
/// older host, one just reached) isn't held back: it refuses what it won't do, with why.
pub fn has(app: &AppState, host: &str, level: Level) -> bool {
    app.hosts.remotes.get(host).is_none_or(|r| r.level.is_none_or(|had| had >= level))
}

/// Why whoever's at this app can't do what needs a level on a host; None where they can (has).
pub fn refused(app: &AppState, host: &str, level: Level) -> Option<String> {
    let name = || app.hosts.remotes.get(host).and_then(|r| r.label()).unwrap_or(host).to_owned();
    (!has(app, host, level)).then(|| say("access.needs", &[("level", level.named().into()), ("host", name().as_str().into())]))
}

/// Why they can't write in a notebook, nor take or refuse what's proposed in it; None where they can. The Shared one is
/// read by every agent on every host, so it's written in with Host Write; a Bot's, by whoever may write in its chat.
#[cfg(not(target_arch = "wasm32"))]
pub fn docs_refused(app: &AppState, host: &str, session: &str) -> Option<String> {
    if session == crate::docs::SHARED {
        return refused(app, host, Level::HostWrite);
    }
    chat_refused(app, &HostItem { host: host.to_owned(), id: session.to_owned() })
}

/// Why nothing of a chat's or a Bot's can be written, stopped or deleted by them; None where it can.
pub fn chat_refused(app: &AppState, item: &HostItem) -> Option<String> {
    (may(app, item) < Shared::Write).then(|| {
        let name = app.hosts.remotes.get(&item.host).and_then(|r| r.label()).unwrap_or(&item.host);
        say("access.needs_share", &[("level", Level::BaudeWrite.named().into()), ("host", name.into())])
    })
}

/// Whether an agent started on a host for whoever's at this app is kept in a sandbox whatever they'd pick: they're
/// below Host Write there.
pub fn held(app: &AppState, host: &str) -> bool {
    !has(app, host, Level::HostWrite)
}

/// Where a held chat starts on a host with no folder picked there: the latest of its chats' folders that isn't its home
/// or above it, which it refuses (access.not_in_home). None: nothing held, or no such chat.
pub fn held_folder(app: &AppState, host: &str) -> Option<String> {
    let remote = app.hosts.remotes.get(host).filter(|_| held(app, host))?;
    let home = remote.info.as_ref()?.home.as_deref()?;
    remote.chats.iter().filter_map(|c| c.cwd.clone().flatten()).find(|cwd| !cwd.is_empty() && !std::path::Path::new(home).starts_with(cwd))
}

/// Whether a mode is one a held agent may be started in: those that ask before what its sandbox doesn't keep in.
pub fn mode_held(mode: &str) -> bool {
    matches!(mode, "" | "default" | "manual" | "acceptEdits" | "plan")
}

/// Why a held agent can't run on a model: its program's sandbox doesn't keep this host's keys from it, or it has none.
pub fn model_barred(model: &str) -> Option<String> {
    let of = |key: &str, program: &str| Some(say(key, &[("program", program.into())]));
    match crate::models::program(model) {
        "codex" => of("access.reads_keys", "Codex"),
        "antigravity" => of("access.no_sandbox_program", "Antigravity"),
        _ => None,
    }
}

/// A start as a host that holds its agents takes it: in Manual where its model's own mode would be more, on the host's
/// own choice of subscription.
pub fn hold(start: &mut crate::wire::types::Start) {
    if start.mode.as_ref().and_then(Option::as_deref).is_some_and(|m| !mode_held(m)) {
        start.mode = Some(Some("default".into()));
    }
    start.account = None;
}

/// An agent profile's name: a built-in's in the app's words.
pub fn profile_name(profile: &AgentProfile) -> String {
    if profile.built_in == Some(true) { built_in_name(&profile.name).unwrap_or_else(|| profile.name.clone()) } else { profile.name.clone() }
}

fn built_in_name(name: &str) -> Option<String> {
    let key = match name.to_lowercase().replace([' ', '-'], "_").as_str() {
        "unrestricted" => "access.profile_unrestricted",
        "workspace" => "access.profile_workspace",
        "read_only" => "access.profile_read_only",
        _ => return None,
    };
    Some(say(key, &[]))
}

/// The profile a chat's agent has, by name: the built-in one that does as its policy says, where none was picked (its
/// host's default, or what its starter's level gives it); one set by hand says it's the chat's own.
pub fn profile_of(chat: &Session) -> Option<String> {
    chat.policy.as_ref()?;
    Some(match chat.profile.as_ref().and_then(Option::as_deref) {
        Some(name) => built_in_name(name).unwrap_or_else(|| name.to_owned()),
        None => {
            let policy = chat.policy.as_ref()?;
            let named = match (policy.sandbox, Level::from(policy.level)) {
                (AgentPolicySandbox::None, _) => "access.profile_unrestricted",
                (AgentPolicySandbox::Workspace, Level::BaudeWrite) => "access.profile_workspace",
                (AgentPolicySandbox::ReadOnly, Level::HostRead) => "access.profile_read_only",
                _ => "access.own_policy",
            };
            say(named, &[])
        }
    })
}

pub fn sandbox_named(sandbox: AgentPolicySandbox) -> String {
    say(
        match sandbox {
            AgentPolicySandbox::None => "fixes.none",
            AgentPolicySandbox::Workspace => "access.sandbox_workspace",
            AgentPolicySandbox::ReadOnly => "access.sandbox_read_only",
        },
        &[],
    )
}

/// A policy in a line: how it's contained, and the most its tools may do. With no sandbox that's Host Write whatever
/// its level says: a shell reaches everything.
pub fn policy_said(policy: &AgentPolicy) -> String {
    match policy.sandbox {
        AgentPolicySandbox::None => format!("{} · {}", say("access.sandbox_none", &[]), Level::HostWrite.named()),
        contained => format!("{} · {}", sandbox_named(contained), Level::from(policy.level).named()),
    }
}

/// How a chat's agent is really contained now.
#[derive(Clone, Debug, PartialEq)]
pub struct Contained {
    /// None: not known.
    pub on: Option<bool>,
    pub said: String,
    /// Its program's own words of it.
    pub why: String,
}

/// None: its host doesn't say.
pub fn contained(chat: &Session, host: &str) -> Option<Contained> {
    let state = chat.sandbox.as_ref()?;
    let on = state.on.flatten();
    let by = state.by.as_ref().and_then(Option::as_deref).unwrap_or_default();
    let wanted = chat.policy.as_ref().is_some_and(|p| p.sandbox != AgentPolicySandbox::None);
    let said = match on {
        // (its profile changed as it ran: it's started again with the next message)
        Some(false) if wanted => say("access.sandbox_next", &[]),
        Some(true) => say("access.sandbox_on", &[("program", by.into())]),
        Some(false) => say("access.sandbox_off", &[("host", host.into())]),
        None => say("access.sandbox_unknown", &[]),
    };
    Some(Contained { on, said, why: state.why.clone() })
}

/// What sharing a chat for writing lends with it: its host, where its agent has no sandbox.
pub fn lends(chat: Option<&Session>, host: &str) -> String {
    let sandboxed = chat.is_some_and(|c| c.sandbox.as_ref().and_then(|s| s.on.flatten()) == Some(true));
    if sandboxed { say("access.lends_sandbox", &[]) } else { say("access.lends_host", &[("host", host.into())]) }
}

pub fn profiles_msg() -> AgentProfiles {
    AgentProfiles { op: Default::default(), req: None, trace: None, set: None, remove: None }
}

pub fn profile_set_msg(profile: AgentProfile) -> AgentProfiles {
    AgentProfiles { set: Some(profile), ..profiles_msg() }
}

pub fn profile_remove_msg(name: &str) -> AgentProfiles {
    AgentProfiles { remove: Some(name.to_owned()), ..profiles_msg() }
}

/// A chat's agent given a profile.
pub fn chat_profile_msg(session: &str, profile: &str) -> AgentPolicySet {
    AgentPolicySet { op: Default::default(), req: None, trace: None, session: session.to_owned(), profile: Some(Some(profile.to_owned())), policy: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn state() -> State {
        State::from(
            serde_json::from_value::<AccessReply>(json!({
                "op": "access",
                "state": {
                    "host": "studio", "owner": "ada", "level": "host_write", "editable": true,
                    "operators": [{"id": "ada", "name": "Ada"}, {"id": "sam", "name": "Sam"}, {"id": "mina", "name": "Mina"}],
                    "machines": [{"id": "m1", "name": "attic"}],
                    "grants": [{"who": "operator:sam", "level": "baude_write"}, {"who": "operators", "level": "baude_read"}],
                },
                "log": [
                    {"id": "c2", "at": 20, "by": "ada", "who": "operator:sam", "was": "baude_read", "now": "baude_write"},
                    {"id": "c1", "at": 10, "by": "ada", "who": "operator:sam", "was": null, "now": "baude_read"},
                ],
            }))
            .unwrap(),
        )
    }

    #[test]
    fn given_two_levels_when_compared_then_the_later_holds_the_earlier() {
        assert!(Level::ALL.windows(2).all(|w| w[0] < w[1]));
        assert!(Shared::ALL.windows(2).all(|w| w[0] < w[1]));
        for level in Level::ALL {
            assert_eq!(Level::of(level.key()), Some(level));
            assert_eq!(serde_json::to_value(GrantLevel::from(level)).unwrap(), level.key());
        }
    }

    #[test]
    fn given_a_hosts_grants_when_listed_then_its_owner_is_first_and_whoever_has_none_can_be_added() {
        let (state, all) = (state(), Roster::default());
        let rows = state.operators(&all);
        let names: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.level, r.owner)).collect();
        assert_eq!(names, [("Ada", Level::HostWrite, true), ("Sam", Level::BaudeWrite, false), ("Every operator invited here", Level::BaudeRead, false)]);
        assert_eq!(state.addable(&all).iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Mina"]);
        assert_eq!(state.machines()[0].level, Level::None);
    }

    #[test]
    fn given_the_log_when_a_change_was_undone_then_neither_it_nor_its_undoing_offers_undo() {
        let mut state = state();
        let said: Vec<_> = state.changes(&Roster::default()).into_iter().map(|c| (c.said, c.can_undo)).collect();
        assert_eq!(said, [("Ada changed Sam from Baude Read to Baude Write".to_owned(), true), ("Ada set Sam to Baude Read".to_owned(), true)]);
        state.log.insert(0, serde_json::from_value(json!({"id": "c3", "at": 30, "by": "ada", "who": "operator:sam", "was": "baude_write", "now": "baude_read", "undoes": "c2"})).unwrap());
        let undo: Vec<_> = state.changes(&Roster::default()).into_iter().map(|c| (c.undone, c.can_undo)).collect();
        assert_eq!(undo, [(false, false), (true, false), (false, true)]);
    }

    #[test]
    fn given_a_change_to_only_those_its_shared_with_when_said_then_it_names_no_level() {
        let mut state = state();
        state.log = serde_json::from_value(json!([
            {"id": "b", "at": 2, "by": "ada", "who": "", "was": "only", "now": null, "only": true},
            {"id": "a", "at": 1, "by": "ada", "who": "", "was": null, "now": "only", "only": true},
        ])).unwrap();
        let said: Vec<_> = state.changes(&Roster::default()).into_iter().map(|c| c.said).collect();
        assert_eq!(said, ["Ada opened it to everyone with Baude Read", "Ada kept it to the people it's shared with"]);
    }

    #[test]
    fn given_a_change_when_its_tried_then_the_same_words_go_to_the_host_as_when_its_made() {
        let wanted = Wanted::Level { who: Who::Operator("sam".into()), level: None };
        let set = serde_json::to_value(wanted.set_msg()).unwrap();
        assert_eq!((set["who"].as_str(), set.get("level")), (Some("operator:sam"), Some(&json!(null))), "null takes the level away");
        let trial = serde_json::to_value(wanted.try_msg().unwrap()).unwrap();
        assert_eq!(trial["set"], json!({"who": "operator:sam", "level": null}));
        let share = Wanted::Share { session: "s".into(), who: Who::Operators, share: Some(Shared::Ask) };
        assert_eq!(serde_json::to_value(share.set_msg()).unwrap()["share"], "ask");
        assert!(Wanted::Undo("c1".into()).try_msg().is_none());
    }

    #[test]
    fn given_an_answer_to_a_try_when_nobody_gains_or_loses_then_it_says_it_changes_nothing() {
        let answer = |changes: serde_json::Value| serde_json::from_value::<AccessExplained>(json!({"op": "access_explain", "people": [], "changes": changes, "warnings": ["Look out"]})).unwrap();
        assert_eq!(tried(&answer(json!([]))), ["Changes nothing", "Look out"]);
        let gains = json!([{"who": "operator:sam", "name": "Sam", "was": "none", "now": "baude_read", "gains": ["read its chats and usage"]}]);
        assert_eq!(tried(&answer(gains))[0], "Sam could: read its chats and usage");
    }

    #[test]
    fn given_a_chat_with_no_sandbox_when_its_shared_to_write_then_it_says_it_lends_the_host() {
        let chat = |on: serde_json::Value| serde_json::from_value::<Session>(json!({"id": "c", "sandbox": {"on": on, "by": "Claude Code", "why": "w"}})).unwrap();
        assert_eq!(lends(Some(&chat(json!(false))), "studio"), "Its agent has no sandbox: sharing Write is Host Write on studio");
        assert_eq!(lends(Some(&chat(json!(true))), "studio"), "Its agent does for them what it may do for its owner, in its sandbox");
        // (not known is not said to be contained)
        assert_eq!(lends(Some(&chat(json!(null))), "studio"), lends(None, "studio"));
        assert_eq!(contained(&chat(json!(true)), "studio").unwrap().said, "Sandboxed by Claude Code");
        // (given a sandbox as it runs without one: it has it from its next message, and till then says it hasn't)
        let mut changed = chat(json!(false));
        assert_eq!(contained(&changed, "studio").unwrap().said, "No sandbox: Host Write on studio");
        changed.policy = Some(AgentPolicy { sandbox: AgentPolicySandbox::ReadOnly, level: AgentPolicyLevel::HostRead });
        assert_eq!(contained(&changed, "studio").unwrap().said, "No sandbox till its next message");
    }

    #[test]
    fn given_no_folder_picked_when_a_held_chat_starts_then_its_in_the_latest_chats_that_isnt_the_home() {
        let mut app = AppState::default();
        let mut host = crate::hosts::Remote::new(0, "desk".into(), Default::default(), crate::hosts::FoundBy::Local);
        host.info = Some(serde_json::from_value(json!({"id": "desk", "home": "/home/sam"})).unwrap());
        host.chats = ["/home/sam", "/home", "/home/sam/garden", "/home/sam/older"].map(|cwd| serde_json::from_value(json!({"id": cwd, "cwd": cwd})).unwrap()).to_vec();
        host.level = Some(Level::BaudeWrite);
        app.hosts.remotes.insert("desk".into(), host);
        assert_eq!(held_folder(&app, "desk").as_deref(), Some("/home/sam/garden"));
        // (with Host Write its home does, as ever)
        app.hosts.remotes.get_mut("desk").unwrap().level = Some(Level::HostWrite);
        assert_eq!(held_folder(&app, "desk"), None);
    }

    #[test]
    fn given_a_host_somebody_elses_when_below_host_write_then_what_needs_it_says_so() {
        let mut app = AppState::default();
        let mut host = crate::hosts::Remote::new(0, "desk".into(), Default::default(), crate::hosts::FoundBy::Local);
        host.alias = Some("Desk".into());
        host.chats = vec![serde_json::from_value(json!({"id": "bot", "can": "write"})).unwrap(), serde_json::from_value(json!({"id": "asks", "can": "ask"})).unwrap()];
        host.level = Some(Level::BaudeWrite);
        app.hosts.remotes.insert("desk".into(), host);
        assert_eq!(refused(&app, "desk", Level::HostWrite).as_deref(), Some("Host Write is needed on Desk"));
        assert_eq!(refused(&app, "desk", Level::BaudeWrite), None);
        // (its Shared docs only with Host Write; a Bot's by whoever may write to it)
        assert_eq!(docs_refused(&app, "desk", crate::docs::SHARED).as_deref(), Some("Host Write is needed on Desk"));
        assert_eq!(docs_refused(&app, "desk", "bot"), None);
        assert!(docs_refused(&app, "desk", "asks").is_some());
        app.hosts.remotes.get_mut("desk").unwrap().level = Some(Level::HostWrite);
        assert_eq!((refused(&app, "desk", Level::HostWrite), docs_refused(&app, "desk", crate::docs::SHARED)), (None, None));
    }

    #[test]
    fn given_a_host_that_doesnt_say_what_i_may_do_then_nothing_is_held_back() {
        let chat: Session = serde_json::from_value(json!({"id": "c"})).unwrap();
        assert_eq!(can(&chat), Shared::Write);
        let read: Session = serde_json::from_value(json!({"id": "c", "can": "read"})).unwrap();
        assert_eq!(can(&read), Shared::Read);
    }

    #[test]
    fn given_sams_host_when_im_below_host_write_there_then_only_a_chat_i_started_is_mine() {
        let mut app = crate::operators::tests::app();
        let there = app.hosts.remotes.get_mut("there").unwrap();
        there.chats = serde_json::from_value(json!([{"id": "sams", "operator": "sam", "can": "write"}, {"id": "mine", "operator": "ada", "can": "write"}])).unwrap();
        let mut owned = |level| {
            app.hosts.remotes.get_mut("there").unwrap().level = Some(level);
            ["sams", "mine"].map(|id| owns(&app, &HostItem { host: "there".into(), id: id.into() }))
        };
        assert_eq!(owned(Level::HostRead), [false, false]);
        assert_eq!(owned(Level::BaudeWrite), [false, true]);
        assert_eq!(owned(Level::HostWrite), [true, true]);
    }

    #[test]
    fn given_a_start_where_agents_are_held_when_its_mode_is_more_then_its_manual_with_no_subscription() {
        let start = |mode: &str| {
            let mut start = crate::wire::types::Start { mode: Some(Some(mode.into())), account: Some("work".into()), ..Default::default() };
            hold(&mut start);
            assert_eq!(start.account, None);
            start.mode.flatten().unwrap()
        };
        assert_eq!(["auto", "bypassPermissions", "dontAsk", "plan"].map(start), ["default", "default", "default", "plan"]);
        assert!(model_barred("codex/gpt-5").is_some() && model_barred("claude-opus-5-6").is_none());
    }

    #[test]
    fn given_a_chat_with_no_profile_picked_when_its_agents_is_said_then_its_what_it_does_and_its_own_only_if_set_by_hand() {
        let of = |policy: serde_json::Value, profile: Option<&str>| {
            profile_of(&serde_json::from_value(json!({"id": "c", "policy": policy, "profile": profile})).unwrap()).unwrap()
        };
        assert_eq!(of(json!({"sandbox": "none", "level": "host_write"}), None), "Unrestricted");
        assert_eq!(of(json!({"sandbox": "workspace", "level": "baude_write"}), None), "Workspace");
        assert_eq!(of(json!({"sandbox": "workspace", "level": "none"}), None), "Its own");
        assert_eq!(of(json!({"sandbox": "workspace", "level": "none"}), Some("Reviewers")), "Reviewers");
        assert_eq!(policy_said(&serde_json::from_value(json!({"sandbox": "none", "level": "none"})).unwrap()), "No sandbox · Host Write");
    }
}
