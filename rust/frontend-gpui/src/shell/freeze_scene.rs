//! The freeze scene, for seeing that a window that stands still tells of it (client_core::freezes): its thread at work
//! for a while, then waiting, two seconds after it opened, and what was told of it opened on Settings' Telemetry page
//! if that's what's shown. (freeze:MS: how long each of the two.)

use std::time::{Duration, Instant};

use frontend_gpui::host_pages::{HostPagesOps as _, HostPagesHost as _};
use gpui::Context;

use super::Shell;

/// How long the scene has the window work, then wait, if it's asked.
pub fn each(scene: &[String]) -> Option<Duration> {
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

impl Shell {
    pub(super) fn freeze_scene(each: Duration, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = weak.update(cx, |_, _| {
                scene_works(each);
                scene_waits(each);
            });
            cx.background_executor().timer(Duration::from_secs(1)).await;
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
