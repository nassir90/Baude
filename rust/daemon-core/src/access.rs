use std::{collections::BTreeSet, path::Path};

use serde_json::{Value, json};

use crate::{
    server::{Origin, Server, error, reply},
    state::{Session, id, read_json, shorten},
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

pub(crate) struct Access {
    rules: Value,
    groups: Value,
}

impl Access {
    pub fn load(dir: &Path) -> Self {
        let saved = read_json(&dir.join("access.json")).unwrap_or(Value::Null);
        let mut rules = json!({});
        for &name in RULES {
            let (cap, _) = split(name);
            let host = &saved["rules"];
            let previous = host.get(name).or_else(|| {
                (cap != "access" || name == "access_write")
                    .then(|| host.get(cap))
                    .flatten()
            });
            rules[name] = match previous {
                Some(rule) => clean_rule(rule).unwrap_or_else(|_| nobody()),
                None if name == "access_write" => nobody(),
                None => everybody(),
            };
        }
        for cap in SIDES {
            paired(&mut rules, &format!("{cap}_write"), &Value::Null);
        }
        Self {
            rules,
            groups: clean_groups(&saved["groups"]).unwrap_or_else(|_| json!({})),
        }
    }

    pub fn allows(&self, origin: Option<&Origin>, name: &str, session: Option<&Session>) -> bool {
        let Some(origin) = origin else { return true };
        let (cap, side) = split(name);
        if cap == "manage"
            && let Some(session) = session
        {
            let own = own_rules(session);
            let rule = |name| own.get(name).unwrap_or(&self.rules[name]);
            let read = rule("manage_read");
            let rule = if side == Some("write") {
                narrower(rule("manage_write"), read)
            } else {
                read.clone()
            };
            return self.lets(&rule, origin);
        }
        self.lets(&self.rules[name], origin)
            || side == Some("read") && self.lets(&self.rules[format!("{cap}_write")], origin)
    }

    fn lets(&self, rule: &Value, origin: &Origin) -> bool {
        rule["who"] == "everybody"
            || rule["who"] == "chosen"
                && origin.verified
                && rule["members"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .any(|member| {
                        member == origin.member
                            || member.strip_prefix("group:").is_some_and(|group| {
                                self.groups[group].as_array().is_some_and(|members| {
                                    members.iter().any(|m| m == &origin.member)
                                })
                            })
                    })
    }

    fn replace(&mut self, dir: &Path, rules: Value, groups: Value) -> Result<(), String> {
        // strict: a rule that couldn't be kept wasn't set.
        crate::atomic::write_json(
            &dir.join("access.json"),
            &json!({"rules":rules,"groups":groups}),
            Some(1),
            crate::atomic::Options {
                mode: None,
                strict: true,
            },
        )
        .map_err(|issue| format!("access.json: {issue}"))?;
        self.rules = rules;
        self.groups = groups;
        Ok(())
    }
}

pub(crate) fn handle(server: &mut Server, conn: u64, msg: &Value) -> Value {
    let sid = msg["session"].as_str();
    if let Some(sid) = sid {
        let Some(session) = server.sessions.get(sid) else {
            return error(msg, format!("no session {sid}"));
        };
        if !server.allowed(conn, "manage_read", Some(session)) {
            return error(msg, format!("no session {sid}"));
        }
    }
    let op = msg["op"].as_str().unwrap_or_default();
    if op == "access_set" {
        if let Err(issue) = change(server, sid, msg) {
            return error(msg, issue);
        }
        server.dirty = true;
    }
    let own = sid
        .and_then(|sid| server.sessions.get(sid))
        .map(own_rules)
        .filter(|own| own.as_object().is_some_and(|own| !own.is_empty()));
    let view = server.mesh.view(server);
    let mut members = Vec::new();
    let mut listed = BTreeSet::from([server.id().to_owned()]);
    let reached = view.members.iter().flatten().map(|m| (Some(m.id.clone()), m.name.clone()));
    let gone = view.gone.iter().flatten().map(|g| (g.id.clone(), g.name.clone()));
    for (id, name) in reached.chain(gone) {
        if let Some(id) = id.filter(|id| crate::state::is_id(id))
            && listed.insert(id.clone())
        {
            members.push(json!({"id": id, "name": name}));
        }
    }
    let extra = server
        .access
        .rules
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, r)| r)
        .chain(
            own.as_ref()
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(_, r)| r),
        );
    for id in extra
        .flat_map(|r| r["members"].as_array().into_iter().flatten())
        .filter_map(id)
    {
        if listed.insert(id.to_owned()) {
            members.push(json!({"id":id,"name":shorten(id,8)}));
        }
    }
    reply(
        msg,
        op,
        json!({"state":{
        "host":server.name(),"rules":server.access.rules,"groups":server.access.groups,
        "members":members,"editable":server.allowed(conn,"access_write",None),
    },"session":sid,"chat":own}),
    )
}

