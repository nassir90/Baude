//! The Kubernetes view's Home (kubehome.KubeHome), as both frontends lay it out: the whole stack's CPU and memory as
//! the host adds them up (KubeSummary): each a card of Requested, Used and Limits bars against what the nodes can give
//! pods (allocatable), with how they went (a spark of the host's history); then the same by namespace, and by node on
//! a cluster of more than one, each a table sorted by any column, its first `shown` rows and an "Other (n)" row.

use serde_json::Value;

use crate::{
    copy::say,
    kube::{fmt_bytes, fmt_cores},
};

/// The bars' measures: (copy key, the use's field).
pub const MEASURES: [(&str, &str); 3] = [
    ("requested", "requests"),
    ("used", "used"),
    ("limits", "limits"),
];

/// A history scaled to allocatable from a quarter of it; to its own peak again below a fifth.
const SPARK_FULL: f64 = 0.25;
const SPARK_OWN: f64 = 0.2;

/// The value a history's top stands for, and whether that's allocatable (spark_top).
pub fn spark_top(peak: f64, allocatable: Option<f64>, full: bool) -> (f64, bool) {
    if let Some(a) = allocatable.filter(|a| *a > 0.)
        && peak >= a * if full { SPARK_OWN } else { SPARK_FULL }
    {
        return (peak.max(a) * 1.08, true);
    }
    let top = peak * 1.15;
    (if top == 0. { 1. } else { top }, false)
}

/// A measure's bar: its parts as fractions of the track (the card's scale).
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub label: String,
    pub tip: String,
    /// The fill up to allocatable, and the part past it (in orange).
    pub fill: f64,
    pub over: f64,
    /// A tick at allocatable, when the scale goes past it.
    pub tick: Option<f64>,
    pub amount: String,
    pub share: String,
    /// The fill's class: kube-requested, kube-used, kube-limits.
    pub tone: &'static str,
}

/// A spark's lines and levels, as fractions: x from the left (0..1), y from the bottom (0..1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spark {
    /// Used (solid, the used bar's colour) and requested (dashed, the accent): each a list of runs of points (a gap
    /// between samples further apart than two periods).
    pub used: Vec<Vec<(f64, f64)>>,
    pub requested: Vec<Vec<(f64, f64)>>,
    /// Allocatable (dashed, the text's colour) and limits (dashed, the limits bar's), while they're in view.
    pub allocatable: Option<f64>,
    pub limits: Option<f64>,
    /// The samples (at, used, requested), for the tooltip at the pointer.
    pub samples: Vec<(f64, Option<f64>, Option<f64>)>,
    pub minutes: f64,
    pub every: f64,
    pub memory: bool,
}

impl Spark {
    /// Nothing is drawn with fewer than two samples.
    /// Nothing is drawn with fewer than two samples of either line (KubeSpark._lines).
    pub fn drawn(&self) -> bool {
        let points = |runs: &Vec<Vec<(f64, f64)>>| runs.iter().map(Vec::len).sum::<usize>();
        points(&self.used) >= 2 || points(&self.requested) >= 2
    }

    /// The sample nearest x (0..1 across), unless that's in a gap; its tooltip (spark_values).
    pub fn at(
        &self,
        x: f64,
        limits: Option<f64>,
        allocatable: Option<f64>,
    ) -> Option<(usize, String)> {
        let last = self.samples.last()?.0;
        let at = last - 60. * self.minutes * (1. - x);
        let (i, s) = self
            .samples
            .iter()
            .enumerate()
            .filter(|(_, s)| s.1.is_some() || s.2.is_some())
            .min_by(|a, b| (a.1.0 - at).abs().total_cmp(&(b.1.0 - at).abs()))?;
        if (s.0 - at).abs() > 2. * self.every {
            return None;
        }
        let f = |n: Option<f64>| {
            if self.memory {
                fmt_bytes(n)
            } else {
                fmt_cores(n)
            }
        };
        let when = jiff::Timestamp::from_millisecond((s.0 * 1000.) as i64)
            .map(|t| {
                t.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%H:%M:%S")
                    .to_string()
            })
            .unwrap_or_default();
        Some((
            i,
            [
                when,
                format!("{}  {}", say("kube.used", &[]), f(s.1)),
                format!("{}  {}", say("kube.requested", &[]), f(s.2)),
                format!("{}  {}", say("kube.limits", &[]), f(limits)),
                format!("{}  {}", say("kube.allocatable", &[]), f(allocatable)),
            ]
            .join("\n"),
        ))
    }

    /// x (0..1) of a sample's time.
    pub fn x(&self, at: f64) -> f64 {
        let last = self.samples.last().map_or(at, |s| s.0);
        1. - (last - at) / (60. * self.minutes)
    }

