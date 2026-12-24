//! Authors' pictures on the Git page (gitview.GitAvatars): a GitHub noreply email names its account (no sign-in
//! needed); any other is looked up in what the repository's recent commits say of who's who (the host's pulls
//! answer, gh signed in). A picture is read once, from GitHub only (redirects too), a sane size and a real picture,
//! and kept in the cache folder, so a restart doesn't read it again. BAUDE_GH empty, as the tests have it: nothing's
//! asked of GitHub at all.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

use sha1::{Digest, Sha1};

/// The size asked of GitHub (twice the row's picture: sharp on a high-resolution screen).
pub const ASK: u32 = 40;
/// A picture bigger than this isn't taken.
const MOST_BYTES: u64 = 1_000_000;
/// A picture's read again after this.
const KEEP: Duration = Duration::from_secs(30 * 86400);
/// GitHub had nothing for someone: not asked again for this long.
const MISS_KEEP: Duration = Duration::from_secs(86400);
/// New authors looked for at a time.
const ASK_MOST: usize = 100;

#[derive(Clone)]
enum Entry {
    Asked,
    Have(Arc<Vec<u8>>),
    Missed(Instant),
}

fn known() -> &'static Mutex<HashMap<String, Entry>> {
    static KNOWN: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    KNOWN.get_or_init(Mutex::default)
}

/// Whether GitHub may be asked (BAUDE_GH empty: never).
pub fn enabled() -> bool {
    std::env::var("BAUDE_GH").map_or(true, |v| !v.is_empty())
}

/// The GitHub user a noreply email names (12345+naza@users.noreply.github.com), else None.
pub fn github_login(email: &str) -> Option<&str> {
    let local = email.strip_suffix("@users.noreply.github.com")?;
    let login = local.split_once('+').map_or(local, |(n, l)| {
        if n.chars().all(|c| c.is_ascii_digit()) {
            l
        } else {
            local
        }
    });
    (!login.is_empty() && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .then_some(login)
}

/// What Claude's commits are signed with: GitHub's own account for it has the picture.
const CLAUDE: &str = "noreply@anthropic.com";

/// Where a noreply email's picture is, without asking anyone: by the account's number where it says it, else by
/// its name.
pub fn url_of(email: &str) -> Option<String> {
    if email.eq_ignore_ascii_case(CLAUDE) {
        return Some(format!("https://github.com/claude.png?size={ASK}"));
    }
    let login = github_login(email)?;
    let number = email.split('+').next().unwrap_or("");
    Some(
        if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) {
            format!("https://avatars.githubusercontent.com/u/{number}?s={ASK}")
        } else {
            format!("https://github.com/{login}.png?size={ASK}")
        },
    )
}

/// Whether a URL is one a picture's read from: https, GitHub's own hosts, nothing else.
pub fn url_ok(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?']).next().unwrap_or("");
    let ok_host = host == "github.com"
        || host
            .strip_prefix("avatars")
            .and_then(|h| h.strip_suffix(".githubusercontent.com"))
            .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));
    ok_host && !url.contains(' ') && !url.contains('@') && url.chars().all(|c| !c.is_control())
}

fn folder() -> Option<PathBuf> {
    use etcetera::BaseStrategy;
    Some(
        etcetera::choose_base_strategy()
            .ok()?
            .cache_dir()
            .join("baude")
            .join("avatars"),
    )
}

fn file(email: &str) -> Option<PathBuf> {
    let digest = Sha1::digest(email.as_bytes());
    let name: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    Some(folder()?.join(format!("{name}.img")))
}

/// A real picture: PNG, JPEG or GIF, by its first bytes.
fn picture(data: &[u8]) -> bool {
    data.starts_with(b"\x89PNG") || data.starts_with(b"\xff\xd8\xff") || data.starts_with(b"GIF8")
}

