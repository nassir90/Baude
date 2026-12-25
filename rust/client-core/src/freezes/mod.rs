//! The times a desktop app's window stood still, told by the app itself (BaudeInternal#582: it froze for seconds at a
//! time in use, which nobody could make happen again). The window's thread says when it takes up something and when it
//! goes back to waiting (Beats); a thread of its own looks once it's been at one thing for LONG, and from then till
//! it's done reads where that thread is, some hundred times a second. What it was doing is kept by its functions' names
//! alone, as a released app has them, in <state>/baude/<app>-freezes.jsonl on this machine, the oldest dropped once
//! it's MOST: nothing of it is sent anywhere. Settings → Telemetry shows them (telemetry_page).
//!
//! While nothing's wrong it costs the window's thread a look at the clock for each thing done, and a few wakings a
//! second of the other thread while the window's busy, none while it rests.

use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    },
    thread::Thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
mod mac;

/// How long the window's thread is at one thing before it's a freeze.
pub const LONG: Duration = Duration::from_millis(250);
/// How often it's looked at while it's frozen: closely at first, then as seldom as a long one needs.
const LOOKS: [(Duration, Duration); 3] = [
    (Duration::from_secs(1), Duration::from_millis(10)),
    (Duration::from_secs(10), Duration::from_millis(50)),
    (Duration::MAX, Duration::from_millis(250)),
];
/// The most the file holds, in bytes: its newest half stays.
const MOST: u64 = 512 * 1024;
/// Different places kept of one freeze, those it was most in, and functions of each, the innermost.
const PLACES: usize = 5;
const FUNCTIONS: usize = 24;

/// One time the window stood still.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Freeze {
    /// When it began (seconds).
    pub at: f64,
    pub seconds: f64,
    /// The shares of it (0 to 1) its thread was at work, and was waiting for something else (a file, a lock, another
    /// program). What's left: ready to go on, the machine too busy to let it.
    pub worked: f64,
    pub waited: f64,
    /// It ended; false: the app was quit, or went, while it was frozen.
    pub ended: bool,
    /// The app's build, as it's shown.
    #[serde(default)]
    pub build: Option<String>,
    /// Where it was, the most first.
    pub places: Vec<Place>,
}

/// Somewhere it was found while it was frozen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// The share of the looks that found it there (0 to 1).
    pub share: f64,
    /// The functions it was in, the innermost first: Baude's own, and the last few of the system's or a library's.
    pub functions: Vec<String>,
}

impl Place {
    /// Baude's own function it was in, the innermost; the innermost of any if none was.
    pub fn function(&self) -> Option<&str> {
        self.functions.iter().find(|f| ours(f)).or(self.functions.first()).map(String::as_str)
    }
}

/// When the window's thread last took something up, or went to wait for more.
struct Beats {
    since: Instant,
    /// Nanoseconds since then, twice over (now); one more: it's waiting for something to do.
    last: AtomicU64,
    /// The last time it was at one thing for LONG: when it took that up, and was done with it (as last).
    long: AtomicU64,
    till: AtomicU64,
    /// The thread that looks has nothing to look at: it's woken.
    resting: AtomicBool,
    looks: OnceLock<Thread>,
}

impl Beats {
    fn new() -> Self {
        Self { since: Instant::now(), last: AtomicU64::new(1), long: AtomicU64::new(0), till: AtomicU64::new(0), resting: AtomicBool::new(false), looks: OnceLock::new() }
    }

    /// (never 0, which long starts as)
    fn now(&self) -> u64 {
        (self.since.elapsed().as_nanos() as u64 + 1) << 1
    }

