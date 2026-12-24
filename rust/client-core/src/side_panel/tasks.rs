//! The Tasks page (schema/ui/Tasks.panel.json, taskspage.TasksPage): a Bot's tasks, read from its host and set there.
//! The list (its tasks, then the scripts it ran once), a task's page (Notify switches, Triggers, Inputs, Variables,
//! Runs), a run's page (what its script said, its asks and the Bot's answers, the chats it started, its raw output
//! folded), and what the page's dialogs send (Change Task, Change Inputs, Add Trigger, Bind, the run form, Delete).
//!
//! A state machine both frontends drive, as client_core::docs is: what it asks of its host comes out as [`Ask`]s, each
//! sent via [`TaskRequest::send`] and its reply handed back to [`TasksView::took`]; [`TasksView::tick`] each second
//! reads again what's going.

use std::collections::BTreeMap;

use baude_wire::types::{
    Clock as WireClock, RunTask, RunTaskOp, Task as WireTask, TaskBind, TaskBindOp, TaskBinding,
    TaskChoice, TaskChoices, TaskChoicesOp, TaskChoicesReply, TaskChoicesType, TaskField,
    TaskFieldType, TaskGet, TaskGetOp, TaskLogLine, TaskLogLineKind, TaskLogLineOver,
    TaskReply as WireTaskReply, TaskRun, TaskRunGet, TaskRunGetOp, TaskRunKind, TaskRunReply,
    TaskRunStatus, TaskRuntime, TaskStarted, TaskStop, TaskStopOp, TaskTrigger, TaskTriggerKind,
    TaskVariable, TaskVariableType, Tasks as WireTasks, TasksOp, TasksReply,
};
use serde::{Deserialize, Serialize};
// Schema-open TaskField.default, TaskRun.inputs, and TaskTrigger payload values.
use serde_json::Value;

use crate::{connection::Client, copy::say};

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

