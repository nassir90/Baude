//! Settings → Access and a chat's Access… (accessview.py, baudelib/access.py's names): who in the mesh may use each
//! of a host's capabilities, read and write apart where a capability has both, as email-To fields (members as
//! pills, Everybody an accent pill, none Nobody), each change sent at once (access_set); the host's Host Groups,
//! usable in rules as group:<name>. A chat's own Agent Management rules go before its host's (Same as Host first).

use std::collections::BTreeMap;

use baude_wire::types::{
    Access, AccessChat, AccessOp, AccessReply, AccessRule, AccessRuleWho, AccessRules, AccessSet,
    AccessSetCapability, AccessSetOp, AccessSetReply, AccessState,
};

use crate::copy::say;

/// Every rule, as the wire's AccessRules has them.
pub const RULES: [&str; 17] = [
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

/// A field's pills' keys beside the members' ids: Everybody, a chat's Same as Host.
pub const EVERYBODY: &str = "*everybody";
pub const SAME: &str = "*same";
pub const GROUP: &str = "group:";

/// The capability a rule's for.
pub fn capability(rule: &str) -> &str {
    rule.strip_suffix("_read")
        .or_else(|| rule.strip_suffix("_write"))
        .unwrap_or(rule)
}

/// The capabilities, in the page's order.
pub fn capabilities() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = vec![];
    for rule in RULES {
        let cap = capability(rule);
        if !out.contains(&cap) {
            out.push(cap);
        }
    }
    out
}

pub fn split(cap: &str) -> bool {
    RULES.contains(&format!("{cap}_read").as_str())
}

/// A capability's rules: its read and write, or the one.
pub fn rules_of(cap: &str) -> Vec<String> {
    if split(cap) {
        vec![format!("{cap}_read"), format!("{cap}_write")]
    } else {
        vec![cap.to_owned()]
    }
}

/// Map a rule's wire name to its typed `AccessSetCapability` variant.
pub fn wire_capability(rule: &str) -> Option<AccessSetCapability> {
    Some(match rule {
        "shell" => AccessSetCapability::Shell,
        "browser_read" => AccessSetCapability::BrowserRead,
        "browser_write" => AccessSetCapability::BrowserWrite,
        "providers" => AccessSetCapability::Providers,
        "model_files" => AccessSetCapability::ModelFiles,
        "spawn" => AccessSetCapability::Spawn,
        "manage_read" => AccessSetCapability::ManageRead,
        "manage_write" => AccessSetCapability::ManageWrite,
        "kube_read" => AccessSetCapability::KubeRead,
        "kube_write" => AccessSetCapability::KubeWrite,
        "docker_read" => AccessSetCapability::DockerRead,
        "docker_write" => AccessSetCapability::DockerWrite,
        "databases" => AccessSetCapability::Databases,
        "subscriptions_read" => AccessSetCapability::SubscriptionsRead,
        "subscriptions_write" => AccessSetCapability::SubscriptionsWrite,
        "access_read" => AccessSetCapability::AccessRead,
        "access_write" => AccessSetCapability::AccessWrite,
        _ => return None,
    })
}

fn rule_in_rules<'a>(rules: &'a AccessRules, name: &str) -> Option<&'a AccessRule> {
    Some(match name {
        "shell" => &rules.shell,
        "browser_read" => &rules.browser_read,
        "browser_write" => &rules.browser_write,
        "providers" => &rules.providers,
        "model_files" => &rules.model_files,
        "spawn" => &rules.spawn,
        "manage_read" => &rules.manage_read,
        "manage_write" => &rules.manage_write,
        "kube_read" => &rules.kube_read,
        "kube_write" => &rules.kube_write,
        "docker_read" => &rules.docker_read,
        "docker_write" => &rules.docker_write,
        "databases" => &rules.databases,
        "subscriptions_read" => &rules.subscriptions_read,
        "subscriptions_write" => &rules.subscriptions_write,
        "access_read" => &rules.access_read,
        "access_write" => &rules.access_write,
        _ => return None,
    })
}

fn chat_rule<'a>(chat: &'a AccessChat, name: &str) -> Option<&'a AccessRule> {
    match name {
        "manage_read" => chat.manage_read.as_ref(),
        "manage_write" => chat.manage_write.as_ref(),
        _ => None,
    }
}

