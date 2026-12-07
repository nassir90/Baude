//! Claude, Codex and Antigravity subscription accounts kept on a host (Settings → Subscriptions), as Python's
//! baudelib/accounts.py keeps them: profiles.sqlite in $XDG_CONFIG_HOME/baude/accounts (0600 in a 0700 folder), the same
//! tables and rows, so a host can be swapped either way on the same files. A Claude account is a config folder of its
//! own (kind "folder") or a token (kind "token"); a Codex account a CODEX_HOME (kind "profile"); an Antigravity
//! account an isolated Gemini folder. Errors that the apps show are copy keys (Error::Say), said by the caller.

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env, fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

pub const PROVIDERS: [&str; 3] = ["claude", "codex", "antigravity"];
/// The usage key of Codex's CLI's own sign-in (Claude's is "", an account's its id).
pub const CODEX_CLI: &str = "codex";
pub const ANTIGRAVITY_CLI: &str = "antigravity";
/// A setup token's start; any other Claude credential is sent to claude as an API key.
pub const SETUP_TOKEN: &str = "sk-ant-oat";
pub const CLAUDE_KEYS: [&str; 9] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
    "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];
pub const FOLDER_KEYS: [&str; 2] = ["CLAUDE_CONFIG_DIR", "CLAUDE_SECURESTORAGE_CONFIG_DIR"];
pub const CODEX_KEYS: [&str; 4] = [
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "OPENAI_BASE_URL",
];
/// What a folder account's folder shares with the host's own Claude folder.
pub const SHARED: [&str; 8] = [
    "projects",
    "CLAUDE.md",
    "commands",
    "agents",
    "skills",
    "plugins",
    "hooks",
    "output-styles",
];
/// Claude's limits that are the whole subscription's.
pub const WHOLE_WINDOWS: [&str; 2] = ["five_hour", "seven_day"];
const FAMILIES: [&str; 2] = ["gemini", "claude_gpt"];

#[derive(Debug)]
pub enum Error {
    /// A copy key (schema/copy's "group.key"), the apps' words for it.
    Say(&'static str),
    /// An OS error, as Python's OSError says it.
    Os(std::io::Error),
    Sql(rusqlite::Error),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Os(e)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sql(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn home() -> PathBuf {
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .unwrap_or_default()
}

fn expanduser(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None if path == "~" => home(),
        None => PathBuf::from(path),
    }
}

/// $XDG_CONFIG_HOME/baude/accounts (settings.json's folder's accounts; `%LOCALAPPDATA%\Baude\accounts` on Windows).
pub fn root() -> PathBuf {
    if let Some(dir) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("baude/accounts");
    }
    #[cfg(windows)]
    {
        let base = env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::data_local_dir)
            .unwrap_or_else(home);
        return base.join("Baude").join("accounts");
    }
    #[cfg(not(windows))]
    {
        home().join(".config").join("baude/accounts")
    }
}

fn mkdir_private(path: &Path, recursive: bool) -> std::io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(recursive);
    #[cfg(unix)]
    b.mode(0o700);
    b.create(path)
}

fn open_private(opts: &mut fs::OpenOptions) -> &mut fs::OpenOptions {
    #[cfg(unix)]
    opts.mode(0o600);
    opts
}

fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
    Ok(())
}

fn path() -> PathBuf {
    root().join("profiles.sqlite")
}

/// The database, made (owner-only) if it isn't there, its tables with it.
fn database() -> Result<Connection> {
    let folder = root();
    mkdir_private(&folder, true)?;
    set_mode(&folder, 0o700)?;
    let p = path();
    open_private(fs::OpenOptions::new().create(true).append(true)).open(&p)?;
    set_mode(&p, 0o600)?;
    let db = Connection::open(&p)?;
    db.execute_batch(
        "BEGIN;
        CREATE TABLE IF NOT EXISTS profiles (id TEXT PRIMARY KEY, provider TEXT, name TEXT, credential TEXT, kind TEXT, UNIQUE(provider, name));
        CREATE TABLE IF NOT EXISTS defaults (provider TEXT PRIMARY KEY, profile TEXT);
        CREATE TABLE IF NOT EXISTS sessions (session TEXT PRIMARY KEY, profile TEXT);
        CREATE TABLE IF NOT EXISTS switches (key TEXT PRIMARY KEY, disabled INTEGER, auto INTEGER);
        CREATE TABLE IF NOT EXISTS resumes (key TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS autooff (key TEXT PRIMARY KEY, until REAL);
        CREATE TABLE IF NOT EXISTS antigravity_usage (session TEXT, profile TEXT, used INTEGER, size INTEGER, cost REAL, currency TEXT, seen REAL, PRIMARY KEY (profile, session));
        COMMIT;",
    )?;
    Ok(db)
}

/// What the file holds now, read only if it's there (a read never makes it).
#[derive(Default)]
struct Known {
    accounts: Vec<Value>,
    sessions: HashMap<String, String>,
    folders: BTreeMap<String, String>,
    switches: BTreeMap<String, (bool, bool)>,
    resumes: BTreeSet<String>,
    autooff: BTreeMap<String, Option<f64>>,
}

/// The last read of the file, by its mtime: read again only when it changes (as Python's _cache).
static KNOWN: std::sync::Mutex<Option<(i128, std::sync::Arc<Known>)>> = std::sync::Mutex::new(None);

fn known() -> std::sync::Arc<Known> {
    let Ok(st) = fs::metadata(path()) else {
        return Default::default();
    };
    let stamp = st
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as i128);
    if let Some((at, k)) = KNOWN.lock().unwrap().as_ref()
        && *at == stamp
    {
        return k.clone();
    }
    let k = std::sync::Arc::new(read_known());
    *KNOWN.lock().unwrap() = Some((stamp, k.clone()));
    k
}

