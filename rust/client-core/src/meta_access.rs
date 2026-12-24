//! Meta's settings for who in the mesh may use each host's capabilities (access_<rule>): read on every host reached,
//! narrowed by Meta, widened only by the user, on the rows it shows.

use std::{collections::BTreeMap, time::Duration};

use baude_wire::types::{AccessReply, AccessRule, AccessRuleWho, AccessSetReply};

use crate::{
    access_rules::{self as ar, State},
    host_ask,
    host_filter::{HostChoice, hosts_here},
    network::Network,
    rt,
};

/// How long a host's rules are waited for: one that doesn't answer reads as unknown.
const LOOK: Duration = Duration::from_secs(5);

const WHO: [(&str, AccessRuleWho); 3] =
    [("everybody", AccessRuleWho::Everybody), ("nobody", AccessRuleWho::Nobody), ("chosen", AccessRuleWho::Chosen)];

/// The rule a setting's name is for: access_<rule>.
pub fn rule_named(setting: &str) -> Option<&'static str> {
    let name = setting.trim().strip_prefix("access_")?;
    ar::RULES.into_iter().find(|r| *r == name)
}

async fn look(network: &Network, host: &HostChoice) -> Result<State, String> {
    let ask = ar::access_msg();
    match rt::timeout(LOOK, host_ask::call::<_, AccessReply>(network.client(&host.remote), &ask)).await {
        Ok(reply) => reply.map(|r| ar::state_from_access(&r)),
        Err(_) => Err(crate::copy::say("host_status.no_answer", &[])),
    }
}

/// A host's rule as Meta reads and writes it: everybody, nobody, or chosen: its members.
fn said(state: Option<&State>, rule: &str) -> String {
    let Some(rule) = state.and_then(|s| s.rule(rule)) else { return "unknown".into() };
    match rule.who {
        AccessRuleWho::Everybody => "everybody".into(),
        AccessRuleWho::Nobody => "nobody".into(),
        AccessRuleWho::Chosen => {
            let names: Vec<String> =
                rule.members.iter().flatten().map(|m| ar::pill_name(m, state.map_or(&[], |s| &s.members))).collect();
            format!("chosen: {}", names.join(", "))
        }
    }
}

/// The settings' rows in Meta's index: each rule on every host reached, all asked at once.
pub async fn rows(network: &Network) -> Vec<String> {
    let hosts = network.read(hosts_here);
    let states = futures_util::future::join_all(hosts.iter().map(|h| look(network, h))).await;
    ar::RULES
        .into_iter()
        .map(|rule| {
            let now: Vec<String> = hosts.iter().zip(&states).map(|(h, s)| format!("{}: {}", called(h, &hosts), said(s.as_ref().ok(), rule))).collect();
            let now = if now.is_empty() { "unknown".to_owned() } else { now.join("; ") };
            let both = if ar::split(ar::capability(rule)) { "; who may write may read too" } else { "" };
            format!(
                "access_{rule} = {now} · {} · who may use it on each host of the mesh, as [<host>:] everybody, nobody or chosen: \
                 <members>; you may narrow a rule, which you can't undo: only the user widens one, on its row{both}",
                titled(rule),
            )
        })
        .collect()
}

/// A host's name as Meta reads and writes it: with its key where another has the same one.
fn called(host: &HostChoice, hosts: &[HostChoice]) -> String {
    let same = hosts.iter().filter(|h| h.name.eq_ignore_ascii_case(&host.name)).count() > 1;
    if same { format!("{} ({})", host.name, host.key) } else { host.name.clone() }
}

fn titled(rule: &str) -> String {
    let (cap, side) = (ar::named(ar::capability(rule)), ar::side(rule));
    if side.is_empty() { cap } else { crate::copy::say("access.side", &[("capability", cap.as_str().into()), ("side", side.as_str().into())]) }
}

/// What Meta asked for: whose rule, and to what (None: unknown, the rule left as it is).
#[derive(Debug, PartialEq)]
struct Wanted<'a> {
    host: &'a HostChoice,
    who: Option<AccessRuleWho>,
    names: Vec<&'a str>,
}

