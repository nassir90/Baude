//! Meta's say in who may do what on each host: it reads every host's levels, takes one away or lowers it, and shows
//! the host's Access page for the user to give more.

use std::time::Duration;

use baude_wire::types::{AccessReply, AccessSetReply};

use crate::{
    access::{self, Level, Row, State, Wanted},
    host_ask,
    host_filter::{HostChoice, hosts_here},
    network::Network,
    operators::Roster,
    rt,
};

/// How long a host's levels are waited for: one that doesn't answer reads as unknown.
const LOOK: Duration = Duration::from_secs(5);

/// The setting Meta knows this by, and shows the page with (show setting:access).
pub const SETTING: &str = "access";

async fn look(network: &Network, host: &HostChoice) -> Result<State, String> {
    match rt::timeout(LOOK, host_ask::call::<_, AccessReply>(network.client(&host.remote), &access::read_msg(None, false))).await {
        Ok(reply) => reply.map(State::from),
        Err(_) => Err(crate::copy::say("host_status.no_answer", &[])),
    }
}

/// Everyone on a host with a level: "Ada owner, Sam baude_write, every operator none".
fn everyone(state: &State, roster: &Roster) -> Vec<Row> {
    state.operators(roster).into_iter().chain(state.machines().into_iter().filter(|r| r.set)).collect()
}

fn said(state: &State, roster: &Roster) -> String {
    let word = |r: &Row| if r.owner { "owner" } else { r.level.key() };
    everyone(state, roster).iter().map(|r| format!("{} {}", r.name, word(r))).collect::<Vec<_>>().join(", ")
}

/// The setting's row in Meta's index: every host reached, all asked at once.
pub async fn rows(network: &Network) -> Vec<String> {
    let (hosts, roster) = network.read(|app| (hosts_here(app), Roster::read(app)));
    let states = futures_util::future::join_all(hosts.iter().map(|h| look(network, h))).await;
    let now: Vec<String> = hosts
        .iter()
        .zip(&states)
        .map(|(h, s)| format!("{}: {}", called(h, &hosts), s.as_ref().map_or_else(|_| "unknown".to_owned(), |s| said(s, &roster))))
        .collect();
    let now = if now.is_empty() { "unknown".to_owned() } else { now.join("; ") };
    let levels = Level::ALL.map(|l| format!("{} ({})", l.key(), l.means())).join(", ");
    vec![format!(
        "{SETTING} = {now} · who may do what on each host, set as [<host>:] <who> <level>; the levels, each with all of \
         those before it: {levels}. You may lower a level, which you can't undo: only the user raises one, on its page \
         (show setting:{SETTING})"
    )]
}

/// A host's name as Meta reads and writes it: with its key where another has the same one.
fn called(host: &HostChoice, hosts: &[HostChoice]) -> String {
    let same = hosts.iter().filter(|h| h.name.eq_ignore_ascii_case(&host.name)).count() > 1;
    if same { format!("{} ({})", host.name, host.key) } else { host.name.clone() }
}

/// `text` as "[<host>:] <who> <level>", its host this machine's where it names none.
fn parse<'a>(text: &'a str, hosts: &'a [HostChoice]) -> Result<(&'a HostChoice, &'a str, Level), String> {
    let list = || match hosts.iter().map(|h| called(h, hosts)).collect::<Vec<_>>().join(", ") {
        names if names.is_empty() => "none is reached now".to_owned(),
        names => format!("they're {names}"),
    };
    let text = text.trim();
    // (a host's name may have a colon of its own: the longest that's one)
    let named = |name: &str| {
        let rest = text.get(name.len()..).filter(|_| text[..name.len()].eq_ignore_ascii_case(name))?;
        rest.trim_start().strip_prefix(':').map(str::trim)
    };
    let matched: Vec<_> = hosts
        .iter()
        .filter_map(|h| [&called(h, hosts), &h.name, &h.key].into_iter().filter_map(|n| Some((n.len(), h, named(n)?))).max_by_key(|m| m.0))
        .collect();
    let (host, rest) = match matched.iter().map(|m| m.0).max() {
        Some(longest) => {
            let mut best = matched.into_iter().filter(|m| m.0 == longest);
            match (best.next(), best.next()) {
                (Some((_, host, rest)), None) => (host, rest),
                _ => return Err(format!("More than one host is called that: {}.", list())),
            }
        }
        None if text.contains(':') => return Err(format!("No host {:?}: {}.", text.split(':').next().unwrap_or("").trim(), list())),
        None => (hosts.iter().find(|h| h.local()).ok_or_else(|| format!("Name the host: {}.", list()))?, text),
    };
    let bad = || format!("{SETTING} is [<host>:] <who> <level>, the level one of {}.", Level::ALL.map(Level::key).join(", "));
    let (who, level) = rest.rsplit_once(char::is_whitespace).ok_or_else(bad)?;
    Ok((host, who.trim(), Level::of(&level.to_lowercase()).ok_or_else(bad)?))
}