fn read_known() -> Known {
    let read = || -> Result<Known> {
        let db = database()?;
        let mut k = Known::default();
        let mut q = db.prepare("SELECT id,provider,name,kind,credential FROM profiles")?;
        let rows = q.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        for row in rows {
            let (id, provider, name, kind, credential) = row?;
            if kind.as_deref() == Some("folder") {
                k.folders.insert(id.clone(), credential.unwrap_or_default());
            }
            k.accounts
                .push(json!({"id": id, "provider": provider, "name": name, "kind": kind}));
        }
        let mut q = db.prepare("SELECT session,profile FROM sessions")?;
        for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (s, p) = row?;
            k.sessions.insert(s, p);
        }
        let mut q = db.prepare("SELECT key,disabled,auto FROM switches")?;
        for row in q.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, Option<i64>>(2)?,
            ))
        })? {
            let (key, d, a) = row?;
            k.switches
                .insert(key, (d.unwrap_or(0) != 0, a.unwrap_or(0) != 0));
        }
        let mut q = db.prepare("SELECT key FROM resumes")?;
        for row in q.query_map([], |r| r.get::<_, String>(0))? {
            k.resumes.insert(row?);
        }
        let mut q = db.prepare("SELECT key,until FROM autooff")?;
        for row in q.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?))
        })? {
            let (key, until) = row?;
            k.autooff.insert(key, until);
        }
        Ok(k)
    };
    read().unwrap_or_default()
}

fn provider_index(p: &str) -> usize {
    PROVIDERS
        .iter()
        .position(|x| *x == p)
        .unwrap_or(PROVIDERS.len())
}

/// Every account here, by provider then name: [{id, provider, name, kind}].
pub fn listing() -> Vec<Value> {
    let mut out = known().accounts.clone();
    out.sort_by_key(|a| {
        (
            provider_index(a["provider"].as_str().unwrap_or_default()),
            a["name"].as_str().unwrap_or_default().to_lowercase(),
        )
    });
    out
}

/// An account by its id, or None ("": the CLI's own sign-in, or one removed).
pub fn account(profile: &str) -> Option<Value> {
    if profile.is_empty() {
        return None;
    }
    known()
        .accounts
        .iter()
        .find(|a| a["id"] == profile)
        .cloned()
}

fn account_provider(profile: &str) -> Option<String> {
    account(profile).and_then(|a| a["provider"].as_str().map(str::to_owned))
}

fn account_kind(profile: &str) -> Option<String> {
    account(profile).and_then(|a| a["kind"].as_str().map(str::to_owned))
}

