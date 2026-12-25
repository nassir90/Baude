//! The people who use Baude: who's known (every reached host's mesh), which is me, each one's name, picture and
//! colour, and which machines are theirs. Everything that names or draws somebody asks here.

use std::collections::BTreeMap;

use baude_wire::types::{
    Operator, OperatorClaim, OperatorInvite, OperatorJoin, OperatorPicture, OperatorPictureReply, OperatorReply, OperatorSet,
};

use crate::{access::Level, copy::say, host_ask, hosts::Remote, network::Network, state::AppState};

/// The colours an operator with none picked has one of, by their id, and those a picker offers: eight told apart on
/// light and dark, and by the colour-blind, in the order that keeps neighbours furthest apart (the Usage page's charts
/// are drawn in them).
pub const COLORS: [&str; 8] = ["#257DE0", "#F47230", "#00B894", "#F2A600", "#EE7FAC", "#008A17", "#6A4CE2", "#EC4647"];

/// COLORS as a chart on a dark ground draws them.
const ON_DARK: [&str; 8] = ["#338CED", "#E76624", "#00A888", "#D28E05", "#E24D8B", "#0AAC23", "#9887EF", "#EB6263"];

/// Somebody's colour as a chart's mark: one of COLORS takes its step for a dark ground.
pub fn mark_color(color: &str, dark: bool) -> &str {
    COLORS.iter().position(|c| dark && c.eq_ignore_ascii_case(color)).map_or(color, |i| ON_DARK[i])
}

/// Somebody, as they're drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    /// None: an app on a machine with no operator, by its machine's name.
    pub id: Option<String>,
    pub name: String,
    /// #RRGGBB.
    pub color: String,
    /// Their picture's SHA-256.
    pub picture: Option<String>,
    pub me: bool,
}

/// An operator's colour: their own, else one by their id, the same in every app.
pub fn color_of(id: &str, own: Option<&str>) -> String {
    let own = own.filter(|c| c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()));
    // (FNV-1a over the id: the phone and the web pick the same)
    let hash = id.bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    own.map_or_else(|| COLORS[hash as usize % COLORS.len()].to_owned(), str::to_owned)
}

/// The operators known, by id, and which is this app's own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Roster {
    me: Option<String>,
    known: BTreeMap<String, Operator>,
}

/// This app's own machine's host; in a browser, which has none, the one it's served by.
fn here(app: &AppState) -> Option<&Remote> {
    app.hosts.remotes.values().find(|r| r.mine()).or_else(|| if cfg!(target_arch = "wasm32") { app.hosts.remotes.values().next() } else { None })
}

/// The operator this app acts for: its machine's.
pub fn me(app: &AppState) -> Option<&str> {
    here(app)?.info.as_ref()?.operator.as_ref()?.as_deref()
}

/// The operator a host's machine acts for.
pub fn of_host<'a>(app: &'a AppState, key: &str) -> Option<&'a str> {
    app.hosts.remotes.get(key)?.info.as_ref()?.operator.as_ref()?.as_deref()
}

/// Whether something's operator is me: one nobody's said is, as it was before there were operators.
pub fn mine(app: &AppState, operator: Option<&str>) -> bool {
    operator.is_none_or(|o| me(app) == Some(o))
}

impl Roster {
    pub fn read(app: &AppState) -> Self {
        let mut known = BTreeMap::new();
        let here_key = here(app).map(|r| r.key.as_str());
        let mut hosts: Vec<_> = app.hosts.remotes.values().collect();
        // (this machine's own host's word before another's)
        hosts.sort_by_key(|r| Some(r.key.as_str()) != here_key);
        for operator in hosts.iter().filter_map(|r| r.info.as_ref()?.mesh.as_ref()?.operators.as_ref()).flatten() {
            known.entry(operator.id.clone()).or_insert_with(|| operator.clone());
        }
        Self { me: me(app).map(str::to_owned), known }
    }

