//! The Tasks page (schema/ui/Tasks.panel.json, taskspage.TasksPage): a Bot's tasks, read from its host and set there.
//! The list (its tasks, then the scripts it ran once), a task's page (Notify switches, Triggers, Inputs, Variables,
//! Runs), a run's page (what its script said, its asks and the Bot's answers, the chats it started, its raw output
//! folded), and what the page's dialogs send (Change Task, Change Inputs, Add Trigger, Bind, the run form, Delete).
//!
//! A state machine both frontends drive, as client_core::docs is: what it asks of its host comes out as [`Ask`]s, each
//! sent with Client::request and its first reply handed back to [`TasksView::took`]; [`TasksView::tick`] each second
//! reads again what's going.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::copy::say;

/// The task a script run once is kept under (baudelib.tasks.INLINE).
pub const INLINE: &str = "inline";
/// A schedule's minutes: no more often than 5, no less often than a month (MIN_EVERY, MAX_EVERY).
pub const MIN_EVERY: i64 = 5;
pub const MAX_EVERY: i64 = 60 * 24 * 31;
/// A run's page looks for what the chats it started said till this long after it's over, at most (REPORTS_S).
const REPORTS_S: f64 = 3600.;
/// The run log's lines the host gives at most (LOG_SHOWN).
pub const LOG_SHOWN: usize = 2000;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Clock {
    pub zone: Option<String>,
    pub offset: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Field {
    pub name: String,
    pub label: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    pub choices: Option<Vec<String>>,
    pub default: Option<Value>,
    pub required: Option<bool>,
}

impl Field {
    pub fn title(&self) -> &str {
        self.label
            .as_deref()
            .filter(|l| !l.is_empty())
            .unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Trigger {
    pub id: String,
    pub kind: String,
    pub every: Option<i64>,
    pub at: Option<String>,
    pub days: Option<Vec<i64>>,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Variable {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Binding {
    pub value: String,
    pub label: Option<String>,
    pub effort: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Run {
    pub id: String,
    pub task: String,
    pub name: Option<String>,
    pub version: Option<String>,
    pub kind: String,
    pub status: String,
    pub started: f64,
    pub offset: Option<i64>,
    pub ended: Option<f64>,
    pub seconds: Option<f64>,
    pub error: Option<String>,
    pub chats: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Task {
    pub id: String,
    pub name: String,
    pub runtime: String,
    pub form: Option<Vec<Field>>,
    pub triggers: Option<Vec<Trigger>>,
    pub variables: Option<Vec<Variable>>,
    pub bindings: Option<BTreeMap<String, Binding>>,
    pub warnings: Option<BTreeMap<String, String>>,
    pub notify_failure: Option<bool>,
    pub notify_exit: Option<bool>,
    pub paused: Option<bool>,
    pub last: Option<Run>,
    /// The task as its host sent it (what's sent back to set it, its script left as it is).
    #[serde(skip)]
    pub raw: Value,
}

impl Task {
    fn from(value: &Value) -> Option<Self> {
        let mut task: Task = serde_json::from_value(value.clone()).ok()?;
        task.raw = value.clone();
        Some(task)
    }

    pub fn title(&self) -> String {
        if self.name.is_empty() {
            say("tasks.task", &[])
        } else {
            self.name.clone()
        }
    }

    pub fn form(&self) -> &[Field] {
        self.form.as_deref().unwrap_or_default()
    }

    pub fn triggers(&self) -> &[Trigger] {
        self.triggers.as_deref().unwrap_or_default()
    }

    pub fn variables(&self) -> &[Variable] {
        self.variables.as_deref().unwrap_or_default()
    }

    pub fn binding(&self, name: &str) -> Option<&Binding> {
        self.bindings.as_ref()?.get(name)
    }

    pub fn warning(&self, name: &str) -> Option<&str> {
        self.warnings.as_ref()?.get(name).map(String::as_str)
    }

    /// Its row's warning's tooltip: each variable bound to what isn't there now, and why.
    pub fn warnings_said(&self) -> Option<String> {
        let w = self.warnings.as_ref().filter(|w| !w.is_empty())?;
        Some(
            w.iter()
                .map(|(name, warning)| {
                    say(
                        "tasks.variable_warning",
                        &[
                            ("name", name.as_str().into()),
                            ("warning", warning.as_str().into()),
                        ],
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    /// The task as it's sent to be set again (its script left as it is: the Bot's to change), with changed
    /// (taskspage.kept).
    pub fn kept(&self, changed: &[(&str, Value)]) -> Value {
        let mut out = Map::new();
        for key in [
            "id",
            "name",
            "runtime",
            "form",
            "triggers",
            "notify_failure",
            "notify_exit",
            "timeout_s",
            "paused",
        ] {
            out.insert(
                key.into(),
                self.raw.get(key).cloned().unwrap_or(Value::Null),
            );
        }
        for (key, value) in changed {
            out.insert((*key).into(), value.clone());
        }
        Value::Object(out)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct LogLine {
    pub at: f64,
    pub kind: String,
    pub text: String,
    pub values: Option<Value>,
    pub error: Option<bool>,
    pub session: Option<String>,
    pub over: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Choice {
    pub binding: Value,
    pub detail: Option<String>,
    pub efforts: Option<Vec<String>>,
}

impl Choice {
    pub fn shown(&self) -> String {
        bound_label(&self.binding)
    }
}

/// What a binding's shown as: its label, else its value.
pub fn bound_label(b: &Value) -> String {
    b["label"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| b["value"].as_str())
        .unwrap_or("")
        .to_owned()
}

/// The days' short names, Monday first.
pub fn day_names() -> [String; 7] {
    ["mon", "tue", "wed", "thu", "fri", "sat", "sun"].map(|d| say(&format!("tasks.{d}"), &[]))
}

/// What fires a trigger, said: every 2 hours; weekdays at 09:00; push to main in ~/site (taskspage.trigger_said).
pub fn trigger_said(t: &Trigger, home: Option<&str>) -> String {
    if t.kind == "git_push" {
        let repo = t.repo.clone().unwrap_or_default();
        let repo = match home {
            Some(home) if !home.is_empty() && repo.starts_with(home) => {
                format!("~{}", &repo[home.len()..])
            }
            _ => repo,
        };
        return say(
            "tasks.push_to",
            &[
                ("branch", t.branch.clone().unwrap_or_default().into()),
                ("repo", repo.into()),
            ],
        );
    }
    if let Some(m) = t.every.filter(|m| *m > 0) {
        return if m % 60 == 0 && m >= 120 {
            say("tasks.every_hours", &[("n", (m / 60).into())])
        } else if m == 60 {
            say("tasks.every_hour", &[])
        } else {
            say("tasks.every_minutes", &[("n", m.into())])
        };
    }
    let days = t.days.clone().unwrap_or_default();
    let names = day_names();
    let said = match days.as_slice() {
        [0, 1, 2, 3, 4] => say("tasks.weekdays", &[]),
        [5, 6] => say("tasks.weekends", &[]),
        [0, 1, 2, 3, 4, 5, 6] => say("tasks.every_day", &[]),
        _ => days
            .iter()
            .filter_map(|d| names.get(*d as usize).cloned())
            .collect::<Vec<_>>()
            .join(", "),
    };
    say(
        "tasks.days_at",
        &[
            ("days", said.into()),
            ("time", t.at.clone().unwrap_or_default().into()),
        ],
    )
}

/// A time as its host's clock has it (offset: seconds from UTC): HH:MM today, else its day too (short: without the
/// weekday) (taskspage.stamp).
pub fn stamp(t: f64, offset: Option<i64>, short: bool) -> String {
    if t <= 0. {
        return say("tasks.never", &[]);
    }
    let zone = match offset {
        Some(o) => jiff::tz::TimeZone::fixed(
            jiff::tz::Offset::from_seconds(o as i32).unwrap_or(jiff::tz::Offset::UTC),
        ),
        None => jiff::tz::TimeZone::system(),
    };
    let Ok(at) = jiff::Timestamp::from_microsecond((t * 1e6) as i64) else {
        return String::new();
    };
    let at = at.to_zoned(zone.clone());
    let today = jiff::Timestamp::now().to_zoned(zone).date();
    if at.date() == today {
        at.strftime("%H:%M").to_string()
    } else if short {
        at.strftime("%d %b %H:%M").to_string()
    } else {
        at.strftime("%a %d %b %H:%M").to_string()
    }
}

/// When a run started, as its host's clock had it then (its own offset), else as it has it now.
pub fn ran_at(run: &Run, clock: Option<&Clock>, short: bool) -> String {
    stamp(
        run.started,
        run.offset.or(clock.and_then(|c| c.offset)),
        short,
    )
}

/// How a run is, as its state's icon: (icon name, its colour class: error, success, warning; None), or a spinner
/// (None) while it runs (taskspage.status_icon).
pub fn status_icon(status: &str) -> Option<(&'static str, Option<&'static str>)> {
    match status {
        "running" => None,
        "done" => Some(("object-select-symbolic", Some("success"))),
        "failed" => Some(("dialog-error-symbolic", Some("error"))),
        "stopped" => Some(("process-stop-symbolic", None)),
        "skipped" => Some(("go-next-symbolic", None)),
        "asking" => Some(("baude-waiting-symbolic", Some("warning"))),
        _ => Some(("object-select-symbolic", None)),
    }
}

/// A run's state, said (its icon's tooltip).
pub fn status_said(status: &str) -> String {
    say("tasks.status", &[("status", status.into())])
}

/// Going: a run that's running or waiting for input.
pub fn going(status: &str) -> bool {
    matches!(status, "running" | "asking")
}

/// The icon of what started a run, if it isn't by hand (P510: a run by hand has none).
pub fn kind_icon(kind: &str) -> Option<&'static str> {
    match kind {
        "schedule" => Some("alarm-symbolic"),
        "git_push" => Some("vcs-branch-symbolic"),
        _ => None,
    }
}

/// What a variable's bound to, as its row says it: its label (a model's name, a host's) or value, a model's effort
/// after it (taskspage.bound_text).
pub fn bound_text(b: Option<&Binding>) -> String {
    match b {
        None => say("tasks.not_bound", &[]),
        Some(b) => {
            let shown = b
                .label
                .clone()
                .filter(|l| !l.is_empty())
                .unwrap_or(b.value.clone());
            match &b.effort {
                Some(e) if !e.is_empty() => format!("{shown} · {e}"),
                _ => shown,
            }
        }
    }
}

/// A variable's type, said (the Bind dialog's placeholder).
pub fn variable_type(kind: &str) -> String {
    say(
        match kind {
            "model" => "common.model",
            "decider" => "tasks.decider",
            "host" => "new_session.host",
            "browser_host" => "tasks.browser_host",
            "terminal_host" => "tasks.terminal_host",
            "kube_context" => "tasks.kube_context",
            "pod" => "tasks.pod",
            "container" => "kube.container",
            "database" => "databases.database",
            _ => "tasks.text",
        },
        &[],
    )
}

/// An input's type, said.
pub fn field_type(kind: &str) -> String {
    say(
        match kind {
            "number" => "tasks.number",
            "bool" => "tasks.yes_no",
            "choice" => "tasks.choice",
            _ => "tasks.text",
        },
        &[],
    )
}

/// The input types, in the Change Inputs dialog's order: (value, said).
pub fn field_types() -> Vec<(&'static str, String)> {
    ["text", "number", "bool", "choice"]
        .into_iter()
        .map(|k| (k, field_type(k)))
        .collect()
}

/// A trigger's payload keys, which can fill its task's inputs (PAYLOAD).
pub fn payload(kind: &str) -> &'static [&'static str] {
    match kind {
        "git_push" => &[
            "repo", "branch", "before", "after", "commit", "message", "author",
        ],
        _ => &["time"],
    }
}

/// Does a choice offered for a variable have each word typed in its name, value or where it is (taskspage.matches)?
pub fn matches(choice: &Choice, words: &[String]) -> bool {
    let hay = [
        choice.binding["label"].as_str(),
        choice.binding["value"].as_str(),
        choice.detail.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase();
    words.iter().all(|w| hay.contains(w.as_str()))
}

/// text as a number (baudelib.tasks.number_of): Ok(None) when empty; Err when it isn't a finite number in plain digits.
pub fn number_of(text: &str) -> Result<Option<Value>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let plain = regex::Regex::new(r"^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$").unwrap();
    if !plain.is_match(text) {
        return Err(());
    }
    let n: f64 = text.parse().map_err(|_| ())?;
    if !n.is_finite() {
        return Err(());
    }
    Ok(Some(if n.fract() == 0. && n.abs() < 9e15 {
        json!(n as i64)
    } else {
        json!(n)
    }))
}

/// A run form's number input: valid (a number, or empty when it isn't required).
pub fn number_valid(field: &Field, text: &str) -> bool {
    match number_of(text) {
        Ok(Some(_)) => true,
        Ok(None) => !field.required.unwrap_or(false),
        Err(()) => false,
    }
}

/// A field's default, as its entry starts.
pub fn default_text(field: &Field) -> String {
    match &field.default {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// A run form's values sent with run_task (one empty left out; a number read as one).
pub fn form_inputs(fields: &[Field], values: &[FormValue]) -> Value {
    let mut out = Map::new();
    for (f, v) in fields.iter().zip(values) {
        let value = match v {
            FormValue::Bool(b) => Some(json!(b)),
            FormValue::Choice(c) => Some(json!(c)),
            FormValue::Text(t) if f.kind == "number" => match number_of(t) {
                Ok(n) => n,
                Err(()) => Some(json!(t)),
            },
            FormValue::Text(t) => Some(json!(t)),
        };
        if let Some(value) = value {
            out.insert(f.name.clone(), value);
        }
    }
    Value::Object(out)
}

#[derive(Clone, Debug, PartialEq)]
pub enum FormValue {
    Bool(bool),
    Choice(String),
    Text(String),
}

/// A run form's values as they start: each input's default.
pub fn form_start(fields: &[Field]) -> Vec<FormValue> {
    fields
        .iter()
        .map(|f| match f.kind.as_str() {
            "bool" => FormValue::Bool(
                f.default
                    .as_ref()
                    .is_some_and(|d| d.as_bool() == Some(true)),
            ),
            "choice" => {
                let choices = f.choices.clone().unwrap_or_default();
                let d = default_text(f);
                FormValue::Choice(if choices.contains(&d) {
                    d
                } else {
                    choices.first().cloned().unwrap_or_default()
                })
            }
            _ => FormValue::Text(default_text(f)),
        })
        .collect()
}

/// Whether the run form can run: every number a number.
pub fn form_valid(fields: &[Field], values: &[FormValue]) -> bool {
    fields
        .iter()
        .zip(values)
        .all(|(f, v)| match (f.kind.as_str(), v) {
            ("number", FormValue::Text(t)) => number_valid(f, t),
            _ => true,
        })
}

/// A trigger as Add Trigger makes it: a schedule every so many minutes or at a time on some days, or a git push.
#[derive(Clone, Debug, PartialEq)]
pub enum NewTrigger {
    Every(i64),
    At { at: String, days: Vec<i64> },
    Push { repo: String, branch: String },
}

/// The trigger to add (fills: input name -> payload key).
pub fn trigger_value(t: &NewTrigger, fills: &BTreeMap<String, String>) -> Value {
    let mut out = match t {
        NewTrigger::Every(m) => json!({"kind": "schedule", "every": m}),
        NewTrigger::At { at, days } => json!({"kind": "schedule", "at": at.trim(), "days": days}),
        NewTrigger::Push { repo, branch } => json!({"kind": "git_push", "repo": repo.trim(),
            "branch": if branch.trim().is_empty() { "main" } else { branch.trim() }}),
    };
    out["fills"] = json!(fills);
    out
}

/// The inputs as Change Inputs makes them: (name, type, choices typed comma-separated, default typed).
pub fn form_value(rows: &[(String, String, String, String)]) -> Value {
    Value::Array(
        rows.iter()
            .map(|(name, kind, choices, default)| {
                let mut f = json!({"name": name.trim(), "type": kind});
                if kind == "choice" {
                    f["choices"] = json!(
                        choices
                            .split(',')
                            .map(str::trim)
                            .filter(|c| !c.is_empty())
                            .collect::<Vec<_>>()
                    );
                }
                if !default.is_empty() {
                    f["default"] = json!(default);
                }
                f
            })
            .collect(),
    )
}

/// The binding Bind saves (taskspage.bind's done): what's picked, if what's typed is still what it shows; else a
/// choice whose label or value is what's typed; else what's typed; a model's effort beside it.
pub fn binding_for(
    typed: &str,
    picked: Option<&Value>,
    choices: &[Choice],
    effort: Option<&str>,
    model: bool,
) -> Value {
    let text = typed.trim();
    let mut binding = match picked {
        Some(p) if bound_label(p) == typed => Some(p.clone()),
        _ if text.is_empty() => None,
        _ => choices
            .iter()
            .find(|c| {
                let low = text.to_lowercase();
                c.binding["label"]
                    .as_str()
                    .is_some_and(|l| l.to_lowercase() == low)
                    || c.binding["value"]
                        .as_str()
                        .is_some_and(|v| v.to_lowercase() == low)
            })
            .map(|c| c.binding.clone())
            .or_else(|| Some(json!({"value": text}))),
    };
    if model && let Some(b) = binding.as_mut().and_then(Value::as_object_mut) {
        b.remove("effort");
        if let Some(e) = effort {
            b.insert("effort".into(), json!(e));
        }
    }
    binding.unwrap_or(Value::Null)
}

// ---- a run's log ----------------------------------------------------------------------------------------------------

/// A part of a run's log as its page draws it, in order (taskspage.log_line): what its script said (Markdown), a
/// warning, an ask's or answer's or started chat's card, a plain line; its raw output and errors are under Output.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Said(String),
    Warning(String),
    Card { head: String, text: String },
    Line(String),
}

/// The raw output's blocks, out and err each run together (err in the error colour).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub blocks: Vec<(bool, String)>,
    pub lines: usize,
}

impl Output {
    /// Its fold's label: Output · N lines.
    pub fn label(&self) -> String {
        say("tasks.output_lines", &[("n", self.lines.into())])
    }
}

/// A run's log as its page draws it: its parts in order, and its output (taskspage.draw_run).
pub fn log_parts(
    log: &[LogLine],
    bot: Option<&str>,
    chat_name: &dyn Fn(&str) -> Option<String>,
) -> (Vec<Part>, Output) {
    let mut parts = Vec::new();
    let mut out = Output::default();
    let bot = bot
        .map(str::to_owned)
        .unwrap_or_else(|| say("sidebar.bot", &[]));
    for x in log {
        match x.kind.as_str() {
            "out" | "err" => {
                let err = x.kind == "err";
                match out.blocks.last_mut() {
                    Some((e, text)) if *e == err => {
                        text.push('\n');
                        text.push_str(&x.text);
                    }
                    _ => out.blocks.push((err, x.text.clone())),
                }
                out.lines += 1;
            }
            "say" => parts.push(Part::Said(x.text.clone())),
            "warning" => parts.push(Part::Warning(x.text.clone())),
            "ask" | "answer" | "agent" => {
                let chat = x
                    .session
                    .as_deref()
                    .and_then(chat_name)
                    .unwrap_or_else(|| say("tasks.a_chat", &[]));
                let over = x.over.clone().unwrap_or_else(|| {
                    if x.error == Some(true) {
                        "failed".into()
                    } else {
                        "finished".into()
                    }
                });
                let head = match x.kind.as_str() {
                    "agent" => say(
                        match over.as_str() {
                            "failed" => "tasks.agent_failed",
                            "stopped" => "tasks.agent_stopped",
                            _ => "tasks.agent_done",
                        },
                        &[("name", chat.into())],
                    ),
                    "answer" => say("tasks.bot_answered", &[("bot", bot.as_str().into())]),
                    _ if x.error == Some(true) => {
                        say("tasks.handed_bot", &[("bot", bot.as_str().into())])
                    }
                    _ => say("tasks.asked_bot", &[("bot", bot.as_str().into())]),
                };
                let text = match &x.values {
                    Some(v) if !v.is_null() && v.as_object().is_none_or(|o| !o.is_empty()) => {
                        serde_json::to_string(v).unwrap_or_default()
                    }
                    _ => x.text.clone(),
                };
                parts.push(Part::Card { head, text });
            }
            _ => parts.push(Part::Line(x.text.clone())),
        }
    }
    (parts, out)
}

/// Output folded, as a subagent's thinking is, unless the run failed or its script said nothing (then it's all there
/// is); as it was set by hand if it was (taskspage.fold_output).
pub fn output_open(run: &Run, spoke: bool, by_hand: Option<bool>) -> bool {
    by_hand.unwrap_or(run.status == "failed" || !spoke)
}

/// A run's facts line (its page's): why it failed, what started it, how long it took.
pub fn run_facts(run: &Run) -> String {
    let kind = say(
        match run.kind.as_str() {
            "schedule" => "tasks.schedule",
            "git_push" => "tasks.git_push",
            _ => "tasks.by_hand",
        },
        &[],
    );
    let mut facts = vec![run.error.clone().unwrap_or_default(), kind];
    if run.ended.is_some() {
        facts.push(span(run.seconds.unwrap_or(0.)));
    }
    facts
        .into_iter()
        .filter(|f| !f.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A length of time said short (wording.span): 45s, 2m 5s, 1h 12m.
pub fn span(seconds: f64) -> String {
    let s = seconds.round().max(0.) as i64;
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

/// Has every chat the run started said how its first turn finished, or is the run over long enough ago that its page
/// stops looking (taskspage.all_reported)?
pub fn all_reported(run: &Run, log: &[LogLine], now: f64) -> bool {
    let finished: Vec<&str> = log
        .iter()
        .filter(|x| x.kind == "agent" && x.over.as_deref().unwrap_or("finished") == "finished")
        .filter_map(|x| x.session.as_deref())
        .collect();
    run.chats
        .as_deref()
        .unwrap_or_default()
        .iter()
        .all(|c| finished.contains(&c.as_str()))
        || run.ended.is_some_and(|e| now - e > REPORTS_S)
}

// ---- the page --------------------------------------------------------------------------------------------------------

/// What the page shows: the list, a task's page, a run's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    #[default]
    List,
    Task,
    Run,
}

#[derive(Clone, Debug)]
pub struct Ask {
    pub host: String,
    pub request: Value,
    pub token: Token,
}

#[derive(Clone, Debug)]
pub struct Token {
    round: u64,
    doing: &'static str,
    then_list: bool,
}

/// A Bot's tasks page: the host and Bot it reads, and what it has of them.
#[derive(Default)]
pub struct TasksView {
    target: Option<(String, String)>,
    round: u64,
    pub bot: Option<String>,
    pub clock: Option<Clock>,
    pub tasks: Vec<Task>,
    pub inline: Vec<Run>,
    pub task: Option<Task>,
    pub runs: Vec<Run>,
    pub run: Option<Run>,
    pub log: Vec<LogLine>,
    pub shown: Shown,
    /// Something failed: the line at the page's foot, and the host's words (its tooltip).
    pub said: Option<(String, Option<String>)>,
    ticks: u64,
    /// Output opened or closed by hand: (the run's id, opened).
    pub output_set: Option<(String, bool)>,
    /// The choices Bind offers (task_choices' answer), for the variable type asked.
    pub choices: Option<(String, Vec<Choice>)>,
}

impl TasksView {
    fn ask(&self, mut request: Value, doing: &'static str) -> Option<Ask> {
        let (host, session) = self.target.clone()?;
        request["session"] = json!(session);
        Some(Ask {
            host,
            request,
            token: Token {
                round: self.round,
                doing,
                then_list: false,
            },
        })
    }

    pub fn target(&self) -> Option<&(String, String)> {
        self.target.as_ref()
    }

    /// The open chat's Bot (host, its session; None: no Bot open) and its name: its tasks read from its host.
    pub fn show(&mut self, target: Option<(String, String)>, bot: Option<String>) -> Vec<Ask> {
        if target == self.target {
            return Vec::new();
        }
        self.target = target;
        self.round += 1;
        self.bot = bot;
        self.clock = None;
        self.tasks.clear();
        self.inline.clear();
        self.task = None;
        self.run = None;
        self.runs.clear();
        self.log.clear();
        self.said = None;
        self.shown = Shown::List;
        self.refresh()
    }

    /// What's shown read again: the list, and the task or run open.
    pub fn refresh(&mut self) -> Vec<Ask> {
        let mut asks: Vec<Ask> = self
            .ask(json!({"op": "tasks"}), "load")
            .into_iter()
            .collect();
        if self.shown == Shown::Task
            && let Some(t) = &self.task
        {
            asks.extend(self.ask(json!({"op": "task", "id": t.id}), "load"));
        }
        if self.shown == Shown::Run
            && let Some(r) = &self.run
        {
            asks.extend(self.ask(json!({"op": "task_run", "run": r.id}), "load"));
        }
        asks
    }

    /// A second gone by while the page is shown: what's going read again (a run open every second; the list every 5
    /// while something's going, else every 30).
    pub fn tick(&mut self, now: f64) -> Vec<Ask> {
        self.ticks += 1;
        if self.target.is_none() {
            return Vec::new();
        }
        let mut asks = Vec::new();
        let going_any = self
            .tasks
            .iter()
            .any(|t| t.last.as_ref().is_some_and(|r| going(&r.status)))
            || self.inline.iter().any(|r| going(&r.status));
        if self.shown == Shown::Run
            && let Some(r) = &self.run
        {
            if going(&r.status)
                || (r.chats.as_ref().is_some_and(|c| !c.is_empty())
                    && self.ticks % 5 == 0
                    && !all_reported(r, &self.log, now))
            {
                asks.extend(self.ask(json!({"op": "task_run", "run": r.id}), "load"));
            }
        }
        if self.ticks % if going_any { 5 } else { 30 } == 0 {
            asks.extend(self.ask(json!({"op": "tasks"}), "load"));
            if self.shown == Shown::Task
                && going_any
                && let Some(t) = &self.task
            {
                asks.extend(self.ask(json!({"op": "task", "id": t.id}), "load"));
            }
        }
        asks
    }

    /// A task's page opened.
    pub fn open_task(&mut self, id: &str) -> Vec<Ask> {
        self.task = self.tasks.iter().find(|t| t.id == id).cloned();
        self.runs.clear();
        self.shown = Shown::Task;
        self.ask(json!({"op": "task", "id": id}), "load")
            .into_iter()
            .collect()
    }

    /// A run's page opened.
    pub fn open_run(&mut self, run: Run) -> Vec<Ask> {
        let id = run.id.clone();
        self.run = Some(run);
        self.log.clear();
        self.shown = Shown::Run;
        self.ask(json!({"op": "task_run", "run": id}), "load")
            .into_iter()
            .collect()
    }

    /// Back: from a run to its task (to the list for a script run once), from a task to the list.
    pub fn back(&mut self) -> Vec<Ask> {
        self.shown = match self.shown {
            Shown::Run if self.task.is_some() => Shown::Task,
            _ => Shown::List,
        };
        self.refresh()
    }

    /// The task run now (its inputs filled first, if it has any: true, the frontend's run form shows).
    pub fn start(&mut self, task: &Task) -> (bool, Vec<Ask>) {
        if !task.form().is_empty() {
            return (true, Vec::new());
        }
        (
            false,
            self.ask(json!({"op": "run_task", "id": task.id}), "run")
                .into_iter()
                .collect(),
        )
    }

    /// The task run with its form filled.
    pub fn run_with(&mut self, task: &Task, inputs: Value) -> Vec<Ask> {
        self.ask(
            json!({"op": "run_task", "id": task.id, "inputs": inputs}),
            "run",
        )
        .into_iter()
        .collect()
    }

    /// The task set again as changed (its script left as it is).
    pub fn save(&mut self, task: &Task, changed: &[(&str, Value)]) -> Vec<Ask> {
        self.ask(json!({"op": "tasks", "set": task.kept(changed)}), "save")
            .into_iter()
            .collect()
    }

    pub fn delete(&mut self, task: &Task) -> Vec<Ask> {
        let mut ask = self.ask(json!({"op": "tasks", "delete": task.id}), "delete");
        if let Some(a) = ask.as_mut() {
            a.token.then_list = true;
        }
        ask.into_iter().collect()
    }

    pub fn stop(&mut self, run: &Run) -> Vec<Ask> {
        self.ask(json!({"op": "task_stop", "run": run.id}), "stop")
            .into_iter()
            .collect()
    }

    /// The choices a variable's type has on its host (the Bind dialog's list; none for text).
    pub fn choices_for(&mut self, kind: &str) -> Vec<Ask> {
        self.choices = None;
        if kind == "text" {
            return Vec::new();
        }
        self.ask(json!({"op": "task_choices", "type": kind}), "load")
            .into_iter()
            .collect()
    }

    pub fn bind(&mut self, task: &Task, name: &str, binding: Value) -> Vec<Ask> {
        self.ask(
            json!({"op": "task_bind", "id": task.id, "name": name, "binding": binding}),
            "save",
        )
        .into_iter()
        .collect()
    }

    /// A reply (Err: its host not reached).
    pub fn took(&mut self, token: Token, reply: Result<Value, String>) -> Vec<Ask> {
        if token.round != self.round {
            return Vec::new();
        }
        let r = match reply {
            Ok(r) if r["op"] != "error" && r["op"] != "refused" => r,
            Ok(r) => {
                let why = r["error"]
                    .as_str()
                    .or(r["message"].as_str())
                    .map(str::to_owned);
                self.said = Some((say("tasks.couldnt", &[("doing", token.doing.into())]), why));
                return Vec::new();
            }
            Err(why) => {
                self.said = Some((
                    say("tasks.couldnt", &[("doing", token.doing.into())]),
                    Some(why),
                ));
                return Vec::new();
            }
        };
        self.said = None;
        if let Ok(clock) = serde_json::from_value::<Clock>(r["clock"].clone())
            && !r["clock"].is_null()
        {
            self.clock = Some(clock);
        }
        let mut asks = Vec::new();
        if token.then_list {
            self.shown = Shown::List;
            self.task = None;
        }
        match r["op"].as_str() {
            Some("tasks") => {
                self.tasks = r["tasks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Task::from)
                    .collect();
                self.inline = serde_json::from_value(r["inline"].clone()).unwrap_or_default();
                if let Some(t) = &self.task
                    && !self.tasks.iter().any(|x| x.id == t.id)
                {
                    self.task = None;
                    self.shown = Shown::List;
                }
            }
            Some("task") => {
                self.task = Task::from(&r["task"]);
                self.runs = serde_json::from_value(r["runs"].clone()).unwrap_or_default();
            }
            Some("task_run") => {
                self.run = serde_json::from_value(r["run"].clone()).ok();
                self.log = serde_json::from_value(r["log"].clone()).unwrap_or_default();
                if let Some(bot) = r["bot"].as_str() {
                    self.bot = Some(bot.to_owned());
                }
                if let Some(run) = &self.run {
                    if run.task == INLINE {
                        self.task = None;
                        self.runs.clear();
                    } else if !run.task.is_empty()
                        && self.task.as_ref().map(|t| t.id.as_str()) != Some(run.task.as_str())
                    {
                        self.task = None;
                        self.runs.clear();
                        asks.extend(self.ask(json!({"op": "task", "id": run.task}), "load"));
                    }
                }
            }
            Some("task_started") => {
                self.run = serde_json::from_value(r["run"].clone())
                    .ok()
                    .or(self.run.take());
                asks.extend(self.ask(json!({"op": "tasks"}), "load"));
                if let Some(t) = &self.task {
                    asks.extend(self.ask(json!({"op": "task", "id": t.id}), "load"));
                }
            }
            Some("task_choices") => {
                let kind = r["type"].as_str().unwrap_or("").to_owned();
                let choices = serde_json::from_value(r["choices"].clone()).unwrap_or_default();
                self.choices = Some((kind, choices));
            }
            _ => {}
        }
        asks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers_said() {
        let t = |v: Value| serde_json::from_value::<Trigger>(v).unwrap();
        assert!(trigger_said(&t(json!({"kind": "schedule", "every": 120})), None).contains('2'));
        assert!(
            !trigger_said(
                &t(json!({"kind": "schedule", "at": "09:00", "days": [0,1,2,3,4]})),
                None
            )
            .is_empty()
        );
        assert!(
            trigger_said(
                &t(json!({"kind": "git_push", "repo": "/home/a/site", "branch": "main"})),
                Some("/home/a")
            )
            .contains("~/site")
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(number_of("12").unwrap(), Some(json!(12)));
        assert_eq!(number_of(" ").unwrap(), None);
        assert!(number_of("1_000").is_err());
        assert!(number_of("nan").is_err());
        let f = Field {
            name: "n".into(),
            kind: "number".into(),
            ..Default::default()
        };
        assert!(!form_valid(&[f.clone()], &[FormValue::Text("x".into())]));
        assert_eq!(
            form_inputs(&[f], &[FormValue::Text("2.5".into())]),
            json!({"n": 2.5})
        );
    }

    #[test]
    fn log_folds() {
        let line = |kind: &str, text: &str| LogLine {
            kind: kind.into(),
            text: text.into(),
            ..Default::default()
        };
        let (parts, out) = log_parts(
            &[
                line("out", "a"),
                line("out", "b"),
                line("err", "c"),
                line("say", "**hi**"),
            ],
            Some("Juniper"),
            &|_| None,
        );
        assert_eq!(out.lines, 3);
        assert_eq!(out.blocks.len(), 2);
        assert_eq!(parts, vec![Part::Said("**hi**".into())]);
    }

    #[test]
    fn binds() {
        let choices = vec![Choice {
            binding: json!({"value": "sonnet", "label": "Sonnet 5.5"}),
            ..Default::default()
        }];
        let b = binding_for("sonnet 5.5", None, &choices, Some("low"), true);
        assert_eq!(
            b,
            json!({"value": "sonnet", "label": "Sonnet 5.5", "effort": "low"})
        );
        assert_eq!(binding_for("", None, &choices, None, false), Value::Null);
    }
}