fn change(server: &mut Server, session: Option<&str>, msg: &Value) -> Result<(), String> {
    let name = msg["capability"].as_str().unwrap_or_default();
    let rule = &msg["rule"];
    if let Some(session) = session.and_then(|sid| server.sessions.get_mut(sid)) {
        if !matches!(name, "manage_read" | "manage_write") {
            return Err(BAD_RULE.into());
        }
        let mut own = own_rules(session);
        if rule.is_null() {
            own.as_object_mut().unwrap().shift_remove(name);
            if name == "manage_read" && own.get("manage_write").is_some() {
                own["manage_write"] =
                    narrower(&own["manage_write"], &server.access.rules["manage_read"]);
            }
        } else {
            own[name] = clean_rule(rule)?;
            paired(&mut own, name, &server.access.rules);
        }
        let before = session.meta.clone();
        if own.as_object().unwrap().is_empty() {
            session.meta.access = Default::default();
        } else {
            session.meta.access = Some(own);
        }
        if let Err(issue) = session.save(&server.dir) {
            session.meta = before;
            return Err(issue.to_string());
        }
    } else if !msg["groups"].is_null() {
        let groups = clean_groups(&msg["groups"])?;
        server
            .access
            .replace(&server.dir, server.access.rules.clone(), groups)?;
    } else {
        if !RULES.contains(&name) {
            return Err(BAD_RULE.into());
        }
        let mut rules = server.access.rules.clone();
        rules[name] = clean_rule(rule)?;
        paired(&mut rules, name, &Value::Null);
        server
            .access
            .replace(&server.dir, rules, server.access.groups.clone())?;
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

fn nobody() -> Value {
    json!({"who":"nobody"})
}
fn everybody() -> Value {
    json!({"who":"everybody"})
}

fn own_rules(session: &Session) -> Value {
    let none = Value::Null;
    let rule = session.meta.access.as_ref().unwrap_or(&none);
    if rule.get("who").is_some() {
        let all = clean_rule(rule).unwrap_or_else(|_| nobody());
        return json!({"manage_read":all,"manage_write":all});
    }
    let mut rules = json!({});
    for side in ["manage_read", "manage_write"] {
        if let Some(rule) = rule.get(side) {
            rules[side] = clean_rule(rule).unwrap_or_else(|_| nobody());
        }
    }
    rules
}

fn valid_group(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '_')
        && name.chars().count() <= 40
        && chars.all(|c| c.is_alphanumeric() || " _.-".contains(c))
}

fn clean_groups(groups: &Value) -> Result<Value, String> {
    let Some(groups) = groups.as_object().filter(|groups| groups.len() <= 32) else {
        return Err(BAD_GROUPS.into());
    };
    let mut clean = json!({});
    for (name, members) in groups {
        if !valid_group(name.trim()) || !members.is_array() {
            return Err(BAD_GROUPS.into());
        }
        clean[name.trim()] = json!(unique(members.as_array().unwrap().iter().filter_map(id)));
    }
    Ok(clean)
}

fn clean_rule(rule: &Value) -> Result<Value, String> {
    match rule["who"].as_str() {
        Some("everybody") => Ok(everybody()),
        Some("nobody") => Ok(nobody()),
        Some("chosen") => {
            let members = rule["members"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|member| {
                    id(member).or_else(|| {
                        member
                            .as_str()
                            .filter(|s| s.strip_prefix("group:").is_some_and(valid_group))
                    })
                });
            Ok(json!({"who":"chosen","members":unique(members)}))
        }
        _ => Err(BAD_RULE.into()),
    }
}

fn unique<'a>(members: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut seen = BTreeSet::new();
    members
        .filter(|member| seen.insert(*member))
        .take(256)
        .collect()
}

fn keys(rule: &Value) -> impl Iterator<Item = &str> {
    rule["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn wider(a: &Value, b: &Value) -> Value {
    if a["who"] == "nobody" || b["who"] == "everybody" {
        b.clone()
    } else if b["who"] == "nobody" || a["who"] == "everybody" {
        a.clone()
    } else {
        json!({"who":"chosen","members":unique(keys(a).chain(keys(b)))})
    }
}

fn narrower(a: &Value, b: &Value) -> Value {
    if a["who"] == "everybody" || b["who"] == "nobody" {
        b.clone()
    } else if b["who"] == "everybody" || a["who"] == "nobody" {
        a.clone()
    } else {
        let shared: Vec<_> = keys(a)
            .filter(|id| keys(b).any(|other| other == *id))
            .collect();
        if shared.is_empty() {
            nobody()
        } else {
            json!({"who":"chosen","members":shared})
        }
    }
}

fn paired(rules: &mut Value, name: &str, base: &Value) {
    let (cap, Some(side)) = split(name) else {
        return;
    };
    let read = format!("{cap}_read");
    let write = format!("{cap}_write");
    let fallback = everybody();
    let rule = |name: &str| {
        rules
            .get(name)
            .or_else(|| base.get(name))
            .unwrap_or(&fallback)
    };
    if side == "read" {
        let narrow = narrower(rule(&write), rule(&read));
        if narrow != *rule(&write) {
            rules[write] = narrow;
        }
    } else {
        let wide = wider(rule(&read), rule(&write));
        if wide != *rule(&read) {
            rules[read] = wide;
        }
    }
}
