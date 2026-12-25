//! A pod as kubectl gives it, as far as Baude reads it (its status, its containers' and their states), typed: what
//! Freelens says of a pod (its status) and of each of its containers (the square's look and its words). Read leniently
//! (a field that isn't what Kubernetes says it is: as if it weren't there), as kubectl's JSON is another program's.

use serde::Deserialize;

use super::{kubeconfig::kube_seconds_at, kubedata::kube_status_tone, objects::Text};
use crate::{given, lookup::full_time, wording::say};

const KUBE_RESTARTED_RECENTLY_S: f64 = 3600.0;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Pod {
    #[serde(deserialize_with = "given::lenient")]
    metadata: Meta,
    #[serde(deserialize_with = "given::lenient")]
    spec: Spec,
    #[serde(deserialize_with = "given::lenient")]
    status: Status,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Meta {
    #[serde(deserialize_with = "given::text")]
    deletion_timestamp: Option<String>,
    #[serde(deserialize_with = "given::every")]
    finalizers: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Spec {
    node_name: Text,
    #[serde(deserialize_with = "given::every")]
    init_containers: Vec<Named>,
    #[serde(deserialize_with = "given::every")]
    containers: Vec<Named>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct Named {
    #[serde(deserialize_with = "given::string")]
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Status {
    #[serde(deserialize_with = "given::text")]
    reason: Option<String>,
    #[serde(deserialize_with = "given::text")]
    phase: Option<String>,
    #[serde(deserialize_with = "given::every")]
    init_container_statuses: Vec<ContainerStatus>,
    #[serde(deserialize_with = "given::every")]
    container_statuses: Vec<ContainerStatus>,
}

/// A container's status (status.containerStatuses' item).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ContainerStatus {
    #[serde(deserialize_with = "given::string")]
    name: Option<String>,
    #[serde(deserialize_with = "given::truthy")]
    ready: bool,
    #[serde(deserialize_with = "given::whole")]
    restart_count: Option<i64>,
    #[serde(deserialize_with = "given::lenient")]
    state: State,
    #[serde(deserialize_with = "given::lenient")]
    last_state: State,
}

/// A container's state: which of running, waiting and terminated it is (each with what Baude reads of it).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct State {
    // (running's own fields aren't read: only that it's there)
    #[serde(deserialize_with = "given::present")]
    running: Option<Option<serde::de::IgnoredAny>>,
    #[serde(deserialize_with = "given::present")]
    waiting: Option<Option<Waiting>>,
    #[serde(deserialize_with = "given::present")]
    terminated: Option<Option<Terminated>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Waiting {
    #[serde(deserialize_with = "given::text")]
    reason: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Terminated {
    #[serde(deserialize_with = "given::whole")]
    exit_code: Option<i64>,
    #[serde(deserialize_with = "given::text")]
    reason: Option<String>,
    #[serde(deserialize_with = "given::text")]
    finished_at: Option<String>,
}

impl State {
    fn waiting_reason(&self) -> Option<&str> {
        self.waiting.as_ref()?.as_ref()?.reason.as_deref()
    }
}

impl Pod {
    /// The node it runs on.
    pub(super) fn node(&self) -> &Text {
        &self.spec.node_name
    }

    /// How many of its containers are ready, and how many it has.
    pub(super) fn ready(&self) -> (i64, i64) {
        let seen = &self.status.container_statuses;
        let all = if self.spec.containers.is_empty() { seen.len() } else { self.spec.containers.len() };
        (seen.iter().filter(|c| c.ready).count() as i64, all as i64)
    }

    /// How often its containers were started again.
    pub(super) fn restarts(&self) -> i64 {
        self.status.container_statuses.iter().filter_map(|c| c.restart_count).sum()
    }

    /// Its status as Freelens says it.
    pub(crate) fn status_said(&self) -> String {
        let st = &self.status;
        if st.reason.as_deref() == Some("Evicted") {
            return "Evicted".into();
        }
        if self.metadata.deletion_timestamp.is_some() {
            if st.container_statuses.iter().any(|c| c.state.running.is_some() || c.state.waiting.is_some()) {
                return "Terminating".into();
            }
            if !self.metadata.finalizers.is_empty() {
                return "Finalizing".into();
            }
        }
        if matches!(st.phase.as_deref(), None | Some("Pending" | "Running")) {
            for c in st.init_container_statuses.iter().chain(&st.container_statuses) {
                if let Some(r) = c.state.waiting_reason().filter(|r| *r != "PodInitializing") {
                    return r.to_owned();
                }
            }
        }
        st.phase.clone().unwrap_or_else(|| "Waiting".into())
    }

    /// Its containers, its init containers first: (name, look, words, whether it's an init container).
    pub(crate) fn containers(&self, now: f64) -> Vec<(String, &'static str, String, bool)> {
        let mut out = Vec::new();
        for (init, specs, statuses) in [
            (true, &self.spec.init_containers, &self.status.init_container_statuses),
            (false, &self.spec.containers, &self.status.container_statuses),
        ] {
            let by = |name: &Option<String>| statuses.iter().rev().find(|c| c.name == *name);
            let mut names: Vec<Option<String>> = specs.iter().map(|c| c.name.clone()).collect();
            if names.is_empty() {
                for c in statuses {
                    if !names.contains(&c.name) {
                        names.push(c.name.clone());
                    }
                }
            }
            for name in names {
                let (look, words) = container_look(by(&name), now);
                out.push((name.unwrap_or_default(), look, words, init));
            }
        }
        out
    }
}

/// How a container's square looks, and that in words (None: it hasn't a status yet).
pub(crate) fn container_look(cs: Option<&ContainerStatus>, now: f64) -> (&'static str, String) {
    let Some(cs) = cs else {
        return ("starting", say("kube.not_started", &[]));
    };
    let restarts = cs.restart_count.filter(|n| *n != 0);
    let times = |look: String| match restarts {
        Some(n) => say("kube.with_restarts", &[("look", look.into()), ("n", n.into())]),
        None => look,
    };
    let state = &cs.state;
    if state.running.is_some() {
        if !cs.ready {
            return ("starting", times(say("kube.running_not_ready", &[])));
        }
        let finished = cs.last_state.terminated.as_ref().and_then(Option::as_ref).and_then(|t| t.finished_at.as_deref());
        if let Some(ended) = kube_seconds_at(finished, now).filter(|e| *e < KUBE_RESTARTED_RECENTLY_S) {
            return (
                "restarted",
                times(say(
                    "kube.running_restarted",
                    &[("ago", baude_units::age(ended).into()), ("at", full_time((now - ended).floor()).into())],
                )),
            );
        }
        return ("ok", times(say("kube.running_ready", &[])));
    }
    if let Some(t) = &state.terminated {
        let t = t.clone().unwrap_or_default();
        let code = t.exit_code.filter(|c| *c != 0);
        if code.is_none() && matches!(t.reason.as_deref(), None | Some("Completed")) {
            return ("done", say("kube.completed", &[]));
        }
        let reason = t.reason.unwrap_or_else(|| "Error".into());
        return (
            "bad",
            times(match code {
                Some(code) => say("kube.terminated_code", &[("reason", reason.into()), ("code", code.into())]),
                None => say("kube.terminated", &[("reason", reason.into())]),
            }),
        );
    }
    let reason = state.waiting_reason().unwrap_or_default().to_owned();
    let bad = kube_status_tone(&reason) == Some("bad") || reason.starts_with("Invalid");
    (
        if bad { "bad" } else { "starting" },
        times(if reason.is_empty() {
            say("kube.waiting", &[])
        } else {
            say("kube.waiting_for", &[("reason", reason.into())])
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use crate::hostkube::objects::Object;

    fn pod(v: serde_json::Value) -> Pod {
        serde_json::from_value::<Object>(v).unwrap().read()
    }

    #[test]
    fn a_pods_status_is_said_as_freelens_says_it() {
        assert_eq!(pod(json!({"status": {"reason": "Evicted", "phase": "Failed"}})).status_said(), "Evicted");
        let deleting = json!({"metadata": {"deletionTimestamp": "2026-12-16T10:00:00Z", "finalizers": ["x"]},
            "status": {"phase": "Running", "containerStatuses": [{"name": "a", "state": {"terminated": {}}}]}});
        assert_eq!(pod(deleting).status_said(), "Finalizing");
        let stopping = json!({"metadata": {"deletionTimestamp": "2026-12-16T10:00:00Z"},
            "status": {"containerStatuses": [{"name": "a", "state": {"running": {}}}]}});
        assert_eq!(pod(stopping).status_said(), "Terminating");
        let backoff = json!({"status": {"phase": "Running", "initContainerStatuses": [{"state": {"waiting": {"reason": "PodInitializing"}}}],
            "containerStatuses": [{"state": {"waiting": {"reason": "CrashLoopBackOff"}}}]}});
        assert_eq!(pod(backoff).status_said(), "CrashLoopBackOff");
        assert_eq!(pod(json!({"status": {"phase": "Succeeded"}})).status_said(), "Succeeded");
        assert_eq!(pod(json!({})).status_said(), "Waiting");
        // (not a pod at all: read as an empty one, never a failure)
        assert_eq!(pod(json!("nonsense")).status_said(), "Waiting");
        assert_eq!(pod(json!({"status": "odd", "metadata": 3})).status_said(), "Waiting");
    }

    #[test]
    fn a_pods_containers_are_listed_init_first_each_with_its_look() {
        let now = 1_000_000.0;
        let p = pod(json!({
            "spec": {"initContainers": [{"name": "init"}], "containers": [{"name": "app"}, {"name": "side"}, {"name": "new"}]},
            "status": {
                "initContainerStatuses": [{"name": "init", "state": {"terminated": {"exitCode": 0, "reason": "Completed"}}}],
                "containerStatuses": [
                    {"name": "app", "ready": true, "restartCount": 2, "state": {"running": {}},
                     "lastState": {"terminated": {"finishedAt": "1970-01-12T13:36:40Z"}}},
                    {"name": "side", "state": {"terminated": {"exitCode": 137, "reason": "OOMKilled"}}}
                ]
            }
        }));
        let got = p.containers(now);
        let looks: Vec<(&str, &str, bool)> = got.iter().map(|(n, l, _, i)| (n.as_str(), *l, *i)).collect();
        assert_eq!(looks, [("init", "done", true), ("app", "restarted", false), ("side", "bad", false), ("new", "starting", false)]);
        assert!(got[1].2.contains('2'), "{}", got[1].2);
        assert!(got[2].2.contains("OOMKilled") && got[2].2.contains("137"), "{}", got[2].2);
        assert_eq!(got[3].2, say("kube.not_started", &[]));
        // (no specs: the statuses' names)
        let only = pod(json!({"status": {"containerStatuses": [{"name": "x", "ready": true, "state": {"running": {}}}]}}));
        assert_eq!(only.containers(now)[0].1, "ok");
    }
}
