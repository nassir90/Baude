//! Screenshots' scenes (tests/rust_shots.py): what a frontend is asked to show once it's up, from BAUDE_SHOT_*
//! variables, the same in both frontends. A frontend opens the view, then drives it a step at a time as its host's
//! answers come in, and writes its ready file once the scene's all there.

use std::path::PathBuf;

use serde_json::Value;

use crate::{
    databases::Databases,
    resources::{Ask, ResourceView, Screen},
};

#[derive(Clone, Debug, Default)]
pub struct Shot {
    /// kube, docker or dbschema (☰'s action names).
    pub view: Option<String>,
    /// The page picked in the view's sidebar, by its key.
    pub page: Option<String>,
    /// The column sorted by, by its title; "-" first: most first.
    pub sort: Option<String>,
    /// The nth row shown, selected (its object beside the table).
    pub select: Option<usize>,
    /// namespaces (the Kubernetes view's picker), rowmenu (the first row's ⋮), delete (its Delete, asked), health,
    /// hostmenu, provider.
    pub popup: Option<String>,
    /// The Kubernetes view's namespaces shown.
    pub namespaces: Option<Vec<String>>,
    /// The Databases view's servers and schema, from a file ({servers, databases, schema}), not read from a host.
    pub schema: Option<PathBuf>,
    /// The Databases view's table selected, by name.
    pub table: Option<String>,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

impl Shot {
    pub fn from_env() -> Option<Self> {
        let shot = Self {
            view: var("BAUDE_SHOT_VIEW"),
            page: var("BAUDE_SHOT_PAGE"),
            sort: var("BAUDE_SHOT_SORT"),
            select: var("BAUDE_SHOT_SELECT").and_then(|v| v.parse().ok()),
            popup: var("BAUDE_SHOT_POPUP"),
            namespaces: var("BAUDE_SHOT_NAMESPACES")
                .map(|v| v.split(',').map(str::to_owned).collect()),
            schema: var("BAUDE_SHOT_SCHEMA").map(PathBuf::from),
            table: var("BAUDE_SHOT_TABLE"),
        };
        (shot.view.is_some() || shot.popup.is_some()).then_some(shot)
    }

    /// The next step on a Kubernetes or Docker view (its page, sort, selection), once what's asked before is in:
    /// a request to send, and whether the scene's there (all that's left is the popup).
    pub fn drive(&mut self, view: &mut dyn ResourceView, loading: bool) -> (Option<Ask>, bool) {
        if loading || !matches!(view.screen(), Screen::Table | Screen::Home) {
            return (None, false);
        }
        if let Some(page) = self.page.take() {
            if let Some(ask) = view.pick_page(&page) {
                return (Some(ask), false);
            }
        }
        if let Some(sort) = self.sort.take() {
            let (title, most) = sort
                .strip_prefix('-')
                .map_or((sort.as_str(), false), |t| (t, true));
            if let Some(i) = view.table().columns.iter().position(|c| c.title == title) {
                view.table_mut().sort = Some((i, most));
            }
        }
        if let Some(n) = self.select.take()
            && let Some(&row) = view.shown().get(n)
            && let Some(ask) = view.select(row)
        {
            return (Some(ask), false);
        }
        let details_in = view.details().is_none_or(|d| d.text.is_some());
        (None, details_in)
    }

    /// The Databases view drawn from the file's sample instead of a host (38c-schema-diagram's).
    pub fn sample(&self, dbs: &mut Databases, measure: &dyn Fn(&str, bool) -> f64) -> bool {
        let Some(path) = &self.schema else {
            return false;
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return false;
        };
        let Ok(sample) = serde_json::from_str::<Value>(&text) else {
            return false;
        };
        let look = dbs.look();
        if let Some(read) = dbs.answer(&look, &sample, measure) {
            dbs.answer(&read, &sample["schema"], measure);
        }
        if let Some(name) = &self.table {
            dbs.diagram.selected = dbs.diagram.cards.iter().position(|c| &c.table.name == name);
        }
        true
    }
}
