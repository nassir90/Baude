//! What the Kubernetes view and the Docker view are both made of (kubeview.ResourceView): a page's objects in a table
//! the host made (its columns, and each row's cells, sort keys, tones, tips), sorted by any column, narrowed by the
//! filter box and by column filters (ColumnFilters: a column of a few words gets a funnel, a check per value), and the
//! status line under it. Both frontends draw a [`Table`]; neither sorts or filters on its own.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use serde_json::{Map, Value, json};

use crate::copy::say;

/// What a request is for: its answer goes back to the view with it (answer).
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Contexts,
    Connect,
    List,
    Summary,
    /// An object's YAML (Kubernetes: namespace and name) or inspect (Docker: id).
    Details(String),
    /// A delete or another action, on the context it was confirmed for.
    Act(String),
}

/// A request to send for the view, with the step it belongs to (a reply to an older step is dropped).
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub generation: u64,
    pub step: Step,
    pub request: Value,
}

/// Why the page can't be read (kubectl's or docker's failure, diagnosed), or why a request failed.
#[derive(Clone, Debug, PartialEq)]
pub struct Fault {
    pub title: String,
    pub why: String,
    pub fix: Option<String>,
    pub said: String,
}

impl Fault {
    /// A reply's fault, or its error as one.
    pub fn of(reply: &Value) -> Option<Self> {
        if let Some(f) = reply.get("fault").filter(|f| f.is_object()) {
            return Some(Self {
                title: f["title"].as_str().unwrap_or_default().to_owned(),
                why: f["why"].as_str().unwrap_or_default().to_owned(),
                fix: f["fix"].as_str().map(str::to_owned),
                said: f["said"].as_str().unwrap_or_default().to_owned(),
            });
        }
        reply["error"]
            .as_str()
            .filter(|e| !e.is_empty())
            .map(|e| Self {
                title: e.to_owned(),
                why: String::new(),
                fix: None,
                said: String::new(),
            })
    }
}

/// What's in the table's place.
#[derive(Clone, Debug, PartialEq)]
pub enum Screen {
    /// Nothing read yet: the status line says what's being read.
    Reading,
    Table,
    /// Kubernetes' Home: the stack's totals.
    Home,
    /// The page can't be read: why, the command that fixes it, Try Again, and what the tool wrote.
    Fault(Fault),
    /// The context shown went from the kubeconfig: "This cluster was removed", and the contexts to pick from.
    Removed,
    /// The tool isn't on the host (a Dep: what's missing and how it's installed).
    Missing(Value),
    /// Nothing to show: why (no context).
    Empty(String),
}

/// A row of the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub enum SideRow {
    /// A category's heading (its fold, where it folds: clicked, it folds).
    Head {
        title: String,
        icon: String,
        folded: Option<bool>,
    },
    /// A page: nested under its heading, or a category of its own (with its icon); dim (with why) where it isn't
    /// served.
    Page {
        key: String,
        title: String,
        nested: bool,
        icon: Option<String>,
        enabled: bool,
        tip: Option<String>,
        selected: bool,
    },
}

/// An object shown beside the table: its title and its text (YAML, JSON), till it's read None.
#[derive(Clone, Debug, PartialEq)]
pub struct Details {
    pub key: String,
    pub title: String,
    pub text: Option<String>,
    pub file: String,
}

/// A confirmation asked before something is removed: its heading, body and destructive response, and what's sent
/// if it's confirmed.
#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub heading: String,
    pub body: String,
    pub response: String,
    pub ask: Ask,
    /// What the status line says meanwhile.
    pub doing: String,
}

/// A row's buttons, at its end: its log, a shell, and ⋮'s items (action, label).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowButtons {
    pub logs: bool,
    pub shell: bool,
    pub menu: Vec<(String, String)>,
}

/// What a row's action does.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Sent at once; what the status line says meanwhile.
    Send(Ask, String),
    /// Asked first.
    Confirm(Confirm),
    /// A log followed in the dock: its tab's title, the follow request.
    Logs(String, Value),
    /// A shell in the dock: its tab's title, the command (run on the host's terminal).
    Shell(String, Value),
    Nothing,
}