/// Someone's picture, if it's known (in memory, or kept in the cache folder).
pub fn picture_of(email: &str) -> Option<Arc<Vec<u8>>> {
    let email = email.to_lowercase();
    if let Some(Entry::Have(p)) = known().lock().unwrap().get(&email) {
        return Some(Arc::clone(p));
    }
    let path = file(&email)?;
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|at| SystemTime::now().duration_since(at).ok())
        .is_some_and(|age| age < KEEP);
    let data = fresh
        .then(|| std::fs::read(&path).ok())
        .flatten()
        .filter(|d| picture(d))?;
    let data = Arc::new(data);
    known()
        .lock()
        .unwrap()
        .insert(email, Entry::Have(Arc::clone(&data)));
    Some(data)
}

/// Of these authors (email, a URL for their picture if one's known), those whose picture is to be read now, each
/// marked as asked (once: a redraw asks nothing more).
pub fn wanted(
    authors: impl IntoIterator<Item = (String, Option<String>)>,
) -> Vec<(String, String)> {
    if !enabled() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (email, url) in authors {
        let email = email.to_lowercase();
        let Some(url) = url.or_else(|| url_of(&email)) else {
            continue;
        };
        if out.len() >= ASK_MOST || picture_of(&email).is_some() {
            continue;
        }
        let mut known = known().lock().unwrap();
        match known.get(&email) {
            Some(Entry::Asked | Entry::Have(_)) => continue,
            Some(Entry::Missed(at)) if at.elapsed() < MISS_KEEP => continue,
            _ => {}
        }
        known.insert(email.clone(), Entry::Asked);
        out.push((email, url));
    }
    out
}

/// One picture read (blocking: off the window's thread), kept, and handed back; None if GitHub has none, or it can't
/// be read now (asked again later).
pub fn fetch(email: &str, url: &str) -> Option<Arc<Vec<u8>>> {
    let got = download(url);
    let mut known = known().lock().unwrap();
    match got {
        Some(data) => {
            if let Some(path) = file(email) {
                let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
                let tmp = path.with_extension("part");
                if std::fs::write(&tmp, &data).is_ok() {
                    let _ = std::fs::rename(&tmp, &path);
                }
            }
            let data = Arc::new(data);
            known.insert(email.to_owned(), Entry::Have(Arc::clone(&data)));
            Some(data)
        }
        None => {
            known.insert(email.to_owned(), Entry::Missed(Instant::now()));
            None
        }
    }
}

fn download(url: &str) -> Option<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let mut url = url.to_owned();
    // (github.com/x.png is always a redirect, to its avatars host: followed only while it stays on GitHub)
    for _ in 0..4 {
        if !url_ok(&url) {
            return None;
        }
        let mut resp = agent.get(&url).header("User-Agent", "baude").call().ok()?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            url = resp.headers().get("location")?.to_str().ok()?.to_owned();
            continue;
        }
        if status != 200 {
            return None;
        }
        let kind = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !kind.starts_with("image/") {
            return None;
        }
        let data = resp
            .body_mut()
            .with_config()
            .limit(MOST_BYTES)
            .read_to_vec()
            .ok()?;
        return picture(&data).then_some(data);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noreply() {
        assert_eq!(
            github_login("12345+naza@users.noreply.github.com"),
            Some("naza")
        );
        assert_eq!(github_login("naza@users.noreply.github.com"), Some("naza"));
        assert_eq!(github_login("ada@example.com"), None);
        assert_eq!(
            url_of("12345+naza@users.noreply.github.com").as_deref(),
            Some("https://avatars.githubusercontent.com/u/12345?s=40")
        );
    }

    #[test]
    fn only_github() {
        assert!(url_ok("https://avatars2.githubusercontent.com/u/1?v=4"));
        assert!(url_ok("https://github.com/x.png?size=40"));
        assert!(!url_ok("http://github.com/x.png"));
        assert!(!url_ok("https://evil.com/github.com"));
        assert!(!url_ok("https://github.com@evil.com/"));
    }
}
