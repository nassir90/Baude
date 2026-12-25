//! A name Signal knows: what it is, how far its lookup got, where it is; and what each view says of it
//! (its summary, its list line, its status line, its kind's word, its logo).

use serde::{Deserialize, Serialize};

use crate::copy::say;

/// Where a name is: a file and line, with what's there (its role) and what was read of it then (for staleness).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Loc {
    pub role: String,
    pub path: String,
    pub line: Option<i64>,
    pub note: Option<String>,
    /// Another branch's: its rev (the file as that branch has it).
    pub rev: Option<String>,
    pub snippet: Option<String>,
    pub snippet_start: Option<i64>,
    pub blob: Option<String>,
    pub state: Option<String>,
    pub commit_sha: Option<String>,
    pub branch: Option<String>,
    pub resolver: Option<String>,
    pub resolved_at: Option<f64>,
}

impl Loc {
    pub fn new(role: &str, path: &str, line: Option<i64>) -> Self {
        Self {
            role: role.into(),
            path: path.into(),
            line,
            ..Self::default()
        }
    }

    pub fn note(mut self, note: &str) -> Self {
        self.note = (!note.is_empty()).then(|| note.to_owned());
        self
    }

    /// "role · path:line  (note)" (ref_location_text).
    pub fn text(&self) -> String {
        let at = match self.line {
            Some(n) => format!("{}:{n}", self.path),
            None => self.path.clone(),
        };
        let note = self.note.as_deref().filter(|n| !n.is_empty());
        format!(
            "{} · {at}{}",
            self.role,
            note.map(|n| format!("  ({n})")).unwrap_or_default()
        )
    }
}

/// Live database location stored in `RefData.db`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RefDb {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    pub database: String,
    pub container: String,
    pub engine: String,
}

/// A GitHub pull request or issue attached to a commit/branch/pr ref.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RefPr {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<bool>,
}

/// One input parameter of a Claude Code tool schema.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolField {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub required: bool,
    pub doc: String,
}

/// Typed metadata kept in a Signal `Ref` (and serialized into `.baude/signal.db`'s `entity.data` JSON column).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RefData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plain: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pick: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalogue: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lsp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branches: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remotes: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pushed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rewritten: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub successor: Option<String>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ahead: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prs: Option<Vec<RefPr>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sdk: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<ToolField>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_in: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cluster_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub db: Option<RefDb>,
}

impl RefData {
    pub fn has_context(&self) -> bool {
        self.context.as_deref().is_some_and(|c| !c.is_empty())
    }

