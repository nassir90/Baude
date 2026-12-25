//! Settings → Telemetry as both desktop frontends draw it: for the host picked beside New
//! session, Collect Telemetry and Sample the Machine, then what it keeps as telemetry_read answers: Tokens by Day (a
//! year's grid), Models, Machine (asked again every 5 s), Local Models, Processes (a sortable table with sparklines
//! and a Total), Memory, Most Used, Slowest, Errors, Connections and Line Profiling with its Top Lines. Each group is
//! made into rows here, drawn by each frontend's one renderer, in a fixed order, never taken out and put back.

use std::collections::BTreeMap;

use baude_wire::{
    Integer,
    types::{
        TelemetryCount, TelemetryCountApp, TelemetryCountKind,
        TelemetryCrumbAction, TelemetryError, TelemetryErrorApp, TelemetryErrorCode, TelemetryLink,
        TelemetryLinkApp, TelemetryLinkKind, TelemetryLocalModelProvider, TelemetryMemoryApp,
        TelemetryProc, TelemetryProcApp, TelemetryProfile, TelemetryProfileApp,
        TelemetryProfilingApp, TelemetryRead, TelemetryReadOp, TelemetryReadReply,
        TelemetryReadWhatItem, TelemetrySet, TelemetrySetOp, TelemetrySetReply, TelemetryState,
    },
};

use crate::{
    chat::fmt_tokens,
    connection::Client,
    copy::{has, say},
    host_ask,
    models::RawModel,
    size::{self, Bytes},
    when::{self, span},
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
pub const GROUPS: [&str; 15] = [
    "error",
    "tokens",
    "models",
    "machine",
    "disk",
    "local",
    "processes",
    "memory",
    "used",
    "slowest",
    "errors",
    "freezes",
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

fn proc_app_str(app: TelemetryProcApp) -> &'static str {
    match app {
        TelemetryProcApp::Host => "host",
        TelemetryProcApp::Baude => "baude",
        TelemetryProcApp::Record => "record",
        TelemetryProcApp::Emission => "emission",
        TelemetryProcApp::Multiplex => "multiplex",
        TelemetryProcApp::Phone => "phone",
    }
}

fn error_app_str(app: TelemetryErrorApp) -> &'static str {
    match app {
        TelemetryErrorApp::Host => "host",
        TelemetryErrorApp::Baude => "baude",
        TelemetryErrorApp::Record => "record",
        TelemetryErrorApp::Phone => "phone",
        TelemetryErrorApp::Emission => "emission",
    }
}

fn count_app_str(app: Option<TelemetryCountApp>) -> &'static str {
    match app {
        Some(TelemetryCountApp::Host) => "host",
        Some(TelemetryCountApp::Baude) => "baude",
        Some(TelemetryCountApp::Record) => "record",
        Some(TelemetryCountApp::Phone) => "phone",
        Some(TelemetryCountApp::Emission) => "emission",
        None => "",
    }
}

fn count_kind_str(kind: TelemetryCountKind) -> &'static str {
    match kind {
        TelemetryCountKind::Part => "part",
        TelemetryCountKind::Menu => "menu",
        TelemetryCountKind::Screen => "screen",
        TelemetryCountKind::Op => "op",
        TelemetryCountKind::Callback => "callback",
        TelemetryCountKind::Function => "function",
        TelemetryCountKind::Subprocess => "subprocess",
    }
}

fn link_app_str(app: Option<TelemetryLinkApp>) -> &'static str {
    match app {
        Some(TelemetryLinkApp::Phone) => "phone",
        Some(TelemetryLinkApp::Baude) => "baude",
        Some(TelemetryLinkApp::Record) => "record",
        None => "",
    }
}

fn memory_app_str(app: TelemetryMemoryApp) -> &'static str {
    match app {
        TelemetryMemoryApp::Host => "host",
        TelemetryMemoryApp::Baude => "baude",
        TelemetryMemoryApp::Record => "record",
        TelemetryMemoryApp::Phone => "phone",
    }
}

fn profile_app_str(app: TelemetryProfileApp) -> &'static str {
    match app {
        TelemetryProfileApp::Host => "host",
        TelemetryProfileApp::Baude => "baude",
        TelemetryProfileApp::Record => "record",
    }
}

fn profiling_app_str(app: TelemetryProfilingApp) -> &'static str {
    match app {
        TelemetryProfilingApp::Host => "host",
        TelemetryProfilingApp::Baude => "baude",
        TelemetryProfilingApp::Record => "record",
    }
}

fn crumb_action_str(action: TelemetryCrumbAction) -> &'static str {
    match action {
        TelemetryCrumbAction::Click => "click",
        TelemetryCrumbAction::Menu => "menu",
        TelemetryCrumbAction::Open => "open",
    }
}

fn int_i64(n: &Integer) -> i64 {
    n.as_i64().unwrap_or(0)
}

fn int_f64(n: &Integer) -> f64 {
    n.as_number().as_f64().unwrap_or(0.0)
}

fn opt_int_i64(v: &Option<Option<Integer>>) -> Option<i64> {
    v.as_ref().and_then(Option::as_ref).and_then(Integer::as_i64)
}

fn opt_int_f64(v: &Option<Option<Integer>>) -> Option<f64> {
    v.as_ref()
        .and_then(Option::as_ref)
        .and_then(|n| n.as_number().as_f64())
}

fn json_number(n: f64) -> serde_json::Number {
    serde_json::Number::from_f64(n).unwrap_or_else(|| serde_json::Number::from(0))
}

/// Typed wire request sent by Settings → Telemetry.
#[derive(Clone, Debug, PartialEq)]
pub enum TelemetryRequest {
    Read(TelemetryRead),
    Set(TelemetrySet),
}

/// Typed wire reply accepted by [`Telemetry::took`].
#[derive(Clone, Debug, PartialEq)]
pub enum TelemetryReply {
    Read(Box<TelemetryReadReply>),
    Set(TelemetrySetReply),
    Error(String),
}

impl TelemetryRequest {
    /// Send this request over a host client and decode its typed reply.
    pub async fn send(&self, client: Option<Client>) -> TelemetryReply {
        match self {
            Self::Read(req) => match host_ask::call::<TelemetryRead, TelemetryReadReply>(client, req).await {
                Ok(reply) => TelemetryReply::Read(Box::new(reply)),
                Err(err) => TelemetryReply::Error(err),
            },
            Self::Set(req) => match host_ask::call::<TelemetrySet, TelemetrySetReply>(client, req).await {
                Ok(reply) => TelemetryReply::Set(reply),
                Err(err) => TelemetryReply::Error(err),
            },
        }
    }
}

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

/// A size as memory's said: 1.2 GB, 340 MB.
fn said_size(n: Option<f64>) -> String {
    size::said(n, Bytes::Memory)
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

/// Token counts by kind, shared by day summaries, model summaries, and year totals.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TokenCounts {
    pub input: f64,
    pub cache_write: f64,
    pub cache_read: f64,
    pub output: f64,
    pub input_with_cache: f64,
}

