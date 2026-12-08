//! The Hosts filter Settings' pages share (hostfilter.HostsFilter): the hosts reached now, picked as the Git page's
//! branches are (a click picks one alone and closes; Shift, Ctrl or ⌘ adds or takes out, the menu left open; none
//! picked, or every one, is all), the pick kept in settings.json under the page's key ("subscription_hosts",
//! "deps_hosts", "access_hosts"). With nothing kept: the host picked beside New session.

use serde::{Deserialize, Serialize};
use serde_json::Value; // settings.json holds free-form user/theme preference entries.

use crate::{
    copy::say,
    state::{AppState, Settings},
};

/// A host to pick: its key ("local" for this machine's), its name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HostChoice {
    pub key: String,
    /// The Network's key for its connection (this machine's own host process's for "local").
    pub remote: String,
    pub name: String,
}

impl HostChoice {
    pub fn local(&self) -> bool {
        self.key == "local"
    }

    /// Its icon: this machine's, or another's.
    pub fn icon(&self) -> &'static str {
        if self.local() {
            "computer-symbolic"
        } else {
            "network-server-symbolic"
        }
    }
}

/// This machine's name, as every host is written (sessionlist.THIS_MACHINE).
pub fn this_machine() -> String {
    say("senders.local", &[])
}

/// The hosts there are to pick: this machine's first, then each other one reached now (phones left out).
pub fn hosts_here(app: &AppState) -> Vec<HostChoice> {
    let mut out = vec![];
    if let Some(here) = app.hosts.remotes.values().find(|r| r.mine()) {
        out.push(HostChoice {
            key: "local".into(),
            remote: here.key.clone(),
            name: this_machine(),
        });
    }
    for remote in app.hosts.remotes.values() {
        if remote.alive() && !remote.mine() && !remote.phone() {
            out.push(HostChoice {
                key: remote.key.clone(),
                remote: remote.key.clone(),
                name: remote.label().unwrap_or(&remote.key).to_owned(),
            });
        }
    }
    out
}

/// What's picked: every host, or these keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    All,
    Keys(Vec<String>),
}

/// On-disk encoding of a host filter pick in settings.json: `"all"` or a list of host keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum StoredPick {
    Word(String),
    Keys(Vec<String>),
}

impl Picked {
    pub fn has(&self, key: &str) -> bool {
        match self {
            Picked::All => true,
            Picked::Keys(keys) => keys.iter().any(|k| k == key),
        }
    }

    /// Encode this pick for `settings.json` (`"all"` or a JSON array of host keys).
    pub fn to_setting(&self) -> Value {
        let stored = match self {
            Picked::All => StoredPick::Word("all".into()),
            Picked::Keys(keys) => StoredPick::Keys(keys.clone()),
        };
        serde_json::to_value(stored).unwrap_or(Value::Null)
    }
}

/// The filter's key for the host picked beside New session (new_host): "local" where it's this machine (here) or
/// none's picked.
pub fn default_key(new_host: Option<&str>, here: Option<&str>) -> String {
    match new_host {
        Some(key) if Some(key) != here => key.to_owned(),
        _ => "local".into(),
    }
}

/// The pick kept under setting (None kept: default_key alone, or every host with every_first).
pub fn picked(settings: &Settings, setting: &str, default_key: &str, every_first: bool) -> Picked {
    match settings
        .0
        .get(setting)
        .and_then(|v| serde_json::from_value::<StoredPick>(v.clone()).ok())
    {
        Some(StoredPick::Word(s)) if s == "all" => Picked::All,
        Some(StoredPick::Keys(keys)) if keys.is_empty() => Picked::All,
        Some(StoredPick::Keys(keys)) => Picked::Keys(keys),
        _ if every_first => Picked::All,
        _ => Picked::Keys(vec![default_key.to_owned()]),
    }
}

/// The hosts shown under the pick, in hosts' order.
pub fn shown(hosts: &[HostChoice], picked: &Picked) -> Vec<HostChoice> {
    hosts
        .iter()
        .filter(|h| picked.has(&h.key))
        .cloned()
        .collect()
}

/// A click on key (additive: with Shift, Ctrl or ⌘): the resulting pick.
pub fn click_pick(hosts: &[HostChoice], picked: &Picked, key: &str, additive: bool) -> Picked {
    if !additive {
        return Picked::Keys(vec![key.to_owned()]);
    }
    let mut now: Vec<String> = match picked {
        Picked::All => vec![],
        Picked::Keys(keys) => keys.clone(),
    };
    if let Some(at) = now.iter().position(|k| k == key) {
        now.remove(at);
    } else {
        now.push(key.to_owned());
    }
    let every = hosts.iter().all(|h| now.contains(&h.key));
    if now.is_empty() || every {
        Picked::All
    } else {
        Picked::Keys(
            hosts
                .iter()
                .filter(|h| now.contains(&h.key))
                .map(|h| h.key.clone())
                .collect(),
        )
    }
}

/// A click on key (additive: with Shift, Ctrl or ⌘): what to keep under the setting.
pub fn click(hosts: &[HostChoice], picked: &Picked, key: &str, additive: bool) -> Value {
    click_pick(hosts, picked, key, additive).to_setting()
}

/// The button's label: "All hosts", or the names picked.
pub fn label(hosts: &[HostChoice], picked: &Picked) -> String {
    match picked {
        Picked::All => say("subscriptions.all_hosts", &[]),
        Picked::Keys(keys) => {
            let names: Vec<String> = keys
                .iter()
                .map(|k| {
                    hosts
                        .iter()
                        .find(|h| &h.key == k)
                        .map_or_else(|| k.clone(), |h| h.name.clone())
                })
                .collect();
            if names.is_empty() {
                say("subscriptions.all_hosts", &[])
            } else {
                names.join(", ")
            }
        }
    }
}

/// The menu's order: the picked first, then the rest; and where the rule between them goes (its index), if any.
pub fn menu_order(hosts: &[HostChoice], picked: &Picked) -> (Vec<HostChoice>, Option<usize>) {
    let (first, rest): (Vec<_>, Vec<_>) = hosts
        .iter()
        .cloned()
        .partition(|h| matches!(picked, Picked::Keys(_)) && picked.has(&h.key));
    let rule = (!first.is_empty() && !rest.is_empty()).then_some(first.len());
    (first.into_iter().chain(rest).collect(), rule)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts() -> Vec<HostChoice> {
        ["local", "a", "b"]
            .into_iter()
            .map(|k| HostChoice {
                key: k.into(),
                remote: k.into(),
                name: k.to_uppercase(),
            })
            .collect()
    }

    #[test]
    fn clicks_pick_as_branches_do() {
        let hosts = hosts();
        let one = Picked::Keys(vec!["local".into()]);
        assert_eq!(click_pick(&hosts, &one, "a", false), Picked::Keys(vec!["a".into()]));
        assert_eq!(
            click_pick(&hosts, &one, "a", true),
            Picked::Keys(vec!["local".into(), "a".into()])
        );
        assert_eq!(click_pick(&hosts, &one, "local", true), Picked::All);
        let two = Picked::Keys(vec!["local".into(), "a".into()]);
        assert_eq!(click_pick(&hosts, &two, "b", true), Picked::All);
        assert_eq!(menu_order(&hosts, &two).1, Some(2));
    }
}
