//! What the Signal page, a name's card and its popovers show,
//! and what a click or a hover on a link does (hover_link): worked out once
//! here, drawn by both frontends. Rich lines are Pango markup (<b>, <tt>, <a href>, <span alpha>), which gtk-rs draws
//! as it is and GPUI reads with runs().

// Raw Claude stream-json frames held in Transcript.live.
use serde_json::Value;

use super::{
    Signal, State, names,
    refs::{self, Ref},
};
use crate::copy::say;

pub fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn tt(text: &str) -> String {
    format!("<tt>{}</tt>", esc(text))
}

/// A list row's status icon and its style class (SignalPage.ICONS).
pub fn status_icon(status: &str) -> (&'static str, Option<&'static str>) {
    match status {
        "resolved" => ("object-select-symbolic", Some("success")),
        "ambiguous" => ("view-more-symbolic", None),
        "not_found" => ("dialog-question-symbolic", Some("dim-label")),
        "stale" => ("dialog-warning-symbolic", Some("warning")),
        _ => ("content-loading-symbolic", Some("dim-label")),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NameRow {
    pub surface: String,
    pub status: String,
    pub line: String,
    pub tip: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub title: String,
    pub rows: Vec<NameRow>,
}

/// The page's list: its summary (and the glossary's folder, its tooltip), the groups, whether some aren't found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub summary: String,
    pub glossary: String,
    pub groups: Vec<Group>,
    pub any: bool,
    pub not_found: Vec<String>,
}

/// The names listed for a chat (SignalPage.shown): its names, filtered (plain-text guesses that came to nothing and
/// cloud providers' names aren't names), each containing want (or its canonical name does).
pub fn shown<'a>(state: &'a State, chat: &str, want: &str) -> Vec<&'a Ref> {
    let want = want.trim().to_lowercase();
    let order = state.chat_names.get(chat).cloned().unwrap_or_default();
    order
        .iter()
        .filter_map(|s| state.refs.get(s))
        .filter(|r| {
            !((matches!(r.status.as_str(), "not_found" | "pending")
                && !state.strong.contains(&r.surface))
                || r.data.plain.unwrap_or(false)
                || names::cloud_provider(&r.surface))
        })
        .filter(|r| {
            want.is_empty()
                || r.surface.to_lowercase().contains(&want)
                || r.canonical.to_lowercase().contains(&want)
        })
        .collect()
}

pub fn listing(signal: &Signal, chat: &str, want: &str, home: Option<&str>) -> Listing {
    signal.with(|state| {
        let refs = shown(state, chat, want);
        let count = |s: &str| refs.iter().filter(|r| r.status == s).count();
        let summary: Vec<String> = [
            ("resolved", "signal.linked"),
            ("ambiguous", "signal.several"),
            ("pending", "signal.looking_up"),
            ("not_found", "signal.not_found"),
            ("stale", "signal.stale"),
        ]
        .into_iter()
        .filter_map(|(s, key)| {
            let n = count(s);
            (n > 0).then(|| say(key, &[("n", n.into())]))
        })
        .collect();
        let mut groups_order: Vec<(String, String)> =
            vec![("pending".into(), say("signal.looking_up_group", &[]))];
        for (kind, _one, many) in refs::kinds() {
            groups_order.push((kind.into(), many));
            if kind == "symbol" {
                groups_order.push(("db".into(), say("signal.database_tables", &[])));
            }
        }
        let groups = groups_order
            .into_iter()
            .filter_map(|(kind, title)| {
                let rows: Vec<NameRow> = refs
                    .iter()
                    .filter(|r| r.group() == kind)
                    .map(|r| NameRow {
                        surface: r.surface.clone(),
                        status: r.status.clone(),
                        line: r.line(),
                        tip: r.summary(),
                    })
                    .collect();
                (!rows.is_empty()).then_some(Group { title, rows })
            })
            .collect();
        Listing {
            summary: summary.join(" · "),
            glossary: say(
                "signal.glossary",
                &[(
                    "path",
                    crate::desktop::pretty_path(&signal.glossary_dir, home).into(),
                )],
            ),
            groups,
            any: !refs.is_empty(),
            not_found: refs
                .iter()
                .filter(|r| r.status == "not_found")
                .map(|r| r.surface.clone())
                .collect(),
        }
    })
}

// --------------------------------------------------------------------------------------------- a name's card --

/// A place of a name's, as the card and the popover list it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub index: usize,
    /// "role · path:line  (note)" (the card's button).
    pub text: String,
    /// Its full path (the button's tooltip).
    pub full: String,
    /// The popover's table: its logo, the file's name and line, what's there and the folder it's in.
    pub icon: &'static str,
    pub name: String,
    pub kind: String,
    pub where_: String,
    /// The version read when it was looked up, a stale name's (say("signal.as_it_was", &[])).
    pub as_it_was: bool,
}

