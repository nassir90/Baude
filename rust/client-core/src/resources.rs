//! What ☰ → Docker and ☰ → Kubernetes are both made of, with no toolkit (ColumnFilters): a
//! page's rows, sorted by any column (numbers before text, nothing last), the filter box and the column filters that
//! hide rows, the status line's count; and Docker's asks of its host (the docker and docker_follow ops).

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};



use crate::{
    copy::say,
    wire::types::{
        Docker, DockerColumn, DockerFollow, DockerFollowOp, DockerFollowWhat, DockerFormat, DockerOp, DockerRow,
        DockerRowKeysItem, DockerWhat,
    },
};

/// What a cell sorts by: a number (or several, compared in turn), text, or nothing (last).
#[derive(Clone, Debug, PartialEq)]
pub enum SortKey {
    Number(f64),
    Numbers(Vec<f64>),
    Text(String),
    Nothing,
}

impl SortKey {
    fn docker(key: &Option<DockerRowKeysItem>) -> Self {
        match key {
            Some(DockerRowKeysItem::Number(n)) => n.as_f64().map_or(Self::Nothing, Self::Number),
            Some(DockerRowKeysItem::String(s)) => Self::text(s),
            None => Self::Nothing,
        }
    }

    /// Text, or nothing when it's empty.
    pub fn text(text: &str) -> Self {
        if text.is_empty() { Self::Nothing } else { Self::Text(text.to_owned()) }
    }

    fn rank(&self) -> u8 {
        match self {
            Self::Number(_) | Self::Numbers(_) => 0,
            Self::Text(_) => 1,
            Self::Nothing => 2,
        }
    }

    fn is_text(&self) -> bool {
        matches!(self, Self::Text(_) | Self::Nothing)
    }
}

/// Two sort keys compared (kube_order): numbers (and lists of them) before text, nothing last.
pub fn order(a: &SortKey, b: &SortKey) -> Ordering {
    let by_rank = a.rank().cmp(&b.rank());
    if by_rank != Ordering::Equal {
        return by_rank;
    }
    let first = |k: &SortKey| match k {
        SortKey::Number(n) => vec![*n],
        SortKey::Numbers(v) => v.clone(),
        _ => Vec::new(),
    };
    match (a, b) {
        (SortKey::Text(x), SortKey::Text(y)) => x.cmp(y),
        (SortKey::Nothing, SortKey::Nothing) => Ordering::Equal,
        _ => first(a).partial_cmp(&first(b)).unwrap_or(Ordering::Equal),
    }
}

/// A column: its title and kind (name, status, age, namespace…, or none).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub title: String,
    pub kind: Option<String>,
}

impl From<&DockerColumn> for Column {
    fn from(c: &DockerColumn) -> Self {
        Self { title: c.title.clone(), kind: c.kind.clone().flatten() }
    }
}

/// A row of a page: which object it is, each column's text, what each sorts by, its tones, tooltips and the words its
/// column filters go by, and when it was read (an age's time is now less its key).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub cells: Vec<String>,
    pub keys: Vec<SortKey>,
    pub tones: Vec<String>,
    pub tips: Vec<String>,
    pub filters: Vec<String>,
    pub now: f64,
}

impl Row {
    pub fn text(&self, i: usize) -> &str {
        self.cells.get(i).map_or("", String::as_str)
    }

    pub fn key(&self, i: usize) -> &SortKey {
        self.keys.get(i).unwrap_or(&SortKey::Nothing)
    }

    /// The cell's tone (ok, warn, bad), if it has one.
    pub fn tone(&self, i: usize) -> Option<&str> {
        self.tones.get(i).map(String::as_str).filter(|t| !t.is_empty())
    }

    /// What column i's filter goes by (kube_filter_value): the row's own word where it gives one (a container's
    /// Status: Running or Exited, where its text says for how long), else the cell's text.
    pub fn filter_value(&self, i: usize) -> &str {
        self.filters.get(i).map(String::as_str).filter(|v| !v.is_empty()).unwrap_or_else(|| self.text(i))
    }

