//! What an Emission profile's tabs have been to (emissionhistory.py): a row a page, its title, how many times it's
//! been loaded and when last; and what the address bar offers as something's typed, best first: an address whose
//! site begins with what's typed, then by frecency (Firefox's). One SQLite file a profile, the same file Python's
//! Emission keeps.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, params};

/// Pages kept a profile: the least frecent go past it.
pub const KEPT: usize = 5000;
/// What the address bar offers at most.
pub const SHOWN: usize = 8;
const BUCKETS: [(f64, i64); 4] = [(4.0, 100), (14.0, 70), (31.0, 50), (90.0, 30)];
const OLDEST: i64 = 10;

pub fn path_for(folder: &Path, pid: &str) -> PathBuf {
    folder
        .join("profiles")
        .join(format!("{pid}.history.sqlite"))
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

pub fn frecency(visits: i64, last: f64, now: f64) -> i64 {
    let days = ((now - last) / 86400.0).max(0.0);
    let weight = BUCKETS
        .iter()
        .find(|(d, _)| days <= *d)
        .map_or(OLDEST, |(_, w)| *w);
    visits * weight
}

/// Does url's site (its host, www. aside), or its address after the scheme, begin with typed?
pub fn site_begins(url: &str, typed: &str) -> bool {
    let bare = url.split_once("://").map_or(url, |(_, r)| r).to_lowercase();
    let host = bare
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or("")
        .to_string();
    host.starts_with(typed)
        || host
            .strip_prefix("www.")
            .is_some_and(|h| h.starts_with(typed))
        || bare.starts_with(typed)
        || bare
            .strip_prefix("www.")
            .is_some_and(|b| b.starts_with(typed))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub url: String,
    pub title: String,
}

pub struct History {
    path: PathBuf,
    db: Option<Connection>,
}

impl History {
    pub fn new(folder: &Path, pid: &str) -> Self {
        Self {
            path: path_for(folder, pid),
            db: None,
        }
    }

    fn open(&mut self) -> rusqlite::Result<&Connection> {
        if self.db.is_none() {
            if let Some(dir) = self.path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let db = Connection::open(&self.path)?;
            db.busy_timeout(Duration::from_millis(200))?;
            db.pragma_update(None, "journal_mode", "WAL")?;
            db.execute("CREATE TABLE IF NOT EXISTS pages (url TEXT PRIMARY KEY, title TEXT, visits INTEGER, last REAL)", [])?;
            self.db = Some(db);
        }
        Ok(self.db.as_ref().expect("opened"))
    }

    /// Clear this profile's recorded visits and autocomplete history.
    pub fn clear(&mut self) -> rusqlite::Result<()> {
        let db = self.open()?;
        db.pragma_update(None, "secure_delete", "ON")?;
        db.execute("DELETE FROM pages", [])?;
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        Ok(())
    }

    /// A page loaded (visit) or its title come since: kept. Only the web's (http, https).
    pub fn note(
        &mut self,
        url: &str,
        title: &str,
        when: Option<f64>,
        visit: bool,
    ) -> rusqlite::Result<()> {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Ok(());
        }
        let when = when.unwrap_or_else(now);
        let db = self.open()?;
        if visit {
            db.execute(
                "INSERT INTO pages (url, title, visits, last) VALUES (?1, ?2, 1, ?3) ON CONFLICT(url) DO UPDATE SET \
                 visits = visits + 1, last = excluded.last, title = COALESCE(NULLIF(excluded.title, ''), title)",
                params![url, title, when],
            )?;
            let count: i64 = db.query_row("SELECT COUNT(*) FROM pages", [], |r| r.get(0))?;
            if count as usize > KEPT {
                let mut rows: Vec<(String, i64, f64)> = db
                    .prepare("SELECT url, visits, last FROM pages")?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<Result<_, _>>()?;
                rows.sort_by_key(|r| frecency(r.1, r.2, when));
                let extra = rows.len() - KEPT;
                for (url, _, _) in rows.into_iter().take(extra) {
                    db.execute("DELETE FROM pages WHERE url = ?1", params![url])?;
                }
            }
        } else if !title.is_empty() {
            db.execute(
                "UPDATE pages SET title = ?1 WHERE url = ?2",
                params![title, url],
            )?;
        }
        Ok(())
    }

    /// What the address bar offers for typed, best first.
    pub fn suggest(&mut self, typed: &str, now_s: Option<f64>, n: usize) -> Vec<Suggestion> {
        let typed = typed.trim().to_lowercase();
        if typed.is_empty() || !self.path.exists() {
            return Vec::new();
        }
        let now_s = now_s.unwrap_or_else(now);
        let like = format!(
            "%{}%",
            typed
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let Ok(db) = self.open() else {
            return Vec::new();
        };
        let rows: Result<Vec<(String, Option<String>, i64, f64)>, _> = db
            .prepare("SELECT url, title, visits, last FROM pages WHERE lower(url) LIKE ?1 ESCAPE '\\' OR lower(title) LIKE ?1 ESCAPE '\\'")
            .and_then(|mut q| q.query_map(params![like], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect());
        let Ok(mut rows) = rows else {
            return Vec::new();
        };
        rows.sort_by_key(|r| (!site_begins(&r.0, &typed), -frecency(r.2, r.3, now_s)));
        rows.into_iter()
            .take(n)
            .map(|r| Suggestion {
                url: r.0,
                title: r.1.unwrap_or_default(),
            })
            .collect()
    }
}

/// A profile's history gone with it.
pub fn forget(folder: &Path, pid: &str) {
    let base = path_for(folder, pid);
    for end in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{end}", base.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_persists_and_only_affects_current_profile() {
        let dir=tempfile::tempdir().unwrap();
        let mut current=History::new(dir.path(),"current");
        let mut other=History::new(dir.path(),"other");
        current.note("https://example.test/","Example",None,true).unwrap();
        other.note("https://example.test/","Example",None,true).unwrap();
        current.clear().unwrap();
        assert!(current.suggest("example",None,SHOWN).is_empty());
        drop(current);
        assert!(History::new(dir.path(),"current").suggest("example",None,SHOWN).is_empty());
        assert_eq!(other.suggest("example",None,SHOWN).len(),1);
    }

    #[test]
    fn inline_site_matches_first_then_frecency() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = History::new(dir.path(), "p");
        let t = 1_000_000.0;
        for _ in 0..5 {
            h.note("https://news.example/rust", "Rust news", Some(t), true)
                .unwrap();
        }
        h.note("https://rust-lang.org/", "Rust", Some(t), true)
            .unwrap();
        h.note("about:blank", "", Some(t), true).unwrap();
        let got = h.suggest("rust", Some(t), SHOWN);
        assert_eq!(got[0].url, "https://rust-lang.org/");
        assert_eq!(got[1].url, "https://news.example/rust");
        assert_eq!(got.len(), 2);
    }
}
