//! Settings → Access and a chat's Access… (accessview.py, baudelib/access.py's names): who in the mesh may use each
//! of a host's capabilities, read and write apart where a capability has both, as email-To fields (members as
//! pills, Everybody an accent pill, none Nobody), each change sent at once (access_set); the host's Host Groups,
//! usable in rules as group:<name>. A chat's own Agent Management rules go before its host's (Same as Host first).

use serde_json::{Value, json};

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
pub fn keys_of(rule: Option<&Value>, chat: bool) -> Vec<String> {
    let Some(rule) = rule.filter(|r| !r.is_null()) else {
        return if chat {
            vec![SAME.into()]
        } else {
            vec![EVERYBODY.into()]
        };
    };
    match rule["who"].as_str().unwrap_or("everybody") {
        "everybody" => vec![EVERYBODY.into()],
        "chosen" => rule["members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m.as_str().map(str::to_owned))
            .collect(),
        _ => vec![],
    }
}

/// The rule for a field's pills: None (null) for Same as Host.
pub fn rule_of(keys: &[String]) -> Value {
    if keys.iter().any(|k| k == SAME) {
        return Value::Null;
    }
    if keys.iter().any(|k| k == EVERYBODY) {
        return json!({"who": "everybody"});
    }
    if keys.is_empty() {
        json!({"who": "nobody"})
    } else {
        json!({"who": "chosen", "members": keys})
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

pub fn access_msg() -> Value {
    json!({"op": "access"})
}

pub fn set_msg(rule_name: &str, rule: Value) -> Value {
    json!({"op": "access_set", "capability": rule_name, "rule": rule})
}

pub fn groups_msg(groups: &serde_json::Map<String, Value>) -> Value {
    json!({"op": "access_set", "groups": groups})
}

pub fn chat_msg(session: &str) -> Value {
    json!({"op": "access", "session": session})
}

pub fn chat_set_msg(session: &str, rule_name: &str, rule: Value) -> Value {
    json!({"op": "access_set", "session": session, "capability": rule_name, "rule": rule})
}

/// A rule letting in only those both a and b do.
pub fn narrower(a: &Value, b: &Value) -> Value {
    if a["who"] == "everybody" || b["who"] == "nobody" {
        return b.clone();
    }
    if b["who"] == "everybody" || a["who"] == "nobody" {
        return a.clone();
    }
    let bm: Vec<&Value> = b["members"]
        .as_array()
        .map(|m| m.iter().collect())
        .unwrap_or_default();
    let both: Vec<Value> = a["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| bm.contains(m))
        .cloned()
        .collect();
    if both.is_empty() {
        json!({"who": "nobody"})
    } else {
        json!({"who": "chosen", "members": both})
    }
}

/// An access answer as the page draws it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub rules: serde_json::Map<String, Value>,
    /// The hosts (members) the host can name, then its groups as members (group:<name>).
    pub members: Vec<(String, String)>,
    /// Just the hosts, for the groups' editor.
    pub hosts: Vec<(String, String)>,
    pub groups: serde_json::Map<String, Value>,
    pub editable: bool,
    /// A chat's own rules, where asked of a chat.
    pub chat: Option<serde_json::Map<String, Value>>,
}

/// An access (or access_set) answer; Err with what to say where it's refused.
pub fn state_of(reply: &Value) -> Result<State, String> {
    if reply["op"] != "access" && reply["op"] != "access_set" || reply.get("state").is_none() {
        return Err(reply["error"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| crate::host_ask::said(reply)));
    }
    let state = &reply["state"];
    let groups = state["groups"].as_object().cloned().unwrap_or_default();
    let hosts: Vec<(String, String)> = state["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            (!id.starts_with(GROUP))
                .then(|| (id.to_owned(), m["name"].as_str().unwrap_or(id).to_owned()))
        })
        .collect();
    let mut members = hosts.clone();
    members.extend(groups.keys().map(|n| (format!("{GROUP}{n}"), n.clone())));
    Ok(State {
        rules: state["rules"].as_object().cloned().unwrap_or_default(),
        members,
        hosts,
        groups,
        editable: state["editable"].as_bool().unwrap_or(true),
        chat: reply["chat"].as_object().cloned(),
    })
}

impl State {
    /// Whether the host has all of a capability's rules (older code: the row's hidden).
    pub fn has(&self, cap: &str) -> bool {
        rules_of(cap)
            .iter()
            .all(|r| self.rules.get(r).is_some_and(|v| !v.is_null()))
    }

    /// A rule's field's pills: the host's (or, for a chat, its own, Same as Host where it has none; its write within
    /// its read).
    pub fn keys(&self, rule: &str, chat: bool) -> Vec<String> {
        if !chat {
            return keys_of(self.rules.get(rule), false);
        }
        let own = self.chat.clone().unwrap_or_default();
        if !own.contains_key(rule) || own[rule].is_null() {
            return keys_of(None, true);
        }
        let host_read = self
            .rules
            .get("manage_read")
            .cloned()
            .unwrap_or(json!({"who": "everybody"}));
        let read = own
            .get("manage_read")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(host_read);
        let checked = if rule == "manage_write" {
            narrower(&own[rule], &read)
        } else {
            read
        };
        keys_of(Some(&checked), true)
    }

    /// A group's row's subtitle: its hosts' names, or Nobody.
    pub fn group_line(&self, name: &str) -> String {
        let members: Vec<String> = self.groups[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m.as_str())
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
    groups: &serde_json::Map<String, Value>,
    old: Option<&str>,
    save: Option<(&str, Vec<String>)>,
) -> serde_json::Map<String, Value> {
    let mut out: serde_json::Map<String, Value> = groups
        .iter()
        .filter(|(k, _)| Some(k.as_str()) != old)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Some((name, hosts)) = save {
        out.insert(name.to_owned(), json!(hosts));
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
    fn fields_take_pills_as_mail_does() {
        let keys = add(&[EVERYBODY.into()], "m1");
        assert_eq!(keys, vec!["m1"]);
        assert_eq!(rule_of(&keys), json!({"who": "chosen", "members": ["m1"]}));
        assert_eq!(rule_of(&remove(&keys, "m1")), json!({"who": "nobody"}));
        assert_eq!(rule_of(&add(&keys, EVERYBODY)), json!({"who": "everybody"}));
        assert_eq!(capabilities().len(), 11);
        assert!(split("kube") && !split("shell"));
    }
}