fn everybody_rule() -> AccessRule {
    AccessRule {
        who: AccessRuleWho::Everybody,
        members: None,
    }
}

fn nobody_rule() -> AccessRule {
    AccessRule {
        who: AccessRuleWho::Nobody,
        members: None,
    }
}

/// A capability's name as every app says it.
pub fn named(cap: &str) -> String {
    let key = match cap {
        "shell" => "kube.shell".to_owned(),
        "providers" => "deps.providers".to_owned(),
        "kube" => "window.kubernetes".to_owned(),
        "docker" => "window.docker".to_owned(),
        "databases" => "window.database_schemas".to_owned(),
        "subscriptions" => "subscriptions.title".to_owned(),
        other => format!("access.{other}"),
    };
    say(&key, &[])
}

/// A rule's side's label ("Read", "Write"), or "" for a capability with one rule.
pub fn side(rule: &str) -> String {
    if rule.ends_with("_read") {
        say("access.read", &[])
    } else if rule.ends_with("_write") {
        say("access.write", &[])
    } else {
        String::new()
    }
}

/// A rule as its field's pills: [EVERYBODY] for everybody, [] for nobody, the members' ids for chosen; a chat's
/// Same as Host (None): [SAME].
pub fn keys_of(rule: Option<&AccessRule>, chat: bool) -> Vec<String> {
    let Some(rule) = rule else {
        return if chat {
            vec![SAME.into()]
        } else {
            vec![EVERYBODY.into()]
        };
    };
    match rule.who {
        AccessRuleWho::Everybody => vec![EVERYBODY.into()],
        AccessRuleWho::Chosen => rule.members.clone().unwrap_or_default(),
        AccessRuleWho::Nobody => vec![],
    }
}

/// The rule for a field's pills: None for Same as Host.
pub fn rule_of(keys: &[String]) -> Option<AccessRule> {
    if keys.iter().any(|k| k == SAME) {
        return None;
    }
    if keys.iter().any(|k| k == EVERYBODY) {
        return Some(everybody_rule());
    }
    if keys.is_empty() {
        Some(nobody_rule())
    } else {
        Some(AccessRule {
            who: AccessRuleWho::Chosen,
            members: Some(keys.to_vec()),
        })
    }
}

/// key let in: Everybody and Same as Host in place of all, a member in place of either.
pub fn add(keys: &[String], key: &str) -> Vec<String> {
    if key == EVERYBODY || key == SAME {
        return vec![key.to_owned()];
    }
    let mut out: Vec<String> = keys
        .iter()
        .filter(|k| *k != EVERYBODY && *k != SAME)
        .cloned()
        .collect();
    out.push(key.to_owned());
    out
}

pub fn remove(keys: &[String], key: &str) -> Vec<String> {
    keys.iter().filter(|k| *k != key).cloned().collect()
}

/// A pill's name: Everybody, Same as Host, a member's (or a group's) name, else its id's start.
pub fn pill_name(key: &str, members: &[(String, String)]) -> String {
    match key {
        EVERYBODY => say("access.everybody", &[]),
        SAME => say("access.same_as_host", &[]),
        _ => members
            .iter()
            .find(|(id, _)| id == key)
            .map(|(_, n)| n.clone())
            .unwrap_or_else(|| key.chars().take(8).collect()),
    }
}

/// Who may be added, in order: Same as Host (a chat's), Everybody, then the members, but those it has; matched as
/// typed (names starting with it first).
pub fn offered(
    keys: &[String],
    members: &[(String, String)],
    chat: bool,
    typed: &str,
) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = vec![];
    if chat {
        all.push((SAME.into(), pill_name(SAME, members)));
    }
    all.push((EVERYBODY.into(), pill_name(EVERYBODY, members)));
    all.extend(members.iter().cloned());
    let all: Vec<_> = all.into_iter().filter(|(k, _)| !keys.contains(k)).collect();
    let typed = typed.trim().to_lowercase();
    let first: Vec<_> = all
        .iter()
        .filter(|(_, n)| n.to_lowercase().starts_with(&typed))
        .cloned()
        .collect();
    let rest: Vec<_> = all
        .iter()
        .filter(|(k, n)| !first.iter().any(|(f, _)| f == k) && n.to_lowercase().contains(&typed))
        .cloned()
        .collect();
    first.into_iter().chain(rest).collect()
}

