//! Read a browser's cookie database without modifying its profile.
//! Partitioned cookies stay in their source browser because the portable cookie
//! interface cannot preserve their isolation boundaries.
use crate::copy::say;
use super::protocol::Cookie;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

pub struct ImportedCookies {
    pub cookies: Vec<Cookie>,
    pub skipped: usize,
}

fn database(path: &Path) -> Result<Connection, String> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| say("emission.cookies_unopened", &[]))?;
    db.busy_timeout(std::time::Duration::from_secs(3))
        .map_err(|e| e.to_string())?;
    Ok(db)
}

fn same_site(value: i64) -> Option<String> {
    match value {
        0 => Some("None".into()),
        1 => Some("Lax".into()),
        2 => Some("Strict".into()),
        _ => None,
    }
}

/// The selected Firefox profile directory. Containers and partitioned cookies
/// are omitted rather than widened to an ordinary browsing context.
pub fn firefox(profile: &Path) -> Result<ImportedCookies, String> {
    let db = database(&profile.join("cookies.sqlite"))?;
    let mut query = db.prepare("SELECT name, value, host, path, expiry, isSecure, isHttpOnly, sameSite, originAttributes FROM moz_cookies")
        .map_err(|_| say("emission.firefox_cookies_unsupported", &[]))?;
    let rows = query
        .query_map([], |row| {
            Ok((
                Cookie {
                    name: row.get(0)?,
                    value: row.get(1)?,
                    domain: row.get(2)?,
                    path: row.get(3)?,
                    expires: Some(row.get(4)?),
                    secure: row.get(5)?,
                    http_only: row.get(6)?,
                    same_site: same_site(row.get(7)?),
                },
                row.get::<_, String>(8)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut imported = ImportedCookies {
        cookies: Vec::new(),
        skipped: 0,
    };
    for row in rows {
        let (cookie, attributes) = row.map_err(|_| say("emission.firefox_cookie_unread", &[]))?;
        if attributes.is_empty() {
            imported.cookies.push(cookie);
        } else {
            imported.skipped += 1;
        }
    }
    Ok(imported)
}

/// The selected Chrome profile directory. The caller obtains the encryption key
/// from the user's OS credential store only after the user chooses the profile.
pub fn chrome(
    profile: &Path,
    mut decrypt: impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<ImportedCookies, String> {
    let network = profile.join("Network/Cookies");
    let path = if network.exists() {
        network
    } else {
        profile.join("Cookies")
    };
    let db = database(&path)?;
    // One read transaction keeps the schema version and cookie rows consistent.
    db.execute_batch("BEGIN").map_err(|e| e.to_string())?;
    let version: i64 = db
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM meta WHERE key='version'",
            [],
            |row| row.get(0),
        )
        .map_err(|_| say("emission.chrome_version_unread", &[]))?;
    if version != 24 {
        return Err(say("emission.chrome_version_unsupported", &[("version", version.to_string().into())]));
    }
    let mut query = db.prepare("SELECT name, value, host_key, path, expires_utc, is_secure, is_httponly, samesite, encrypted_value, top_frame_site_key, has_expires FROM cookies")
        .map_err(|_| say("emission.chrome_cookies_unsupported", &[]))?;
    let rows = query
        .query_map([], |row| {
            let expires: i64 = row.get(4)?;
            Ok((
                Cookie {
                    name: row.get(0)?,
                    value: row.get(1)?,
                    domain: row.get(2)?,
                    path: row.get(3)?,
                    expires: row
                        .get::<_, bool>(10)?
                        .then_some(expires / 1_000_000 - 11_644_473_600),
                    secure: row.get(5)?,
                    http_only: row.get(6)?,
                    same_site: same_site(row.get(7)?),
                },
                row.get::<_, Vec<u8>>(8)?,
                row.get::<_, String>(9)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut imported = ImportedCookies {
        cookies: Vec::new(),
        skipped: 0,
    };
    for row in rows {
        let (mut cookie, encrypted, partition) = row.map_err(|_| say("emission.chrome_cookie_unread", &[]))?;
        if !partition.is_empty() {
            imported.skipped += 1;
            continue;
        }
        if !encrypted.is_empty() {
            use sha2::{Digest, Sha256};
            let plain = decrypt(&encrypted)?;
            let (domain, value) = plain
                .split_at_checked(32)
                .ok_or_else(|| say("emission.chrome_cookie_bad", &[]))?;
            if domain != Sha256::digest(cookie.domain.as_bytes()).as_slice() {
                return Err(say("emission.chrome_cookie_domain", &[]));
            }
            cookie.value =
                String::from_utf8(value.to_vec()).map_err(|_| say("emission.chrome_cookie_bad_text", &[]))?;
        }
        imported.cookies.push(cookie);
    }
    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firefox_preserves_flags_and_excludes_containers() {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join("cookies.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE moz_cookies(name TEXT, value TEXT, host TEXT, path TEXT, expiry INTEGER, isSecure INTEGER, isHttpOnly INTEGER, sameSite INTEGER, originAttributes TEXT);
            INSERT INTO moz_cookies VALUES ('session','test','.example.test','/',1900000000,1,1,2,'');
            INSERT INTO moz_cookies VALUES ('private','test','.example.test','/',1900000000,1,1,2,'^userContextId=1');").unwrap();
        let imported = firefox(dir.path()).unwrap();
        assert_eq!(imported.cookies.len(), 1);
        assert_eq!(imported.skipped, 1);
        let cookie = &imported.cookies[0];
        assert!(cookie.http_only && cookie.secure);
        assert_eq!(cookie.same_site.as_deref(), Some("Strict"));
        assert_eq!(cookie.domain, ".example.test");
        assert_eq!(cookie.expires, Some(1900000000));
        assert_eq!(
            db.query_row("SELECT count(*) FROM moz_cookies", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
    }

    #[test]
    fn chrome_verifies_domain_binding_and_session_expiry() {
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join("Cookies")).unwrap();
        db.execute_batch("CREATE TABLE meta(key TEXT, value TEXT);
            INSERT INTO meta VALUES ('version','24');
            CREATE TABLE cookies(name TEXT,value TEXT,host_key TEXT,path TEXT,expires_utc INTEGER,is_secure INTEGER,is_httponly INTEGER,samesite INTEGER,encrypted_value BLOB,top_frame_site_key TEXT,has_expires INTEGER);
            INSERT INTO cookies VALUES ('session','','example.test','/',0,1,1,1,X'01','',0);").unwrap();
        let result = chrome(dir.path(), |_| {
            let mut plain = Sha256::digest(b"example.test").to_vec();
            plain.extend_from_slice(b"fixture-session");
            Ok(plain)
        })
        .unwrap();
        assert_eq!(result.cookies[0].value, "fixture-session");
        assert_eq!(result.cookies[0].expires, None);
        assert!(chrome(dir.path(), |_| Ok(vec![0; 33])).is_err());
        assert!(chrome(dir.path(), |_| Err("Keychain locked".into())).is_err());
    }

    #[test]
    fn missing_database_is_not_created() {
        let dir = tempfile::tempdir().unwrap();
        assert!(firefox(dir.path()).is_err());
        assert!(!dir.path().join("cookies.sqlite").exists());
    }
}

/// Import cookies from an explicitly selected Chrome or Firefox profile folder.
pub fn read(profile: &Path) -> Result<ImportedCookies, String> {
    if profile.join("cookies.sqlite").is_file() {
        return firefox(profile);
    }
    if profile.join("Cookies").is_file() || profile.join("Network/Cookies").is_file() {
        let mut key = super::import_crypto::ChromeKey::new();
        return chrome(profile, |bytes| key.decrypt(bytes));
    }
    Err("Choose a Chrome or Firefox profile folder containing its cookie database".into())
}