    pub fn has_pick(&self) -> bool {
        self.pick.as_deref().is_some_and(|p| !p.is_empty())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ref {
    pub surface: String,
    pub kind: String,
    /// pending, resolved, ambiguous, not_found, stale.
    pub status: String,
    pub canonical: String,
    pub reason: String,
    pub data: RefData,
    pub locations: Vec<Loc>,
    pub written_at: Option<f64>,
}

/// The kinds, in the order the Signal page lists them, with their words (REF_KINDS): (kind, one, many).
pub fn kinds() -> Vec<(&'static str, String, String)> {
    [
        ("file", "lookup.file", "lookup.files"),
        ("commit", "lookup.commit", "lookup.commits"),
        ("branch", "lookup.branch", "lookup.branches"),
        ("pr", "lookup.pull_request", "lookup.pull_requests"),
        ("env", "lookup.env_var", "lookup.env_vars"),
        ("constant", "lookup.constant", "lookup.constants"),
        ("symbol", "lookup.code_symbol", "lookup.code_symbols"),
        ("config", "lookup.config_key", "lookup.config_keys"),
        ("service", "lookup.service", "lookup.services"),
        (
            "k8s",
            "lookup.kubernetes_object",
            "lookup.kubernetes_objects",
        ),
        ("package", "lookup.package", "lookup.packages"),
        ("cli", "common.command", "lookup.commands"),
        ("external", "lookup.external_tool", "lookup.external_tools"),
        ("tool", "lookup.tool", "lookup.tools"),
        ("subagent", "lookup.subagent_type", "lookup.subagent_types"),
        ("skill", "lookup.skill", "lookup.skills"),
        ("route", "lookup.http_route", "lookup.http_routes"),
    ]
    .into_iter()
    .map(|(k, one, many)| (k, say(one, &[]), say(many, &[])))
    .collect()
}

/// A kind's word for one of it ("Env var"), else "Name".
pub fn kind_word(kind: &str) -> String {
    kinds()
        .into_iter()
        .find(|(k, _, _)| *k == kind)
        .map_or_else(|| say("common.name", &[]), |(_, one, _)| one)
}

/// An ISO time as local "17 Oct 2026, 14:03" (ref_date).
pub fn date(iso: Option<&str>) -> String {
    let Some(iso) = iso.filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let parsed = iso
        .parse::<jiff::Timestamp>()
        .or_else(|_| iso.replace(' ', "T").parse::<jiff::Timestamp>());
    match parsed {
        Ok(t) => t
            .to_zoned(jiff::tz::TimeZone::system())
            .strftime("%-d %b %Y, %H:%M")
            .to_string(),
        Err(_) => iso.to_owned(),
    }
}

impl Ref {
    pub fn new(surface: &str, kind: &str, status: &str) -> Self {
        Self {
            surface: surface.into(),
            kind: kind.into(),
            status: status.into(),
            canonical: surface.into(),
            ..Self::default()
        }
    }

    pub fn found(&self) -> bool {
        matches!(self.status.as_str(), "resolved" | "ambiguous" | "stale")
    }

    /// Looked up well after its message was written: its line is the one there now (after_fact).
    pub fn after_fact(&self) -> bool {
        let times: Vec<f64> = self
            .locations
            .iter()
            .filter(|l| l.line.is_some())
            .filter_map(|l| l.resolved_at)
            .collect();
        match (self.written_at, times.iter().cloned().reduce(f64::min)) {
            (Some(w), Some(t)) => t - w > 300.,
            _ => false,
        }
    }

    fn counts(&self) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        for l in &self.locations {
            match out.iter_mut().find(|(r, _)| *r == l.role) {
                Some((_, c)) => *c += 1,
                None => out.push((l.role.clone(), 1)),
            }
        }
        out
    }

    /// An env var's places as counts ("2 set, 1 read"), or that it's only mentioned.
    pub fn env_counts(&self) -> String {
        let c = self.counts();
        let said: Vec<String> = ["secret source", "set", "read"]
            .iter()
            .filter_map(|r| {
                c.iter()
                    .find(|(role, _)| role == r)
                    .map(|(_, n)| format!("{n} {r}"))
            })
            .collect();
        if said.is_empty() {
            say("lookup.env_var_mentioned", &[])
        } else {
            said.join(", ")
        }
    }

    /// One line on what it is: a row's tooltip, a link's (summary).
    pub fn summary(&self) -> String {
        let d = &self.data;
        match self.status.as_str() {
            "pending" => return say("lookup.looking_it_up", &[]),
            "not_found" => return format!("{} {}", say("signal.not_found_mark", &[]), self.reason),
            "stale" => {
                let t = say("lookup.stale", &[]);
                let mut c = t.chars();
                let first = c
                    .next()
                    .map(|f| f.to_lowercase().to_string())
                    .unwrap_or_default();
                return say("signal.stale_mark", &[("why", format!("{first}{}", c.as_str()).into())]);
            }
            _ => {}
        }
        if self.data.plain.unwrap_or(false) {
            return say("lookup.plain", &[]);
        }
        if self.status == "ambiguous" {
            let count = self.locations.len();
            return if let Some(pick) = d.pick.as_deref().filter(|p| !p.is_empty()) {
                say(
                    "lookup.matches_pick",
                    &[
                        ("n", count.into()),
                        ("pick", pick.into()),
                        ("why", self.reason.clone().into()),
                    ],
                )
            } else {
                say(
                    "lookup.matches",
                    &[("n", count.into()), ("why", self.reason.clone().into())],
                )
            };
        }
        match self.kind.as_str() {
            "commit" => {
                return format!(
                    "{} ({}, +{} −{})",
                    d.subject.as_deref().unwrap_or(""),
                    date(d.date.as_deref()),
                    d.added.unwrap_or(0),
                    d.removed.unwrap_or(0)
                );
            }
            "branch" => {
                return format!(
                    "{} ({})",
                    d.subject.as_deref().unwrap_or(""),
                    date(d.date.as_deref())
                );
            }
            "pr" => {
                let state = d
                    .state
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| say("lookup.on_github", &[]));
                return format!(
                    "#{} {} ({state})",
                    d.number.map(|v| v.to_string()).unwrap_or_default(),
                    d.title.as_deref().unwrap_or("")
                )
                .replace("  ", " ");
            }
            "env" => {
                return say(
                    "lookup.env_var_counts",
                    &[("counts", self.env_counts().into())],
                );
            }
            "tool" => {
                let inputs = d.input.as_deref().map_or(0, <[ToolField]>::len);
                let name = d
                    .tool
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .unwrap_or(&self.canonical);
                let head = if inputs > 0 {
                    say(
                        "lookup.tool_inputs",
                        &[("name", name.into()), ("n", inputs.into())],
                    )
                } else {
                    say("lookup.tool_named", &[("name", name.into())])
                };
                let desc = d.description.as_deref().unwrap_or("");
                return if desc.is_empty() {
                    head
                } else {
                    format!("{head} · {}", desc.chars().take(90).collect::<String>())
                };
            }
            "subagent" | "skill" => {
                let desc = d.description.as_deref().unwrap_or("");
                let head = format!("{} {}", kind_word(&self.kind), self.canonical);
                return if desc.is_empty() {
                    head
                } else {
                    format!("{head} · {}", desc.chars().take(90).collect::<String>())
                };
            }
            _ => {}
        }
        let note = d.note.as_deref().unwrap_or("");
        if matches!(
            self.kind.as_str(),
            "service" | "k8s" | "package" | "cli" | "external"
        ) || (!note.is_empty() && self.locations.is_empty())
        {
            let where_ = self.locations.first().map(|l| {
                let path = if l.path.starts_with('/') {
                    l.path.rsplit('/').next().unwrap_or(&l.path).to_owned()
                } else {
                    l.path.clone()
                };
                format!(
                    " ({path}{})",
                    l.line.map(|n| format!(":{n}")).unwrap_or_default()
                )
            });
            let head = if note.is_empty() {
                kind_word(&self.kind)
            } else {
                note.to_owned()
            };
            return head + &where_.unwrap_or_default();
        }
        if matches!(
            self.kind.as_str(),
            "constant" | "route" | "symbol" | "config"
        ) && let Some(l) = self.locations.first()
        {
            let where_ = format!(
                "{}{}{}",
                l.path,
                l.line.map(|n| format!(":{n}")).unwrap_or_default(),
                l.note
                    .as_deref()
                    .filter(|n| !n.is_empty())
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default()
            );
            let role = capitalise(&l.role);
            return match &l.rev {
                Some(rev) => say(
                    "lookup.located_on",
                    &[
                        ("role", role.into()),
                        ("where", where_.into()),
                        ("rev", rev.clone().into()),
                    ],
                ),
                None => say(
                    "lookup.located",
                    &[("role", role.into()), ("where", where_.into())],
                ),
            };
        }
        self.canonical.clone()
    }

