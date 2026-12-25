//! The names of the open chat's folder as @ and ⌘K list them: asked of the chat's host as either list opens, those
//! had before shown till they come. What the host has at once comes first (its files, not waiting for GitHub), then
//! the rest, which it answers with once it has it.

use std::time::Duration;

use crate::{
    connection::Client,
    ref_search::{self, RefItem},
    rt::Instant,
    catalogue,
};
use baude_wire::types::{Catalogue, CatalogueReply};
#[cfg(not(target_arch = "wasm32"))]
use crate::side_panel::signal::{Signal, glossary::Place, live};

/// Between two asks for the rest (a host still looking after its own wait, or an older one that doesn't), and how long
/// it's asked for.
pub const AGAIN: Duration = Duration::from_secs(1);
pub const PATIENCE: Duration = Duration::from_secs(40);
/// Opened again this soon, the lists have what came last (a host keeps its own answer a while too).
const FRESH: Duration = Duration::from_secs(5);

/// A folder and the host it's on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub host: String,
    pub path: String,
}

/// What came of an ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Came {
    /// The names are others than before: the lists are searched again.
    pub changed: bool,
    /// The rest is asked for.
    pub on: bool,
}

#[derive(Default)]
pub struct FolderNames {
    of: Option<Folder>,
    items: Vec<RefItem>,
    since: Option<Instant>,
    came: Option<Instant>,
    generation: u64,
}

impl FolderNames {
    /// A list opened over the folder: the ask to make now, if any.
    pub fn open(&mut self, folder: Option<Folder>) -> Option<u64> {
        if self.of != folder {
            *self = Self { of: folder, generation: self.generation + 1, ..Self::default() };
        }
        self.of.as_ref()?;
        if self.since.is_some() || self.came.is_some_and(|at| at.elapsed() < FRESH) {
            return None;
        }
        self.generation += 1;
        self.since = Some(Instant::now());
        Some(self.generation)
    }

    /// Names that came for an ask, more of them to come or not (None: its host didn't answer; those had stay).
    /// shown: a list of them is still open; with none, the rest is left till one is.
    pub fn found(&mut self, generation: u64, names: Option<Vec<RefItem>>, more: bool, shown: bool) -> Came {
        if generation != self.generation {
            return Came { changed: false, on: false };
        }
        let answered = names.is_some();
        let changed = names.as_ref().is_some_and(|names| *names != self.items);
        if let Some(names) = names.filter(|_| changed) {
            self.items = names;
        }
        let on = more && shown && self.since.is_some_and(|at| at.elapsed() < PATIENCE);
        if !on {
            self.since = None;
            self.came = (answered && (shown || !more)).then(Instant::now);
        }
        Came { changed, on }
    }

    /// The folder's names, if it's still that one.
    pub fn of(&self, folder: Option<&Folder>) -> &[RefItem] {
        if folder.is_some() && self.of.as_ref() == folder { &self.items } else { &[] }
    }

    /// Since when they've been coming, while they are (the list's dots).
    pub fn loading(&self) -> Option<Instant> {
        self.since
    }
}

/// Another host's folder's names, and whether it's still looking (first: what it has at once). None: it didn't answer.
pub async fn ask(client: Option<Client>, folder: &Folder, first: bool) -> Option<(Vec<RefItem>, bool)> {
    let request = catalogue::catalogue_request(&folder.path, !first);
    let reply = crate::host_ask::call::<Catalogue, CatalogueReply>(client, &request).await.ok().filter(|r| r.error.is_none())?;
    let more = reply.busy == Some(true);
    Some((ref_search::listed_items(catalogue::catalogue_listed(reply), &folder.host), more))
}