    pub fn tip(&self) -> String {
        say("kube.history_tip", &[("minutes", self.minutes.into())])
    }
}

/// One resource's card.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub title: String,
    pub allocatable: String,
    pub allocatable_tip: String,
    /// No allocatable: no bars, only the amounts.
    pub bars_shown: bool,
    pub bars: Vec<Bar>,
    /// Past allocatable: how far the most over is (Limits 2.3× allocatable).
    pub over: Option<String>,
    pub spark: Spark,
    pub limits: Option<f64>,
    pub allocatable_value: Option<f64>,
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
}

/// A card of a KubeUse, with the summary's history (key: cpu or memory).
pub fn card(summary: &Value, key: &str, full: bool) -> (Card, bool) {
    let use_ = &summary[key];
    let cells: Vec<String> = (0..4)
        .map(|i| use_["cells"][i].as_str().unwrap_or_default().to_owned())
        .collect();
    let shares: Vec<String> = (0..3)
        .map(|i| use_["shares"][i].as_str().unwrap_or_default().to_owned())
        .collect();
    let alloc = num(&use_["allocatable"]);
    let values: Vec<Option<f64>> = MEASURES.iter().map(|(_, f)| num(&use_[*f])).collect();
    let scale = values
        .iter()
        .flatten()
        .copied()
        .fold(alloc.unwrap_or(0.), f64::max);
    let scale = if scale > 0. { scale } else { 1. };
    let a = alloc.unwrap_or(0.);
    let bars = MEASURES
        .iter()
        .enumerate()
        .map(|(i, (k, _))| {
            let v = values[i].unwrap_or(0.);
            Bar {
                label: say(&format!("kube.{k}"), &[]),
                tip: say(&format!("kube.{k}_tip"), &[]),
                fill: v.min(a) / scale,
                over: (v - a).max(0.) / scale,
                tick: (scale > a * 1.001).then_some(a / scale),
                amount: cells[i].clone(),
                share: shares[i].clone(),
                tone: ["kube-requested", "kube-used", "kube-limits"][i],
            }
        })
        .collect();
    let over = MEASURES
        .iter()
        .enumerate()
        .filter_map(|(i, (k, _))| {
            let v = values[i]?;
            (a > 0. && v >= a * 1.05).then_some((v, *k))
        })
        .max_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(v, k)| {
            say(
                "kube.over_allocatable",
                &[
                    ("what", say(&format!("kube.{k}"), &[]).into()),
                    ("times", format!("{:.1}", v / a).into()),
                ],
            )
        });
    let memory = key == "memory";
    let samples: Vec<(f64, Option<f64>, Option<f64>)> = summary["history"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            (
                s["at"].as_f64().unwrap_or(0.),
                num(&s[format!("{key}_used").as_str()]),
                num(&s[format!("{key}_requests").as_str()]),
            )
        })
        .collect();
    let minutes = summary["minutes"]
        .as_f64()
        .filter(|m| *m > 0.)
        .unwrap_or(30.);
    let every = summary["every"].as_f64().filter(|m| *m > 0.).unwrap_or(10.);
    let limits = num(&use_["limits"]);
    let mut spark = Spark {
        samples: samples.clone(),
        minutes,
        every,
        memory,
        ..Spark::default()
    };
    let has = |pick: fn(&(f64, Option<f64>, Option<f64>)) -> Option<f64>| {
        samples.iter().filter(|s| pick(s).is_some()).count() >= 2
    };
    let lines_used = has(|s| s.1);
    let lines_req = has(|s| s.2);
    let mut full_now = full;
    if lines_used || lines_req {
        let peak = samples
            .iter()
            .flat_map(|s| {
                [
                    if lines_used { s.1 } else { None },
                    if lines_req { s.2 } else { None },
                ]
            })
            .flatten()
            .fold(0., f64::max);
        let (top, f) = spark_top(peak, alloc, full);
        full_now = f;
        let newest = samples.last().map_or(0., |s| s.0);
        let x = |at: f64| 1. - (newest - at) / (60. * minutes);
        let runs = |pick: fn(&(f64, Option<f64>, Option<f64>)) -> Option<f64>| {
            let mut out: Vec<Vec<(f64, f64)>> = vec![];
            let mut before: Option<f64> = None;
            for s in &samples {
                let Some(v) = pick(s) else {
                    before = None;
                    continue;
                };
                let p = (x(s.0), v / top);
                match before {
                    Some(b) if s.0 - b <= 2. * every => out.last_mut().expect("a run").push(p),
                    _ => out.push(vec![p]),
                }
                before = Some(s.0);
            }
            out
        };
        if lines_used {
            spark.used = runs(|s| s.1);
        }
        if lines_req {
            spark.requested = runs(|s| s.2);
        }
        spark.allocatable = alloc.filter(|v| *v > 0. && *v <= top).map(|v| v / top);
        spark.limits = limits.filter(|v| *v > 0. && *v <= top).map(|v| v / top);
    }
    (
        Card {
            title: use_["title"].as_str().unwrap_or_default().to_owned(),
            allocatable: cells[3].clone(),
            allocatable_tip: say("kube.allocatable_tip", &[]),
            bars_shown: alloc.is_some_and(|a| a > 0.),
            bars,
            over,
            spark,
            limits,
            allocatable_value: alloc,
        },
        full_now,
    )
}

