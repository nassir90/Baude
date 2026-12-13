//! Imports user-selected password CSV files into the profile's encrypted vault.
//! The native UI handles filling. Host, page IPC and bot APIs do not expose the vault.
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, OsRng, rand_core::RngCore},
};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
pub(crate) type Vault = BTreeMap<String, BTreeMap<String, String>>;
const FORMAT: &str = "Choose a Chrome or Firefox CSV with url, username and password columns";
const LOCKED: &str = "Could not unlock this profile’s password vault";
const LIMIT: u64 = 16 * 1024 * 1024;
pub const IMPORT: &str = "Import Chrome or Firefox passwords…";
pub const FILL: &str = "Fill saved password…";
pub const WARNING: &str =
    "The page and any bot controlling it can read filled passwords. Only fill on a site you trust.";

pub fn origin(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    (u.scheme() == "https"
        && u.host().is_some()
        && u.username().is_empty()
        && u.password().is_none())
    .then(|| u.origin().ascii_serialization())
}
fn parse(bytes: &[u8]) -> Result<(Vault, usize), String> {
    let mut csv = csv::Reader::from_reader(bytes);
    let headers = csv.headers().map_err(|_| FORMAT)?;
    let index = |key: &str| {
        headers
            .iter()
            .position(|v| v.trim().eq_ignore_ascii_case(key))
            .ok_or(FORMAT)
    };
    let (url, user, pass) = (index("url")?, index("username")?, index("password")?);
    let mut out = Vault::new();
    let mut skipped = 0;
    for row in csv.records() {
        let row = row.map_err(|_| FORMAT)?;
        if let Some(site) = origin(&row[url])
            && !row[pass].is_empty()
        {
            if out
                .entry(site)
                .or_default()
                .insert(row[user].into(), row[pass].into())
                .is_some()
            {
                skipped += 1
            }
        } else {
            skipped += 1
        }
    }
    Ok((out, skipped))
}

fn path(pid: &str) -> PathBuf {
    super::profiles::data_home().join("passwords").join(format!(
        "{}.vault",
        uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, pid.as_bytes())
    ))
}
pub fn forget(pid: &str) {
    let _ = fs::remove_file(path(pid));
}
#[cfg(target_os = "macos")]
fn key(pid: &str, create: bool) -> Result<Vec<u8>, String> {
    use security_framework::passwords::{get_generic_password, set_generic_password};
    let service = "dev.baude.Emission.passwords";
    match get_generic_password(service, pid) {
        Ok(bytes) => Ok(bytes),
        Err(e) if create && e.code() == -25300 => {
            let mut k = vec![0; 32];
            OsRng.fill_bytes(&mut k);
            set_generic_password(service, pid, &k).map_err(|_| LOCKED)?;
            Ok(k)
        }
        _ => Err(LOCKED.into()),
    }
}
#[cfg(target_os = "linux")]
fn key(pid: &str, create: bool) -> Result<Vec<u8>, String> {
    use std::process::{Command, Stdio};
    let attrs = ["application", "dev.baude.Emission", "profile", pid];
    let tool = "Install secret-tool and unlock your desktop keyring to use passwords";
    let out = Command::new("secret-tool")
        .arg("lookup")
        .args(attrs)
        .output()
        .map_err(|_| tool)?;
    if out.status.success() {
        return Ok(out.stdout.into_iter().take_while(|b| *b != b'\n').collect());
    }
    if !create || !out.stderr.is_empty() {
        return Err(LOCKED.into());
    }
    let k = uuid::Uuid::new_v4().simple().to_string().into_bytes();
    let mut child = Command::new("secret-tool")
        .args(["store", "--label=Emission passwords"])
        .args(attrs)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|_| tool)?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&k)
        .map_err(|_| LOCKED)?;
    if !child.wait().map_err(|_| LOCKED)?.success() {
        return Err(LOCKED.into());
    }
    Ok(k)
}
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn key(_: &str, _: bool) -> Result<Vec<u8>, String> {
    Err(LOCKED.into())
}

