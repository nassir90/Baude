//! Emission from the host (baudelib/emissionlink.py and serverrun's emission ops): Emission's profiles and their
//! sockets, a Bot's browser tools' requests carried to the Emission that has its profile (started for it, as Python
//! starts it, if none has), ☰ → Browser's window (browser_open), and a Browser pane elsewhere watching one
//! (emission_watch). Emission is an app of its own (rust/emission): this only talks to its sockets and starts it.

#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use ring::digest;
use baude_wire::{Outgoing, types as wire};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::mpsc,
};

use crate::{
    multiplex::{Failed, line_call},
    phones::Free,
    server::{Host, Req, Server, failed, refusal},
    state::{own_dir, read_json, runtime_dir, uid, write_json_indented, xdg},
    wording::say,
};

const PROFILE_SPACE: uuid::Uuid = uuid::uuid!("6b1f0d3e-3c4e-4f51-9b0e-7a1e5e6d2c11");
const DEFAULT: &str = "Default";
const START: Duration = Duration::from_secs(30);
const WINDOW_START: Duration = Duration::from_secs(20);
/// The host's wait on Emission's answer (emissiontools.HOST_WAIT_S): a page's load is 30 s of it at most.
pub(crate) const HOST_WAIT: Duration = Duration::from_secs(85);
const HOST_OPS: [&str; 29] = [
    "tabs",
    "new_tab",
    "navigate",
    "close_tab",
    "screenshot",
    "zoom",
    "read_page",
    "find",
    "get_text",
    "click",
    "hover",
    "drag",
    "type",
    "key",
    "scroll",
    "form_input",
    "javascript",
    "console",
    "network",
    "resize",
    "save_pdf",
    "prompts",
    "answer_prompt",
    "wait",
    "sites",
    "select_tab",
    "copy",
    "paste",
    "tabs",
];
const PANE_OPS: [&str; 17] = [
    "exit_nodes",
    "exit_node",
    "tabs",
    "navigate",
    "new_tab",
    "close_tab",
    "select_tab",
    "click",
    "hover",
    "drag",
    "type",
    "key",
    "scroll",
    "answer_prompt",
    "copy",
    "paste",
    "save_pdf",
];

/// A profile as profiles.json keeps it: its name, id and (a Bot's own) its Bot.
#[derive(Clone, Debug, Serialize)]
struct Profile {
    name: String,
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    bot: Option<String>,
}

#[derive(Serialize)]
struct Profiles<'a> {
    profiles: &'a [Profile],
}

/// An op to Emission's socket with no more to it (info, show).
#[derive(Serialize)]
struct Op {
    op: &'static str,
}

/// What Emission says of itself (info), as far as it's read here: whether it's a Bot's.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Info {
    #[serde(deserialize_with = "crate::given::truthy")]
    hosted: bool,
    #[serde(deserialize_with = "crate::given::truthy")]
    agent: bool,
}

/// Emission running here asked to make a Bot's browser (host).
#[derive(Serialize)]
struct HostAsk<'a> {
    op: &'static str,
    bot: &'a str,
    name: Option<&'a str>,
}

/// What a Bot's Emission is to tell it of its browser (phone_note).
#[derive(Serialize)]
struct PhoneNote<'a> {
    op: &'static str,
    note: &'a str,
}

/// A pane's watch of an Emission, as it's asked for on its socket (watch).
#[derive(Serialize)]
struct WatchAsk {
    op: &'static str,
    from_pane: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_w: Option<baude_wire::Integer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_h: Option<baude_wire::Integer>,
}

fn data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
        .join("baude")
        .join("emission")
}

fn os_said(e: &io::Error) -> String {
    if e.raw_os_error().is_some() {
        crate::state::os_text(e, None)
    } else {
        e.to_string()
    }
}

// ------------------------------------------------------------------------------------------------------- profiles

fn read_profiles() -> Vec<Profile> {
    let kept = read_json(&data_home().join("profiles.json")).unwrap_or(Value::Null);
    let mut out = Vec::new();
    for p in kept["profiles"].as_array().into_iter().flatten() {
        // (an old one: only its name)
        let (name, given, bot) = match p {
            Value::String(name) => (
                Some(name.as_str()),
                uuid::Uuid::new_v5(&PROFILE_SPACE, name.as_bytes()).to_string(),
                None,
            ),
            p => (
                p["name"].as_str(),
                match &p["id"] {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                },
                p["bot"].as_str(),
            ),
        };
        let Some(name) = name.filter(|n| !n.trim().is_empty() && *n != DEFAULT) else {
            continue;
        };
        let Ok(pid) = uuid::Uuid::parse_str(&given) else {
            continue;
        };
        out.push(Profile {
            name: name.trim().to_owned(),
            id: pid.to_string(),
            bot: bot.map(str::to_owned),
        });
    }
    out
}

