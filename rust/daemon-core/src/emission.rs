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
use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::mpsc,
};

use crate::{
    multiplex::{Failed, line_call},
    server::{Host, Server, error, refused},
    state::{own_dir, read_json, runtime_dir, text, truthy, uid, write_json_indented, xdg},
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
const PANE_OPS: [&str; 15] = [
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
const FRAME_KEYS: [&str; 9] = [
    "error", "frame", "h", "jpeg", "shm", "state", "stride", "view", "w",
];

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

fn read_profiles() -> Vec<Value> {
    let kept = read_json(&data_home().join("profiles.json")).unwrap_or(Value::Null);
    let mut out = Vec::new();
    for p in kept["profiles"].as_array().into_iter().flatten() {
        let p = match p {
            Value::String(name) => {
                json!({"name": name, "id": uuid::Uuid::new_v5(&PROFILE_SPACE, name.as_bytes()).to_string()})
            }
            other => other.clone(),
        };
        let Some(name) = p["name"]
            .as_str()
            .filter(|n| !n.trim().is_empty() && *n != DEFAULT)
        else {
            continue;
        };
        let given = match &p["id"] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let Ok(pid) = uuid::Uuid::parse_str(&given) else {
            continue;
        };
        let mut entry = json!({"name": name.trim(), "id": pid.to_string()});
        if let Some(bot) = p["bot"].as_str() {
            entry["bot"] = json!(bot);
        }
        out.push(entry);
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
        .find(|p| p["name"] == name)
        .and_then(|p| p["id"].as_str().map(str::to_owned))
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
    let mine = items.iter().find(|p| p["id"] == pid.as_str()).cloned();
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
        .filter(|p| p["id"] != pid.as_str())
        .filter_map(|p| p["name"].as_str().map(str::to_owned))
        .chain(std::iter::once(DEFAULT.to_owned()))
        .collect();
    if let Some(mine) = &mine {
        let had = mine["name"].as_str().unwrap_or_default();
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
    items.retain(|p| p["id"] != pid.as_str());
    items.push(json!({"name": last, "id": pid, "bot": bot}));
    write_json_indented(
        &data_home().join("profiles.json"),
        &json!({"profiles": items}),
    )?;
    if mine.is_none() && leftovers().contains(&pid) {
        let left: Vec<String> = leftovers().into_iter().filter(|i| *i != pid).collect();
        let _ = fs::write(
            data_home().join("removed.json"),
            crate::atomic::dumps(&json!(left), None),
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
fn call(pid: &str, msg: &Value, timeout: Duration) -> Result<Value, Failed> {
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
    pub python: String,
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
fn open_window(launch: &Launch, show: bool) -> Result<Value, String> {
    #[cfg(not(unix))]
    {
        let _ = (launch, show);
        return Err("Emission browser control isn't on Windows yet".into());
    }
    #[cfg(unix)]
    {
        let pid = profile_id(DEFAULT).unwrap();
        if let Ok(info) = call(&pid, &json!({"op": "info"}), Duration::from_secs(5)) {
            if truthy(&info["hosted"]) || truthy(&info["agent"]) {
                return Err(say("host_errors.browser_default_bots", &[]));
            }
            if show {
                match call(&pid, &json!({"op": "show"}), Duration::from_secs(5)) {
                    Err(Failed::Value(e)) => return Err(e),
                    Err(e) => return Err(e.said()),
                    Ok(_) => {}
                }
            }
            return Ok(json!({"started": false}));
        }
        if !usable_display() {
            return Err(say("host_errors.browser_no_display", &[]));
        }
        let mut started = STARTED.lock().unwrap();
        if started.is_some_and(|at| at.elapsed() < WINDOW_START) {
            return Ok(json!({"started": true}));
        }
        *started = Some(Instant::now());
        launch
            .start(&[], &data_home().join("window.log"))
            .map_err(|e| os_said(&e))?;
        Ok(json!({"started": true}))
    }
}

/// The socket of Emission's window here on its Default profile, for it to be watched from elsewhere.
fn default_window(launch: &Launch, wait: Duration) -> Result<PathBuf, String> {
    let pid = profile_id(DEFAULT).unwrap();
    open_window(launch, false)?;
    let end = Instant::now() + wait;
    let info = loop {
        match call(&pid, &json!({"op": "info"}), Duration::from_secs(5)) {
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
    if truthy(&info["hosted"]) || truthy(&info["agent"]) {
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

/// msg to the Emission that has bot's own profile here, started for it (out of sight) if none has it.
fn call_bot(
    launch: &Launch,
    bot: &str,
    name: Option<&str>,
    msg: &Value,
    timeout: Duration,
) -> Result<Value, String> {
    let pid = bot_profile(bot, name).map_err(|e| os_said(&e))?;
    match call(&pid, msg, timeout) {
        Err(Failed::Gone(_)) => {}
        other => return other.map_err(Failed::said),
    }
    // (Baude running here: the browser made in it)
    if call(
        "home",
        &json!({"op": "host", "bot": bot, "name": name}),
        START,
    )
    .is_ok()
    {
        return call(&pid, msg, timeout).map_err(Failed::said);
    }
    fs::create_dir_all(data_home()).map_err(|e| os_said(&e))?;
    let log = data_home().join(format!("agent-{}.log", &pid[..8]));
    let mut args = vec!["--agent", "--bot", bot];
    if let Some(name) = name.filter(|n| !n.is_empty()) {
        args.extend(["--name", name]);
    }
    let mut proc = launch.start(&args, &log).map_err(|e| os_said(&e))?;
    let end = Instant::now() + START;
    loop {
        match call(&pid, msg, timeout) {
            Err(Failed::Gone(_)) => {}
            other => return other.map_err(Failed::said),
        }
        match proc.try_wait() {
            Ok(Some(status)) if status.success() => {
                std::thread::sleep(Duration::from_millis(500));
                proc = launch.start(&args, &log).map_err(|e| os_said(&e))?;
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
        if Instant::now() > end {
            return Err(format!(
                "Emission didn't start for this Bot (its log: {}/agent-{}.log)",
                data_home().display(),
                &pid[..8]
            ));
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
    if call(
        &pid,
        &json!({"op": "phone_note", "note": said}),
        Duration::from_secs(5),
    )
    .is_ok()
    {
        return;
    }
    phone_note(&pid, &said);
}

/// Where a phone's PDF is written on this host (emissionlink.pdf_path): asked, a file or folder; else Downloads.
pub(crate) fn pdf_path(asked: &Value, title: &Value, url: &Value) -> Result<PathBuf, String> {
    let asked = crate::state::expand(asked.as_str().unwrap_or_default())
        .display()
        .to_string();
    let downloads = crate::state::home().join("Downloads");
    let mut path = downloads.join(&asked);
    if asked.is_empty() || asked.ends_with('/') || path.is_dir() {
        path = path.join(pdf_name(
            title.as_str().unwrap_or_default(),
            url.as_str().unwrap_or_default(),
        ));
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
        python: crate::tasks::python_of(server),
        checkout: server.checkout.clone(),
    }
}

/// emission, browser_open, emission_watch, emission_watch_say: (a task's connection's bot put in first).
pub(crate) fn take(server: &mut Server, conn: u64, msg: &Value) -> Option<Value> {
    let op = msg["op"].as_str().unwrap_or_default();
    let host = crate::tasks::host_of(server)?;
    match op {
        "emission" => {
            let bot = if msg["bot"].is_object() {
                msg["bot"].clone()
            } else {
                json!({})
            };
            let own = msg["default"] == true;
            if !own && text(&bot["id"]).is_none() || !msg["call"].is_object() {
                return Some(error(msg, "emission needs a Bot (its id) and a call"));
            }
            let call_op = &msg["call"]["op"];
            let ops: &[&str] = if own { &PANE_OPS } else { &HOST_OPS };
            if !call_op.as_str().is_some_and(|o| ops.contains(&o)) {
                return Some(error(
                    msg,
                    format!(
                        "emission takes the tools' requests, not {}",
                        crate::text::json_str(call_op)
                    ),
                ));
            }
            let bid = bot["id"].as_str().unwrap_or_default().to_owned();
            if !own && server.phones.phone(&bid).is_some() {
                let msg = msg.clone();
                tokio::spawn(async move {
                    let got = crate::phones::call(&host, &bot, &msg["call"]).await;
                    let answer = match got {
                        Ok(result) => crate::state::encode(baude_wire::types::EmissionReply {
                            req: crate::server::req_of(&msg),
                            result: result
                                .as_object()
                                .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
                            ..Default::default()
                        }),
                        Err(e) => error(&msg, e),
                    };
                    host.lock().unwrap().send(conn, answer);
                });
                return None;
            }
            let launch = launch(server);
            let msg = msg.clone();
            tokio::spawn(async move {
                let m = msg.clone();
                let got = tokio::task::spawn_blocking(move || {
                    if own {
                        let mut call_msg = m["call"].clone();
                        call_msg["from_pane"] = json!(true);
                        call(&profile_id(DEFAULT).unwrap(), &call_msg, HOST_WAIT)
                            .map_err(Failed::said)
                    } else {
                        call_bot(&launch, &bid, bot["name"].as_str(), &m["call"], HOST_WAIT)
                    }
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                let answer = match got {
                    Ok(result) => crate::state::encode(baude_wire::types::EmissionReply {
                        req: crate::server::req_of(&msg),
                        result: result
                            .as_object()
                            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
                        ..Default::default()
                    }),
                    Err(e) => error(&msg, e),
                };
                host.lock().unwrap().send(conn, answer);
            });
            None
        }
        "browser_open" => {
            let launch = launch(server);
            let msg = msg.clone();
            tokio::spawn(async move {
                let got = tokio::task::spawn_blocking(move || open_window(&launch, true))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));
                let answer = match got {
                    Ok(fields) => crate::state::encode(baude_wire::types::BrowserOpened {
                        req: crate::server::req_of(&msg),
                        started: fields["started"].as_bool(),
                        ..Default::default()
                    }),
                    Err(e) => error(&msg, e),
                };
                host.lock().unwrap().send(conn, answer);
            });
            None
        }
        "emission_watch" => {
            let one = "emission_watch needs a Bot (its id), one on a connection";
            let bot = if msg["default"] == true {
                None
            } else {
                let bot = if msg["bot"].is_object() {
                    msg["bot"].clone()
                } else {
                    json!({})
                };
                if text(&bot["id"]).is_none() {
                    return Some(error(msg, one));
                }
                Some(bot)
            };
            if server.emission.lines.contains_key(&conn) {
                return Some(error(msg, one));
            }
            if let Some(bot) = &bot
                && server.phones.phone(bot["id"].as_str().unwrap()).is_some()
            {
                return Some(error(msg, say("host_errors.browser_on_phone", &[])));
            }
            let launch = launch(server);
            tokio::spawn(watch(host, conn, msg.clone(), bot, launch));
            None
        }
        _ => {
            // emission_watch_say: what the pane says back (a frame taken, its new size), carried to Emission.
            let line = if msg["line"].is_object() {
                &msg["line"]
            } else {
                &Value::Null
            };
            let mut kept = Map::new();
            for k in ["ack", "max_w", "max_h"] {
                if line[k].is_i64() || line[k].is_u64() {
                    kept.insert(k.to_owned(), line[k].clone());
                }
            }
            if !kept.is_empty()
                && let Some(tx) = server.emission.lines.get(&conn)
            {
                let mut bytes = crate::atomic::dumps(&Value::Object(kept), None);
                bytes.push(b'\n');
                let _ = tx.send(bytes);
            }
            None
        }
    }
}

/// A Bot's Emission here (started if it isn't; bot None: Emission's own window) watched for conn: its frames and
/// state, a message each (emission_frame), till either end goes (emission_watch_end).
async fn watch(host: Host, conn: u64, msg: Value, bot: Option<Value>, launch: Launch) {
    let req = msg["req"].clone();
    let send = |m: Value| host.lock().unwrap().send(conn, m);
    let mut size = Map::new();
    for k in ["max_w", "max_h"] {
        if msg[k].is_i64() || msg[k].is_u64() {
            size.insert(k.to_owned(), msg[k].clone());
        }
    }
    let lazy_idle = if msg["lazy"] == true
        && let Some(bot) = &bot
    {
        let id = bot["id"].as_str().unwrap_or_default().to_owned();
        tokio::task::spawn_blocking(move || idle_browser(&id))
            .await
            .unwrap_or(false)
    } else {
        false
    };
    if lazy_idle {
        send(json!({"op": "emission_watch_end", "req": req, "idle": true}));
        return;
    }
    let b = bot.clone();
    let path = tokio::task::spawn_blocking(move || match &b {
        None => default_window(&launch, HOST_WAIT),
        Some(bot) => {
            let id = bot["id"].as_str().unwrap_or_default();
            call_bot(
                &launch,
                id,
                bot["name"].as_str(),
                &json!({"op": "info"}),
                HOST_WAIT,
            )?;
            profile_socket(&bot_profile(id, None).map_err(|e| os_said(&e))?)
        }
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let mut first = json!({"op": "watch", "from_pane": bot.is_none()});
    for (k, v) in size {
        first[k] = v;
    }
    let stream = match path {
        Err(e) => {
            send(json!({"op": "error", "req": req, "error": e}));
            return;
        }
        Ok(path) => {
            #[cfg(unix)]
            match tokio::net::UnixStream::connect(&path).await {
                Ok(s) => s,
                Err(e) => {
                    send(json!({"op": "error", "req": req, "error": os_said(&e)}));
                    return;
                }
            }
            #[cfg(not(unix))]
            {
                let _ = path;
                send(
                    json!({"op": "error", "req": req, "error": "Emission browser control isn't on Windows yet"}),
                );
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
            send(json!({"op": "error", "req": req, "error": os_said(&e)}));
            return;
        }
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        {
            let mut server = host.lock().unwrap();
            if !server.connections.contains_key(&conn) {
                return; // (its pane went while Emission was started)
            }
            server.emission.lines.insert(conn, tx);
            server.send(conn, json!({"op": "emission_watching", "req": req}));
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
                    if let Ok(said) = serde_json::from_slice::<Value>(&buf) && let Some(said) = said.as_object() {
                        let mut frame = json!({"op": "emission_frame", "req": req});
                        for (k, v) in said.iter().filter(|(k, _)| FRAME_KEYS.contains(&k.as_str())) {
                            frame[k] = v.clone();
                        }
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
        server.send(conn, json!({"op": "emission_watch_end", "req": req}));
    }
}

/// A connection gone: its pane's watch let go of (Emission told, as its socket closes).
pub(crate) fn gone(server: &mut Server, conn: u64) {
    server.emission.lines.remove(&conn);
}

/// Refused for a task's connection: a task drives its Bot's own browser, never Emission's own window.
pub(crate) fn task_default(msg: &Value) -> Value {
    refused(
        msg,
        baude_wire::types::ErrorCode::AccessDenied,
        "access denied",
        say("host_errors.task_default_browser", &[]),
    )
}
