//! Memory let go of, given back to the system. Its allocator keeps large blocks that were freed for the next that asks,
//! and the app holds them as before: a chat of pictures left, its transcript and pictures freed, was 270 MB still.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How long after something's let go of: what goes with it (its blocks, dropped as the window's next drawn) gone too, and
/// one pass for many let go of at once.
const AFTER: Duration = Duration::from_secs(1);

static ASKED: AtomicBool = AtomicBool::new(false);

/// Something large was let go of (a chat's transcript, a window, a picture): what's free given back shortly, off the
/// caller's thread.
pub fn give_back() {
    if ASKED.swap(true, Ordering::AcqRel) {
        return;
    }
    let pass = || {
        std::thread::sleep(AFTER);
        ASKED.store(false, Ordering::Release);
        now();
    };
    if std::thread::Builder::new().name("give-back".into()).spawn(pass).is_err() {
        ASKED.store(false, Ordering::Release);
    }
}

#[cfg(target_os = "macos")]
fn now() {
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    // SAFETY: from <malloc/malloc.h>: no zone is every zone, a goal of 0 as much as can be; callable on any thread.
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn now() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> std::ffi::c_int;
    }
    // SAFETY: from <malloc.h>: it takes no pointers, and can be called on any thread.
    unsafe { malloc_trim(0) };
}

#[cfg(not(any(target_os = "macos", all(target_os = "linux", target_env = "gnu"))))]
fn now() {}