/// profiles.json changed by one process at a time (flock on profiles.lock, as Python's _Changing).
struct Changing(#[allow(dead_code)] fs::File);

impl Changing {
    fn take() -> io::Result<Self> {
        fs::create_dir_all(data_home())?;
        let mut opts = fs::OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        crate::platform::open_mode(&mut opts, 0o600);
        let file = opts.open(data_home().join("profiles.lock"))?;
        file.lock()?;
        Ok(Self(file))
    }
}

fn profile_id(name: &str) -> Option<String> {
    if name == DEFAULT {
        return Some(uuid::Uuid::new_v5(&PROFILE_SPACE, DEFAULT.as_bytes()).to_string());
    }
    read_profiles()
        .into_iter()
        .find(|p| p.name == name)
        .map(|p| p.id)
}

/// A Bot's own profile's id on any host.
pub(crate) fn bot_profile_id(bot: &str) -> String {
    uuid::Uuid::new_v5(&PROFILE_SPACE, format!("bot:{bot}").as_bytes()).to_string()
}

/// The id of a Bot's own profile on this host (made if it has none; named after the Bot, again if it's renamed;
/// name None: as it's named now).
fn bot_profile(bot: &str, name: Option<&str>) -> io::Result<String> {
    let pid = bot_profile_id(bot);
    let _lock = Changing::take()?;
    let mut items = read_profiles();
    let mine = items.iter().find(|p| p.id == pid).cloned();
    if name.is_none() && mine.is_some() {
        return Ok(pid);
    }
    let label: String = name
        .unwrap_or("Bot")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(60)
        .collect();
    let label = if label.is_empty() && name.is_some() {
        String::new()
    } else {
        label
    };
    let taken: Vec<String> = items
        .iter()
        .filter(|p| p.id != pid)
        .map(|p| p.name.clone())
        .chain(std::iter::once(DEFAULT.to_owned()))
        .collect();
    if let Some(mine) = &mine {
        let had = mine.name.as_str();
        let numbered = taken.contains(&label)
            && had
                .strip_prefix(&format!("{label} "))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
            && !taken.iter().any(|t| t == had);
        if had == label || numbered {
            return Ok(pid);
        }
    }
    let (mut last, mut n) = (label.clone(), 2);
    while taken.contains(&last) {
        last = format!("{label} {n}");
        n += 1;
    }
    items.retain(|p| p.id != pid);
    items.push(Profile {
        name: last,
        id: pid.clone(),
        bot: Some(bot.to_owned()),
    });
    write_json_indented(
        &data_home().join("profiles.json"),
        &Profiles { profiles: &items },
    )?;
    if mine.is_none() && leftovers().contains(&pid) {
        let left: Vec<String> = leftovers().into_iter().filter(|i| *i != pid).collect();
        let _ = fs::write(
            data_home().join("removed.json"),
            crate::atomic::dumps(&left, None),
        );
    }
    Ok(pid)
}

fn leftovers() -> Vec<String> {
    read_json(&data_home().join("removed.json"))
        .and_then(|v| v.as_array().cloned())
        .map(|v| {
            v.iter()
                .filter_map(|i| uuid::Uuid::parse_str(&crate::tasks::text_of(i)).ok())
                .map(|u| u.to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// What the browser of pid's profile had open, as its last browser wrote it: its urls.
fn open_urls(pid: &str) -> Vec<String> {
    let had =
        read_json(&data_home().join("profiles").join(format!("{pid}.open"))).unwrap_or(Value::Null);
    let urls = if had.is_object() { &had["urls"] } else { &had };
    urls.as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| u.as_str().map(str::to_owned))
        .collect()
}

/// What the Bot's to be told about its browser, kept till it is: read (note None), written, or ("") taken out.
fn pending_note(pid: &str, note: Option<&str>) -> Option<String> {
    let path = data_home().join("profiles").join(format!("{pid}.note"));
    match note {
        None => fs::read_to_string(&path)
            .ok()
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty()),
        Some("") => {
            let _ = fs::remove_file(&path);
            None
        }
        Some(note) => {
            let _ = fs::create_dir_all(path.parent().unwrap());
            let _ = fs::write(&path, note);
            None
        }
    }
}

/// pending_note's, about a Bot's browser on a phone: put in place of the last one written, or ("") taken out.
pub(crate) fn phone_note(pid: &str, note: &str) {
    let path = data_home().join("profiles").join(format!("{pid}.phone"));
    let last = fs::read_to_string(&path).unwrap_or_default();
    let before = pending_note(pid, None).unwrap_or_default();
    let now = if !last.is_empty() && before.contains(&last) {
        before.replace(&last, note)
    } else {
        [before.as_str(), note]
            .iter()
            .filter(|n| !n.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" ")
    };
    pending_note(
        pid,
        Some(&now.split_whitespace().collect::<Vec<_>>().join(" ")),
    );
    if note.is_empty() {
        let _ = fs::remove_file(&path);
    } else {
        let _ = fs::create_dir_all(path.parent().unwrap());
        let _ = fs::write(&path, note);
    }
}

// --------------------------------------------------------------------------------------------------- the socket

/// Where the Emission that has pid's profile takes requests (short, for macOS's limit on socket paths).
pub(crate) fn profile_socket(pid: &str) -> Result<PathBuf, String> {
    let key = format!("{}\0{pid}", data_home().display());
    let name = format!(
        "{}.sock",
        &hex::encode(digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, key.as_bytes()).as_ref())
            [..20]
    );
    let mut base = crate::state::real(&runtime_dir().join("emission"));
    if base.join(&name).as_os_str().len() > 100 {
        base = PathBuf::from(format!("/tmp/emission-{}", uid()));
    } else {
        own_dir(&runtime_dir()).map_err(|e| os_said(&e))?;
    }
    own_dir(&base).map_err(|e| os_said(&e))?;
    Ok(base.join(name))
}

/// msg to the Emission that has pid's profile: its answer.
fn call<A: DeserializeOwned>(pid: &str, msg: &impl Serialize, timeout: Duration) -> Result<A, Failed> {
    #[cfg(not(unix))]
    {
        let _ = (pid, msg, timeout);
        return Err(Failed::Os(
            "Emission browser control isn't on Windows yet".into(),
        ));
    }
    #[cfg(unix)]
    {
        let path = profile_socket(pid).map_err(Failed::Os)?;
        line_call(
            &path,
            msg,
            timeout,
            "lost the connection to the browser before it answered",
            "Emission's answer wasn't one",
        )
    }
}

#[cfg(target_os = "macos")]
fn usable_display() -> bool {
    use std::ffi::CString;
    if std::env::var_os("EMISSION_VIRTUAL_DISPLAY").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    // (a session at its screen: CoreGraphics' CGSessionCopyCurrentDictionary, as Python asks it)
    unsafe {
        let cg =
            CString::new("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics").unwrap();
        let lib = libc::dlopen(cg.as_ptr(), libc::RTLD_LAZY);
        if lib.is_null() {
            return false;
        }
        let sym = CString::new("CGSessionCopyCurrentDictionary").unwrap();
        let f = libc::dlsym(lib, sym.as_ptr());
        if f.is_null() {
            return false;
        }
        let copy: extern "C" fn() -> *const libc::c_void = std::mem::transmute(f);
        let session = copy();
        if session.is_null() {
            return false;
        }
        let cf = CString::new("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
            .unwrap();
        let cflib = libc::dlopen(cf.as_ptr(), libc::RTLD_LAZY);
        let release = CString::new("CFRelease").unwrap();
        let r = if cflib.is_null() {
            std::ptr::null_mut()
        } else {
            libc::dlsym(cflib, release.as_ptr())
        };
        if !r.is_null() {
            let release: extern "C" fn(*const libc::c_void) = std::mem::transmute(r);
            release(session);
        }
        true
    }
}

#[cfg(not(target_os = "macos"))]
fn usable_display() -> bool {
    if std::env::var_os("EMISSION_VIRTUAL_DISPLAY").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()))
}

/// When browser_open last started an Emission: another not started while that one opens.
static STARTED: Mutex<Option<Instant>> = Mutex::new(None);

/// What Emission is started with: its binary (state::companion), in this checkout's folder.
pub(crate) struct Launch {
    pub checkout: PathBuf,
}

impl Launch {
    fn start(&self, args: &[&str], log: &Path) -> io::Result<Child> {
        fs::create_dir_all(log.parent().unwrap())?;
        let log = fs::OpenOptions::new().append(true).create(true).open(log)?;
        let exe = crate::state::companion("emission").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Emission isn't installed here (it comes with Baude's desktop: rust/BUILDING.md)",
            )
        })?;
        let mut command = Command::new(exe);
        command
            .args(args)
            .current_dir(&self.checkout)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        if let Some(dir) = std::env::var_os("BAUDE_RUNTIME_DIR").filter(|d| !d.is_empty()) {
            command.env("BAUDE_RUNTIME_DIR", crate::state::real(Path::new(&dir)));
        }
        #[cfg(unix)]
        unsafe {
            use std::os::unix::process::CommandExt;
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        #[cfg(not(unix))]
        {
            crate::platform::detach_std(&mut command);
        }
        command.spawn()
    }
}

