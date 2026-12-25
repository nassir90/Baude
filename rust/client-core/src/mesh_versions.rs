//! ☰ → Mesh (mesh_machines, version_standing): each machine in the mesh and each host known
//! here, what code its daemon and the apps connected to it run against the newest in the mesh, Update on one
//! that's behind and Update All; ⋮ Rename… (an alias here) and Remove…. Looked at again every 2 seconds.

use std::collections::BTreeSet;

use baude_wire::types::{
    Head, Info, Member, UpdateNow, UpdateNowOp, Updating,
};

use crate::{
    access::Level,
    copy::say,
    operators::{self, Person, Roster},
    state::AppState,
};

pub const LOOK_S: u64 = 2;

/// A daemon's or app's code: its commit, when made, how many commits behind the mesh's newest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Code {
    pub commit: Option<String>,
    pub made: Option<f64>,
    pub behind: Option<i64>,
}

fn code_from_parts(
    commit: Option<String>,
    made: Option<i64>,
    behind: Option<i64>,
) -> Code {
    Code {
        commit,
        made: made.map(|m| m as f64),
        behind,
    }
}

fn code_of_info(info: &Info) -> Code {
    code_from_parts(
        info.commit.clone().flatten(),
        info.made
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(baude_wire::Integer::as_i64),
        info.behind
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(baude_wire::Integer::as_i64),
    )
}

fn code_of_head(head: &Head) -> Code {
    code_from_parts(
        head.commit.clone().flatten(),
        head.made
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(baude_wire::Integer::as_i64),
        head.behind
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(baude_wire::Integer::as_i64),
    )
}

fn code_of_member(member: &Member) -> Code {
    code_from_parts(
        member.commit.clone().flatten(),
        member
            .made
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(baude_wire::Integer::as_i64),
        member
            .behind
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(baude_wire::Integer::as_i64),
    )
}

static SCENE_BEHIND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The mesh-behind scene: every machine reached said to be behind (a sandbox host has no checkout to be behind).
pub fn scene_behind() {
    SCENE_BEHIND.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// A machine on the dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Machine {
    pub id: String,
    pub name: String,
    /// Its Remote's key here, for Update, Rename and Remove; None for this machine.
    pub key: Option<String>,
    /// The Remote to ask its Update of (this machine's own host's key too); None while it's down or a phone.
    pub ask: Option<String>,
    pub phone: bool,
    pub daemon: Code,
    pub apps: Vec<(String, Code)>,
    /// What's said of one not reached now (greyed), else None.
    pub down: Option<String>,
    /// Where its daemon's restart stands (restart_status.rs), dim under its rows.
    pub restart: Vec<String>,
    /// The operator it acts for.
    pub operator: Option<String>,
    /// It has no operator, and I'm one: This Is Mine is offered on it.
    pub claimable: bool,
    /// It's mine, as far as anyone's said: Update All's.
    pub mine: bool,
    /// What I may do on it (None: it hasn't said, or isn't reached).
    pub level: Option<Level>,
}

impl Machine {
    pub fn behind(&self) -> bool {
        std::iter::once(&self.daemon)
            .chain(self.apps.iter().map(|(_, c)| c))
            .any(|c| c.behind.is_some_and(|b| b > 0))
    }

    /// Update shows on it: behind, and reachable to ask.
    pub fn can_update(&self) -> bool {
        self.behind() && self.can_restart()
    }

    /// Restart… shows on it: a host process that's reached, on a machine I may do anything on.
    pub fn can_restart(&self) -> bool {
        self.ask.is_some() && self.level.is_none_or(|l| l == Level::HostWrite)
    }

    /// Its rows: (title, code).
    pub fn rows(&self) -> Vec<(String, Code)> {
        if self.down.is_some() {
            return vec![];
        }
        if self.phone {
            return vec![(say("mesh_versions.android", &[]), self.daemon.clone())];
        }
        let mut out = vec![(say("host_menu.daemon", &[]), self.daemon.clone())];
        for (client, c) in &self.apps {
            let known = match client.as_str() {
                "baude" => Some("baude"),
                "record" => Some("record"),
                "emission" => Some("emission"),
                "baude-android" => Some("android"),
                _ => None,
            };
            let title = known.map_or_else(
                || client.clone(),
                |k| say(&format!("mesh_versions.{k}"), &[]),
            );
            out.push((title, c.clone()));
        }
        out
    }
}

/// The newest code in the mesh: (commit, when made).
pub type Newest = Option<(String, Option<f64>)>;

