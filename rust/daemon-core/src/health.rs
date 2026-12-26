//! A host's health, as its heads show it: what's wrong on this machine now (memory pressure,
//! disk pressure), whether its last run was OOM killed, and the memory it and its agents take. Looked at again every
//! LOOK_S by one timer task, the work off the runtime's threads; heads told when what's wrong changes.

use std::{fs, path::Path, time::Duration};

use baude_wire::types as wire;
use serde::{Deserialize, Serialize};

use crate::{given, state::{now, output, read_kept, write_atomic}};

pub(crate) const LOOK: Duration = Duration::from_secs(15);
/// Bytes free where the host keeps its state, below which: disk pressure.
const DISK_LOW: u64 = 1 << 30;
/// Linux PSI: the share of the last 10 s some task stalled on memory, from which: pressure.
const STALL_PRESSURE: f64 = 10.0;
/// In the state folder while it runs: {pid, at}; a clean stop takes it away.
const BEAT: &str = "heartbeat.json";

#[derive(Default)]
pub(crate) struct Health {
    now: wire::Health,
    /// When it was killed, if the run before this one was.
    oom: Option<f64>,
}

/// What one look found.
pub(crate) struct Look(wire::Health);

impl Health {
    /// The run before's heartbeat read, this run's written, and a first look taken.
    pub fn start(dir: &Path, agents: &[u32]) -> Self {
        let was = read_kept::<Beat>(&dir.join(BEAT)).map(|beat| (beat.pid, beat.at));
        beat(dir);
        let oom = was
            .filter(|(pid, _)| *pid != u64::from(std::process::id()))
            .filter(|(pid, at)| oom_killed(*pid, *at))
            .map(|(_, at)| at);
        let mut health = Self { oom, ..Self::default() };
        let look = look(dir, agents, health.oom);
        health.apply(look);
        health
    }

    /// A look's findings kept; whether what's wrong changed.
    pub fn apply(&mut self, look: Look) -> bool {
        let key = |items: &[wire::HealthItem]| -> Vec<_> {
            items.iter().map(|i| (i.kind, i.level.clone(), i.at.clone())).collect()
        };
        let changed = key(&look.0.items) != key(&self.now.items);
        self.now = look.0;
        changed
    }

    pub fn oom(&self) -> Option<f64> {
        self.oom
    }

    /// A head's said it's been seen: an OOM kill's report goes (the others go as they stop being true).
    pub fn seen(&mut self, kind: wire::HealthSeenKind) -> bool {
        if kind == wire::HealthSeenKind::Oom && self.oom.take().is_some() {
            self.now.items.retain(|i| i.kind != wire::HealthItemKind::Oom);
            return true;
        }
        false
    }

    pub fn state(&self) -> wire::Health {
        self.now.clone()
    }
}

/// A run's heartbeat, as it's kept.
#[derive(Deserialize, Serialize)]
struct Beat {
    pid: u64,
    at: f64,
}

/// macOS's report of what it killed for memory, as far as it's read.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Killed {
    #[serde(deserialize_with = "given::each")]
    processes: Vec<KilledProcess>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct KilledProcess {
    #[serde(deserialize_with = "given::whole")]
    pid: Option<i64>,
    /// Why it was killed (the others are only listed).
    #[serde(deserialize_with = "given::truthy")]
    reason: bool,
}

/// Whether macOS's report says it killed this process.
fn names_killed(report: &str, pid: u64) -> bool {
    given::parse(report.as_bytes()).is_some_and(|given::Object(Killed { processes })| {
        processes.iter().any(|p| p.reason && p.pid.and_then(|p| u64::try_from(p).ok()) == Some(pid))
    })
}

/// The heartbeat written: this run's pid and the time.
pub(crate) fn beat(dir: &Path) {
    let _ = write_atomic(
        &dir.join(BEAT),
        &crate::atomic::dumps(&Beat { pid: std::process::id().into(), at: now() }, None),
    );
}

/// A clean stop: the heartbeat taken away, so the next start knows this run wasn't killed.
pub(crate) fn stop(dir: &Path) {
    let _ = fs::remove_file(dir.join(BEAT));
}

/// This machine's state now: memory and disk pressure, an OOM kill before, the memory it and its agents take.
pub(crate) fn look(dir: &Path, agents: &[u32], oom: Option<f64>) -> Look {
    let mut items = Vec::new();
    let (total, pressure, stall) = machine_memory();
    if matches!(pressure, Some("warning" | "critical")) || stall.unwrap_or(0.0) >= STALL_PRESSURE {
        items.push(wire::HealthItem {
            kind: wire::HealthItemKind::Memory,
            level: Some(Some(pressure.unwrap_or("warning").to_owned())),
            ..Default::default()
        });
    }
    if let Some(free) = disk_free(dir)
        && free < DISK_LOW
    {
        items.push(wire::HealthItem {
            kind: wire::HealthItemKind::Disk,
            free: Some(Some((free as i64).into())),
            ..Default::default()
        });
    }
    if let Some(at) = oom {
        items.push(wire::HealthItem {
            kind: wire::HealthItemKind::Oom,
            at: Some(Some(crate::state::number(at))),
            ..Default::default()
        });
    }
    let bytes = |b: Option<u64>| Some(b.map(|b| (b as i64).into()));
    let memory = wire::HealthMemory {
        total: bytes(total),
        host: bytes(rss(&[std::process::id()])),
        agents: bytes(rss(agents)),
    };
    Look(wire::Health { items, memory })
}

