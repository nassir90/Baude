//! The Hosts filter Settings' pages share: the hosts reached now, picked as the Git page's
//! branches are (a click picks one alone and closes; Shift, Ctrl or ⌘ adds or takes out, the menu left open; none
//! picked, or every one, is all), the pick kept in settings.json under the page's key ("subscription_hosts",
//! "deps_hosts", "access_hosts"). With nothing kept: the host picked beside New session.

use serde::{Deserialize, Serialize};

use crate::{
    access::Level,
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
    /// Reached now (this machine's own host process asleep is still listed, and isn't).
    pub alive: bool,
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

/// This machine's name, as every host is written.
pub fn this_machine() -> String {
    say("senders.local", &[])
}

/// Which hosts a list holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listed {
    /// Those to do something on: this machine's, and each other one reached now.
    Reached,
    /// The reached where I may start chats (New session's).
    MayStart,
    /// The reached where I may run anything (a terminal's).
    MayRun,
    /// Those whose chats the sidebar lists: the reached, and one out of reach that still has chats listed (marked
    /// not alive), so its rows can be filtered.
    WithChats,
}

/// The one list of hosts every picker and filter shows (New session's, a Terminal's, the sidebar's Hosts filter,
/// the Settings pages' filters, the Browser's): this machine's first, then the others by name; phones (no host
/// process to pick) and hosts gone (out of reach, nothing of theirs listed) left out.
pub fn host_list(app: &AppState, listed: Listed) -> Vec<HostChoice> {
    let mut out = every_host(app, listed);
    let needs = match listed {
        Listed::MayStart => Level::BaudeWrite,
        Listed::MayRun => Level::HostWrite,
        Listed::Reached | Listed::WithChats => return out,
    };
    out.retain(|h| crate::access::has(app, &h.remote, needs));
    out
}

fn every_host(app: &AppState, listed: Listed) -> Vec<HostChoice> {
    let mut out = vec![];
    if let Some(here) = app.hosts.remotes.values().find(|r| r.mine()) {
        out.push(HostChoice {
            key: "local".into(),
            remote: here.key.clone(),
            name: this_machine(),
            alive: here.alive(),
        });
    }
    let mut others: Vec<HostChoice> = app
        .hosts
        .remotes
        .values()
        .filter(|r| !r.mine() && !r.phone())
        .filter(|r| r.alive() || listed == Listed::WithChats && !r.chats.is_empty())
        .map(|r| HostChoice {
            key: r.key.clone(),
            remote: r.key.clone(),
            name: r.label().unwrap_or(&r.key).to_owned(),
            alive: r.alive(),
        })
        .collect();
    others.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.key.cmp(&b.key)));
    out.extend(others);
    out
}

/// The hosts there are to pick (host_list's Reached).
pub fn hosts_here(app: &AppState) -> Vec<HostChoice> {
    host_list(app, Listed::Reached)
}

/// The host pages whose filter settings.json keeps: Subscriptions', Dependencies' and Access's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostsKey {
    Subscriptions,
    Deps,
    Access,
}

impl HostsKey {
    pub fn get(self, settings: &Settings) -> Option<&HostsPick> {
        match self {
            Self::Subscriptions => settings.subscription_hosts.as_ref(),
            Self::Deps => settings.deps_hosts.as_ref(),
            Self::Access => settings.access_hosts.as_ref(),
        }
    }

    /// Keeps pick under this page's key.
    pub fn set(self, settings: &mut Settings, pick: HostsPick) {
        let slot = match self {
            Self::Subscriptions => &mut settings.subscription_hosts,
            Self::Deps => &mut settings.deps_hosts,
            Self::Access => &mut settings.access_hosts,
        };
        *slot = Some(pick);
    }
}

/// What's picked: every host, or these keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    All,
    Keys(Vec<String>),
}

