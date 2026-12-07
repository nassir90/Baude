//! Signal's glossary (lookup.REF_SCHEMA): one SQLite file a repository (its main checkout's .baude/signal.db, its
//! worktrees' names in it too), each name a checkout's and a scope's. The same file the Python app, the host's
//! signal_names (the phone's Signal page) and this read and write.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use super::refs::{Loc, Ref};
use crate::side_panel::files::{git_out, repo_top};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS entity (id INTEGER PRIMARY KEY, checkout TEXT NOT NULL DEFAULT '',
    scope TEXT NOT NULL DEFAULT '', kind TEXT, canonical TEXT, status TEXT, reason TEXT, attempts INTEGER DEFAULT 0,
    gave_up_at REAL, fingerprint TEXT, data TEXT, updated_at REAL, UNIQUE (checkout, scope, kind, canonical));
CREATE TABLE IF NOT EXISTS alias (checkout TEXT NOT NULL DEFAULT '', scope TEXT NOT NULL DEFAULT '', surface TEXT,
    entity_id INTEGER, PRIMARY KEY (checkout, scope, surface));
CREATE TABLE IF NOT EXISTS location (id INTEGER PRIMARY KEY, entity_id INTEGER, role TEXT, path TEXT, line INTEGER,
    snippet TEXT, snippet_start INTEGER, blob TEXT, state TEXT, commit_sha TEXT, branch TEXT, resolver TEXT,
    note TEXT, resolved_at REAL, rev TEXT);
CREATE INDEX IF NOT EXISTS location_entity ON location (entity_id);
CREATE TABLE IF NOT EXISTS mention (entity_id INTEGER, session TEXT, message TEXT, surface TEXT, head TEXT,
    dirty INTEGER, written_at REAL, seen_at REAL, PRIMARY KEY (entity_id, session, message, surface));
CREATE TABLE IF NOT EXISTS decision (checkout TEXT NOT NULL DEFAULT '', scope TEXT NOT NULL DEFAULT '', message TEXT,
    surface TEXT, verdict TEXT, kind TEXT, path TEXT, line INTEGER, role TEXT, note TEXT, why TEXT, by TEXT, at REAL,
    PRIMARY KEY (checkout, scope, message, surface));
PRAGMA user_version = 2;
";

/// What makes a folder a package a language server starts in: its names are that scope's (SCOPE_MARKERS).
const SCOPE_MARKERS: &[&str] = &[
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "package.json",
    "tsconfig.json",
];

/// Where a folder's names are kept, and which are its own (lookup.signal_place): store, the repository's .baude (its
/// main checkout's), else the folder's; checkout, "" for the main checkout, else the worktree's top; scope, the
/// package the folder's in, relative to the checkout's top; top, the checkout's top.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub store: PathBuf,
    pub checkout: String,
    pub scope: String,
    pub top: Option<String>,
}

pub fn place(folder: &str) -> Place {
    let folder = std::fs::canonicalize(folder)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| folder.to_owned());
    let Some(top) = repo_top(&folder) else {
        return Place {
            store: Path::new(&folder).join(".baude"),
            checkout: String::new(),
            scope: String::new(),
            top: None,
        };
    };
    let top = std::fs::canonicalize(&top)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or(top);
    let common =
        git_out(&folder, &["rev-parse", "--git-common-dir"]).unwrap_or_else(|| ".git".into());
    let common = std::fs::canonicalize(Path::new(&folder).join(&common))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or(common);
    let main = if Path::new(&common).file_name().is_some_and(|n| n == ".git") {
        crate::side_panel::files::parent(&common)
    } else {
        top.clone()
    };
    let mut scope = String::new();
    let mut d = folder.clone();
    while d.starts_with(&format!("{top}/")) {
        if SCOPE_MARKERS.iter().any(|m| Path::new(&d).join(m).exists()) {
            scope = d[top.len() + 1..].to_owned();
            break;
        }
        d = crate::side_panel::files::parent(&d);
    }
    Place {
        store: Path::new(&main).join(".baude"),
        checkout: if main == top {
            String::new()
        } else {
            top.clone()
        },
        scope,
        top: Some(top),
    }
}

