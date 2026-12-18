//! The machine as baudelib/telemetry.py samples it, without starting a program where it can help it: its memory,
//! swap and memory pressure (macOS's host_statistics64 and sysctl, Linux's /proc), its processes' CPU and memory
//! (libproc's proc_pidinfo, /proc), their command lines, the home folder's disk, the disks' bytes read and written
//! (IOKit's registry, /proc/diskstats), the battery (IOKit's AppleSmartBattery, /sys) and how long since the last input (macOS's
//! CoreGraphics, found at run time as Python's ctypes finds it).

#[cfg(target_os = "linux")]
use std::fs;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::sync::OnceLock;
use std::collections::BTreeMap;

use baude_wire::types::TelemetrySample;

/// The load averages, each rounded to 2 places, or None.
pub(crate) fn load() -> Option<Vec<f64>> {
    #[cfg(unix)]
    {
        let mut avg = [0f64; 3];
        // SAFETY: getloadavg fills at most 3 doubles of the array it's given.
        let n = unsafe { libc::getloadavg(avg.as_mut_ptr(), 3) };
        (n == 3).then(|| avg.iter().map(|x| round(*x, 2)).collect())
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Python's round(x, places): the exact value rounded half to even.
pub(crate) fn round(x: f64, places: usize) -> f64 {
    format!("{x:.places$}").parse().unwrap_or(x)
}

/// A count of bytes as a sample has it.
fn bytes(n: u64) -> Option<Option<baude_wire::Integer>> {
    Some(Some(baude_wire::Integer::from(
        i64::try_from(n).unwrap_or(i64::MAX),
    )))
}

/// This machine's memory, swap and memory pressure, into a sample (each null where it can't be told).
pub(crate) fn memory(out: &mut TelemetrySample) {
    out.memory_total = Some(None);
    out.memory_used = Some(None);
    out.swap_total = Some(None);
    out.swap_used = Some(None);
    out.memory_pressure = Some(None);
    out.memory_stall = Some(None);
    #[cfg(target_os = "macos")]
    mac_memory(out);
    #[cfg(target_os = "linux")]
    linux_memory(out);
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
fn mac_memory(out: &mut TelemetrySample) {
    let (Some(total), Some(page)) = (sysctl::<u64>("hw.memsize"), sysctl::<u64>("hw.pagesize"))
    else {
        return;
    };
    out.memory_total = bytes(total);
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
            out.memory_used = bytes(used);
        }
    }
    if let Some(swap) = sysctl::<libc::xsw_usage>("vm.swapusage") {
        out.swap_total = bytes(swap.xsu_total);
        out.swap_used = bytes(swap.xsu_used);
    }
    if let Some(level) = sysctl::<u32>("kern.memorystatus_vm_pressure_level") {
        let pressure = match level {
            1 => Some("normal"),
            2 => Some("warning"),
            4 => Some("critical"),
            _ => None,
        };
        out.memory_pressure = Some(pressure.map(str::to_owned));
    }
}

#[cfg(target_os = "linux")]
fn linux_memory(out: &mut TelemetrySample) {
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
            out.memory_total = bytes(*total);
            out.memory_used = bytes(total.saturating_sub(*avail));
            if let Some(Some(swap)) = info.get("SwapTotal") {
                let free = info.get("SwapFree").copied().flatten().unwrap_or(0);
                out.swap_total = bytes(*swap);
                out.swap_used = bytes(swap.saturating_sub(free));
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
            out.memory_stall = Some(Some(crate::state::number(avg)));
        }
    }
}

