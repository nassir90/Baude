//! Settings → Telemetry as both desktop frontends draw it (telemetryview.Page): for the host picked beside New
//! session, Collect Telemetry and Sample the Machine, then what it keeps as telemetry_read answers: Tokens by Day (a
//! year's grid), Models, Machine (asked again every 5 s), Local Models, Processes (a sortable table with sparklines
//! and a Total), Memory, Most Used, Slowest, Errors, Connections and Line Profiling with its Top Lines. Each group is
//! made into rows here, drawn by each frontend's one renderer, in a fixed order, never taken out and put back.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{
    chat::fmt_tokens,
    copy::{has, say},
    when,
};

pub const REFRESH_S: u64 = 5;
pub const PROFILE_S: u64 = 30;
pub const WEEKS: i64 = 53;
pub const LINES_SHOWN: usize = 10;
pub const ERRORS_SHOWN: usize = 20;
pub const COUNTS_SHOWN: usize = 10;
pub const COUNTS_DAYS: f64 = 7.0;
pub const ERRORS_DAYS: f64 = 7.0;
pub const LINKS_DAYS: f64 = 3.0;
pub const LINKS_SHOWN: usize = 20;
pub const PROCS_HISTORY_S: f64 = 600.0;
pub const PROCS_GAP_S: f64 = 300.0;
pub const SPARK_W: i32 = 150;
pub const SPARK_H: i32 = 26;
pub const LOGO_PX: i32 = 16;
pub const PROFILED: [&str; 3] = ["host", "baude", "record"];
/// The page's groups, in order.
pub const GROUPS: [&str; 13] = [
    "error",
    "tokens",
    "models",
    "machine",
    "local",
    "processes",
    "memory",
    "used",
    "slowest",
    "errors",
    "links",
    "profiling",
    "lines",
];
const APPS: [(&str, &str, &str); 6] = [
    ("host", "telemetry.host_process", "baude"),
    ("baude", "mesh_versions.baude", "baude"),
    ("record", "mesh_versions.record", "record"),
    ("emission", "mesh_versions.emission", "emission"),
    ("multiplex", "deps.multiplex", "multiplex"),
    ("phone", "mesh_versions.baude", "baude"),
];
const KINDS: [(&str, &str); 5] = [
    ("input", "meta.input"),
    ("cache_write", "telemetry.cache_write"),
    ("cache_read", "telemetry.cache_read"),
    ("output", "meta.output"),
    ("input_with_cache", "telemetry.input_with_cache"),
];

/// A process's app's logo's icon name.
pub fn logo(app: &str) -> String {
    let name = APPS
        .iter()
        .find(|(a, ..)| *a == app)
        .map_or("baude", |(.., l)| l);
    format!("baude-app-{name}-symbolic")
}

fn app_name(app: &str) -> String {
    APPS.iter()
        .find(|(a, ..)| *a == app)
        .map_or_else(|| app.to_owned(), |(_, key, _)| say(key, &[]))
}

/// A size as memory's said: 1.2 GB, 340 MB (signed: with kB under a MB).
pub fn said_size(n: Option<f64>, signed: bool) -> String {
    let Some(n) = n else { return "–".into() };
    let sign = if signed {
        if n > 0.0 {
            "+"
        } else if n < 0.0 {
            "−"
        } else {
            ""
        }
    } else {
        ""
    };
    let v = if signed { n.abs() } else { n.max(0.0) };
    let said = if signed && v < f64::from(1 << 20) {
        let kb = v / 1024.0;
        say(
            "images.size_kb",
            &[(
                "kb",
                if v < 10240.0 {
                    format!("{kb:.1}")
                } else {
                    format!("{kb:.0}")
                }
                .into(),
            )],
        )
    } else if v >= f64::from(1 << 30) {
        say(
            "telemetry.size_gb",
            &[("gb", format!("{:.1}", v / f64::from(1 << 30)).into())],
        )
    } else {
        say(
            "images.size_mb",
            &[("mb", format!("{:.0}", v / f64::from(1 << 20)).into())],
        )
    };
    format!("{sign}{said}")
}

/// A length of time said short: 45s, 2m 5s, 1h 12m.
pub fn span(seconds: f64) -> String {
    let s = seconds.round() as i64;
    if s >= 3600 {
        say(
            "time.hours_minutes",
            &[
                ("hours", (s / 3600).into()),
                ("minutes", (s % 3600 / 60).into()),
            ],
        )
    } else if s >= 60 {
        say(
            "time.minutes_seconds",
            &[("minutes", (s / 60).into()), ("seconds", (s % 60).into())],
        )
    } else {
        say("time.seconds", &[("seconds", s.into())])
    }
}

fn tokens(n: f64) -> String {
    fmt_tokens(n.max(0.0) as u64)
}

/// A row of the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// title, values after it (dim), greyed (insensitive), monospace, a logo first, a tooltip, values fitted.
    Plain {
        title: String,
        values: Vec<String>,
        sensitive: bool,
        mono: bool,
        logo: Option<String>,
        tip: Option<String>,
        fit: bool,
        subtitle: Option<String>,
    },
    /// An expander: title, subtitle, logo, suffixes, its rows opened.
    Expander {
        key: String,
        title: String,
        subtitle: Option<String>,
        logo: Option<String>,
        suffix: Vec<String>,
        tip: Option<String>,
        children: Vec<Row>,
        expanded: bool,
    },
    /// A switch row, its telemetry_set key.
    Switch {
        title: String,
        key: &'static str,
        on: bool,
        sensitive: bool,
        visible: bool,
        tip: Option<String>,
    },
    /// The year of tokens.
    Grid { days: Vec<Day> },
    /// The processes' table.
    Procs(ProcTable),
    /// A feature without what it needs (Missing): its dep.
    Missing(Value),
    /// A boxed list of rows (Tokens by Day's: the grid, then rows).
    Boxed(Vec<Row>),
}

pub fn plain(title: impl Into<String>, values: Vec<String>) -> Row {
    Row::Plain {
        title: title.into(),
        values,
        sensitive: true,
        mono: false,
        logo: None,
        tip: None,
        fit: false,
        subtitle: None,
    }
}