/// The Kubernetes view and the Docker view, as a frontend draws them (kubeview.ResourceView): the same bar,
/// sidebar, table, details and dock; each asks its own ops.
pub trait ResourceView {
    /// The view's name (Kubernetes, Docker).
    fn title(&self) -> String;
    /// The column filters' setting.
    fn hidden_setting(&self) -> &'static str;
    /// The host's contexts (names), and the one shown.
    fn contexts(&self) -> (Vec<String>, Option<String>);
    fn context_tip(&self) -> String;
    fn read_contexts(&mut self, host: &str) -> Ask;
    /// A context picked: its page read; the settings change that remembers it.
    fn switch(&mut self, name: &str) -> (Ask, Map<String, Value>);
    /// The page read again (Refresh, the timer).
    fn reload(&mut self) -> Option<Ask>;
    /// A reply to ask: the view as it says; the next request, if there's one.
    fn answer(&mut self, ask: &Ask, reply: &Value, settings: &Map<String, Value>) -> Option<Ask>;
    fn side_rows(&self) -> Vec<SideRow>;
    /// A page's row clicked.
    fn pick_page(&mut self, key: &str) -> Option<Ask>;
    /// A heading clicked: folded or shown again; the settings change.
    fn fold(&mut self, _title: &str) -> Option<Map<String, Value>> {
        None
    }
    fn screen(&self) -> Screen;
    fn table(&self) -> &Table;
    fn table_mut(&mut self) -> &mut Table;
    /// The rows shown, in order, by index into the table's rows.
    fn shown(&self) -> Vec<usize>;
    fn choices(&self, column: usize) -> Vec<Choice>;
    fn column_shown(&self, _column: usize) -> bool {
        true
    }
    fn status(&self) -> String;
    fn details(&self) -> Option<&Details>;
    fn select(&mut self, row: usize) -> Option<Ask>;
    fn selected_row(&self) -> Option<usize>;
    fn hide_details(&mut self);
    fn row_buttons(&self, row: usize) -> RowButtons;
    /// A row's button: "logs", "shell", or one of ⋮'s actions.
    fn act(&mut self, row: usize, action: &str) -> Act;
    /// Confirmed: sent, its note said.
    fn confirmed(&mut self, confirm: &Confirm) -> Ask {
        self.table_mut().set_note(confirm.doing.clone());
        confirm.ask.clone()
    }
    /// A link in a cell (a namespace, an owner) clicked.
    fn link(&mut self, _row: usize, _column: usize) -> Option<Ask> {
        None
    }
    /// The cell's link kind (namespace, owner), where it's one.
    fn cell_link(&self, _column: usize) -> bool {
        false
    }
}

/// A column the host made: its title, and what it holds (name, namespace, status, age, containers, owner…), or none.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub title: String,
    pub kind: Option<String>,
}

impl Column {
    pub fn from_wire(value: &Value) -> Self {
        Self {
            title: value["title"].as_str().unwrap_or_default().to_owned(),
            kind: value["kind"].as_str().map(str::to_owned),
        }
    }

    fn kind(&self) -> &str {
        self.kind.as_deref().unwrap_or("")
    }

    /// A cell's widest, in characters (ResourceView.CHARS): a name's, another's.
    pub fn chars(&self) -> usize {
        if self.kind() == "name" { 80 } else { 48 }
    }

    /// The column takes the room left over: a name, a Message or Rules (make_column's expand).
    pub fn expands(&self) -> bool {
        self.kind() == "name" || matches!(self.title.as_str(), "Message" | "Rules")
    }

    /// Its fixed width in px, where it has one (kube.name-width, kube.namespace-width, and three wide ones).
    pub fn fixed_width(&self, name_width: f32, namespace_width: f32) -> Option<f32> {
        match (self.kind(), self.title.as_str()) {
            ("name", _) => Some(name_width),
            ("namespace", _) => Some(namespace_width),
            (_, "Message") => Some(420.),
            (_, "Rules") => Some(320.),
            (_, "Involved Object") => Some(260.),
            _ => None,
        }
    }
}

/// A cell's tone, as the host gives it: its text in the theme's green, orange or red.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    Bad,
}

/// An object's row: its cells' texts and what each sorts by, as the host made them, and the object (the wire's row,
/// whole: a Kubernetes row's namespace and containers, a Docker row's id and actions).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub cells: Vec<String>,
    pub keys: Vec<Value>,
    pub obj: Value,
}