/// The account a new chat on provider's models takes here ("": the CLI's own sign-in).
pub fn selected(provider: &str) -> String {
    if !path().exists() {
        return String::new();
    }
    database()
        .ok()
        .and_then(|db| {
            db.query_row(
                "SELECT profile FROM defaults WHERE provider=?",
                [provider],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten()
        })
        .unwrap_or_default()
}

pub fn defaults() -> Value {
    json!({"claude": selected("claude"), "codex": selected("codex"), "antigravity": selected("antigravity")})
}

/// A chat's provider picker's pick kept as the one a new chat on provider's models takes.
pub fn select(provider: &str, profile: &str) -> Result<()> {
    let db = database()?;
    if !profile.is_empty()
        && db
            .query_row(
                "SELECT 1 FROM profiles WHERE provider=? AND id=?",
                [provider, profile],
                |_| Ok(()),
            )
            .optional()?
            .is_none()
    {
        return Err(Error::Say("subscriptions.gone"));
    }
    db.execute(
        "INSERT OR REPLACE INTO defaults VALUES (?,?)",
        [provider, profile],
    )?;
    Ok(())
}

/// Each subscription's switches by usage key, (disabled, auto_disable), for those with either on.
pub fn switches() -> BTreeMap<String, (bool, bool)> {
    known()
        .switches
        .iter()
        .filter(|(_, (d, a))| *d || *a)
        .map(|(k, v)| (k.clone(), *v))
        .collect()
}

pub fn disabled(key: &str) -> bool {
    switches().get(key).is_some_and(|s| s.0)
}

/// The usage keys of every subscription that resumes its chats as a usage limit resets.
pub fn auto_resume() -> BTreeSet<String> {
    known().resumes.clone()
}

pub fn set_auto_resume(key: &str, on: bool) -> Result<()> {
    check_key(key)?;
    let db = database()?;
    if on {
        db.execute("INSERT OR REPLACE INTO resumes VALUES (?)", [key])?;
    } else {
        db.execute("DELETE FROM resumes WHERE key=?", [key])?;
    }
    Ok(())
}

/// Subscriptions disabled by themselves as they were exhausted, and not enabled since: key -> until.
pub fn auto_off() -> BTreeMap<String, Option<f64>> {
    let k = known();
    k.autooff
        .iter()
        .filter(|(key, _)| k.switches.get(*key).is_some_and(|s| s.0))
        .map(|(key, until)| (key.clone(), *until))
        .collect()
}

pub fn mark_auto_off(key: &str, until: Option<f64>) -> Result<()> {
    database()?.execute(
        "INSERT OR REPLACE INTO autooff VALUES (?,?)",
        params![key, until],
    )?;
    Ok(())
}

/// A usage key that names a subscription here.
pub fn check_key(key: &str) -> Result<&str> {
    if key.is_empty() || key == CODEX_CLI || key == ANTIGRAVITY_CLI || account(key).is_some() {
        Ok(key)
    } else {
        Err(Error::Say("subscriptions.gone"))
    }
}

/// A subscription's disabled or auto-disable switch turned on or off (None: as it is).
pub fn set_switch(key: &str, disabled: Option<bool>, auto_disable: Option<bool>) -> Result<()> {
    check_key(key)?;
    let was = switches().get(key).copied().unwrap_or((false, false));
    let now = (disabled.unwrap_or(was.0), auto_disable.unwrap_or(was.1));
    let db = database()?;
    if now.0 || now.1 {
        db.execute(
            "INSERT OR REPLACE INTO switches VALUES (?,?,?)",
            params![key, now.0 as i64, now.1 as i64],
        )?;
    } else {
        db.execute("DELETE FROM switches WHERE key=?", [key])?;
    }
    if disabled.is_some() {
        db.execute("DELETE FROM autooff WHERE key=?", [key])?;
    }
    Ok(())
}

/// A subscription seen exhausted: disabled if its auto-disable switch is on and it isn't already. Whether it was now.
pub fn exhausted(key: &str, until: Option<f64>) -> bool {
    if !path().exists() {
        return false;
    }
    match switches().get(key) {
        Some((false, true)) => {}
        _ => return false,
    }
    set_switch(key, Some(true), None).is_ok() && mark_auto_off(key, until).is_ok()
}

/// Which quota family a model draws from on provider: "gemini" or "claude_gpt" for Antigravity, else None.
pub fn model_family(provider: &str, model: Option<&str>) -> Option<&'static str> {
    let model = model?;
    if provider != "antigravity" {
        return None;
    }
    let low = model.to_lowercase();
    if low.contains("gemini") {
        return Some("gemini");
    }
    let o_series = {
        let b = low.as_bytes();
        (0..b.len()).any(|i| {
            (i == 0 || b"/:_-".contains(&b[i - 1]))
                && b[i] == b'o'
                && b.get(i + 1).is_some_and(|c| b"134".contains(c))
                && b.get(i + 2)
                    .is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_'))
        })
    };
    if ["claude", "gpt", "opus", "sonnet", "haiku", "fable"]
        .iter()
        .any(|t| low.contains(t))
        || o_series
    {
        return Some("claude_gpt");
    }
    None
}

/// A limit: (its key, percent used, when it resets in seconds since 1970).
pub type Limit = (String, f64, Option<f64>);