/// The one Meta names, by name or as the wire has them.
fn found<'a>(rows: &'a [Row], name: &str) -> Result<&'a Row, String> {
    let mut is = rows.iter().filter(|r| r.name.to_lowercase() == name.to_lowercase() || r.who.key() == name);
    match (is.next(), is.next()) {
        (Some(row), None) => Ok(row),
        (Some(_), Some(_)) => {
            Err(format!("More than one is called {name:?}: name it as one of {}.", rows.iter().map(|r| r.who.key()).collect::<Vec<_>>().join(", ")))
        }
        _ => Err(format!("Nobody {name:?} has a level there: they're {}.", rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

/// Whether Meta may make this change: somebody's level lowered. Raising one is the user's.
fn lowers(row: &Row, level: Level) -> Result<(), String> {
    if row.owner {
        return Err(format!("{} owns the host: their level can't be changed.", row.name));
    }
    if level > row.level {
        return Err(format!("Only the user raises a level: show setting:{SETTING} for them to."));
    }
    Ok(())
}

/// Somebody's level on a host lowered, as Meta asked: the host, and its levels as they now are, in words.
pub async fn lower(network: &Network, value: &str) -> Result<(HostChoice, String), String> {
    let (hosts, roster) = network.read(|app| (hosts_here(app), Roster::read(app)));
    let (host, who, level) = parse(value, &hosts)?;
    let failed = |e: String| format!("{}: {e}", host.name);
    let mut state = look(network, host).await.map_err(failed)?;
    let rows = everyone(&state, &roster);
    let row = found(&rows, who)?;
    lowers(row, level)?;
    if level != row.level {
        let wanted = Wanted::Level { who: row.who.clone(), level: Some(level) };
        state.took(host_ask::call::<_, AccessSetReply>(network.client(&host.remote), &wanted.set_msg()).await.map_err(failed)?);
    }
    Ok((host.clone(), format!("{}: {}", called(host, &hosts), said(&state, &roster))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::Who;

    fn host(key: &str, name: &str) -> HostChoice {
        HostChoice { key: key.into(), remote: key.into(), name: name.into(), alive: true }
    }

    fn row(who: Who, name: &str, level: Level, owner: bool) -> Row {
        Row { who, person: None, name: name.into(), level, owner, set: true }
    }

    #[test]
    fn given_what_meta_wrote_when_read_then_its_host_person_and_level_are_told_apart() {
        let hosts = [host("local", "studio"), host("b", "Den: upstairs"), host("c", "attic"), host("d", "Attic")];
        let read = |text| parse(text, &hosts).map(|(h, who, level)| (h.key.clone(), who.to_owned(), level));
        assert_eq!(read("Sam baude_read"), Ok(("local".into(), "Sam".into(), Level::BaudeRead)));
        assert_eq!(read("den: upstairs: Sam Okoro none"), Ok(("b".into(), "Sam Okoro".into(), Level::None)));
        assert_eq!(read("attic (d): Sam host_read"), Ok(("d".into(), "Sam".into(), Level::HostRead)));
        assert!(read("attic: Sam none").unwrap_err().starts_with("More than one host"));
        assert!(read("cellar: Sam none").unwrap_err().starts_with("No host \"cellar\""));
        assert!(read("Sam everything").unwrap_err().contains("baude_write"));
    }

    #[test]
    fn given_somebodys_level_when_meta_changes_it_then_only_lower_is_allowed() {
        let rows = [
            row(Who::Operator("ada".into()), "Ada", Level::HostWrite, true),
            row(Who::Operator("sam".into()), "Sam", Level::HostRead, false),
            row(Who::Operator("sam2".into()), "Sam", Level::None, false),
        ];
        let sam = found(&rows, "operator:sam").unwrap();
        assert!(lowers(sam, Level::BaudeRead).is_ok() && lowers(sam, Level::HostRead).is_ok());
        assert!(lowers(sam, Level::BaudeWrite).unwrap_err().contains("show setting:access"));
        assert!(lowers(&rows[0], Level::None).is_err());
        assert!(found(&rows, "sam").unwrap_err().starts_with("More than one"));
        assert!(found(&rows, "Zed").unwrap_err().starts_with("Nobody"));
    }
}