/// A host filter's pick as settings.json keeps it: `"all"` or a list of host keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HostsPick {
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

    /// This pick as settings.json keeps it.
    pub fn to_setting(&self) -> HostsPick {
        match self {
            Picked::All => HostsPick::Word("all".into()),
            Picked::Keys(keys) => HostsPick::Keys(keys.clone()),
        }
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

/// The host picked beside New session (new_host) among hosts: it, else this machine's (the first), else this
/// machine's with no connection yet.
pub fn chosen(hosts: &[HostChoice], new_host: Option<&str>, here: Option<&str>) -> HostChoice {
    let key = default_key(new_host, here);
    hosts
        .iter()
        .find(|h| h.key == key)
        .or(hosts.first())
        .cloned()
        .unwrap_or_else(|| HostChoice {
            key: "local".into(),
            remote: here.unwrap_or_default().to_owned(),
            name: this_machine(),
            alive: false,
        })
}

/// The pick kept under setting (None kept: default_key alone, or every host with every_first).
pub fn picked(settings: &Settings, setting: HostsKey, default_key: &str, every_first: bool) -> Picked {
    match setting.get(settings) {
        Some(HostsPick::Word(s)) if s == "all" => Picked::All,
        Some(HostsPick::Keys(keys)) if keys.is_empty() => Picked::All,
        Some(HostsPick::Keys(keys)) => Picked::Keys(keys.clone()),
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
pub fn click(hosts: &[HostChoice], picked: &Picked, key: &str, additive: bool) -> HostsPick {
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
                alive: true,
            })
            .collect()
    }

    #[test]
    fn settings_pages_restore_independent_host_filters() {
        let hosts = hosts();
        let mut settings = Settings::default();
        for (page, key) in [(HostsKey::Access, "a"), (HostsKey::Deps, "b"), (HostsKey::Subscriptions, "local")] {
            page.set(&mut settings, click(&hosts, &Picked::All, key, false));
        }
        let access = picked(&settings, HostsKey::Access, "local", false);
        HostsKey::Access.set(&mut settings, click(&hosts, &access, "b", true));
        let saved: Settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        let visible = |page| shown(&hosts, &picked(&saved, page, "local", false));
        assert_eq!(visible(HostsKey::Access), hosts[1..]);
        assert_eq!(visible(HostsKey::Deps), hosts[2..]);
        assert_eq!(visible(HostsKey::Subscriptions), hosts[..1]);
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

    fn remote(key: &str, alias: &str, via: crate::wire::types::WhereVia, alive: bool, chats: usize) -> crate::hosts::Remote {
        let address = crate::wire::types::Where { via, ..Default::default() };
        let mut r = crate::hosts::Remote::new(0, key.into(), address, crate::hosts::FoundBy::Local);
        r.alias = Some(alias.into());
        if alive {
            r.state.link = crate::state::LinkState::Connected;
        }
        r.chats = (0..chats)
            .map(|i| crate::wire::types::Session { id: format!("c{i}"), ..Default::default() })
            .collect();
        r
    }

    /// One list for every picker: this machine first, then by name; gone hosts out, and those out of reach with
    /// chats only where the sidebar's filter asks for them.
    #[test]
    fn the_one_host_list() {
        use crate::wire::types::WhereVia::{Local, Mesh, Ssh};
        let mut app = AppState::default();
        for r in [
            remote("z", "zeta", Ssh, true, 0),
            remote("here", "Mac", Local, false, 0),
            remote("a", "Alpha", Mesh, true, 0),
            remote("ghost", "Ghost", Mesh, false, 0),
            remote("old", "beta", Ssh, false, 2),
        ] {
            app.hosts.remotes.insert(r.key.clone(), r);
        }
        let names = |listed| host_list(&app, listed).into_iter().map(|h| h.name).collect::<Vec<_>>();
        let here = this_machine();
        assert_eq!(names(Listed::Reached), [here.as_str(), "Alpha", "zeta"]);
        assert_eq!(names(Listed::WithChats), [here.as_str(), "Alpha", "beta", "zeta"]);
        let reached = hosts_here(&app);
        assert_eq!(reached[0].key, "local");
        assert_eq!(reached[0].remote, "here");
        assert_eq!(chosen(&reached, Some("a"), Some("here")).name, "Alpha");
        assert_eq!(chosen(&reached, Some("here"), Some("here")).key, "local");
        assert_eq!(chosen(&reached, Some("ghost"), Some("here")).key, "local");
    }
}