    /// The cell's tooltip: the row's own for it, else its text when it's long enough to be cut short.
    pub fn tip(&self, i: usize, kind: Option<&str>) -> Option<String> {
        if let Some(tip) = self.tips.get(i).filter(|t| !t.is_empty()) {
            return Some(tip.clone());
        }
        let text = self.text(i);
        (text.chars().count() > if kind == Some("name") { 30 } else { 40 }).then(|| text.to_owned())
    }

    /// Whether the filter box's text (lowercase, trimmed) is in any of its cells.
    pub fn shows(&self, query: &str) -> bool {
        query.is_empty() || self.cells.iter().any(|c| c.to_lowercase().contains(query))
    }
}

impl Row {
    pub fn docker(row: &DockerRow, now: f64) -> Self {
        Self {
            id: row.id.clone(),
            name: row.name.clone(),
            cells: row.cells.clone().unwrap_or_default(),
            keys: row.keys.iter().flatten().map(SortKey::docker).collect(),
            tones: row.tones.clone().unwrap_or_default(),
            tips: row.tips.clone().unwrap_or_default(),
            filters: row.filters.clone().unwrap_or_default(),
            now,
        }
    }
}

/// A column offering a filter: words (not numbers, sizes or times), at most this many of them, each at most this long.
pub const FILTER_MOST: usize = 30;
pub const FILTER_LONGEST: usize = 40;
/// The kinds of column never offered one.
pub const FILTER_NEVER: [&str; 3] = ["name", "age", "containers"];

/// Whether a column offers a filter (kube_filterable): one filtering keeps it; else it isn't a name, age or containers
/// column, sorts by its text, its values each have a letter and are a few words at most, FILTER_MOST of them or fewer,
/// and some value is had by more than one row (but for a status column).
pub fn filterable(kind: Option<&str>, values: &[&str], keys: &[&SortKey], filtering: bool) -> bool {
    if filtering {
        return true;
    }
    if kind.is_some_and(|k| FILTER_NEVER.contains(&k)) || values.is_empty() {
        return false;
    }
    if keys.iter().any(|k| !k.is_text()) {
        return false;
    }
    let words: Vec<&str> = values.iter().copied().filter(|v| !v.is_empty()).collect();
    let seen: BTreeSet<&str> = words.iter().copied().collect();
    if seen.is_empty() || seen.len() > FILTER_MOST {
        return false;
    }
    if seen.iter().any(|v| v.chars().count() > FILTER_LONGEST || !v.chars().any(char::is_alphabetic)) {
        return false;
    }
    kind == Some("status") || seen.len() < words.len()
}

/// A table's column filters (ColumnFilters), as a filter list picks: by column title, the values shown (none picked:
/// all). Kept by page in the settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filters {
    pub columns: Vec<Column>,
    pub picked: BTreeMap<String, BTreeSet<String>>,
}

impl Filters {
    pub fn new(columns: Vec<Column>, saved: Option<&BTreeMap<String, Vec<String>>>) -> Self {
        let picked = saved
            .into_iter()
            .flatten()
            .filter(|(_, v)| !v.is_empty())
            .map(|(t, v)| (t.clone(), v.iter().cloned().collect()))
            .collect();
        Self { columns, picked }
    }

    /// Whether column i filters.
    pub fn filtering(&self, i: usize) -> bool {
        self.columns.get(i).is_some_and(|c| self.picked.get(&c.title).is_some_and(|p| !p.is_empty()))
    }

    /// Whether the column filters (but skip's) keep a row.
    pub fn keeps(&self, row: &Row, skip: Option<usize>) -> bool {
        self.columns.iter().enumerate().all(|(i, c)| {
            Some(i) == skip || self.picked.get(&c.title).is_none_or(|p| p.is_empty() || p.contains(row.filter_value(i)))
        })
    }

