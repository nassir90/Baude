use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use baude_wire::{Request, types as wire};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    given::Lenient,
    server::{Origin, Server},
    state::{Session, is_id, shorten},
};

const BAD_RULE: &str = "Not a rule: everybody, nobody, or chosen with members";
const BAD_GROUPS: &str = "Groups need a name (letters, numbers, spaces, - or .) and members";
const SIDES: &[&str] = &[
    "browser",
    "manage",
    "kube",
    "docker",
    "subscriptions",
    "access",
];
const RULES: &[&str] = &[
    "shell",
    "browser_read",
    "browser_write",
    "providers",
    "model_files",
    "spawn",
    "manage_read",
    "manage_write",
    "kube_read",
    "kube_write",
    "docker_read",
    "docker_write",
    "databases",
    "subscriptions_read",
    "subscriptions_write",
    "access_read",
    "access_write",
];

/// Who a capability is let to: everybody, nobody, or the members chosen (a member's id, or "group:<name>").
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

impl Rule {
    /// A rule as given, its members cleaned (valid ids and groups, each once, 256 at most).
    fn clean(self) -> Self {
        match self {
            Rule::Chosen { members } => Rule::Chosen {
                members: unique(
                    members
                        .iter()
                        .map(String::as_str)
                        .filter(|m| is_id(m) || m.strip_prefix("group:").is_some_and(valid_group)),
                ),
            },
            other => other,
        }
    }

    fn of(given: &wire::AccessRule) -> Self {
        match given.who {
            wire::AccessRuleWho::Everybody => Rule::Everybody,
            wire::AccessRuleWho::Nobody => Rule::Nobody,
            wire::AccessRuleWho::Chosen => Rule::Chosen { members: given.members.clone().unwrap_or_default() }.clean(),
        }
    }

    fn members(&self) -> &[String] {
        match self {
            Rule::Chosen { members } => members,
            _ => &[],
        }
    }

    fn shown(&self) -> wire::AccessRule {
        match self {
            Rule::Everybody => wire::AccessRule {
                who: wire::AccessRuleWho::Everybody,
                members: None,
            },
            Rule::Nobody => wire::AccessRule {
                who: wire::AccessRuleWho::Nobody,
                members: None,
            },
            Rule::Chosen { members } => wire::AccessRule {
                who: wire::AccessRuleWho::Chosen,
                members: Some(members.clone()),
            },
        }
    }
}

/// A chat's own manage rules, past the host's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ChatRules {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manage_read: Option<Rule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manage_write: Option<Rule>,
}

/// A chat's rules as its file keeps them: both sides, or (an older host's) one rule for both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum KeptChatRules {
    One(Rule),
    Sides(ChatRules),
}

impl KeptChatRules {
    fn sides(&self) -> ChatRules {
        match self {
            KeptChatRules::One(rule) => {
                let rule = rule.clone().clean();
                ChatRules { manage_read: Some(rule.clone()), manage_write: Some(rule) }
            }
            KeptChatRules::Sides(sides) => ChatRules {
                manage_read: sides.manage_read.clone().map(Rule::clean),
                manage_write: sides.manage_write.clone().map(Rule::clean),
            },
        }
    }
}

type Rules = BTreeMap<String, Rule>;

pub(crate) struct Access {
    rules: Rules,
    groups: BTreeMap<String, Vec<String>>,
}

impl Access {
    pub fn load(dir: &Path) -> Self {
        #[derive(Default, Deserialize)]
        struct Saved {
            /// Each rule as it was kept (one that isn't one: nobody's).
            #[serde(default)]
            rules: BTreeMap<String, Lenient<Option<Rule>>>,
            /// Each group's members (one that isn't a list of ids: left out).
            #[serde(default)]
            groups: BTreeMap<String, Lenient<Option<Vec<String>>>>,
        }
        let saved: Saved = std::fs::read(dir.join("access.json"))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let mut rules = Rules::new();
        for &name in RULES {
            let (cap, _) = split(name);
            // (an older host's rule for a capability's both sides, under the capability's own name)
            let previous = saved
                .rules
                .get(name)
                .or_else(|| (cap != "access" || name == "access_write").then(|| saved.rules.get(cap)).flatten());
            let rule = match previous {
                Some(Lenient(rule)) => rule.clone().map_or(Rule::Nobody, Rule::clean),
                None if name == "access_write" => Rule::Nobody,
                None => Rule::Everybody,
            };
            rules.insert(name.to_owned(), rule);
        }
        for cap in SIDES {
            paired(&mut rules, &format!("{cap}_write"), None);
        }
        let groups = saved
            .groups
            .into_iter()
            .filter_map(|(name, Lenient(members))| Some((name, members?)))
            .collect();
        Self { rules, groups: clean_groups(groups).unwrap_or_default() }
    }