struct PeerView<'a> {
    id: String,
    name: Option<&'a str>,
    phone: bool,
    daemon: Code,
    heads: Option<&'a [Head]>,
    operator: Option<&'a str>,
}

/// The machines (mesh_machines): the mesh as this machine's host has it (or the first reached host that has one),
/// that one first; then each host known here it doesn't list, by name; then those the mesh reached lately. None
/// with none known.
pub fn machines(app: &AppState) -> Option<(Newest, Vec<Machine>)> {
    let removed = &app.hosts.removed;
    let remotes: Vec<_> = app.hosts.remotes.values().collect();
    let reached: Vec<_> = remotes
        .iter()
        .filter(|r| r.alive() && r.info.as_ref().is_some_and(|i| i.mesh.is_some()))
        .collect();
    let source = reached
        .iter()
        .find(|r| r.mine())
        .or_else(|| reached.first())
        .copied();
    let id_of = |r: &crate::hosts::Remote| {
        r.info
            .as_ref()
            .map(|i| i.id.clone())
            .unwrap_or_else(|| r.key.clone())
    };
    let mut out: Vec<Machine> = vec![];
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let label = |r: &crate::hosts::Remote| r.label().unwrap_or(&r.key).to_owned();
    let add = |peer: PeerView<'_>,
               r: Option<&crate::hosts::Remote>,
               down: Option<String>,
               out: &mut Vec<Machine>,
               seen: &mut BTreeSet<String>| {
        seen.insert(peer.id.clone());
        if let Some(r) = r {
            seen.insert(r.key.clone());
        }
        let here = r.is_some_and(|r| r.mine());
        let name = r.map(label).unwrap_or_else(|| {
            peer.name
                .map(str::to_owned)
                .unwrap_or_else(|| peer.id.chars().take(8).collect())
        });
        let down = match r {
            Some(r) if r.deactivated => {
                Some(say("hosts.deactivated", &[("host", name.clone().into())]))
            }
            _ => down,
        };
        let phone = peer.phone || r.is_some_and(|r| r.phone());
        let apps = peer
            .heads
            .into_iter()
            .flatten()
            .map(|h| (h.client.clone(), code_of_head(h)))
            .collect();
        let restart = r
            .filter(|_| down.is_none() && !phone)
            .map(|r| crate::restart_status::mesh_lines(app, &r.key, &name))
            .unwrap_or_default();
        out.push(Machine {
            id: peer.id,
            name,
            key: r.filter(|_| !here).map(|r| r.key.clone()),
            ask: if phone || down.is_some() {
                None
            } else {
                r.map(|r| r.key.clone())
            },
            phone,
            daemon: peer.daemon,
            apps,
            down,
            restart,
            claimable: peer.operator.is_none() && operators::me(app).is_some() && r.is_some_and(|r| r.alive()) && !phone,
            mine: operators::mine(app, peer.operator),
            operator: peer.operator.map(str::to_owned),
            level: r.filter(|r| r.alive()).and_then(|r| r.level),
        });
    };
    let down_of = |r: Option<&crate::hosts::Remote>, listed: bool| -> Option<String> {
        let r = r?;
        if r.alive() {
            return None;
        }
        let connecting = r.link == crate::state::LinkState::Connecting;
        if connecting && listed {
            return None;
        }
        Some(say(
            if connecting {
                "hosts.looking"
            } else {
                "hosts.down"
            },
            &[("host", label(r).into())],
        ))
    };
    let by_id = |hid: &str| remotes.iter().find(|r| id_of(r) == hid).copied();
    let mesh = source.and_then(|s| s.info.as_ref()?.mesh.as_ref());
    if let Some(source) = source
        && let Some(source_info) = source.info.as_ref()
    {
        if !seen.contains(&source_info.id) && !removed.contains(&source_info.id) {
            let r = by_id(&source_info.id);
            let down = down_of(r, true);
            add(
                PeerView {
                    id: source_info.id.clone(),
                    name: source_info.name.as_deref(),
                    phone: source_info.phone == Some(true),
                    daemon: code_of_info(source_info),
                    heads: source_info.heads.as_deref(),
                    operator: source_info.operator.as_ref().and_then(Option::as_deref),
                },
                r,
                down,
                &mut out,
                &mut seen,
            );
        }
        for member in mesh.into_iter().flat_map(|m| m.members.iter().flatten()) {
            if seen.contains(&member.id) || removed.contains(&member.id) {
                continue;
            }
            let r = by_id(&member.id);
            let down = down_of(r, true);
            add(
                PeerView {
                    id: member.id.clone(),
                    name: member.name.as_deref(),
                    phone: member.dial == Some(false),
                    daemon: code_of_member(member),
                    heads: member.heads.as_deref(),
                    operator: member.operator.as_ref().and_then(Option::as_deref),
                },
                r,
                down,
                &mut out,
                &mut seen,
            );
        }
    }
    let mut sorted = remotes.clone();
    sorted.sort_by_key(|r| label(r).to_lowercase());
    for r in sorted {
        let hid = id_of(r);
        if seen.contains(&hid) || seen.contains(&r.key) {
            continue;
        }
        let down = down_of(Some(r), false);
        let peer = match r.info.as_ref() {
            Some(info) => PeerView {
                id: hid,
                name: info.name.as_deref(),
                phone: info.phone == Some(true),
                daemon: code_of_info(info),
                heads: info.heads.as_deref(),
                operator: info.operator.as_ref().and_then(Option::as_deref),
            },
            None => PeerView {
                id: hid,
                name: None,
                phone: false,
                daemon: Code::default(),
                heads: None,
                operator: None,
            },
        };
        add(peer, Some(r), down, &mut out, &mut seen);
    }
    for gone in mesh.into_iter().flat_map(|m| m.gone.iter().flatten()) {
        let Some(id) = gone.id.as_deref() else {
            continue;
        };
        if seen.contains(id) || removed.contains(id) {
            continue;
        }
        let name = gone
            .name
            .clone()
            .unwrap_or_else(|| id.chars().take(8).collect());
        let down = Some(say("hosts.down", &[("host", name.into())]));
        add(
            PeerView {
                id: id.to_owned(),
                name: gone.name.as_deref(),
                phone: false,
                daemon: Code::default(),
                heads: None,
                operator: None,
            },
            None,
            down,
            &mut out,
            &mut seen,
        );
    }
    if out.is_empty() {
        return None;
    }
    // (the mesh-behind scene's: each machine reached three commits behind, so its Update and Update All show)
    if SCENE_BEHIND.load(std::sync::atomic::Ordering::Relaxed) {
        for m in out.iter_mut().filter(|m| m.down.is_none() && !m.phone) {
            m.daemon.commit = Some("0a1b2c3d4e5f60718293a4b5c6d7e8f901234567".to_owned());
            m.daemon.behind = Some(3);
        }
    }
    let newest = mesh
        .and_then(|m| m.newest.as_ref().and_then(Option::as_deref))
        .map(|commit| {
        let made = out
            .iter()
            .filter(|m| m.down.is_none())
            .flat_map(|m| std::iter::once(&m.daemon).chain(m.apps.iter().map(|(_, c)| c)))
            .find(|c| c.commit.as_deref() == Some(commit) && c.made.is_some())
            .and_then(|c| c.made);
        (commit.to_owned(), made)
    });
    Some((newest, out))
}

