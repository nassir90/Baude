//! The list row the Subagents, Processes and Artifacts pages share (sidepanel's rows: as wide and tall as each other,
//! edge to edge), its status mark, and how a list's finished rows fold into Finished (sidepanel.Finished).

use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

/// A row's status mark (toolcards.StatusSlot, widgets._status_icon): a spinner while it runs, a green ✓ once done, a
/// grey ✕ for one interrupted, a red ✕ for one failed or killed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    Running,
    Done,
    Interrupted,
    Failed,
}

impl Mark {
    /// The mark for a task's status word ("running", "completed", "interrupted"; anything else went wrong).
    pub fn of(status: &str) -> Mark {
        match status {
            "running" => Mark::Running,
            "completed" => Mark::Done,
            "interrupted" => Mark::Interrupted,
            _ => Mark::Failed,
        }
    }

    /// Its icon, by freedesktop name (None: the spinner).
    pub fn icon(self) -> Option<&'static str> {
        match self {
            Mark::Running => None,
            Mark::Done => Some("object-select-symbolic"),
            Mark::Interrupted => Some("process-stop-symbolic"),
            Mark::Failed => Some("window-close-symbolic"),
        }
    }

    /// Its style class (success, error, dim-label), as widgets._status_icon gives it.
    pub fn css(self) -> &'static str {
        match self {
            Mark::Running => "",
            Mark::Done => "success",
            Mark::Interrupted => "dim-label",
            Mark::Failed => "error",
        }
    }
}

/// One row of a page's list.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Row {
    /// What it's known by on its page (a subagent's tool_use_id, a process's task_id).
    pub id: String,
    /// Its parent's id, for one started by another (a subagent's subagent), else None.
    pub parent: Option<String>,
    pub title: String,
    /// Its title is a command (no words of Claude's for it): drawn as code, highlighted.
    pub code: bool,
    /// Its one line: what it's doing while it runs; once ended, nothing, or failed / killed (row_line).
    pub line: String,
    pub mark: Mark,
    /// How far it's nested (0: started by the chat).
    pub depth: usize,
}

impl Row {
    pub fn finished(&self) -> bool {
        self.mark != Mark::Running
    }
}

/// A list's rows as the page shows them: those still running or finished lately (greyed), and under them, folded
/// into Finished, those finished FINISHED ago (a subagent with those it started, once they all have).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folded {
    pub live: Vec<Row>,
    pub done: Vec<Row>,
    /// When the next row's due to fold (for a timer), if one is.
    pub due: Option<Duration>,
}

/// How long a finished row stays in the list, greyed, before it folds into Finished (Finished.FINISHED_S).
pub const FINISHED: Duration = Duration::from_secs(300);

/// When each row was first seen finished: the clock Finished folds by. A row running again is taken off it.
#[derive(Clone, Debug, Default)]
pub struct Clock {
    pub at: HashMap<String, Instant>,
}

impl Clock {
    /// rows' finished ones put on the clock (now, the first time each's seen finished), running ones taken off.
    pub fn see(&mut self, rows: &[Row], now: Instant) {
        for row in rows {
            if row.finished() {
                self.at.entry(row.id.clone()).or_insert(now);
            } else {
                self.at.remove(&row.id);
            }
        }
    }

    /// id's clock set back by ago (the scenes' "finished long ago").
    pub fn age(&mut self, id: &str, ago: Duration) {
        if let Some(at) = self.at.get_mut(id) {
            *at = at.checked_sub(ago).unwrap_or(*at);
        }
    }
}

/// rows (in tree order: each parent followed by those it started) folded by clock at now: a top-level row with all
/// of its tree finished FINISHED ago moves into done, the tree with it, the latest to fold first.
pub fn fold(rows: Vec<Row>, clock: &Clock, now: Instant) -> Folded {
    // (each top-level row's tree: it and the rows under it, in order)
    let mut trees: Vec<Vec<Row>> = Vec::new();
    for row in rows {
        if row.depth == 0 || trees.is_empty() {
            trees.push(vec![row]);
        } else {
            trees.last_mut().unwrap().push(row);
        }
    }
    let mut folded = Folded::default();
    let mut moved: Vec<(Instant, Vec<Row>)> = Vec::new();
    for tree in trees {
        let ends: Option<Vec<Instant>> =
            tree.iter().map(|r| clock.at.get(&r.id).copied()).collect();
        match ends.and_then(|ends| ends.into_iter().max()) {
            Some(last) if now.saturating_duration_since(last) >= FINISHED => {
                moved.push((last + FINISHED, tree));
            }
            Some(last) => {
                let left = FINISHED - now.saturating_duration_since(last);
                folded.due = Some(folded.due.map_or(left, |due| due.min(left)));
                folded.live.extend(tree);
            }
            None => folded.live.extend(tree),
        }
    }
    moved.sort_by(|a, b| b.0.cmp(&a.0));
    folded.done = moved.into_iter().flat_map(|(_, tree)| tree).collect();
    folded
}