fn spent_windows(limits: &[Limit], provider: &str, model: Option<&str>) -> Vec<Limit> {
    let rows: Vec<&Limit> = limits
        .iter()
        .filter(|(k, _, _)| !k.contains("overage"))
        .collect();
    let full = |r: &&Limit| r.1 >= 100.0;
    match provider {
        "claude" => rows
            .into_iter()
            .filter(|r| full(r) && WHOLE_WINDOWS.contains(&r.0.as_str()))
            .cloned()
            .collect(),
        "antigravity" => {
            if let Some(fam) = model_family("antigravity", model) {
                return rows
                    .into_iter()
                    .filter(|r| full(r) && r.0.starts_with(&format!("{fam}_")))
                    .cloned()
                    .collect();
            }
            let present: Vec<Vec<&Limit>> = FAMILIES
                .iter()
                .map(|f| {
                    rows.iter()
                        .copied()
                        .filter(|r| r.0.starts_with(&format!("{f}_")))
                        .collect::<Vec<_>>()
                })
                .filter(|rs| !rs.is_empty())
                .collect();
            if !present.is_empty() {
                if present.iter().all(|rs| rs.iter().any(full)) {
                    return present
                        .into_iter()
                        .flatten()
                        .filter(full)
                        .cloned()
                        .collect();
                }
                return vec![];
            }
            rows.into_iter().filter(full).cloned().collect()
        }
        _ => rows.into_iter().filter(full).cloned().collect(),
    }
}

pub fn limits_exhausted(limits: &[Limit], provider: &str, model: Option<&str>) -> bool {
    !spent_windows(limits, provider, model).is_empty()
}

/// When the used-up windows are all reset (the latest of them), or None where none says.
pub fn limits_reset(limits: &[Limit], provider: &str, model: Option<&str>) -> Option<f64> {
    spent_windows(limits, provider, model)
        .into_iter()
        .filter_map(|r| r.2)
        .reduce(f64::max)
}

/// The provider a usage key's subscription is of.
pub fn key_provider(key: &str) -> String {
    if key == CODEX_CLI {
        return "codex".into();
    }
    if key == ANTIGRAVITY_CLI {
        return "antigravity".into();
    }
    account_provider(key).unwrap_or_else(|| "claude".into())
}

/// What a subscription's usage is kept and said under.
pub fn usage_key(provider: &str, profile: &str) -> String {
    if !profile.is_empty() {
        return profile.into();
    }
    match provider {
        "claude" => String::new(),
        "antigravity" => ANTIGRAVITY_CLI.into(),
        _ => CODEX_CLI.into(),
    }
}

pub fn is_api_key(token: &str) -> bool {
    !token.starts_with(SETUP_TOKEN)
}

/// A Claude setup token or Anthropic API key as pasted, trimmed.
pub fn check_token(token: Option<&str>) -> Result<String> {
    let token = token.unwrap_or_default().trim();
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return Err(Error::Say("subscriptions.enter_token"));
    }
    Ok(token.into())
}

pub fn check_openai_key(key: Option<&str>) -> Result<String> {
    let key = key.unwrap_or_default().trim();
    if key.is_empty() || key.chars().any(char::is_whitespace) {
        return Err(Error::Say("subscriptions.enter_openai_key"));
    }
    Ok(key.into())
}

/// A new account's name, trimmed; an error if it's empty or taken.
pub fn check_name(provider: &str, name: Option<&str>) -> Result<String> {
    let name = name.unwrap_or_default().trim();
    if !PROVIDERS.contains(&provider) || name.is_empty() {
        return Err(Error::Say("subscriptions.enter_name"));
    }
    if listing()
        .iter()
        .any(|a| a["provider"] == provider && a["name"] == name)
    {
        return Err(Error::Say("subscriptions.name_in_use"));
    }
    Ok(name.into())
}

fn is_unique(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation)
}

/// A new account: its id (a new uuid's hex unless profile's given).
pub fn add(
    provider: &str,
    name: Option<&str>,
    credential: &str,
    kind: Option<&str>,
    profile: Option<&str>,
) -> Result<String> {
    let name = name.unwrap_or_default().trim();
    if !PROVIDERS.contains(&provider) || name.is_empty() {
        return Err(Error::Say("subscriptions.enter_name"));
    }
    if credential.is_empty() {
        return Err(Error::Say("subscriptions.enter_token"));
    }
    let kind = kind.unwrap_or(if provider == "claude" {
        "token"
    } else {
        "profile"
    });
    let profile = profile.map_or_else(|| uuid::Uuid::new_v4().simple().to_string(), str::to_owned);
    match database()?.execute(
        "INSERT INTO profiles VALUES (?,?,?,?,?)",
        params![profile, provider, name, credential, kind],
    ) {
        Err(e) if is_unique(&e) => Err(Error::Say("subscriptions.name_in_use")),
        Err(e) => Err(e.into()),
        Ok(_) => Ok(profile),
    }
}

