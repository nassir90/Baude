//! What the server keeps between runs, in one file only its user can read (`server.json` in its data folder):
//! accounts and their passwords' hashes, sign-ins, and the hosts paired with each account. Tokens are kept only
//! as hashes. Pairing codes live in memory alone: they last minutes.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::secret;

/// A sign-in lasts this long after it was last used.
pub const SIGN_IN_LASTS: Duration = Duration::from_secs(30 * 86400);
/// A pairing code can be used this long after it was made.
pub const CODE_LASTS: Duration = Duration::from_secs(baude_wire::constants::PAIR_S as u64);
/// An account's settings can be this long, written as JSON.
pub const SETTINGS_MOST: usize = 1 << 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    /// Argon2id, in the PHC string format.
    pub password: String,
    pub created: f64,
    /// Its apps' settings, as settings.json holds a machine's: theirs, passed on unread.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub settings: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignIn {
    pub account: String,
    pub token: String,
    pub created: f64,
    pub used: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Host {
    /// The host's id on this server.
    pub id: String,
    pub account: String,
    pub name: String,
    pub token: String,
    pub paired: f64,
    #[serde(default)]
    pub seen: Option<f64>,
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    accounts: Vec<Account>,
    #[serde(default)]
    sign_ins: Vec<SignIn>,
    #[serde(default)]
    hosts: Vec<Host>,
}

struct Code {
    account: String,
    made: Instant,
}

pub struct Store {
    file: Option<PathBuf>,
    data: Mutex<Data>,
    /// When the file was last read or written here: one changed since (by `baude-server account` while the
    /// server runs) is read again before anything else is done, so it's never written over.
    read_at: Mutex<Option<SystemTime>>,
    codes: Mutex<HashMap<String, Code>>,
}

#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("there is already an account called {0}")]
    Taken(String),
    #[error("there is no account called {0}")]
    NoAccount(String),
    #[error("an account's name is 1 to 64 letters, digits, dots, dashes or underscores")]
    BadName,
    #[error("a password needs at least 8 characters")]
    ShortPassword,
    #[error("an account's settings can't be longer than 1 MB")]
    LongSettings,
    #[error("that pairing code is wrong or has run out")]
    BadCode,
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

impl Store {
    /// The store in this folder, made if it isn't there.
    pub fn open(folder: &Path) -> io::Result<Self> {
        own_folder(folder)?;
        let file = folder.join("server.json");
        let data = read(&file)?;
        Ok(Self {
            read_at: Mutex::new(modified(&file)),
            file: Some(file),
            data: Mutex::new(data),
            codes: Mutex::default(),
        })
    }