fn load(pid: &str, create: bool) -> Result<(Vault, Aes256Gcm), String> {
    let path = path(pid);
    let exists = path.try_exists().map_err(|_| LOCKED)?;
    if !exists && !create {
        return Err("No imported passwords in this profile".into());
    }
    let cipher = Aes256Gcm::new_from_slice(&key(pid, !exists)?).map_err(|_| LOCKED)?;
    if !exists {
        return Ok((Vault::new(), cipher));
    }
    let bytes = fs::read(path).map_err(|_| LOCKED)?;
    let (nonce, data) = bytes.split_at_checked(12).ok_or(LOCKED)?;
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce), data)
        .map_err(|_| LOCKED)?;
    Ok((serde_json::from_slice(&plain).map_err(|_| LOCKED)?, cipher))
}

pub fn import(pid: &str, file: &Path) -> Result<String, String> {
    let mut bytes = Vec::new();
    fs::File::open(file)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| "Cannot read the selected file")?;
    if bytes.len() as u64 > LIMIT {
        return Err("Choose an export smaller than 16 MiB".into());
    }
    let (add, skipped) = parse(&bytes)?;
    if add.is_empty() { return Err("No HTTPS passwords found in this export".into()); }
    let count = merge(pid, add)?;
    Ok(format!("Imported {count} passwords · {skipped} skipped. Delete the plaintext CSV when done."))
}

/// Save explicitly opted-in credentials to this profile's encrypted vault.
pub(crate) fn merge(pid: &str, add: Vault) -> Result<usize, String> {
    let count: usize = add.values().map(BTreeMap::len).sum();
    if count == 0 {
        return Ok(0);
    }
    static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITER.lock().map_err(|_| LOCKED)?;
    let (mut vault, cipher) = load(pid, true)?;
    for (site, accounts) in add {
        vault.entry(site).or_default().extend(accounts)
    }
    let mut nonce = [0; 12];
    OsRng.fill_bytes(&mut nonce);
    let encrypted = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            serde_json::to_vec(&vault).map_err(|_| LOCKED)?.as_slice(),
        )
        .map_err(|_| LOCKED)?;
    let path = path(pid);
    let dir = path.parent().unwrap();
    let save = "Cannot save passwords";
    fs::create_dir_all(dir).map_err(|_| save)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| save)?;
    tmp.write_all(&nonce)
        .and_then(|_| tmp.write_all(&encrypted))
        .map_err(|_| save)?;
    tmp.persist(path).map_err(|_| save)?;
    Ok(count)
}

pub struct Choices {
    pub site: String,
    accounts: Vec<(String, String)>,
}
impl Choices {
    pub fn labels(&self) -> Vec<String> {
        self.accounts
            .iter()
            .map(|(u, _)| {
                if u.is_empty() {
                    "Password only".into()
                } else {
                    format!("Fill {u}")
                }
            })
            .collect()
    }
    pub fn script(&self, index: usize) -> Option<String> {
        let (user, password) = self.accounts.get(index)?;
        let data = serde_json::to_string(&(&self.site, user, password)).ok()?;
        Some(format!(
            "const [site,user,password]={data};\n{}",
            include_str!("../../../../schema/emission/fill-password.js")
        ))
    }
}
pub fn choices(pid: &str, url: &str) -> Result<Choices, String> {
    let site = origin(url).ok_or("Open an HTTPS login page first")?;
    let accounts = load(pid, false)?
        .0
        .remove(&site)
        .ok_or("No password saved for this site")?
        .into_iter()
        .collect();
    Ok(Choices { site, accounts })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chrome_and_firefox() {
        let (v,n)=parse(b"\xef\xbb\xbfname,url,username,password,note\r\nx,https://EXAMPLE.org:443/a,alice,\"a,\"\"b\nc\",\r\nx,http://example.org,alice,x,").unwrap();
        assert_eq!(v["https://example.org"]["alice"], "a,\"b\nc");
        assert_eq!(n, 1);
        let (v,n)=parse(b"\"url\",\"username\",\"password\",\"httpRealm\"\nhttps://x.test:8888,u,old,\nhttps://x.test:8888,u,new,\nhttps://x.test:8888,b,x,").unwrap();
        assert_eq!(n, 1);
        assert_eq!(v["https://x.test:8888"]["u"], "new");
        assert_eq!(v["https://x.test:8888"].len(), 2);
        assert!(parse(b"url,password\nx,p").is_err());
        assert_eq!(origin("https://a.com@b.com"), None);
    }
}