/// A folder of root()'s, made owner-only with prefix and a random suffix (Python's tempfile.mkdtemp).
pub fn make_folder(prefix: &str) -> Result<PathBuf> {
    mkdir_private(&root(), true)?;
    for _ in 0..100 {
        let suffix: String = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
        let dir = root().join(format!("{prefix}{suffix}"));
        match mkdir_private(&dir, false) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Os(std::io::Error::from(
        std::io::ErrorKind::AlreadyExists,
    )))
}

/// A new Codex account signed in with an OpenAI API key: its own CODEX_HOME with auth.json as `codex login
/// --with-api-key` writes it. Its id.
pub fn add_codex_key(name: Option<&str>, key: Option<&str>) -> Result<String> {
    let name = check_name("codex", name)?;
    let key = check_openai_key(key)?;
    let home = make_folder("codex-")?;
    let made = (|| -> Result<String> {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(home.join("config.toml"))
            .and_then(|mut f| {
                std::io::Write::write_all(&mut f, b"cli_auth_credentials_store = \"file\"\n")
            })?;
        let auth = format!(
            "{{\n  \"auth_mode\": \"apikey\",\n  \"OPENAI_API_KEY\": {}\n}}",
            py_json_string(&key)
        );
        open_private(fs::OpenOptions::new().write(true).create_new(true))
            .open(home.join("auth.json"))
            .and_then(|mut f| std::io::Write::write_all(&mut f, auth.as_bytes()))?;
        add("codex", Some(&name), &home.to_string_lossy(), None, None)
    })();
    if made.is_err() {
        let _ = fs::remove_dir_all(&home);
    }
    made
}

/// A string as Python's json.dumps writes it (ASCII, escapes).
fn py_json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn rename(profile: &str, name: Option<&str>) -> Result<()> {
    let name = name.unwrap_or_default().trim();
    if name.is_empty() {
        return Err(Error::Say("subscriptions.enter_name"));
    }
    match database()?.execute("UPDATE profiles SET name=? WHERE id=?", [name, profile]) {
        Ok(0) => Err(Error::Say("subscriptions.gone")),
        Ok(_) => Ok(()),
        Err(e) if is_unique(&e) => Err(Error::Say("subscriptions.name_in_use")),
        Err(e) => Err(e.into()),
    }
}

/// A Claude token account's token replaced.
pub fn replace_token(profile: &str, token: Option<&str>) -> Result<()> {
    let token = check_token(token)?;
    let n = database()?.execute(
        "UPDATE profiles SET credential=? WHERE id=? AND provider='claude' AND kind='token'",
        [token.as_str(), profile],
    )?;
    if n == 0 {
        return Err(Error::Say("subscriptions.gone"));
    }
    Ok(())
}

/// An account gone from the file: (its provider, credential, kind), for the caller to sign out of and remove a
/// folder made here for it (removable says whether it was made here).
pub fn remove(profile: &str) -> Result<(String, String, String)> {
    let db = database()?;
    let row = db
        .query_row(
            "SELECT provider,credential,kind FROM profiles WHERE id=?",
            [profile],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                ))
            },
        )
        .optional()?
        .ok_or(Error::Say("subscriptions.gone"))?;
    for q in [
        "DELETE FROM profiles WHERE id=?",
        "DELETE FROM defaults WHERE profile=?",
        "DELETE FROM switches WHERE key=?",
        "DELETE FROM resumes WHERE key=?",
        "DELETE FROM autooff WHERE key=?",
        "DELETE FROM antigravity_usage WHERE profile=?",
    ] {
        db.execute(q, [profile])?;
    }
    Ok(row)
}

/// Whether a removed account's folder was made here (and so goes with it): not a token, and in root().
pub fn made_here(kind: &str, folder: &str) -> bool {
    kind != "token" && Path::new(folder).parent() == Some(root().as_path())
}

fn credential_where(query: &str, profile: &str) -> Result<String> {
    database()?
        .query_row(query, [profile], |r| r.get::<_, Option<String>>(0))
        .optional()?
        .flatten()
        .ok_or(Error::Say("subscriptions.gone"))
}

pub fn claude_folder(profile: &str) -> Result<String> {
    credential_where(
        "SELECT credential FROM profiles WHERE id=? AND provider='claude' AND kind='folder'",
        profile,
    )
}

pub fn codex_home(profile: &str) -> Result<String> {
    credential_where(
        "SELECT credential FROM profiles WHERE id=? AND provider='codex'",
        profile,
    )
}

pub fn antigravity_home(profile: &str) -> Result<String> {
    credential_where(
        "SELECT credential FROM profiles WHERE id=? AND provider='antigravity'",
        profile,
    )
}