/// `text` as "[<host>:] <who>[: names]", its host this machine's where it names none.
fn parse<'a>(text: &'a str, rule: &str, hosts: &'a [HostChoice]) -> Result<Wanted<'a>, String> {
    let head = |t: &'a str| t.split_once(':').map_or((t.trim(), ""), |(a, b)| (a.trim(), b.trim()));
    let is_who = |w: &str| w.eq_ignore_ascii_case("unknown") || WHO.iter().any(|(n, _)| n.eq_ignore_ascii_case(w));
    let text = text.trim();
    let list = || match hosts.iter().map(|h| called(h, hosts)).collect::<Vec<_>>().join(", ") {
        names if names.is_empty() => "none is reached now".to_owned(),
        names => format!("they're {names}"),
    };
    let (host, rest) = if is_who(head(text).0) {
        (hosts.iter().find(|h| h.local()).ok_or_else(|| format!("Name the host: {}.", list()))?, text)
    } else {
        // (a host's name may have a colon of its own)
        let named = |name: &str| {
            let rest = text.get(name.len()..).filter(|_| text[..name.len()].eq_ignore_ascii_case(name))?;
            rest.trim_start().strip_prefix(':').map(str::trim)
        };
        let matched = hosts.iter().filter_map(|h| {
            [&called(h, hosts), &h.name, &h.key].into_iter().filter_map(|n| Some((n.len(), h, named(n)?))).max_by_key(|m| m.0)
        });
        let matched: Vec<_> = matched.collect();
        let longest = matched.iter().map(|m| m.0).max().ok_or_else(|| format!("No host {:?}: {}.", head(text).0, list()))?;
        let mut best = matched.into_iter().filter(|m| m.0 == longest);
        match (best.next(), best.next()) {
            (Some((_, host, rest)), None) => (host, rest),
            _ => return Err(format!("More than one host is called that: {}.", list())),
        }
    };
    let (who, names) = head(rest);
    let bad = || format!("access_{rule} is [<host>:] everybody, nobody, or chosen: <members>.");
    if who.eq_ignore_ascii_case("unknown") {
        return Ok(Wanted { host, who: None, names: vec![] });
    }
    let who = WHO.iter().find(|(n, _)| n.eq_ignore_ascii_case(who)).map(|(_, w)| *w).ok_or_else(bad)?;
    let names: Vec<&str> = names.split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
    if (who == AccessRuleWho::Chosen) == names.is_empty() {
        return Err(bad());
    }
    Ok(Wanted { host, who: Some(who), names })
}

/// The rule wanted, its members by id: one it already lets in before another of the same name; a name still two's is
/// refused.
fn made(who: AccessRuleWho, names: &[&str], old: &AccessRule, state: &State) -> Result<AccessRule, String> {
    if who != AccessRuleWho::Chosen {
        return Ok(AccessRule { who, members: None });
    }
    let had: Vec<(String, String)> =
        old.members.iter().flatten().map(|id| (id.clone(), ar::pill_name(id, &state.members))).collect();
    let mut members: Vec<String> = vec![];
    for name in names {
        let is = |(id, n): &&(String, String)| n.to_lowercase() == name.to_lowercase() || id == name;
        let mut found: Vec<&String> = had.iter().filter(is).map(|(id, _)| id).collect();
        if found.is_empty() {
            found = state.members.iter().filter(is).map(|(id, _)| id).collect();
        }
        found.dedup();
        if found.len() > 1 {
            let ids: Vec<&str> = found.iter().map(|id| id.as_str()).collect();
            return Err(format!("More than one member is called {name:?}: name it by its id, one of {}.", ids.join(", ")));
        }
        let Some(id) = found.pop() else {
            let all: Vec<&str> = state.members.iter().map(|(_, n)| n.as_str()).collect();
            return Err(if all.is_empty() {
                format!("No member {name:?}: there are no others in the mesh.")
            } else {
                format!("No member {name:?}: they're {}.", all.join(", "))
            });
        };
        if !members.contains(id) {
            members.push(id.clone());
        }
    }
    Ok(AccessRule { who, members: Some(members) })
}

/// Whether `new` lets in no one `old` doesn't: a group's hosts are in where the group is.
fn within(new: &AccessRule, old: &AccessRule, groups: &BTreeMap<String, Vec<String>>) -> bool {
    match (new.who, old.who) {
        (AccessRuleWho::Nobody, _) | (_, AccessRuleWho::Everybody) => true,
        (AccessRuleWho::Everybody, _) | (_, AccessRuleWho::Nobody) => false,
        (AccessRuleWho::Chosen, AccessRuleWho::Chosen) => {
            let had: Vec<&String> = old.members.iter().flatten().collect();
            let in_group = |id: &String| {
                had.iter().filter_map(|h| groups.get(h.strip_prefix(ar::GROUP)?)).any(|hosts| hosts.contains(id))
            };
            new.members.iter().flatten().all(|m| had.contains(&m) || in_group(m))
        }
    }
}