fn dim(title: impl Into<String>) -> Row {
    match plain(title, vec![]) {
        Row::Plain {
            title,
            values,
            mono,
            logo,
            tip,
            fit,
            subtitle,
            ..
        } => Row::Plain {
            title,
            values,
            sensitive: false,
            mono,
            logo,
            tip,
            fit,
            subtitle,
        },
        other => other,
    }
}

fn with(
    row: Row,
    f: impl FnOnce(&mut bool, &mut Option<String>, &mut Option<String>, &mut bool),
) -> Row {
    match row {
        Row::Plain {
            title,
            values,
            sensitive,
            mut mono,
            mut logo,
            mut tip,
            mut fit,
            subtitle,
        } => {
            f(&mut mono, &mut logo, &mut tip, &mut fit);
            Row::Plain {
                title,
                values,
                sensitive,
                mono,
                logo,
                tip,
                fit,
                subtitle,
            }
        }
        other => other,
    }
}

/// A day of the grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub day: String,
    pub tokens: f64,
    pub tip: String,
}

/// Each day's level, 0 (none) to 4, by its share of the busiest day's tokens.
pub fn level(tokens: f64, most: f64) -> u8 {
    if tokens <= 0.0 || most <= 0.0 {
        0
    } else {
        (1 + (4.0 * tokens / (most + 1.0)) as u8).min(4)
    }
}

/// A level's alpha over the accent (none: the text colour at 0.08).
pub fn level_alpha(level: u8) -> f64 {
    [0.08, 0.25, 0.45, 0.7, 1.0][level as usize]
}

/// The grid's first day (a Sunday, 53 weeks back) and today.
pub fn grid_span() -> (jiff::civil::Date, jiff::civil::Date) {
    let today = jiff::Zoned::now().date();
    let since_sunday = i64::from(today.weekday().to_sunday_zero_offset());
    let first = today
        .checked_sub(jiff::Span::new().days((WEEKS - 1) * 7 + since_sunday))
        .unwrap_or(today);
    (first, today)
}

/// A day's or model's tokens, each kind apart ("1.2M In · 30M Cache Reads · 50k Out").
pub fn said_tokens(t: &Value) -> String {
    [
        "input_with_cache",
        "input",
        "cache_write",
        "cache_read",
        "output",
    ]
    .iter()
    .filter(|k| t[**k].as_f64().unwrap_or(0.0) > 0.0 || **k == "output")
    .map(|k| {
        say(
            &format!("telemetry.day_{k}"),
            &[("tokens", tokens(t[*k].as_f64().unwrap_or(0.0)).into())],
        )
    })
    .collect::<Vec<_>>()
    .join(" · ")
}

/// A day's tooltip.
pub fn day_tip(day: jiff::civil::Date, t: &Value) -> String {
    say(
        "telemetry.day_tokens",
        &[
            ("day", day.strftime("%a %-d %b %Y").to_string().into()),
            ("tokens", said_tokens(t).into()),
        ],
    )
}

fn token_rows(t: &Value) -> Vec<Row> {
    KINDS
        .iter()
        .filter(|(k, _)| *k != "input_with_cache" || t[*k].as_f64().unwrap_or(0.0) > 0.0)
        .map(|(k, name)| plain(say(name, &[]), vec![tokens(t[*k].as_f64().unwrap_or(0.0))]))
        .collect()
}

fn effort_said(effort: Option<&str>) -> String {
    match effort {
        Some(e) if has(&format!("mode_effort.effort_{e}")) => {
            say(&format!("mode_effort.effort_{e}"), &[])
        }
        Some(e) => e.to_owned(),
        None => "–".into(),
    }
}