/// An account's credential (a token, a folder); its absence is an OSError a chat says as it starts.
pub fn credential(provider: &str, profile: &str) -> Result<String> {
    let db = database()?;
    db.query_row(
        "SELECT credential FROM profiles WHERE provider=? AND id=?",
        [provider, profile],
        |r| r.get::<_, Option<String>>(0),
    )
    .optional()?
    .flatten()
    .ok_or(Error::Say("subscriptions.session_account_gone"))
}

/// Whether an account is signed in with an API key (paid per use).
pub fn api_key(profile: &str) -> bool {
    let Some(a) = account(profile) else {
        return false;
    };
    let provider = a["provider"].as_str().unwrap_or_default();
    let Ok(credential) = credential(provider, profile) else {
        return false;
    };
    if provider == "claude" {
        return a["kind"] == "token" && is_api_key(&credential);
    }
    let auth: Value = fs::read(Path::new(&credential).join("auth.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    auth.is_object()
        && (auth["auth_mode"] == "apikey"
            || truthy(&auth["OPENAI_API_KEY"]) && !truthy(&auth["tokens"]))
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
    }
}

/// The host's own Claude Code config file.
pub fn host_claude_json() -> PathBuf {
    match env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir).join(".claude.json"),
        None => home().join(".claude.json"),
    }
}

/// The host's own Claude folder (projects_dir's parent).
pub fn claude_home() -> PathBuf {
    env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".claude"))
}

fn real(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_owned())
}

/// A folder made here given settings of its own: a copy of the host's settings.json, and a .claude.json with the
/// host's user MCP servers.
pub fn own_settings(folder: &Path) {
    let mine = folder.join("settings.json");
    let theirs = claude_home().join("settings.json");
    if fs::symlink_metadata(&mine).is_ok_and(|m| m.file_type().is_symlink()) {
        let _ = fs::remove_file(&mine);
    }
    if fs::symlink_metadata(&mine).is_err() && theirs.is_file() && fs::copy(&theirs, &mine).is_ok()
    {
        let _ = set_mode(&mine, 0o600);
    }
    let config = folder.join(".claude.json");
    if fs::symlink_metadata(&config).is_ok() {
        return;
    }
    let kept: Value = fs::read(host_claude_json())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    if let Some(servers) = kept
        .get("mcpServers")
        .filter(|s| s.as_object().is_some_and(|o| !o.is_empty()))
    {
        let text = indent2(&json!({"mcpServers": servers}));
        let _ = open_private(fs::OpenOptions::new().write(true).create_new(true))
            .open(&config)
            .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()));
    }
}

