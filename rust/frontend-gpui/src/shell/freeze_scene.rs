//! The freeze scene, for seeing that a window that stands still tells of it (client_core::freezes): its thread at work
//! for a while, then waiting, two seconds after it opened, and what was told of it opened on Settings' Telemetry page
//! if that's what's shown. (freeze:MS: how long each of the two.)

use std::time::{Duration, Instant};

use frontend_gpui::host_pages::{HostPagesOps as _, HostPagesHost as _};
use gpui::Context;

use super::Shell;

/// How long the scene has the window work, then wait, if it's asked.
pub(super) fn each(scene: &[String]) -> Option<Duration> {
    scene.iter().find_map(|s| s.strip_prefix("freeze:")?.parse().ok()).map(Duration::from_millis)
}

#[inline(never)]
fn scene_works(long: Duration) {
    let since = Instant::now();
    let mut n = 0u64;
    while since.elapsed() < long {
        n = std::hint::black_box(n.wrapping_mul(31).wrapping_add(7));
    }
}

#[inline(never)]
fn scene_waits(long: Duration) {
    std::thread::sleep(long);
    std::hint::black_box(());
}

#[cfg(target_os = "macos")]
#[inline(never)]
fn scene_handles(long: Duration) {
    // (in two: a function whose code is another's may be compiled as that one, by its name)
    std::thread::sleep(long / 2);
    std::thread::sleep(long / 2);
    std::hint::black_box(());
}

/// An event of this app's own given to it, which it handles for so long.
#[cfg(target_os = "macos")]
fn in_an_event(long: Duration) {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSPoint;
    const OWN: usize = 15;
    let handled = block2::RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
        scene_handles(long);
        event
    });
    // SAFETY: AppKit's own calls as it documents them, on the window's thread; what listens is kept by AppKit.
    unsafe {
        let _: Option<Retained<AnyObject>> = msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: 1u64 << OWN, handler: &*handled];
        let event: Option<Retained<AnyObject>> = msg_send![class!(NSEvent),
            otherEventWithType: OWN, location: NSPoint::new(0., 0.), modifierFlags: 0usize, timestamp: 0f64, windowNumber: 0isize,
            context: std::ptr::null_mut::<AnyObject>(), subtype: 0i16, data1: 0isize, data2: 0isize];
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![&*app, postEvent: event.as_deref(), atStart: false];
    }
}

impl Shell {
    pub(super) fn freeze_scene(each: Duration, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = weak.update(cx, |_, _| {
                scene_works(each);
                scene_waits(each);
            });
            cx.background_executor().timer(Duration::from_millis(500)).await;
            // (and as an event's handled, a click's or a key's: that's outside the loop the rest is done in)
            #[cfg(target_os = "macos")]
            in_an_event(each);
            cx.background_executor().timer(Duration::from_secs(1) + each).await;
            let Some(path) = client_core::freezes::path("baude") else { return };
            let told = client_core::freezes::read(&path);
            for f in &told {
                let place = f.places.first();
                eprintln!("freeze: {:.2} s, {:.0}% working, {:.0}% waiting, in {}", f.seconds, f.worked * 100., f.waited * 100., place.and_then(|p| p.function()).unwrap_or("?"));
            }
            let _ = weak.update(cx, |this, cx| {
                if let Some(f) = told.iter().max_by(|a, b| a.seconds.total_cmp(&b.seconds)) {
                    this.hp_mut().expanded.insert(format!("exp-freeze:{}", f.at));
                }
                this.freezes_read(cx);
            });
        })
        .detach();
    }
}