    /// These too, where they're not known already.
    pub fn with<'a>(&self, more: impl Iterator<Item = &'a Operator>) -> Self {
        let mut out = self.clone();
        for operator in more {
            out.known.entry(operator.id.clone()).or_insert_with(|| operator.clone());
        }
        out
    }

    pub fn me(&self) -> Option<&str> {
        self.me.as_deref()
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.known.keys().map(String::as_str)
    }

    pub fn get(&self, id: &str) -> Option<&Operator> {
        self.known.get(id)
    }

    /// Somebody by id; one not known here by their id's start.
    pub fn person(&self, id: &str) -> Person {
        self.person_named(id, None)
    }

    /// person, `name` what's said of them where they're not known here.
    pub fn person_named(&self, id: &str, name: Option<&str>) -> Person {
        let known = self.known.get(id);
        Person {
            id: Some(id.to_owned()),
            name: known
                .map(|o| o.name.clone())
                .or_else(|| name.map(str::to_owned))
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| id.chars().take(8).collect()),
            color: color_of(id, known.and_then(|o| o.color.as_ref()?.as_deref())),
            picture: known.and_then(|o| o.picture.clone().flatten()),
            me: self.me.as_deref() == Some(id),
        }
    }
}

/// "Ada (you)", or a name as it is.
pub fn named(person: &Person) -> String {
    if person.me { say("operators.you_named", &[("name", person.name.as_str().into())]) } else { person.name.clone() }
}

/// `items` under who they belong to: mine first, then each other operator's by name, then those with none.
pub fn grouped<T>(roster: &Roster, items: Vec<T>, of: impl Fn(&T) -> Option<String>) -> Vec<(Option<Person>, Vec<T>)> {
    let mut out: Vec<(Option<Person>, Vec<T>)> = vec![];
    for item in items {
        let id = of(&item);
        match out.iter_mut().find(|(p, _)| p.as_ref().and_then(|p| p.id.as_ref()) == id.as_ref()) {
            Some((_, had)) => had.push(item),
            None => out.push((id.map(|id| roster.person(&id)), vec![item])),
        }
    }
    out.sort_by_key(|(p, _)| p.as_ref().map_or((2, String::new()), |p| (u8::from(!p.me), p.name.to_lowercase())));
    out
}

pub fn picture_msg(id: &str) -> OperatorPicture {
    OperatorPicture { op: Default::default(), req: None, trace: None, operator: id.to_owned() }
}

pub fn picture_of(reply: &OperatorPictureReply) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(reply.picture.as_ref()?.as_ref()?).ok()
}

/// An operator's picture from whichever host has it, this machine's asked first. None: no host reached has it.
pub async fn picture(network: &Network, id: &str) -> Option<Vec<u8>> {
    let clients = network.read(|app| {
        let mut all: Vec<_> = app.hosts.remotes.values().filter(|r| r.alive()).map(|r| (!r.mine(), of_host(app, &r.key) != Some(id), r.client.clone())).collect();
        all.sort_by_key(|(other, not_theirs, _)| (*other, *not_theirs));
        all.into_iter().map(|(_, _, client)| client).collect::<Vec<_>>()
    });
    for client in clients {
        if let Ok(reply) = host_ask::call::<_, OperatorPictureReply>(client, &picture_msg(id)).await
            && let Some(bytes) = picture_of(&reply)
        {
            return Some(bytes);
        }
    }
    None
}

/// A change to my own profile.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Name(String),
    /// None: one by their id.
    Color(Option<String>),
    /// None: taken away.
    Picture(Option<Vec<u8>>),
}

pub fn set_msg(edit: &Edit) -> OperatorSet {
    use base64::Engine as _;
    let mut msg = OperatorSet { op: Default::default(), req: None, trace: None, name: None, color: None, picture: None };
    match edit {
        Edit::Name(name) => msg.name = Some(name.trim().to_owned()),
        Edit::Color(color) => msg.color = Some(color.clone()),
        Edit::Picture(bytes) => {
            msg.picture = Some(bytes.as_ref().map(|b| base64::engine::general_purpose::STANDARD.encode(b)).unwrap_or_default());
        }
    }
    msg
}

