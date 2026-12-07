//! The machine as baudelib/telemetry.py samples it, without starting a program where it can help it: its memory,
//! swap and memory pressure (macOS's host_statistics64 and sysctl, Linux's /proc), its processes' CPU and memory
//! (libproc's proc_pidinfo, /proc), their command lines, the home folder's disk, the disks' bytes read and written
//! (IOKit's through ioreg, /proc/diskstats), the battery (pmset, /sys) and how long since the last input (macOS's
//! CoreGraphics, found at run time as Python's ctypes finds it).

#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "macos")]
use std::process::Command;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::sync::OnceLock;
use std::{collections::BTreeMap, time::Duration};

use serde_json::{Map, Value, json};

/// The load averages, each rounded to 2 places, or None.
pub(crate) fn load() -> Value {
    #[cfg(unix)]
    {
        let mut avg = [0f64; 3];
        // SAFETY: getloadavg fills at most 3 doubles of the array it's given.
        let n = unsafe { libc::getloadavg(avg.as_mut_ptr(), 3) };
        if n != 3 {
            return Value::Null;
        }
        json!(avg.iter().map(|x| round(*x, 2)).collect::<Vec<_>>())
    }
    #[cfg(not(unix))]
    {
        Value::Null
    }
}

/// Python's round(x, places): the exact value rounded half to even.
pub(crate) fn round(x: f64, places: usize) -> f64 {
    format!("{x:.places$}").parse().unwrap_or(x)
}

/// This machine's memory, swap and memory pressure, as a TelemetrySample's fields (each None where it can't be told).
pub(crate) fn memory() -> Map<String, Value> {
    let mut out = Map::new();
    for k in [
        "memory_total",
        "memory_used",
        "swap_total",
        "swap_used",
        "memory_pressure",
        "memory_stall",
    ] {
        out.insert(k.into(), Value::Null);
    }
    #[cfg(target_os = "macos")]
    out.extend(mac_memory());
    #[cfg(target_os = "linux")]
    out.extend(linux_memory());
    out
}

#[cfg(target_os = "macos")]
fn sysctl<T: Default>(name: &str) -> Option<T> {
    let mut value = T::default();
    let mut size = std::mem::size_of::<T>();
    let name = std::ffi::CString::new(name).ok()?;
    // SAFETY: value is size bytes long; sysctlbyname writes at most that many.
    let got = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&raw mut value).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (got == 0).then_some(value)
}

#[cfg(target_os = "macos")]
fn mac_memory() -> Map<String, Value> {
    let mut out = Map::new();
    let (Some(total), Some(page)) = (sysctl::<u64>("hw.memsize"), sysctl::<u64>("hw.pagesize"))
    else {
        return out;
    };
    out.insert("memory_total".into(), json!(total));
    #[allow(deprecated)]
    // SAFETY: vm_statistics64 is plain data; host_statistics64 fills count 32-bit words of it.
    unsafe {
        let mut vm: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = (std::mem::size_of::<libc::vm_statistics64>() / 4) as u32;
        if libc::host_statistics64(
            libc::mach_host_self(),
            libc::HOST_VM_INFO64,
            (&raw mut vm).cast(),
            &mut count,
        ) == 0
        {
            // Activity Monitor's Memory Used: app memory (anonymous, less purgeable), wired and compressed
            let used = (u64::from(vm.internal_page_count)
                .saturating_sub(u64::from(vm.purgeable_count))
                + u64::from(vm.wire_count)
                + u64::from(vm.compressor_page_count))
                * page;
            out.insert("memory_used".into(), json!(used));
        }
    }
    if let Some(swap) = sysctl::<libc::xsw_usage>("vm.swapusage") {
        out.insert("swap_total".into(), json!(swap.xsu_total));
        out.insert("swap_used".into(), json!(swap.xsu_used));
    }
    if let Some(level) = sysctl::<u32>("kern.memorystatus_vm_pressure_level") {
        out.insert(
            "memory_pressure".into(),
            match level {
                1 => json!("normal"),
                2 => json!("warning"),
                4 => json!("critical"),
                _ => Value::Null,
            },
        );
    }
    out
}