/// The memory pids take now, in bytes (resident), all told; None if it can't be told.
fn rss(pids: &[u32]) -> Option<u64> {
    let pids: Vec<String> = pids.iter().filter(|p| **p > 0).map(u32::to_string).collect();
    if pids.is_empty() {
        return Some(0);
    }
    let out = output("ps", &["-o", "rss=", "-p", &pids.join(",")])?;
    Some(out.split_whitespace().filter_map(|x| x.parse::<u64>().ok()).sum::<u64>() * 1024)
}

#[cfg(unix)]
pub(crate) fn disk_free(dir: &Path) -> Option<u64> {
    let path = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: path is NUL-terminated and st is a valid out-pointer.
    (unsafe { libc::statvfs(path.as_ptr(), &mut st) } == 0)
        .then(|| st.f_bavail as u64 * st.f_frsize as u64)
}

#[cfg(windows)]
pub(crate) fn disk_free(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt as _;
    let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: path is NUL-terminated, free a valid out-pointer, and the others may be null.
    let told = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(path.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
    };
    (told != 0).then_some(free)
}

/// (total bytes, macOS's pressure level, Linux's PSI some avg10), each None if it can't be told.
#[cfg(target_os = "macos")]
fn machine_memory() -> (Option<u64>, Option<&'static str>, Option<f64>) {
    fn sysctl<T: Default>(name: &str) -> Option<T> {
        let name = std::ffi::CString::new(name).ok()?;
        let mut value = T::default();
        let mut size = std::mem::size_of::<T>();
        // SAFETY: value is a T-sized out-buffer and size says so.
        let ok = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&mut value as *mut T).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        } == 0;
        ok.then_some(value)
    }
    let total = sysctl::<u64>("hw.memsize");
    let pressure =
        sysctl::<i32>("kern.memorystatus_vm_pressure_level").and_then(|level| match level {
            1 => Some("normal"),
            2 => Some("warning"),
            4 => Some("critical"),
            _ => None,
        });
    (total, pressure, None)
}

#[cfg(target_os = "linux")]
fn machine_memory() -> (Option<u64>, Option<&'static str>, Option<f64>) {
    let total = fs::read_to_string("/proc/meminfo").ok().and_then(|info| {
        info.lines()
            .find_map(|l| l.strip_prefix("MemTotal:"))
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .map(|kb| kb * 1024)
    });
    let stall = fs::read_to_string("/proc/pressure/memory")
        .ok()
        .and_then(|text| {
            text.lines()
                .next()?
                .split_whitespace()
                .find_map(|kv| kv.strip_prefix("avg10="))?
                .parse()
                .ok()
        });
    (total, None, stall)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn machine_memory() -> (Option<u64>, Option<&'static str>, Option<f64>) {
    (None, None, None)
}

/// Did the system kill pid for memory, from about since on (macOS: a JetsamEvent report naming it; Linux: the
/// kernel's OOM killer's line for it)?
fn oom_killed(pid: u64, since: f64) -> bool {
    if cfg!(target_os = "macos") {
        let home = crate::state::home().join("Library/Logs/DiagnosticReports");
        for folder in [Path::new("/Library/Logs/DiagnosticReports"), home.as_path()] {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !name.starts_with("JetsamEvent-") || !name.ends_with(".ips") {
                    continue;
                }
                let fresh = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                    .is_some_and(|m| m.as_secs_f64() >= since - 60.0);
                let Ok(text) = fs::read_to_string(entry.path()) else {
                    continue;
                };
                let Some((_, body)) = text.split_once('\n') else {
                    continue;
                };
                if fresh && names_killed(body, pid) {
                    return true;
                }
            }
        }
        return false;
    }
    let journal = format!("@{}", (since - 60.0) as i64);
    for out in [
        output(
            "journalctl",
            &["-k", "--no-pager", "-q", "--since", &journal],
        ),
        output("dmesg", &[]),
    ]
    .into_iter()
    .flatten()
    {
        let killed = format!("Killed process {pid}");
        let named = format!("pid={pid}");
        if out.lines().any(|l| {
            l.split(&killed)
                .nth(1)
                .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
                || l.contains("oom-kill")
                    && l.split(&named)
                        .nth(1)
                        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
        }) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_killed_only_with_a_reason_beside_it() {
        let report = r#"{"processes": [7, {"pid": 1}, {"pid": 2, "reason": "per-process-limit"}, {"pid": 3, "reason": ""}]}"#;
        assert_eq!([1, 2, 3, 7].map(|pid| names_killed(report, pid)), [false, true, false, false]);
        assert!(!names_killed(r#"[[{"pid": 2, "reason": "x"}]]"#, 2) && !names_killed("cut sho", 2));
    }
}
