//! Signal's glossary (a repository's .baude/signal.db), read as lookup.py's Names.glossary reads it: opened
//! read-only, never written. Its own crate, as it needs SQLite.

use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{Map, Value};

/// A location's fields, as the glossary keeps them (REF_LOC_FIELDS).
pub const LOC_FIELDS: &[&str] = &[
    "id", "role", "path", "line", "snippet", "snippet_start", "blob", "state", "commit_sha", "branch", "resolver",
    "note", "resolved_at", "rev",
];

/// A name as the glossary has it.
#[derive(Debug, Clone)]
pub struct Row {
    pub surface: String,
    pub kind: Option<String>,
    pub canonical: Option<String>,
    pub status: Option<String>,
    pub reason: Option<String>,
    pub data: Option<String>,
    pub locations: Vec<Map<String, Value>>,
}

fn value(v: rusqlite::types::ValueRef<'_>) -> Value {
    use rusqlite::types::ValueRef;
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(t) => Value::from(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::from(String::from_utf8_lossy(b).into_owned()),
    }
}

fn load(db: &Connection, surface: &str, scoped: Option<(&str, &str)>) -> rusqlite::Result<Option<Row>> {
    let sql = "SELECT e.id, e.kind, e.canonical, e.status, e.reason, e.data FROM alias a JOIN entity e ON e.id = \
               a.entity_id WHERE a.surface = ?1";
    let row = match scoped {
        Some((checkout, scope)) => db
            .query_row(&format!("{sql} AND a.checkout = ?2 AND a.scope = ?3"), (surface, checkout, scope), |r| {
                Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })
            .optional()?,
        None => db
            .query_row(sql, [surface], |r| Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
            .optional()?,
    };
    let Some((id, kind, canonical, status, reason, data)) = row else { return Ok(None) };
    let cols: &[&str] = if scoped.is_some() { LOC_FIELDS } else { &LOC_FIELDS[..LOC_FIELDS.len() - 1] };
    let mut stmt = db.prepare(&format!("SELECT {} FROM location WHERE entity_id = ? ORDER BY id", cols.join(", ")))?;
    let locations = stmt
        .query_map([id], |r| {
            let mut m = Map::new();
            for (i, c) in cols.iter().enumerate() {
                m.insert((*c).to_owned(), value(r.get_ref(i)?));
            }
            Ok(m)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(Row { surface: surface.to_owned(), kind, canonical, status, reason, data, locations }))
}

/// The names the glossaries at paths have (the repository's first, then those from before), this checkout's and
/// scope's first, a spelling once. A glossary that can't be read is passed over.
pub fn glossary(paths: &[&Path], checkout: &str, scope: &str) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    for p in paths {
        let Ok(db) = Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX) else {
            continue;
        };
        let read = || -> rusqlite::Result<Vec<Row>> {
            let mut stmt = db.prepare("PRAGMA table_info(alias)")?;
            let scoped = stmt.query_map([], |r| r.get::<_, String>(1))?.filter_map(Result::ok).any(|c| c == "scope");
            let rows: Vec<(String, Option<String>)> = if scoped {
                let mut s = db.prepare(
                    "SELECT surface, scope FROM alias WHERE checkout = ?1 ORDER BY scope != ?2, scope != ''",
                )?;
                s.query_map((checkout, scope), |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
            } else {
                let mut s = db.prepare("SELECT surface FROM alias")?;
                s.query_map([], |r| Ok((r.get(0)?, None)))?.collect::<rusqlite::Result<_>>()?
            };
            let mut found = Vec::new();
            for (surface, sc) in rows {
                if let Some(r) = load(&db, &surface, sc.as_deref().map(|s| (checkout, s)))? {
                    found.push(r);
                }
            }
            Ok(found)
        };
        if let Ok(rows) = read() {
            for r in rows {
                if !out.iter().any(|o| o.surface == r.surface) {
                    out.push(r);
                }
            }
        }
    }
    out
}