    /// The window's thread has done what it was at. waits: nothing else is there for it to do.
    fn beat(&self, waits: bool) {
        let (now, last) = (self.now(), self.last.load(SeqCst));
        if last & 1 == 0 && Duration::from_nanos(now.saturating_sub(last) >> 1) >= LONG {
            self.till.store(now, SeqCst);
            self.long.store(last, SeqCst);
        }
        self.last.store(now | u64::from(waits), SeqCst);
        if !waits && self.resting.load(SeqCst) && self.resting.swap(false, SeqCst)
            && let Some(looks) = self.looks.get()
        {
            looks.unpark();
        }
    }

    /// When it was done with what it took up then: as it said itself, not as it was noticed. None: it wasn't at it for
    /// LONG after all (this thread was held up as it looked).
    fn done(&self, began: u64) -> Option<u64> {
        let (long, till) = (self.long.load(SeqCst), self.till.load(SeqCst));
        // (frozen again since, before that was looked at: about when)
        if long == began { Some(till) } else { (long > began).then(|| self.last.load(SeqCst)) }
    }

    /// Till it's been at one thing for LONG: when it took that up. None: it's over (stop).
    fn frozen(&self, stop: &AtomicBool) -> Option<u64> {
        while !stop.load(SeqCst) {
            let last = self.last.load(SeqCst);
            if last & 1 == 1 {
                self.resting.store(true, SeqCst);
                // (taken up something meanwhile: that one may not have seen it rest)
                if self.last.load(SeqCst) == last {
                    std::thread::park();
                }
                self.resting.store(false, SeqCst);
                continue;
            }
            let been = Duration::from_nanos(self.now().saturating_sub(last) >> 1);
            if been >= LONG {
                return Some(last);
            }
            std::thread::sleep(LONG - been + Duration::from_millis(1));
        }
        None
    }
}

/// What's seen of the window's thread at a look.
#[derive(Clone, Copy)]
struct Look {
    /// How long it's worked since it started.
    worked: Duration,
    waits: bool,
}

/// A thread that can be looked at from another.
trait Looked {
    /// How it is, and where: the addresses it's in, the innermost first, into at (as many as fit), how many.
    fn look(&self, at: &mut [usize]) -> Option<(Look, usize)>;
    /// The function at an address, as it was compiled.
    fn name(at: usize) -> Option<String>;
}

/// Freezes looked for till stop, each told as it ends (and, while it lasts, after 1, 2, 4… seconds, not ended).
fn watch<L: Looked>(beats: &Beats, thread: &L, stop: &AtomicBool, mut tell: impl FnMut(Freeze)) {
    while let Some(began) = beats.frozen(stop) {
        let at = crate::when::now() - Duration::from_nanos(beats.now().saturating_sub(began) >> 1).as_secs_f64();
        let mut found: HashMap<Vec<usize>, u32> = HashMap::new();
        let mut names = HashMap::new();
        let mut buffer = [0usize; 192];
        let (mut looks, mut waits) = (0u32, 0u32);
        let (mut first, mut worked) = (None, 0.);
        let mut told = Duration::from_secs(1);
        loop {
            let ended = beats.last.load(SeqCst) != began;
            let Some(till) = (if ended { beats.done(began) } else { Some(beats.now()) }) else { break };
            let lasted = Duration::from_nanos(till.saturating_sub(began) >> 1);
            if ended || lasted >= told {
                tell(Freeze {
                    at,
                    seconds: lasted.as_secs_f64(),
                    worked,
                    waited: (f64::from(waits) / f64::from(looks.max(1))).min(1. - worked),
                    ended,
                    build: None,
                    places: places::<L>(&found, looks, &mut names),
                });
                told *= 2;
            }
            if ended || stop.load(SeqCst) {
                break;
            }
            let now = Instant::now();
            if let Some((look, n)) = thread.look(&mut buffer) {
                let (since, before) = *first.get_or_insert((now, look.worked));
                let over = (now - since).as_secs_f64();
                worked = if over > 0. { ((look.worked.saturating_sub(before)).as_secs_f64() / over).min(1.) } else { f64::from(u8::from(!look.waits)) };
                looks += 1;
                waits += u32::from(look.waits);
                *found.entry(buffer[..n].to_vec()).or_default() += 1;
            }
            let each = LOOKS.iter().find(|(till, _)| lasted < *till).map_or(LONG, |(_, each)| *each);
            std::thread::sleep(each);
        }
    }
}