    /// A store kept only in memory, for tests and fuzzing.
    pub fn in_memory() -> Self {
        Self {
            file: None,
            data: Mutex::default(),
            read_at: Mutex::default(),
            codes: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Data> {
        let mut data = self.data.lock().unwrap();
        if let Some(file) = &self.file {
            let mut read_at = self.read_at.lock().unwrap();
            let now = modified(file);
            if now != *read_at
                && let Ok(fresh) = read(file)
            {
                *data = fresh;
                *read_at = now;
            }
        }
        data
    }

    fn save(&self, data: &Data) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let mut bytes = serde_json::to_vec_pretty(data)?;
        bytes.push(b'\n');
        let fresh = file.with_extension("json.new");
        write_private(&fresh, &bytes)?;
        fs::rename(&fresh, file)?;
        *self.read_at.lock().unwrap() = modified(file);
        Ok(())
    }

    pub fn add_account(&self, name: &str, password: &str) -> Result<(), Refused> {
        if !valid_name(name) {
            return Err(Refused::BadName);
        }
        if password.chars().count() < 8 {
            return Err(Refused::ShortPassword);
        }
        let password = secret::hash_password(password).map_err(io::Error::other)?;
        let mut data = self.lock();
        if data.accounts.iter().any(|account| account.name == name) {
            return Err(Refused::Taken(name.into()));
        }
        data.accounts.push(Account {
            name: name.into(),
            password,
            created: now(),
            settings: Map::new(),
        });
        self.save(&data)?;
        Ok(())
    }

    /// A new password, which signs the account out everywhere.
    pub fn set_password(&self, name: &str, password: &str) -> Result<(), Refused> {
        if password.chars().count() < 8 {
            return Err(Refused::ShortPassword);
        }
        let password = secret::hash_password(password).map_err(io::Error::other)?;
        let mut data = self.lock();
        let account = data
            .accounts
            .iter_mut()
            .find(|account| account.name == name)
            .ok_or_else(|| Refused::NoAccount(name.into()))?;
        account.password = password;
        data.sign_ins.retain(|sign_in| sign_in.account != name);
        self.save(&data)?;
        Ok(())
    }

    /// The account gone, with its sign-ins and its hosts' pairings.
    pub fn remove_account(&self, name: &str) -> Result<(), Refused> {
        let mut data = self.lock();
        let before = data.accounts.len();
        data.accounts.retain(|account| account.name != name);
        if data.accounts.len() == before {
            return Err(Refused::NoAccount(name.into()));
        }
        data.sign_ins.retain(|sign_in| sign_in.account != name);
        data.hosts.retain(|host| host.account != name);
        self.save(&data)?;
        Ok(())
    }

    pub fn settings(&self, account: &str) -> Map<String, Value> {
        let data = self.lock();
        let account = data.accounts.iter().find(|a| a.name == account);
        account.map(|a| a.settings.clone()).unwrap_or_default()
    }

    /// These of the account's settings changed, the rest left as they are: null takes one away.
    pub fn change_settings(&self, name: &str, changed: Map<String, Value>) -> Result<(), Refused> {
        let mut data = self.lock();
        let account = data
            .accounts
            .iter_mut()
            .find(|account| account.name == name)
            .ok_or_else(|| Refused::NoAccount(name.into()))?;
        let mut settings = account.settings.clone();
        for (key, value) in changed {
            if value.is_null() {
                settings.remove(&key);
            } else {
                settings.insert(key, value);
            }
        }
        if serde_json::to_vec(&settings).map_err(io::Error::other)?.len() > SETTINGS_MOST {
            return Err(Refused::LongSettings);
        }
        account.settings = settings;
        self.save(&data)?;
        Ok(())
    }

    pub fn accounts(&self) -> Vec<String> {
        self.lock()
            .accounts
            .iter()
            .map(|account| account.name.clone())
            .collect()
    }

    /// A new sign-in's token if the password is right.
    pub fn sign_in(&self, name: &str, password: &str) -> Option<String> {
        let kept = self
            .lock()
            .accounts
            .iter()
            .find(|account| account.name == name)
            .map(|account| account.password.clone());
        let Some(kept) = kept else {
            secret::verify_nothing(password);
            return None;
        };
        if !secret::verify_password(password, &kept) {
            return None;
        }
        let token = secret::token();
        let mut data = self.lock();
        let now = now();
        data.sign_ins
            .retain(|sign_in| now - sign_in.used < SIGN_IN_LASTS.as_secs_f64());
        data.sign_ins.push(SignIn {
            account: name.into(),
            token: secret::hash(&token),
            created: now,
            used: now,
        });
        self.save(&data).ok()?;
        Some(token)
    }

    /// The account a sign-in's token is for, while it lasts.
    pub fn signed_in(&self, token: &str) -> Option<String> {
        let hash = secret::hash(token);
        let mut data = self.lock();
        let now = now();
        let sign_in = data
            .sign_ins
            .iter_mut()
            .find(|sign_in| sign_in.token == hash)?;
        if now - sign_in.used > SIGN_IN_LASTS.as_secs_f64() {
            return None;
        }
        // Kept fresh at most hourly, so a busy page doesn't rewrite the file on every request.
        let stale = now - sign_in.used > 3600.0;
        sign_in.used = now;
        let account = sign_in.account.clone();
        if stale {
            let _ = self.save(&data);
        }
        Some(account)
    }

    pub fn sign_out(&self, token: &str) {
        let hash = secret::hash(token);
        let mut data = self.lock();
        data.sign_ins.retain(|sign_in| sign_in.token != hash);
        let _ = self.save(&data);
    }

    /// A pairing code for a host to join this account with.
    pub fn pairing_code(&self, account: &str) -> String {
        let code = secret::code();
        let mut codes = self.codes.lock().unwrap();
        codes.retain(|_, code| code.made.elapsed() < CODE_LASTS);
        codes.insert(
            code.clone(),
            Code {
                account: account.into(),
                made: Instant::now(),
            },
        );
        code
    }

    /// A host paired with the code's account under this name: its record, and the token it dials in with.
    pub fn pair(&self, code: &str, name: &str) -> Result<(Host, String), Refused> {
        let code = self
            .codes
            .lock()
            .unwrap()
            .remove(&secret::normal_code(code))
            .filter(|code| code.made.elapsed() < CODE_LASTS)
            .ok_or(Refused::BadCode)?;
        let token = secret::token();
        let name: String = name.trim().chars().take(120).collect();
        let host = Host {
            id: secret::id(),
            account: code.account,
            name: if name.is_empty() { "Host".into() } else { name },
            token: secret::hash(&token),
            paired: now(),
            seen: None,
        };
        let mut data = self.lock();
        data.hosts.push(host.clone());
        self.save(&data)?;
        Ok((host, token))
    }

    /// The host a token dials in as.
    pub fn host_by_token(&self, token: &str) -> Option<Host> {
        let hash = secret::hash(token);
        self.lock()
            .hosts
            .iter()
            .find(|host| host.token == hash)
            .cloned()
    }

    pub fn hosts(&self, account: &str) -> Vec<Host> {
        self.lock()
            .hosts
            .iter()
            .filter(|host| host.account == account)
            .cloned()
            .collect()
    }

    pub fn host(&self, account: &str, id: &str) -> Option<Host> {
        self.lock()
            .hosts
            .iter()
            .find(|host| host.account == account && host.id == id)
            .cloned()
    }

    /// The host unpaired: its token stops working. True if the account had it.
    pub fn unpair(&self, account: &str, id: &str) -> io::Result<bool> {
        let mut data = self.lock();
        let before = data.hosts.len();
        data.hosts
            .retain(|host| !(host.account == account && host.id == id));
        let gone = data.hosts.len() != before;
        if gone {
            self.save(&data)?;
        }
        Ok(gone)
    }

    /// The host was dialled in until now.
    pub fn seen(&self, id: &str) {
        let mut data = self.lock();
        if let Some(host) = data.hosts.iter_mut().find(|host| host.id == id) {
            host.seen = Some(now());
            let _ = self.save(&data);
        }
    }
}

fn read(file: &Path) -> io::Result<Data> {
    match fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Data::default()),
        Err(error) => Err(error),
    }
}

fn modified(file: &Path) -> Option<SystemTime> {
    fs::metadata(file).and_then(|meta| meta.modified()).ok()
}

fn own_folder(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    fs::create_dir_all(folder)
}

pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
