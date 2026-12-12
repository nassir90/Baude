//! --snapshot for the suite's other apps (Emission, Record): the window drawn a few times a second for a while (what
//! it opens with opened, laid out and measured), then its own frame saved to a PNG and the app quit. Baude's own waits
//! on its ready file instead (shell.rs).

use std::{path::PathBuf, time::Duration};

use gpui::{AnyWindowHandle, AppContext, AsyncApp};

/// How long it's drawn before the shot.
const SETTLE_S: u64 = 6;

/// window's frame saved to path once it's settled (app: whose, for what's said if it can't be), then the app quit.
pub fn once_settled(window: AnyWindowHandle, path: PathBuf, app: &'static str, cx: &mut AsyncApp) {
    cx.spawn(async move |cx| {
        for _ in 0..SETTLE_S * 10 {
            let _ = cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx));
            cx.background_executor().timer(Duration::from_millis(100)).await;
        }
        match cx.update_window(window, |_, window, _| image(window)) {
            Ok(Ok(shot)) => {
                if let Err(error) = shot.save(&path) {
                    eprintln!("{app}: --snapshot {}: {error}", path.display());
                }
            }
            Ok(Err(error)) => eprintln!("{app}: --snapshot: {error}"),
            Err(error) => eprintln!("{app}: --snapshot: {error}"),
        }
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}

#[cfg(feature = "snapshot")]
fn image(window: &mut gpui::Window) -> gpui::Result<image::RgbaImage> {
    window.render_to_image()
}

#[cfg(not(feature = "snapshot"))]
fn image(_: &mut gpui::Window) -> gpui::Result<image::RgbaImage> {
    Err(std::io::Error::other("--snapshot needs a build with the snapshot feature").into())
}