    fn rule(&self, name: &str) -> &Rule {
        self.rules.get(name).unwrap_or(&Rule::Nobody)
    }

    pub fn allows(&self, origin: Option<&Origin>, name: &str, session: Option<&Session>) -> bool {
        let Some(origin) = origin else { return true };
        let (cap, side) = split(name);
        if cap == "manage"
            && let Some(session) = session
        {
            let own = own_rules(session);
            let read = own.manage_read.clone().unwrap_or_else(|| self.rule("manage_read").clone());
            let rule = if side == Some("write") {
                let write = own.manage_write.clone().unwrap_or_else(|| self.rule("manage_write").clone());
                narrower(&write, &read)
            } else {
                read
            };
            return self.lets(&rule, origin);
        }
        self.lets(self.rule(name), origin) || side == Some("read") && self.lets(self.rule(&format!("{cap}_write")), origin)
    }

    fn lets(&self, rule: &Rule, origin: &Origin) -> bool {
        match rule {
            Rule::Everybody => true,
            Rule::Nobody => false,
            Rule::Chosen { members } => {
                origin.verified
                    && members.iter().any(|member| {
                        *member == origin.member
                            || member.strip_prefix("group:").is_some_and(|group| {
                                self.groups.get(group).is_some_and(|ms| ms.iter().any(|m| *m == origin.member))
                            })
                    })
            }
        }
    }

    fn replace(&mut self, dir: &Path, rules: Rules, groups: BTreeMap<String, Vec<String>>) -> Result<(), String> {
        // strict: a rule that couldn't be kept wasn't set.
        crate::atomic::write_json(
            &dir.join("access.json"),
            &json!({"rules": rules, "groups": groups}),
            Some(1),
            crate::atomic::Options { mode: None, strict: true },
        )
        .map_err(|issue| format!("access.json: {issue}"))?;
        self.rules = rules;
        self.groups = groups;
        Ok(())
    }
}