/// Where it was found, by its functions' names, the most first: the same functions of Baude's are one place, whatever of
/// a library's or the system's was found further in (the most of them kept).
fn places<L: Looked>(found: &HashMap<Vec<usize>, u32>, looks: u32, names: &mut HashMap<usize, Option<String>>) -> Vec<Place> {
    let mut by: HashMap<Vec<String>, HashMap<Vec<String>, u32>> = HashMap::new();
    for (at, n) in found {
        let mut functions: Vec<String> = Vec::new();
        for (i, a) in at.iter().enumerate() {
            let Some(name) = names.entry(*a).or_insert_with(|| L::name(*a).map(|n| plain(&n)).filter(|n| !n.is_empty())) else { continue };
            // (the last few of anything's; further out Baude's own alone)
            if (i < 3 || ours(name)) && functions.last() != Some(name) {
                functions.push(name.clone());
            }
        }
        functions.truncate(FUNCTIONS);
        let own: Vec<String> = functions.iter().filter(|f| ours(f)).cloned().collect();
        let place = if own.is_empty() { functions.clone() } else { own };
        *by.entry(place).or_default().entry(functions).or_default() += n;
    }
    let mut all: Vec<Place> = by
        .into_values()
        .filter_map(|further| {
            let n: u32 = further.values().sum();
            let (functions, _) = further.into_iter().max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))?;
            Some(Place { share: f64::from(n) / f64::from(looks.max(1)), functions })
        })
        .collect();
    all.sort_by(|a, b| b.share.total_cmp(&a.share).then_with(|| a.functions.cmp(&b.functions)));
    all.truncate(PLACES);
    all
}

/// Whether a function (plain) is Baude's own code's.
fn ours(function: &str) -> bool {
    const OURS: [&str; 6] = ["frontend_gpui", "client_core", "gpui_kit", "record", "emission", "multiplex"];
    let Some((krate, _)) = function.split_once("::") else { return false };
    OURS.contains(&krate) || krate.starts_with("baude_")
}

/// A function's name without what it was made with: no type parameters, closures nor traits' names, so that one
/// function is one name (`<a::B as c::D<e>>::f::<g>::{closure#0}` is a::B::f).
fn plain(name: &str) -> String {
    let name = format!("{:#}", rustc_demangle::demangle(name));
    let mut out = String::new();
    let mut rest = name.as_str();
    while let Some(c) = rest.chars().next() {
        let (open, close) = match c {
            '<' => ('<', '>'),
            '{' => ('{', '}'),
            _ => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
                continue;
            }
        };
        let (mut depth, mut end, mut trait_at, mut before) = (0, rest.len(), None, ' ');
        for (i, d) in rest.char_indices() {
            if d == open {
                depth += 1;
            } else if d == close && before != '-' {
                depth -= 1;
                if depth == 0 {
                    end = i;
                    break;
                }
            } else if depth == 1 && trait_at.is_none() && rest[i..].starts_with(" as ") {
                trait_at = Some(i);
            }
            before = d;
        }
        if open == '<' && out.is_empty() {
            out = plain(&rest[1..trait_at.unwrap_or(end).max(1)]);
        } else {
            out.truncate(out.trim_end_matches("::").len());
        }
        rest = rest.get(end + 1..).unwrap_or_default();
    }
    out
}

/// Where an app's freezes are kept.
pub fn path(app: &str) -> Option<PathBuf> {
    Some(crate::crash::log_path(app)?.with_file_name(format!("{app}-freezes.jsonl")))
}