/// rows put in tree order: newest first at each level, each right after the one that started it (as the Python's
/// lists insert them: a new top-level row at the top, a started one just under its starter). rows come oldest first.
pub fn tree_order(rows: Vec<Row>) -> Vec<Row> {
    let ids: std::collections::HashSet<String> = rows.iter().map(|r| r.id.clone()).collect();
    let mut children: BTreeMap<Option<String>, Vec<Row>> = BTreeMap::new();
    for row in rows {
        let parent = row.parent.clone().filter(|p| ids.contains(p));
        children.entry(parent).or_default().push(row);
    }
    let mut out = Vec::new();
    fn walk(
        parent: Option<String>,
        depth: usize,
        children: &mut BTreeMap<Option<String>, Vec<Row>>,
        out: &mut Vec<Row>,
    ) {
        let Some(mut rows) = children.remove(&parent) else {
            return;
        };
        rows.reverse();
        for mut row in rows {
            row.depth = depth;
            let id = row.id.clone();
            out.push(row);
            walk(Some(id), depth + 1, children, out);
        }
    }
    walk(None, 0, &mut children, &mut out);
    out
}

/// Where a nested row's tree line runs (TreeList.tree_lines): for each parent, down from under it to its last child;
/// each child gets a corner across to it. For row i: Some(true) if a line passes it going on down (a later sibling or
/// that sibling's tree), at each depth under its own.
pub fn tree_lines(rows: &[Row]) -> Vec<Vec<bool>> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            (1..=row.depth)
                .map(|level| {
                    rows[i + 1..]
                        .iter()
                        .take_while(|r| r.depth >= level)
                        .any(|r| r.depth == level)
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, parent: Option<&str>, mark: Mark) -> Row {
        Row {
            id: id.into(),
            parent: parent.map(Into::into),
            title: id.into(),
            code: false,
            line: String::new(),
            mark,
            depth: 0,
        }
    }

    #[test]
    fn newest_first_children_under_parents() {
        let rows = tree_order(vec![
            row("a", None, Mark::Done),
            row("b", None, Mark::Running),
            row("a1", Some("a"), Mark::Done),
            row("a2", Some("a"), Mark::Done),
            row("a1x", Some("a1"), Mark::Done),
        ]);
        let ids: Vec<_> = rows.iter().map(|r| (r.id.as_str(), r.depth)).collect();
        assert_eq!(ids, [("b", 0), ("a", 0), ("a2", 1), ("a1", 1), ("a1x", 2)]);
        let lines = tree_lines(&rows);
        assert_eq!(lines[2], [true]);
        assert_eq!(lines[3], [false]);
    }

    #[test]
    fn trees_fold_once_all_have_finished_long_enough() {
        let now = Instant::now();
        let rows = tree_order(vec![
            row("a", None, Mark::Done),
            row("a1", Some("a"), Mark::Done),
            row("b", None, Mark::Done),
            row("c", None, Mark::Running),
        ]);
        let mut clock = Clock::default();
        clock.see(&rows, now);
        let folded = fold(rows.clone(), &clock, now);
        assert_eq!(folded.live.len(), 4);
        assert_eq!(folded.due, Some(FINISHED));
        clock.age("a", FINISHED + Duration::from_secs(1));
        assert_eq!(fold(rows.clone(), &clock, now).done.len(), 0);
        clock.age("a1", FINISHED + Duration::from_secs(1));
        let folded = fold(rows.clone(), &clock, now);
        assert_eq!(
            folded
                .done
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "a1"]
        );
        assert_eq!(folded.live.len(), 2);
        let mut running = rows;
        running.iter_mut().find(|r| r.id == "a1").unwrap().mark = Mark::Running;
        clock.see(&running, now);
        assert!(!clock.at.contains_key("a1"));
        assert_eq!(fold(running, &clock, now).done.len(), 0);
    }
}
