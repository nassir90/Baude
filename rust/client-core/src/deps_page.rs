//! Settings → Dependencies as both desktop frontends draw it (depsview.Page, decidersview.Group): for each host
//! picked, what its features and its machine's apps need and whether it's there, a group for each thing that needs
//! them, as its deps op says them; then the first host's Deciders. Asked again each time the page is shown.

use baude_wire::types::{
    Decider, Deciders, DecidersOp, DecidersReply, DecidersWhat, Dep, DepWhere, Deps, DepsOp,
    DepsReply,
};

use crate::copy::{has, say};

/// How long an answer counts as current: a page shown again after it asks again.
pub const ASKED_S: u64 = 2;

pub fn deps_msg() -> Deps {
    Deps {
        op: DepsOp::Value,
        req: None,
        trace: None,
    }
}

/// A dependency's row: its name, then what's said of it while it's there (Installed, Signed in, Running…), or the
/// command that installs or readies it (with Copy), else its install page.
#[derive(Clone, Debug, PartialEq)]
pub enum DepEnd {
    Said(String),
    Fix(String),
    Link(String),
    Nothing,
}

pub fn dep_end(dep: &Dep) -> DepEnd {
    let ready = dep.ready.as_ref().and_then(Option::as_deref);
    if dep.present {
        return DepEnd::Said(
            ready
                .map(str::to_owned)
                .unwrap_or_else(|| say("deps.installed", &[])),
        );
    }
    if let Some(fix) = dep
        .fix
        .as_ref()
        .and_then(Option::as_deref)
        .filter(|f| !f.is_empty())
    {
        return DepEnd::Fix(fix.to_owned());
    }
    if let Some(ready) = ready {
        return DepEnd::Said(ready.to_owned());
    }
    if let Some(link) = dep
        .link
        .as_ref()
        .and_then(Option::as_deref)
        .filter(|l| !l.is_empty())
        && dep.check != Some(true)
    {
        return DepEnd::Link(link.to_owned());
    }
    DepEnd::Nothing
}

/// Where a dependency was found (a program's or library's file), shown under its name (BaudeInternal#633).
pub fn dep_path(dep: &Dep) -> Option<String> {
    dep.path
        .as_ref()
        .and_then(Option::as_deref)
        .filter(|p| dep.present && !p.is_empty())
        .map(str::to_owned)
}

/// Copy's toast: what to do next (the app's own: then Restart).
pub fn copied(dep: &Dep) -> String {
    say(
        if dep.r#where == Some(DepWhere::App) {
            "deps.copied_restart"
        } else {
            "deps.copied"
        },
        &[],
    )
}

/// A feature's name as its copy key says it, without a menu item's ….
pub fn feature_name(feature: &str) -> String {
    let said = if has(feature) {
        say(feature, &[])
    } else {
        feature.to_owned()
    };
    said.trim_end_matches('…').to_owned()
}

/// What a feature without dep shows as its heading: "Kubernetes needs kubectl", or "Git isn't installed" where the
/// feature's name is in the dependency's.
pub fn title(dep: &Dep, feature: &str) -> String {
    let name = feature_name(feature);
    let dep_name = dep.name.as_str();
    if dep_name.to_lowercase().contains(&name.to_lowercase()) {
        say("deps.not_installed", &[("dep", dep_name.into())])
    } else {
        say(
            "deps.needs",
            &[("feature", name.into()), ("dep", dep_name.into())],
        )
    }
}

/// A deps answer's dependencies by what needs them: [(its group's title, [dep])], in the order listed. The app's own
/// (where "app") are this process's to say: kept only from this machine's host, which shares its machine.
pub fn grouped(reply: &DepsReply, here: bool) -> Vec<(String, Vec<Dep>)> {
    let mut out: Vec<(String, Vec<Dep>)> = vec![];
    for dep in reply.deps.iter().flatten() {
        if dep.r#where == Some(DepWhere::App) && !here {
            continue;
        }
        let key = dep
            .group
            .as_ref()
            .and_then(Option::as_deref)
            .unwrap_or_default()
            .to_owned();
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some((_, list)) => list.push(dep.clone()),
            None => out.push((key, vec![dep.clone()])),
        }
    }
    out.into_iter()
        .map(|(key, deps)| {
            let title = if has(&key) { say(&key, &[]) } else { key };
            (title, deps)
        })
        .collect()
}

pub fn deciders_msg() -> Deciders {
    Deciders {
        op: DecidersOp::Value,
        req: None,
        trace: None,
        what: None,
        name: None,
        url: None,
        id: None,
    }
}

pub fn decider_test(id: &str) -> Deciders {
    Deciders {
        op: DecidersOp::Value,
        req: None,
        trace: None,
        what: Some(DecidersWhat::Test),
        name: None,
        url: None,
        id: Some(id.to_owned()),
    }
}

pub fn decider_remove(id: &str) -> Deciders {
    Deciders {
        op: DecidersOp::Value,
        req: None,
        trace: None,
        what: Some(DecidersWhat::Remove),
        name: None,
        url: None,
        id: Some(id.to_owned()),
    }
}

pub fn decider_add(name: &str, url: &str) -> Deciders {
    Deciders {
        op: DecidersOp::Value,
        req: None,
        trace: None,
        what: Some(DecidersWhat::Add),
        name: Some(name.to_owned()),
        url: Some(url.to_owned()),
        id: None,
    }
}

/// The deciders a deciders answer lists (this host's own).
pub fn deciders(reply: &DecidersReply) -> Vec<Decider> {
    reply
        .deciders
        .iter()
        .flatten()
        .filter(|d| d.host.as_ref().and_then(Option::as_ref).is_none())
        .cloned()
        .collect()
}

/// What a decider's row says of it: Running at its URL, or why it isn't answering.
pub fn decider_status(d: &Decider) -> String {
    if d.reachable == Some(true) {
        return say(
            "deciders.running",
            &[(
                "url",
                d.url
                    .as_ref()
                    .and_then(Option::as_deref)
                    .unwrap_or_default()
                    .into(),
            )],
        );
    }
    let why = d
        .error
        .as_ref()
        .and_then(Option::as_deref)
        .unwrap_or_default();
    let mut chars = why.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

/// The URL box's first text.
pub const DECIDER_URL: &str = "http://127.0.0.1:8000";

#[test]
fn readiness_follows_its_feature_and_app_dependencies_stay_local() {
    let reply: DepsReply = serde_json::from_str(r#"{
        "op":"deps",
        "deps":[
            {"dep":"kubectl","name":"kubectl","group":"Kubernetes","present":true},
            {"dep":"gh","name":"GitHub CLI","group":"Feedback","present":true,"ready":"Signed in"},
            {"dep":"config","name":"kubeconfig","group":"Kubernetes","present":false,"check":true,"ready":"Not configured"},
            {"dep":"webkit","name":"WebKit","group":"Emission","where":"app","present":true}
        ]
    }"#).unwrap();
    let local = grouped(&reply, true);
    let remote = grouped(&reply, false);
    assert_eq!(local.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
        ["Kubernetes", "Feedback", "Emission"]);
    assert_eq!(remote, local[..2]);
    assert_eq!(remote[0].1.len(), 2);
    assert_eq!(dep_end(&remote[0].1[1]), DepEnd::Said("Not configured".into()));
    assert_eq!(dep_end(&remote[1].1[0]), DepEnd::Said("Signed in".into()));
}