pub struct Glossary {
    pub place: Place,
    db: Option<Connection>,
}

impl Glossary {
    pub fn new(place: Place) -> Self {
        Self { place, db: None }
    }

    pub fn path(&self) -> PathBuf {
        self.place.store.join("signal.db")
    }

    pub fn exists(&self) -> bool {
        self.path().exists()
    }

    /// The file opened (made, with a .gitignore of its own, if create: the folder ignores itself).
    fn open(&mut self, create: bool) -> Option<&Connection> {
        if self.db.is_some() && !self.path().exists() {
            self.db = None; // (.baude was deleted: a new one)
        }
        if self.db.is_none() {
            if !self.exists() && !create {
                return None;
            }
            std::fs::create_dir_all(&self.place.store).ok()?;
            let ignore = self.place.store.join(".gitignore");
            if !ignore.exists() {
                let _ = std::fs::write(
                    &ignore,
                    "# Baude Signal's glossary (see Baude's README)\n*\n",
                );
            }
            let db = Connection::open(self.path()).ok()?;
            let _ = db.busy_timeout(std::time::Duration::from_secs(5));
            let version: i64 = db
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap_or(0);
            if version < 2 {
                db.execute_batch(SCHEMA).ok()?;
            }
            self.db = Some(db);
        }
        self.db.as_ref()
    }

    /// Every name the glossary has for this checkout and scope.
    pub fn load_all(&mut self) -> Vec<Ref> {
        let (checkout, scope) = (self.place.checkout.clone(), self.place.scope.clone());
        let Some(db) = self.open(false) else {
            return Vec::new();
        };
        let surfaces: Vec<String> = db
            .prepare("SELECT surface FROM alias WHERE checkout = ? AND scope = ?")
            .and_then(|mut s| {
                s.query_map(params![checkout, scope], |r| r.get::<_, String>(0))
                    .map(|rows| rows.flatten().collect())
            })
            .unwrap_or_default();
        surfaces.into_iter().filter_map(|s| self.load(&s)).collect()
    }