/// Emission's window here on its Default profile (☰ → Browser): brought to the front, else one started. Its
/// answer's fields: started, whether it was.
fn open_window(launch: &Launch, show: bool) -> Result<bool, String> {
    #[cfg(not(unix))]
    {
        let _ = (launch, show);
        return Err("Emission browser control isn't on Windows yet".into());
    }
    #[cfg(unix)]
    {
        let pid = profile_id(DEFAULT).unwrap();
        if let Ok(info) = call::<Info>(&pid, &Op { op: "info" }, Duration::from_secs(5)) {
            if info.hosted || info.agent {
                return Err(say("host_errors.browser_default_bots", &[]));
            }
            if show {
                match call::<serde::de::IgnoredAny>(&pid, &Op { op: "show" }, Duration::from_secs(5)) {
                    Err(Failed::Value(e)) => return Err(e),
                    Err(e) => return Err(e.said()),
                    Ok(_) => {}
                }
            }
            return Ok(false);
        }
        if !usable_display() {
            return Err(say("host_errors.browser_no_display", &[]));
        }
        let mut started = STARTED.lock().unwrap();
        if started.is_some_and(|at| at.elapsed() < WINDOW_START) {
            return Ok(true);
        }
        *started = Some(Instant::now());
        launch
            .start(&[], &data_home().join("window.log"))
            .map_err(|e| os_said(&e))?;
        Ok(true)
    }
}