impl TokenCounts {
    fn get(&self, kind: &str) -> f64 {
        match kind {
            "input" => self.input,
            "cache_write" => self.cache_write,
            "cache_read" => self.cache_read,
            "output" => self.output,
            "input_with_cache" => self.input_with_cache,
            _ => 0.0,
        }
    }
}

/// A day's or model's tokens, each kind apart ("1.2M In · 30M Cache Reads · 50k Out").
pub fn said_tokens(t: &TokenCounts) -> String {
    [
        "input_with_cache",
        "input",
        "cache_write",
        "cache_read",
        "output",
    ]
    .iter()
    .filter(|k| t.get(k) > 0.0 || **k == "output")
    .map(|k| {
        say(
            &format!("telemetry.day_{k}"),
            &[("tokens", tokens(t.get(k)).into())],
        )
    })
    .collect::<Vec<_>>()
    .join(" · ")
}

/// A day's tooltip.
pub fn day_tip(day: jiff::civil::Date, t: &TokenCounts) -> String {
    say(
        "telemetry.day_tokens",
        &[
            ("day", day.strftime("%a %-d %b %Y").to_string().into()),
            ("tokens", said_tokens(t).into()),
        ],
    )
}

fn token_rows(t: &TokenCounts) -> Vec<Row> {
    KINDS
        .iter()
        .filter(|(k, _)| *k != "input_with_cache" || t.get(k) > 0.0)
        .map(|(k, name)| plain(say(name, &[]), vec![tokens(t.get(k))]))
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
fn proc_names<T: Clone>(procs: &[T], app_pid: impl Fn(&T) -> (&str, i64)) -> Vec<(T, String)> {
    let mut procs: Vec<T> = procs.to_vec();
    procs.sort_by_key(|p| {
        let (app, pid) = app_pid(p);
        (APPS.iter().position(|(a, ..)| *a == app).unwrap_or(99), pid)
    });
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for p in &procs {
        let (app, _) = app_pid(p);
        *count.entry(app.to_owned()).or_default() += 1;
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    procs
        .into_iter()
        .map(|p| {
            let app = app_pid(&p).0.to_owned();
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
    pub state: Option<TelemetryState>,
    pub groups: BTreeMap<&'static str, (Option<String>, Vec<Row>)>,
    pub sampled: Option<f64>,
    pub proc_history: BTreeMap<i64, Vec<(f64, Option<f64>, Option<f64>)>>,
    pub procs: Vec<TelemetryProc>,
    pub procs_at: Option<f64>,
    pub proc_sort: String,
    pub profiles: Vec<TelemetryProfile>,
    pub host_models: Vec<RawModel>,
    pub ticks: u64,
}

pub fn read_msg(
    from: f64,
    what: &[TelemetryReadWhatItem],
    limit: Option<u64>,
) -> TelemetryRequest {
    TelemetryRequest::Read(TelemetryRead {
        op: TelemetryReadOp::Value,
        req: None,
        trace: None,
        from: json_number(from),
        to: None,
        what: Some(what.to_vec()),
        limit: limit.map(|l| Some((l as i64).into())),
    })
}

pub fn set_msg(key: &str, on: bool) -> TelemetryRequest {
    let mut req = TelemetrySet {
        op: TelemetrySetOp::Value,
        req: None,
        trace: None,
        on: None,
        line_profiling: None,
        trace_memory: None,
        app: None,
        functions: None,
        default: None,
        machine: None,
    };
    match key {
        "on" => req.on = Some(Some(on)),
        "line_profiling" => req.line_profiling = Some(Some(on)),
        "trace_memory" => req.trace_memory = Some(Some(on)),
        "machine" => req.machine = Some(on),
        _ => {}
    }
    TelemetryRequest::Set(req)
}

impl Telemetry {
    pub fn new() -> Self {
        Self {
            proc_sort: "cpu".into(),
            ..Default::default()
        }
    }

    /// The reads the page makes as it opens.
    pub fn first_reads() -> Vec<TelemetryRequest> {
        use TelemetryReadWhatItem::*;
        let now = when::now();
        vec![
            read_msg(now - ((WEEKS * 7 + 7) * 86400) as f64, &[Usage], None),
            read_msg(now - PROCS_HISTORY_S, &[Metrics], Some(300)),
            read_msg(now, &[LocalModels], None),
            read_msg(now - 3600.0, &[Profiles], Some(500)),
            read_msg(now - ERRORS_DAYS * 86400.0, &[Errors], Some(ERRORS_SHOWN as u64)),
            read_msg(now - COUNTS_DAYS * 86400.0, &[Counted], Some(2000)),
            read_msg(now - LINKS_DAYS * 86400.0, &[Links], Some(2000)),
            read_msg(now - PROCS_HISTORY_S, &[Memory], Some(400)),
        ]
    }

    /// The reads each REFRESH_S tick makes while the page is shown.
    pub fn tick_reads(&mut self) -> Vec<TelemetryRequest> {
        use TelemetryReadWhatItem::*;
        let Some(state) = self.state.clone() else {
            return vec![];
        };
        let now = when::now();
        let on = state.on;
        let machine = state.machine == Some(true);
        let mut out = vec![];
        if !on {
            if machine && self.ticks % (60 / REFRESH_S) == 0 {
                out.push(read_msg(now - 180.0, &[Metrics], Some(5)));
                out.push(read_msg(now, &[LocalModels], None));
            }
            self.ticks += 1;
            return out;
        }
        out.push(read_msg(
            self.sampled
                .unwrap_or(0.0)
                .max(now - 3.0 * REFRESH_S as f64),
            &[Metrics],
            Some(20),
        ));
        out.push(read_msg(now, &[LocalModels], None));
        self.ticks += 1;
        if self.ticks % (PROFILE_S / REFRESH_S) == 0 {
            out.push(read_msg(
                now - ERRORS_DAYS * 86400.0,
                &[Errors],
                Some(ERRORS_SHOWN as u64),
            ));
            out.push(read_msg(
                now - COUNTS_DAYS * 86400.0,
                &[Counted],
                Some(2000),
            ));
            out.push(read_msg(now - LINKS_DAYS * 86400.0, &[Links], Some(2000)));
            out.push(read_msg(now - PROCS_HISTORY_S, &[Memory], Some(400)));
            if state.line_profiling {
                out.push(read_msg(now - 3600.0, &[Profiles], Some(500)));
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

    /// An answer taken: what it read drawn into its group.
    pub fn took(&mut self, req: &TelemetryRequest, reply: &TelemetryReply) {
        match (req, reply) {
            (TelemetryRequest::Set(_), TelemetryReply::Set(r)) => {
                self.took_state(&r.state);
            }
            (TelemetryRequest::Set(_), _) => {}
            (TelemetryRequest::Read(read_req), TelemetryReply::Error(error)) => {
                let what = read_req.what.as_deref().and_then(|w| w.first().copied());
                if matches!(
                    what,
                    Some(
                        TelemetryReadWhatItem::Usage
                            | TelemetryReadWhatItem::Metrics
                            | TelemetryReadWhatItem::Errors
                            | TelemetryReadWhatItem::Counted
                            | TelemetryReadWhatItem::Profiles
                    )
                ) {
                    self.group("error", None, vec![dim(error)]);
                }
            }
            (TelemetryRequest::Read(read_req), TelemetryReply::Read(r)) => {
                self.took_state(&r.state);
                // (what Baude takes of the disk, with every read: BaudeInternal#620)
                if let Some(disk) = r.disk.as_ref().and_then(Option::as_ref) {
                    self.took_disk(disk);
                }
                let what = read_req.what.as_deref().and_then(|w| w.first().copied());
                match what {
                    Some(TelemetryReadWhatItem::Usage) => self.took_usage(r),
                    Some(TelemetryReadWhatItem::Metrics) => self.took_metrics(r),
                    Some(TelemetryReadWhatItem::LocalModels) => self.took_local(r),
                    Some(TelemetryReadWhatItem::Profiles) => {
                        self.profiles = r.profiles.clone().unwrap_or_default();
                        self.show_profiling();
                    }
                    Some(TelemetryReadWhatItem::Errors) => self.took_errors(r),
                    Some(TelemetryReadWhatItem::Counted) => self.took_counts(r),
                    Some(TelemetryReadWhatItem::Links) => self.took_links(r),
                    Some(TelemetryReadWhatItem::Memory) => self.took_memory(r),
                    _ => {}
                }
            }
            (TelemetryRequest::Read(_), TelemetryReply::Set(r)) => {
                self.took_state(&r.state);
            }
        }
    }

    pub fn took_state(&mut self, state: &TelemetryState) {
        self.state = Some(state.clone());
        let on = state.on;
        let machine = state.machine == Some(true);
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
        let on = self.state.as_ref().is_some_and(|s| s.on);
        let machine = self.state.as_ref().and_then(|s| s.machine);
        vec![
            Row::Switch {
                title: say("telemetry.collect", &[]),
                key: "on",
                on,
                sensitive: self.state.is_some(),
                visible: true,
                tip: None,
            },
            Row::Switch {
                title: say("telemetry.sample_machine", &[]),
                key: "machine",
                on: machine != Some(false),
                sensitive: machine.is_some(),
                visible: machine.is_some(),
                tip: Some(say("telemetry.sample_machine_tip", &[])),
            },
        ]
    }

    /// What Baude takes of its host's disk: its total, then each part (a folder, ~ for home; the agents' transcripts),
    /// the largest first, with how many files.
    fn took_disk(&mut self, disk: &baude_wire::types::TelemetryDisk) {
        let bytes = |n: &baude_wire::Integer| n.as_i64().map(|b| b as f64);
        let mut total = plain(say("telemetry.disk_total", &[]), vec![said_size(bytes(&disk.total))]);
        if let Row::Plain { tip, .. } = &mut total {
            *tip = Some(say("telemetry.disk_total_tip", &[]));
        }
        let mut rows = vec![total];
        for part in &disk.parts {
            let title = part.path.clone().flatten().unwrap_or_else(|| say("telemetry.disk_transcripts", &[]));
            let files = part.files.as_i64().unwrap_or(0);
            // (its size and files in one, as the phone has them)
            let said = say(
                "telemetry.disk_files",
                &[("size", said_size(bytes(&part.bytes)).into()), ("n", files.into())],
            );
            let mut row = plain(title, vec![said]);
            if let Row::Plain { mono, .. } = &mut row {
                *mono = part.path.as_ref().is_some_and(Option::is_some);
            }
            rows.push(row);
        }
        self.group("disk", Some(say("telemetry.disk", &[])), rows);
    }

    fn took_usage(&mut self, reply: &TelemetryReadReply) {
        let usage = reply.usage.as_ref().and_then(Option::as_ref);
        let days_in = usage.map(|u| u.days.as_slice()).unwrap_or(&[]);
        let (first, today) = grid_span();
        let mut days = vec![];
        let mut d = first;
        while d <= today {
            let key = d.to_string();
            let found = days_in.iter().find(|x| x.day == key);
            let counts = found
                .map(|x| TokenCounts {
                    input: int_f64(&x.input),
                    cache_write: int_f64(&x.cache_write),
                    cache_read: int_f64(&x.cache_read),
                    output: int_f64(&x.output),
                    input_with_cache: int_f64(&x.input_with_cache),
                })
                .unwrap_or_default();
            days.push(Day {
                tip: day_tip(d, &counts),
                tokens: found.map_or(0.0, |x| int_f64(&x.tokens)),
                day: key,
            });
            d = d.tomorrow().unwrap_or(today);
            if d == today && days.last().is_some_and(|l| l.day == today.to_string()) {
                break;
            }
        }
        let mut rows = vec![Row::Grid { days }];
        if let Some(c) = usage.and_then(|u| u.combos.first()) {
            let value = c.model.as_str();
            let effort = c.effort.as_ref().and_then(Option::as_deref);
            rows.push(with(
                plain(
                    say("telemetry.most_used", &[]),
                    vec![say(
                        "telemetry.model_effort",
                        &[
                            ("model", crate::models::name_among(value, &self.host_models).into()),
                            ("effort", effort_said(effort).into()),
                        ],
                    )],
                ),
                |_, _, tip, _| *tip = Some(value.to_owned()),
            ));
        }
        let mut totals = TokenCounts::default();
        for x in days_in {
            totals.input += int_f64(&x.input);
            totals.cache_write += int_f64(&x.cache_write);
            totals.cache_read += int_f64(&x.cache_read);
            totals.output += int_f64(&x.output);
            totals.input_with_cache += int_f64(&x.input_with_cache);
        }
        rows.extend(token_rows(&totals));
        self.group(
            "tokens",
            Some(say("telemetry.tokens_by_day", &[])),
            vec![Row::Boxed(rows)],
        );
        let models: Vec<Row> = usage
            .into_iter()
            .flat_map(|u| u.models.iter())
            .map(|m| {
                let value = m.model.as_str();
                let counts = TokenCounts {
                    input: int_f64(&m.input),
                    cache_write: int_f64(&m.cache_write),
                    cache_read: int_f64(&m.cache_read),
                    output: int_f64(&m.output),
                    input_with_cache: int_f64(&m.input_with_cache),
                };
                Row::Expander {
                    key: value.to_owned(),
                    title: crate::models::name_among(value, &self.host_models),
                    subtitle: None,
                    logo: None,
                    suffix: vec![say(
                        "telemetry.turns",
                        &[("turns", (int_i64(&m.turns).max(0) as u64).into())],
                    )],
                    tip: Some(value.to_owned()),
                    children: token_rows(&counts),
                    expanded: false,
                }
            })
            .collect();
        let title = (!models.is_empty()).then(|| say("telemetry.models", &[]));
        self.group("models", title, models);
    }

    fn took_metrics(&mut self, reply: &TelemetryReadReply) {
        let Some(state) = self.state.clone() else {
            return;
        };
        if !state.on && state.machine != Some(true) {
            return;
        }
        let samples = reply.metrics.as_deref().unwrap_or(&[]);
        let Some(s) = samples.last() else { return };
        self.sampled = s.at.as_f64();
        let mut rows = vec![];
        if let Some(load) = s
            .load
            .as_ref()
            .and_then(Option::as_deref)
            .filter(|l| !l.is_empty())
        {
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
            (
                "bot_memory.title",
                opt_int_f64(&s.memory_used),
                opt_int_f64(&s.memory_total),
            ),
            (
                "telemetry.swap",
                opt_int_f64(&s.swap_used),
                opt_int_f64(&s.swap_total),
            ),
        ] {
            if total.unwrap_or(0.0) > 0.0 {
                rows.push(plain(
                    say(key, &[]),
                    vec![say(
                        "telemetry.memory_of",
                        &[
                            ("used", said_size(used).into()),
                            ("total", said_size(total).into()),
                        ],
                    )],
                ));
            }
        }
        let pressure = s.memory_pressure.as_ref().and_then(Option::as_deref);
        let stall = s
            .memory_stall
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(serde_json::Number::as_f64);
        if pressure.is_some() || stall.is_some() {
            let said = match pressure {
                Some(p) if has(&format!("telemetry.pressure_{p}")) => {
                    say(&format!("telemetry.pressure_{p}"), &[])
                }
                Some(p) => p.to_owned(),
                None => say(
                    "telemetry.stalled",
                    &[("percent", format!("{:.1}", stall.unwrap_or(0.0)).into())],
                ),
            };
            rows.push(plain(say("telemetry.memory_pressure", &[]), vec![said]));
        }
        if let Some(disk_total) = opt_int_f64(&s.disk_total).filter(|t| *t > 0.0) {
            rows.push(plain(
                say("telemetry.disk", &[]),
                vec![say(
                    "telemetry.memory_of",
                    &[
                        ("used", said_size(opt_int_f64(&s.disk_used)).into()),
                        ("total", said_size(Some(disk_total)).into()),
                    ],
                )],
            ));
        }
        if let (Some(disk_read), Some(disk_write)) =
            (opt_int_f64(&s.disk_read), opt_int_f64(&s.disk_write))
        {
            rows.push(plain(
                say("telemetry.disk_activity", &[]),
                vec![say(
                    "telemetry.disk_rates",
                    &[
                        ("read", said_size(Some(disk_read)).into()),
                        ("written", said_size(Some(disk_write)).into()),
                    ],
                )],
            ));
        }
        if let Some(battery) = opt_int_f64(&s.battery) {
            let key = if s.battery_charging.flatten() == Some(true) {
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
        let with_procs: Vec<_> = samples.iter().filter(|x| x.procs.is_some()).collect();
        let Some(last) = with_procs.last() else {
            return;
        };
        if last.at.as_f64() == self.procs_at {
            return;
        }
        self.procs_at = last.at.as_f64();
        for x in &with_procs {
            let at = x.at.as_f64().unwrap_or(0.0);
            for p in x.procs.iter().flatten() {
                let hist = self.proc_history.entry(int_i64(&p.pid)).or_default();
                if hist.last().is_none_or(|h| at > h.0) {
                    let cpu = p
                        .cpu
                        .as_ref()
                        .and_then(Option::as_ref)
                        .and_then(serde_json::Number::as_f64);
                    let rss = opt_int_f64(&p.rss);
                    hist.push((at, cpu, rss));
                }
            }
        }
        let since = self.procs_at.unwrap_or(0.0) - PROCS_HISTORY_S;
        for h in self.proc_history.values_mut() {
            h.retain(|x| x.0 >= since);
        }
        self.proc_history.retain(|_, h| !h.is_empty());
        self.procs = last
            .procs
            .iter()
            .flatten()
            .filter(|p| {
                let app = proc_app_str(p.app);
                APPS.iter().any(|(a, ..)| *a == app)
            })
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
        let mut named = proc_names(&self.procs, |p| (proc_app_str(p.app), int_i64(&p.pid)));
        let metric = |p: &TelemetryProc, k: &str| -> Option<f64> {
            if k == "rss" {
                opt_int_f64(&p.rss)
            } else {
                p.cpu
                    .as_ref()
                    .and_then(Option::as_ref)
                    .and_then(serde_json::Number::as_f64)
            }
        };
        named.sort_by(|a, b| {
            let (x, y) = (metric(&a.0, &key), metric(&b.0, &key));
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
                    .get(&int_i64(&p.pid))
                    .cloned()
                    .unwrap_or_default();
                let cpu = p
                    .cpu
                    .as_ref()
                    .and_then(Option::as_ref)
                    .and_then(serde_json::Number::as_f64);
                let rss = opt_int_f64(&p.rss);
                ProcLine {
                    logo: logo(proc_app_str(p.app)),
                    name: name.clone(),
                    cpu_points: points(&hist, |x| x.1, top_cpu),
                    rss_points: points(&hist, |x| x.2, top_rss),
                    cpu: said_cpu(cpu),
                    rss: said_size(rss),
                }
            })
            .collect();
        let cpus: Vec<f64> = self
            .procs
            .iter()
            .filter_map(|p| {
                p.cpu
                    .as_ref()
                    .and_then(Option::as_ref)
                    .and_then(serde_json::Number::as_f64)
            })
            .collect();
        let rsses: Vec<f64> = self
            .procs
            .iter()
            .filter_map(|p| opt_int_f64(&p.rss))
            .collect();
        let table = ProcTable {
            sort: key,
            lines,
            total_cpu: said_cpu((!cpus.is_empty()).then(|| cpus.iter().sum())),
            total_rss: said_size((!rsses.is_empty()).then(|| rsses.iter().sum())),
        };
        self.group(
            "processes",
            Some(say("side_panel.processes", &[])),
            vec![Row::Procs(table)],
        );
    }

    fn took_local(&mut self, reply: &TelemetryReadReply) {
        let Some(state) = self.state.clone() else {
            return;
        };
        let Some(loaded) = reply.local_models.as_deref() else {
            return;
        };
        if !state.on && state.machine != Some(true) {
            return;
        }
        let title = Some(say("telemetry.local_models", &[]));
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
                let bytes = opt_int_f64(&m.bytes);
                let vram = opt_int_f64(&m.vram);
                let size = said_size(bytes);
                let size = match (vram, bytes) {
                    (Some(v), Some(b)) if v < b => say(
                        "telemetry.model_gpu",
                        &[
                            ("size", size.into()),
                            ("gpu", said_size(Some(v)).into()),
                        ],
                    ),
                    _ => size,
                };
                let (provider, provider_name) = match m.provider {
                    TelemetryLocalModelProvider::Mlx => ("mlx", "MLX"),
                    TelemetryLocalModelProvider::Ollama => ("ollama", "Ollama"),
                };
                Row::Expander {
                    key: format!("{provider}/{}", m.model),
                    title: if m.name.is_empty() {
                        m.model.clone()
                    } else {
                        m.name.clone()
                    },
                    subtitle: Some(say(
                        "telemetry.model_chats",
                        &[
                            ("chats", m.chats.len().into()),
                            ("provider", provider_name.into()),
                        ],
                    )),
                    logo: None,
                    suffix: vec![size],
                    tip: None,
                    expanded: !m.chats.is_empty(),
                    children: m
                        .chats
                        .iter()
                        .map(|c| {
                            plain(
                                c.title
                                    .as_ref()
                                    .and_then(Option::as_deref)
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| say("common.untitled", &[])),
                                vec![say(
                                    "telemetry.chat_cache",
                                    &[
                                        (
                                            "tokens",
                                            opt_int_f64(&c.tokens)
                                                .map_or_else(|| "–".into(), tokens)
                                                .into(),
                                        ),
                                        (
                                            "cache",
                                            said_size(opt_int_f64(&c.cache)).into(),
                                        ),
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

    /// The times Baude's window stood still on this machine (freezes), the newest first: for that machine's page.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn took_freezes(&mut self, freezes: &[crate::freezes::Freeze]) {
        let mut rows: Vec<Row> = freezes.iter().take(ERRORS_SHOWN).map(freeze_row).collect();
        if rows.is_empty() {
            rows.push(dim(say("telemetry.no_freezes", &[])));
        }
        self.group("freezes", Some(say("telemetry.freezes", &[])), rows);
    }

    fn took_errors(&mut self, reply: &TelemetryReadReply) {
        let title = Some(say("telemetry.errors", &[]));
        let errors = reply.errors.as_deref().unwrap_or(&[]);
        if errors.is_empty() {
            self.group("errors", title, vec![dim(say("telemetry.no_errors", &[]))]);
            return;
        }
        let rows = errors
            .iter()
            .map(|e| {
                let kind = e.r#type.as_str();
                let message = e.message.as_str();
                let title = if !message.is_empty() && message != kind {
                    format!("{kind}: {message}")
                } else {
                    kind.to_owned()
                };
                let app = error_app_str(e.app);
                Row::Expander {
                    key: format!("{app}:{}", e.fingerprint),
                    title,
                    subtitle: None,
                    logo: Some(logo(app)),
                    suffix: vec![
                        when::time_ago(e.last.as_f64().unwrap_or(0.0)),
                        say(
                            "telemetry.error_times",
                            &[("count", (int_i64(&e.count).max(0) as u64).into())],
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

    fn took_counts(&mut self, reply: &TelemetryReadReply) {
        let rows = reply.counted.as_deref().unwrap_or(&[]);
        let count = |c: &TelemetryCount| int_f64(&c.count);
        let secs = |c: &TelemetryCount| c.seconds.as_f64().unwrap_or(0.0);
        let mut used: Vec<&TelemetryCount> = rows
            .iter()
            .filter(|c| {
                matches!(
                    c.kind,
                    TelemetryCountKind::Part
                        | TelemetryCountKind::Menu
                        | TelemetryCountKind::Screen
                ) && c.app != Some(TelemetryCountApp::Host)
                    && count(c) > 0.0
            })
            .collect();
        used.sort_by(|a, b| {
            (count(b), secs(b))
                .partial_cmp(&(count(a), secs(a)))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut slow: Vec<&TelemetryCount> = rows
            .iter()
            .filter(|c| {
                matches!(
                    c.kind,
                    TelemetryCountKind::Part
                        | TelemetryCountKind::Menu
                        | TelemetryCountKind::Op
                        | TelemetryCountKind::Callback
                ) && count(c) > 0.0
            })
            .collect();
        let each = |c: &TelemetryCount| secs(c) / count(c);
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

    fn took_links(&mut self, reply: &TelemetryReadReply) {
        let mut rows: Vec<&TelemetryLink> = reply
            .links
            .iter()
            .flatten()
            .filter(|r| {
                matches!(
                    r.kind,
                    TelemetryLinkKind::Down | TelemetryLinkKind::Failed | TelemetryLinkKind::Up
                )
            })
            .collect();
        rows.reverse();
        rows.truncate(LINKS_SHOWN);
        if rows.is_empty() {
            self.drop("links");
            return;
        }
        let shown = rows.into_iter().map(link_row).collect();
        self.group("links", Some(say("telemetry.links", &[])), shown);
    }

    fn took_memory(&mut self, reply: &TelemetryReadReply) {
        let mut procs: BTreeMap<(usize, &'static str, i64), _> = BTreeMap::new();
        for r in reply.memory.iter().flatten() {
            let app = memory_app_str(r.app);
            let order = ["host", "baude", "record", "phone"]
                .iter()
                .position(|a| *a == app)
                .unwrap_or(9);
            procs.insert((order, app, opt_int_i64(&r.pid).unwrap_or(0)), r.clone());
        }
        if procs.is_empty() {
            self.drop("memory");
            return;
        }
        let trace_memory = self.state.as_ref().and_then(|s| s.trace_memory);
        let on = self.state.as_ref().is_some_and(|s| s.on);
        let mut rows = vec![Row::Switch {
            title: say("telemetry.trace_memory", &[]),
            key: "trace_memory",
            on: trace_memory == Some(true),
            sensitive: on,
            visible: trace_memory.is_some(),
            tip: None,
        }];
        let as_procs: Vec<_> = procs.into_values().collect();
        for (p, name) in proc_names(&as_procs, |p| {
            (memory_app_str(p.app), opt_int_i64(&p.pid).unwrap_or(0))
        }) {
            let totals: Vec<(String, f64)> = p
                .totals
                .iter()
                .flatten()
                .map(|t| (t.name.clone(), int_f64(&t.bytes)))
                .collect();
            let total = |k: &str| totals.iter().find(|(n, _)| n == k).map(|(_, b)| *b);
            let size = said_size(
                total("pss_total").or(total("rss")).or(total("footprint")));
            let subtitle = match (opt_int_f64(&p.objects), opt_int_i64(&p.trim)) {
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
            let mut children: Vec<Row> = p
                .sites
                .iter()
                .flatten()
                .filter(|s| opt_int_i64(&s.bytes_change).unwrap_or(0) > 0)
                .take(8)
                .map(|s| {
                    with(
                        plain(
                            s.r#where.as_str(),
                            vec![say(
                                "telemetry.memory_grew",
                                &[
                                    (
                                        "count",
                                        said_count(opt_int_f64(&s.count_change).unwrap_or(0.0))
                                            .into(),
                                    ),
                                    (
                                        "size",
                                        size::change(opt_int_f64(&s.bytes_change)).into(),
                                    ),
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
                        vec![size::change(Some(*v)).trim_start_matches('+').to_owned()],
                    ),
                    |mono, _, _, _| *mono = true,
                )
            }));
            let app = memory_app_str(p.app);
            let pid = opt_int_i64(&p.pid)
                .map_or_else(|| "null".to_owned(), |n| n.to_string());
            rows.push(Row::Expander {
                key: format!("{app}:{pid}"),
                title: name,
                subtitle: Some(subtitle),
                logo: Some(logo(app)),
                suffix: vec![],
                tip: None,
                children,
                expanded: false,
            });
        }
        self.group("memory", Some(say("bot_memory.title", &[])), rows);
    }

    /// Line Profiling (the host sampling its own code: nothing to install): its switch and each process's error.
    fn show_profiling(&mut self) {
        let Some(state) = self.state.clone() else {
            return;
        };
        let on = state.on;
        let mut rows = vec![Row::Switch {
            title: say("telemetry.line_profiling", &[]),
            key: "line_profiling",
            on: on && state.line_profiling,
            sensitive: on,
            visible: true,
            tip: None,
        }];
        for p in &state.profiling {
            let app = profiling_app_str(p.app);
            if let Some(error) = p
                .error
                .as_ref()
                .and_then(Option::as_deref)
                .filter(|e| !e.is_empty())
                && PROFILED.contains(&app)
            {
                rows.push(with(dim(error), |_, logo_, _, _| *logo_ = Some(logo(app))));
            }
        }
        self.group("profiling", None, rows);
        self.show_lines();
    }

    fn show_lines(&mut self) {
        struct AggLine {
            app: &'static str,
            file: String,
            line: i64,
            function: String,
            code: Option<String>,
            hits: u64,
            seconds: f64,
        }
        // (a build that says no lines has whole functions: told apart by name, not by the file and line they lack)
        let mut lines: BTreeMap<(&'static str, String, i64, String), AggLine> = BTreeMap::new();
        for p in &self.profiles {
            let app = profile_app_str(p.app);
            if !PROFILED.contains(&app) {
                continue;
            }
            for x in &p.lines {
                let line = int_i64(&x.line);
                let k = (app, x.file.clone(), line, if x.file.is_empty() { x.function.clone() } else { String::new() });
                let got = lines.entry(k).or_insert_with(|| AggLine {
                    app,
                    file: x.file.clone(),
                    line,
                    function: x.function.clone(),
                    code: x.code.as_ref().and_then(Option::as_deref).map(str::to_owned),
                    hits: 0,
                    seconds: 0.0,
                });
                got.hits = got.hits.saturating_add(int_i64(&x.hits).max(0) as u64);
                got.seconds += x.seconds.as_f64().unwrap_or(0.0);
            }
        }
        let mut top: Vec<AggLine> = lines.into_values().collect();
        top.sort_by(|a, b| {
            b.seconds
                .partial_cmp(&a.seconds)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        top.truncate(LINES_SHOWN);
        let rows: Vec<Row> = top
            .iter()
            .map(|x| {
                let base = std::path::Path::new(&x.file)
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let code = x.code.as_deref().unwrap_or(&x.function);
                let (shown, place) = if x.file.is_empty() {
                    (code.to_owned(), x.function.clone())
                } else {
                    (format!("{base}:{}  {code}", x.line), format!("{}:{} ({})", x.file, x.line, x.function))
                };
                with(
                    plain(
                        shown,
                        vec![say(
                            "telemetry.hits_seconds",
                            &[
                                ("hits", thousands(x.hits).into()),
                                ("seconds", format!("{:.3}", x.seconds).into()),
                            ],
                        )],
                    ),
                    |mono, logo_, tip, _| {
                        *mono = true;
                        *logo_ = Some(logo(x.app));
                        *tip = Some(format!("{}: {place}", app_name(x.app)));
                    },
                )
            })
            .collect();
        let title = (!rows.is_empty()).then(|| say("telemetry.top_lines", &[]));
        self.group("lines", title, rows);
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

/// A screen (a schema/ui dialog) as the person knows it, by the title they see: "Settings → Telemetry"; None for one
/// with no title here (said by its name).
fn screen_title(name: &str) -> Option<String> {
    let settings = || say("window.settings_title", &[]);
    let under = |key: &str| format!("{} → {}", settings(), say(key, &[]));
    Some(match name {
        "Settings.dialog" => settings(),
        "Telemetry.dialog" => under("telemetry.title"),
        "Subscriptions.dialog" => under("subscriptions.title"),
        "MetaSettings.dialog" => under("meta_settings.title"),
        "Changelog.dialog" => say("changelog.title", &[]),
        "MeshVersions.dialog" => say("mesh_versions.title", &[]),
        _ => return None,
    })
}

fn count_title(c: &TelemetryCount) -> String {
    let name = c.name.as_str();
    if c.kind == TelemetryCountKind::Screen
        && let Some(title) = screen_title(name)
    {
        return title;
    }
    // (☰'s items, as the menu says them: "☰ → Settings")
    if c.kind == TelemetryCountKind::Menu
        && let Some(item) = name.strip_prefix("MainMenu.menu/").or_else(|| name.strip_prefix("RecordMenu.menu/"))
    {
        return format!("☰ → {item}");
    }
    if matches!(c.kind, TelemetryCountKind::Part | TelemetryCountKind::Menu) {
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

fn count_row(c: &TelemetryCount, slow: bool) -> Row {
    let count = int_f64(&c.count);
    let seconds = c.seconds.as_f64().unwrap_or(0.0);
    let mut values = vec![say(
        "telemetry.error_times",
        &[("count", (int_i64(&c.count).max(0) as u64).into())],
    )];
    if slow {
        let ms = 1000.0 * seconds / count.max(1.0);
        values.insert(
            0,
            say("telemetry.average_ms", &[("ms", format!("{ms:.1}").into())]),
        );
    } else if c.kind == TelemetryCountKind::Screen && seconds > 0.0 {
        values.insert(0, span(seconds));
    }
    let mono = matches!(
        c.kind,
        TelemetryCountKind::Op
            | TelemetryCountKind::Callback
            | TelemetryCountKind::Function
            | TelemetryCountKind::Subprocess
    );
    let app = count_app_str(c.app);
    let tip = format!("{}: {}", count_kind_str(c.kind), c.name);
    with(plain(count_title(c), values), |m, l, t, fit| {
        *m = mono;
        *l = Some(logo(app));
        *t = Some(tip);
        *fit = true;
    })
}

/// A freeze: how long it was and in what of Baude's, opening to how it spent that and the functions it was in.
#[cfg(not(target_arch = "wasm32"))]
fn freeze_row(f: &crate::freezes::Freeze) -> Row {
    let percent = |share: f64| format!("{:.0}", share * 100.);
    let mut children = vec![plain(
        say("telemetry.freeze_time", &[]),
        vec![say(
            "telemetry.freeze_shares",
            &[("worked", percent(f.worked).into()), ("waited", percent(f.waited).into()), ("held", percent((1. - f.worked - f.waited).max(0.)).into())],
        )],
    )];
    if !f.ended {
        children.push(plain(say("telemetry.freeze_quit", &[]), vec![]));
    }
    if let Some(build) = &f.build {
        children.push(plain(say("telemetry.error_version", &[]), vec![build.clone()]));
    }
    // (each place: Baude's own function it was in, and under it all it was in there, the innermost first)
    for p in &f.places {
        let mut row = with(
            plain(p.function().unwrap_or_default(), vec![say("subscriptions.usage_percent", &[("percent", percent(p.share).into())])]),
            |mono, _, tip, _| {
                *mono = true;
                *tip = Some(p.functions.join("\n"));
            },
        );
        if let Row::Plain { subtitle, .. } = &mut row {
            *subtitle = Some(p.functions.join(" ← "));
        }
        children.push(row);
    }
    Row::Expander {
        key: format!("freeze:{}", f.at),
        title: say("telemetry.frozen_for", &[("seconds", format!("{:.1}", f.seconds).into())]),
        subtitle: f.places.first().and_then(|p| p.function()).map(str::to_owned),
        logo: Some(logo("baude")),
        suffix: vec![when::time_ago(f.at)],
        tip: None,
        children,
        expanded: false,
    }
}

fn error_lines(e: &TelemetryError) -> Vec<Row> {
    let mut out = vec![];
    let mono_row = |title: String, value: String, mono: bool| {
        with(plain(title, vec![value]), |m, _, _, fit| {
            *m = mono;
            *fit = true;
        })
    };
    if let Some(file) = e.file.as_ref().and_then(Option::as_deref) {
        let line = opt_int_i64(&e.line)
            .map_or_else(|| "null".to_owned(), |l| l.to_string());
        let mut at = format!("{file}:{line}");
        if let Some(f) = e.function.as_ref().and_then(Option::as_deref) {
            at.push(' ');
            at.push_str(f);
        }
        out.push(mono_row(say("telemetry.error_where", &[]), at, true));
    }
    let code_str = e
        .code
        .as_ref()
        .and_then(Option::as_ref)
        .map(|c| match c {
            TelemetryErrorCode::String(s) => s.clone(),
            TelemetryErrorCode::Integer(n) => n.as_number().to_string(),
        });
    if let Some(op) = e.wire_op.as_ref().and_then(Option::as_deref) {
        let code = code_str
            .as_deref()
            .map(|c| format!(" · {c}"))
            .unwrap_or_default();
        out.push(mono_row(
            say("telemetry.error_op", &[]),
            format!("{op}{code}"),
            false,
        ));
    } else if let Some(code) = code_str {
        out.push(mono_row(say("telemetry.error_code", &[]), code, false));
    }
    let screen = e.screen.as_ref().and_then(Option::as_deref);
    let part = e.part.as_ref().and_then(Option::as_deref);
    if screen.is_some() || part.is_some() {
        out.push(mono_row(
            say("telemetry.error_screen", &[]),
            where_said(screen, part),
            false,
        ));
    }
    for c in e.crumbs.iter().flatten().rev() {
        let action = crumb_action_str(c.action);
        let key = format!("telemetry.action_{action}");
        let title = if has(&key) {
            say(&key, &[])
        } else {
            action.to_owned()
        };
        let screen = c.screen.as_ref().and_then(Option::as_deref);
        let part = c
            .part
            .as_ref()
            .and_then(Option::as_deref)
            .or_else(|| c.widget.as_ref().and_then(Option::as_deref));
        out.push(with(
            plain(
                title,
                vec![
                    where_said(screen, part),
                    when::time_ago(c.at.as_f64().unwrap_or(0.0)),
                ],
            ),
            |_, _, _, fit| *fit = true,
        ));
    }
    let commit = e.commit.as_ref().and_then(Option::as_deref);
    let wire = opt_int_i64(&e.wire);
    if commit.is_some() || wire.is_some() {
        out.push(mono_row(
            say("telemetry.error_version", &[]),
            say(
                "telemetry.version_of",
                &[
                    ("commit", commit.unwrap_or("–").into()),
                    (
                        "wire",
                        wire.map_or_else(|| "–".into(), |w| w.to_string()).into(),
                    ),
                ],
            ),
            true,
        ));
    }
    if let Some(first) = e.first.as_f64()
        && int_i64(&e.count) > 1
    {
        out.push(mono_row(
            say("telemetry.error_first", &[]),
            when::time_ago(first),
            false,
        ));
    }
    out
}

fn link_row(r: &TelemetryLink) -> Row {
    let name = r
        .name
        .as_ref()
        .and_then(Option::as_deref)
        .or_else(|| r.host.as_ref().and_then(Option::as_deref))
        .unwrap_or("–");
    let title = if r.kind == TelemetryLinkKind::Up {
        let down = r
            .down_seconds
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(serde_json::Number::as_f64)
            .unwrap_or(0.0);
        say(
            "telemetry.link_up",
            &[("name", name.into()), ("down", span(down).into())],
        )
    } else {
        let reason = r
            .reason
            .as_ref()
            .and_then(Option::as_deref)
            .unwrap_or("–");
        say(
            if r.kind == TelemetryLinkKind::Down {
                "telemetry.link_down"
            } else {
                "telemetry.link_failed"
            },
            &[("name", name.into()), ("reason", reason.into())],
        )
    };
    let mut bits: Vec<String> = vec![];
    if let Some(place) = r.place.as_ref().and_then(Option::as_deref) {
        bits.push(place.to_owned());
    }
    if r.kind == TelemetryLinkKind::Down
        && let Some(up) = r
            .up_seconds
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(serde_json::Number::as_f64)
    {
        bits.push(say("telemetry.link_was_up", &[("span", span(up).into())]));
    }
    if r.kind != TelemetryLinkKind::Down
        && let Some(n) = opt_int_i64(&r.attempts).filter(|n| *n > 0)
    {
        bits.push(say("telemetry.link_tries", &[("count", (n as u64).into())]));
    }
    if let Some(cause) = r.cause.as_ref().and_then(Option::as_deref) {
        bits.push(cause.to_owned());
    }
    let error = r
        .error
        .as_ref()
        .and_then(Option::as_deref)
        .filter(|e| !e.is_empty());
    if let Some(error) = error {
        bits.push(error.chars().take(80).collect());
    }
    Row::Plain {
        title,
        values: vec![when::time_ago(r.at.as_f64().unwrap_or(0.0))],
        sensitive: true,
        mono: false,
        logo: Some(logo(link_app_str(r.app))),
        tip: r.error.as_ref().and_then(Option::as_deref).map(str::to_owned),
        fit: false,
        subtitle: Some(bits.join(" · ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use baude_wire::types::{TelemetryReadReplyOp, TelemetrySample};

    #[test]
    fn screens_and_menu_items_are_named_as_seen() {
        let c = |kind, name: &str| TelemetryCount {
            app: None,
            kind,
            name: name.into(),
            count: 1.into(),
            seconds: 0.into(),
            max: None,
            failures: None,
            own: None,
            within: None,
        };
        assert_eq!(count_title(&c(TelemetryCountKind::Screen, "Telemetry.dialog")), "Settings → Telemetry");
        assert_eq!(count_title(&c(TelemetryCountKind::Screen, "Changelog.dialog")), "Changelog");
        assert_eq!(count_title(&c(TelemetryCountKind::Menu, "MainMenu.menu/Mesh")), "☰ → Mesh");
        assert_eq!(count_title(&c(TelemetryCountKind::Part, "Composer.region/send")), "Composer.region · send");
        assert_eq!(count_title(&c(TelemetryCountKind::Op, "telemetry_read")), "telemetry_read");
    }

    #[test]
    fn profiling_combines_repeated_lines_without_merging_different_apps() {
        let TelemetryRequest::Set(req) = set_msg("line_profiling", true) else { panic!() };
        assert_eq!(req.line_profiling, Some(Some(true)));
        assert!(req.functions.is_none() && req.app.is_none());
        let profile = |app: &str, seconds: f64| -> TelemetryProfile {
            serde_json::from_value(serde_json::json!({
                "at": 50, "from": 20, "app": app,
                "lines": [{"file":"sample.rs","line":5,"function":"render","hits":2,"seconds":seconds}]
            })).unwrap()
        };
        let mut t = Telemetry::new();
        t.profiles = vec![profile("baude", 0.3), profile("record", 0.5), profile("baude", 0.4)];
        t.show_lines();
        let (_, _, rows) = t.shown().into_iter().find(|(k, ..)| *k == "lines").unwrap();
        assert_eq!(rows.len(), 2);
        for (row, app) in rows.iter().zip(["baude", "record"]) {
            let Row::Plain { logo: icon, title, .. } = row else { panic!() };
            assert_eq!(icon.as_ref(), Some(&logo(app)));
            assert_eq!(title, "sample.rs:5  render");
        }
    }

    /// BaudeInternal#821: a released host's profile, by function: its build says no lines.
    #[test]
    fn functions_without_a_line_are_told_apart_by_name() {
        let profile = || -> TelemetryProfile {
            serde_json::from_value(serde_json::json!({
                "at": 50, "from": 20, "app": "host",
                "lines": [
                    {"file":"","line":0,"function":"daemon_core::git::status","code":null,"hits":6,"seconds":0.6},
                    {"file":"","line":0,"function":"daemon_core::usage::read","code":null,"hits":2,"seconds":0.2}
                ]
            })).unwrap()
        };
        let mut t = Telemetry::new();
        t.profiles = vec![profile(), profile()];
        t.show_lines();
        let (_, _, rows) = t.shown().into_iter().find(|(k, ..)| *k == "lines").unwrap();
        let shown: Vec<_> = rows
            .iter()
            .map(|r| {
                let Row::Plain { title, values, tip, .. } = r else { panic!() };
                (title.as_str(), values[0].as_str(), tip.clone().unwrap())
            })
            .collect();
        let said = |hits: &str, seconds: &str| say("telemetry.hits_seconds", &[("hits", hits.into()), ("seconds", seconds.into())]);
        let host = app_name("host");
        assert_eq!(
            shown,
            [
                ("daemon_core::git::status", said("12", "1.200").as_str(), format!("{host}: daemon_core::git::status")),
                ("daemon_core::usage::read", said("4", "0.400").as_str(), format!("{host}: daemon_core::usage::read")),
            ]
        );
    }

    #[test]
    fn machine_rows_and_procs() {
        let mut t = Telemetry::new();
        let state = TelemetryState {
            on: true,
            line_profiler: true,
            line_profiling: false,
            trace_memory: None,
            profiling: vec![],
            machine: Some(true),
        };
        let reply = TelemetryReadReply {
            op: TelemetryReadReplyOp::Value,
            req: None,
            host: "h".into(),
            state,
            events: None,
            links: None,
            metrics: Some(vec![TelemetrySample {
                at: json_number(10.0),
                load: None,
                memory_total: Some(Some(16_000_000_000_i64.into())),
                memory_used: Some(Some(11_000_000_000_i64.into())),
                swap_total: None,
                swap_used: None,
                memory_pressure: None,
                memory_stall: None,
                disk_total: None,
                disk_used: None,
                disk_read: None,
                disk_write: None,
                battery: None,
                battery_charging: None,
                procs: Some(vec![
                    TelemetryProc {
                        app: TelemetryProcApp::Host,
                        pid: 1_i64.into(),
                        cpu: Some(Some(json_number(2.0))),
                        rss: Some(Some(100_000_000_i64.into())),
                    },
                    TelemetryProc {
                        app: TelemetryProcApp::Baude,
                        pid: 2_i64.into(),
                        cpu: Some(Some(json_number(5.0))),
                        rss: Some(Some(200_000_000_i64.into())),
                    },
                ]),
                commit: None,
                wire: None,
                span: None,
            }]),
            profiles: None,
            memory: None,
            local_models: None,
            errors: None,
            counters: None,
            counted: None,
            usage: None,
            disk: None,
            truncated: None,
        };
        t.took(
            &read_msg(0.0, &[TelemetryReadWhatItem::Metrics], None),
            &TelemetryReply::Read(Box::new(reply.clone())),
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
        assert_eq!(table.total_cpu, said_cpu(Some(7.0)));
        assert_eq!(table.total_rss, said_size(Some(300_000_000.0)));
        assert_eq!(table.lines[0].logo, logo("baude"));
        let machine_has = |t: &Telemetry, key: &str| {
            t.shown().iter().any(|(group, _, rows)| {
                *group == "machine" && rows.iter().any(|row| {
                    matches!(row, Row::Plain { title, .. } if title == &say(key, &[]))
                })
            })
        };
        assert!(!machine_has(&t, "telemetry.swap"));
        let mut next = reply;
        let samples = next.metrics.as_mut().unwrap();
        let mut sample = samples[0].clone();
        sample.swap_total = Some(Some(2_000_000_000_i64.into()));
        sample.swap_used = Some(Some(100_000_000_i64.into()));
        sample.memory_pressure = Some(Some("normal".into()));
        sample.procs.as_mut().unwrap()[0].rss = Some(Some(400_000_000_i64.into()));
        for at in [611.0, 616.0] {
            sample.at = json_number(at);
            samples.push(sample.clone());
        }
        t.took_metrics(&next);
        assert!(machine_has(&t, "telemetry.swap"));
        assert!(machine_has(&t, "telemetry.memory_pressure"));
        assert_eq!(t.proc_history[&1].len(), 2);
        t.resort("rss");
        let (_, _, rows) = t.shown().into_iter().find(|(k, ..)| *k == "processes").unwrap();
        let Row::Procs(sorted) = &rows[0] else { panic!() };
        assert_eq!(sorted.lines[0].name, app_name("host"));
        assert_eq!(sorted.lines[0].cpu_points.len(), 2);
        assert_eq!(sorted.lines[0].rss_points.len(), 2);
        assert_eq!(sorted.total_rss, said_size(Some(600_000_000.0)));
        next.state.on = false;
        next.state.machine = Some(true);
        sample.procs = None;
        sample.disk_total = Some(Some(800_000_000_000_i64.into()));
        sample.disk_used = Some(Some(600_000_000_000_i64.into()));
        sample.disk_read = Some(Some(4_000_i64.into()));
        sample.disk_write = Some(Some(2_000_i64.into()));
        sample.battery = Some(Some(70_i64.into()));
        sample.battery_charging = Some(Some(true));
        next.metrics = Some(vec![sample]);
        t.took_state(&next.state);
        t.took_metrics(&next);
        assert!(machine_has(&t, "telemetry.disk"));
        assert!(machine_has(&t, "telemetry.disk_activity"));
        assert!(machine_has(&t, "telemetry.battery"));
        assert!(!t.shown().iter().any(|(key, ..)| *key == "processes"));
        let reads = t.tick_reads();
        assert_eq!(reads.len(), 2);
        for request in reads {
            let TelemetryRequest::Read(req) = request else { panic!() };
            assert!(matches!(req.what.as_deref(),
                Some([TelemetryReadWhatItem::Metrics]) | Some([TelemetryReadWhatItem::LocalModels])));
        }
        next.state.machine = Some(false);
        t.took_state(&next.state);
        assert!(t.tick_reads().is_empty());
        assert!(!machine_has(&t, "telemetry.disk"));
        assert_eq!(level(0.0, 10.0), 0);
        assert_eq!(level(10.0, 10.0), 4);
    }
}