    /// Whether column i offers a filter, as the rows are now.
    pub fn offers(&self, i: usize, rows: &[&Row]) -> bool {
        let Some(column) = self.columns.get(i) else { return false };
        let mut values = Vec::new();
        let mut keys = Vec::new();
        let mut seen = BTreeSet::new();
        for row in rows {
            let v = row.filter_value(i);
            values.push(v);
            keys.push(row.key(i));
            seen.insert(v);
            // (one more for the empty value)
            if seen.len() > FILTER_MOST + 1 {
                break;
            }
        }
        filterable(column.kind.as_deref(), &values, &keys, self.filtering(i))
    }

    /// Column i's values in the rows the filter box and the other columns' filters keep, with how many have each,
    /// and any picked that none has now: the list a click picks from.
    pub fn values(&self, i: usize, rows: &[&Row], query: &str) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for row in rows.iter().filter(|r| r.shows(query) && self.keeps(r, Some(i))) {
            *counts.entry(row.filter_value(i).to_owned()).or_default() += 1;
        }
        if let Some(picked) = self.columns.get(i).and_then(|c| self.picked.get(&c.title)) {
            for v in picked {
                counts.entry(v.clone()).or_default();
            }
        }
        let mut all: Vec<(String, usize)> = counts.into_iter().collect();
        all.sort_by_key(|(v, _)| (v.is_empty(), v.to_lowercase()));
        all
    }

    /// A value clicked in column i's list (additive: Shift, Ctrl or ⌘ held), as a filter list picks.
    pub fn pick(&mut self, i: usize, value: &str, additive: bool) {
        let Some(title) = self.columns.get(i).map(|c| c.title.clone()) else { return };
        let picks = self.picked.entry(title.clone()).or_default();
        crate::desktop::pick_filter(picks, value, additive);
        if picks.is_empty() {
            self.picked.remove(&title);
        }
    }

    /// As the settings keep them.
    pub fn saved(&self) -> BTreeMap<String, Vec<String>> {
        self.picked.iter().map(|(t, v)| (t.clone(), v.iter().cloned().collect())).collect()
    }
}

/// A value's line in a column's list: the value (or "(none)") and how many rows have it.
pub fn value_label(value: &str, n: usize) -> String {
    let value = if value.is_empty() { say("kube.no_value", &[]) } else { value.to_owned() };
    say("kube.value_count", &[("value", value.into()), ("n", (n as i64).into())])
}

/// The status line: a note while it's fresh, then how many rows are shown (of how many), then anything else.
pub fn status(note: Option<&str>, shown: usize, total: usize, what: &str, extra: &str) -> String {
    let count = if shown == total {
        say("kube.count", &[("n", (shown as i64).into()), ("what", what.into())])
    } else {
        say("kube.count_of", &[("n", (shown as i64).into()), ("what", what.into()), ("total", (total as i64).into())])
    };
    [note.unwrap_or(""), &count, extra].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// A column's widest a cell's text is, in characters (CHARS): a name's, another's.
pub fn widest(kind: Option<&str>, docker: bool) -> i32 {
    match (kind == Some("name"), docker) {
        (true, true) => 60,
        (false, true) => 40,
        (true, false) => 80,
        (false, false) => 48,
    }
}

// ---- Docker

/// What can be done to a Docker object from its ⋮ (as its row says it can).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockerAct {
    Start,
    Stop,
    Restart,
    Remove,
}

impl DockerAct {
    pub fn of(word: &str) -> Option<Self> {
        Some(match word {
            "start" => Self::Start,
            "stop" => Self::Stop,
            "restart" => Self::Restart,
            "remove" => Self::Remove,
            _ => return None,
        })
    }

    /// Its ⋮ item's label.
    pub fn label(self) -> String {
        say(
            match self {
                Self::Start => "new_session.start",
                Self::Stop => "common.stop",
                Self::Restart => "shared_settings.restart",
                Self::Remove => "common.remove",
            },
            &[],
        )
    }

    /// The status line while it's being done.
    pub fn doing(self, name: &str) -> String {
        say(
            match self {
                Self::Start => "docker.starting",
                Self::Stop => "docker.stopping",
                Self::Restart => "docker.restarting",
                Self::Remove => "docker.removing",
            },
            &[("name", name.into())],
        )
    }