/// A Home table's column (KubeShareColumn).
#[derive(Clone, Debug, PartialEq)]
pub struct ShareColumn {
    pub title: String,
    pub kind: String,
    pub of: Vec<usize>,
}

/// A Home table, laid out: its headings (the one sorted by with its arrow), its rows' cells (the first a namespace
/// link, but for Other's).
#[derive(Clone, Debug, PartialEq)]
pub struct Shares {
    pub columns: Vec<ShareColumn>,
    /// (column, most first).
    pub sort: Option<(usize, bool)>,
    pub rows: Vec<ShareRow>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShareRow {
    /// The namespace or node; empty for "Other (n)".
    pub name: String,
    pub cells: Vec<String>,
    pub other: bool,
}

fn key_of(r: &Value, i: usize) -> Option<f64> {
    r["keys"]
        .get(i)
        .and_then(|v| if v.is_boolean() { None } else { v.as_f64() })
}

fn fmt_cell(kind: &str, n: Option<f64>, none: &str) -> String {
    match kind {
        "share" => n.map_or("–".into(), |n| format!("{}%", n.round())),
        "count" => format!("{}", n.unwrap_or(0.) as i64),
        _ => match n {
            None => none.to_owned(),
            Some(n) if kind == "bytes" => fmt_bytes(Some(n)),
            Some(n) => fmt_cores(Some(n)),
        },
    }
}

/// An "Other (n)" row: the rest added up (kube_shares_other).
fn other(columns: &[ShareColumn], rows: &[&Value], metrics: bool) -> ShareRow {
    let title = say("kube.other", &[("n", rows.len().into())]);
    let add = |i: usize, among: &[&Value]| {
        let vals: Vec<f64> = among.iter().filter_map(|r| key_of(r, i)).collect();
        (!vals.is_empty()).then(|| vals.iter().sum::<f64>())
    };
    let mut keys: Vec<Option<f64>> = vec![None];
    for (i, c) in columns.iter().enumerate().skip(1) {
        keys.push(if c.kind == "share" {
            None
        } else {
            add(i, rows)
        });
    }
    for (i, c) in columns.iter().enumerate() {
        if c.kind == "share" && c.of.len() == 2 {
            let among: Vec<&Value> = rows
                .iter()
                .copied()
                .filter(|r| key_of(r, c.of[1]).is_some_and(|v| v != 0.))
                .collect();
            let (n, of) = (add(c.of[0], &among), add(c.of[1], &among));
            keys[i] = match (n, of) {
                (Some(n), Some(of)) if of != 0. => Some(100. * n / of),
                _ => None,
            };
        }
    }
    let none = |c: &ShareColumn| {
        if !metrics && (c.kind == "cores" || c.kind == "bytes") && c.title.ends_with(" used") {
            "N/A"
        } else {
            "–"
        }
    };
    let mut cells = vec![title];
    cells.extend(
        columns
            .iter()
            .zip(&keys)
            .skip(1)
            .map(|(c, n)| fmt_cell(&c.kind, *n, none(c))),
    );
    ShareRow {
        name: String::new(),
        cells,
        other: true,
    }
}

/// A table of namespaces' or nodes' parts as the host gave them (columns, shares), narrowed by the filter box's
/// text, sorted (sort; none: the host's order), the first `shown` and an "Other (n)" row of the rest.
pub fn shares(
    columns: &Value,
    rows: &Value,
    query: &str,
    sort: Option<(usize, bool)>,
    shown: usize,
    metrics: bool,
) -> Shares {
    let columns: Vec<ShareColumn> = columns
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| ShareColumn {
            title: c["title"].as_str().unwrap_or_default().to_owned(),
            kind: c["kind"].as_str().unwrap_or_default().to_owned(),
            of: c["of"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_u64().map(|v| v as usize))
                .collect(),
        })
        .collect();
    let q = query.trim().to_lowercase();
    let mut kept: Vec<&Value> = rows
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| {
            q.is_empty()
                || s["cells"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|c| c.as_str().unwrap_or_default().to_lowercase().contains(&q))
        })
        .collect();
    if let Some((col, desc)) = sort {
        // (a row without the column's number last either way; rows alike kept in the host's order)
        let key =
            |r: &Value| -> Option<Value> { r["keys"].get(col).filter(|v| !v.is_null()).cloned() };
        let (mut have, rest): (Vec<&Value>, Vec<&Value>) =
            kept.into_iter().partition(|r| key(r).is_some());
        have.sort_by(|a, b| {
            let o = crate::resources::order(key(a).as_ref(), key(b).as_ref());
            if desc { o.reverse() } else { o }
        });
        kept = have.into_iter().chain(rest).collect();
    }
    let rest: Vec<&Value> = if kept.len() > shown + 1 {
        kept.split_off(shown)
    } else {
        vec![]
    };
    let mut out: Vec<ShareRow> = kept
        .iter()
        .map(|r| ShareRow {
            name: r["name"].as_str().unwrap_or_default().to_owned(),
            cells: r["cells"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| c.as_str().unwrap_or_default().to_owned())
                .collect(),
            other: false,
        })
        .collect();
    if !rest.is_empty() {
        out.push(other(&columns, &rest, metrics));
    }
    Shares {
        columns,
        sort,
        rows: out,
    }
}