/// A model's name as every app names it, from the host's models ({value, displayName}).
fn model_name(value: &str, models: &[Value]) -> String {
    models
        .iter()
        .find(|m| m["value"] == value)
        .and_then(|m| m["displayName"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_owned())
}

/// The processes' table (proc_table).
#[derive(Clone, Debug, PartialEq)]
pub struct ProcTable {
    pub sort: String,
    pub lines: Vec<ProcLine>,
    pub total_cpu: String,
    pub total_rss: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcLine {
    pub logo: String,
    pub name: String,
    /// Its CPU's and memory's points over the last ten minutes: (x 0–1, y 0–1); None between, a gap.
    pub cpu_points: Vec<Option<(f64, f64)>>,
    pub rss_points: Vec<Option<(f64, f64)>>,
    pub cpu: String,
    pub rss: String,
}

fn said_cpu(cpu: Option<f64>) -> String {
    say(
        "telemetry.cpu_percent",
        &[(
            "cpu",
            cpu.map_or_else(|| "–".into(), |c| format!("{c:.1}")).into(),
        )],
    )
}

/// (proc, name) in the apps' order, those of one app by pid and numbered where the app has several.
fn proc_names(procs: &[Value]) -> Vec<(Value, String)> {
    let order = |p: &Value| {
        let app = p["app"].as_str().unwrap_or_default();
        (
            APPS.iter().position(|(a, ..)| *a == app).unwrap_or(99),
            p["pid"].as_i64().unwrap_or(0),
        )
    };
    let mut procs: Vec<Value> = procs.to_vec();
    procs.sort_by_key(order);
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for p in &procs {
        *count
            .entry(p["app"].as_str().unwrap_or_default().to_owned())
            .or_default() += 1;
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    procs
        .into_iter()
        .map(|p| {
            let app = p["app"].as_str().unwrap_or_default().to_owned();
            let mut name = app_name(&app);
            if count[&app] > 1 {
                let n = seen.entry(app.clone()).or_default();
                *n += 1;
                name = say(
                    "telemetry.process_n",
                    &[("name", name.into()), ("n", (*n).into())],
                );
            }
            (p, name)
        })
        .collect()
}

/// The page's state, as the host's answers come.
#[derive(Clone, Debug, Default)]
pub struct Telemetry {
    pub state: Option<Value>,
    pub groups: BTreeMap<&'static str, (Option<String>, Vec<Row>)>,
    pub sampled: Option<f64>,
    pub proc_history: BTreeMap<i64, Vec<(f64, Option<f64>, Option<f64>)>>,
    pub procs: Vec<Value>,
    pub procs_at: Option<f64>,
    pub proc_sort: String,
    pub profiles: Vec<Value>,
    pub line_profiler_dep: Option<Value>,
    pub host_models: Vec<Value>,
    pub ticks: u64,
}

pub fn read_msg(from: f64, what: &[&str], limit: Option<u64>) -> Value {
    let mut msg = json!({"op": "telemetry_read", "from": from, "what": what});
    if let Some(limit) = limit {
        msg["limit"] = json!(limit);
    }
    msg
}

pub fn set_msg(key: &str, on: bool) -> Value {
    json!({"op": "telemetry_set", key: on})
}

impl Telemetry {
    pub fn new() -> Self {
        Self {
            proc_sort: "cpu".into(),
            ..Default::default()
        }
    }

    /// The reads the page makes as it opens.
    pub fn first_reads() -> Vec<Value> {
        let now = when::now();
        vec![
            read_msg(now - ((WEEKS * 7 + 7) * 86400) as f64, &["usage"], None),
            read_msg(now - PROCS_HISTORY_S, &["metrics"], Some(300)),
            read_msg(now, &["local_models"], None),
            read_msg(now - 3600.0, &["profiles"], Some(500)),
            read_msg(
                now - ERRORS_DAYS * 86400.0,
                &["errors"],
                Some(ERRORS_SHOWN as u64),
            ),
            read_msg(now - COUNTS_DAYS * 86400.0, &["counted"], Some(2000)),
            read_msg(now - LINKS_DAYS * 86400.0, &["links"], Some(2000)),
            read_msg(now - PROCS_HISTORY_S, &["memory"], Some(400)),
        ]
    }

    /// The reads each REFRESH_S tick makes while the page is shown.
    pub fn tick_reads(&mut self) -> Vec<Value> {
        let Some(state) = self.state.clone() else {
            return vec![];
        };
        let now = when::now();
        let on = state["on"].as_bool() == Some(true);
        let machine = state["machine"].as_bool() == Some(true);
        let mut out = vec![];
        if !on {
            if machine && self.ticks % (60 / REFRESH_S) == 0 {
                out.push(read_msg(now - 180.0, &["metrics"], Some(5)));
                out.push(read_msg(now, &["local_models"], None));
            }
            self.ticks += 1;
            return out;
        }
        out.push(read_msg(
            self.sampled
                .unwrap_or(0.0)
                .max(now - 3.0 * REFRESH_S as f64),
            &["metrics"],
            Some(20),
        ));
        out.push(read_msg(now, &["local_models"], None));
        self.ticks += 1;
        if self.ticks % (PROFILE_S / REFRESH_S) == 0 {
            out.push(read_msg(
                now - ERRORS_DAYS * 86400.0,
                &["errors"],
                Some(ERRORS_SHOWN as u64),
            ));
            out.push(read_msg(
                now - COUNTS_DAYS * 86400.0,
                &["counted"],
                Some(2000),
            ));
            out.push(read_msg(now - LINKS_DAYS * 86400.0, &["links"], Some(2000)));
            out.push(read_msg(now - PROCS_HISTORY_S, &["memory"], Some(400)));
            if state["line_profiling"].as_bool() == Some(true) {
                out.push(read_msg(now - 3600.0, &["profiles"], Some(500)));
            }
        }
        out
    }

    fn group(&mut self, key: &'static str, title: Option<String>, rows: Vec<Row>) {
        self.groups.insert(key, (title, rows));
    }

    fn drop(&mut self, key: &str) {
        self.groups.remove(key);
    }

    /// An answer taken: what it read drawn into its group. Returns whether a deps answer is wanted (Line Profiling
    /// without line_profiler).
    pub fn took(&mut self, msg: &Value, reply: &Value) -> bool {
        let what = msg["what"][0].as_str().unwrap_or_default();
        if msg["op"] == "telemetry_set" {
            if reply.get("state").is_some() {
                self.took_state(reply);
            }
            return self.wants_deps();
        }
        if let Some(error) = reply["error"].as_str() {
            if matches!(
                what,
                "usage" | "metrics" | "errors" | "counted" | "profiles"
            ) {
                self.group("error", None, vec![dim(error)]);
            }
            return false;
        }
        self.took_state(reply);
        match what {
            "usage" => self.took_usage(reply),
            "metrics" => self.took_metrics(reply),
            "local_models" => self.took_local(reply),
            "profiles" => {
                self.profiles = reply["profiles"].as_array().cloned().unwrap_or_default();
                self.show_profiling();
            }
            "errors" => self.took_errors(reply),
            "counted" => self.took_counts(reply),
            "links" => self.took_links(reply),
            "memory" => self.took_memory(reply),
            _ => {}
        }
        self.wants_deps()
    }

    fn wants_deps(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|s| s["line_profiler"].as_bool() != Some(true))
            && self.line_profiler_dep.is_none()
    }

    pub fn took_state(&mut self, reply: &Value) {
        if let Some(state) = reply.get("state").filter(|s| s.is_object()) {
            self.state = Some(state.clone());
        }
        let Some(state) = self.state.clone() else {
            return;
        };
        let on = state["on"].as_bool() == Some(true);
        let machine = state["machine"].as_bool() == Some(true);
        if !on {
            if !machine || !self.groups.contains_key("machine") {
                self.group("machine", None, vec![dim(say("telemetry.off", &[]))]);
            }
            self.drop("processes");
            if !machine {
                self.drop("local");
            }
        }
        self.show_profiling();
    }

    /// The top group's switches: Collect Telemetry, Sample the Machine.
    pub fn switches(&self) -> Vec<Row> {
        let state = self.state.clone().unwrap_or(Value::Null);
        vec![
            Row::Switch {
                title: say("telemetry.collect", &[]),
                key: "on",
                on: state["on"].as_bool() == Some(true),
                sensitive: self.state.is_some(),
                visible: true,
                tip: None,
            },
            Row::Switch {
                title: say("telemetry.sample_machine", &[]),
                key: "machine",
                on: state["machine"].as_bool() != Some(false),
                sensitive: state.get("machine").is_some(),
                visible: state.get("machine").is_some(),
                tip: Some(say("telemetry.sample_machine_tip", &[])),
            },
        ]
    }

    fn took_usage(&mut self, reply: &Value) {
        let empty = json!({"days": [], "models": [], "combos": []});
        let u = if reply["usage"].is_object() {
            &reply["usage"]
        } else {
            &empty
        };
        let days_in: Vec<&Value> = u["days"]
            .as_array()
            .map(|d| d.iter().collect())
            .unwrap_or_default();
        let (first, today) = grid_span();
        let mut days = vec![];
        let mut d = first;
        while d <= today {
            let key = d.to_string();
            let t = days_in
                .iter()
                .find(|x| x["day"] == key.as_str())
                .map(|x| (*x).clone())
                .unwrap_or(json!({}));
            days.push(Day {
                tip: day_tip(d, &t),
                tokens: t["tokens"].as_f64().unwrap_or(0.0),
                day: key,
            });
            d = d.tomorrow().unwrap_or(today);
            if d == today && days.last().is_some_and(|l| l.day == today.to_string()) {
                break;
            }
        }
        let mut rows = vec![Row::Grid { days }];
        if let Some(c) = u["combos"].as_array().and_then(|c| c.first()) {
            let value = c["model"].as_str().unwrap_or("–");
            rows.push(with(
                plain(
                    say("telemetry.most_used", &[]),
                    vec![say(
                        "telemetry.model_effort",
                        &[
                            ("model", model_name(value, &self.host_models).into()),
                            ("effort", effort_said(c["effort"].as_str()).into()),
                        ],
                    )],
                ),
                |_, _, tip, _| *tip = Some(value.to_owned()),
            ));
        }
        let mut totals = json!({});
        for (k, _) in KINDS {
            totals[k] = json!(
                days_in
                    .iter()
                    .map(|d| d[k].as_f64().unwrap_or(0.0))
                    .sum::<f64>()
            );
        }
        rows.extend(token_rows(&totals));
        self.group(
            "tokens",
            Some(say("telemetry.tokens_by_day", &[])),
            vec![Row::Boxed(rows)],
        );
        let models: Vec<Row> = u["models"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| {
                let value = m["model"].as_str().unwrap_or("–");
                Row::Expander {
                    key: value.to_owned(),
                    title: model_name(value, &self.host_models),
                    subtitle: None,
                    logo: None,
                    suffix: vec![say(
                        "telemetry.turns",
                        &[("turns", m["turns"].as_u64().unwrap_or(0).into())],
                    )],
                    tip: Some(value.to_owned()),
                    children: token_rows(m),
                    expanded: false,
                }
            })
            .collect();
        let title = (!models.is_empty()).then(|| say("telemetry.models", &[]));
        self.group("models", title, models);
    }

    fn took_metrics(&mut self, reply: &Value) {
        let Some(state) = self.state.clone() else {
            return;
        };
        if state["on"].as_bool() != Some(true) && state["machine"].as_bool() != Some(true) {
            return;
        }
        let samples = reply["metrics"].as_array().cloned().unwrap_or_default();
        let Some(s) = samples.last() else { return };
        self.sampled = s["at"].as_f64();
        let mut rows = vec![];
        let size = |k: &str| said_size(s[k].as_f64(), false);
        if let Some(load) = s["load"].as_array().filter(|l| !l.is_empty()) {
            rows.push(plain(
                say("telemetry.load", &[]),
                vec![
                    load.iter()
                        .map(|x| format!("{:.2}", x.as_f64().unwrap_or(0.0)))
                        .collect::<Vec<_>>()
                        .join(" · "),
                ],
            ));
        }
        for (key, used, total) in [
            ("bot_memory.title", "memory_used", "memory_total"),
            ("telemetry.swap", "swap_used", "swap_total"),
        ] {
            if s[total].as_f64().unwrap_or(0.0) > 0.0 {
                rows.push(plain(
                    say(key, &[]),
                    vec![say(
                        "telemetry.memory_of",
                        &[("used", size(used).into()), ("total", size(total).into())],
                    )],
                ));
            }
        }
        if s["memory_pressure"].as_str().is_some() || s["memory_stall"].is_number() {
            let said = match s["memory_pressure"].as_str() {
                Some(p) if has(&format!("telemetry.pressure_{p}")) => {
                    say(&format!("telemetry.pressure_{p}"), &[])
                }
                Some(p) => p.to_owned(),
                None => say(
                    "telemetry.stalled",
                    &[(
                        "percent",
                        format!("{:.1}", s["memory_stall"].as_f64().unwrap_or(0.0)).into(),
                    )],
                ),
            };
            rows.push(plain(say("telemetry.memory_pressure", &[]), vec![said]));
        }
        if s["disk_total"].as_f64().unwrap_or(0.0) > 0.0 {
            rows.push(plain(
                say("telemetry.disk", &[]),
                vec![say(
                    "telemetry.memory_of",
                    &[
                        ("used", size("disk_used").into()),
                        ("total", size("disk_total").into()),
                    ],
                )],
            ));
        }
        if s["disk_read"].is_number() && s["disk_write"].is_number() {
            rows.push(plain(
                say("telemetry.disk_activity", &[]),
                vec![say(
                    "telemetry.disk_rates",
                    &[
                        ("read", size("disk_read").into()),
                        ("written", size("disk_write").into()),
                    ],
                )],
            ));
        }
        if let Some(battery) = s["battery"].as_f64() {
            let key = if s["battery_charging"].as_bool() == Some(true) {
                "telemetry.battery_charging"
            } else {
                "telemetry.battery_level"
            };
            rows.push(plain(
                say("telemetry.battery", &[]),
                vec![say(key, &[("n", battery.into())])],
            ));
        }
        self.group("machine", Some(say("telemetry.machine", &[])), rows);
        let with_procs: Vec<&Value> = samples
            .iter()
            .filter(|x| x.get("procs").is_some())
            .collect();
        let Some(last) = with_procs.last() else {
            return;
        };
        if last["at"].as_f64() == self.procs_at {
            return;
        }
        self.procs_at = last["at"].as_f64();
        for x in &with_procs {
            let at = x["at"].as_f64().unwrap_or(0.0);
            for p in x["procs"].as_array().into_iter().flatten() {
                let hist = self
                    .proc_history
                    .entry(p["pid"].as_i64().unwrap_or(0))
                    .or_default();
                if hist.last().is_none_or(|h| at > h.0) {
                    hist.push((at, p["cpu"].as_f64(), p["rss"].as_f64()));
                }
            }
        }
        let since = self.procs_at.unwrap_or(0.0) - PROCS_HISTORY_S;
        for h in self.proc_history.values_mut() {
            h.retain(|x| x.0 >= since);
        }
        self.proc_history.retain(|_, h| !h.is_empty());
        self.procs = last["procs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| APPS.iter().any(|(a, ..)| p["app"] == *a))
            .cloned()
            .collect();
        self.show_procs();
    }

    /// Processes sorted by key ("cpu" or "rss"): its heading pressed.
    pub fn resort(&mut self, key: &str) {
        self.proc_sort = key.to_owned();
        self.show_procs();
    }

    fn show_procs(&mut self) {
        if self.procs.is_empty() {
            self.drop("processes");
            return;
        }
        let key = self.proc_sort.clone();
        let mut named = proc_names(&self.procs);
        named.sort_by(|a, b| {
            let (x, y) = (a.0[&key].as_f64(), b.0[&key].as_f64());
            match (x, y) {
                (Some(x), Some(y)) => y.partial_cmp(&x).unwrap_or(std::cmp::Ordering::Equal),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            }
        });
        let all: Vec<&(f64, Option<f64>, Option<f64>)> =
            self.proc_history.values().flatten().collect();
        let end = all.iter().map(|x| x.0).fold(f64::MIN, f64::max).max(0.0);
        let top_cpu = all.iter().filter_map(|x| x.1).fold(0.0, f64::max) * 1.05;
        let top_rss = all.iter().filter_map(|x| x.2).fold(0.0, f64::max) * 1.05;
        let points = |hist: &[(f64, Option<f64>, Option<f64>)],
                      pick: fn(&(f64, Option<f64>, Option<f64>)) -> Option<f64>,
                      top: f64| {
            let mut out = vec![];
            let mut before: Option<f64> = None;
            for x in hist {
                let Some(v) = pick(x) else { continue };
                if before.is_some_and(|b| x.0 - b > PROCS_GAP_S) {
                    out.push(None);
                }
                out.push(Some((
                    1.0 - (end - x.0) / PROCS_HISTORY_S,
                    (v / top.max(1e-9)).min(1.0),
                )));
                before = Some(x.0);
            }
            if out.iter().flatten().count() < 2 {
                vec![]
            } else {
                out
            }
        };
        let lines = named
            .iter()
            .map(|(p, name)| {
                let hist = self
                    .proc_history
                    .get(&p["pid"].as_i64().unwrap_or(0))
                    .cloned()
                    .unwrap_or_default();
                ProcLine {
                    logo: logo(p["app"].as_str().unwrap_or_default()),
                    name: name.clone(),
                    cpu_points: points(&hist, |x| x.1, top_cpu),
                    rss_points: points(&hist, |x| x.2, top_rss),
                    cpu: said_cpu(p["cpu"].as_f64()),
                    rss: said_size(p["rss"].as_f64(), false),
                }
            })
            .collect();
        let cpus: Vec<f64> = self
            .procs
            .iter()
            .filter_map(|p| p["cpu"].as_f64())
            .collect();
        let rsses: Vec<f64> = self
            .procs
            .iter()
            .filter_map(|p| p["rss"].as_f64())
            .collect();
        let table = ProcTable {
            sort: key,
            lines,
            total_cpu: said_cpu((!cpus.is_empty()).then(|| cpus.iter().sum())),
            total_rss: said_size((!rsses.is_empty()).then(|| rsses.iter().sum()), false),
        };
        self.group(
            "processes",
            Some(say("side_panel.processes", &[])),
            vec![Row::Procs(table)],
        );
    }

    fn took_local(&mut self, reply: &Value) {
        let Some(state) = self.state.clone() else {
            return;
        };
        if reply.get("local_models").is_none()
            || (state["on"].as_bool() != Some(true) && state["machine"].as_bool() != Some(true))
        {
            return;
        }
        let title = Some(say("telemetry.local_models", &[]));
        let loaded = reply["local_models"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if loaded.is_empty() {
            self.group(
                "local",
                title,
                vec![dim(say("telemetry.no_local_models", &[]))],
            );
            return;
        }
        let rows = loaded
            .iter()
            .map(|m| {
                let chats = m["chats"].as_array().cloned().unwrap_or_default();
                let size = said_size(m["bytes"].as_f64(), false);
                let size = match (m["vram"].as_f64(), m["bytes"].as_f64()) {
                    (Some(v), Some(b)) if v < b => say(
                        "telemetry.model_gpu",
                        &[
                            ("size", size.into()),
                            ("gpu", said_size(Some(v), false).into()),
                        ],
                    ),
                    _ => size,
                };
                let provider = m["provider"].as_str().unwrap_or_default();
                let provider_name = match provider {
                    "mlx" => "MLX".to_owned(),
                    "ollama" => "Ollama".to_owned(),
                    other => other.to_owned(),
                };
                Row::Expander {
                    key: format!("{provider}/{}", m["model"].as_str().unwrap_or_default()),
                    title: m["name"]
                        .as_str()
                        .or(m["model"].as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    subtitle: Some(say(
                        "telemetry.model_chats",
                        &[
                            ("chats", chats.len().into()),
                            ("provider", provider_name.into()),
                        ],
                    )),
                    logo: None,
                    suffix: vec![size],
                    tip: None,
                    expanded: !chats.is_empty(),
                    children: chats
                        .iter()
                        .map(|c| {
                            plain(
                                c["title"]
                                    .as_str()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| say("common.untitled", &[])),
                                vec![say(
                                    "telemetry.chat_cache",
                                    &[
                                        (
                                            "tokens",
                                            c["tokens"]
                                                .as_f64()
                                                .map_or_else(|| "–".into(), tokens)
                                                .into(),
                                        ),
                                        ("cache", said_size(c["cache"].as_f64(), false).into()),
                                    ],
                                )],
                            )
                        })
                        .collect(),
                }
            })
            .collect();
        self.group("local", title, rows);
    }

    fn took_errors(&mut self, reply: &Value) {
        let title = Some(say("telemetry.errors", &[]));
        let errors = reply["errors"].as_array().cloned().unwrap_or_default();
        if errors.is_empty() {
            self.group("errors", title, vec![dim(say("telemetry.no_errors", &[]))]);
            return;
        }
        let rows = errors
            .iter()
            .map(|e| {
                let kind = e["type"].as_str().unwrap_or_default();
                let message = e["message"].as_str().unwrap_or_default();
                let title = if !message.is_empty() && message != kind {
                    format!("{kind}: {message}")
                } else {
                    kind.to_owned()
                };
                Row::Expander {
                    key: format!(
                        "{}:{}",
                        e["app"].as_str().unwrap_or_default(),
                        e["fingerprint"].as_str().unwrap_or_default()
                    ),
                    title,
                    subtitle: None,
                    logo: Some(logo(e["app"].as_str().unwrap_or_default())),
                    suffix: vec![
                        when::time_ago(e["last"].as_f64().unwrap_or(0.0)),
                        say(
                            "telemetry.error_times",
                            &[("count", e["count"].as_u64().unwrap_or(1).into())],
                        ),
                    ],
                    tip: (!message.is_empty()).then(|| message.to_owned()),
                    expanded: false,
                    children: error_lines(e),
                }
            })
            .collect();
        self.group("errors", title, rows);
    }

    fn took_counts(&mut self, reply: &Value) {
        let rows = reply["counted"].as_array().cloned().unwrap_or_default();
        let count = |c: &Value| c["count"].as_f64().unwrap_or(0.0);
        let mut used: Vec<&Value> = rows
            .iter()
            .filter(|c| {
                matches!(c["kind"].as_str(), Some("part" | "menu" | "screen"))
                    && c["app"] != "host"
                    && count(c) > 0.0
            })
            .collect();
        used.sort_by(|a, b| {
            (count(b), b["seconds"].as_f64().unwrap_or(0.0))
                .partial_cmp(&(count(a), a["seconds"].as_f64().unwrap_or(0.0)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut slow: Vec<&Value> = rows
            .iter()
            .filter(|c| {
                matches!(
                    c["kind"].as_str(),
                    Some("part" | "menu" | "op" | "callback")
                ) && count(c) > 0.0
            })
            .collect();
        let each = |c: &Value| c["seconds"].as_f64().unwrap_or(0.0) / count(c);
        slow.sort_by(|a, b| {
            each(b)
                .partial_cmp(&each(a))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for (key, title, these, is_slow) in [
            ("used", "telemetry.most_used", used, false),
            ("slowest", "telemetry.slowest", slow, true),
        ] {
            let these: Vec<Row> = these
                .into_iter()
                .take(COUNTS_SHOWN)
                .map(|c| count_row(c, is_slow))
                .collect();
            if these.is_empty() {
                self.drop(key);
            } else {
                self.group(key, Some(say(title, &[])), these);
            }
        }
    }

    fn took_links(&mut self, reply: &Value) {
        let mut rows: Vec<Value> = reply["links"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| matches!(r["kind"].as_str(), Some("down" | "failed" | "up")))
            .cloned()
            .collect();
        rows.reverse();
        rows.truncate(LINKS_SHOWN);
        if rows.is_empty() {
            self.drop("links");
            return;
        }
        let shown = rows.iter().map(link_row).collect();
        self.group("links", Some(say("telemetry.links", &[])), shown);
    }

    fn took_memory(&mut self, reply: &Value) {
        let mut procs: BTreeMap<(usize, String, i64), Value> = BTreeMap::new();
        for r in reply["memory"].as_array().into_iter().flatten() {
            let app = r["app"].as_str().unwrap_or_default().to_owned();
            let order = ["host", "baude", "record", "phone"]
                .iter()
                .position(|a| *a == app)
                .unwrap_or(9);
            procs.insert((order, app, r["pid"].as_i64().unwrap_or(0)), r.clone());
        }
        if procs.is_empty() {
            self.drop("memory");
            return;
        }
        let state = self.state.clone().unwrap_or(Value::Null);
        let mut rows = vec![Row::Switch {
            title: say("telemetry.trace_memory", &[]),
            key: "trace_memory",
            on: state["trace_memory"].as_bool() == Some(true),
            sensitive: state["on"].as_bool() == Some(true),
            visible: state.get("trace_memory").is_some(),
            tip: None,
        }];
        let as_procs: Vec<Value> = procs.values().cloned().collect();
        for (p, name) in proc_names(&as_procs) {
            let totals: Vec<(String, f64)> = p["totals"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| Some((t["name"].as_str()?.to_owned(), t["bytes"].as_f64()?)))
                .collect();
            let total = |k: &str| totals.iter().find(|(n, _)| n == k).map(|(_, b)| *b);
            let size = said_size(
                total("pss_total").or(total("rss")).or(total("footprint")),
                false,
            );
            let subtitle = match (p["objects"].as_f64(), p["trim"].as_i64()) {
                (Some(objects), _) => say(
                    "telemetry.memory_objects",
                    &[
                        ("size", size.into()),
                        ("objects", said_count(objects).into()),
                    ],
                ),
                (None, Some(trim)) => format!(
                    "{size} · {}",
                    say(
                        "telemetry.memory_trim",
                        &[("level", trim.to_string().into())]
                    )
                ),
                _ => size,
            };
            let mut children: Vec<Row> = p["sites"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["bytes_change"].as_f64().unwrap_or(0.0) > 0.0)
                .take(8)
                .map(|s| {
                    with(
                        plain(
                            s["where"].as_str().unwrap_or_default(),
                            vec![say(
                                "telemetry.memory_grew",
                                &[
                                    (
                                        "count",
                                        said_count(s["count_change"].as_f64().unwrap_or(0.0))
                                            .into(),
                                    ),
                                    ("size", said_size(s["bytes_change"].as_f64(), true).into()),
                                ],
                            )],
                        ),
                        |mono, _, _, fit| {
                            *mono = true;
                            *fit = true;
                        },
                    )
                })
                .collect();
            if children.is_empty() {
                children.push(dim(say("telemetry.nothing_grew", &[])));
            }
            children.extend(totals.iter().map(|(k, v)| {
                with(
                    plain(
                        k.clone(),
                        vec![said_size(Some(*v), true).trim_start_matches('+').to_owned()],
                    ),
                    |mono, _, _, _| *mono = true,
                )
            }));
            rows.push(Row::Expander {
                key: format!("{}:{}", p["app"].as_str().unwrap_or_default(), p["pid"]),
                title: name,
                subtitle: Some(subtitle),
                logo: Some(logo(p["app"].as_str().unwrap_or_default())),
                suffix: vec![],
                tip: None,
                children,
                expanded: false,
            });
        }
        self.group("memory", Some(say("bot_memory.title", &[])), rows);
    }

    /// Line Profiling: its switch and each process's error; or, without line_profiler, what's missing.
    fn show_profiling(&mut self) {
        let Some(state) = self.state.clone() else {
            return;
        };
        if state["line_profiler"].as_bool() != Some(true) {
            if let Some(dep) = self
                .line_profiler_dep
                .clone()
                .filter(|d| d["present"].as_bool() != Some(true))
            {
                self.group("profiling", None, vec![Row::Missing(dep)]);
                self.drop("lines");
            }
            return;
        }
        let on = state["on"].as_bool() == Some(true);
        let mut rows = vec![Row::Switch {
            title: say("telemetry.line_profiling", &[]),
            key: "line_profiling",
            on: on && state["line_profiling"].as_bool() == Some(true),
            sensitive: on,
            visible: true,
            tip: None,
        }];
        for p in state["profiling"].as_array().into_iter().flatten() {
            if let Some(error) = p["error"].as_str().filter(|e| !e.is_empty())
                && PROFILED.contains(&p["app"].as_str().unwrap_or_default())
            {
                rows.push(with(dim(error), |_, logo_, _, _| {
                    *logo_ = Some(logo(p["app"].as_str().unwrap_or_default()))
                }));
            }
        }
        self.group("profiling", None, rows);
        self.show_lines();
    }

    fn show_lines(&mut self) {
        let mut lines: BTreeMap<(String, String, i64), Value> = BTreeMap::new();
        for p in &self.profiles {
            let app = p["app"].as_str().unwrap_or_default();
            if !PROFILED.contains(&app) {
                continue;
            }
            for x in p["lines"].as_array().into_iter().flatten() {
                let k = (
                    app.to_owned(),
                    x["file"].as_str().unwrap_or_default().to_owned(),
                    x["line"].as_i64().unwrap_or(0),
                );
                let got = lines.entry(k).or_insert_with(|| {
                    let mut v = x.clone();
                    v["app"] = json!(app);
                    v["hits"] = json!(0.0);
                    v["seconds"] = json!(0.0);
                    v
                });
                got["hits"] =
                    json!(got["hits"].as_f64().unwrap_or(0.0) + x["hits"].as_f64().unwrap_or(0.0));
                got["seconds"] = json!(
                    got["seconds"].as_f64().unwrap_or(0.0) + x["seconds"].as_f64().unwrap_or(0.0)
                );
            }
        }
        let mut top: Vec<Value> = lines.into_values().collect();
        top.sort_by(|a, b| {
            b["seconds"]
                .as_f64()
                .unwrap_or(0.0)
                .partial_cmp(&a["seconds"].as_f64().unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        top.truncate(LINES_SHOWN);
        let rows: Vec<Row> = top
            .iter()
            .map(|x| {
                let file = x["file"].as_str().unwrap_or_default();
                let base = std::path::Path::new(file)
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let code = x["code"]
                    .as_str()
                    .or(x["function"].as_str())
                    .unwrap_or_default();
                let app = x["app"].as_str().unwrap_or_default();
                let hits = x["hits"].as_f64().unwrap_or(0.0) as u64;
                with(
                    plain(
                        format!("{base}:{}  {code}", x["line"]),
                        vec![say(
                            "telemetry.hits_seconds",
                            &[
                                ("hits", thousands(hits).into()),
                                (
                                    "seconds",
                                    format!("{:.3}", x["seconds"].as_f64().unwrap_or(0.0)).into(),
                                ),
                            ],
                        )],
                    ),
                    |mono, logo_, tip, _| {
                        *mono = true;
                        *logo_ = Some(logo(app));
                        *tip = Some(format!(
                            "{}: {file}:{} ({})",
                            app_name(app),
                            x["line"],
                            x["function"].as_str().unwrap_or_default()
                        ));
                    },
                )
            })
            .collect();
        let title = (!rows.is_empty()).then(|| say("telemetry.top_lines", &[]));
        self.group("lines", title, rows);
    }

    /// A deps answer: line_profiler's row, for Line Profiling's Missing.
    pub fn took_deps(&mut self, reply: &Value) {
        self.line_profiler_dep = reply["deps"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|d| d["dep"] == "line_profiler")
            .cloned()
            .or(Some(json!({"present": true})));
        self.show_profiling();
    }

    /// The groups in the page's order: (key, title, rows).
    pub fn shown(&self) -> Vec<(&'static str, Option<String>, Vec<Row>)> {
        GROUPS
            .iter()
            .filter_map(|k| self.groups.get(k).map(|(t, r)| (*k, t.clone(), r.clone())))
            .collect()
    }
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A count as the page says it: 950, 12.3k, 1.2M.
pub fn said_count(n: f64) -> String {
    if n.abs() >= 1e6 {
        format!("{:.1}M", n / 1e6)
    } else if n.abs() >= 1e4 {
        format!("{:.1}k", n / 1e3)
    } else {
        thousands(n.abs() as u64)
    }
}

fn where_said(screen: Option<&str>, part: Option<&str>) -> String {
    let both: Vec<&str> = [screen, part]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    if both.is_empty() {
        "–".into()
    } else {
        both.join(" · ")
    }
}

fn count_title(c: &Value) -> String {
    let name = c["name"].as_str().unwrap_or_default();
    if matches!(c["kind"].as_str(), Some("part" | "menu")) {
        if let Some((entity, key)) = name.split_once("|copy:") {
            let part = if has(key) {
                say(key, &[])
            } else {
                key.to_owned()
            };
            return format!("{entity} · {part}");
        }
        if let Some((entity, part)) = name.split_once('/') {
            return format!("{entity} · {part}");
        }
    }
    name.to_owned()
}

fn count_row(c: &Value, slow: bool) -> Row {
    let count = c["count"].as_f64().unwrap_or(0.0);
    let mut values = vec![say(
        "telemetry.error_times",
        &[("count", (count as u64).into())],
    )];
    if slow {
        let ms = 1000.0 * c["seconds"].as_f64().unwrap_or(0.0) / count.max(1.0);
        values.insert(
            0,
            say("telemetry.average_ms", &[("ms", format!("{ms:.1}").into())]),
        );
    } else if c["kind"] == "screen" && c["seconds"].as_f64().unwrap_or(0.0) > 0.0 {
        values.insert(0, span(c["seconds"].as_f64().unwrap_or(0.0)));
    }
    let mono = matches!(
        c["kind"].as_str(),
        Some("op" | "callback" | "function" | "subprocess")
    );
    let app = c["app"].as_str().unwrap_or_default().to_owned();
    let tip = format!(
        "{}: {}",
        c["kind"].as_str().unwrap_or_default(),
        c["name"].as_str().unwrap_or_default()
    );
    with(plain(count_title(c), values), |m, l, t, fit| {
        *m = mono;
        *l = Some(logo(&app));
        *t = Some(tip);
        *fit = true;
    })
}

fn error_lines(e: &Value) -> Vec<Row> {
    let mut out = vec![];
    let mono_row = |title: String, value: String, mono: bool| {
        with(plain(title, vec![value]), |m, _, _, fit| {
            *m = mono;
            *fit = true;
        })
    };
    if let Some(file) = e["file"].as_str() {
        let mut at = format!("{file}:{}", e["line"]);
        if let Some(f) = e["function"].as_str() {
            at.push(' ');
            at.push_str(f);
        }
        out.push(mono_row(say("telemetry.error_where", &[]), at, true));
    }
    if let Some(op) = e["wire_op"].as_str() {
        let code = e
            .get("code")
            .filter(|c| !c.is_null())
            .map(|c| {
                format!(
                    " · {}",
                    c.as_str().map_or_else(|| c.to_string(), str::to_owned)
                )
            })
            .unwrap_or_default();
        out.push(mono_row(
            say("telemetry.error_op", &[]),
            format!("{op}{code}"),
            false,
        ));
    } else if let Some(code) = e.get("code").filter(|c| !c.is_null()) {
        out.push(mono_row(
            say("telemetry.error_code", &[]),
            code.as_str()
                .map_or_else(|| code.to_string(), str::to_owned),
            false,
        ));
    }
    if e["screen"].is_string() || e["part"].is_string() {
        out.push(mono_row(
            say("telemetry.error_screen", &[]),
            where_said(e["screen"].as_str(), e["part"].as_str()),
            false,
        ));
    }
    for c in e["crumbs"].as_array().into_iter().flatten().rev() {
        let action = c["action"].as_str().unwrap_or_default();
        let key = format!("telemetry.action_{action}");
        let title = if has(&key) {
            say(&key, &[])
        } else {
            action.to_owned()
        };
        out.push(with(
            plain(
                title,
                vec![
                    where_said(
                        c["screen"].as_str(),
                        c["part"].as_str().or(c["widget"].as_str()),
                    ),
                    when::time_ago(c["at"].as_f64().unwrap_or(0.0)),
                ],
            ),
            |_, _, _, fit| *fit = true,
        ));
    }
    if e["commit"].is_string() || !e["wire"].is_null() {
        out.push(mono_row(
            say("telemetry.error_version", &[]),
            say(
                "telemetry.version_of",
                &[
                    ("commit", e["commit"].as_str().unwrap_or("–").into()),
                    (
                        "wire",
                        e["wire"]
                            .as_i64()
                            .map_or_else(|| "–".into(), |w| w.to_string())
                            .into(),
                    ),
                ],
            ),
            true,
        ));
    }
    if let Some(first) = e["first"].as_f64()
        && e["count"].as_u64().unwrap_or(1) > 1
    {
        out.push(mono_row(
            say("telemetry.error_first", &[]),
            when::time_ago(first),
            false,
        ));
    }
    out
}

fn link_row(r: &Value) -> Row {
    let name = r["name"].as_str().or(r["host"].as_str()).unwrap_or("–");
    let kind = r["kind"].as_str().unwrap_or_default();
    let title = if kind == "up" {
        say(
            "telemetry.link_up",
            &[
                ("name", name.into()),
                (
                    "down",
                    span(r["down_seconds"].as_f64().unwrap_or(0.0)).into(),
                ),
            ],
        )
    } else {
        say(
            if kind == "down" {
                "telemetry.link_down"
            } else {
                "telemetry.link_failed"
            },
            &[
                ("name", name.into()),
                ("reason", r["reason"].as_str().unwrap_or("–").into()),
            ],
        )
    };
    let mut bits: Vec<String> = vec![];
    if let Some(place) = r["place"].as_str() {
        bits.push(place.to_owned());
    }
    if kind == "down"
        && let Some(up) = r["up_seconds"].as_f64()
    {
        bits.push(say("telemetry.link_was_up", &[("span", span(up).into())]));
    }
    if kind != "down"
        && let Some(n) = r["attempts"].as_u64().filter(|n| *n > 0)
    {
        bits.push(say("telemetry.link_tries", &[("count", n.into())]));
    }
    if let Some(cause) = r["cause"].as_str() {
        bits.push(cause.to_owned());
    }
    if let Some(error) = r["error"].as_str().filter(|e| !e.is_empty()) {
        bits.push(error.chars().take(80).collect());
    }
    Row::Plain {
        title,
        values: vec![when::time_ago(r["at"].as_f64().unwrap_or(0.0))],
        sensitive: true,
        mono: false,
        logo: Some(logo(r["app"].as_str().unwrap_or_default())),
        tip: r["error"].as_str().map(str::to_owned),
        fit: false,
        subtitle: Some(bits.join(" · ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_rows_and_procs() {
        let mut t = Telemetry::new();
        let state = json!({"on": true, "machine": true, "line_profiler": true});
        t.took(
            &read_msg(0.0, &["metrics"], None),
            &json!({"state": state, "metrics": [{"at": 10.0, "memory_total": 16e9, "memory_used": 11e9,
                "procs": [{"app": "host", "pid": 1, "cpu": 2.0, "rss": 1e8}, {"app": "baude", "pid": 2, "cpu": 5.0, "rss": 2e8}]}]}),
        );
        let groups = t.shown();
        assert!(groups.iter().any(|(k, ..)| *k == "machine"));
        let Some((_, _, rows)) = groups.iter().find(|(k, ..)| *k == "processes") else {
            panic!()
        };
        let Row::Procs(table) = &rows[0] else {
            panic!()
        };
        assert_eq!(table.lines[0].name, app_name("baude"));
        assert_eq!(level(0.0, 10.0), 0);
        assert_eq!(level(10.0, 10.0), 4);
    }
}