/// The socket of Emission's window here on its Default profile, for it to be watched from elsewhere.
fn default_window(launch: &Launch, wait: Duration) -> Result<PathBuf, String> {
    let pid = profile_id(DEFAULT).unwrap();
    open_window(launch, false)?;
    let end = Instant::now() + wait;
    let info = loop {
        match call::<Info>(&pid, &Op { op: "info" }, Duration::from_secs(5)) {
            Ok(info) => break info,
            Err(e) => {
                if Instant::now() >= end {
                    let said = e.said();
                    return Err(if said.is_empty() {
                        "Emission didn't open".to_owned()
                    } else {
                        said
                    });
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    };
    if info.hosted || info.agent {
        return Err(say("host_errors.browser_default_bots", &[]));
    }
    profile_socket(&pid)
}

/// Would a Bot's browser here only be a blank page if it were started now?
fn idle_browser(bot: &str) -> bool {
    let pid = bot_profile_id(bot);
    #[cfg(unix)]
    if profile_socket(&pid).is_ok_and(|p| UnixStream::connect(p).is_ok()) {
        return false;
    }
    open_urls(&pid).is_empty()
}

fn agent_args<'a>(bot: &'a str, name: Option<&'a str>) -> Vec<&'a str> {
    let mut args = vec!["--agent", "--bot", bot];
    if let Some(name) = name.filter(|n| !n.is_empty()) {
        args.extend(["--name", name]);
    }
    args
}

/// Only a missing socket is retryable. Once a call reaches the browser, never replay it.
fn startup_reply<A>(reply: Result<A, Failed>, end: Instant, log: &Path) -> Result<Option<A>, String> {
    match reply {
        Ok(answer) => Ok(Some(answer)),
        Err(Failed::Gone(_)) if Instant::now() < end => Ok(None),
        Err(Failed::Gone(_)) => Err(format!("Emission didn't start for this Bot (its log: {})", log.display())),
        Err(error) => Err(error.said()),
    }
}

/// msg to the Emission that has bot's own profile here, started for it (out of sight) if none has it.
fn call_bot<A: DeserializeOwned>(
    launch: &Launch,
    bot: &str,
    name: Option<&str>,
    msg: &impl Serialize,
    timeout: Duration,
) -> Result<A, String> {
    let pid = bot_profile(bot, name).map_err(|e| os_said(&e))?;
    match call(&pid, msg, timeout) {
        Err(Failed::Gone(_)) => {}
        other => return other.map_err(Failed::said),
    }
    // (Baude running here: the browser made in it)
    if call::<serde::de::IgnoredAny>("home", &HostAsk { op: "host", bot, name }, START).is_ok()
    {
        return call(&pid, msg, timeout).map_err(Failed::said);
    }
    fs::create_dir_all(data_home()).map_err(|e| os_said(&e))?;
    let log = data_home().join(format!("agent-{}.log", &pid[..8]));
    let args = agent_args(bot, name);
    let mut proc = launch.start(&args, &log).map_err(|e| os_said(&e))?;
    let end = Instant::now() + START;
    let mut retry = false;
    loop {
        if let Some(answer) = startup_reply(call(&pid, msg, timeout), end, &log)? {
            return Ok(answer);
        }
        // A winning launcher may have opened the socket during the wait.
        // Only retry after checking that socket and the original deadline.
        if retry {
            proc = launch.start(&args, &log).map_err(|e| os_said(&e))?;
            retry = false;
            continue;
        }
        match proc.try_wait() {
            Ok(Some(status)) if status.success() => {
                std::thread::sleep(Duration::from_millis(500));
                retry = true;
                continue;
            }
            Ok(Some(_)) => {
                let said = fs::read_to_string(&log).unwrap_or_default();
                let last = said
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .last()
                    .map(str::to_owned);
                return Err(format!(
                    "Emission couldn't start for this Bot here{}",
                    last.map(|l| format!(": {l}")).unwrap_or_default()
                ));
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// What the phones' notes tell a Bot's Emission here (phonebrowser.noted): blocking.
pub(crate) fn noted(bot: &str, why: Option<&str>, urls: &[String], note: &str) {
    let pid = bot_profile_id(bot);
    let said = match why {
        None => String::new(),
        Some(why) => {
            let mut s = format!(
                "Your browser was on a phone till now ({why}): this is this host's browser again, with its own tabs (their ids and refs aren't the phone's)"
            );
            if !urls.is_empty() {
                s.push_str(&format!(
                    ", and the pages the phone had open are closed: {}",
                    urls.iter().take(10).cloned().collect::<Vec<_>>().join(", ")
                ));
            }
            s.push('.');
            if !note.is_empty() {
                s.push_str(&format!(" {note}"));
            }
            s
        }
    };
    if call::<serde::de::IgnoredAny>(
        &pid,
        &PhoneNote { op: "phone_note", note: &said },
        Duration::from_secs(5),
    )
    .is_ok()
    {
        return;
    }
    phone_note(&pid, &said);
}

/// Where a phone's PDF is written on this host (emissionlink.pdf_path): asked, a file or folder; else Downloads.
pub(crate) fn pdf_path(asked: &str, title: &str, url: &str) -> Result<PathBuf, String> {
    let asked = crate::state::expand(asked)
        .display()
        .to_string();
    let downloads = crate::state::home().join("Downloads");
    let mut path = downloads.join(&asked);
    if asked.is_empty() || asked.ends_with('/') || path.is_dir() {
        path = path.join(pdf_name(title, url));
        let stem = path.with_extension("");
        let mut n = 2;
        while path.exists() {
            path = PathBuf::from(format!("{} ({n}).pdf", stem.display()));
            n += 1;
        }
    } else {
        if !path.to_string_lossy().to_lowercase().ends_with(".pdf") {
            path = PathBuf::from(format!("{}.pdf", path.display()));
        }
        if path.exists() {
            return Err(format!(
                "{} is there already: give another path",
                path.display()
            ));
        }
    }
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| os_said(&e))?;
    Ok(crate::state::real(&path))
}

fn pdf_name(title: &str, url: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if !c.is_control() && !"/\\:*?\"<>|".contains(c) {
                c
            } else {
                ' '
            }
        })
        .collect();
    let mut name = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        let host = url
            .split("://")
            .nth(1)
            .unwrap_or_default()
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default();
        let host = host
            .rsplit('@')
            .next()
            .unwrap_or_default()
            .split(':')
            .next()
            .unwrap_or_default()
            .to_lowercase();
        name = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    }
    let name: String = name.trim_start_matches('.').chars().take(120).collect();
    let name = name.trim();
    format!("{}.pdf", if name.is_empty() { "page" } else { name })
}

// ------------------------------------------------------------------------------------------------------- the ops

/// The watches of Emission panes elsewhere: each connection's line to its Emission (what the pane says back).
#[derive(Default)]
pub(crate) struct Watches {
    lines: std::collections::BTreeMap<u64, mpsc::UnboundedSender<Vec<u8>>>,
}

fn launch(server: &mut Server) -> Launch {
    Launch {
        checkout: server.checkout.clone(),
    }
}

/// emission, browser_open, emission_watch, emission_watch_say (a task's connection's own Bot put in by the server).
pub(crate) fn take(server: &mut Server, conn: u64, request: &baude_wire::Request) -> Option<Outgoing> {
    use baude_wire::Request;
    let host = crate::tasks::host_of(server)?;
    match request {
        Request::Emission(asked) => {
            let req = asked.req.clone();
            let own = asked.default == Some(true);
            let bot = asked.bot.clone().filter(|b| !b.id.is_empty());
            let (Some(call_said), true) = (asked.call.clone(), own || bot.is_some()) else {
                return Some(failed(req, "emission needs a Bot (its id) and a call").into());
            };
            let call_op = call_said.get("op").unwrap_or(&Value::Null);
            // A profile owner's existing SSH destinations can only be used by a
            // peer already trusted for both browser_write (server::needs) and shell.
            if matches!(call_op.as_str(), Some("exit_node" | "exit_nodes"))
                && (!own || !server.allowed(conn, "shell", None))
            {
                return Some(failed(req, "Exit Node requires shell and browser write access").into());
            }
            let ops: &[&str] = if own { &PANE_OPS } else { &HOST_OPS };
            if !call_op.as_str().is_some_and(|o| ops.contains(&o)) {
                return Some(
                    failed(
                        req,
                        format!(
                            "emission takes the tools' requests, not {}",
                            crate::text::json_str(call_op)
                        ),
                    )
                    .into(),
                );
            }
            let answer = |req: Req, got: Result<Free, String>| -> Outgoing {
                match got {
                    Ok(result) => wire::EmissionReply {
                        req,
                        result: Some(result),
                        ..Default::default()
                    }
                    .into(),
                    Err(e) => failed(req, e).into(),
                }
            };
            if let Some(bot) = bot.clone().filter(|b| !own && server.phones.phone(&b.id).is_some()) {
                tokio::spawn(async move {
                    let got = crate::phones::call(&host, &bot, &call_said).await;
                    host.lock().unwrap().send(conn, answer(req, got));
                });
                return None;
            }
            let launch = launch(server);
            tokio::spawn(async move {
                let got = tokio::task::spawn_blocking(move || match bot {
                    Some(bot) if !own => call_bot(
                        &launch,
                        &bot.id,
                        bot.name.flatten().as_deref(),
                        &call_said,
                        HOST_WAIT,
                    ),
                    _ => {
                        let mut from_pane = call_said;
                        from_pane.insert("from_pane".into(), Value::Bool(true));
                        call(&profile_id(DEFAULT).unwrap(), &from_pane, HOST_WAIT).map_err(Failed::said)
                    }
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                host.lock().unwrap().send(conn, answer(req, got));
            });
            None
        }
        Request::BrowserOpen(asked) => {
            let launch = launch(server);
            let req = asked.req.clone();
            tokio::spawn(async move {
                let got = tokio::task::spawn_blocking(move || open_window(&launch, true))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));
                let answer: Outgoing = match got {
                    Ok(started) => wire::BrowserOpened {
                        req,
                        started: Some(started),
                        ..Default::default()
                    }
                    .into(),
                    Err(e) => failed(req, e).into(),
                };
                host.lock().unwrap().send(conn, answer);
            });
            None
        }
        Request::EmissionWatch(asked) => {
            let req = asked.req.clone();
            let one = "emission_watch needs a Bot (its id), one on a connection";
            let bot = if asked.default == Some(true) {
                None
            } else {
                match asked.bot.clone().filter(|b| !b.id.is_empty()) {
                    None => return Some(failed(req, one).into()),
                    bot => bot,
                }
            };
            if server.emission.lines.contains_key(&conn) {
                return Some(failed(req, one).into());
            }
            if let Some(bot) = &bot
                && server.phones.phone(&bot.id).is_some()
            {
                return Some(failed(req, say("host_errors.browser_on_phone", &[])).into());
            }
            let launch = launch(server);
            tokio::spawn(watch(host, conn, asked.clone(), bot, launch));
            None
        }
        Request::EmissionWatchSay(said) => {
            // What the pane says back (a frame taken, its new size), carried to Emission.
            if let Some(line) = said.line.as_ref().filter(|l| l.ack.is_some() || l.max_w.is_some() || l.max_h.is_some())
                && let Some(tx) = server.emission.lines.get(&conn)
            {
                let mut bytes = crate::atomic::dumps(line, None);
                bytes.push(b'\n');
                let _ = tx.send(bytes);
            }
            None
        }
        _ => None,
    }
}

/// A Bot's Emission here (started if it isn't; bot None: Emission's own window) watched for conn: its frames and
/// state, a message each (emission_frame), till either end goes (emission_watch_end).
async fn watch(host: Host, conn: u64, asked: wire::EmissionWatch, bot: Option<wire::BotRef>, launch: Launch) {
    let req = asked.req.clone();
    let send = |m: Outgoing| host.lock().unwrap().send(conn, m);
    let end = |idle: Option<bool>| -> Outgoing {
        wire::EmissionWatchEnd {
            req: req.clone(),
            idle,
            ..Default::default()
        }
        .into()
    };
    let lazy_idle = if asked.lazy == Some(true)
        && let Some(bot) = &bot
    {
        let id = bot.id.clone();
        tokio::task::spawn_blocking(move || idle_browser(&id))
            .await
            .unwrap_or(false)
    } else {
        false
    };
    if lazy_idle {
        send(end(Some(true)));
        return;
    }
    let b = bot.clone();
    let path = tokio::task::spawn_blocking(move || match &b {
        None => default_window(&launch, HOST_WAIT),
        Some(bot) => {
            call_bot::<serde::de::IgnoredAny>(
                &launch,
                &bot.id,
                bot.name.clone().flatten().as_deref(),
                &Op { op: "info" },
                HOST_WAIT,
            )?;
            profile_socket(&bot_profile(&bot.id, None).map_err(|e| os_said(&e))?)
        }
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let first = WatchAsk {
        op: "watch",
        from_pane: bot.is_none(),
        max_w: asked.max_w,
        max_h: asked.max_h,
    };
    let stream = match path {
        Err(e) => {
            send(failed(req, e).into());
            return;
        }
        Ok(path) => {
            #[cfg(unix)]
            match tokio::net::UnixStream::connect(&path).await {
                Ok(s) => s,
                Err(e) => {
                    send(failed(req, os_said(&e)).into());
                    return;
                }
            }
            #[cfg(not(unix))]
            {
                let _ = (path, first);
                send(failed(req, "Emission browser control isn't on Windows yet").into());
                return;
            }
        }
    };
    #[cfg(unix)]
    {
        let (read, mut write) = stream.into_split();
        let mut line = crate::atomic::dumps(&first, None);
        line.push(b'\n');
        if let Err(e) = write.write_all(&line).await {
            send(failed(req, os_said(&e)).into());
            return;
        }
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        {
            let mut server = host.lock().unwrap();
            if !server.connections.contains_key(&conn) {
                return; // (its pane went while Emission was started)
            }
            server.emission.lines.insert(conn, tx);
            server.send(conn, wire::EmissionWatching { req: req.clone(), ..Default::default() });
        }
        let mut lines = BufReader::new(read);
        let mut buf = Vec::new();
        loop {
            tokio::select! {
                got = lines.read_until(b'\n', &mut buf) => {
                    match got {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    if let Some(said) = crate::given::parse::<FrameSaid>(&buf) {
                        let frame = wire::EmissionFrame {
                            req: req.clone(),
                            frame: said.frame,
                            w: said.w,
                            h: said.h,
                            jpeg: said.jpeg,
                            stride: said.stride,
                            shm: said.shm,
                            view: said.view,
                            error: said.error,
                            state: said.state,
                            ..Default::default()
                        };
                        let server = host.lock().unwrap();
                        if !server.connections.contains_key(&conn) {
                            break;
                        }
                        server.send(conn, frame);
                    }
                    buf.clear();
                }
                said = rx.recv() => {
                    let Some(said) = said else { break };
                    if write.write_all(&said).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = write.shutdown().await;
        let mut server = host.lock().unwrap();
        server.emission.lines.remove(&conn);
        server.send(conn, end(None));
    }
}

/// A line Emission says to a pane watching it: a frame of the page in front, or its state as it changes (what of
/// it emission_frame carries).
#[derive(Default, Deserialize)]
#[serde(default)]
struct FrameSaid {
    frame: Option<baude_wire::Integer>,
    w: Option<baude_wire::Integer>,
    h: Option<baude_wire::Integer>,
    jpeg: Option<String>,
    stride: Option<baude_wire::Integer>,
    shm: Option<String>,
    #[serde(deserialize_with = "crate::given::present")]
    view: Option<Option<Vec<baude_wire::Integer>>>,
    error: Option<String>,
    state: Option<wire::WatchState>,
}

/// A connection gone: its pane's watch let go of (Emission told, as its socket closes).
pub(crate) fn gone(server: &mut Server, conn: u64) {
    server.emission.lines.remove(&conn);
}

/// Refused for a task's connection: a task drives its Bot's own browser, never Emission's own window.
pub(crate) fn task_default(req: Req) -> wire::Error {
    refusal(
        req,
        baude_wire::types::ErrorCode::AccessDenied,
        "access denied",
        say("host_errors.task_default_browser", &[]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_bot_socket_before_the_deadline_retries() {
        let log = Path::new("example.log");
        let gone = || Err::<u8, _>(Failed::Gone(io::ErrorKind::ConnectionRefused.into()));
        let now = Instant::now();
        assert_eq!(startup_reply(gone(), now + START, log), Ok(None));
        assert!(startup_reply(gone(), now, log).unwrap_err().contains("example.log"));
        assert_eq!(startup_reply(Ok(7), now, log), Ok(Some(7)));
        let failure = Err::<u8, _>(Failed::Value("page error".into()));
        assert_eq!(startup_reply(failure, now + START, log), Err("page error".into()));
    }

    #[test]
    fn bot_launch_uses_its_own_profile_out_of_sight() {
        assert_eq!(agent_args("a", Some("Notes")), ["--agent", "--bot", "a", "--name", "Notes"]);
        assert_eq!(agent_args("b", Some("")), ["--agent", "--bot", "b"]);
        assert_eq!(agent_args("b", None), ["--agent", "--bot", "b"]);
        assert_ne!(bot_profile_id("a"), bot_profile_id("b"));
        assert_ne!(bot_profile_id("a"), profile_id(DEFAULT).unwrap());
    }

    #[test]
    fn exit_nodes_are_not_browser_tool_operations() {
        for op in ["exit_node", "exit_nodes"] {
            assert!(PANE_OPS.contains(&op));
            assert!(!HOST_OPS.contains(&op));
        }
    }

    #[test]
    fn a_watch_line_is_read_as_emission_says_it() {
        let state = br#"{"state":{"profile":"Default","agent":true,"view":[800,600],"selected":"t1","tabs":[{"tab":"t1","title":"A","url":"https://a.example/","loading":false,"selected":true}],"prompts":[],"downloads":[{"name":"f.pdf","path":null}],"now":{"title":"A","url":"https://a.example/","loading":false,"back":false,"forward":true,"progress":1.0},"pointer":[{"seq":3,"kind":"click","x":1.5,"y":2.0}]}}"#;
        let said = crate::given::parse::<FrameSaid>(state).expect("a state line");
        let state = said.state.expect("its state");
        assert_eq!(state.tabs.unwrap()[0].tab.as_deref(), Some("t1"));
        assert_eq!(state.pointer.unwrap().len(), 1);
        let frame = br#"{"frame":7,"w":400,"h":300,"jpeg":"AAAA","view":null}"#;
        let said = crate::given::parse::<FrameSaid>(frame).expect("a frame line");
        assert_eq!(said.frame.and_then(|f| f.as_i64()), Some(7));
        assert_eq!(said.view, Some(None));
        assert!(said.state.is_none());
    }
}