    fn what(self) -> DockerWhat {
        match self {
            Self::Start => DockerWhat::Start,
            Self::Stop => DockerWhat::Stop,
            Self::Restart => DockerWhat::Restart,
            Self::Remove => DockerWhat::Remove,
        }
    }
}

/// Removing it, asked first: the heading (what it is, its name) and the body (the context, what goes with it).
pub fn docker_remove_ask(page: &str, name: &str, context: &str, running: bool) -> (String, String) {
    let heading = match page {
        "images" => "docker.remove_image_heading",
        "volumes" => "docker.remove_volume_heading",
        "networks" => "docker.remove_network_heading",
        "compose" => "docker.remove_compose_heading",
        _ => "docker.remove_container_heading",
    };
    let body = match page {
        "images" => "docker.remove_image_body",
        "volumes" => "docker.remove_volume_body",
        "networks" => "docker.remove_network_body",
        "compose" => "docker.remove_compose_body",
        _ if running => "docker.remove_running_body",
        _ => "docker.remove_container_body",
    };
    (
        say(heading, &[("name", name.into())]),
        format!("{}\n\n{}", say("docker.on_context", &[("context", context.into())]), say(body, &[])),
    )
}

fn docker(what: DockerWhat) -> Docker {
    Docker {
        op: DockerOp::Value,
        req: None,
        trace: None,
        what: Some(what),
        context: None,
        page: None,
        id: None,
        format: None,
        tail: None,
        command: None,
        timeout: None,
    }
}

/// The host's Docker contexts and the sidebar's categories.
pub fn docker_contexts() -> Docker {
    docker(DockerWhat::Contexts)
}

/// A page's objects on a context.
pub fn docker_list(context: &str, page: &str) -> Docker {
    Docker { context: Some(context.into()), page: Some(page.into()), ..docker(DockerWhat::List) }
}

/// An object inspected, as JSON or YAML.
pub fn docker_inspect(context: &str, page: &str, id: &str, yaml: bool) -> Docker {
    Docker {
        context: Some(context.into()),
        page: Some(page.into()),
        id: Some(id.into()),
        format: Some(if yaml { DockerFormat::Yaml } else { DockerFormat::Json }),
        ..docker(DockerWhat::Inspect)
    }
}

/// An object started, stopped, restarted or removed.
pub fn docker_act(context: &str, page: &str, id: &str, act: DockerAct) -> Docker {
    Docker { context: Some(context.into()), page: Some(page.into()), id: Some(id.into()), ..docker(act.what()) }
}

/// A container's or Compose project's log, followed.
pub fn docker_follow(context: &str, page: &str, id: &str) -> DockerFollow {
    DockerFollow {
        op: DockerFollowOp::Value,
        req: None,
        trace: None,
        what: Some(DockerFollowWhat::Logs),
        context: Some(context.into()),
        page: Some(page.into()),
        id: Some(id.into()),
    }
}

/// How a followed log ended, for its tab's state: docker's error, its exit code, or that it ended.
pub fn docker_log_ended(code: i64, said: &str) -> String {
    if code != 0 && !said.is_empty() {
        say("docker.error", &[("error", said.into())])
    } else if code != 0 {
        say("docker.exited", &[("code", code.into())])
    } else {
        say("multiplex.ended", &[])
    }
}