/// One of my other machines made mine: its card signed where my key is (this machine, else another of mine), then
/// given to it. The error is the host's own words.
pub async fn claim(network: &Network, member: &str) -> Result<(), String> {
    let (mut signers, claimed) = network.read(|app| {
        let mine: Vec<_> = app.hosts.remotes.values().filter(|r| r.alive() && me(app).is_some() && of_host(app, &r.key) == me(app)).collect();
        let mut signers: Vec<_> = mine.iter().map(|r| (!r.mine(), r.client.clone())).collect();
        signers.sort_by_key(|(other, _)| *other);
        let claimed = app.hosts.remotes.values().find(|r| r.id() == Some(member)).and_then(|r| r.client.clone());
        (signers.into_iter().map(|(_, client)| client).collect::<Vec<_>>().into_iter(), claimed)
    });
    let msg = |member: Option<&str>, card| OperatorClaim { op: Default::default(), req: None, trace: None, member: member.map(str::to_owned), card };
    let mut why = say("operators.no_key", &[]);
    let card = loop {
        let Some(signer) = signers.next() else { return Err(why) };
        match host_ask::call::<_, OperatorReply>(signer, &msg(Some(member), None)).await {
            Ok(OperatorReply { card: Some(card), .. }) => break card,
            Ok(_) => {}
            Err(said) => why = said,
        }
    };
    host_ask::call::<_, OperatorReply>(claimed, &msg(None, Some(card))).await.map(|_| ())
}

pub fn invite_msg(level: Level) -> OperatorInvite {
    OperatorInvite { op: Default::default(), req: None, trace: None, level: level.into() }
}

pub fn join_msg(code: &str) -> OperatorJoin {
    OperatorJoin { op: Default::default(), req: None, trace: None, code: code.trim().to_owned() }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// Ada's own machine ("here"), linked to Sam's ("there"); Mina known through it.
    pub(crate) fn app() -> AppState {
        let mut app = AppState::default();
        let host = |key: &str, via: serde_json::Value, info: serde_json::Value| {
            let mut remote = Remote::new(0, key.into(), serde_json::from_value(via).unwrap(), crate::hosts::FoundBy::Local);
            remote.info = Some(serde_json::from_value(info).unwrap());
            remote
        };
        let operators = json!([
            {"id": "ada", "name": "Ada", "color": "#3B82D6"},
            {"id": "sam", "name": "Sam"},
            {"id": "mina", "name": "Mina", "picture": "abc"},
        ]);
        app.hosts.remotes.insert("here".into(), host("here", json!({"via": "local"}), json!({"id": "host-a", "name": "studio", "operator": "ada", "mesh": {"operators": operators}})));
        app.hosts.remotes.insert("there".into(), host("there", json!({"via": "ssh", "dest": "desk"}), json!({"id": "host-b", "name": "desk", "operator": "sam"})));
        app
    }

    #[test]
    fn given_an_operator_with_no_colour_when_drawn_twice_then_its_the_same_one() {
        assert_eq!(color_of("sam", None), color_of("sam", None));
        assert_eq!(color_of("sam", None), "#EE7FAC", "the phone's test says the same of the same id");
        assert_eq!(color_of("sam", Some("#102030")), "#102030");
        assert_eq!(color_of("sam", Some("red")), color_of("sam", None), "not a colour: one by id");
    }

    #[test]
    fn given_two_machines_when_asked_whose_they_are_then_only_this_ones_is_me() {
        let app = app();
        assert_eq!(me(&app), Some("ada"));
        assert_eq!(of_host(&app, "there"), Some("sam"));
        assert!(mine(&app, Some("ada")) && mine(&app, None) && !mine(&app, Some("sam")));
        let roster = Roster::read(&app);
        assert_eq!(named(&roster.person("ada")), "Ada (you)");
        assert_eq!(roster.person_named("zed-1234567", Some("Zed")).name, "Zed");
        assert_eq!(roster.person("zed-1234567").name, "zed-1234");
    }

    #[test]
    fn given_hosts_of_several_operators_when_grouped_then_mine_come_first_and_those_with_none_last() {
        let roster = Roster::read(&app());
        let hosts = vec![("attic", None), ("desk", Some("sam")), ("studio", Some("ada")), ("tower", Some("mina"))];
        let groups = grouped(&roster, hosts, |(_, o)| o.map(str::to_owned));
        let names: Vec<_> = groups.iter().map(|(p, h)| (p.as_ref().map(|p| p.name.as_str()), h[0].0)).collect();
        assert_eq!(names, [(Some("Ada"), "studio"), (Some("Mina"), "tower"), (Some("Sam"), "desk"), (None, "attic")]);
    }
}