#[cfg(target_os = "linux")]
fn linux_memory() -> Map<String, Value> {
    let mut out = Map::new();
    if let Ok(text) = fs::read_to_string("/proc/meminfo") {
        let info: BTreeMap<&str, Option<u64>> = text
            .lines()
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| {
                (
                    k,
                    v.split_whitespace()
                        .next()
                        .and_then(|n| n.parse::<u64>().ok())
                        .map(|n| n * 1024),
                )
            })
            .collect();
        if let (Some(Some(total)), Some(Some(avail))) =
            (info.get("MemTotal"), info.get("MemAvailable"))
        {
            out.insert("memory_total".into(), json!(total));
            out.insert("memory_used".into(), json!(*total as i64 - *avail as i64));
            if let Some(Some(swap)) = info.get("SwapTotal") {
                let free = info.get("SwapFree").copied().flatten().unwrap_or(0);
                out.insert("swap_total".into(), json!(swap));
                out.insert("swap_used".into(), json!(*swap as i64 - free as i64));
            }
        }
    }
    if let Ok(text) = fs::read_to_string("/proc/pressure/memory")
        && let Some(line) = text.lines().next()
    {
        let some: BTreeMap<&str, &str> = line
            .split_whitespace()
            .skip(1)
            .filter_map(|kv| kv.split_once('='))
            .collect();
        if let Some(avg) = some.get("avg10").and_then(|v| v.parse::<f64>().ok()) {
            out.insert("memory_stall".into(), json!(avg));
        }
    }
    out
}