/// A host's rule made narrower, as Meta asked: the host, whose row is then shown, its rules as they now are, and that one in words. One that
/// would let more in is refused: only the user widens a rule.
pub async fn narrow(network: &Network, rule: &'static str, value: &str) -> Result<(HostChoice, State, String), String> {
    let hosts = network.read(hosts_here);
    let Wanted { host, who, names } = parse(value, rule, &hosts)?;
    // (another machine that no longer let this one change its rules couldn't be put right from here)
    if ar::capability(rule) == "access" && !host.local() {
        return Err(format!("Who may change {}'s own rules is the user's: show setting:access_{rule} for them to.", host.name));
    }
    let answer = |state: State| {
        let now = format!("{}: {}", called(host, &hosts), said(Some(&state), rule));
        (host.clone(), state, now)
    };
    let state = look(network, host).await.map_err(|e| format!("{}: {e}", host.name))?;
    let (Some(who), Some(old)) = (who, state.rule(rule)) else { return Ok(answer(state)) };
    let new = made(who, &names, old, &state)?;
    if !within(&new, old, &state.groups) {
        return Err(format!("Only the user widens a rule: show setting:access_{rule} for them to."));
    }
    if new == *old {
        return Ok(answer(state));
    }
    let set = host_ask::call::<_, AccessSetReply>(network.client(&host.remote), &ar::set_msg(rule, Some(new))).await;
    Ok(answer(ar::state_from_set(&set.map_err(|e| format!("{}: {e}", host.name))?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(key: &str, name: &str) -> HostChoice {
        HostChoice { key: key.into(), remote: key.into(), name: name.into(), alive: true }
    }

    fn chosen(members: &[&str]) -> AccessRule {
        AccessRule { who: AccessRuleWho::Chosen, members: Some(members.iter().map(|m| m.to_string()).collect()) }
    }

    #[test]
    fn a_rule_is_read_with_its_host_and_members() {
        let hosts = [host("local", "Studio"), host("b", "Den: upstairs")];
        let read = |t| parse(t, "shell", &hosts).map(|w| (w.host.key.clone(), w.who, w.names.join("|")));
        assert_eq!(read("nobody"), Ok(("local".into(), Some(AccessRuleWho::Nobody), String::new())));
        assert_eq!(read("studio: Everybody"), Ok(("local".into(), Some(AccessRuleWho::Everybody), String::new())));
        assert_eq!(read("Den: upstairs: chosen: Attic, Studio"), Ok(("b".into(), Some(AccessRuleWho::Chosen), "Attic|Studio".into())));
        assert_eq!(read("b: unknown"), Ok(("b".into(), None, String::new())));
        assert!(read("Barn: nobody").unwrap_err().contains("they're Studio, Den: upstairs"));
        for bad in ["", "Studio:", "Studio: some", "chosen", "chosen: ,", "nobody: Attic"] {
            assert!(read(bad).is_err(), "{bad}");
        }
        // (the longest name that fits; two of one name told apart by their keys, never the first taken)
        let hosts = [host("local", "Studio"), host("a", "Den"), host("b", "Den: upstairs"), host("c", "Attic"), host("d", "attic")];
        let read = |t| parse(t, "shell", &hosts).map(|w| w.host.key.clone());
        assert_eq!(read("den: upstairs: nobody"), Ok("b".into()));
        assert_eq!(read("Den: nobody"), Ok("a".into()));
        assert!(read("Attic: nobody").unwrap_err().contains("Attic (c), attic (d)"));
        assert_eq!((read("Attic (c): nobody"), read("d: nobody")), (Ok("c".into()), Ok("d".into())));
        assert!(parse("nobody", "shell", &hosts[1..]).unwrap_err().starts_with("Name the host"));
    }

    #[test]
    fn a_member_is_the_one_let_in_or_the_only_one_of_its_name() {
        let state = State {
            members: [("a", "Laptop"), ("b", "laptop"), ("c", "Desk")].map(|(i, n)| (i.to_owned(), n.to_owned())).into(),
            rules: Default::default(),
            hosts: vec![],
            groups: BTreeMap::new(),
            editable: true,
            chat: None,
        };
        let made = |names: &[&str], old| made(AccessRuleWho::Chosen, names, &old, &state).map(|r| r.members.unwrap());
        let everybody = || AccessRule { who: AccessRuleWho::Everybody, members: None };
        assert!(made(&["laptop"], everybody()).unwrap_err().contains("one of a, b"));
        assert_eq!(made(&["b", "desk"], everybody()), Ok(vec!["b".to_owned(), "c".to_owned()]));
        assert_eq!(made(&["Laptop"], chosen(&["b"])), Ok(vec!["b".to_owned()]));
    }

    #[test]
    fn meta_only_narrows() {
        let everybody = AccessRule { who: AccessRuleWho::Everybody, members: None };
        let nobody = AccessRule { who: AccessRuleWho::Nobody, members: None };
        let groups = BTreeMap::from([("home".to_owned(), vec!["a".to_owned(), "b".to_owned()])]);
        let ok = |new: &AccessRule, old: &AccessRule| within(new, old, &groups);
        assert!(ok(&nobody, &everybody) && ok(&chosen(&["a"]), &everybody) && ok(&everybody, &everybody) && ok(&nobody, &nobody));
        assert!(!ok(&everybody, &chosen(&["a"])) && !ok(&chosen(&["a"]), &nobody));
        assert!(ok(&chosen(&["a"]), &chosen(&["a", "c"])) && !ok(&chosen(&["a", "d"]), &chosen(&["a", "c"])));
        // (one of a group let in is no more than the group; the group is more than one of it)
        assert!(ok(&chosen(&["a"]), &chosen(&["group:home"])) && !ok(&chosen(&["group:home"]), &chosen(&["a", "b"])));
        assert!(!ok(&chosen(&["c"]), &chosen(&["group:home"])));
    }
}