pub(crate) fn handle(server: &mut Server, conn: u64, request: &Request) -> baude_wire::Outgoing {
    let req = Some(request.req().cloned());
    let error = |issue: String| crate::server::failed(req.clone(), issue).into();
    let (sid, set) = match request {
        Request::AccessSet(set) => (set.session.clone().flatten(), Some(set)),
        Request::Access(a) => (a.session.clone().flatten(), None),
        _ => (None, None),
    };
    let sid = sid.as_deref();
    if let Some(sid) = sid {
        let Some(session) = server.sessions.get(sid) else {
            return error(format!("no session {sid}"));
        };
        if !server.allowed(conn, "manage_read", Some(session)) {
            return error(format!("no session {sid}"));
        }
    }
    if let Some(set) = set {
        if let Err(issue) = change(server, sid, set) {
            return error(issue);
        }
        server.dirty = true;
    }
    let own = sid
        .and_then(|sid| server.sessions.get(sid))
        .map(own_rules)
        .filter(|own| own.manage_read.is_some() || own.manage_write.is_some());
    let view = server.mesh.state().view();
    let mut members = Vec::new();
    let mut listed = BTreeSet::from([server.id().to_owned()]);
    let reached = view.members.iter().flatten().map(|m| (Some(m.id.clone()), m.name.clone()));
    let gone = view.gone.iter().flatten().map(|g| (g.id.clone(), g.name.clone()));
    for (id, name) in reached.chain(gone) {
        if let Some(id) = id.filter(|id| is_id(id))
            && listed.insert(id.clone())
        {
            let name = name.unwrap_or_else(|| shorten(&id, 8));
            members.push(wire::AccessMember { id, name });
        }
    }
    let own_listed = own.iter().flat_map(|o| o.manage_read.iter().chain(&o.manage_write));
    for id in server.access.rules.values().chain(own_listed).flat_map(|r| r.members()).filter(|m| is_id(m)) {
        if listed.insert(id.clone()) {
            members.push(wire::AccessMember { id: id.clone(), name: shorten(id, 8) });
        }
    }
    let rule_of = |name: &str| {
        server
            .access
            .rules
            .get(name)
            .map(Rule::shown)
            .unwrap_or_else(|| {
                if name == "access_write" {
                    Rule::Nobody.shown()
                } else {
                    Rule::Everybody.shown()
                }
            })
    };
    let state = wire::AccessState {
        host: server.name().to_owned(),
        rules: wire::AccessRules {
            shell: rule_of("shell"),
            browser_read: rule_of("browser_read"),
            browser_write: rule_of("browser_write"),
            providers: rule_of("providers"),
            model_files: rule_of("model_files"),
            spawn: rule_of("spawn"),
            manage_read: rule_of("manage_read"),
            manage_write: rule_of("manage_write"),
            kube_read: rule_of("kube_read"),
            kube_write: rule_of("kube_write"),
            docker_read: rule_of("docker_read"),
            docker_write: rule_of("docker_write"),
            databases: rule_of("databases"),
            subscriptions_read: rule_of("subscriptions_read"),
            subscriptions_write: rule_of("subscriptions_write"),
            access_read: rule_of("access_read"),
            access_write: rule_of("access_write"),
        },
        members,
        editable: server.allowed(conn, "access_write", None),
        groups: Some(server.access.groups.clone()),
    };
    let chat = Some(own.map(|o| wire::AccessChat {
        manage_read: o.manage_read.as_ref().map(Rule::shown),
        manage_write: o.manage_write.as_ref().map(Rule::shown),
    }));
    let session = Some(sid.map(str::to_owned));
    match request {
        Request::AccessSet(_) => wire::AccessSetReply { req, state, session, chat, ..Default::default() }.into(),
        _ => wire::AccessReply { req, state, session, chat, ..Default::default() }.into(),
    }
}

fn change(server: &mut Server, session: Option<&str>, set: &wire::AccessSet) -> Result<(), String> {
    let name = set
        .capability
        .flatten()
        .and_then(|c| serde_json::to_value(c).ok())
        .and_then(|c| c.as_str().map(str::to_owned))
        .unwrap_or_default();
    let name = name.as_str();
    let rule = set.rule.clone().flatten().map(|r| Rule::of(&r));
    if let Some(session) = session.and_then(|sid| server.sessions.get_mut(sid)) {
        if !matches!(name, "manage_read" | "manage_write") {
            return Err(BAD_RULE.into());
        }
        let mut own = own_rules(session);
        let host_rules = &server.access.rules;
        match rule {
            None => {
                if name == "manage_read" {
                    own.manage_read = None;
                    if let Some(write) = &own.manage_write {
                        own.manage_write = Some(narrower(write, &host_rules["manage_read"]));
                    }
                } else {
                    own.manage_write = None;
                }
            }
            Some(rule) => {
                let mut sides: Rules = Rules::new();
                sides.extend(own.manage_read.clone().map(|r| ("manage_read".to_owned(), r)));
                sides.extend(own.manage_write.clone().map(|r| ("manage_write".to_owned(), r)));
                sides.insert(name.to_owned(), rule);
                paired(&mut sides, name, Some(host_rules));
                own.manage_read = sides.remove("manage_read");
                own.manage_write = sides.remove("manage_write");
            }
        }
        let before = session.meta.clone();
        session.meta.access = (own.manage_read.is_some() || own.manage_write.is_some()).then_some(KeptChatRules::Sides(own));
        if let Err(issue) = session.save(&server.dir) {
            session.meta = before;
            return Err(issue.to_string());
        }
    } else if let Some(groups) = &set.groups {
        let groups = clean_groups(groups.clone())?;
        server.access.replace(&server.dir, server.access.rules.clone(), groups)?;
    } else {
        if !RULES.contains(&name) {
            return Err(BAD_RULE.into());
        }
        let Some(rule) = rule else {
            return Err(BAD_RULE.into());
        };
        let mut rules = server.access.rules.clone();
        rules.insert(name.to_owned(), rule);
        paired(&mut rules, name, None);
        server.access.replace(&server.dir, rules, server.access.groups.clone())?;
    }
    Ok(())
}

