//! The app quitting: once it's done all it does as it goes, its process ends there, its libraries not taken down first.
//! The speech recogniser's threads may still be at work or letting go of their models (a dictation going, or just
//! over), and crash once its library's own statics are gone (BaudeInternal#796).

// SAFETY: the C library's, on every system.
unsafe extern "C" {
    fn atexit(run: extern "C" fn()) -> std::ffi::c_int;
    safe fn _exit(status: std::ffi::c_int) -> !;
}

/// run called as the process exits, before what's been asked for till now and before the statics made till now.
pub(super) fn at_exit(run: extern "C" fn()) {
    // SAFETY: a function that's there as long as the process.
    unsafe { atexit(run) };
}

extern "C" fn leave() {
    _exit(0)
}

pub(super) fn without_teardown(cx: &mut gpui::App) {
    cx.on_app_quit(|_| {
        at_exit(leave);
        async {}
    })
    .detach();
}