impl Row {
    pub fn from_wire(obj: Value) -> Self {
        let cells = obj["cells"]
            .as_array()
            .map(|cells| {
                cells
                    .iter()
                    .map(|c| c.as_str().unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let keys = obj["keys"].as_array().cloned().unwrap_or_default();
        Self { cells, keys, obj }
    }

    pub fn cell(&self, i: usize) -> &str {
        self.cells.get(i).map(String::as_str).unwrap_or_default()
    }

    fn listed(&self, field: &str, i: usize) -> &str {
        self.obj[field]
            .get(i)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    /// The cell's tone, or none.
    pub fn tone(&self, i: usize) -> Option<Tone> {
        match self.listed("tones", i) {
            "ok" => Some(Tone::Ok),
            "warn" => Some(Tone::Warn),
            "bad" => Some(Tone::Bad),
            _ => None,
        }
    }

    /// The cell's tooltip: the host's (an age's time in full), else its text when it's too long to show whole.
    pub fn tip(&self, i: usize, column: &Column) -> Option<String> {
        let tip = self.listed("tips", i);
        if !tip.is_empty() {
            return Some(tip.to_owned());
        }
        let text = self.cell(i);
        let most = if column.kind() == "name" { 30 } else { 40 };
        (text.chars().count() > most).then(|| text.to_owned())
    }

    /// What a column's filter goes by for the row: the row's own word where it gives one (a Docker container's state
    /// for its Status, whose text says how long), else the cell's text (kube_filter_value).
    pub fn filter_value(&self, i: usize) -> &str {
        match self.listed("filters", i) {
            "" => self.cell(i),
            word => word,
        }
    }

    /// The text field of the object (name, namespace, id), or empty.
    pub fn text(&self, field: &str) -> &str {
        self.obj[field].as_str().unwrap_or_default()
    }
}

/// Two sort keys compared: numbers (and lists of them) before text, nothing last (kube_order).
pub fn order(a: Option<&Value>, b: Option<&Value>) -> Ordering {
    fn rank(key: Option<&Value>) -> (u8, Vec<f64>, String) {
        match key {
            None | Some(Value::Null) => (2, vec![], String::new()),
            Some(Value::String(s)) if s.is_empty() => (2, vec![], String::new()),
            Some(Value::Bool(b)) => (0, vec![f64::from(u8::from(*b))], String::new()),
            Some(Value::Number(n)) => (0, vec![n.as_f64().unwrap_or(0.)], String::new()),
            Some(Value::Array(items)) => (
                0,
                items.iter().map(|v| v.as_f64().unwrap_or(0.)).collect(),
                String::new(),
            ),
            Some(Value::String(s)) => (1, vec![], s.clone()),
            Some(other) => (1, vec![], other.to_string()),
        }
    }
    let (x, y) = (rank(a), rank(b));
    x.0.cmp(&y.0)
        .then_with(|| {
            x.1.iter()
                .zip(&y.1)
                .map(|(p, q)| p.total_cmp(q))
                .find(|o| o.is_ne())
                .unwrap_or_else(|| x.1.len().cmp(&y.1.len()))
        })
        .then_with(|| x.2.cmp(&y.2))
}

/// A column a filter is offered on has words, few of them: more values than this and it's a list to search, not one
/// to tick through; a value longer than this is a sentence, not a word.
pub const FILTER_MOST: usize = 30;
pub const FILTER_LONGEST: usize = 40;
/// The kinds of column never offered one.
pub const FILTER_NEVER: [&str; 3] = ["name", "age", "containers"];

/// Whether a column offers a filter (kube_filterable): it isn't a name, age or containers column, it sorts by its
/// text, each value has a letter and is FILTER_LONGEST at most, there are FILTER_MOST or fewer, and some value is had
/// by more than one row (but for a status column). One that's filtered keeps its funnel.
pub fn filterable(kind: &str, values: &[&str], keys: &[Option<&Value>], filtered: bool) -> bool {
    if filtered {
        return true;
    }
    if FILTER_NEVER.contains(&kind) || values.is_empty() {
        return false;
    }
    if keys
        .iter()
        .any(|k| !matches!(k, None | Some(Value::Null | Value::String(_))))
    {
        return false;
    }
    let seen: BTreeSet<&str> = values.iter().copied().filter(|v| !v.is_empty()).collect();
    if seen.is_empty() || seen.len() > FILTER_MOST {
        return false;
    }
    if seen
        .iter()
        .any(|v| v.chars().count() > FILTER_LONGEST || !v.chars().any(char::is_alphabetic))
    {
        return false;
    }
    let words = values.iter().filter(|v| !v.is_empty()).count();
    kind == "status" || seen.len() < words
}

/// A value in a column filter's list: what it is, how it's said (with how many rows have it), whether it's ticked,
/// and whether it's dim (no row the other filters keep has it).
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub value: String,
    pub label: String,
    pub on: bool,
    pub dim: bool,
}

/// A table's objects as the host gave them, and how they're shown: sorted by a column, narrowed by the filter box and
/// the column filters (remembered by the page's kind in the settings: {kind: {column title: [values hidden]}}).
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    /// The column sorted by, and whether it's reversed; none: as the host listed them.
    pub sort: Option<(usize, bool)>,
    pub query: String,
    /// What the page is known by, for its column filters (a kind's resource, a Docker page's key).
    pub kind: String,
    pub hidden: BTreeMap<String, BTreeSet<String>>,
    /// The row picked, by what it's known by (uid, id): shown beside the table.
    pub selected: Option<String>,
    note: Option<(String, Instant)>,
}

impl Table {
    /// A page's table, its column filters as the settings keep them under setting.
    pub fn new(
        kind: &str,
        columns: Vec<Column>,
        settings: &Map<String, Value>,
        setting: &str,
    ) -> Self {
        let hidden = settings
            .get(setting)
            .and_then(|s| s.get(kind))
            .and_then(Value::as_object)
            .map(|saved| {
                saved
                    .iter()
                    .filter_map(|(title, values)| {
                        let set: BTreeSet<String> = values
                            .as_array()?
                            .iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect();
                        (!set.is_empty()).then(|| (title.clone(), set))
                    })
                    .collect()
            })
            .unwrap_or_default();
        // (sorted by its name, A first, as a page is first shown: ResourceView.show_table's sort_by_column)
        let sort = (!columns.is_empty()).then(|| {
            (
                columns
                    .iter()
                    .position(|c| c.kind.as_deref() == Some("name"))
                    .unwrap_or(0),
                false,
            )
        });
        Self {
            columns,
            kind: kind.to_owned(),
            hidden,
            sort,
            ..Self::default()
        }
    }

    /// The rows read again; the sort, the filters and the row picked stay.
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows = rows;
    }

    /// A column heading clicked: sorted by it, again to reverse (Gtk.ColumnView's).
    pub fn sort_by(&mut self, column: usize) {
        self.sort = match self.sort {
            Some((c, false)) if c == column => Some((c, true)),
            _ => Some((column, false)),
        };
    }

    fn query_keeps(&self, row: &Row) -> bool {
        let q = self.query.trim().to_lowercase();
        q.is_empty() || row.cells.iter().any(|c| c.to_lowercase().contains(&q))
    }

    /// Whether the column filters keep a row (but skip's).
    pub fn filters_keep(&self, row: &Row, skip: Option<usize>) -> bool {
        self.columns.iter().enumerate().all(|(i, column)| {
            Some(i) == skip
                || !self
                    .hidden
                    .get(&column.title)
                    .is_some_and(|gone| gone.contains(row.filter_value(i)))
        })
    }

    /// The rows shown, in order, by index into rows: those the filter box, the column filters and others keep (the
    /// Kubernetes view's namespaces), sorted.
    pub fn shown(&self, others: impl Fn(&Row) -> bool) -> Vec<usize> {
        let mut out: Vec<usize> = (0..self.rows.len())
            .filter(|&i| {
                let row = &self.rows[i];
                others(row) && self.query_keeps(row) && self.filters_keep(row, None)
            })
            .collect();
        if let Some((c, reversed)) = self.sort {
            out.sort_by(|&a, &b| {
                let o = order(self.rows[a].keys.get(c), self.rows[b].keys.get(c));
                if reversed { o.reverse() } else { o }
            });
        }
        out
    }

    /// Whether column i shows its funnel: it offers a filter as the rows are now, or it's filtering.
    pub fn filterable(&self, i: usize) -> bool {
        let Some(column) = self.columns.get(i) else {
            return false;
        };
        let filtered = self
            .hidden
            .get(&column.title)
            .is_some_and(|g| !g.is_empty());
        if filtered {
            return true;
        }
        if FILTER_NEVER.contains(&column.kind()) {
            return false;
        }
        let (mut values, mut keys, mut seen) = (vec![], vec![], BTreeSet::new());
        for row in &self.rows {
            let v = row.filter_value(i);
            values.push(v);
            keys.push(row.keys.get(i));
            seen.insert(v);
            if seen.len() > FILTER_MOST + 1 {
                break;
            }
        }
        filterable(column.kind(), &values, &keys, false)
    }

    /// Whether column i hides any value.
    pub fn filtering(&self, i: usize) -> bool {
        self.columns
            .get(i)
            .is_some_and(|c| self.hidden.get(&c.title).is_some_and(|g| !g.is_empty()))
    }

    /// Column i's funnel's list: its values in the rows the other filters keep, and any it hides, with their counts,
    /// sorted by name (empty last).
    pub fn choices(&self, i: usize, others: impl Fn(&Row) -> bool) -> Vec<Choice> {
        let Some(column) = self.columns.get(i) else {
            return vec![];
        };
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for row in &self.rows {
            if others(row) && self.query_keeps(row) && self.filters_keep(row, Some(i)) {
                *counts.entry(row.filter_value(i).to_owned()).or_default() += 1;
            }
        }
        let gone = self.hidden.get(&column.title).cloned().unwrap_or_default();
        let mut values: Vec<String> = counts.keys().cloned().chain(gone.iter().cloned()).collect();
        values.sort_by_key(|v| (v.is_empty(), v.to_lowercase()));
        values.dedup();
        values
            .into_iter()
            .map(|value| {
                let n = counts.get(&value).copied().unwrap_or(0);
                let shown = if value.is_empty() {
                    say("kube.no_value", &[])
                } else {
                    value.clone()
                };
                Choice {
                    label: say(
                        "kube.value_count",
                        &[("value", shown.into()), ("n", n.into())],
                    ),
                    on: !gone.contains(&value),
                    dim: n == 0,
                    value,
                }
            })
            .collect()
    }

    /// A value ticked or unticked in column i's list (None: All, every value ticked or none). Returns the settings
    /// change that keeps it ({setting: {kind: {title: [hidden]}}}, the other kinds' as they were).
    pub fn pick(
        &mut self,
        i: usize,
        value: Option<&str>,
        on: bool,
        settings: &Map<String, Value>,
        setting: &str,
    ) -> Map<String, Value> {
        if let Some(column) = self.columns.get(i) {
            let title = column.title.clone();
            match value {
                None if on => {
                    self.hidden.remove(&title);
                }
                None => {
                    let all = self
                        .choices(i, |_| true)
                        .into_iter()
                        .map(|c| c.value)
                        .collect();
                    self.hidden.insert(title, all);
                }
                Some(value) => {
                    let gone = self.hidden.entry(title.clone()).or_default();
                    if on {
                        gone.remove(value);
                    } else {
                        gone.insert(value.to_owned());
                    }
                    if gone.is_empty() {
                        self.hidden.remove(&title);
                    }
                }
            }
        }
        self.saved(settings, setting)
    }

    /// A value clicked in column i's list, as the Git branch list picks (BaudeInternal#598): a click shows only its
    /// rows (again, on the only one picked: every row); add (Shift or Ctrl/⌘ held) adds it to those picked or takes
    /// it out. None picked is every row. Returns the settings change that keeps it.
    pub fn pick_one(
        &mut self,
        i: usize,
        value: &str,
        add: bool,
        settings: &Map<String, Value>,
        setting: &str,
    ) -> Map<String, Value> {
        let choices = self.choices(i, |_| true);
        let filtering = self.filtering(i);
        let mut picked: BTreeSet<String> = choices
            .iter()
            .filter(|c| filtering && c.on)
            .map(|c| c.value.clone())
            .collect();
        if add {
            if !picked.remove(value) {
                picked.insert(value.to_owned());
            }
        } else if picked.len() == 1 && picked.contains(value) {
            picked.clear();
        } else {
            picked = BTreeSet::from([value.to_owned()]);
        }
        if let Some(column) = self.columns.get(i) {
            let gone: BTreeSet<String> = choices
                .into_iter()
                .map(|c| c.value)
                .filter(|v| !picked.is_empty() && !picked.contains(v))
                .collect();
            if gone.is_empty() {
                self.hidden.remove(&column.title);
            } else {
                self.hidden.insert(column.title.clone(), gone);
            }
        }
        self.saved(settings, setting)
    }

    /// The settings change that keeps the column filters.
    fn saved(&self, settings: &Map<String, Value>, setting: &str) -> Map<String, Value> {
        let mut saved = settings
            .get(setting)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if self.hidden.is_empty() {
            saved.remove(&self.kind);
        } else {
            saved.insert(self.kind.clone(), json!(self.hidden));
        }
        Map::from_iter([(setting.to_owned(), Value::Object(saved))])
    }

    /// Say text first in the status line for a while, through the refreshes meanwhile (what a delete did).
    pub fn set_note(&mut self, text: String) {
        self.note = Some((text, Instant::now() + Duration::from_secs(30)));
    }

    /// The note, while it's fresh.
    pub fn noted(&self) -> Option<&str> {
        self.note
            .as_ref()
            .filter(|(_, until)| *until > Instant::now())
            .map(|(text, _)| text.as_str())
    }

    /// The status line (update_status): the fresh note, how many of what are shown (worded by counted: the
    /// Kubernetes view's "in" its namespaces), and the metrics note.
    pub fn status(
        &self,
        shown: usize,
        total: usize,
        what: &str,
        counted: impl Fn(String) -> String,
        metrics: &str,
    ) -> String {
        let count = if shown != total {
            say(
                "kube.count_of",
                &[
                    ("n", shown.into()),
                    ("what", what.into()),
                    ("total", total.into()),
                ],
            )
        } else {
            say("kube.count", &[("n", shown.into()), ("what", what.into())])
        };
        [
            self.noted().unwrap_or_default().to_owned(),
            counted(count),
            metrics.to_owned(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[&str], keys: Value) -> Row {
        Row::from_wire(json!({"cells": cells, "keys": keys}))
    }

    #[test]
    fn numbers_sort_before_text_and_nothing_last() {
        let mut keys = [
            json!("b"),
            json!(""),
            json!(3),
            json!([1, 2]),
            json!("a"),
            Value::Null,
            json!(2),
        ];
        keys.sort_by(|a, b| order(Some(a), Some(b)));
        assert_eq!(
            keys[..5],
            [json!([1, 2]), json!(2), json!(3), json!("a"), json!("b")]
        );
    }

    #[test]
    fn a_status_column_of_words_is_filtered_and_remembered() {
        let mut t = Table::new(
            "pods",
            vec![
                Column {
                    title: "Name".into(),
                    kind: Some("name".into()),
                },
                Column {
                    title: "Status".into(),
                    kind: Some("status".into()),
                },
            ],
            &Map::new(),
            "kube_hidden",
        );
        t.set_rows(vec![
            row(&["a", "Running"], json!(["a", "Running"])),
            row(&["b", "Pending"], json!(["b", "Pending"])),
            row(&["c", "Running"], json!(["c", "Running"])),
        ]);
        assert!(!t.filterable(0));
        assert!(t.filterable(1));
        let change = t.pick(1, Some("Running"), false, &Map::new(), "kube_hidden");
        assert_eq!(
            change["kube_hidden"],
            json!({"pods": {"Status": ["Running"]}})
        );
        assert_eq!(t.shown(|_| true), vec![1]);
        let choices = t.choices(1, |_| true);
        assert_eq!(
            choices
                .iter()
                .map(|c| (c.value.as_str(), c.on))
                .collect::<Vec<_>>(),
            [("Pending", true), ("Running", false)]
        );
        let again = Table::new("pods", t.columns.clone(), &change, "kube_hidden");
        assert_eq!(again.hidden, t.hidden);
        assert_eq!(t.sort, Some((0, false))); // (by name, A first, from the start)
        t.sort_by(0);
        t.pick(1, None, true, &Map::new(), "kube_hidden");
        assert_eq!(t.shown(|_| true), vec![2, 1, 0]);
    }

    #[test]
    fn ids_and_numbers_offer_no_filter() {
        assert!(!filterable("", &["x1", "x2"], &[None, None], false));
        assert!(!filterable("", &["3", "3"], &[None, None], false));
        assert!(filterable(
            "",
            &["tcp", "tcp", "udp"],
            &[None, None, None],
            false
        ));
        assert!(!filterable(
            "",
            &["tcp", "tcp"],
            &[Some(&json!(1)), None],
            false
        ));
    }
}

/// What a piece of an object's inspect (JSON or YAML) is, for colouring it as the Python app's source view does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    Key,
    Str,
    Num,
    /// true, false, null.
    Lit,
    Plain,
}

/// A line of an inspect split into its pieces: a key (a JSON string before ':', or a YAML key), strings, numbers and
/// true/false/null; the rest plain.
pub fn inspect_spans(line: &str) -> Vec<(Tok, String)> {
    let mut out: Vec<(Tok, String)> = Vec::new();
    let push = |out: &mut Vec<(Tok, String)>, tok: Tok, text: &str| match out.last_mut() {
        Some((t, s)) if *t == tok => s.push_str(text),
        _ if !text.is_empty() => out.push((tok, text.to_owned())),
        _ => {}
    };
    let trimmed = line.trim_start();
    let yaml_key = !trimmed.starts_with('"')
        && !trimmed.starts_with('{')
        && !trimmed.starts_with('[')
        && trimmed
            .trim_start_matches("- ")
            .split_once(": ")
            .or_else(|| {
                trimmed
                    .trim_start_matches("- ")
                    .strip_suffix(':')
                    .map(|k| (k, ""))
            })
            .is_some_and(|(k, _)| !k.is_empty() && !k.contains(' ') && !k.contains('"'));
    let mut rest = line;
    if yaml_key {
        let lead = line.len() - trimmed.len() + if trimmed.starts_with("- ") { 2 } else { 0 };
        let colon = line[lead..].find(':').map_or(line.len(), |c| lead + c);
        push(&mut out, Tok::Plain, &line[..lead]);
        push(&mut out, Tok::Key, &line[lead..colon]);
        rest = &line[colon..];
    }
    let chars: Vec<(usize, char)> = rest.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (at, c) = chars[i];
        if c == '"' || (yaml_key && c == '\'') {
            let mut j = i + 1;
            while j < chars.len() && chars[j].1 != c {
                j += if chars[j].1 == '\\' { 2 } else { 1 };
            }
            let end = chars.get(j + 1).map_or(rest.len(), |&(e, _)| e);
            let after = rest[end..].trim_start();
            push(
                &mut out,
                if !yaml_key && after.starts_with(':') {
                    Tok::Key
                } else {
                    Tok::Str
                },
                &rest[at..end],
            );
            i = j + 1;
        } else if c.is_ascii_digit()
            || (c == '-' && chars.get(i + 1).is_some_and(|&(_, d)| d.is_ascii_digit()))
        {
            let mut j = i + 1;
            while j < chars.len()
                && (chars[j].1.is_ascii_alphanumeric() || matches!(chars[j].1, '.' | '-' | '+'))
            {
                j += 1;
            }
            let end = chars.get(j).map_or(rest.len(), |&(e, _)| e);
            let word = &rest[at..end];
            push(
                &mut out,
                if word.parse::<f64>().is_ok() {
                    Tok::Num
                } else {
                    Tok::Plain
                },
                word,
            );
            i = j;
        } else if c.is_ascii_alphabetic() {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].1.is_ascii_alphanumeric() || chars[j].1 == '_') {
                j += 1;
            }
            let end = chars.get(j).map_or(rest.len(), |&(e, _)| e);
            let word = &rest[at..end];
            push(
                &mut out,
                if matches!(word, "true" | "false" | "null") {
                    Tok::Lit
                } else {
                    Tok::Plain
                },
                word,
            );
            i = j;
        } else {
            let end = chars.get(i + 1).map_or(rest.len(), |&(e, _)| e);
            push(&mut out, Tok::Plain, &rest[at..end]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod inspect_tests {
    use super::*;

    #[test]
    fn json_and_yaml_lines_split() {
        use Tok::*;
        assert_eq!(
            inspect_spans(r#"    "Running": true, "ExitCode": 0,"#),
            vec![
                (Plain, "    ".into()),
                (Key, r#""Running""#.into()),
                (Plain, ": ".into()),
                (Lit, "true".into()),
                (Plain, ", ".into()),
                (Key, r#""ExitCode""#.into()),
                (Plain, ": ".into()),
                (Num, "0".into()),
                (Plain, ",".into())
            ]
        );
        assert_eq!(
            inspect_spans(r#"  "PORT=80","#),
            vec![
                (Plain, "  ".into()),
                (Str, r#""PORT=80""#.into()),
                (Plain, ",".into())
            ]
        );
        assert_eq!(
            inspect_spans("  restartCount: 7"),
            vec![
                (Plain, "  ".into()),
                (Key, "restartCount".into()),
                (Plain, ": ".into()),
                (Num, "7".into())
            ]
        );
        assert_eq!(
            inspect_spans("- name: api"),
            vec![
                (Plain, "- ".into()),
                (Key, "name".into()),
                (Plain, ": api".into())
            ]
        );
    }
}
