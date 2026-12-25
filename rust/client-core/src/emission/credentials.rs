//! Local browser discovery reads metadata only. Decryption starts after explicit import.
use crate::copy::say;
use super::{import, import_crypto::ChromeKey, passwords};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Profile {
    pub browser: String,
    pub name: String,
    pub path: PathBuf,
    pub firefox: bool,
}
impl Profile {
    pub fn label(&self) -> String {
        format!("{} — {}", self.browser, self.name)
    }
}

pub fn discover() -> Vec<Profile> {
    discover_in(&crate::folders::home())
}

pub fn discover_in(home: &Path) -> Vec<Profile> {
    let mut found = Vec::new();
    #[cfg(target_os = "macos")]
    let roots = vec![
        (
            "Chrome",
            home.join("Library/Application Support/Google/Chrome"),
        ),
        (
            "Chromium",
            home.join("Library/Application Support/Chromium"),
        ),
        (
            "Brave",
            home.join("Library/Application Support/BraveSoftware/Brave-Browser"),
        ),
        (
            "Microsoft Edge",
            home.join("Library/Application Support/Microsoft Edge"),
        ),
    ];
    #[cfg(not(target_os = "macos"))]
    let roots = vec![
        ("Chrome", home.join(".config/google-chrome")),
        ("Chromium", home.join(".config/chromium")),
        ("Brave", home.join(".config/BraveSoftware/Brave-Browser")),
        ("Microsoft Edge", home.join(".config/microsoft-edge")),
    ];
    for (browser, root) in roots {
        let state: serde_json::Value = std::fs::read(root.join("Local State"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                let folder = entry.file_name().to_string_lossy().into_owned();
                if !(folder == "Default" || folder.starts_with("Profile ")) || !path.is_dir() {
                    continue;
                }
                if !path.join("Cookies").is_file()
                    && !path.join("Network/Cookies").is_file()
                    && !path.join("Login Data").is_file()
                {
                    continue;
                }
                let name = state["profile"]["info_cache"][&folder]["name"]
                    .as_str()
                    .unwrap_or(&folder)
                    .to_string();
                found.push(Profile {
                    browser: browser.into(),
                    name,
                    path,
                    firefox: false,
                });
            }
        }
    }
    #[cfg(target_os = "macos")]
    let firefox_roots = vec![home.join("Library/Application Support/Firefox")];
    #[cfg(not(target_os = "macos"))]
    let firefox_roots = vec![
        home.join(".mozilla/firefox"),
        home.join("snap/firefox/common/.mozilla/firefox"),
        home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"),
    ];
    for root in firefox_roots {
        if let Ok(ini) = std::fs::read_to_string(root.join("profiles.ini")) {
            let mut section = BTreeMap::<String, String>::new();
            let mut is_profile = false;
            let mut add = |section: &BTreeMap<String, String>, is_profile: bool| {
                if !is_profile {
                    return;
                }
                let Some(path) = section.get("Path") else {
                    return;
                };
                let path = if section.get("IsRelative").is_none_or(|v| v != "0") {
                    root.join(path)
                } else {
                    PathBuf::from(path)
                };
                if !path.is_dir() {
                    return;
                }
                let name = section
                    .get("Name")
                    .cloned()
                    .unwrap_or_else(|| "Default".into());
                found.push(Profile {
                    browser: "Firefox".into(),
                    name,
                    path,
                    firefox: true,
                });
            };
            for line in ini.lines().map(str::trim).chain(std::iter::once("[End]")) {
                if line.starts_with('[') {
                    add(&section, is_profile);
                    section.clear();
                    is_profile = line.starts_with("[Profile");
                } else if let Some((key, value)) = line.split_once('=') {
                    section.insert(key.trim().into(), value.trim().into());
                }
            }
        }
    }
    found.sort_by_key(|p| p.label().to_lowercase());
    found.dedup_by(|a, b| a.path == b.path);
    found
}

pub struct Prepared {
    pub cookies: import::ImportedCookies,
    passwords: Option<passwords::Vault>,
}
impl Prepared {
    pub fn save_passwords(&mut self, pid: &str) -> Result<Option<usize>, String> {
        self.passwords
            .take()
            .map(|v| passwords::merge(pid, v))
            .transpose()
    }
}

pub fn prepare(profile: &Profile, include_passwords: bool) -> Result<Prepared, String> {
    let mut key = ChromeKey::for_browser(&profile.browser);
    let cookies = if profile.firefox {
        if profile.path.join("cookies.sqlite").exists() {
            import::firefox(&profile.path)?
        } else {
            import::ImportedCookies {
                cookies: vec![],
                skipped: 0,
            }
        }
    } else if profile.path.join("Cookies").exists() || profile.path.join("Network/Cookies").exists()
    {
        import::chrome(&profile.path, |bytes| key.decrypt(bytes))?
    } else {
        import::ImportedCookies {
            cookies: vec![],
            skipped: 0,
        }
    };
    // Never open password databases or NSS when the toggle is off.
    let passwords = if !include_passwords {
        None
    } else if profile.firefox {
        Some(firefox_passwords(&profile.path)?)
    } else {
        Some(chromium_passwords(&profile.path, |bytes| {
            key.decrypt(bytes)
        })?)
    };
    Ok(Prepared { cookies, passwords })
}