    /// A name as the glossary has it (lookup._load); None if it hasn't.
    pub fn load(&mut self, surface: &str) -> Option<Ref> {
        let (checkout, scope) = (self.place.checkout.clone(), self.place.scope.clone());
        let db = self.open(false)?;
        let row = db
            .query_row(
                "SELECT e.id, e.kind, e.canonical, e.status, e.reason, e.data FROM alias a JOIN entity e ON e.id = \
                 a.entity_id WHERE a.surface = ? AND a.checkout = ? AND a.scope = ?",
                params![surface, checkout, scope],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()
            .ok()??;
        let (eid, kind, canonical, status, reason, data) = row;
        let locations: Vec<Loc> = db
            .prepare(
                "SELECT role, path, line, note, rev, snippet, blob, state, commit_sha, branch, resolver, resolved_at, \
                 snippet_start FROM location WHERE entity_id = ? ORDER BY id",
            )
            .and_then(|mut s| {
                s.query_map(params![eid], |r| {
                    Ok(Loc {
                        role: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        path: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        line: r.get(2)?,
                        note: r.get(3)?,
                        rev: r.get(4)?,
                        snippet: r.get(5)?,
                        blob: r.get(6)?,
                        state: r.get(7)?,
                        commit_sha: r.get(8)?,
                        branch: r.get(9)?,
                        resolver: r.get(10)?,
                        resolved_at: r.get(11)?,
                        snippet_start: r.get(12)?,
                    })
                })
                .map(|rows| rows.flatten().collect())
            })
            .unwrap_or_default();
        let written_at: Option<f64> = db
            .query_row(
                "SELECT MIN(written_at) FROM mention WHERE entity_id = ?",
                params![eid],
                |r| r.get(0),
            )
            .ok()
            .flatten();
        let surface = surface.to_owned();
        Some(Ref {
            canonical: canonical.unwrap_or_else(|| surface.clone()),
            surface,
            kind: kind.unwrap_or_default(),
            status: status.unwrap_or_else(|| "pending".into()),
            reason: reason.unwrap_or_default(),
            data: data
                .and_then(|d| serde_json::from_str::<Value>(&d).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default(),
            locations,
            written_at,
        })
    }

    /// A name kept (lookup._save), with a mention of it in a reply (message: its hash) if there's one.
    pub fn save(&mut self, r: &Ref, attempted: bool, mention: Option<(&str, &str, Option<f64>)>) {
        let (checkout, scope) = (self.place.checkout.clone(), self.place.scope.clone());
        let Some(db) = self.open(true) else { return };
        let now = super::now();
        let found: Option<(i64, i64)> = db
            .query_row(
                "SELECT id, attempts FROM entity WHERE checkout = ? AND scope = ? AND kind = ? AND canonical = ?",
                params![checkout, scope, r.kind, r.canonical],
                |row| Ok((row.get(0)?, row.get::<_, Option<i64>>(1)?.unwrap_or(0))),
            )
            .optional()
            .ok()
            .flatten();
        let missed = attempted && r.status == "not_found";
        let attempts = found.map_or(0, |f| f.1) + i64::from(missed);
        let data = serde_json::to_string(&r.data).unwrap_or_else(|_| "{}".into());
        let gave_up = missed.then_some(now);
        let eid = match found {
            Some((id, _)) => {
                let _ = db.execute(
                    "UPDATE entity SET status = ?, reason = ?, data = ?, attempts = ?, gave_up_at = \
                     COALESCE(?, gave_up_at), updated_at = ? WHERE id = ?",
                    params![r.status, r.reason, data, attempts, gave_up, now, id],
                );
                id
            }
            None => {
                let _ = db.execute(
                    "INSERT INTO entity (status, reason, data, attempts, gave_up_at, updated_at, kind, canonical, \
                     checkout, scope) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    params![r.status, r.reason, data, attempts, gave_up, now, r.kind, r.canonical, checkout, scope],
                );
                db.last_insert_rowid()
            }
        };
        let _ = db.execute("DELETE FROM location WHERE entity_id = ?", params![eid]);
        for l in &r.locations {
            let _ = db.execute(
                "INSERT INTO location (entity_id, role, path, line, snippet, blob, state, commit_sha, branch, \
                 resolver, note, resolved_at, rev, snippet_start) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    eid, l.role, l.path, l.line, l.snippet, l.blob, l.state, l.commit_sha, l.branch, l.resolver,
                    l.note, l.resolved_at, l.rev, l.snippet_start
                ],
            );
        }
        let _ = db.execute(
            "INSERT OR REPLACE INTO alias (checkout, scope, surface, entity_id) VALUES (?, ?, ?, ?)",
            params![checkout, scope, r.surface, eid],
        );
        if let Some((session, message, written_at)) = mention {
            let _ = db.execute(
                "INSERT OR IGNORE INTO mention VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                params![eid, session, message, r.surface, "", 0, written_at, now],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_kept_and_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_string_lossy().into_owned();
        let mut g = Glossary::new(place(&folder));
        assert!(g.load_all().is_empty() && !g.exists());
        let mut r = Ref::new("STALE_AFTER", "constant", "resolved");
        r.locations.push(Loc::new("defined", "loop.py", Some(11)));
        r.data.insert("x".into(), Value::from(1));
        g.save(&r, true, Some(("s1", "abc", Some(5.))));
        let back = g.load("STALE_AFTER").unwrap();
        assert_eq!(back.locations[0].line, Some(11));
        assert_eq!(back.written_at, Some(5.));
        assert_eq!(g.load_all().len(), 1);
    }
}