/// This process's own memory totals, in bytes, as a memory snapshot says them (TelemetryTotal's names): rss; on
/// macOS its footprint (Activity Monitor's); on Linux its footprint as RSS and swap, and uss (what's its own alone).
/// Empty where the system can't say.
pub(crate) fn own_memory() -> Vec<(&'static str, u64)> {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: rusage_info_v2 is plain data; proc_pid_rusage writes it whole for RUSAGE_INFO_V2.
        unsafe {
            let mut info: libc::rusage_info_v2 = std::mem::zeroed();
            if libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V2, (&raw mut info).cast()) == 0 {
                return vec![("rss", info.ri_resident_size), ("footprint", info.ri_phys_footprint)];
            }
        }
        Vec::new()
    }
    #[cfg(target_os = "linux")]
    {
        // (/proc's kB lines: "VmRSS:   1234 kB")
        let field = |text: &str, key: &str| -> Option<u64> {
            let line = text.lines().find(|l| l.starts_with(key))?;
            Some(line[key.len()..].trim().trim_end_matches("kB").trim().parse::<u64>().ok()? * 1024)
        };
        let mut out = Vec::new();
        if let Ok(status) = fs::read_to_string("/proc/self/status")
            && let Some(rss) = field(&status, "VmRSS:")
        {
            out.push(("rss", rss));
            out.push(("footprint", rss + field(&status, "VmSwap:").unwrap_or(0)));
        }
        if let Ok(rollup) = fs::read_to_string("/proc/self/smaps_rollup")
            && let (Some(clean), Some(dirty)) = (field(&rollup, "Private_Clean:"), field(&rollup, "Private_Dirty:"))
        {
            out.push(("uss", clean + dirty));
        }
        out
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Vec::new()
    }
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

/// The home folder's disk's size and use, into a sample (null where it can't be told).
pub(crate) fn disk_space(out: &mut TelemetrySample) {
    out.disk_total = Some(None);
    out.disk_used = Some(None);
    #[cfg(unix)]
    {
        let home = crate::state::home();
        let path = std::ffi::CString::new(home.as_os_str().as_encoded_bytes()).unwrap_or_default();
        // SAFETY: statvfs fills the struct it's given.
        let got = unsafe {
            let mut st: libc::statvfs = std::mem::zeroed();
            (libc::statvfs(path.as_ptr(), &mut st) == 0).then_some(st)
        };
        if let Some(st) = got {
            // shutil.disk_usage's: total f_blocks·f_frsize, used (f_blocks - f_bfree)·f_frsize
            let frsize = st.f_frsize as u64;
            out.disk_total = bytes(st.f_blocks as u64 * frsize);
            out.disk_used = bytes((st.f_blocks as u64 - st.f_bfree as u64) * frsize);
        }
    }
}

/// IOKit's registry, read in place (what ioreg prints of it), so the sampler starts no program (P560).
#[cfg(target_os = "macos")]
mod iokit {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use io_kit_sys::types::io_iterator_t;
    use io_kit_sys::{
        IOIteratorNext, IOObjectRelease, IORegistryEntryCreateCFProperty, IOServiceGetMatchingServices,
        IOServiceMatching, kIOMasterPortDefault,
    };

    /// Each service of class's key property, as it's kept (none for one without it); false if none could be looked at.
    fn each(class: &str, key: &str, mut f: impl FnMut(CFType)) -> bool {
        let Ok(class) = std::ffi::CString::new(class) else { return false };
        let key = CFString::new(key);
        // SAFETY: IOServiceMatching's dictionary is taken (released) by IOServiceGetMatchingServices; each entry the
        // iterator gives, and the iterator, are released once looked at; a property is ours (the create rule).
        unsafe {
            let matching = IOServiceMatching(class.as_ptr());
            if matching.is_null() {
                return false;
            }
            let mut services: io_iterator_t = 0;
            if IOServiceGetMatchingServices(kIOMasterPortDefault, matching as _, &mut services) != 0 {
                return false;
            }
            loop {
                let entry = IOIteratorNext(services);
                if entry == 0 {
                    break;
                }
                let value = IORegistryEntryCreateCFProperty(entry, key.as_concrete_TypeRef(), std::ptr::null(), 0);
                if !value.is_null() {
                    f(CFType::wrap_under_create_rule(value));
                }
                IOObjectRelease(entry);
            }
            IOObjectRelease(services);
        }
        true
    }