    /// Its dim line in a list of names: summary less what the row's icon says already (line).
    pub fn line(&self) -> String {
        match self.status.as_str() {
            "not_found" => return capitalise(&self.reason),
            "stale" => return say("lookup.stale", &[]),
            _ => {}
        }
        if self.kind == "file" && self.status == "resolved" && !self.data.plain.unwrap_or(false) {
            return crate::side_panel::files::parent(self.canonical.trim_end_matches('/'))
                .trim_start_matches('.')
                .to_owned();
        }
        if self.kind == "env" && self.status == "resolved" && !self.data.plain.unwrap_or(false) {
            return capitalise(&self.env_counts());
        }
        self.summary()
    }

    /// The status line of a popover or card (ref_status_text).
    pub fn status_text(&self) -> String {
        match self.status.as_str() {
            "pending" => return say("lookup.looking_it_up", &[]),
            "not_found" => {
                return say(
                    "signal.status_not_found",
                    &[("reason", self.reason.clone().into())],
                );
            }
            "stale" => return say("signal.status_stale", &[]),
            "ambiguous" => {
                if self.reason.trim().is_empty() {
                    return say("signal.match_count", &[("n", self.locations.len().into())]);
                }
                return say(
                    "signal.status_matches",
                    &[
                        ("n", self.locations.len().into()),
                        ("why", self.reason.clone().into()),
                    ],
                );
            }
            _ => {}
        }
        let note = if self.after_fact() {
            let late = self
                .written_at
                .map(|w| crate::side_panel::signal::ago(w).replace(" ago", ""))
                .unwrap_or_default();
            format!(
                " Looked up {late} after the message was written, so the line is the one there now."
            )
        } else {
            String::new()
        };
        let said = if self.kind == "env" {
            self.line()
        } else {
            self.summary()
        };
        let stop = if said.ends_with(['.', ')']) { "" } else { "." };
        format!("{said}{stop}{note}")
    }

