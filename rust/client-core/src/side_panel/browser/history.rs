//! What a Bot's browser on this machine has been to, offered as an address is typed (emissionhistory.History.suggest,
//! BaudeInternal#533): its profile's SQLite file beside its pages to open again, read only. An address whose site
//! begins with what's typed first, then by frecency (Firefox's: visits weighted by how recent the last was).

use std::path::PathBuf;

use etcetera::BaseStrategy;

/// What the address bar offers at most.
pub const SHOWN: usize = 8;
const BUCKETS: [(f64, f64); 4] = [(4., 100.), (14., 70.), (31., 50.), (90., 30.)];
const OLDEST: f64 = 10.;

/// Emission's data folder (emissionlink.data_home).
pub fn data_home() -> Option<PathBuf> {
    let strategy = etcetera::choose_base_strategy().ok()?;
    Some(strategy.data_dir().join("baude/emission"))
}

/// A Bot's own profile's id on any host (emissionlink.bot_profile_id).
pub fn bot_profile_id(bot_id: &str) -> String {
    let space = uuid::Uuid::parse_str("6b1f0d3e-3c4e-4f51-9b0e-7a1e5e6d2c11").unwrap();
    uuid::Uuid::new_v5(&space, format!("bot:{bot_id}").as_bytes()).to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub url: String,
    pub title: String,
}

pub fn frecency(visits: i64, last: f64, now: f64) -> f64 {
    let days = ((now - last) / 86400.).max(0.);
    let weight = BUCKETS
        .iter()
        .find(|(d, _)| days <= *d)
        .map_or(OLDEST, |(_, w)| *w);
    visits as f64 * weight
}

/// Does url's site (its host, www. aside), or its address after the scheme, begin with typed?
pub fn site_begins(url: &str, typed: &str) -> bool {
    let bare = url.split_once("://").map_or(url, |(_, b)| b).to_lowercase();
    let host = bare
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_owned();
    let www = |s: &str| s.strip_prefix("www.").map(str::to_owned);
    host.starts_with(typed)
        || www(&host).is_some_and(|h| h.starts_with(typed))
        || bare.starts_with(typed)
        || www(&bare).is_some_and(|b| b.starts_with(typed))
}

/// Rows (url, title, visits, last) ordered as the address bar offers them for typed.
pub fn rank(mut rows: Vec<(String, String, i64, f64)>, typed: &str, now: f64) -> Vec<Offer> {
    let typed = typed.trim().to_lowercase();
    rows.retain(|(url, title, ..)| {
        url.to_lowercase().contains(&typed) || title.to_lowercase().contains(&typed)
    });
    rows.sort_by(|a, b| {
        let key =
            |r: &(String, String, i64, f64)| (!site_begins(&r.0, &typed), -frecency(r.2, r.3, now));
        key(a)
            .partial_cmp(&key(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    rows.into_iter()
        .take(SHOWN)
        .map(|(url, title, ..)| Offer { url, title })
        .collect()
}

/// What profile pid's history offers for typed (nothing where it has none, or it can't be read now).
pub fn suggest(pid: &str, typed: &str) -> Vec<Offer> {
    let typed = typed.trim().to_lowercase();
    let Some(path) =
        data_home().map(|home| home.join("profiles").join(format!("{pid}.history.sqlite")))
    else {
        return Vec::new();
    };
    if typed.is_empty() || !path.exists() {
        return Vec::new();
    }
    let Ok(db) = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return Vec::new();
    };
    let _ = db.busy_timeout(std::time::Duration::from_millis(200));
    let like = format!(
        "%{}%",
        typed
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    );
    let rows: Vec<(String, String, i64, f64)> = db
        .prepare(
            "SELECT url, title, visits, last FROM pages WHERE lower(url) LIKE ?1 ESCAPE '\\' \
             OR lower(title) LIKE ?1 ESCAPE '\\'",
        )
        .and_then(|mut statement| {
            statement
                .query_map([&like], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                        row.get::<_, Option<f64>>(3)?.unwrap_or(0.),
                    ))
                })?
                .collect()
        })
        .unwrap_or_default();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_secs_f64());
    rank(rows, &typed, now)
}

/// A page's site, as its offer says it (emissiongtk.domain): its host name, else the address itself.
pub fn domain(url: &str) -> String {
    let Some((_, bare)) = url.split_once("://") else {
        return url.to_owned();
    };
    let host = bare.split(['/', '?', '#']).next().unwrap_or("");
    let host = host
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    if host.is_empty() {
        url.to_owned()
    } else {
        host.to_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_matches_first_then_frecency() {
        let now = 100. * 86400.;
        let rows = vec![
            (
                "https://docs.github.com/en/actions".into(),
                "GitHub Actions".into(),
                2,
                now - 10. * 86400.,
            ),
            ("https://github.com/".into(), "GitHub".into(), 12, now),
            (
                "https://github.com/nassir90/Baude/pulls".into(),
                "Pull requests".into(),
                6,
                now - 86400.,
            ),
            (
                "https://news.example.com/".into(),
                "Show HN: a gitless wiki".into(),
                1,
                now - 40. * 86400.,
            ),
            ("https://example.com/".into(), "Nothing".into(), 50, now),
        ];
        let got: Vec<String> = rank(rows, "git", now).into_iter().map(|o| o.url).collect();
        assert_eq!(
            got,
            [
                "https://github.com/",
                "https://github.com/nassir90/Baude/pulls",
                "https://docs.github.com/en/actions",
                "https://news.example.com/",
            ]
        );
    }

    #[test]
    fn profile_ids_match_python() {
        // (uuid5 of PROFILE_SPACE and "bot:x", as emissionlink.bot_profile_id has it)
        assert_eq!(bot_profile_id("x"), "33b3e026-5973-5658-9fcf-7369b1ed6df0");
        assert_eq!(domain("https://www.github.com/a"), "www.github.com");
    }
}