/// A heading clicked: sorted by it, again the other way (a name ascending first, a number most first).
pub fn sort_by(sort: Option<(usize, bool)>, col: usize, kind: &str) -> Option<(usize, bool)> {
    match sort {
        Some((c, desc)) if c == col => Some((c, !desc)),
        _ => Some((col, kind != "name")),
    }
}

/// Home laid out: the two cards, the namespaces' table and (more than one node) the nodes'.
#[derive(Clone, Debug, PartialEq)]
pub struct Home {
    pub cpu: Card,
    pub memory: Card,
    pub namespaces: Shares,
    pub nodes: Option<Shares>,
}

/// Home's sorts and how its sparks were scaled, kept between reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeState {
    pub namespaces_sort: Option<Option<(usize, bool)>>,
    pub nodes_sort: Option<Option<(usize, bool)>>,
    pub full: [bool; 2],
}

pub fn home(summary: &Value, query: &str, state: &mut HomeState) -> Home {
    let (cpu, f0) = card(summary, "cpu", state.full[0]);
    let (memory, f1) = card(summary, "memory", state.full[1]);
    state.full = [f0, f1];
    let sorted_by = summary["sorted_by"].as_u64().map(|c| (c as usize, true));
    let shown = summary["shown"].as_u64().filter(|n| *n > 0).unwrap_or(10) as usize;
    let metrics = summary["metrics"].as_bool().unwrap_or(false);
    let ns_sort = *state.namespaces_sort.get_or_insert(sorted_by);
    let namespaces = shares(
        &summary["namespace_columns"],
        &summary["namespaces"],
        query,
        ns_sort,
        shown,
        metrics,
    );
    let nodes = (summary["nodes"].as_array().is_some_and(|n| n.len() > 1)).then(|| {
        let sort = *state.nodes_sort.get_or_insert(sorted_by);
        shares(
            &summary["node_columns"],
            &summary["nodes"],
            query,
            sort,
            shown,
            metrics,
        )
    });
    Home {
        cpu,
        memory,
        namespaces,
        nodes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_card_past_allocatable_says_how_far() {
        let s = json!({"cpu": {"title": "CPU", "requests": 3.0, "used": 1.0, "limits": 9.2, "allocatable": 4.0,
                               "cells": ["3.00", "1.00", "9.20", "4 cores"], "shares": ["75%", "25%", "230%"]},
                       "memory": {}, "history": [{"at": 0.0, "cpu_used": 1.0, "cpu_requests": 3.0},
                                                 {"at": 10.0, "cpu_used": 1.2, "cpu_requests": 3.0}],
                       "minutes": 30, "every": 10});
        let (c, full) = card(&s, "cpu", false);
        assert_eq!(c.over.as_deref(), Some("Limits 2.3× allocatable"));
        assert!((c.bars[2].fill - 4.0 / 9.2).abs() < 1e-9 && c.bars[2].over > 0.);
        assert!(c.bars[0].tick.is_some());
        assert!(full && c.spark.drawn() && c.spark.used[0].len() == 2);
    }

    #[test]
    fn a_long_table_ends_with_other() {
        let cols =
            json!([{"title": "Namespace", "kind": "name"}, {"title": "Pods", "kind": "count"}]);
        let rows: Vec<Value> = (0..13).map(|i| json!({"name": format!("ns{i}"), "cells": [format!("ns{i}"), "2"], "keys": [format!("ns{i}"), 2]})).collect();
        let t = shares(&cols, &json!(rows), "", None, 10, true);
        assert_eq!(t.rows.len(), 11);
        assert_eq!(t.rows[10].cells, ["Other (3)", "6"]);
        assert_eq!(
            shares(&cols, &json!(rows), "", None, 12, true).rows.len(),
            13
        );
    }
}