/// This machine's folder's names with its glossary's, kept where Signal opens them from (first: what its host has at
/// once, the rest and the databases after), and whether there's more to come (None: its host didn't answer). Waits for
/// the host: not on the main loop.
#[cfg(not(target_arch = "wasm32"))]
pub fn live_names(folder: &str, place: Place, host: &str, connection: live::Host, first: bool) -> (Vec<RefItem>, Option<bool>) {
    let signal = Signal::for_place(folder, place.clone(), true);
    signal.set_host(Some(connection));
    let more = if first { signal.catalogue_soon() } else { signal.catalogue_rest() };
    (ref_search::palette_names_at(place, host), more)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(host: &str) -> Option<Folder> {
        Some(Folder { host: host.into(), path: "/srv/garden".into() })
    }

    fn names(json: serde_json::Value) -> Vec<RefItem> {
        let reply: CatalogueReply = serde_json::from_value(serde_json::json!({ "op": "catalogue", "items": json })).unwrap();
        ref_search::listed_items(catalogue::catalogue_listed(reply), "shed")
    }

    #[test]
    fn a_folders_names_come_in_parts_and_only_for_the_folder_open() {
        let mut held = FolderNames::default();
        assert_eq!(held.open(None), None);
        let ask = held.open(folder("shed")).unwrap();
        assert!(held.loading().is_some() && held.open(folder("shed")).is_none(), "asked once");
        let files = names(serde_json::json!([{"surface": "beds.rs", "kind": "file"}]));
        assert_eq!(held.found(ask, Some(files.clone()), true, true), Came { changed: true, on: true }, "its host is still looking");
        assert_eq!(held.found(ask, Some(files.clone()), true, true), Came { changed: false, on: true }, "the same again");
        assert_eq!(held.of(folder("shed").as_ref()).len(), 1);
        assert!(held.of(folder("attic").as_ref()).is_empty(), "another host's folder of the same path");
        assert!(!held.found(ask, None, false, true).on);
        assert!(held.loading().is_none());
        assert_eq!(held.of(folder("shed").as_ref()), files, "no answer keeps those had");
        assert!(held.open(folder("shed")).is_some(), "asked again after no answer");
        let late = held.open(folder("attic")).unwrap();
        assert!(!held.found(ask, Some(files.clone()), false, true).changed && held.of(folder("attic").as_ref()).is_empty(), "a late answer");
        assert!(!held.found(late, Some(Vec::new()), false, true).on);
        assert!(held.open(folder("attic")).is_none(), "just come");
        let shut = held.open(folder("shed")).unwrap();
        assert!(!held.found(shut, Some(files), true, false).on, "its list closed: no more asked for");
        assert!(held.loading().is_none() && held.open(folder("shed")).is_some(), "asked again as one opens");
    }

    #[test]
    fn files_branches_and_pull_requests_sort_by_when_they_changed() {
        let now = crate::when::now();
        let ago = |s: f64| jiff::Timestamp::from_second((now - s) as i64).unwrap().to_string();
        let items = names(serde_json::json!([
            {"surface": "old.rs", "kind": "file", "summary": "src", "path": "/srv/garden/src/old.rs",
             "entry": {"kind": "file", "sources": [["File", "src/old.rs"]], "at": now - 90. * 86400.}},
            {"surface": "beds.rs", "kind": "file", "icon": "file", "summary": "src", "path": "/srv/garden/src/beds.rs",
             "entry": {"kind": "file", "sources": [["File", "src/beds.rs"]], "at": now - 600.}},
            {"surface": "spring", "kind": "branch", "icon": "git", "summary": "",
             "entry": {"kind": "branch", "sources": [["Branch", ""]], "at": now - 60.}},
            {"surface": "acme/garden#12", "kind": "pr", "icon": "pr_open", "label": "12", "summary": "Water the beds · acme/garden",
             "entry": {"kind": "pr", "sources": [["Pull request", "acme/garden"]],
                       "github": {"number": 12, "title": "Water the beds", "state": "open", "updated": ago(300.),
                                  "repo": "acme/garden", "url": "https://github.com/acme/garden/pull/12"}}},
            {"surface": "Plot", "canonical": "Plot", "kind": "symbol", "icon": "code", "what": "Symbol", "summary": "A bed's plot",
             "path": "/srv/garden/src/plot.rs", "line": 4, "entry": null},
        ]));
        let (shown, matched) = ref_search::search(&items, "", 10, "shed");
        assert_eq!(matched, 5);
        assert_eq!(shown.iter().map(|i| i.surface.as_str()).collect::<Vec<_>>(), ["spring", "acme/garden#12", "beds.rs", "Plot", "old.rs"]);
        assert_eq!((shown[1].label.as_deref(), shown[1].summary.as_str()), (Some("#12"), "Water the beds"));
        assert_eq!(ref_search::search(&items, "src beds", 10, "shed").0[0].surface, "beds.rs", "a file by its folder");
        let garden = names(serde_json::json!([
            {"surface": "acme/garden#12", "canonical": "acme/garden#12", "kind": "pr", "label": "12",
             "entry": {"kind": "pr", "github": {"number": 12, "title": "Water the beds"}}},
            {"surface": "acme/shed#12", "canonical": "acme/shed#12", "kind": "issue", "label": "12",
             "entry": {"kind": "issue", "github": {"number": 12, "title": "Oil the hinges"}}},
            {"surface": "my-garden.md", "kind": "file", "entry": {"kind": "file"}},
        ]));
        assert_eq!(garden[1].summary, "Oil the hinges · acme/shed", "two repositories: each says its own");
        let first = |q: &str| ref_search::search(&garden, q, 10, "shed").0[0].surface.clone();
        assert_eq!(first("garden"), "my-garden.md", "not every pull request of the repository first");
        assert_eq!((first("#12").as_str(), first("shed 12").as_str()), ("acme/garden#12", "acme/shed#12"));
        let ref_search::RefTarget::Name { found: Some(found), .. } = &shown[3].target else { panic!() };
        assert_eq!((found.path.as_deref(), found.line), (Some("/srv/garden/src/plot.rs"), Some(4)));
    }
}