pub fn access_msg() -> Access {
    Access {
        op: AccessOp::Value,
        req: None,
        trace: None,
        session: None,
    }
}

pub fn set_msg(rule_name: &str, rule: Option<AccessRule>) -> AccessSet {
    AccessSet {
        op: AccessSetOp::Value,
        req: None,
        trace: None,
        capability: Some(wire_capability(rule_name)),
        session: None,
        rule: Some(rule),
        groups: None,
    }
}

pub fn groups_msg(groups: BTreeMap<String, Vec<String>>) -> AccessSet {
    AccessSet {
        op: AccessSetOp::Value,
        req: None,
        trace: None,
        capability: None,
        session: None,
        rule: None,
        groups: Some(groups),
    }
}

pub fn chat_msg(session: &str) -> Access {
    Access {
        op: AccessOp::Value,
        req: None,
        trace: None,
        session: Some(Some(session.to_owned())),
    }
}

pub fn chat_set_msg(session: &str, rule_name: &str, rule: Option<AccessRule>) -> AccessSet {
    AccessSet {
        op: AccessSetOp::Value,
        req: None,
        trace: None,
        capability: Some(wire_capability(rule_name)),
        session: Some(Some(session.to_owned())),
        rule: Some(rule),
        groups: None,
    }
}

/// A rule letting in only those both a and b do.
pub fn narrower(a: &AccessRule, b: &AccessRule) -> AccessRule {
    if a.who == AccessRuleWho::Everybody || b.who == AccessRuleWho::Nobody {
        return b.clone();
    }
    if b.who == AccessRuleWho::Everybody || a.who == AccessRuleWho::Nobody {
        return a.clone();
    }
    let bm = b.members.as_deref().unwrap_or_default();
    let both: Vec<String> = a
        .members
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|m| bm.contains(m))
        .cloned()
        .collect();
    if both.is_empty() {
        nobody_rule()
    } else {
        AccessRule {
            who: AccessRuleWho::Chosen,
            members: Some(both),
        }
    }
}

/// An access answer as the page draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub rules: AccessRules,
    /// The hosts (members) the host can name, then its groups as members (group:<name>).
    pub members: Vec<(String, String)>,
    /// Just the hosts, for the groups' editor.
    pub hosts: Vec<(String, String)>,
    pub groups: BTreeMap<String, Vec<String>>,
    pub editable: bool,
    /// A chat's own rules, where asked of a chat.
    pub chat: Option<AccessChat>,
}

/// Build page state from the wire `AccessState` and optional `AccessChat`.
pub fn state_from_wire(state: &AccessState, chat: Option<&AccessChat>) -> State {
    let groups = state.groups.clone().unwrap_or_default();
    let hosts: Vec<(String, String)> = state
        .members
        .iter()
        .filter(|m| !m.id.starts_with(GROUP))
        .map(|m| (m.id.clone(), m.name.clone()))
        .collect();
    let mut members = hosts.clone();
    members.extend(groups.keys().map(|n| (format!("{GROUP}{n}"), n.clone())));
    State {
        rules: state.rules.clone(),
        members,
        hosts,
        groups,
        editable: state.editable,
        chat: chat.cloned(),
    }
}

pub fn state_from_access(reply: &AccessReply) -> State {
    state_from_wire(&reply.state, reply.chat.as_ref().and_then(Option::as_ref))
}

pub fn state_from_set(reply: &AccessSetReply) -> State {
    state_from_wire(&reply.state, reply.chat.as_ref().and_then(Option::as_ref))
}

impl State {
    /// The host's rule by name.
    pub fn rule(&self, name: &str) -> Option<&AccessRule> {
        rule_in_rules(&self.rules, name)
    }

    /// Whether the host has all of a capability's rules.
    pub fn has(&self, cap: &str) -> bool {
        rules_of(cap)
            .iter()
            .all(|r| rule_in_rules(&self.rules, r).is_some())
    }