/// The context shown on opening: the one asked for, else the one shown last, else docker's current one, else the first.
pub fn docker_pick_context(names: &[String], asked: Option<&str>, last: Option<&str>, current: Option<&str>) -> Option<String> {
    [asked, last, current]
        .into_iter()
        .flatten()
        .find(|n| names.iter().any(|m| m == n))
        .map(str::to_owned)
        .or_else(|| names.first().cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[&str]) -> Row {
        Row {
            cells: cells.iter().map(|c| (*c).to_owned()).collect(),
            keys: cells.iter().map(|c| SortKey::Text((*c).to_owned())).collect(),
            ..Row::default()
        }
    }

    #[test]
    fn numbers_sort_before_text_and_nothing_last() {
        let mut keys = vec![SortKey::Nothing, SortKey::Text("b".into()), SortKey::Number(3.), SortKey::Number(1.)];
        keys.sort_by(order);
        assert_eq!(keys, [SortKey::Number(1.), SortKey::Number(3.), SortKey::Text("b".into()), SortKey::Nothing]);
    }

    #[test]
    fn a_docker_rows_keys_are_read_as_its_host_sends_them() {
        let row: DockerRow = serde_json::from_str(r#"{"id": "i", "name": "n", "keys": ["web", 1.5, null, "", 7]}"#).unwrap();
        let keys = Row::docker(&row, 0.).keys;
        assert_eq!(keys, [SortKey::Text("web".into()), SortKey::Number(1.5), SortKey::Nothing, SortKey::Nothing, SortKey::Number(7.)]);
    }

    #[test]
    fn a_column_of_repeated_words_offers_a_filter_names_and_ids_dont() {
        let rows = [row(&["a", "Running", "x1"]), row(&["b", "Running", "x2"]), row(&["c", "Exited", "x3"])];
        let refs: Vec<&Row> = rows.iter().collect();
        let f = Filters::new(
            vec![
                Column { title: "Name".into(), kind: Some("name".into()) },
                Column { title: "State".into(), kind: None },
                Column { title: "Id".into(), kind: None },
            ],
            None,
        );
        assert!(!f.offers(0, &refs), "a name column");
        assert!(f.offers(1, &refs), "repeated words");
        assert!(!f.offers(2, &refs), "a value a row");
    }

    #[test]
    fn picking_a_value_shows_only_its_rows_and_none_picked_shows_all() {
        let rows = [row(&["a", "Running"]), row(&["b", "Exited"])];
        let mut f = Filters::new(vec![Column::default(), Column { title: "State".into(), kind: None }], None);
        f.pick(1, "Running", false);
        assert!(f.keeps(&rows[0], None) && !f.keeps(&rows[1], None));
        f.pick(1, "Exited", true);
        assert!(f.keeps(&rows[1], None));
        let refs: Vec<&Row> = rows.iter().collect();
        assert_eq!(f.values(1, &refs, ""), [("Exited".to_owned(), 1), ("Running".to_owned(), 1)]);
        f.pick(1, "Exited", false);
        f.pick(1, "Exited", false);
        assert!(f.picked.is_empty() && f.keeps(&rows[0], None) && f.keeps(&rows[1], None));
    }

    #[test]
    fn the_context_shown_is_the_asked_then_the_last_then_dockers_current() {
        let names = vec!["default".to_owned(), "colima".to_owned()];
        assert_eq!(docker_pick_context(&names, Some("colima"), None, None).as_deref(), Some("colima"));
        assert_eq!(docker_pick_context(&names, Some("gone"), Some("default"), Some("colima")).as_deref(), Some("default"));
        assert_eq!(docker_pick_context(&names, None, None, Some("colima")).as_deref(), Some("colima"));
        assert_eq!(docker_pick_context(&names, None, None, None).as_deref(), Some("default"));
    }

    #[test]
    fn status_and_saved_resource_filters_survive_reordering() {
        let state = Column { title: "State".into(), kind: None };
        let mut f = Filters::new(vec![Column::default(), state.clone()], None);
        f.pick(1, "Running", false);
        let reopened = Filters::new(vec![state, Column::default()], Some(&f.saved()));
        assert!(reopened.keeps(&row(&["Running", "one"]), None));
        assert!(!reopened.keeps(&row(&["Exited", "two"]), None));
        let count = status(None, 3, 3, "pods", "");
        assert_eq!(status(None, 3, 3, "pods", "No metrics"), format!("{count} · No metrics"));
    }

    #[test]
    fn docker_remove_names_the_target_and_warns_when_running() {
        let (title, body) = docker_remove_ask("containers", "web-1", "demo", true);
        assert!(title.contains("web-1") && body.contains("demo"));
        assert_ne!(body, docker_remove_ask("containers", "web-1", "demo", false).1);
        for page in ["images", "volumes", "networks", "compose"] {
            let (other, detail) = docker_remove_ask(page, "sample", "demo", false);
            assert!(other.contains("sample") && detail.contains("demo"));
        }
    }

}
