//! What the Signal page, a name's card and its popovers show (sidepanel.SignalPage, refpopovers.RefPopover and
//! LookupPopover), and what a click or a hover on a link does (windowsignal.open_ref, hover_link): worked out once
//! here, drawn by both frontends. Rich lines are Pango markup (<b>, <tt>, <a href>, <span alpha>), which gtk-rs draws
//! as it is and GPUI reads with runs().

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
                || r.flag("plain")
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
    /// The version read when it was looked up, a stale name's ("As it was").
    pub as_it_was: bool,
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
        let name = if r.str("tool").is_empty() {
            r.canonical.clone()
        } else {
            r.str("tool").to_owned()
        };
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
                        if d.get("built_in").and_then(Value::as_bool) == Some(true) {
                            "built in"
                        } else {
                            "defined here"
                        }
                    )
                })
                .collect();
            card.kinds_line = Some(format!("Subagent types: {}", types.join(", ")));
        }
        if name == "Skill" && !signal.agents.skills.is_empty() {
            card.kinds_line = Some(format!(
                "Skills: {}",
                signal.agents.skill_names().join(", ")
            ));
        }
    }
    Some(card)
}

/// The database a table's or column's link opens (windowsignal.db_target): (table, column), or None if it isn't one.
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
    if r.status == "pending" || r.flag("context") {
        return None;
    }
    if let Some(live) = r.data.get("db").and_then(Value::as_object) {
        return live
            .get("table")
            .and_then(Value::as_str)
            .map(|t| (Some(t.to_owned()), None));
    }
    let defs: Vec<&refs::Loc> = r.locations.iter().filter(|l| l.role != "used").collect();
    if !(r.kind == "symbol"
        && matches!(r.status.as_str(), "resolved" | "ambiguous")
        && !defs.is_empty()
        && names::span(surface).is_none()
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
        ) || r.flag("context"));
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
                kind: "As it was".into(),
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
            .get("input")
            .and_then(Value::as_array)
            .map(|fields| {
                fields
                    .iter()
                    .map(|f| {
                        (
                            f.get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            f.get("type")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .chars()
                                .take(200)
                                .collect(),
                            f.get("required").and_then(Value::as_bool).unwrap_or(false),
                            f.get("doc")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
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
        kube_context: (r.kind == "k8s" && r.flag("context") && !r.flag("cluster_only"))
            .then(|| r.str("context").to_owned()),
        schema: r
            .locations
            .iter()
            .any(|l| l.role == "table" || l.role == "column"),
        again_tip: if matches!(r.status.as_str(), "not_found" | "stale") {
            say("common.try_again", &[])
        } else {
            say("signal.search_again_one", &[])
        },
        output: r
            .data
            .get("output_text")
            .and_then(Value::as_str)
            .map(str::to_owned),
        inputs,
        called: None,
        kinds_line: None,
    }
}

/// Lines of markup about a commit, branch or pull request, a tool, subagent type or skill, a kubeconfig context or a
/// Kubernetes object (SignalPage.facts).
pub fn facts(r: &Ref) -> Vec<String> {
    let d = &r.data;
    let s = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let n = |k: &str| d.get(k).and_then(Value::as_i64).unwrap_or(0);
    let link = |url: &str, text: &str| format!("<a href=\"{}\">{}</a>", esc(url), esc(text));
    let dim = |text: &str| format!("<span alpha=\"70%\">{}</span>", esc(text));
    let mut out = Vec::new();
    if r.status != "resolved" {
        return out;
    }
    match r.kind.as_str() {
        "tool" => {
            if !s("description").is_empty() {
                out.push(esc(&s("description")));
            }
            if let Some(asks) = d.get("permission").and_then(Value::as_bool) {
                out.push(say(
                    if asks {
                        "signal_card.asks_yes"
                    } else {
                        "signal_card.asks_no"
                    },
                    &[],
                ));
            }
            if s("source") == "anthropic" {
                let mut where_ = say("signal_card.claude_code", &[("version", s("cli").into())])
                    .trim()
                    .to_owned();
                if !s("sdk").is_empty() && d.contains_key("input") {
                    where_ += &say("signal_card.sdk_types", &[("version", s("sdk").into())]);
                }
                let docs = format!(
                    "https://code.claude.com/docs/en/tools-reference{}",
                    if s("anchor").is_empty() {
                        String::new()
                    } else {
                        format!("#{}", s("anchor"))
                    }
                );
                out.push(format!(
                    "{} · </span>{}",
                    dim(&where_).trim_end_matches("</span>"),
                    link(&docs, &say("signal_card.docs", &[]))
                ));
            } else if s("source") == "mcp" {
                out.push(dim(&say(
                    "signal_card.from_mcp",
                    &[("server", s("server").into())],
                )));
            } else {
                out.push(dim(&say("signal_card.no_schema", &[])));
            }
            return out;
        }
        "subagent" | "skill" => {
            if !s("description").is_empty() {
                out.push(esc(&s("description")));
            }
            for (key, label) in [
                ("model", say("common.model", &[])),
                ("tools", say("lookup.tools", &[])),
            ] {
                if !s(key).is_empty() {
                    out.push(format!("{label}: {}", tt(&s(key))));
                }
            }
            if r.flag("built_in") {
                out.push(dim(&say("signal_card.built_in", &[])));
            }
            return out;
        }
        _ => {}
    }
    if r.kind == "k8s" && !s("kind").is_empty() {
        out.push(format!(
            "<b>{}</b> {}{}",
            esc(&s("kind")),
            tt(&s("name")),
            if s("namespace").is_empty() {
                String::new()
            } else {
                esc(&say(
                    "signal_card.in_namespace",
                    &[("namespace", "\0".into())],
                ))
                .replace('\0', &tt(&s("namespace")))
            }
        ));
        if !s("how").is_empty() {
            out.push(dim(&s("how")));
        }
        return out;
    }
    match r.kind.as_str() {
        "commit" => {
            out.push(format!("<b>{}</b>", esc(&s("subject"))));
            if !s("range").is_empty() {
                out.push(esc(&say(
                    "signal_card.commits_range",
                    &[
                        ("n", n("count").into()),
                        (
                            "from",
                            s("range").chars().take(9).collect::<String>().into(),
                        ),
                        ("to", s("sha").chars().take(9).collect::<String>().into()),
                    ],
                )));
            }
            if !s("repo").is_empty() {
                out.push(
                    esc(&say("signal_card.in_repo", &[("repo", "\0".into())]))
                        .replace('\0', &tt(&s("repo"))),
                );
            }
            out.push(format!(
                "{} · {}",
                esc(&s("author")),
                esc(&refs::date(d.get("date").and_then(Value::as_str)))
            ));
            out.push(esc(&say(
                "signal_card.changed",
                &[
                    ("added", n("added").into()),
                    ("removed", n("removed").into()),
                    ("n", n("files").into()),
                ],
            )));
            out.push(if s("url").is_empty() {
                esc(&say("signal_card.local_only", &[]))
            } else {
                link(&s("url"), &say("signal_card.open_github", &[]))
            });
            if r.flag("rewritten") {
                let rep = if s("successor").is_empty() {
                    String::new()
                } else {
                    esc(&say("signal_card.replaced_by", &[("sha", "\0".into())])).replace(
                        '\0',
                        &tt(&s("successor").chars().take(9).collect::<String>()),
                    )
                };
                out.push(esc(&say("signal_card.rewritten", &[])) + &rep);
            } else {
                let on: Vec<String> = ["branches", "remotes"]
                    .iter()
                    .flat_map(|k| {
                        d.get(*k)
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                    })
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
                if !on.is_empty() {
                    let first: Vec<String> = on.iter().take(8).cloned().collect();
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
            out.push(format!("<b>{}</b>", esc(&s("subject"))));
            out.push(
                esc(&say(
                    "signal_card.last_commit",
                    &[
                        (
                            "date",
                            refs::date(d.get("date").and_then(Value::as_str)).into(),
                        ),
                        ("sha", "\0".into()),
                    ],
                ))
                .replace('\0', &tt(&s("sha").chars().take(9).collect::<String>())),
            );
            if d.contains_key("ahead") {
                out.push(esc(&say(
                    "signal_card.ahead_behind",
                    &[
                        ("ahead", n("ahead").into()),
                        ("behind", n("behind").into()),
                        ("base", s("base").into()),
                    ],
                )));
            }
            if !s("upstream").is_empty() {
                out.push(esc(&say(
                    "signal_card.tracks",
                    &[("upstream", s("upstream").into())],
                )));
            }
            out.push(if s("url").is_empty() {
                esc(&say("signal_card.not_pushed", &[]))
            } else {
                link(&s("url"), &say("signal_card.open_github", &[]))
            });
        }
        "pr" => {
            let title = if s("title").is_empty() {
                format!("#{}", n("number"))
            } else {
                s("title")
            };
            out.push(format!("<b>{}</b>", esc(&title)));
            if !s("url").is_empty() {
                out.push(link(&s("url"), &say("signal_card.open_github", &[])));
            }
        }
        _ => {}
    }
    if matches!(r.kind.as_str(), "commit" | "branch")
        && let Some(prs) = d.get("prs").and_then(Value::as_array)
    {
        if prs.is_empty() {
            out.push(say("signal_card.no_prs", &[]));
        } else {
            out.push(format!("<b>{}</b>", esc(&say("lookup.pull_requests", &[]))));
            for p in prs {
                let ps = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
                let when = if ps("merged").is_empty() {
                    format!(
                        "{}, {}",
                        ps("state"),
                        say(
                            "signal_card.opened",
                            &[("date", refs::date(Some(&ps("created"))).into())]
                        )
                    )
                } else {
                    say(
                        "signal_card.merged",
                        &[("date", refs::date(Some(&ps("merged"))).into())],
                    )
                };
                out.push(format!(
                    "{} {} ({})",
                    link(
                        &ps("url"),
                        &format!(
                            "#{}",
                            p.get("number").map(|v| v.to_string()).unwrap_or_default()
                        )
                    ),
                    esc(&ps("title")),
                    esc(&when)
                ));
            }
        }
    }
    out
}

// --------------------------------------------------------------------------------------- what a click does --

/// What a click on a Signal link does (windowsignal.open_ref), in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Click {
    /// Nothing to do (an unknown name).
    Nothing,
    /// The file at its line (a code tab in the Python app).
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

/// What a click on a link in a reply (message: its hash) does: where the reader placed it there first (open_ref's (a)
/// and (b)), else as click.
pub fn click_in(signal: &Signal, surface: &str, message: Option<&str>) -> Click {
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
                r.data.insert("name".into(), surface.into());
                r.data
                    .insert("note".into(), d.note.clone().unwrap_or_default().into());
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
                r.data
                    .insert("note".into(), d.note.clone().unwrap_or(why).into());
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
    if r.status == "pending" {
        return Click::Lookup;
    }
    if r.flag("db") {
        return Click::Schema;
    }
    if r.status == "resolved" && matches!(r.kind.as_str(), "commit" | "branch") {
        return git_of(&r);
    }
    if r.status == "resolved" && r.kind == "pr" && !r.str("url").is_empty() {
        return Click::Url(r.str("url").to_owned());
    }
    if r.status == "resolved"
        && (matches!(r.kind.as_str(), "tool" | "subagent" | "skill") || r.flag("context"))
    {
        return Click::Card;
    }
    let defs: Vec<&refs::Loc> = r.locations.iter().filter(|l| l.role != "used").collect();
    let picked = r.status == "ambiguous"
        && r.str("checked") == "haiku"
        && r.flag("pick")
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
        && let Some((path, line)) = signal.open_location(surface, 0)
    {
        return Click::Open { path, line };
    }
    Click::Popover
}

/// A commit or branch on the Git page (show_git_ref): a branch's history, a commit highlighted; another repository's.
pub fn git_of(r: &Ref) -> Click {
    let folder = (!r.str("repo").is_empty()).then(|| r.str("repo").to_owned());
    if r.kind == "branch" {
        let rev = r
            .str("ref")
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
            sha: (!r.str("sha").is_empty()).then(|| r.str("sha").to_owned()),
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
    let repo = (!r.str("repo").is_empty()).then(|| r.str("repo").to_owned());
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
    use super::*;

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
        r.data.insert("subject".into(), "Add notes".into());
        r.data.insert("rewritten".into(), true.into());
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
