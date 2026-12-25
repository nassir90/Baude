//! The app quitting: once it's done all it does as it goes, its process ends there, its libraries not taken down first.
//! The speech recogniser's threads may still be at work or letting go of their models (a dictation going, or just
//! over), or making one, and crash once its library's own statics are gone (BaudeInternal#796).

use std::sync::atomic::{AtomicBool, Ordering};

// SAFETY: the C library's, on every system.
unsafe extern "C" {
    fn atexit(run: extern "C" fn()) -> std::ffi::c_int;
    safe fn _exit(status: std::ffi::c_int) -> !;
}

/// The quit handlers were run (drafts and pages saved).
static HANDLED: AtomicBool = AtomicBool::new(false);

/// run called as the process exits, before what's been asked for till now and before the statics made till now.
pub(super) fn at_exit(run: extern "C" fn()) {
    // SAFETY: a function that's there as long as the process.
    unsafe { atexit(run) };
}

extern "C" fn leave() {
    _exit(0)
}

/// Asked for as the app starts.
pub(super) fn without_teardown(cx: &mut gpui::App) {
    cx.on_app_quit(|_| {
        HANDLED.store(true, Ordering::Relaxed);
        at_exit(leave);
        async {}
    })
    .detach();
    #[cfg(target_os = "macos")]
    as_macos_ends_it();
}

/// The quit handlers are over: asked for again, to go before what was made while they ran (a model still loading). Off
/// the Mac, where the app's loop returns once it's over.
#[cfg(not(target_os = "macos"))]
pub(super) fn over() {
    at_exit(leave);
}

/// The last macOS tells an app before it exits: told after GPUI, which asked to be first and runs the quit handlers when
/// it's told, waiting for them. Ended here then, so nothing made meanwhile is taken down. Handlers not run (GPUI was at
/// work on something as macOS ended the app, or, the order not being promised, not told yet): left to go on, and to end
/// before its libraries are taken down.
#[cfg(target_os = "macos")]
fn as_macos_ends_it() {
    let told = block2::RcBlock::new(|_: std::ptr::NonNull<objc2_foundation::NSNotification>| {
        if HANDLED.load(Ordering::Relaxed) {
            leave();
        }
        at_exit(leave);
    });
    // SAFETY: a block with nothing of its own, called on the thread that posts it.
    let seen = unsafe {
        objc2_foundation::NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(objc2_app_kit::NSApplicationWillTerminateNotification),
            None,
            None,
            &told,
        )
    };
    // (looked at for as long as the app's there)
    std::mem::forget(seen);
}