/// The one that's going on in this process, there till it ends: <app>-freezes.<pid>.now.
fn going_on(path: &Path) -> PathBuf {
    path.with_extension(format!("{}.now", std::process::id()))
}

/// What a file is now: another once something's written in it.
pub type Seen = Option<(std::time::SystemTime, u64)>;

pub fn seen(path: &Path) -> Seen {
    let is = std::fs::metadata(path).ok()?;
    Some((is.modified().ok()?, is.len()))
}

fn read_lines(text: &str) -> Vec<Freeze> {
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// The freezes kept at path, the newest first.
pub fn read(path: &Path) -> Vec<Freeze> {
    let mut all = std::fs::read_to_string(path).map(|t| read_lines(&t)).unwrap_or_default();
    all.reverse();
    all
}

/// One kept: written at the file's end, its older half dropped once it's full. One not ended yet is kept apart.
fn keep(path: &Path, freeze: &Freeze) -> std::io::Result<()> {
    let line = serde_json::to_string(freeze)? + "\n";
    let now = going_on(path);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if !freeze.ended {
        return std::fs::write(now, line);
    }
    append(path, &line)?;
    if now.exists() { std::fs::remove_file(now) } else { Ok(()) }
}

fn append(path: &Path, line: &str) -> std::io::Result<()> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() + line.len() as u64 >= MOST) {
        let text = std::fs::read_to_string(path)?;
        let from = text[..].char_indices().map(|(i, _)| i).find(|i| *i >= text.len() / 2).unwrap_or(0);
        let from = text[from..].find('\n').map_or(text.len(), |i| from + i + 1);
        let half = path.with_extension(format!("{}.half", std::process::id()));
        std::fs::write(&half, &text[from..])?;
        std::fs::rename(half, path)?;
    }
    // (on a line of its own, though the last was cut short)
    std::fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(format!("\n{line}").as_bytes())
}

/// Those that were going on as the app went (quit while it was frozen): kept with the others. (Not another of it that's
/// open still: lives says.)
fn keep_last(path: &Path, lives: impl Fn(i32) -> bool) -> std::io::Result<()> {
    let (Some(dir), Some(start)) = (path.parent(), path.file_stem().and_then(|s| s.to_str())) else { return Ok(()) };
    let Ok(all) = std::fs::read_dir(dir) else { return Ok(()) };
    for file in all.flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let Some(pid) = name.strip_prefix(start).and_then(|n| n.strip_prefix('.')?.strip_suffix(".now")?.parse().ok()) else { continue };
        if lives(pid) {
            continue;
        }
        if let Some(freeze) = std::fs::read_to_string(file.path()).ok().and_then(|t| read_lines(&t).pop()) {
            append(path, &(serde_json::to_string(&freeze)? + "\n"))?;
        }
        std::fs::remove_file(file.path())?;
    }
    Ok(())
}

/// This app's freezes kept from here on: called once, on the window's thread, before its window opens. (On macOS: no
/// other system's window thread is looked at yet.)
pub fn install(app: &'static str) {
    #[cfg(target_os = "macos")]
    {
        let Some(path) = path(app) else { return };
        let beats = std::sync::Arc::new(Beats::new());
        let Some(thread) = mac::Window::here(&beats) else { return };
        let looks = std::sync::Arc::clone(&beats);
        let spawned = std::thread::Builder::new().name("freezes".into()).spawn(move || {
            let _ = looks.looks.set(std::thread::current());
            mac::hurried();
            let said = |r: std::io::Result<()>| if let Err(e) = r { eprintln!("baude: a freeze wasn't written: {e}") };
            said(keep_last(&path, mac::lives));
            watch(&looks, &thread, &AtomicBool::new(false), |mut freeze| {
                freeze.build = Some(crate::app_update::running_build().label());
                said(keep(&path, &freeze));
            });
        });
        if let Err(e) = spawned {
            eprintln!("baude: the window's freezes aren't looked for: {e}");
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

#[cfg(test)]
mod tests;