    /// A rule's field's pills: the host's (or, for a chat, its own, Same as Host where it has none; its write within
    /// its read).
    pub fn keys(&self, rule: &str, chat: bool) -> Vec<String> {
        if !chat {
            return keys_of(rule_in_rules(&self.rules, rule), false);
        }
        let Some(own) = self.chat.as_ref() else {
            return keys_of(None, true);
        };
        let Some(own_rule) = chat_rule(own, rule) else {
            return keys_of(None, true);
        };
        let read = own
            .manage_read
            .as_ref()
            .unwrap_or(&self.rules.manage_read);
        let checked = if rule == "manage_write" {
            narrower(own_rule, read)
        } else {
            read.clone()
        };
        keys_of(Some(&checked), true)
    }

    /// A group's row's subtitle: its hosts' names, or Nobody.
    pub fn group_line(&self, name: &str) -> String {
        let members: Vec<String> = self
            .groups
            .get(name)
            .into_iter()
            .flatten()
            .map(|m| pill_name(m, &self.hosts))
            .collect();
        if members.is_empty() {
            say("access.nobody", &[])
        } else {
            members.join(", ")
        }
    }
}

/// The groups after an edit: name's removed (or renamed), the new one (save) with these hosts.
pub fn edited_groups(
    groups: &BTreeMap<String, Vec<String>>,
    old: Option<&str>,
    save: Option<(&str, Vec<String>)>,
) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = groups
        .iter()
        .filter(|(k, _)| Some(k.as_str()) != old)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Some((name, hosts)) = save {
        out.insert(name.to_owned(), hosts);
    }
    out
}

/// The failure toast.
pub fn failed(why: &str) -> String {
    say("access.failed", &[("why", why.into())])
}

/// "<n> more"'s pill.
pub fn n_more(n: usize) -> String {
    say("access.n_more", &[("n", n.into())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_access_keeps_overrides_separate_from_host_defaults() {
        let members = vec![("a".into(), "North team".into()), ("b".into(), "Team west".into())];
        assert_eq!(offered(&[], &members, true, "")[0].0, SAME);
        assert_eq!(offered(&[], &members, false, "")[0].0, EVERYBODY);
        let matches = offered(&[], &members, true, "TEAM");
        assert_eq!(matches.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        let selected = add(&[SAME.into()], "b");
        assert_eq!(selected, ["b"]);
        let read = rule_of(&selected).unwrap();
        assert_eq!(narrower(&everybody_rule(), &read), read);
        for rule in rules_of("manage") {
            let change = chat_set_msg("chat-a", &rule, Some(read.clone()));
            assert_eq!(change.session, Some(Some("chat-a".into())));
            assert_eq!(change.capability, Some(wire_capability(&rule)));
            let inherit = chat_set_msg("chat-a", &rule, rule_of(&add(&selected, SAME)));
            assert_eq!(inherit.rule, Some(None));
            assert!(set_msg(&rule, Some(read.clone())).session.is_none());
        }
    }

    #[test]
    fn fields_take_pills_as_mail_does() {
        let keys = add(&[EVERYBODY.into()], "m1");
        assert_eq!(keys, vec!["m1"]);
        assert_eq!(
            rule_of(&keys),
            Some(AccessRule {
                who: AccessRuleWho::Chosen,
                members: Some(vec!["m1".into()]),
            })
        );
        assert_eq!(rule_of(&remove(&keys, "m1")), Some(nobody_rule()));
        assert_eq!(rule_of(&add(&keys, EVERYBODY)), Some(everybody_rule()));
        assert_eq!(capabilities().len(), 11);
        assert!(split("kube") && !split("shell"));
    }
}

#[test]
fn a_hosts_group_edit_leaves_other_hosts_and_capability_rules_alone() {
    let original = BTreeMap::from([("Team".to_owned(), vec!["a".to_owned()])]);
    let changed = edited_groups(&original, Some("Team"), Some(("Build", vec!["b".into()])));
    let request = groups_msg(changed);
    assert_eq!(request.groups.unwrap()["Build"], ["b"]);
    assert!(request.rule.is_none() && request.capability.is_none());
    assert_eq!(original["Team"], ["a"]);
    for keys in [vec![], vec![EVERYBODY.to_owned()], vec!["a".into(), "b".into()]] {
        assert_eq!(keys_of(rule_of(&keys).as_ref(), false), keys);
    }
}
