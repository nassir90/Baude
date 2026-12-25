//! `stream:HOST:PATH` (BaudeInternal#761): a video on another of a throwaway mesh's hosts opened large as a click on a
//! link to it does, timed: its first frame, playing, moved to 80% of the way by a click on its bar and playing there,
//! each with how much its host had sent by then (BAUDE_SCENE_SENT: a file the throttled link keeps its count in).
//! BAUDE_SCENE_SHOTS=DIR: the window drawn there at each. Run by rust/scenes/stream.sh. Muted (BAUDE_SNAPSHOT_RENDER).

#[allow(unused_imports)]
use super::lightbox::{LargeView as _, LargeViewHost as _};
use std::{path::PathBuf, time::{Duration, Instant}};

use gpui::{Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Window, point, px};

use super::{Shell, lightbox::Stage};

/// What the link had carried by now, in bytes.
fn sent() -> u64 {
    std::env::var("BAUDE_SCENE_SENT").ok().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

/// How long is waited for each step: a whole file of 500 MB over a slow link.
const MOST: Duration = Duration::from_secs(600);

impl Shell {
    pub(super) fn scene_stream(&mut self, spec: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |owner, cx| {
            let (name, path) = spec.split_once(':').expect("stream:HOST:PATH");
            let shoot = |label: &str, cx: &mut gpui::AsyncWindowContext| {
                let Some(dir) = std::env::var_os("BAUDE_SCENE_SHOTS").map(PathBuf::from) else { return };
                let _ = cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                    if let Ok(image) = frontend_gpui::snapshot::image(window) {
                        let _ = image.save(dir.join(format!("{label}.png")));
                    }
                });
            };
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            let mut from = None;
            for _ in 0..600 {
                wait(cx, 100).await;
                from = owner.update(cx, |s, _| {
                    s.network.read(|app| app.hosts.remotes.iter().find_map(|(key, r)| {
                        let chat = (r.label() == Some(name) && r.client.is_some()).then(|| r.chats.first()).flatten()?;
                        Some((key.clone(), chat.id.clone()))
                    }))
                }).ok().flatten();
                if from.is_some() { break; }
            }
            let Some(from) = from else {
                eprintln!("stream: {name} never came");
                return cx.update(|_, cx| cx.quit()).unwrap_or(());
            };
            wait(cx, 1500).await;
            eprintln!("stream: link up");
            // (how it's doing: (its state, whether a frame's drawn, where it is, how long it is, its bar))
            let look = |s: &mut Shell, cx: &mut Context<Shell>| {
                let l = s.lightbox.as_ref()?;
                match &l.stage {
                    Some(Stage::Playing(p)) => {
                        let p = p.read(cx);
                        let (state, track) = p.scene();
                        Some((state, p.drawn().is_some(), p.at(), p.length(), track))
                    }
                    Some(Stage::Failed(why)) => {
                        eprintln!("stream failed: {why}");
                        Some(("failed", false, Duration::ZERO, Duration::ZERO, Default::default()))
                    }
                    _ => None,
                }
            };
            let (began, had) = (Instant::now(), sent());
            let said = |what: &str, since: Instant, had: u64| {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() % 1_000_000;
                eprintln!("T {now}");
                eprintln!("stream: {what}: {} ms, {:.1} MB sent", since.elapsed().as_millis(), sent().saturating_sub(had) as f64 / 1e6);
            };
            // (a chat there whose reply links videos (--session): it as it's opened, its cards in time)
            let chat = std::env::args().any(|a| a == "--session");
            if chat {
                for n in 0..40 {
                    wait(cx, 500).await;
                    let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
                    if n == 1 { shoot("0-coming", cx); }
                }
                said("its chat shown for 20 s", began, had);
                shoot("0-cards", cx);
            }
            let (began, had) = (Instant::now(), sent());
            let _ = owner.update_in(cx, |s, window, cx| s.open_there(from, PathBuf::from(path), Vec::new(), window.window_handle(), cx));
            let mut shown = false;
            let (mut shot, mut later) = (false, false);
            loop {
                wait(cx, 10).await;
                let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
                let Ok(now) = owner.update(cx, look) else { return };
                if !shot && began.elapsed() > Duration::from_millis(900) && !shown {
                    shot = true;
                    shoot("1-opening", cx);
                }
                if !later && began.elapsed() > Duration::from_secs(4) && !shown {
                    later = true;
                    shoot("1-opening-later", cx);
                }
                if let Some((state, drawn, at, ..)) = now {
                    if drawn && !shown {
                        shown = true;
                        said("first frame", began, had);
                        shoot("2-started", cx);
                    }
                    if at > Duration::from_millis(500) {
                        said("playing", began, had);
                        break;
                    }
                    if state == "failed" { return cx.update(|_, cx| cx.quit()).unwrap_or(()); }
                }
                if began.elapsed() > MOST {
                    eprintln!("stream: never played");
                    return cx.update(|_, cx| cx.quit()).unwrap_or(());
                }
            }
            let secs = std::env::var("BAUDE_SCENE_PLAYS").ok().and_then(|s| s.parse().ok()).unwrap_or(6u64);
            for _ in 0..secs * 20 {
                wait(cx, 50).await;
                let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
                if std::env::var_os("BAUDE_SCENE_TELLS").is_some() && let Ok(Some((state, _, at, ..))) = owner.update(cx, look) {
                    said(&format!("{state} at {:.1} s", at.as_secs_f32()), began, had);
                }
            }
            said("a while in", began, had);
            shoot("3-playing", cx);
            let Ok(Some((.., track))) = owner.update(cx, look) else { return };
            let (moved, had) = (Instant::now(), sent());
            let mut again = false;
            let position = point(track.left() + px(f32::from(track.size.width) * 0.8), track.center().y);
            let button = MouseButton::Left;
            for event in [
                PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }),
                PlatformInput::MouseDown(MouseDownEvent { position, button, click_count: 1, ..Default::default() }),
                PlatformInput::MouseUp(MouseUpEvent { position, button, click_count: 1, ..Default::default() }),
            ] {
                let _ = cx.update(|window, cx| {
                    window.dispatch_event(event, cx);
                    window.draw(cx).clear(cx);
                });
            }
            // (it's there from the click on: playing once it's gone on past it)
            let Ok(Some((_, _, to, ..))) = owner.update(cx, look) else { return };
            let mut shot = false;
            loop {
                wait(cx, 10).await;
                let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
                let Ok(Some((state, _, at, ..))) = owner.update(cx, look) else { return };
                if state == "failed" {
                    said("stopped", moved, had);
                    shoot("6-stopped", cx);
                    // (the link back, ▶ pressed till it's reached: on from where it was)
                    let cut = std::env::var("BAUDE_SCENE_SENT").unwrap_or_default() + ".cut";
                    if !again && std::fs::remove_file(cut).is_ok() {
                        again = true;
                    }
                    if !again || moved.elapsed() > MOST { break; }
                    wait(cx, 1000).await;
                    let _ = owner.update(cx, |s, cx| {
                        if let Some(Stage::Playing(p)) = s.lightbox.as_ref().and_then(|l| l.stage.as_ref()) {
                            p.clone().update(cx, |p, cx| p.play(cx));
                        }
                    });
                }
                if !shot && moved.elapsed() > Duration::from_millis(450) {
                    shot = true;
                    shoot("4-seeking", cx);
                }
                if at > to + Duration::from_millis(300) {
                    said("playing at 80%", moved, had);
                    break;
                }
                if moved.elapsed() > MOST {
                    eprintln!("stream: never played at 80%");
                    break;
                }
            }
            for _ in 0..60 {
                wait(cx, 50).await;
                let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
            }
            shoot("5-after-seek", cx);
            if chat {
                let _ = owner.update_in(cx, |s, window, cx| s.lightbox_close(window, cx));
                wait(cx, 1000).await;
                shoot("7-closed", cx);
            }
            eprintln!("stream done");
            let _ = cx.update(|_, cx| cx.quit());
        }).detach();
    }
}