    /// What it is, as a popover's title says it (ref_kind_label): nothing while it's looked up; a table or column the
    /// code defines; a kubeconfig context; else its kind.
    pub fn kind_label(&self) -> Option<String> {
        if self.status == "pending" {
            return None;
        }
        if let Some(live) = &self.data.db {
            if live.table.as_deref().is_none_or(str::is_empty) {
                return Some(say("databases.database", &[]));
            }
            return Some(if live.engine == "ArangoDB" {
                "Database collection".into()
            } else {
                say("databases.database_table", &[])
            });
        }
        let roles: Vec<&str> = self
            .locations
            .iter()
            .map(|l| l.role.as_str())
            .filter(|r| *r != "used")
            .collect();
        if self.kind == "symbol"
            && !roles.is_empty()
            && roles.iter().all(|r| *r == "table" || *r == "column")
        {
            return Some(if roles.iter().all(|r| *r == "column") {
                say("signal.database_column", &[])
            } else {
                say("databases.database_table", &[])
            });
        }
        if self.data.has_context() {
            return Some(if self.data.cluster_only.unwrap_or(false) {
                say("lookup.kubeconfig_cluster", &[])
            } else {
                say("lookup.kubeconfig_context", &[])
            });
        }
        if self.data.issue.unwrap_or(false) {
            return Some(say("lookup.issue", &[]));
        }
        Some(kind_word(&self.kind))
    }

    /// The group the Signal page lists it under: pending, db (a table or column), else its kind.
    pub fn group(&self) -> String {
        if self.status == "pending" {
            return "pending".into();
        }
        let label = self.kind_label().unwrap_or_default();
        if [
            say("databases.database_table", &[]),
            say("signal.database_column", &[]),
            "Database collection".into(),
            say("databases.database", &[]),
        ]
        .contains(&label)
        {
            "db".into()
        } else {
            self.kind.clone()
        }
    }