fn chromium_passwords(
    path: &Path,
    mut decrypt: impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<passwords::Vault, String> {
    let path = path.join("Login Data");
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(
                |_| say("emission.passwords_unopened", &[]),
            )?;
    db.busy_timeout(std::time::Duration::from_secs(3))
        .map_err(|e| e.to_string())?;
    let mut stmt=db.prepare("SELECT origin_url, username_value, password_value FROM logins WHERE blacklisted_by_user = 0").map_err(|_|say("emission.passwords_unsupported", &[]))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })
        .map_err(|_| say("emission.passwords_unread", &[]))?;
    let mut vault = passwords::Vault::new();
    for row in rows {
        let (url, user, encrypted) = row.map_err(|_| say("emission.password_unread", &[]))?;
        let Some(site) = passwords::origin(&url) else {
            continue;
        };
        if encrypted.is_empty() {
            continue;
        }
        let plain = zeroize::Zeroizing::new(decrypt(&encrypted)?);
        let password = std::str::from_utf8(&plain)
            .map_err(|_| say("emission.password_bad_text", &[]))?
            .to_string();
        vault.entry(site).or_default().insert(user, password);
    }
    Ok(vault)
}

// NSS_Init opens the Firefox key database read-only. Only installed NSS libraries
// are loaded. A locked Primary Password is reported, never bypassed or reset.
fn firefox_passwords(profile: &Path) -> Result<passwords::Vault, String> {
    use base64::Engine;
    use std::ffi::{CString, c_char, c_int, c_void};
    #[repr(C)]
    struct Item {
        kind: c_int,
        data: *mut u8,
        len: u32,
    }
    static NSS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = NSS_LOCK
        .lock()
        .map_err(|_| say("emission.firefox_busy", &[]))?;
    let logins = profile.join("logins.json");
    if !logins.exists() {
        return Ok(BTreeMap::new());
    }
    let data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(logins).map_err(|_| say("emission.firefox_unread", &[]))?)
            .map_err(|_| say("emission.firefox_bad_file", &[]))?;
    let rows = data["logins"]
        .as_array()
        .ok_or_else(|| say("emission.firefox_bad_file", &[]))?;
    if rows.is_empty() {
        return Ok(BTreeMap::new());
    }
    #[cfg(target_os = "macos")]
    let paths = [
        "/Applications/Firefox.app/Contents/MacOS/libnss3.dylib",
        "/opt/homebrew/lib/libnss3.dylib",
        "/usr/local/lib/libnss3.dylib",
    ];
    #[cfg(not(target_os = "macos"))]
    let paths = [
        "libnss3.so",
        "/usr/lib/firefox/libnss3.so",
        "/usr/lib64/firefox/libnss3.so",
    ];
    // SAFETY: NSS C signatures follow its public nss.h, pk11sdr.h and secitem.h.
    // The library stays loaded until all function pointers and allocated items are released.
    unsafe {
        // Firefox's macOS NSS resolves mozglue through @rpath. Load its installed
        // dependency first and keep it alive through NSS_Shutdown.
        #[cfg(target_os = "macos")]
        let _glue =
            libloading::Library::new("/Applications/Firefox.app/Contents/MacOS/libmozglue.dylib")
                .ok();
        let lib=paths.iter().find_map(|p|libloading::Library::new(p).ok()).ok_or_else(|| say("emission.firefox_no_nss", &[]))?;
        let init: libloading::Symbol<unsafe extern "C" fn(*const c_char) -> c_int> = lib
            .get(b"NSS_Init\0")
            .map_err(|_| say("emission.nss_missing", &[("part", "NSS_Init".into())]))?;
        let active: libloading::Symbol<unsafe extern "C" fn() -> c_int> = lib
            .get(b"NSS_IsInitialized\0")
            .map_err(|_| say("emission.nss_missing", &[("part", "NSS_IsInitialized".into())]))?;
        let shutdown: libloading::Symbol<unsafe extern "C" fn() -> c_int> = lib
            .get(b"NSS_Shutdown\0")
            .map_err(|_| say("emission.nss_missing", &[("part", "NSS_Shutdown".into())]))?;
        let decrypt: libloading::Symbol<
            unsafe extern "C" fn(*mut Item, *mut Item, *mut c_void) -> c_int,
        > = lib
            .get(b"PK11SDR_Decrypt\0")
            .map_err(|_| say("emission.nss_missing", &[("part", "NSS decryption".into())]))?;
        let free: libloading::Symbol<unsafe extern "C" fn(*mut Item, c_int)> = lib
            .get(b"SECITEM_ZfreeItem\0")
            .map_err(|_| say("emission.nss_missing", &[("part", "NSS item cleanup".into())]))?;
        if active() != 0 {
            return Err(
                say("emission.firefox_in_use", &[])
                    .into(),
            );
        }
        let folder = CString::new(format!("sql:{}", profile.display()))
            .map_err(|_| say("emission.firefox_bad_path", &[]))?;
        if init(folder.as_ptr()) != 0 {
            return Err(
                say("emission.firefox_not_unlocked", &[]),
            );
        }
        let result = (|| {
            let decode = |field: &str| -> Result<String, String> {
                let mut bytes = base64::engine::general_purpose::STANDARD
                    .decode(field)
                    .map_err(|_| say("emission.firefox_bad_login", &[]))?;
                let mut input = Item {
                    kind: 0,
                    data: bytes.as_mut_ptr(),
                    len: bytes
                        .len()
                        .try_into()
                        .map_err(|_| say("emission.firefox_too_large", &[]))?,
                };
                let mut output = Item {
                    kind: 0,
                    data: std::ptr::null_mut(),
                    len: 0,
                };
                let status = decrypt(&mut input, &mut output, std::ptr::null_mut());
                let text = if status != 0 {
                    Err(say("emission.firefox_locked", &[]))
                } else if output.data.is_null() {
                    Ok(String::new())
                } else {
                    std::str::from_utf8(std::slice::from_raw_parts(
                        output.data,
                        output.len as usize,
                    ))
                    .map(str::to_owned)
                    .map_err(|_| say("emission.firefox_bad_text", &[]))
                };
                free(&mut output, 0);
                text
            };
            let mut vault = passwords::Vault::new();
            for row in rows {
                let Some(site) = row["hostname"].as_str().and_then(passwords::origin) else {
                    continue;
                };
                let user = decode(
                    row["encryptedUsername"]
                        .as_str()
                        .ok_or_else(|| say("emission.firefox_no_user", &[]))?,
                )?;
                let password = decode(
                    row["encryptedPassword"]
                        .as_str()
                        .ok_or_else(|| say("emission.firefox_no_password", &[]))?,
                )?;
                vault.entry(site).or_default().insert(user, password);
            }
            Ok(vault)
        })();
        shutdown();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a generated synthetic NSS database"]
    fn decrypts_synthetic_firefox_passwords() {
        let path = std::env::var_os("EMISSION_NSS_FIXTURE")
            .expect("set EMISSION_NSS_FIXTURE to the generated fixture");
        let vault = firefox_passwords(Path::new(&path)).unwrap();
        assert_eq!(vault["https://example.test"]["demo"], "synthetic-password");
        assert_eq!(firefox_passwords(Path::new(&path)).unwrap().len(), 1);
    }
    #[test]
    fn discovers_named_browser_profiles_without_reading_credentials() {
        let home = tempfile::tempdir().unwrap();
        #[cfg(target_os = "macos")]
        let (chrome, firefox) = (
            home.path()
                .join("Library/Application Support/Google/Chrome"),
            home.path().join("Library/Application Support/Firefox"),
        );
        #[cfg(not(target_os = "macos"))]
        let (chrome, firefox) = (
            home.path().join(".config/google-chrome"),
            home.path().join(".mozilla/firefox"),
        );
        std::fs::create_dir_all(chrome.join("Default")).unwrap();
        std::fs::write(chrome.join("Default/Login Data"), b"not a database").unwrap();
        std::fs::write(
            chrome.join("Local State"),
            br#"{"profile":{"info_cache":{"Default":{"name":"Personal"}}}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(firefox.join("Profiles/test")).unwrap();
        std::fs::write(firefox.join("profiles.ini"),"[Profile0]\nName=Work\nIsRelative=1\nPath=Profiles/test\n[InstallABC]\nDefault=Profiles/test\n").unwrap();
        let profiles = discover_in(home.path());
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].label(), "Chrome — Personal");
        assert_eq!(profiles[1].label(), "Firefox — Work");
    }
    #[test]
    fn password_toggle_off_never_reads_password_database() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("logins.json"), b"invalid secret fixture").unwrap();
        let p = Profile {
            browser: "Firefox".into(),
            name: "test".into(),
            path: dir.path().into(),
            firefox: true,
        };
        assert!(prepare(&p, false).is_ok());
        assert!(prepare(&p, true).is_err());
    }
    #[test]
    fn chrome_passwords_are_read_only_and_https_only() {
        let dir = tempfile::tempdir().unwrap();
        let db = rusqlite::Connection::open(dir.path().join("Login Data")).unwrap();
        db.execute_batch("CREATE TABLE logins(origin_url TEXT,username_value TEXT,password_value BLOB,blacklisted_by_user INTEGER); INSERT INTO logins VALUES('https://example.test/login','demo',X'01',0),('http://example.test','skip',X'01',0);").unwrap();
        let vault = chromium_passwords(dir.path(), |_| Ok(b"synthetic".to_vec())).unwrap();
        assert_eq!(vault["https://example.test"]["demo"], "synthetic");
        assert_eq!(vault.len(), 1);
        assert_eq!(
            db.query_row("SELECT count(*) FROM logins", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
    }
}