impl Place {
    /// As the lists of names draw it: its file, what's there and the folder it's in.
    pub fn item(&self) -> crate::ref_search::RefItem {
        crate::ref_search::RefItem {
            surface: self.name.clone(),
            label: None,
            canonical: String::new(),
            icon: Some(self.icon.to_owned()),
            what: String::new(),
            summary: [self.kind.as_str(), self.where_.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "),
            place: self.where_.clone(),
            tip: Some(self.full.clone()),
            at: None,
            faint: self.as_it_was,
            host: String::new(),
            target: crate::ref_search::RefTarget::Name { kind: "place".into(), found: None },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub surface: String,
    pub status: String,
    /// The kind (dim) and the name in monospace.
    pub head: String,
    /// The popover's title: the kind's label dimmed, then its canonical name.
    pub title: String,
    /// The status line, unless its facts say it all; stale: amber.
    pub status_line: Option<String>,
    pub stale: bool,
    pub facts: Vec<String>,
    pub known: Option<String>,
    pub places: Vec<Place>,
    pub read_from: Option<String>,
    pub run_names: Vec<String>,
    /// A resolved commit or branch: Show in Git.
    pub git: bool,
    /// The popover's icon buttons: its cluster's (a kubeconfig context), its database's, Search again's tip.
    pub kube_context: Option<String>,
    pub schema: bool,
    pub again_tip: String,
    /// A tool's inputs [(name, type, required, doc)], output type, and none said.
    pub inputs: Option<Vec<(String, String, bool, String)>>,
    pub output: Option<String>,
    /// A tool's calls in this chat: how many, and the last two's inputs as JSON (signal_card.called).
    pub called: Option<(usize, Vec<String>)>,
    /// The Agent tool's subagent types, the Skill tool's skills, as a dim line.
    pub kinds_line: Option<String>,
}

pub fn card(signal: &Signal, surface: &str) -> Option<Card> {
    let (r, events) = signal.with(|s| (s.refs.get(surface).cloned(), s.chat_events.clone()));
    let r = r?;
    let mut card = card_of(&r, &signal.root);
    card.known = signal.known_as(surface);
    if r.kind == "tool" && r.status == "resolved" {
        let name = r
            .data
            .tool
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or(&r.canonical)
            .to_owned();
        // Raw tool-call JSON inputs (arbitrary JSON per tool).
        let calls: Vec<&Value> = events
            .iter()
            .filter_map(|e| match e {
                super::reader::Event::Call { name: n, input, .. }
                    if *n == name && input.as_object().is_some_and(|o| !o.is_empty()) =>
                {
                    Some(input)
                }
                _ => None,
            })
            .collect();
        if !calls.is_empty() {
            let last: Vec<String> = calls
                .iter()
                .rev()
                .take(2)
                .rev()
                .map(|i| {
                    serde_json::to_string_pretty(i)
                        .unwrap_or_default()
                        .chars()
                        .take(1500)
                        .collect()
                })
                .collect();
            card.called = Some((calls.len(), last));
        }
        if matches!(name.as_str(), "Agent" | "Task") && !signal.agents.agents.is_empty() {
            let types: Vec<String> = signal
                .agents
                .agents
                .iter()
                .map(|(n, d)| {
                    format!(
                        "{n} ({})",
                        if d.built_in {
                            say("signal.built_in_here", &[])
                        } else {
                            say("signal.defined_here", &[])
                        }
                    )
                })
                .collect();
            card.kinds_line = Some(say("signal.subagent_types_here", &[("names", types.join(", ").to_string().into())]));
        }
        if name == "Skill" && !signal.agents.skills.is_empty() {
            card.kinds_line = Some(say("signal.skills_here", &[("names", (signal.agents.skill_names().join(", ")).to_string().into())]));
        }
    }
    Some(card)
}

/// The database a table's or column's link opens: (table, column), or None if it isn't one.
pub fn db_target(
    signal: &Signal,
    surface: &str,
    message: Option<&str>,
) -> Option<(Option<String>, Option<String>)> {
    let base = regex::Regex::new(r"\([^()]*\)$")
        .unwrap()
        .replace(surface, "")
        .into_owned();
    let name = base.rsplit('.').next().unwrap_or(&base).to_owned();
    if let Some(d) = message.and_then(|m| signal.with(|s| s.reader.decision(m, surface).cloned())) {
        if d.verdict == "not_in_code" {
            return None;
        }
        if d.verdict == "link" {
            return match d.role.as_deref() {
                Some("column") => Some((None, Some(name))),
                Some("table") => Some((Some(name), None)),
                _ => None,
            };
        }
    }
    let r = signal.with(|s| s.refs.get(surface).cloned())?;
    db_reference(&r, name)
}

fn db_reference(r: &Ref, name: String) -> Option<(Option<String>, Option<String>)> {
    if r.status == "pending" || r.data.has_context() {
        return None;
    }
    if let Some(live) = &r.data.db {
        return live.table.clone().map(|t| (Some(t), None));
    }
    let defs: Vec<&refs::Loc> = r.locations.iter().filter(|l| l.role != "used").collect();
    if !(r.kind == "symbol"
        && matches!(r.status.as_str(), "resolved" | "ambiguous")
        && !defs.is_empty()
        && names::span(&r.surface).is_none()
        && defs.iter().all(|l| l.role == "table" || l.role == "column"))
    {
        return None;
    }
    let first = r
        .locations
        .iter()
        .find(|l| l.role == "table" || l.role == "column")?;
    if first.role == "column" {
        let table = (r.surface.matches('.').count() == 1)
            .then(|| r.surface.split('.').next().unwrap_or("").to_owned());
        return Some((table, Some(name)));
    }
    Some((Some(name), None))
}

pub fn card_of(r: &Ref, root: &str) -> Card {
    let quiet = r.status == "resolved"
        && (matches!(
            r.kind.as_str(),
            "commit" | "branch" | "pr" | "tool" | "subagent" | "skill"
        ) || r.data.has_context());
    let kind_label = r.kind_label();
    let mut places = Vec::new();
    for (i, l) in r.locations.iter().enumerate() {
        let path = l.path.trim_end_matches('/');
        let name = format!(
            "{}{}{}",
            if crate::side_panel::files::base(path).is_empty() {
                path.to_owned()
            } else {
                crate::side_panel::files::base(path)
            },
            if l.role == "folder" { "/" } else { "" },
            l.line.map(|n| format!(":{n}")).unwrap_or_default()
        );
        let folder = if path.contains('/') {
            crate::side_panel::files::parent(path)
        } else {
            String::new()
        };
        let where_ = format!(
            "{folder}{}",
            l.note
                .as_deref()
                .filter(|n| !n.is_empty())
                .map(|n| format!("  ({n})"))
                .unwrap_or_default()
        );
        let role = if matches!(l.role.as_str(), "file" | "folder") {
            String::new()
        } else {
            refs::capitalise(&l.role)
        };
        let icon = refs::icon(&r.kind, &r.data, &[l.role.as_str()]).unwrap_or("code");
        let full = if l.path.starts_with('/') {
            l.path.clone()
        } else {
            format!("{root}/{}", l.path)
        };
        places.push(Place {
            index: i,
            text: l.text(),
            full: full.clone(),
            icon,
            name: name.clone(),
            kind: role.clone(),
            where_: where_.clone(),
            as_it_was: false,
        });
        if r.status == "stale" && l.snippet.is_some() {
            places.push(Place {
                index: i,
                text: l.text(),
                full,
                icon,
                name,
                kind: say("signal.as_it_was", &[]),
                where_,
                as_it_was: true,
            });
        }
    }
    let first = r.locations.first();
    let read_from = first.and_then(|l| {
        let state = l.state.as_deref()?;
        Some(
            say("signal_card.read_from", &[("state", state.into())])
                + &l.commit_sha
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        say(
                            "signal_card.read_from_at",
                            &[("sha", s.chars().take(9).collect::<String>().into())],
                        )
                    })
                    .unwrap_or_default()
                + &l.branch
                    .as_deref()
                    .filter(|b| !b.is_empty())
                    .map(|b| say("signal_card.read_from_on", &[("branch", b.into())]))
                    .unwrap_or_default(),
        )
    });
    let inputs = (r.kind == "tool" && r.status == "resolved").then(|| {
        r.data
            .input
            .as_deref()
            .map(|fields| {
                fields
                    .iter()
                    .map(|f| {
                        (
                            f.name.clone(),
                            f.kind.chars().take(200).collect(),
                            f.required,
                            f.doc.clone(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    Card {
        surface: r.surface.clone(),
        status: r.status.clone(),
        head: format!(
            "<span alpha=\"65%\">{}</span>  {}",
            esc(&refs::kind_word(&r.kind)),
            tt(&r.canonical)
        ),
        title: format!(
            "{}{}",
            kind_label
                .map(|k| format!("<span alpha=\"65%\">{}</span>  ", esc(&k)))
                .unwrap_or_default(),
            tt(&r.canonical)
        ),
        status_line: (!quiet).then(|| r.status_text()),
        stale: r.status == "stale",
        facts: facts(r),
        known: None,
        places,
        read_from,
        run_names: r.run_names(),
        git: matches!(r.kind.as_str(), "commit" | "branch") && r.status == "resolved",
        kube_context: (r.kind == "k8s"
            && r.data.has_context()
            && !r.data.cluster_only.unwrap_or(false))
        .then(|| r.data.context.clone().unwrap_or_default()),
        schema: r
            .locations
            .iter()
            .any(|l| l.role == "table" || l.role == "column"),
        again_tip: if matches!(r.status.as_str(), "not_found" | "stale") {
            say("common.try_again", &[])
        } else {
            say("signal.search_again_one", &[])
        },
        output: r.data.output_text.clone(),
        inputs,
        called: None,
        kinds_line: None,
    }
}

/// Lines of markup about a commit, branch or pull request, a tool, subagent type or skill, a kubeconfig context or a
/// Kubernetes object (SignalPage.facts).
pub fn facts(r: &Ref) -> Vec<String> {
    let d = &r.data;
    fn opt(v: &Option<String>) -> &str {
        v.as_deref().unwrap_or("")
    }
    let link = |url: &str, text: &str| format!("<a href=\"{}\">{}</a>", esc(url), esc(text));
    let dim = |text: &str| format!("<span alpha=\"70%\">{}</span>", esc(text));
    let mut out = Vec::new();
    if r.status != "resolved" {
        return out;
    }
    match r.kind.as_str() {
        "tool" => {
            if !opt(&d.description).is_empty() {
                out.push(esc(opt(&d.description)));
            }
            if let Some(asks) = d.permission {
                out.push(say(
                    if asks {
                        "signal_card.asks_yes"
                    } else {
                        "signal_card.asks_no"
                    },
                    &[],
                ));
            }
            if opt(&d.source) == "anthropic" {
                let mut where_ = say(
                    "signal_card.claude_code",
                    &[("version", opt(&d.cli).into())],
                )
                .trim()
                .to_owned();
                if !opt(&d.sdk).is_empty() && d.input.is_some() {
                    where_ += &say("signal_card.sdk_types", &[("version", opt(&d.sdk).into())]);
                }
                let docs = format!(
                    "https://code.claude.com/docs/en/tools-reference{}",
                    if opt(&d.anchor).is_empty() {
                        String::new()
                    } else {
                        format!("#{}", opt(&d.anchor))
                    }
                );
                out.push(format!(
                    "{} · </span>{}",
                    dim(&where_).trim_end_matches("</span>"),
                    link(&docs, &say("signal_card.docs", &[]))
                ));
            } else if opt(&d.source) == "mcp" {
                out.push(dim(&say(
                    "signal_card.from_mcp",
                    &[("server", opt(&d.server).into())],
                )));
            } else {
                out.push(dim(&say("signal_card.no_schema", &[])));
            }
            return out;
        }
        "subagent" | "skill" => {
            if !opt(&d.description).is_empty() {
                out.push(esc(opt(&d.description)));
            }
            for (val, label) in [
                (opt(&d.model), say("common.model", &[])),
                (opt(&d.tools), say("lookup.tools", &[])),
            ] {
                if !val.is_empty() {
                    out.push(format!("{label}: {}", tt(val)));
                }
            }
            if d.built_in.unwrap_or(false) {
                out.push(dim(&say("signal_card.built_in", &[])));
            }
            return out;
        }
        _ => {}
    }
    if r.kind == "k8s" && !opt(&d.kind).is_empty() {
        out.push(format!(
            "<b>{}</b> {}{}",
            esc(opt(&d.kind)),
            tt(opt(&d.name)),
            if opt(&d.namespace).is_empty() {
                String::new()
            } else {
                esc(&say(
                    "signal_card.in_namespace",
                    &[("namespace", "\0".into())],
                ))
                .replace('\0', &tt(opt(&d.namespace)))
            }
        ));
        if !opt(&d.how).is_empty() {
            out.push(dim(opt(&d.how)));
        }
        return out;
    }
    match r.kind.as_str() {
        "commit" => {
            out.push(format!("<b>{}</b>", esc(opt(&d.subject))));
            if !opt(&d.range).is_empty() {
                out.push(esc(&say(
                    "signal_card.commits_range",
                    &[
                        ("n", d.count.unwrap_or(0).into()),
                        (
                            "from",
                            opt(&d.range).chars().take(9).collect::<String>().into(),
                        ),
                        ("to", opt(&d.sha).chars().take(9).collect::<String>().into()),
                    ],
                )));
            }
            if !opt(&d.repo).is_empty() {
                out.push(
                    esc(&say("signal_card.in_repo", &[("repo", "\0".into())]))
                        .replace('\0', &tt(opt(&d.repo))),
                );
            }
            out.push(format!(
                "{} · {}",
                esc(opt(&d.author)),
                esc(&refs::date(d.date.as_deref()))
            ));
            out.push(esc(&say(
                "signal_card.changed",
                &[
                    ("added", d.added.unwrap_or(0).into()),
                    ("removed", d.removed.unwrap_or(0).into()),
                    ("n", d.files.unwrap_or(0).into()),
                ],
            )));
            out.push(if opt(&d.url).is_empty() {
                esc(&say("signal_card.local_only", &[]))
            } else {
                link(opt(&d.url), &say("signal_card.open_github", &[]))
            });
            if d.rewritten.unwrap_or(false) {
                let rep = if opt(&d.successor).is_empty() {
                    String::new()
                } else {
                    esc(&say("signal_card.replaced_by", &[("sha", "\0".into())])).replace(
                        '\0',
                        &tt(&opt(&d.successor).chars().take(9).collect::<String>()),
                    )
                };
                out.push(esc(&say("signal_card.rewritten", &[])) + &rep);
            } else {
                let on: Vec<&String> = d
                    .branches
                    .iter()
                    .flatten()
                    .chain(d.remotes.iter().flatten())
                    .collect();
                if !on.is_empty() {
                    let first: Vec<&str> = on.iter().take(8).map(|s| s.as_str()).collect();
                    out.push(esc(&if on.len() > 8 {
                        say(
                            "git.on_branches_more",
                            &[
                                ("branches", first.join(", ").into()),
                                ("n", (on.len() - 8).into()),
                            ],
                        )
                    } else {
                        say("git.on_branches", &[("branches", first.join(", ").into())])
                    }));
                }
            }
        }
        "branch" => {
            out.push(format!("<b>{}</b>", esc(opt(&d.subject))));
            out.push(
                esc(&say(
                    "signal_card.last_commit",
                    &[
                        ("date", refs::date(d.date.as_deref()).into()),
                        ("sha", "\0".into()),
                    ],
                ))
                .replace('\0', &tt(&opt(&d.sha).chars().take(9).collect::<String>())),
            );
            if let Some(ahead) = d.ahead {
                out.push(esc(&say(
                    "signal_card.ahead_behind",
                    &[
                        ("ahead", ahead.into()),
                        ("behind", d.behind.unwrap_or(0).into()),
                        ("base", opt(&d.base).into()),
                    ],
                )));
            }
            if !opt(&d.upstream).is_empty() {
                out.push(esc(&say(
                    "signal_card.tracks",
                    &[("upstream", opt(&d.upstream).into())],
                )));
            }
            out.push(if opt(&d.url).is_empty() {
                esc(&say("signal_card.not_pushed", &[]))
            } else {
                link(opt(&d.url), &say("signal_card.open_github", &[]))
            });
        }
        "pr" => {
            let title = if opt(&d.title).is_empty() {
                format!("#{}", d.number.unwrap_or(0))
            } else {
                opt(&d.title).to_owned()
            };
            out.push(format!("<b>{}</b>", esc(&title)));
            if !opt(&d.url).is_empty() {
                out.push(link(opt(&d.url), &say("signal_card.open_github", &[])));
            }
        }
        _ => {}
    }
    if matches!(r.kind.as_str(), "commit" | "branch")
        && let Some(prs) = &d.prs
    {
        if prs.is_empty() {
            out.push(say("signal_card.no_prs", &[]));
        } else {
            out.push(format!("<b>{}</b>", esc(&say("lookup.pull_requests", &[]))));
            for p in prs {
                let merged = p.merged.as_deref().unwrap_or("");
                let when = if merged.is_empty() {
                    format!(
                        "{}, {}",
                        p.state.as_deref().unwrap_or(""),
                        say(
                            "signal_card.opened",
                            &[("date", refs::date(p.created.as_deref()).into())]
                        )
                    )
                } else {
                    say(
                        "signal_card.merged",
                        &[("date", refs::date(Some(merged)).into())],
                    )
                };
                out.push(format!(
                    "{} {} ({})",
                    link(
                        p.url.as_deref().unwrap_or(""),
                        &format!("#{}", p.number.map(|v| v.to_string()).unwrap_or_default())
                    ),
                    esc(p.title.as_deref().unwrap_or("")),
                    esc(&when)
                ));
            }
        }
    }
    out
}

// --------------------------------------------------------------------------------------- what a click does --

/// What a click on a Signal link does, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Click {
    /// Nothing to do (an unknown name).
    Nothing,
    /// The file at its line.
    Open { path: String, line: Option<i64> },
    /// Not looked up yet: the lookup popover.
    Lookup,
    /// The names popover (several places, not found, stale, a workload that can run).
    Popover,
    /// The Git page at a commit or branch (another repository's: folder).
    Git {
        rev: Option<String>,
        sha: Option<String>,
        folder: Option<String>,
    },
    /// A page on the web (a pull request's).
    Url(String),
    /// Its card on the Signal page (a tool, subagent type, skill, kubeconfig context).
    Card,
    /// A table's or column's database diagram (no diagram here: its popover says where it's defined).
    Schema,
    /// A name shaped like a commit hash not looked up yet: git is asked at once.
    CommitFirst,
    /// What the reader says it is, in a popover (not in the code: why; an outside tool: what it is).
    Explain(Ref),
}

pub fn click(signal: &Signal, surface: &str) -> Click {
    click_in(signal, surface, None)
}

/// The pull request or issue a name was found to be, its page known.
fn pull(signal: &Signal, surface: &str) -> Option<Ref> {
    let found = signal.with(|s| s.refs.get(surface).cloned())?;
    (found.kind == "pr" && found.status == "resolved" && found.data.url.as_ref().is_some_and(|u| !u.is_empty())).then_some(found)
}

/// What a click on a link in a reply (message: its hash) does: where the reader placed it there first (open_ref's (a)
/// and (b)), else as click.
pub fn click_in(signal: &Signal, surface: &str, message: Option<&str>) -> Click {
    // (a pull request's drawn as one, whatever the reader made of its words)
    if let Some(pr) = pull(signal, surface) {
        return click_ref(surface, &pr, || signal.open_location(surface, 0));
    }
    let dec = message.and_then(|m| signal.with(|s| s.reader.decision(m, surface).cloned()));
    if let Some(d) = dec {
        if d.verdict == "link"
            && let Some(path) = &d.path
        {
            let full = format!("{}/{path}", signal.root);
            if matches!(d.role.as_deref(), Some("table" | "column")) {
                return Click::Schema;
            }
            if matches!(d.kind.as_deref(), Some("service" | "k8s")) {
                let mut r = Ref::new(surface, d.kind.as_deref().unwrap_or("service"), "resolved");
                r.data.name = Some(surface.to_owned());
                r.data.note = Some(d.note.clone().unwrap_or_default());
                r.locations.push(refs::Loc::new(
                    d.role.as_deref().unwrap_or("definition"),
                    path,
                    d.line,
                ));
                if !r.run_names().is_empty() {
                    return Click::Explain(r);
                }
            }
            return Click::Open {
                path: full,
                line: d.line,
            };
        }
        if d.verdict == "not_in_code" {
            let why = match d.why.as_deref() {
                Some("proposed") => say("references.proposed", &[]),
                Some("external") => say("references.external", &[]),
                Some("elsewhere") => say("references.elsewhere", &[]),
                _ => say("references.not_in_code", &[]),
            };
            let r = if d.why.as_deref() == Some("external") {
                let mut r = Ref::new(surface, "external", "resolved");
                r.data.note = Some(d.note.clone().unwrap_or(why));
                r
            } else {
                let mut r = Ref::new(
                    surface,
                    d.kind
                        .as_deref()
                        .filter(|k| refs::kinds().iter().any(|(x, _, _)| x == k))
                        .unwrap_or("symbol"),
                    "not_found",
                );
                let mut first = why.chars();
                let lower = first
                    .next()
                    .map(|c| c.to_lowercase().collect::<String>())
                    .unwrap_or_default()
                    + first.as_str();
                r.reason = match &d.note {
                    Some(n) => format!("{lower}: {n}"),
                    None => lower,
                };
                r
            };
            return Click::Explain(r);
        }
    }
    let r = signal.with(|s| s.refs.get(surface).cloned());
    if r.as_ref().is_none_or(|r| r.status == "pending") && names::hashlike(surface) {
        return Click::CommitFirst;
    }
    let Some(r) = r else { return Click::Nothing };
    click_ref(surface, &r, || signal.open_location(surface, 0))
}

/// What a name in a reply (message: its hash) copies (markdownview.ref_path): its file, where it goes to one; a pull
/// request's or an issue's page; else the name.
pub fn copied(signal: &Signal, surface: &str, message: Option<&str>) -> crate::links::Copied {
    use crate::links::Copied;
    let at = |path: String, line: Option<i64>| {
        let line = line.and_then(|l| u32::try_from(l).ok());
        Copied::Path(crate::links::path_at_line(std::path::Path::new(&path), line))
    };
    let name = || Copied::Name(surface.to_owned());
    if let Some(url) = pull(signal, surface).and_then(|r| r.data.url) {
        return Copied::Link(url);
    }
    if let Some(d) = message.and_then(|m| signal.with(|s| s.reader.decision(m, surface).cloned())) {
        return match d.path.filter(|p| d.verdict == "link" && !p.is_empty()) {
            Some(path) => at(format!("{}/{path}", signal.root), d.line),
            None => name(),
        };
    }
    let Some(r) = signal.with(|s| s.refs.get(surface).cloned()) else { return name() };
    let picked = r.status == "ambiguous" && r.data.checked.as_deref() == Some("haiku") && r.data.pick.is_some();
    let one = r.status == "resolved" && r.locations.len() == 1
        && matches!(r.kind.as_str(), "file" | "symbol" | "constant" | "config" | "cli" | "k8s");
    match r.locations.first().filter(|l| (picked || one) && l.rev.is_none()).map(|l| signal.locate(l)) {
        Some((full, line, how)) if how != "lost" => at(full, line),
        _ => name(),
    }
}

/// A glossary pick uses the link rules even when the reader is switched off.
/// Load the saved reference and check its location on a worker.
pub enum Destination {
    Kubernetes { context: Option<String>, namespace: Option<String>, resource: String, name: String },
    Context(String),
    Database(crate::db_view::Target),
    ChooseTable(Vec<crate::db_view::Target>),
    Folder(String),
    Link(Click),
    /// Several files of the name, none of them picked.
    Several,
}

/// Where a name of another host's folder opens, by what its host's catalogue says of it (nothing of it is on this
/// machine): a pull request or issue on GitHub, a file or a definition as that host has it, what runs in a cluster or
/// a database there in its view. None: nothing here shows it (a branch).
pub fn destination_there(surface: &str, entry: &super::live::Entry) -> Option<Destination> {
    // (what another host says, so a web page's address and no other)
    let web = |url: &String| url.starts_with("https://") || url.starts_with("http://");
    if let Some(url) = entry.github.as_ref().and_then(|g| g.url.clone()).filter(web) {
        return Some(Destination::Link(Click::Url(url)));
    }
    if entry.kind == "k8s" && entry.hint.as_deref() == Some("context") {
        return Some(Destination::Context(surface.to_owned()));
    }
    let source = entry.sources.first();
    if let Some((_, container)) = source.filter(|(what, _)| what == "Database") {
        return Some(Destination::Database(crate::db_view::Target {
            container: container.to_owned(), database: surface.to_owned(), ..Default::default()
        }));
    }
    if let Some((kind, (cluster, namespace))) = source.and_then(|(what, at)| Some((what.strip_suffix(" running")?, at.split_once(" · ")?))) {
        return Some(Destination::Kubernetes {
            context: Some(cluster.to_owned()), namespace: Some(namespace.to_owned()),
            resource: crate::kube_view::resource_of(kind), name: surface.to_owned(),
        });
    }
    if let Some((database, container)) = source.filter(|(what, _)| what == "Database table")
        .and_then(|(_, at)| at.strip_suffix(')')?.split_once(" ("))
    {
        return Some(Destination::Database(crate::db_view::Target {
            container: container.to_owned(), database: database.to_owned(), table: Some(surface.to_owned()), ..Default::default()
        }));
    }
    let Some(path) = entry.path.clone().filter(|p| !p.is_empty()) else {
        return (entry.kind == "file").then_some(Destination::Several);
    };
    Some(Destination::Link(Click::Open { path, line: entry.line }))
}

#[cfg(test)]
fn destination(folder: &str, surface: &str) -> Destination {
    destination_on(folder, surface, None).1
}

/// Resolve on a worker. A saved table definition may be picked before
/// the first catalogue load, even with both reader switches off.
pub fn destination_on(folder: &str, surface: &str, host: Option<super::live::Host>) -> (super::glossary::Place, Destination) {
    let place = super::glossary::place(folder);
    let result = resolve_at(folder, surface, host, place.clone());
    (place, result)
}

fn resolve_at(folder: &str, surface: &str, host: Option<super::live::Host>, place: super::glossary::Place) -> Destination {
    let root = place.top.clone().unwrap_or_else(|| folder.to_owned());
    let signal = Signal::cached(&place);
    let mut context = None;
    let mut namespace = None;
    let mut cluster_only = false;
    let live = signal.as_ref().and_then(|signal| {
        let state = signal.live.lock().unwrap();
        let entry = &state.entry(surface)?;
        if entry.kind == "k8s" {
            let mut running = entry.sources.iter().filter(|(what, _)| what.ends_with(" running"));
            if let Some((_, at)) = running.next() {
                // A catalogue row can stand for several deployments. Never infer
                // a namespace or cluster from the order the host returned them in.
                if running.all(|(_, other)| other == at) {
                    let (cluster, ns) = at.split_once(" · ").unwrap_or((at, ""));
                    context = (!cluster.is_empty()).then(|| cluster.to_owned());
                    namespace = (!ns.is_empty()).then(|| ns.to_owned());
                }
            } else if entry.hint.as_deref() == Some("context") {
                let key = entry.sources.iter().find(|(_, at)| !at.is_empty())
                    .map_or(surface, |(_, at)| at.as_str());
                let cluster = crate::copy::say("lookup.kubeconfig_cluster", &[]);
                let is_cluster = |e: &super::live::Entry| e.sources.iter().any(|(what, _)| what == &cluster);
                cluster_only = is_cluster(entry) || state.catalogue.as_ref()?.1.get(key).is_some_and(is_cluster);
                if !cluster_only {
                    context = Some(key.to_owned());
                }
            }
        }
        let found = state.databases.found();
        Some(super::live::catalogue_ref(surface, entry, found.tables().find(|t| t.name == surface)))
    });
    let saved = super::glossary::Glossary::new(place.clone()).load(surface).filter(|r| r.found());
    let selected = match live {
        Some(active) => Some(crate::ref_search::preferred_name(saved, active)),
        None => saved,
    };
    let Some(r) = selected else {
        return Destination::Link(Click::Nothing);
    };
    if r.kind == "k8s" && r.status == "resolved" {
        // Only a catalogue result inherits its context and cluster aliases.
        if r.data.catalogue != Some(true) {
            context = None;
            cluster_only = false;
        }
        if cluster_only || r.data.cluster_only == Some(true) {
            let mut r = r;
            r.data.cluster_only = Some(true);
            r.data.context = None;
            return Destination::Link(Click::Explain(r));
        }
        if r.data.catalogue == Some(true)
            && let Some(kind) = r.data.kind.as_deref().filter(|s| !s.is_empty())
            && let Some(name) = r.data.name.clone().filter(|s| !s.is_empty())
        {
            return Destination::Kubernetes { context: context.or(r.data.context), namespace: namespace.or(r.data.namespace),
                resource: crate::kube_view::resource_of(kind), name };
        }
        if let Some(cluster) = context.or(r.data.context.clone()).filter(|s| !s.is_empty()) {
            return Destination::Context(cluster);
        }
    }
    let click = click_ref(surface, &r, || {
        let (path, line, how) = super::locate(&root, r.locations.first()?);
        (how != "lost").then_some((path, line))
    });
    if let Click::Open { path, .. } = &click && std::path::Path::new(path).is_dir() {
        return Destination::Folder(path.clone());
    }
    if matches!(&click, Click::Schema) {
        let mut target = crate::db_view::Target::default();
        if let Some(db) = &r.data.db {
            target.container = db.container.clone();
            target.database = db.database.clone();
            target.table = db.table.clone();
        } else if let Some((table, column)) = db_reference(&r, surface.rsplit('.').next().unwrap_or(surface).to_owned()) {
            target.table = table;
            target.column = column;
        }
        if target.table.is_some() || target.column.is_some() || !target.database.is_empty() {
            let mut signal = signal;
            if r.data.db.is_some() {
                let reader = signal.get_or_insert_with(|| Signal::for_place(folder, place, true));
                if let Some(host) = host { reader.set_host(Some(host)); }
                let present = |db: &super::databases::Database| (target.container.is_empty() || db.container == target.container)
                    && (target.database.is_empty() || db.name == target.database);
                let matches = |t: &&super::live::Table| target.matches_parts(&t.schema, &t.name, t.columns.iter().map(String::as_str));
                // (its own database is all it waits for)
                let found = reader.databases_with(|found| {
                    let mut these = found.databases.iter().filter(|known| present(&known.db)).peekable();
                    these.peek().is_some() && these.all(|known| known.read.is_some())
                });
                let tables: Vec<_> = found.tables_of(present).filter(matches).cloned().collect();
                let unlisted = |db: &super::databases::Database| db.name.is_empty() && db.container == target.container;
                let here = found.databases.iter().find(|known| present(&known.db) || unlisted(&known.db));
                // (one that couldn't be read is opened all the same: it says why)
                if tables.is_empty() && !found.databases.is_empty()
                    && here.is_none_or(|known| target.table.is_some() && matches!(known.read, Some(Ok(_)))) {
                    return Destination::Link(Click::Explain(r));
                }
                return table_choice(target, &tables);
            } else if target.container.is_empty() && target.database.is_empty() && target.schema.is_empty() {
                // Definitions do not name a server. Search every database on the
                // worker (including Arango edge collections), then try the source.
                let reader = signal.get_or_insert_with(|| Signal::for_place(folder, place, true));
                if let Some(host) = host {
                    reader.set_host(Some(host));
                }
                let found = reader.locate_db(target.table.as_deref(), target.column.as_deref());
                if let Some((table, _)) = found {
                    target.container = table.container;
                    target.database = table.database;
                    // Keep the schema open until all equally ranked matches are known.
                    target.table = Some(table.name);
                } else {
                    if let Some(loc) = r.locations.iter().find(|l| matches!(l.role.as_str(), "table" | "column")) {
                        let (path, line, how) = super::locate(&root, loc);
                        if how != "lost" {
                            return Destination::Link(Click::Open { path, line });
                        }
                    }

                    return Destination::Link(Click::Explain(r));
                }
            }
            if let Some(reader) = signal {
                let tables: Vec<_> = reader.databases().tables().cloned().collect();
                return table_choice(target, &tables);
            }
            return Destination::Database(target);
        }
    }
    match click {
        Click::Card | Click::Popover | Click::Schema => Destination::Link(Click::Explain(r)),
        _ => Destination::Link(click),
    }
}

fn table_choice(target: crate::db_view::Target, tables: &[super::live::Table]) -> Destination {
    let mut choices: Vec<crate::db_view::Target> = Vec::new();
    for t in tables {
        if (!target.container.is_empty() && target.container != t.container)
            || (!target.database.is_empty() && target.database != t.database)
            || !target.matches_parts(&t.schema, &t.name, t.columns.iter().map(String::as_str)) {
            continue;
        }
        let choice = crate::db_view::Target {
            container: t.container.clone(), database: t.database.clone(),
            schema: t.schema.clone(), table: Some(t.name.clone()), column: target.column.clone(),
        };
        // Preserve the completed catalogue’s database order. Only ties
        // inside that database need a decision.
        if let Some(first) = choices.first() {
            if first.container != choice.container || first.database != choice.database { break; }
        }
        if !choices.contains(&choice) { choices.push(choice); }
    }
    if choices.len() > 1 { Destination::ChooseTable(choices) }
    else { Destination::Database(choices.pop().unwrap_or(target)) }
}

fn click_ref(surface: &str, r: &Ref, location: impl FnOnce() -> Option<(String, Option<i64>)>) -> Click {
    if r.status == "pending" {
        return Click::Lookup;
    }
    if r.data.db.is_some() {
        return Click::Schema;
    }
    if r.status == "resolved" && matches!(r.kind.as_str(), "commit" | "branch") {
        return git_of(r);
    }
    if r.status == "resolved"
        && r.kind == "pr"
        && let Some(url) = r.data.url.as_deref().filter(|u| !u.is_empty())
    {
        return Click::Url(url.to_owned());
    }
    if r.status == "resolved"
        && (matches!(r.kind.as_str(), "tool" | "subagent" | "skill") || r.data.has_context())
    {
        return Click::Card;
    }
    let defs: Vec<&refs::Loc> = r.locations.iter().filter(|l| l.role != "used").collect();
    let picked = r.status == "ambiguous"
        && r.data.checked.as_deref() == Some("haiku")
        && r.data.has_pick()
        && !r.locations.is_empty();
    if r.kind == "symbol"
        && matches!(r.status.as_str(), "resolved" | "ambiguous")
        && !defs.is_empty()
        && names::span(surface).is_none()
        && (defs.iter().all(|l| l.role == "table" || l.role == "column")
            || (picked && matches!(r.locations[0].role.as_str(), "table" | "column")))
    {
        return Click::Schema;
    }
    let one = r.status == "resolved"
        && matches!(
            r.kind.as_str(),
            "file" | "symbol" | "constant" | "config" | "cli" | "k8s"
        )
        && r.locations.len() == 1
        && !(r.kind == "k8s" && !r.run_names().is_empty());
    if (picked || one)
        && let Some((path, line)) = location()
    {
        return Click::Open { path, line };
    }
    Click::Popover
}

/// A commit or branch on the Git page (show_git_ref): a branch's history, a commit highlighted; another repository's.
pub fn git_of(r: &Ref) -> Click {
    let folder = r.data.repo.clone().filter(|s| !s.is_empty());
    if r.kind == "branch" {
        let rev = r
            .data
            .git_ref
            .as_deref()
            .unwrap_or("")
            .trim_start_matches("refs/heads/")
            .trim_start_matches("refs/remotes/")
            .to_owned();
        Click::Git {
            rev: (!rev.is_empty()).then_some(rev),
            sha: None,
            folder,
        }
    } else {
        Click::Git {
            rev: None,
            sha: r.data.sha.clone().filter(|s| !s.is_empty()),
            folder,
        }
    }
}

/// A name shaped like a commit asked of git at once (open_commit_first): its sha if the repository has it.
pub fn commit_now(signal: &Signal, surface: &str) -> Option<String> {
    crate::side_panel::files::git_out(
        &signal.root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{surface}^{{commit}}"),
        ],
    )
    .filter(|s| !s.is_empty())
}

/// What hovering a link lights (hover_link): a resolved commit's or branch's row on the Git page.
pub fn hover(signal: &Signal, surface: &str) -> Option<crate::side_panel::git::GitRef> {
    use crate::side_panel::git::GitRef;
    let r = signal.with(|s| s.refs.get(surface).cloned())?;
    if r.status != "resolved" || !matches!(r.kind.as_str(), "commit" | "branch") {
        return None;
    }
    let repo = r.data.repo.clone().filter(|s| !s.is_empty());
    match git_of(&r) {
        Click::Git {
            rev: Some(name), ..
        } => Some(GitRef::Branch { name, repo }),
        Click::Git { sha: Some(sha), .. } => Some(GitRef::Commit { sha, repo }),
        _ => None,
    }
}

/// The lookup popover's state for a name (lookup_pending): Looking it up… (busy), Found (Open), or Not found (Try
/// Again); its title's kind once known.
#[derive(Clone, Debug, PartialEq)]
pub struct Lookup {
    pub title: String,
    pub status: String,
    pub busy: bool,
    /// The button: (its label, whether it opens: else it searches again).
    pub action: Option<(String, bool)>,
}

pub fn lookup(signal: &Signal, surface: &str) -> Lookup {
    let r = signal.with(|s| s.refs.get(surface).cloned());
    let name = tt(surface);
    match r {
        None => Lookup {
            title: name,
            status: say("lookup.looking_it_up", &[]),
            busy: true,
            action: None,
        },
        Some(r) if r.status == "pending" => Lookup {
            title: name,
            status: say("lookup.looking_it_up", &[]),
            busy: true,
            action: None,
        },
        Some(r) => {
            let title = format!(
                "{}{name}",
                r.kind_label()
                    .map(|k| format!("<span alpha=\"65%\">{}</span>  ", esc(&k)))
                    .unwrap_or_default()
            );
            if r.status == "not_found" {
                Lookup {
                    title,
                    status: say(
                        "signal.status_not_found",
                        &[("reason", r.reason.clone().into())],
                    ),
                    busy: false,
                    action: Some((say("common.try_again", &[]), false)),
                }
            } else {
                Lookup {
                    title,
                    status: say("signal.found", &[("status", r.status_text().into())]),
                    busy: false,
                    action: Some((say("common.open", &[]), true)),
                }
            }
        }
    }
}

// ----------------------------------------------------------------------------------------- markup as runs --

/// A stretch of a markup line as GPUI draws it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub mono: bool,
    pub alpha: f32,
    pub link: Option<String>,
}

/// A line of the markup this module writes, as runs (only <b>, <tt>, <a href>, <span alpha> and the entities).
pub fn runs(markup: &str) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut stack: Vec<(String, Option<String>)> = Vec::new();
    let mut rest = markup;
    let unescape = |t: &str| {
        t.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&amp;", "&")
    };
    let style = |stack: &[(String, Option<String>)]| {
        let mut r = Run {
            alpha: 1.,
            ..Run::default()
        };
        for (tag, value) in stack {
            match tag.as_str() {
                "b" => r.bold = true,
                "tt" => r.mono = true,
                "a" => r.link = value.clone(),
                "span" => {
                    if let Some(v) = value {
                        r.alpha *= v.trim_end_matches('%').parse::<f32>().unwrap_or(100.) / 100.;
                    }
                }
                _ => {}
            }
        }
        r
    };
    while !rest.is_empty() {
        match rest.find('<') {
            Some(0) => {
                let end = rest.find('>').unwrap_or(rest.len() - 1);
                let tag = &rest[1..end];
                if let Some(name) = tag.strip_prefix('/') {
                    if let Some(i) = stack.iter().rposition(|(t, _)| t == name) {
                        stack.truncate(i);
                    }
                } else {
                    let name = tag.split_whitespace().next().unwrap_or("").to_owned();
                    let value = tag
                        .split_once('"')
                        .and_then(|(_, v)| v.split_once('"'))
                        .map(|(v, _)| unescape(v));
                    stack.push((name, value));
                }
                rest = &rest[(end + 1).min(rest.len())..];
            }
            found => {
                let end = found.unwrap_or(rest.len());
                let mut run = style(&stack);
                run.text = unescape(&rest[..end]);
                out.push(run);
                rest = &rest[end..];
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{super::databases::Scan, *};

    #[test]
    fn glossary_destinations_follow_links_and_filter_running_objects() {
        use crate::side_panel::signal::glossary::{Glossary, place};
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        let mut glossary = Glossary::new(place(folder));
        let path = dir.path().join("queue.rs");
        std::fs::write(&path, "fn run() {}").unwrap();
        let mut code = Ref::new("run", "symbol", "resolved");
        code.locations.push(refs::Loc::new("definition", "queue.rs", Some(1)));
        glossary.save(&code, true, None);
        let mut config = Ref::new("config", "k8s", "resolved");
        config.data.kind = Some("ConfigMap".into());
        config.data.name = Some("config".into());
        config.locations.push(refs::Loc::new("definition", "queue.rs", Some(1)));
        glossary.save(&config, true, None);
        let mut manifest = Ref::new("batch", "k8s", "resolved");
        manifest.locations.push(refs::Loc::new("definition", "queue.rs", Some(1)));
        glossary.save(&manifest, true, None);
        drop(glossary);
        let signal = Signal::for_folder(folder, true);
        let entry = crate::side_panel::signal::live::Entry {
            kind: "k8s".into(), sources: vec![("Deployment running".into(), "cluster · shop".into())],
            ..Default::default()
        };
        signal.live.lock().unwrap().catalogue = Some((std::time::Instant::now(), [("queue-worker".into(), entry.clone()), ("batch".into(), entry)].into()));
        let rows = crate::ref_search::palette_names(folder, "local");
        assert!(rows.iter().any(|r| r.surface == "queue-worker"));
        assert_eq!(rows.iter().filter(|r| r.surface == "batch").count(), 1);
        assert!(matches!(destination(folder, "batch"), Destination::Kubernetes { .. }));
        assert!(matches!(destination(folder, "config"), Destination::Link(Click::Open { .. })));
        assert!(matches!(destination(folder, "run"), Destination::Link(Click::Open { path: p, line: Some(1) })
            if std::fs::canonicalize(&p).unwrap() == path.canonicalize().unwrap()));
        assert!(matches!(destination(folder, "queue-worker"), Destination::Kubernetes { resource, name, context, namespace }
            if context.as_deref() == Some("cluster") && namespace.as_deref() == Some("shop") && resource == "deployments" && name == "queue-worker"));
        std::fs::remove_file(path).unwrap();
        assert!(matches!(destination(folder, "run"), Destination::Link(Click::Explain(_))));
    }

    #[test]
    fn palette_preserves_choices_and_cards_without_links() {
        use super::super::glossary::{Glossary, place};
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        let mut glossary = Glossary::new(place(folder));
        let mut choices = Ref::new("parse", "symbol", "ambiguous");
        for file in ["left.rs", "right.rs"] {
            std::fs::write(dir.path().join(file), "fn parse() {}").unwrap();
            choices.locations.push(refs::Loc::new("definition", file, Some(1)));
        }
        glossary.save(&choices, true, None);
        for kind in ["tool", "skill", "pr"] {
            let mut r = Ref::new(kind, kind, "resolved");
            r.data.description = Some("Check the station sources".into());
            glossary.save(&r, true, None);
        }
        drop(glossary);
        for name in ["parse", "tool", "skill", "pr"] {
            let Destination::Link(Click::Explain(r)) = destination(folder, name) else { panic!("{name} lost its card") };
            if name == "parse" {
                let card = card_of(&r, folder);
                assert_eq!(card.places.len(), 2);
                assert_eq!(card.status_line.as_deref(), Some("2 matches."));
            } else if matches!(name, "skill" | "tool") {
                assert!(card_of(&r, folder).facts.iter().any(|f| f.contains("Check the station sources")));
            }
            assert_eq!(card_of(&r, folder).surface, name);
        }
        assert!(matches!(destination(folder, "absent"), Destination::Link(Click::Nothing)));
    }

    #[test]
    fn cached_table_does_not_replace_a_different_kind() {
        use super::super::live::{Entry, Table, catalogue_ref};
        let tables = [Table { container: "pg".into(), engine: "postgres".into(), database: "shop".into(),
            schema: "sales".into(), name: "payments".into(), columns: vec![] }];
        for kind in ["k8s", "file", "branch"] {
            let item = catalogue_ref("payments", &Entry { kind: kind.into(), ..Default::default() }, tables.first());
            assert_eq!(item.kind, kind);
            assert!(item.data.db.is_none());
        }
    }

    #[test]
    fn multiple_workloads_do_not_select_an_arbitrary_namespace() {
        use super::super::live::Entry;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        let signal = Signal::for_folder(folder, true);
        let entry = Entry { kind: "k8s".into(), sources: ["studio · shop", "studio · archive"]
            .map(|at| ("Deployment running".into(), at.into())).into(), ..Default::default() };
        signal.live.lock().unwrap().catalogue = Some((std::time::Instant::now(), [("payments".into(), entry)].into()));
        assert!(matches!(destination(folder, "payments"), Destination::Kubernetes { context: None, namespace: None, .. }));
    }

    #[test]
    fn palette_definition_in_a_subfolder_uses_checkout_paths() {
        use super::super::glossary::{Glossary, place};
        let dir = tempfile::tempdir().unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(dir.path()).status().unwrap().success());
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let folder = sub.to_str().unwrap();
        let file = dir.path().join("schema.sql");
        std::fs::write(&file, "create table alerts (id int);").unwrap();
        let mut r = Ref::new("alerts", "symbol", "resolved");
        r.locations.push(refs::Loc::new("table", "schema.sql", Some(1)));
        r.data.db = Some(refs::RefDb { table: Some("alerts".into()), database: "shop".into(),
            container: "store".into(), ..Default::default() });
        Glossary::new(place(folder)).save(&r, true, None);
        let reader = Signal::for_folder(folder, true);
        reader.live.lock().unwrap().databases = Scan::of([("store", "shop", Some(Ok(vec![])))]);
        let (place, Destination::Link(Click::Explain(card))) = destination_on(folder, "alerts", None)
            else { panic!("expected a definition") };
        let (path, _, how) = super::super::locate(place.top.as_deref().unwrap(), &card.locations[0]);
        assert_ne!(how, "lost");
        assert_eq!(std::path::Path::new(&path), file.canonicalize().unwrap());
    }

    #[test]
    fn context_alias_does_not_replace_a_saved_manifest() {
        use super::super::{glossary::{Glossary, place}, live::Entry};
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        std::fs::write(dir.path().join("lab.yaml"), "kind: Deployment").unwrap();
        let mut r = Ref::new("lab", "k8s", "resolved");
        r.locations.push(refs::Loc::new("manifest", "lab.yaml", Some(1)));
        Glossary::new(place(folder)).save(&r, true, None);
        let signal = Signal::for_folder(folder, true);
        let entry = Entry { kind: "k8s".into(), hint: Some("context".into()), ..Default::default() };
        signal.live.lock().unwrap().catalogue = Some((std::time::Instant::now(), [("lab".into(),entry)].into()));
        assert!(matches!(destination(folder, "lab"), Destination::Link(Click::Open { path, .. }) if path.ends_with("lab.yaml")));
    }

    #[test]
    fn table_definition_uses_live_edge_collection_else_its_source() {
        use super::super::{glossary::{Glossary, place}, live::Table};
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        std::fs::write(dir.path().join("schema.sql"), "create table user (id int);").unwrap();
        let mut glossary = Glossary::new(place(folder));
        let mut r = Ref::new("user", "symbol", "resolved");
        r.locations.push(refs::Loc::new("table", "schema.sql", Some(1)));
        glossary.save(&r, true, None);
        drop(glossary);
        assert!(Signal::cached(&place(folder)).is_none());
        assert!(matches!(destination(folder, "user"), Destination::Link(Click::Open { line: Some(1), .. })));
        let signal = Signal::cached(&place(folder)).expect("cold palette lookup starts a halted reader");
        assert!(signal.halted());
        {
            let mut state = signal.live.lock().unwrap();
            state.databases = Scan::of([]);
        }
        assert!(matches!(destination(folder, "user"), Destination::Link(Click::Open { line: Some(1), .. })));
        std::fs::remove_file(dir.path().join("schema.sql")).unwrap();
        assert!(matches!(destination(folder, "user"), Destination::Link(Click::Explain(r))
            if r.locations[0].role == "table"));
        let table = Table { container: "graph".into(), engine: "arango".into(), database: "shop".into(),
            schema: "".into(), name: "e_user".into(), columns: vec![] };
        signal.live.lock().unwrap().databases = Scan::of([("graph", "shop", Some(Ok(vec![table])))]);
        assert!(matches!(destination(folder, "user"), Destination::Database(t)
            if t.container == "graph" && t.table.as_deref() == Some("e_user")));
    }

    #[test]
    fn equal_table_names_use_database_order_then_offer_schema_choices() {
        let row = |db: &str, schema: &str| super::super::live::Table {
            container: "host".into(), engine: "postgres".into(), database: db.into(),
            schema: schema.into(), name: "user".into(), columns: vec![],
        };
        let mut target = crate::db_view::Target { table: Some("user".into()), ..Default::default() };
        let tables = [row("a","sales"), row("b","one"), row("b","two")];
        assert!(matches!(table_choice(target.clone(), &tables), Destination::Database(t) if t.database == "a"));
        target.database = "b".into();
        assert!(matches!(table_choice(target, &tables), Destination::ChooseTable(ts) if ts.len() == 2));
    }

    #[test]
    fn cluster_without_a_context_stays_a_reference() {
        use super::super::live::Entry;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        let signal = Signal::for_folder(folder, true);
        let cluster = Entry { kind: "k8s".into(), hint: Some("context".into()),
            sources: vec![(crate::copy::say("lookup.kubeconfig_cluster", &[]), String::new())], ..Default::default() };
        let alias = Entry { kind: "k8s".into(), hint: Some("context".into()),
            sources: vec![("EKS".into(), "lab".into())], ..Default::default() };
        signal.live.lock().unwrap().catalogue = Some((std::time::Instant::now(),
            [("lab".into(), cluster), ("short".into(), alias)].into()));
        for name in ["lab", "short"] {
            assert!(matches!(destination(folder, name), Destination::Link(Click::Explain(r))
                if r.data.cluster_only == Some(true) && r.data.context.is_none()));
        }
    }

    #[test]
    fn palette_opens_catalogued_context_and_table_in_their_viewers() {
        use super::super::live::{Entry, Table};
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        let signal = Signal::for_folder(folder, true);
        let now = std::time::Instant::now();
        let context = Entry {
            kind: "k8s".into(), hint: Some("context".into()),
            sources: vec![("Cluster".into(), "kind-studio".into())], ..Default::default()
        };
        let table = Table { container: "pg".into(), engine: "postgres".into(), database: "shop".into(),
            schema: "sales".into(), name: "orders".into(), columns: vec!["id".into()] };
        {
            let mut state = signal.live.lock().unwrap();
            state.catalogue = Some((now, [("studio".into(), context), ("orders".into(), Entry {
                kind: "symbol".into(), ..Default::default()
            })].into()));
            state.databases = Scan::of([("pg", "shop", Some(Ok(vec![table])))]);
        }
        let rows = crate::ref_search::palette_names(folder, "local");
        assert!(rows.iter().any(|r| r.surface == "orders"));
        assert!(rows.iter().any(|r| r.surface == "studio"));
        assert!(matches!(destination(folder, "studio"), Destination::Context(name) if name == "kind-studio"));
        assert!(matches!(destination(folder, "orders"), Destination::Database(t)
            if t.container == "pg" && t.database == "shop" && t.schema == "sales" && t.table.as_deref() == Some("orders")));
    }

    #[test]
    fn record_viewers_resolve_saved_names_without_a_reader() {
        use super::super::glossary::{Glossary, place};
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        let mut glossary = Glossary::new(place(folder));
        std::fs::create_dir(dir.path().join("docs")).unwrap();
        let mut docs = Ref::new("docs", "file", "resolved");
        docs.locations.push(refs::Loc::new("file", "docs", None));
        let mut branch = Ref::new("rainfall", "branch", "resolved");
        branch.data.git_ref = Some("refs/heads/rainfall".into());
        let mut table = Ref::new("orders", "symbol", "resolved");
        table.data.db = Some(refs::RefDb { table: Some("orders".into()), database: "shop".into(), container: "store".into(), ..Default::default() });
        let mut issue = Ref::new("#42", "pr", "resolved");
        issue.data.url = Some("https://example.org/issues/42".into());
        table.locations.push(refs::Loc::new("table","schema.sql",Some(2)));
        for r in [docs, branch, table, issue] { glossary.save(&r, true, None); }
        drop(glossary);
        assert!(matches!(destination(folder, "docs"), Destination::Folder(path) if path.ends_with("/docs")));
        assert!(matches!(destination(folder, "rainfall"), Destination::Link(Click::Git { rev: Some(r), .. }) if r == "rainfall"));
        assert!(matches!(destination(folder, "#42"), Destination::Link(Click::Url(url)) if url.ends_with("/42")));
        assert!(matches!(destination(folder, "orders"), Destination::Database(t)
            if t.container == "store" && t.database == "shop" && t.table.as_deref() == Some("orders")));
        let reader = Signal::for_folder(folder, true);
        reader.live.lock().unwrap().databases = Scan::of([("other", "other", Some(Ok(vec![])))]);
        let Destination::Link(Click::Explain(r)) = destination(folder, "orders") else { panic!("missing definition") };
        let card = card_of(&r, folder);
        assert_eq!(card.places.len(), 1);
    }

    #[test]
    fn markup_runs() {
        let r = runs(
            "<span alpha=\"65%\">Env var</span>  <tt>A&amp;B</tt> <a href=\"https://x\">GitHub ↗</a>",
        );
        assert_eq!(r[0].text, "Env var");
        assert!((r[0].alpha - 0.65).abs() < 0.01);
        assert!(r[2].mono && r[2].text == "A&B");
        assert_eq!(r[4].link.as_deref(), Some("https://x"));
    }

    #[test]
    fn a_card_says_what_its_icon_doesnt() {
        let mut r = Ref::new("a1b2c3d", "commit", "resolved");
        r.data.subject = Some("Add notes".into());
        r.data.rewritten = Some(true);
        let c = card_of(&r, "/r");
        assert!(c.status_line.is_none() && c.git);
        assert!(c.facts[0].contains("Add notes"));
        let mut e = Ref::new("X_Y", "env", "stale");
        let mut l = refs::Loc::new("read", "a/b.py", Some(3));
        l.snippet = Some("x".into());
        e.locations.push(l);
        let c = card_of(&e, "/r");
        assert!(c.stale && c.places.len() == 2 && c.places[1].as_it_was);
        assert_eq!(c.places[0].name, "b.py:3");
        assert_eq!(c.places[0].where_, "a");
    }
}

impl Signal {
    pub(crate) fn palette_refs(&self) -> Vec<(Ref, super::live::Entry)> {
        use super::live::catalogue_ref;
        let state = self.live.lock().unwrap();
        let (entries, found) = (state.names(), state.databases.found());
        let mut by_name = std::collections::BTreeMap::new();
        found.tables().for_each(|t| { by_name.entry(t.name.as_str()).or_insert(t); });
        entries.iter().filter_map(|(name, entry)| {
            let table = by_name.get(name.as_str()).copied();
            (table.is_some() || matches!(entry.kind.as_str(), "k8s" | "file" | "branch" | "issue" | "pr"))
                .then(|| (catalogue_ref(name, entry, table), entry.clone()))
        }).collect()
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn catalogue_without_databases_keeps_non_table_picks() {
    let dir = tempfile::tempdir().unwrap();
    let reader = Signal::for_folder(dir.path().to_str().unwrap(), true);
    let entries = ["k8s", "branch", "issue"].into_iter().map(|kind| {
        (kind.to_owned(), super::live::Entry { kind: kind.into(), ..Default::default() })
    }).collect();
    reader.live.lock().unwrap().catalogue = Some((std::time::Instant::now(), entries));
    assert_eq!(reader.palette_refs().len(), 3);
}