    /// Its logo before a link (ref_icon): a database's for a table, a folder's, a pull request's by where it stands.
    pub fn icon(&self) -> Option<&'static str> {
        icon(
            &self.kind,
            &self.data,
            &self
                .locations
                .iter()
                .map(|l| l.role.as_str())
                .collect::<Vec<_>>(),
        )
    }

    /// The names it could be running under in a cluster (ref_run_names).
    pub fn run_names(&self) -> Vec<String> {
        if !matches!(self.status.as_str(), "resolved" | "ambiguous")
            || self.data.has_context()
            || self.data.db.is_some()
        {
            return Vec::new();
        }
        const WORKLOADS: &[&str] = &[
            "Deployment",
            "StatefulSet",
            "DaemonSet",
            "CronJob",
            "Job",
            "ReplicaSet",
            "Pod",
            "Rollout",
            "Service",
        ];
        if self.kind == "k8s"
            && !WORKLOADS.contains(&self.data.kind.as_deref().unwrap_or(""))
        {
            return Vec::new();
        }
        let mut names: Vec<String> = if matches!(self.kind.as_str(), "k8s" | "service") {
            vec![
                self.data.name.clone().unwrap_or_default(),
                self.surface.clone(),
                self.canonical.clone(),
            ]
        } else {
            Vec::new()
        };
        names.extend(
            self.locations
                .iter()
                .filter(|l| l.role == "folder")
                .map(|l| crate::side_panel::files::base(l.path.trim_end_matches('/'))),
        );
        let ok = regex::Regex::new(r"^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$").unwrap();
        let mut out: Vec<String> = Vec::new();
        for name in names {
            if !name.is_empty() && ok.is_match(&name) && !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }
}

pub fn icon(kind: &str, data: &RefData, roles: &[&str]) -> Option<&'static str> {
    let live = data.db.as_ref();
    if kind == "pr"
        && let Some(state) = data.state.as_deref().filter(|s| !s.is_empty())
    {
        let issue = data.issue.unwrap_or(false);
        let state = state.to_lowercase();
        return Some(if issue {
            if state == "closed" {
                "issue_closed"
            } else {
                "issue"
            }
        } else {
            match state.as_str() {
                "merged" => "pr_merged",
                "closed" => "pr_closed",
                _ => "pr_open",
            }
        });
    }
    if live.is_some() || roles.iter().any(|r| *r == "table" || *r == "column") {
        return Some(if live.is_some_and(|l| l.engine == "ArangoDB") {
            "arango"
        } else {
            "db"
        });
    }
    Some(match kind {
        "file" => {
            if roles.contains(&"folder") {
                "folder"
            } else {
                "file"
            }
        }
        "commit" | "branch" | "pr" => "git",
        "k8s" => "k8s",
        "symbol" | "constant" => "code",
        "env" => "env",
        "route" => "route",
        "config" => "config",
        "cli" => "cli",
        "package" => "package",
        "service" => "service",
        "tool" | "subagent" | "skill" => "claude",
        "external" => "external",
        _ => return None,
    })
}

pub fn capitalise(text: &str) -> String {
    let mut c = text.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_say_less_than_their_icons() {
        let mut r = Ref::new("SVC_PREVIEW_PORT", "env", "not_found");
        r.reason = "no file reads or sets it".into();
        assert_eq!(r.line(), "No file reads or sets it");
        let mut f = Ref::new("src/app.py", "file", "resolved");
        f.locations.push(Loc::new("file", "src/app.py", None));
        assert_eq!(f.line(), "src");
        let mut e = Ref::new("X_Y", "env", "resolved");
        e.locations = vec![
            Loc::new("set", "a", Some(1)),
            Loc::new("read", "b", Some(2)),
            Loc::new("set", "c", None),
        ];
        assert_eq!(e.line(), "2 set, 1 read");
        assert!(e.status_text().starts_with("2 set, 1 read"));
    }

    #[test]
    fn groups_and_icons() {
        let mut t = Ref::new("invoice_line", "symbol", "resolved");
        t.locations.push(Loc::new("table", "m.sql", Some(3)));
        assert_eq!(t.group(), "db");
        assert_eq!(t.icon(), Some("db"));
        assert_eq!(Ref::new("x", "env", "pending").group(), "pending");
        assert_eq!(Ref::new("x", "env", "pending").kind_label(), None);
    }
}