    /// (bytes read, bytes written) by every block storage driver since it started, or None if none could be looked at.
    pub(super) fn disk_bytes() -> Option<(u64, u64)> {
        let (mut read, mut wrote, mut any) = (0u64, 0u64, false);
        let ok = each("IOBlockStorageDriver", "Statistics", |v| {
            let Some(stats) = v.downcast::<CFDictionary>() else { return };
            // SAFETY: a CFDictionary's keys and values are CF objects; Statistics' are strings to numbers.
            let stats: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(stats.as_concrete_TypeRef()) };
            let n = |k: &str| stats.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64());
            read += n("Bytes (Read)").unwrap_or(0).max(0) as u64;
            wrote += n("Bytes (Write)").unwrap_or(0).max(0) as u64;
            any = true;
        });
        (ok && any).then_some((read, wrote))
    }

    /// The battery's (charge, percent; charging or charged on power), or None for a machine without one.
    pub(super) fn battery() -> Option<(i64, bool)> {
        let number = |key: &str| {
            let mut got = None;
            each("AppleSmartBattery", key, |v| got = got.or_else(|| v.downcast::<CFNumber>().and_then(|n| n.to_i64())));
            got
        };
        let flag = |key: &str| {
            let mut got = None;
            each("AppleSmartBattery", key, |v| got = got.or_else(|| v.downcast::<CFBoolean>().map(bool::from)));
            got.unwrap_or(false)
        };
        let (now, most) = (number("CurrentCapacity")?, number("MaxCapacity").filter(|m| *m > 0)?);
        let level = ((now * 100 + most / 2) / most).clamp(0, 100);
        // (as pmset says "charging", "charged" or "finishing charge")
        let charging = flag("IsCharging") || flag("FullyCharged") && flag("ExternalConnected");
        Some((level, charging))
    }
}

/// (bytes read, bytes written) by this machine's disks since it started, or None.
pub(crate) fn disk_bytes() -> Option<(u64, u64)> {
    #[cfg(target_os = "macos")]
    {
        iokit::disk_bytes()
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

/// This machine's battery, into a sample: its charge (percent) and whether it's charging.
pub(crate) fn battery(out: &mut TelemetrySample) {
    out.battery = Some(None);
    out.battery_charging = Some(None);
    #[cfg(target_os = "macos")]
    {
        if let Some((level, charging)) = iokit::battery() {
            out.battery = Some(Some(level.into()));
            out.battery_charging = Some(Some(charging));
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
            out.battery = Some(Some(level.into()));
            let Ok(status) = read("status") else { continue };
            out.battery_charging = Some(Some(matches!(status.as_str(), "Charging" | "Full")));
            break;
        }
    }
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

#[cfg(all(test, target_os = "macos"))]
mod iokit_read {
    /// What the sampler reads of IOKit's registry is what ioreg and pmset say of it (only the test runs them).
    #[test]
    fn disks_and_battery_are_read_as_ioreg_and_pmset_say() {
        let out = |p: &str, a: &[&str]| std::process::Command::new(p).args(a).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let (read, wrote) = super::iokit::disk_bytes().expect("this Mac's disks");
        if let Some(text) = out("ioreg", &["-r", "-c", "IOBlockStorageDriver", "-k", "Statistics", "-d", "1"]) {
            let sum = |key: &str| -> u64 {
                regex::Regex::new(&format!(r#""{}"=(\d+)"#, regex::escape(key))).unwrap().captures_iter(&text).filter_map(|c| c[1].parse::<u64>().ok()).sum()
            };
            // (read just after: never less; the disks keep working, so at most a little more)
            let (r2, w2) = (sum("Bytes (Read)"), sum("Bytes (Write)"));
            assert!(r2 >= read && r2 - read < 1 << 30, "read {read} then ioreg {r2}");
            assert!(w2 >= wrote && w2 - wrote < 1 << 30, "wrote {wrote} then ioreg {w2}");
        }
        let battery = super::iokit::battery();
        if let Some(text) = out("pmset", &["-g", "batt"]) {
            let said = regex::Regex::new(r"(\d+)%;\s*([\w ]+?);").unwrap().captures(&text).map(|m| {
                (m[1].parse::<i64>().unwrap(), matches!(m[2].trim(), "charging" | "charged" | "finishing charge"))
            });
            match (battery, said) {
                (Some((level, charging)), Some((l2, c2))) => {
                    assert!((level - l2).abs() <= 1, "IOKit {level}% pmset {l2}%");
                    assert_eq!(charging, c2, "charging");
                }
                (None, None) => {}
                other => panic!("IOKit and pmset disagree on a battery: {other:?}"),
            }
        }
    }
}