pub(crate) fn label(rule: &str) -> String {
    let (cap, side) = split(rule);
    let name = match cap {
        "shell" => "Shell",
        "browser" => "Emission Browser",
        "providers" => "Providers",
        "model_files" => "Model Files",
        "spawn" => "Agent Spawn",
        "manage" => "Agent Management",
        "kube" => "Kubernetes",
        "docker" => "Docker",
        "databases" => "Database Schemas",
        "subscriptions" => "Subscriptions",
        "access" => "Access Rules",
        _ => cap,
    };
    match side {
        Some(side) => format!("{name} ({})", if side == "read" { "Read" } else { "Write" }),
        None => name.to_owned(),
    }
}

fn split(name: &str) -> (&str, Option<&str>) {
    if let Some((cap, side @ ("read" | "write"))) = name.rsplit_once('_') {
        (cap, Some(side))
    } else {
        (name, None)
    }
}

fn own_rules(session: &Session) -> ChatRules {
    session.meta.access.as_ref().map(KeptChatRules::sides).unwrap_or_default()
}

fn valid_group(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_alphanumeric() || c == '_')
        && name.chars().count() <= 40
        && chars.all(|c| c.is_alphanumeric() || " _.-".contains(c))
}

fn clean_groups(groups: BTreeMap<String, Vec<String>>) -> Result<BTreeMap<String, Vec<String>>, String> {
    if groups.len() > 32 {
        return Err(BAD_GROUPS.into());
    }
    let mut clean = BTreeMap::new();
    for (name, members) in groups {
        if !valid_group(name.trim()) {
            return Err(BAD_GROUPS.into());
        }
        clean.insert(name.trim().to_owned(), unique(members.iter().map(String::as_str).filter(|m| is_id(m))));
    }
    Ok(clean)
}

fn unique<'a>(members: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    members.filter(|member| seen.insert(*member)).take(256).map(str::to_owned).collect()
}

fn wider(a: &Rule, b: &Rule) -> Rule {
    match (a, b) {
        (Rule::Nobody, _) | (_, Rule::Everybody) => b.clone(),
        (_, Rule::Nobody) | (Rule::Everybody, _) => a.clone(),
        _ => Rule::Chosen { members: unique(a.members().iter().chain(b.members()).map(String::as_str)) },
    }
}

fn narrower(a: &Rule, b: &Rule) -> Rule {
    match (a, b) {
        (Rule::Everybody, _) | (_, Rule::Nobody) => b.clone(),
        (_, Rule::Everybody) | (Rule::Nobody, _) => a.clone(),
        _ => {
            let shared: Vec<String> = a.members().iter().filter(|id| b.members().contains(id)).cloned().collect();
            if shared.is_empty() { Rule::Nobody } else { Rule::Chosen { members: shared } }
        }
    }
}