/// The machines under whose they are: mine first, then each other operator's, then those with none. None in the first
/// place of each: no operator.
pub fn grouped(app: &AppState, machines: Vec<Machine>) -> Vec<(Option<Person>, Vec<Machine>)> {
    operators::grouped(&Roster::read(app), machines, |m| m.operator.clone())
}

/// Where a code stands against the newest: (kind, what's said): "newest" (dim), "behind"/"older" (warning),
/// "unknown" (no commit), "" (nothing to say).
pub fn standing(c: &Code, newest: &Newest) -> (&'static str, String) {
    let Some(commit) = &c.commit else {
        return ("unknown", String::new());
    };
    let Some((newest, made)) = newest else {
        return ("", String::new());
    };
    if commit == newest {
        return ("newest", say("mesh_versions.newest", &[]));
    }
    if let Some(behind) = c.behind.filter(|b| *b > 0) {
        return (
            "behind",
            say("mesh_versions.behind", &[("n", behind.into())]),
        );
    }
    if let (Some(at), Some(newest_at)) = (c.made, made)
        && at < *newest_at
    {
        return ("older", say("mesh_versions.older", &[]));
    }
    ("", String::new())
}

pub fn update_msg() -> UpdateNow {
    UpdateNow {
        op: UpdateNowOp::Value,
        req: None,
        trace: None,
    }
}

/// What Update's answer says (a toast), and whether its restart waits (its dialog then says for what).
pub fn update_said(reply: &Result<Updating, String>, host: &str) -> (String, bool) {
    match reply {
        Ok(updating) => (
            say("mesh_versions.updating", &[("host", host.into())]),
            updating.restart.clone().flatten().is_some(),
        ),
        Err(why) => (
            say("mesh_versions.update_failed", &[("host", host.into()), ("why", why.as_str().into())]),
            false,
        ),
    }
}