/// {pid: (CPU seconds so far, resident bytes)} of those still running.
#[allow(deprecated)]
pub(crate) fn proc_stats(pids: &[u32]) -> BTreeMap<u32, (f64, u64)> {
    let mut out = BTreeMap::new();
    #[cfg(target_os = "macos")]
    {
        static TIMEBASE: OnceLock<f64> = OnceLock::new();
        let tick = *TIMEBASE.get_or_init(|| {
            let mut tb = libc::mach_timebase_info { numer: 0, denom: 0 };
            // SAFETY: fills the struct it's given.
            #[allow(deprecated)]
            unsafe {
                libc::mach_timebase_info(&mut tb);
            }
            if tb.denom == 0 {
                1e-9
            } else {
                f64::from(tb.numer) / f64::from(tb.denom) / 1e9
            }
        });
        for &pid in pids {
            // SAFETY: proc_taskinfo is plain data; proc_pidinfo writes at most its size.
            unsafe {
                let mut info: libc::proc_taskinfo = std::mem::zeroed();
                let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
                if libc::proc_pidinfo(
                    pid as i32,
                    libc::PROC_PIDTASKINFO,
                    0,
                    (&raw mut info).cast(),
                    size,
                ) == size
                {
                    out.insert(
                        pid,
                        (
                            (info.pti_total_user + info.pti_total_system) as f64 * tick,
                            info.pti_resident_size,
                        ),
                    );
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        // SAFETY: sysconf only reads.
        let (clk, page) = unsafe {
            (
                libc::sysconf(libc::_SC_CLK_TCK) as f64,
                libc::sysconf(libc::_SC_PAGESIZE) as u64,
            )
        };
        for &pid in pids {
            let (Ok(stat), Ok(statm)) = (
                fs::read_to_string(format!("/proc/{pid}/stat")),
                fs::read_to_string(format!("/proc/{pid}/statm")),
            ) else {
                continue;
            };
            let Some((_, rest)) = stat.rsplit_once(')') else {
                continue;
            };
            let fields: Vec<&str> = rest.split_whitespace().collect();
            let (Some(Ok(utime)), Some(Ok(stime)), Some(Ok(rss))) = (
                fields.get(11).map(|v| v.parse::<u64>()),
                fields.get(12).map(|v| v.parse::<u64>()),
                statm.split_whitespace().nth(1).map(|v| v.parse::<u64>()),
            ) else {
                continue;
            };
            out.insert(pid, ((utime + stime) as f64 / clk, rss * page));
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let _ = pids;
    out
}

/// {pid: its command line} of those still running.
pub(crate) fn commands(pids: &[u32]) -> BTreeMap<u32, String> {
    let mut out = BTreeMap::new();
    for &pid in pids {
        #[cfg(target_os = "macos")]
        if let Some(text) = mac_args(pid) {
            out.insert(pid, text);
        }
        #[cfg(target_os = "linux")]
        if let Ok(raw) = fs::read(format!("/proc/{pid}/cmdline")) {
            let raw: Vec<u8> = raw
                .into_iter()
                .map(|b| if b == 0 { b' ' } else { b })
                .collect();
            out.insert(pid, String::from_utf8_lossy(&raw).into_owned());
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let _ = pid;
    }
    out
}

#[cfg(target_os = "macos")]
fn mac_args(pid: u32) -> Option<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as i32];
    let mut size = 0usize;
    // SAFETY: the first call only asks the size; the second writes at most size bytes into buf.
    unsafe {
        if libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
            || size == 0
        {
            return None;
        }
        let mut buf = vec![0u8; size];
        if libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return None;
        }
        buf.truncate(size);
        let argc = u32::from_ne_bytes(buf.get(..4)?.try_into().ok()?) as usize;
        let rest = &buf[4..];
        let after_path = rest
            .iter()
            .position(|&b| b == 0)
            .map_or(&rest[rest.len()..], |i| &rest[i + 1..]);
        let start = after_path
            .iter()
            .position(|&b| b != 0)
            .unwrap_or(after_path.len());
        let args: Vec<&[u8]> = after_path[start..].split(|&b| b == 0).take(argc).collect();
        Some(String::from_utf8_lossy(&args.join(&b' ')).into_owned())
    }
}

/// The home folder's disk's size and use, as a TelemetrySample's fields.
pub(crate) fn disk_space() -> Map<String, Value> {
    let mut out = Map::new();
    #[cfg(unix)]
    {
        let home = crate::state::home();
        let path = std::ffi::CString::new(home.as_os_str().as_encoded_bytes()).unwrap_or_default();
        // SAFETY: statvfs fills the struct it's given.
        let got = unsafe {
            let mut st: libc::statvfs = std::mem::zeroed();
            (libc::statvfs(path.as_ptr(), &mut st) == 0).then_some(st)
        };
        match got {
            Some(st) => {
                // shutil.disk_usage's: total f_blocks·f_frsize, used (f_blocks - f_bfree)·f_frsize
                let frsize = st.f_frsize as u64;
                out.insert("disk_total".into(), json!(st.f_blocks as u64 * frsize));
                out.insert(
                    "disk_used".into(),
                    json!((st.f_blocks as u64 - st.f_bfree as u64) * frsize),
                );
            }
            None => {
                out.insert("disk_total".into(), Value::Null);
                out.insert("disk_used".into(), Value::Null);
            }
        }
    }
    #[cfg(not(unix))]
    {
        out.insert("disk_total".into(), Value::Null);
        out.insert("disk_used".into(), Value::Null);
    }
    out
}

#[cfg(target_os = "macos")]
fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut text);
        text
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    reader.join().ok()
}

/// (bytes read, bytes written) by this machine's disks since it started, or None.
pub(crate) fn disk_bytes() -> Option<(u64, u64)> {
    #[cfg(target_os = "macos")]
    {
        let text = run(
            "ioreg",
            &[
                "-r",
                "-c",
                "IOBlockStorageDriver",
                "-k",
                "Statistics",
                "-d",
                "1",
            ],
        )?;
        let sum = |key: &str| -> u64 {
            let re = regex::Regex::new(&format!(r#""{}"=(\d+)"#, regex::escape(key))).unwrap();
            re.captures_iter(&text)
                .filter_map(|c| c[1].parse::<u64>().ok())
                .sum()
        };
        let (read, wrote) = (sum("Bytes (Read)"), sum("Bytes (Write)"));
        (!text.is_empty()).then_some((read, wrote))
    }
    #[cfg(target_os = "linux")]
    {
        let layered = |d: &str| {
            fs::read_dir(format!("/sys/block/{d}/slaves")).is_ok_and(|mut r| r.next().is_some())
        };
        let disks: std::collections::BTreeSet<String> = fs::read_dir("/sys/block")
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|d| {
                !["loop", "ram", "zram", "dm-", "md", "nbd", "sr"]
                    .iter()
                    .any(|p| d.starts_with(p))
                    && !layered(d)
            })
            .collect();
        let (mut read, mut wrote) = (0u64, 0u64);
        for line in fs::read_to_string("/proc/diskstats").ok()?.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() > 9 && disks.contains(parts[2]) {
                read += parts[5].parse::<u64>().ok()? * 512;
                wrote += parts[9].parse::<u64>().ok()? * 512;
            }
        }
        Some((read, wrote))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// This machine's battery, as a TelemetrySample's fields: its charge (percent) and whether it's charging.
pub(crate) fn battery() -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("battery".into(), Value::Null);
    out.insert("battery_charging".into(), Value::Null);
    #[cfg(target_os = "macos")]
    {
        static RE: OnceLock<regex::Regex> = OnceLock::new();
        let re = RE.get_or_init(|| regex::Regex::new(r"(\d+)%;\s*([\w ]+?);").unwrap());
        if let Some(text) = run("pmset", &["-g", "batt"])
            && let Some(m) = re.captures(&text)
            && let Ok(level) = m[1].parse::<i64>()
        {
            out.insert("battery".into(), json!(level));
            out.insert(
                "battery_charging".into(),
                json!(matches!(
                    m[2].trim(),
                    "charging" | "charged" | "finishing charge"
                )),
            );
        }
    }
    #[cfg(target_os = "linux")]
    if let Ok(dir) = fs::read_dir("/sys/class/power_supply") {
        let mut names: Vec<_> = dir.filter_map(Result::ok).map(|e| e.path()).collect();
        names.sort();
        for base in names {
            let read = |f: &str| fs::read_to_string(base.join(f)).map(|t| t.trim().to_owned());
            if read("type").ok().as_deref() != Some("Battery") {
                continue;
            }
            let Ok(Ok(level)) = read("capacity").map(|c| c.parse::<i64>()) else {
                continue;
            };
            out.insert("battery".into(), json!(level));
            let Ok(status) = read("status") else { continue };
            out.insert(
                "battery_charging".into(),
                json!(matches!(status.as_str(), "Charging" | "Full")),
            );
            break;
        }
    }
    out
}

/// Seconds since the session's last input (macOS's CGEventSourceSecondsSinceLastEventType), or None where it
/// can't be told.
pub(crate) fn idle_seconds() -> Option<f64> {
    #[cfg(target_os = "macos")]
    {
        type Since = unsafe extern "C" fn(i32, u32) -> f64;
        static FOUND: OnceLock<Option<usize>> = OnceLock::new();
        let found = *FOUND.get_or_init(|| {
            // SAFETY: dlopen/dlsym with NUL-terminated names; the symbol's type is CoreGraphics' own.
            unsafe {
                let lib = libc::dlopen(
                    c"/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics".as_ptr(),
                    libc::RTLD_LAZY,
                );
                if lib.is_null() {
                    return None;
                }
                let sym = libc::dlsym(lib, c"CGEventSourceSecondsSinceLastEventType".as_ptr());
                (!sym.is_null()).then_some(sym as usize)
            }
        });
        // SAFETY: found is the function's address, of type Since.
        found.map(|f| unsafe { std::mem::transmute::<usize, Since>(f)(0, 0xFFFF_FFFF) })
    }
    #[cfg(not(target_os = "macos"))]
    None
}