/// A capability's read and write kept in step as one's set: its write no wider than its read, its read as wide as
/// its write (base: the rules a side not in rules is taken from).
fn paired(rules: &mut Rules, name: &str, base: Option<&Rules>) {
    let (cap, Some(side)) = split(name) else {
        return;
    };
    let (read, write) = (format!("{cap}_read"), format!("{cap}_write"));
    let rule = |rules: &Rules, name: &str| {
        rules.get(name).or_else(|| base.and_then(|b| b.get(name))).cloned().unwrap_or(Rule::Everybody)
    };
    if side == "read" {
        let narrow = narrower(&rule(rules, &write), &rule(rules, &read));
        if narrow != rule(rules, &write) {
            rules.insert(write, narrow);
        }
    } else {
        let wide = wider(&rule(rules, &read), &rule(rules, &write));
        if wide != rule(rules, &read) {
            rules.insert(read, wide);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "11111111-1111-4111-8111-111111111111";
    const THEM: &str = "22222222-2222-4222-8222-222222222222";
    const OTHER: &str = "33333333-3333-4333-8333-333333333333";

    fn member(id: &str, verified: bool) -> Origin {
        Origin { member: id.into(), verified, sender: None }
    }

    fn kept(rules: serde_json::Value) -> Access {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("access.json"), rules.to_string()).unwrap();
        Access::load(dir.path())
    }

    /// P460: each capability's everybody / nobody / chosen members (or a group of them), held by the host; a head
    /// on this machine or over ssh (no mesh origin) is never refused.
    #[test]
    fn a_capability_is_let_to_everybody_nobody_or_those_chosen() {
        let access = kept(json!({
            "rules": {"shell": {"who": "nobody"}, "spawn": {"who": "chosen", "members": [THEM, "group:team", "not an id"]}},
            "groups": {"team": [OTHER]},
        }));
        let (them, other, stranger) = (member(THEM, true), member(OTHER, true), member(ME, true));
        assert!(access.allows(None, "shell", None), "own machine and ssh heads: never refused");
        assert!(!access.allows(Some(&them), "shell", None));
        assert!(access.allows(Some(&them), "spawn", None) && access.allows(Some(&other), "spawn", None), "chosen, or in a chosen group");
        assert!(!access.allows(Some(&stranger), "spawn", None));
        assert!(!access.allows(Some(&member(THEM, false)), "spawn", None), "a member not verified isn't the one chosen");
        assert!(access.allows(Some(&stranger), "browser_read", None), "unset: everybody");
        assert!(!access.allows(Some(&stranger), "access_write", None), "changing the rules: nobody unless set");
    }

    /// P476: a capability with both sides has a read and a write rule; an older host's one rule is both, write is
    /// never wider than read, and who may write may read.
    #[test]
    fn read_and_write_are_ruled_apart() {
        let old = kept(json!({"rules": {"docker": {"who": "nobody"}}}));
        let them = member(THEM, true);
        assert!(!old.allows(Some(&them), "docker_read", None) && !old.allows(Some(&them), "docker_write", None), "one rule kept for both");
        let split = kept(json!({"rules": {"kube_read": {"who": "everybody"}, "kube_write": {"who": "chosen", "members": [OTHER]}}}));
        assert!(split.allows(Some(&them), "kube_read", None));
        assert!(!split.allows(Some(&them), "kube_write", None));
        assert!(split.allows(Some(&member(OTHER, true)), "kube_write", None));
        let wide_write = kept(json!({"rules": {"browser_read": {"who": "nobody"}, "browser_write": {"who": "chosen", "members": [THEM]}}}));
        assert!(wide_write.allows(Some(&them), "browser_read", None), "who may write may read");
        let mut rules: Rules = [("manage_read".to_owned(), Rule::Chosen { members: vec![THEM.into()] }), ("manage_write".to_owned(), Rule::Everybody)].into();
        paired(&mut rules, "manage_read", None);
        assert_eq!(rules["manage_write"], Rule::Chosen { members: vec![THEM.into()] }, "write narrowed to read");
    }

    /// P460: a chat's own manage rules, past the host's; its write never wider than its read.
    #[test]
    fn a_chat_has_rules_of_its_own() {
        let access = kept(json!({}));
        let mut session = Session::default();
        session.meta.access = Some(KeptChatRules::Sides(ChatRules {
            manage_read: Some(Rule::Chosen { members: vec![THEM.into()] }),
            manage_write: Some(Rule::Everybody),
        }));
        let (them, other) = (member(THEM, true), member(OTHER, true));
        assert!(access.allows(Some(&them), "manage_read", Some(&session)));
        assert!(!access.allows(Some(&other), "manage_read", Some(&session)));
        assert!(!access.allows(Some(&other), "manage_write", Some(&session)), "write no wider than read");
        assert!(access.allows(Some(&other), "manage_read", None), "another chat: the host's rule");
    }
}