impl Clock {
    fn from_wire(c: &WireClock) -> Self {
        Self {
            zone: c.zone.clone().flatten(),
            offset: c.offset.as_ref().and_then(|n| n.as_i64()),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Field {
    pub name: String,
    pub label: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    pub choices: Option<Vec<String>>,
    /// Schema `TaskField.default` is arbitrary JSON (string, number, bool, or null).
    pub default: Option<Value>,
    pub required: Option<bool>,
}

/// Preserve a draft across reordering, but never reuse an old editor for a
/// different field or a different kind in a revised ask.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AnswerKey(crate::state::HostItem, String, String);

impl AnswerKey {
    pub fn new(item: &crate::state::HostItem, field: &Field) -> Self {
        Self(item.clone(), field.name.clone(), field.kind.clone())
    }
}

impl Field {
    /// A form's field as the wire has it (a task's run form, an ask's form).
    pub fn from_wire(f: &TaskField) -> Self {
        Self {
            name: f.name.clone(),
            label: f.label.clone().flatten(),
            kind: match f.r#type {
                TaskFieldType::Text => "text",
                TaskFieldType::Number => "number",
                TaskFieldType::Bool => "bool",
                TaskFieldType::Choice => "choice",
            }
            .into(),
            choices: f.choices.clone().flatten(),
            default: f.default.clone(),
            required: f.required.flatten(),
        }
    }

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
    pub poll_s: Option<i64>,
    pub fills: Option<BTreeMap<String, String>>,
    pub error: Option<String>,
}

impl Trigger {
    fn from_wire(t: &TaskTrigger) -> Self {
        Self {
            id: t.id.clone(),
            kind: match t.kind {
                TaskTriggerKind::Schedule => "schedule",
                TaskTriggerKind::GitPush => "git_push",
            }
            .into(),
            every: t.every.as_ref().and_then(Option::as_ref).and_then(|n| n.as_i64()),
            at: t.at.clone().flatten(),
            days: t
                .days
                .as_ref()
                .and_then(Option::as_ref)
                .map(|d| d.iter().filter_map(|n| n.as_i64()).collect()),
            repo: t.repo.clone().flatten(),
            branch: t.branch.clone().flatten(),
            poll_s: t.poll_s.as_ref().and_then(Option::as_ref).and_then(|n| n.as_i64()),
            fills: t.fills.clone().flatten(),
            error: t.error.clone().flatten(),
        }
    }

    /// Build a new trigger from the Add Trigger dialog (with `fills`: input name -> payload key).
    pub fn from_new(t: &NewTrigger, fills: &BTreeMap<String, String>) -> Self {
        match t {
            NewTrigger::Every(m) => Self {
                kind: "schedule".into(),
                every: Some(*m),
                fills: Some(fills.clone()),
                ..Self::default()
            },
            NewTrigger::At { at, days } => Self {
                kind: "schedule".into(),
                at: Some(at.trim().to_owned()),
                days: Some(days.clone()),
                fills: Some(fills.clone()),
                ..Self::default()
            },
            NewTrigger::Push { repo, branch } => Self {
                kind: "git_push".into(),
                repo: Some(repo.trim().to_owned()),
                branch: Some(if branch.trim().is_empty() {
                    "main".into()
                } else {
                    branch.trim().to_owned()
                }),
                fills: Some(fills.clone()),
                ..Self::default()
            },
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Variable {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub description: Option<String>,
}

impl Variable {
    fn from_wire(v: &TaskVariable) -> Self {
        Self {
            name: v.name.clone(),
            kind: match v.r#type {
                TaskVariableType::Model => "model",
                TaskVariableType::Decider => "decider",
                TaskVariableType::Host => "host",
                TaskVariableType::BrowserHost => "browser_host",
                TaskVariableType::TerminalHost => "terminal_host",
                TaskVariableType::KubeContext => "kube_context",
                TaskVariableType::Pod => "pod",
                TaskVariableType::Container => "container",
                TaskVariableType::Database => "database",
                TaskVariableType::Text => "text",
            }
            .into(),
            description: v.description.clone().flatten(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Binding {
    pub value: String,
    pub label: Option<String>,
    pub effort: Option<String>,
    pub host: Option<String>,
    pub model: Option<String>,
    pub context: Option<String>,
    pub namespace: Option<String>,
    pub container: Option<String>,
}

impl Binding {
    fn from_wire(b: &TaskBinding) -> Self {
        Self {
            value: b.value.clone(),
            label: b.label.clone().flatten(),
            effort: b.effort.clone().flatten(),
            host: b.host.clone().flatten(),
            model: b.model.clone().flatten(),
            context: b.context.clone().flatten(),
            namespace: b.namespace.clone().flatten(),
            container: b.container.clone().flatten(),
        }
    }

    fn to_wire(&self) -> TaskBinding {
        TaskBinding {
            value: self.value.clone(),
            label: self.label.clone().map(Some),
            effort: self.effort.clone().map(Some),
            host: self.host.clone().map(Some),
            model: self.model.clone().map(Some),
            context: self.context.clone().map(Some),
            namespace: self.namespace.clone().map(Some),
            container: self.container.clone().map(Some),
        }
    }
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
    /// One line on what an inline run's script does.
    pub description: Option<String>,
    /// The chat (session id) that asked for the run, where known.
    pub from: Option<String>,
}

impl Run {
    fn from_wire(r: &TaskRun) -> Self {
        Self {
            id: r.id.clone(),
            task: r.task.clone(),
            name: r.name.clone().flatten(),
            version: r.version.clone().flatten(),
            kind: match r.kind {
                TaskRunKind::Manual => "manual",
                TaskRunKind::Schedule => "schedule",
                TaskRunKind::GitPush => "git_push",
            }
            .into(),
            status: match r.status {
                TaskRunStatus::Running => "running",
                TaskRunStatus::Asking => "asking",
                TaskRunStatus::Done => "done",
                TaskRunStatus::Failed => "failed",
                TaskRunStatus::Stopped => "stopped",
                TaskRunStatus::Skipped => "skipped",
            }
            .into(),
            started: r.started.as_f64().unwrap_or(0.),
            offset: r.offset.as_ref().and_then(Option::as_ref).and_then(|n| n.as_i64()),
            ended: r.ended.as_ref().and_then(Option::as_ref).and_then(|n| n.as_f64()),
            seconds: r.seconds.as_ref().and_then(Option::as_ref).and_then(|n| n.as_f64()),
            error: r.error.clone().flatten(),
            chats: r.chats.clone().flatten(),
            description: r.description.clone().flatten(),
            from: r.from.clone().flatten(),
        }
    }
}

/// One typed change to a task's settings sent via `TasksView::save`.
#[derive(Clone, Debug, PartialEq)]
pub enum TaskChange {
    Name(String),
    Paused(bool),
    NotifyFailure(bool),
    NotifyExit(bool),
    Triggers(Vec<Trigger>),
    Form(Vec<Field>),
}

#[derive(Serialize)]
struct SetField {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    choices: Option<Vec<String>>,
    /// Schema `TaskField.default` is arbitrary JSON.
    #[serde(skip_serializing_if = "Option::is_none")]
    default: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    required: Option<bool>,
}

#[derive(Serialize)]
struct SetTrigger {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    every: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    days: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    poll_s: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fills: Option<BTreeMap<String, String>>,
}

#[derive(Serialize)]
struct SetTask {
    id: String,
    name: String,
    runtime: String,
    form: Option<Vec<SetField>>,
    triggers: Option<Vec<SetTrigger>>,
    notify_failure: Option<bool>,
    notify_exit: Option<bool>,
    timeout_s: Option<i64>,
    paused: Option<bool>,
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
    pub timeout_s: Option<i64>,
    pub paused: Option<bool>,
    pub last: Option<Run>,
}

impl Task {
    fn from_wire(t: &WireTask) -> Self {
        Self {
            id: t.id.clone(),
            name: t.name.clone(),
            runtime: match t.runtime {
                TaskRuntime::Python => "python",
                TaskRuntime::Shell => "shell",
                TaskRuntime::Bot => "bot",
            }
            .into(),
            form: t
                .form
                .as_ref()
                .and_then(Option::as_ref)
                .map(|v| v.iter().map(Field::from_wire).collect()),
            triggers: t
                .triggers
                .as_ref()
                .and_then(Option::as_ref)
                .map(|v| v.iter().map(Trigger::from_wire).collect()),
            variables: t
                .variables
                .as_ref()
                .and_then(Option::as_ref)
                .map(|v| v.iter().map(Variable::from_wire).collect()),
            bindings: t.bindings.as_ref().and_then(Option::as_ref).map(|m| {
                m.iter()
                    .map(|(k, v)| (k.clone(), Binding::from_wire(v)))
                    .collect()
            }),
            warnings: t.warnings.clone().flatten(),
            notify_failure: t.notify_failure.flatten(),
            notify_exit: t.notify_exit.flatten(),
            timeout_s: t
                .timeout_s
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|n| n.as_i64()),
            paused: t.paused.flatten(),
            last: t.last.as_ref().and_then(Option::as_ref).map(Run::from_wire),
        }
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

    /// The task as it's sent to be set again (its script left as it is: the Bot's to change), with `change`
    /// (taskspage.kept). Returns `BTreeMap<String, Value>` because wire schema `Tasks.set` is an open map.
    pub fn kept(&self, change: TaskChange) -> BTreeMap<String, Value> {
        let mut copy = self.clone();
        match change {
            TaskChange::Name(name) => copy.name = name,
            TaskChange::Paused(paused) => copy.paused = Some(paused),
            TaskChange::NotifyFailure(on) => copy.notify_failure = Some(on),
            TaskChange::NotifyExit(on) => copy.notify_exit = Some(on),
            TaskChange::Triggers(triggers) => copy.triggers = Some(triggers),
            TaskChange::Form(form) => copy.form = Some(form),
        }
        let payload = SetTask {
            id: copy.id,
            name: copy.name,
            runtime: copy.runtime,
            form: copy.form.map(|fields| {
                fields
                    .into_iter()
                    .map(|f| SetField {
                        name: f.name,
                        label: f.label,
                        kind: f.kind,
                        choices: f.choices,
                        default: f.default,
                        required: f.required,
                    })
                    .collect()
            }),
            triggers: copy.triggers.map(|triggers| {
                triggers
                    .into_iter()
                    .map(|t| SetTrigger {
                        id: (!t.id.is_empty()).then_some(t.id),
                        kind: t.kind,
                        every: t.every,
                        at: t.at,
                        days: t.days,
                        repo: t.repo,
                        branch: t.branch,
                        poll_s: t.poll_s,
                        fills: t.fills,
                    })
                    .collect()
            }),
            notify_failure: copy.notify_failure,
            notify_exit: copy.notify_exit,
            timeout_s: copy.timeout_s,
            paused: copy.paused,
        };
        // Wire schema `Tasks.set` is an open JSON object (`BTreeMap<String, Value>`).
        match serde_json::to_value(payload) {
            Ok(Value::Object(map)) => map.into_iter().collect(),
            _ => BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct LogLine {
    pub at: f64,
    pub kind: String,
    pub text: String,
    /// Schema `TaskLogLine.values` is an arbitrary form-values map.
    pub values: Option<BTreeMap<String, Value>>,
    pub error: Option<bool>,
    pub session: Option<String>,
    pub over: Option<String>,
}

impl LogLine {
    fn from_wire(l: &TaskLogLine) -> Self {
        Self {
            at: l.at.as_f64().unwrap_or(0.),
            kind: match l.kind {
                TaskLogLineKind::Out => "out",
                TaskLogLineKind::Err => "err",
                TaskLogLineKind::Say => "say",
                TaskLogLineKind::Ask => "ask",
                TaskLogLineKind::Answer => "answer",
                TaskLogLineKind::Status => "status",
                TaskLogLineKind::Agent => "agent",
                TaskLogLineKind::Warning => "warning",
            }
            .into(),
            text: l.text.clone(),
            values: l.values.clone().flatten(),
            error: l.error.flatten(),
            session: l.session.clone(),
            over: l.over.map(|o| {
                match o {
                    TaskLogLineOver::Finished => "finished",
                    TaskLogLineOver::Stopped => "stopped",
                    TaskLogLineOver::Failed => "failed",
                }
                .into()
            }),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Choice {
    pub binding: Binding,
    pub detail: Option<String>,
    pub efforts: Option<Vec<String>>,
}

impl Choice {
    fn from_wire(c: &TaskChoice) -> Self {
        Self {
            binding: Binding::from_wire(&c.binding),
            detail: c.detail.clone().flatten(),
            efforts: c.efforts.clone().flatten(),
        }
    }

    pub fn shown(&self) -> String {
        bound_label(&self.binding)
    }
}

/// What a binding's shown as: its label, else its value.
pub fn bound_label(b: &Binding) -> String {
    b.label
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&b.value)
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

/// When a run ended: when it started, if the host didn't say.
fn ended(run: &Run) -> f64 {
    run.ended.filter(|t| *t > 0.).unwrap_or(run.started)
}

/// A run's row title: what it does (its description), else its name, else its task's title, else "Inline script".
pub fn run_title(run: &Run, task: Option<&str>) -> String {
    [run.description.as_deref(), run.name.as_deref(), task]
        .into_iter()
        .flatten()
        .find(|n| !n.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| say("tasks.inline_name", &[]))
}

/// When a run ended (when it started, if the host didn't say), short.
pub fn ended_at(run: &Run, clock: Option<&Clock>) -> String {
    stamp(ended(run), run.offset.or(clock.and_then(|c| c.offset)), true)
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
        choice.binding.label.as_deref(),
        Some(choice.binding.value.as_str()),
        choice.detail.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase();
    words.iter().all(|w| hay.contains(w.as_str()))
}

/// One of a run form's values, as it's sent: a checkbox's, a number, or text.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum TaskValue {
    Bool(bool),
    Number(serde_json::Number),
    Text(String),
}

/// text as a number (baudelib.tasks.number_of): Ok(None) when empty; Err when it isn't a finite number in plain digits.
pub fn number_of(text: &str) -> Result<Option<serde_json::Number>, ()> {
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
    Ok(if n.fract() == 0. && n.abs() < 9e15 {
        Some((n as i64).into())
    } else {
        serde_json::Number::from_f64(n)
    })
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
pub fn form_inputs(fields: &[Field], values: &[FormValue]) -> BTreeMap<String, TaskValue> {
    let mut out = BTreeMap::new();
    for (f, v) in fields.iter().zip(values) {
        let value = match v {
            FormValue::Bool(b) => Some(TaskValue::Bool(*b)),
            FormValue::Choice(c) => Some(TaskValue::Text(c.clone())),
            FormValue::Text(t) if f.kind == "number" => match number_of(t) {
                Ok(n) => n.map(TaskValue::Number),
                Err(()) => Some(TaskValue::Text(t.clone())),
            },
            FormValue::Text(t) => Some(TaskValue::Text(t.clone())),
        };
        if let Some(value) = value {
            out.insert(f.name.clone(), value);
        }
    }
    out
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

/// The inputs as Change Inputs makes them: (name, type, choices typed comma-separated, default typed).
pub fn form_fields(rows: &[(String, String, String, String)]) -> Vec<Field> {
    rows.iter()
        .map(|(name, kind, choices, default)| Field {
            name: name.trim().to_owned(),
            label: None,
            kind: kind.clone(),
            choices: (kind == "choice").then(|| {
                choices
                    .split(',')
                    .map(str::trim)
                    .filter(|c| !c.is_empty())
                    .map(str::to_owned)
                    .collect()
            }),
            // Schema `TaskField.default` is arbitrary JSON; Change Inputs edits defaults as strings.
            default: (!default.is_empty()).then(|| Value::String(default.clone())),
            required: None,
        })
        .collect()
}

/// The binding Bind saves (taskspage.bind's done): what's picked, if what's typed is still what it shows; else a
/// choice whose label or value is what's typed; else what's typed; a model's effort beside it.
pub fn binding_for(
    typed: &str,
    picked: Option<&Binding>,
    choices: &[Choice],
    effort: Option<&str>,
    model: bool,
) -> Option<Binding> {
    let text = typed.trim();
    let mut binding = match picked {
        Some(p) if bound_label(p) == typed => Some(p.clone()),
        _ if text.is_empty() => None,
        _ => choices
            .iter()
            .find(|c| {
                let low = text.to_lowercase();
                c.binding
                    .label
                    .as_deref()
                    .is_some_and(|l| l.to_lowercase() == low)
                    || c.binding.value.to_lowercase() == low
            })
            .map(|c| c.binding.clone())
            .or_else(|| {
                Some(Binding {
                    value: text.to_owned(),
                    ..Binding::default()
                })
            }),
    };
    if model && let Some(b) = binding.as_mut() {
        b.effort = effort.map(str::to_owned);
    }
    binding
}

// ---- a run's log ----------------------------------------------------------------------------------------------------

/// A part of a run's log as its page draws it, in order (taskspage.log_line): what its script said (Markdown), a
/// warning, an ask's or answer's or started chat's card, a plain line; its raw output and errors are under Output.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Said(String),
    Warning(String),
    /// (its text Markdown, as what's asked and answered is)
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
                    // (a form's values are data, not words: as code)
                    Some(v) if !v.is_empty() => {
                        format!("```json\n{}\n```", serde_json::to_string_pretty(v).unwrap_or_default())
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

/// A typed wire request the Tasks page sends to a Bot's host.
#[derive(Clone, Debug)]
pub enum TaskRequest {
    Tasks(WireTasks),
    Task(TaskGet),
    TaskRun(TaskRunGet),
    Run(RunTask),
    Stop(TaskStop),
    Choices(TaskChoices),
    Bind(TaskBind),
}

/// A typed reply returned for a `TaskRequest`.
#[derive(Clone, Debug)]
pub enum TaskReply {
    Tasks(TasksReply),
    Task(Box<WireTaskReply>),
    TaskRun(Box<TaskRunReply>),
    Started(Box<TaskStarted>),
    Choices(TaskChoicesReply),
    Error(String),
}

impl TaskRequest {
    /// Send the request over `client`, decoding the wire reply into `TaskReply`.
    pub async fn send(&self, client: &Client) -> TaskReply {
        match self {
            TaskRequest::Tasks(req) => match client.call_or_error::<_, TasksReply>(req).await {
                Ok(Ok(reply)) => TaskReply::Tasks(reply),
                Ok(Err(err)) => TaskReply::Error(err.error),
                Err(e) => TaskReply::Error(e.to_string()),
            },
            TaskRequest::Task(req) => match client.call_or_error::<_, WireTaskReply>(req).await {
                Ok(Ok(reply)) => TaskReply::Task(Box::new(reply)),
                Ok(Err(err)) => TaskReply::Error(err.error),
                Err(e) => TaskReply::Error(e.to_string()),
            },
            TaskRequest::TaskRun(req) => match client.call_or_error::<_, TaskRunReply>(req).await {
                Ok(Ok(reply)) => TaskReply::TaskRun(Box::new(reply)),
                Ok(Err(err)) => TaskReply::Error(err.error),
                Err(e) => TaskReply::Error(e.to_string()),
            },
            TaskRequest::Run(req) => match client.call_or_error::<_, TaskStarted>(req).await {
                Ok(Ok(reply)) => TaskReply::Started(Box::new(reply)),
                Ok(Err(err)) => TaskReply::Error(err.error),
                Err(e) => TaskReply::Error(e.to_string()),
            },
            TaskRequest::Stop(req) => match client.call_or_error::<_, TaskRunReply>(req).await {
                Ok(Ok(reply)) => TaskReply::TaskRun(Box::new(reply)),
                Ok(Err(err)) => TaskReply::Error(err.error),
                Err(e) => TaskReply::Error(e.to_string()),
            },
            TaskRequest::Choices(req) => {
                match client.call_or_error::<_, TaskChoicesReply>(req).await {
                    Ok(Ok(reply)) => TaskReply::Choices(reply),
                    Ok(Err(err)) => TaskReply::Error(err.error),
                    Err(e) => TaskReply::Error(e.to_string()),
                }
            }
            TaskRequest::Bind(req) => match client.call_or_error::<_, WireTaskReply>(req).await {
                Ok(Ok(reply)) => TaskReply::Task(Box::new(reply)),
                Ok(Err(err)) => TaskReply::Error(err.error),
                Err(e) => TaskReply::Error(e.to_string()),
            },
        }
    }
}

fn choices_type(kind: &str) -> Option<TaskChoicesType> {
    Some(match kind {
        "model" => TaskChoicesType::Model,
        "decider" => TaskChoicesType::Decider,
        "host" => TaskChoicesType::Host,
        "browser_host" => TaskChoicesType::BrowserHost,
        "terminal_host" => TaskChoicesType::TerminalHost,
        "kube_context" => TaskChoicesType::KubeContext,
        "pod" => TaskChoicesType::Pod,
        "container" => TaskChoicesType::Container,
        "database" => TaskChoicesType::Database,
        _ => return None,
    })
}

#[derive(Clone, Debug)]
pub struct Ask {
    pub host: String,
    pub request: TaskRequest,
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
    /// Whether a run is still going (running, or waiting on an answer).
    fn going(r: &Run) -> bool {
        matches!(r.status.as_str(), "running" | "asking")
    }

    /// The inline runs still going: listed with the tasks.
    pub fn inline_going(&self) -> impl Iterator<Item = &Run> {
        self.inline.iter().filter(|r| Self::going(r))
    }

    /// Finished runs, newest first, each with its row's title: inline runs and each task's last run once it has
    /// ended, together (BaudeInternal#654). A run without a description or name is titled by its task.
    pub fn finished(&self) -> Vec<(String, Run)> {
        let mut runs: Vec<(String, Run)> = self
            .inline
            .iter()
            .filter(|r| !Self::going(r))
            .map(|r| (run_title(r, None), r.clone()))
            .chain(self.tasks.iter().filter_map(|t| {
                let r = t.last.as_ref().filter(|r| !Self::going(r))?;
                Some((run_title(r, Some(&t.title())), r.clone()))
            }))
            .collect();
        runs.sort_by(|(_, a), (_, b)| ended(b).total_cmp(&ended(a)));
        runs
    }

    fn ask(&self, build: impl FnOnce(String) -> TaskRequest, doing: &'static str) -> Option<Ask> {
        let (host, session) = self.target.clone()?;
        Some(Ask {
            host,
            request: build(session),
            token: Token {
                round: self.round,
                doing,
                then_list: false,
            },
        })
    }

    fn ask_tasks(&self) -> Option<Ask> {
        self.ask(
            |session| {
                TaskRequest::Tasks(WireTasks {
                    op: TasksOp::Value,
                    req: None,
                    trace: None,
                    session,
                    set: None,
                    delete: None,
                })
            },
            "load",
        )
    }

    fn ask_task(&self, id: &str) -> Option<Ask> {
        let id = id.to_owned();
        self.ask(
            |session| {
                TaskRequest::Task(TaskGet {
                    op: TaskGetOp::Value,
                    req: None,
                    trace: None,
                    session,
                    id,
                    script: None,
                })
            },
            "load",
        )
    }

    fn ask_run(&self, run: &str) -> Option<Ask> {
        let run = run.to_owned();
        self.ask(
            |session| {
                TaskRequest::TaskRun(TaskRunGet {
                    op: TaskRunGetOp::Value,
                    req: None,
                    trace: None,
                    session,
                    run,
                    pictures: None,
                })
            },
            "load",
        )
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
        let mut asks: Vec<Ask> = self.ask_tasks().into_iter().collect();
        if self.shown == Shown::Task
            && let Some(t) = &self.task
        {
            asks.extend(self.ask_task(&t.id));
        }
        if self.shown == Shown::Run
            && let Some(r) = &self.run
        {
            asks.extend(self.ask_run(&r.id));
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
            && (going(&r.status)
                || (r.chats.as_ref().is_some_and(|c| !c.is_empty())
                    && self.ticks % 5 == 0
                    && !all_reported(r, &self.log, now)))
        {
            asks.extend(self.ask_run(&r.id));
        }
        if self.ticks % if going_any { 5 } else { 30 } == 0 {
            asks.extend(self.ask_tasks());
            if self.shown == Shown::Task
                && going_any
                && let Some(t) = &self.task
            {
                asks.extend(self.ask_task(&t.id));
            }
        }
        asks
    }

    /// A task's page opened.
    pub fn open_task(&mut self, id: &str) -> Vec<Ask> {
        self.task = self.tasks.iter().find(|t| t.id == id).cloned();
        self.runs.clear();
        self.shown = Shown::Task;
        self.ask_task(id).into_iter().collect()
    }

    /// A run's page opened.
    pub fn open_run(&mut self, run: Run) -> Vec<Ask> {
        let id = run.id.clone();
        // (opened from the list: Back goes to its own task, or to the list for a script run once)
        if self.task.as_ref().is_none_or(|t| t.id != run.task) {
            self.task = self.tasks.iter().find(|t| t.id == run.task).cloned();
            self.runs.clear();
        }
        self.run = Some(run);
        self.log.clear();
        self.shown = Shown::Run;
        self.ask_run(&id).into_iter().collect()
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
        let id = task.id.clone();
        (
            false,
            self.ask(
                |session| {
                    TaskRequest::Run(RunTask {
                        op: RunTaskOp::Value,
                        req: None,
                        trace: None,
                        session,
                        id: Some(id),
                        script: None,
                        runtime: None,
                        name: None,
                        timeout_s: None,
                        stop_on: None,
                        inputs: None,
                        waited: None,
                        description: None,
                        from: None,
                    })
                },
                "run",
            )
            .into_iter()
            .collect(),
        )
    }

    /// The task run with its form filled.
    pub fn run_with(&mut self, task: &Task, inputs: BTreeMap<String, TaskValue>) -> Vec<Ask> {
        let id = task.id.clone();
        // (RunTask.inputs: the schema's any JSON, by field name)
        let inputs: BTreeMap<String, Value> = inputs.iter().map(|(k, v)| (k.clone(), serde_json::json!(v))).collect();
        self.ask(
            |session| {
                TaskRequest::Run(RunTask {
                    op: RunTaskOp::Value,
                    req: None,
                    trace: None,
                    session,
                    id: Some(id),
                    script: None,
                    runtime: None,
                    name: None,
                    timeout_s: None,
                    stop_on: None,
                    inputs: Some(inputs),
                    waited: None,
                    description: None,
                    from: None,
                })
            },
            "run",
        )
        .into_iter()
        .collect()
    }

    /// The task set again as changed (its script left as it is).
    pub fn save(&mut self, task: &Task, change: TaskChange) -> Vec<Ask> {
        let set = task.kept(change);
        self.ask(
            |session| {
                TaskRequest::Tasks(WireTasks {
                    op: TasksOp::Value,
                    req: None,
                    trace: None,
                    session,
                    set: Some(set),
                    delete: None,
                })
            },
            "save",
        )
        .into_iter()
        .collect()
    }

    pub fn delete(&mut self, task: &Task) -> Vec<Ask> {
        let id = task.id.clone();
        let mut ask = self.ask(
            |session| {
                TaskRequest::Tasks(WireTasks {
                    op: TasksOp::Value,
                    req: None,
                    trace: None,
                    session,
                    set: None,
                    delete: Some(id),
                })
            },
            "delete",
        );
        if let Some(a) = ask.as_mut() {
            a.token.then_list = true;
        }
        ask.into_iter().collect()
    }

    pub fn stop(&mut self, run: &Run) -> Vec<Ask> {
        let id = run.id.clone();
        self.ask(
            |session| {
                TaskRequest::Stop(TaskStop {
                    op: TaskStopOp::Value,
                    req: None,
                    trace: None,
                    session,
                    run: id,
                })
            },
            "stop",
        )
        .into_iter()
        .collect()
    }

    /// The choices a variable's type has on its host (the Bind dialog's list; none for text).
    pub fn choices_for(&mut self, kind: &str) -> Vec<Ask> {
        self.choices = None;
        let Some(kind) = choices_type(kind) else {
            return Vec::new();
        };
        self.ask(
            |session| {
                TaskRequest::Choices(TaskChoices {
                    op: TaskChoicesOp::Value,
                    req: None,
                    trace: None,
                    session,
                    r#type: kind,
                })
            },
            "load",
        )
        .into_iter()
        .collect()
    }

    pub fn bind(&mut self, task: &Task, name: &str, binding: Option<Binding>) -> Vec<Ask> {
        let id = task.id.clone();
        let name = name.to_owned();
        let binding = Some(binding.map(|b| b.to_wire()));
        self.ask(
            |session| {
                TaskRequest::Bind(TaskBind {
                    op: TaskBindOp::Value,
                    req: None,
                    trace: None,
                    session,
                    id,
                    name,
                    binding,
                })
            },
            "save",
        )
        .into_iter()
        .collect()
    }

    /// A reply (Error: its host not reached or refused/errored).
    pub fn took(&mut self, token: Token, reply: TaskReply) -> Vec<Ask> {
        if token.round != self.round {
            return Vec::new();
        }
        if let TaskReply::Error(why) = reply {
            self.said = Some((
                say("tasks.couldnt", &[("doing", token.doing.into())]),
                (!why.is_empty()).then_some(why),
            ));
            return Vec::new();
        }
        self.said = None;
        let mut asks = Vec::new();
        if token.then_list {
            self.shown = Shown::List;
            self.task = None;
        }
        match reply {
            TaskReply::Tasks(r) => {
                if let Some(clock) = r.clock.as_ref() {
                    self.clock = Some(Clock::from_wire(clock));
                }
                self.tasks = r
                    .tasks
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .map(Task::from_wire)
                    .collect();
                self.inline = r
                    .inline
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .map(Run::from_wire)
                    .collect();
                if let Some(t) = &self.task
                    && !self.tasks.iter().any(|x| x.id == t.id)
                {
                    self.task = None;
                    self.shown = Shown::List;
                }
            }
            TaskReply::Task(r) => {
                if let Some(clock) = r.clock.as_ref() {
                    self.clock = Some(Clock::from_wire(clock));
                }
                self.task = r.task.as_ref().map(Task::from_wire);
                self.runs = r
                    .runs
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .map(Run::from_wire)
                    .collect();
            }
            TaskReply::TaskRun(r) => {
                self.run = Some(Run::from_wire(&r.run));
                self.log = r
                    .log
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .map(LogLine::from_wire)
                    .collect();
                if let Some(Some(bot)) = r.bot {
                    self.bot = Some(bot);
                }
                if let Some(run) = &self.run {
                    if run.task == INLINE {
                        self.task = None;
                        self.runs.clear();
                    } else if !run.task.is_empty()
                        && self.task.as_ref().map(|t| t.id.as_str()) != Some(run.task.as_str())
                    {
                        let task_id = run.task.clone();
                        self.task = None;
                        self.runs.clear();
                        asks.extend(self.ask_task(&task_id));
                    }
                }
            }
            TaskReply::Started(r) => {
                self.run = Some(Run::from_wire(&r.run));
                asks.extend(self.ask_tasks());
                if let Some(t) = &self.task {
                    asks.extend(self.ask_task(&t.id));
                }
            }
            TaskReply::Choices(r) => {
                let kind = r.r#type.unwrap_or_default();
                let choices = r
                    .choices
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .map(Choice::from_wire)
                    .collect();
                self.choices = Some((kind, choices));
            }
            TaskReply::Error(_) => {}
        }
        asks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revised_checkbox_ignores_the_previous_text_editor() {
        let item = crate::state::HostItem { host: "here".into(), id: "ask".into() };
        let mut field: Field = serde_json::from_str(r#"{"type":"text","name":"publish"}"#).unwrap();
        let drafts = BTreeMap::from([(AnswerKey::new(&item, &field), FormValue::Text("old".into()))]);
        field.kind = "bool".into();
        let start = form_start(std::slice::from_ref(&field));
        let answer = drafts.get(&AnswerKey::new(&item, &field)).unwrap_or(&start[0]);
        assert_eq!(form_inputs(&[field], std::slice::from_ref(answer))["publish"], TaskValue::Bool(false));
    }

    #[test]
    fn run_and_ask_fields_keep_their_types_after_changes() {
        let fields: Vec<Field> = serde_json::from_str(r#"[
            {"name":"tests","type":"bool","default":true},
            {"name":"target","type":"choice","choices":["Linux","macOS"]},
            {"name":"jobs","type":"number","default":2},
            {"name":"notes","type":"text"}
        ]"#).unwrap();
        let mut values = form_start(&fields);
        assert_eq!(values[0], FormValue::Bool(true));
        values[0] = FormValue::Bool(false);
        values[1] = FormValue::Choice("macOS".into());
        values[3] = FormValue::Text("Preview".into());
        let inputs = form_inputs(&fields, &values);
        assert_eq!(inputs["tests"], TaskValue::Bool(false));
        assert_eq!(inputs["target"], TaskValue::Text("macOS".into()));
        assert!(matches!(inputs["jobs"], TaskValue::Number(_)));
        assert_eq!(inputs["notes"], TaskValue::Text("Preview".into()));
    }

    #[test]
    fn triggers_said() {
        let t = |s: &str| serde_json::from_str::<Trigger>(s).unwrap();
        assert!(trigger_said(&t(r#"{"kind": "schedule", "every": 120}"#), None).contains('2'));
        assert!(
            !trigger_said(
                &t(r#"{"kind": "schedule", "at": "09:00", "days": [0,1,2,3,4]}"#),
                None
            )
            .is_empty()
        );
        assert!(
            trigger_said(
                &t(r#"{"kind": "git_push", "repo": "/home/a/site", "branch": "main"}"#),
                Some("/home/a")
            )
            .contains("~/site")
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(number_of("12").unwrap(), Some(12.into()));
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
            BTreeMap::from([("n".into(), TaskValue::Number(serde_json::Number::from_f64(2.5).unwrap()))])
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

    /// What a Bot was asked and answered is Markdown as it was written; a form's values are code, their _s and *s kept.
    #[test]
    fn cards_are_markdown() {
        let answer = LogLine { kind: "answer".into(), text: "# Done\n- one".into(), ..Default::default() };
        let form = LogLine {
            values: Some([("run_all_tests".to_owned(), serde_json::json!("*"))].into()),
            ..answer.clone()
        };
        let (parts, _) = log_parts(&[answer, form], Some("Juniper"), &|_| None);
        let texts: Vec<&str> = parts
            .iter()
            .map(|p| match p {
                Part::Card { text, .. } => text.as_str(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(texts, ["# Done\n- one", "```json\n{\n  \"run_all_tests\": \"*\"\n}\n```"]);
    }

    #[test]
    fn binds() {
        let choices = vec![Choice {
            binding: Binding {
                value: "sonnet".into(),
                label: Some("Sonnet 5.5".into()),
                ..Default::default()
            },
            ..Default::default()
        }];
        let b = binding_for("sonnet 5.5", None, &choices, Some("low"), true);
        assert_eq!(
            b,
            Some(Binding {
                value: "sonnet".into(),
                label: Some("Sonnet 5.5".into()),
                effort: Some("low".into()),
                ..Default::default()
            })
        );
        assert_eq!(binding_for("", None, &choices, None, false), None);
    }
}