/// JSON as Python's json.dumps(value, indent=2) writes it (ASCII escapes).
fn indent2(v: &Value) -> String {
    fn go(v: &Value, depth: usize, out: &mut String) {
        let pad = |d: usize| "  ".repeat(d);
        match v {
            Value::Object(o) if !o.is_empty() => {
                out.push_str("{\n");
                for (i, (k, x)) in o.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    out.push_str(&py_json_string(k));
                    out.push_str(": ");
                    go(x, depth + 1, out);
                    out.push_str(if i + 1 < o.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad(depth));
                out.push('}');
            }
            Value::Array(a) if !a.is_empty() => {
                out.push_str("[\n");
                for (i, x) in a.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    go(x, depth + 1, out);
                    out.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad(depth));
                out.push(']');
            }
            Value::String(s) => out.push_str(&py_json_string(s)),
            Value::Bool(true) => out.push_str("true"),
            Value::Bool(false) => out.push_str("false"),
            Value::Null => out.push_str("null"),
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    go(v, 0, &mut out);
    out
}

/// A folder account's folder given links to what it shares with the host's own Claude folder.
pub fn share(folder: &Path) {
    let home = claude_home();
    for name in SHARED {
        let (mine, theirs) = (folder.join(name), home.join(name));
        if fs::symlink_metadata(&mine).is_ok() || real(&theirs) == real(&mine) {
            continue;
        }
        if name == "projects" {
            let _ = fs::create_dir_all(&theirs);
        } else if fs::symlink_metadata(&theirs).is_err() {
            continue;
        }
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(&theirs, &mine);
        #[cfg(windows)]
        let _ = if theirs.is_dir() {
            std::os::windows::fs::symlink_dir(&theirs, &mine)
        } else {
            std::os::windows::fs::symlink_file(&theirs, &mine)
        };
    }
    if folder.parent() == Some(root().as_path())
        && fs::symlink_metadata(folder.join("settings.json"))
            .is_ok_and(|m| m.file_type().is_symlink())
    {
        own_settings(folder);
    }
}

/// The folder a new folder account signs in to: made here, owner-only, set up as folder_env does.
pub fn new_claude_folder(profile: &str) -> Result<PathBuf> {
    mkdir_private(&root(), true)?;
    let folder = root().join(format!("claude-{profile}"));
    mkdir_private(&folder, false)?;
    share(&folder);
    own_settings(&folder);
    Ok(folder)
}

/// env for a claude run with a folder account's folder.
pub fn folder_env(env: &BTreeMap<String, String>, folder: &str) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = env
        .iter()
        .filter(|(k, _)| !CLAUDE_KEYS.contains(&k.as_str()) && !FOLDER_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    out.insert("CLAUDE_CONFIG_DIR".into(), folder.into());
    out
}

/// Folder accounts' folders that keep chats of their own: their projects folders.
pub fn claude_folders() -> Vec<PathBuf> {
    known()
        .folders
        .values()
        .map(|f| Path::new(f).join("projects"))
        .filter(|p| {
            p.is_dir() && !fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
        })
        .collect()
}

/// env for a Codex or Antigravity run under an account (None: the default): its CODEX_HOME, nothing that would
/// sign it in otherwise. An account with no sign-in in its folder is an error the chat says.
pub fn codex_environment(
    env: &BTreeMap<String, String>,
    profile: Option<&str>,
) -> Result<BTreeMap<String, String>> {
    let profile = profile.map_or_else(|| selected("codex"), str::to_owned);
    if profile.is_empty() {
        return Ok(env.clone());
    }
    let home = credential("codex", &profile)?;
    if !Path::new(&home).join("auth.json").is_file() {
        return Err(Error::Say("subscriptions.codex_signed_out"));
    }
    let mut out: BTreeMap<String, String> = env
        .iter()
        .filter(|(k, _)| !CODEX_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    out.insert("CODEX_HOME".into(), home);
    Ok(out)
}

/// What a claude run under a Claude account needs: its env, and the token to give it on a pipe (with the variable
/// naming the pipe's descriptor), where it's a token account's.
pub struct ClaudeLaunch {
    pub env: BTreeMap<String, String>,
    /// (the variable claude reads the descriptor's number from, the token)
    pub token: Option<(&'static str, String)>,
}

pub fn claude_launch(env: &BTreeMap<String, String>, profile: &str) -> Result<ClaudeLaunch> {
    if profile.is_empty() {
        return Ok(ClaudeLaunch {
            env: env.clone(),
            token: None,
        });
    }
    let token = credential("claude", profile)?;
    if account_kind(profile).as_deref() == Some("folder") {
        share(Path::new(&token));
        return Ok(ClaudeLaunch {
            env: folder_env(env, &token),
            token: None,
        });
    }
    let env = env
        .iter()
        .filter(|(k, _)| !CLAUDE_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let var = if is_api_key(&token) {
        "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR"
    } else {
        "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR"
    };
    Ok(ClaudeLaunch {
        env,
        token: Some((var, token)),
    })
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// The latest ACP context and cumulative cost of an Antigravity native session, kept by account.
pub fn note_antigravity_usage(
    profile: &str,
    session: &str,
    used: i64,
    size: i64,
    cost: Option<f64>,
    currency: Option<&str>,
) -> Result<()> {
    if session.is_empty() {
        return Ok(());
    }
    let key = usage_key("antigravity", profile);
    database()?.execute(
        "INSERT OR REPLACE INTO antigravity_usage VALUES (?,?,?,?,?,?,?)",
        params![session, key, used, size, cost, currency, now()],
    )?;
    Ok(())
}

/// The latest context and cumulative cost reported for an account's native sessions.
pub fn antigravity_usage(profile: &str) -> Option<Value> {
    let key = usage_key("antigravity", profile);
    let db = database().ok()?;
    let mut q = db
        .prepare("SELECT used,size,cost,currency,seen FROM antigravity_usage WHERE profile=?")
        .ok()?;
    let rows: Vec<(Value, Value, Option<f64>, Option<String>, f64)> = q
        .query_map([key], |r| {
            Ok((
                r.get::<_, Option<i64>>(0)?
                    .map_or(Value::Null, |v| json!(v)),
                r.get::<_, Option<i64>>(1)?
                    .map_or(Value::Null, |v| json!(v)),
                r.get(2)?,
                r.get(3)?,
                r.get::<_, Option<f64>>(4)?.unwrap_or(0.0),
            ))
        })
        .ok()?
        .filter_map(|r| r.ok())
        .collect();
    let latest = rows.iter().max_by(|a, b| a.4.total_cmp(&b.4))?;
    let costs: Vec<f64> = rows
        .iter()
        .filter(|r| r.3.as_deref() == Some("USD"))
        .filter_map(|r| r.2)
        .collect();
    Some(json!({"context_used": latest.0, "context_size": latest.1,
                "cost_usd": if costs.is_empty() { Value::Null } else { json!(costs.iter().sum::<f64>()) },
                "sessions": rows.len(), "seen": latest.4}))
}

/// The Claude account a chat run by claude here is under.
pub fn claude_session_profile(session: &str) -> String {
    if session.is_empty() {
        return selected("claude");
    }
    let k = known();
    if let Some(p) = k.sessions.get(session) {
        return p.clone();
    }
    for (profile, folder) in &k.folders {
        let projects = Path::new(folder).join("projects");
        if fs::symlink_metadata(&projects).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        let found = fs::read_dir(&projects)
            .into_iter()
            .flatten()
            .flatten()
            .any(|d| d.path().join(format!("{session}.jsonl")).exists());
        if found {
            return profile.clone();
        }
    }
    String::new()
}

pub fn use_claude_session(session: &str, profile: &str) -> Result<()> {
    if !session.is_empty() {
        database()?.execute(
            "INSERT OR REPLACE INTO sessions VALUES (?,?)",
            [session, profile],
        )?;
    }
    Ok(())
}

pub fn remember_claude_session(session: &str, profile: &str) -> Result<()> {
    if !profile.is_empty() && !session.is_empty() {
        database()?.execute(
            "INSERT OR IGNORE INTO sessions VALUES (?,?)",
            [session, profile],
        )?;
    }
    Ok(())
}

/// When a limit resets, as Claude Code says it (an ISO time, or seconds or milliseconds since 1970).
pub fn reset_time(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => {
            let v = n.as_f64()?;
            Some(if v > 1e11 { v / 1000.0 } else { v })
        }
        Value::String(s) => {
            let s = s.replace('Z', "+00:00");
            if let Ok(t) = s.parse::<jiff::Timestamp>() {
                return Some(
                    t.as_millisecond() as f64 / 1000.0
                        + (t.subsec_nanosecond() % 1_000_000) as f64 / 1e9,
                );
            }
            let dt = s.parse::<jiff::civil::DateTime>().ok()?;
            let t = dt.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp();
            Some(t.as_second() as f64 + t.subsec_nanosecond() as f64 / 1e9)
        }
        _ => None,
    }
}

/// A Codex limit window's key: five_hour or seven_day as Claude's, else its length (2_hour, 3_day), else fallback.
pub fn codex_window_key(minutes: &Value, fallback: &str) -> String {
    let Some(m) = minutes.as_i64().filter(|m| *m > 0) else {
        return fallback.into();
    };
    match m {
        300 => "five_hour".into(),
        10080 => "seven_day".into(),
        m if m % 1440 == 0 => format!("{}_day", m / 1440),
        m if m % 60 == 0 => format!("{}_hour", m / 60),
        m => format!("{m}_minute"),
    }
}

/// A Codex rate-limit snapshot's primary and secondary windows.
pub fn codex_limits(snapshot: &Value) -> Vec<Limit> {
    ["primary", "secondary"]
        .iter()
        .filter_map(|which| {
            let w = snapshot.get(which)?;
            let used = w.get("usedPercent").filter(|u| u.is_number())?.as_f64()?;
            Some((
                codex_window_key(&w["windowDurationMins"], which),
                used,
                reset_time(&w["resetsAt"]),
            ))
        })
        .collect()
}

/// Whether a Codex rate-limit snapshot says the subscription's used up.
pub fn codex_exhausted(snapshot: &Value) -> bool {
    if !snapshot.is_object() || !(snapshot["limitId"].is_null() || snapshot["limitId"] == "codex") {
        return false;
    }
    truthy(&snapshot["rateLimitReachedType"])
        || snapshot["spendControlReached"] == true
        || snapshot["credits"]["spendControlReached"] == true
        || limits_exhausted(&codex_limits(snapshot), "codex", None)
}

/// expanduser for callers.
pub fn expand(path: &str) -> PathBuf {
    expanduser(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families() {
        assert_eq!(
            model_family("antigravity", Some("Gemini 3 Pro")),
            Some("gemini")
        );
        assert_eq!(
            model_family("antigravity", Some("openai/o3")),
            Some("claude_gpt")
        );
        assert_eq!(model_family("antigravity", Some("foo")), None);
        assert_eq!(model_family("claude", Some("gemini")), None);
    }

    #[test]
    fn windows() {
        assert_eq!(codex_window_key(&json!(300), "primary"), "five_hour");
        assert_eq!(codex_window_key(&json!(120), "primary"), "2_hour");
        assert_eq!(codex_window_key(&json!(null), "secondary"), "secondary");
        assert_eq!(reset_time(&json!(1700000000000i64)), Some(1700000000.0));
        assert_eq!(
            reset_time(&json!("2023-11-14T22:13:20Z")),
            Some(1700000000.0)
        );
    }
}
