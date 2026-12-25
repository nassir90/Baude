//! `send-file:HOST:PATH` (BaudeInternal#771): a file attached to a chat on one of a throwaway mesh's hosts as one dropped on
//! the box is, and sent with a line written: how long each took, what the link had carried by then (BAUDE_SCENE_SENT: a
//! file the throttled link keeps its count in), and what the box and the chat said. BAUDE_SCENE_SHOTS=DIR: the window
//! drawn there at each step. BAUDE_SCENE_CANCEL=1: Cancel pressed under it on its way, and it sent again. Run by
//! rust/scenes/attach.sh, which looks at what the chat's agent was given.

use std::{path::PathBuf, time::{Duration, Instant}};

use client_core::state::HostItem;
use gpui::{Context, Window};

use super::Shell;

const WORDS: &str = "What's in this room?";
/// How long is waited for it to go.
const MOST: Duration = Duration::from_secs(900);

fn sent() -> u64 {
    std::env::var("BAUDE_SCENE_SENT").ok().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

impl Shell {
    pub(super) fn scene_attach_file(&mut self, spec: String, window: &mut Window, cx: &mut Context<Self>) {
        frontend_gpui::snapshot::stay_awake();
        cx.spawn_in(window, async move |owner, cx| {
            let (name, path) = spec.split_once(':').expect("send-file:HOST:PATH");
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
            let mut chat = None;
            for _ in 0..600 {
                wait(cx, 100).await;
                chat = owner.update(cx, |s, _| {
                    s.network.read(|app| app.hosts.remotes.iter().find_map(|(key, r)| {
                        let chat = (r.label() == Some(name) && r.client.is_some()).then(|| r.chats.iter().find(|c| c.draft != Some(true))).flatten()?;
                        Some(HostItem { host: key.clone(), id: chat.id.clone() })
                    }))
                }).ok().flatten();
                if chat.is_some() { break; }
            }
            let Some(chat) = chat else {
                eprintln!("attach: {name} never came");
                return cx.update(|_, cx| cx.quit()).unwrap_or(());
            };
            let _ = owner.update_in(cx, |s, window, cx| s.open_chat(chat.clone(), window, cx));
            for _ in 0..200 {
                wait(cx, 50).await;
                if owner.update(cx, |s, _| s.history_key.is_some() && !s.shown.is_empty()).unwrap_or(false) { break; }
            }
            wait(cx, 1000).await;
            eprintln!("attach: chat open");
            let _ = owner.update_in(cx, |s, window, cx| s.composer.update(cx, |i, cx| i.set_value(WORDS, window, cx)));
            let (began, had) = (Instant::now(), sent());
            let said = |what: &str, since: Instant| {
                eprintln!("attach: {what}: {} ms, {:.1} MB sent", since.elapsed().as_millis(), sent().saturating_sub(had) as f64 / 1e6);
            };
            let boxed = |s: &mut Shell, cx: &mut Context<Shell>| (s.attachments.get(&s.box_key()).map_or(0, Vec::len), s.composer.read(cx).value().to_string(), s.failure.clone());
            let _ = owner.update(cx, |s, cx| s.attach_paths(vec![PathBuf::from(path)], cx));
            loop {
                wait(cx, 10).await;
                let Ok((held, text, failure)) = owner.update(cx, boxed) else { return };
                if held > 0 || text != WORDS || failure.is_some() || began.elapsed() > Duration::from_secs(60) {
                    said("attached", began);
                    eprintln!("attach: box: {held} attached, text {text:?}, said {failure:?}");
                    break;
                }
            }
            shoot("1-attached", cx);
            let from = Instant::now();
            let _ = owner.update_in(cx, |s, window, cx| s.send(window, cx));
            let (mut shots, mut cancels) = (0, std::env::var_os("BAUDE_SCENE_CANCEL").is_some());
            loop {
                wait(cx, 50).await;
                let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
                let Ok(going) = owner.update(cx, |s, _| s.outbox.iter().any(|m| !m.arrived())) else { return };
                if !going { break; }
                if from.elapsed() > Duration::from_millis([700, 4000, 12000].get(shots).copied().unwrap_or(u64::MAX)) {
                    shots += 1;
                    shoot(&format!("2-going-{shots}"), cx);
                }
                if cancels && shots > 0 {
                    // (Cancel under it: back in its box, its file with it; sent again, it goes on from there)
                    cancels = false;
                    let cancelled = owner.update(cx, |s, cx| {
                        let id = s.outbox.iter().find_map(|m| s.unanswered(m)?.cancel);
                        if let Some(id) = &id { s.cancel_unanswered(id, cx); }
                        id.is_some()
                    });
                    wait(cx, 1000).await;
                    said(&format!("cancelled: {cancelled:?}"), from);
                    eprintln!("attach: box then: {:?}", owner.update(cx, boxed).ok());
                    shoot("2-cancelled", cx);
                    let _ = owner.update_in(cx, |s, window, cx| s.send(window, cx));
                    continue;
                }
                if from.elapsed() > MOST {
                    eprintln!("attach: never sent");
                    break;
                }
            }
            said("sent", from);
            wait(cx, 2500).await;
            let Ok((held, text, failure)) = owner.update(cx, boxed) else { return };
            eprintln!("attach: box after: {held} attached, text {text:?}, said {failure:?}");
            eprintln!("attach: chat shows {:?}", owner.update(cx, |s, cx| s.scene_drawn(cx)).unwrap_or_default());
            shoot("3-sent", cx);
            eprintln!("attach done");
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
    }

    /// `ask-file:shown` (BaudeInternal#771): the first ask in the Inbox opened, and how long its picture or video took to
    /// be drawn; or that it never came. Run by rust/scenes/attach.sh with ASK=1.
    pub(super) fn scene_ask_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        frontend_gpui::snapshot::stay_awake();
        cx.spawn_in(window, async move |owner, cx| {
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            wait(cx, 3000).await;
            eprintln!("attach: chat open");
            let began = Instant::now();
            let _ = owner.update(cx, |s, cx| {
                s.inbox_inputs.open_first = true;
                s.show_inbox(cx);
            });
            loop {
                wait(cx, 50).await;
                let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
                let Ok(ready) = owner.update(cx, |s, _| s.inbox_inputs.ready.len()) else { return };
                if ready > 0 {
                    eprintln!("attach: ask's video ready to draw: {} ms", began.elapsed().as_millis());
                    break;
                }
                // (no ask to open: raising it was refused)
                let none = began.elapsed().as_secs() > 20 && owner.update(cx, |s, _| s.inbox_inputs.open_first).unwrap_or(true);
                if none || began.elapsed() > MOST {
                    break;
                }
            }
            // (drawn again and again: its first frame's decoded once it's drawn, and a window that's behind doesn't draw itself)
            for _ in 0..40 {
                wait(cx, 100).await;
                let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
            }
            if let Some(dir) = std::env::var_os("BAUDE_SCENE_SHOTS").map(PathBuf::from) {
                let _ = cx.update(|window, cx| {
                    window.draw(cx).clear(cx);
                    if let Ok(image) = frontend_gpui::snapshot::image(window) {
                        let _ = image.save(dir.join("ask.png"));
                    }
                });
            }
            if owner.update(cx, |s, _| s.inbox_inputs.ready.is_empty()).unwrap_or(true) {
                eprintln!("attach: ask's video never came");
            }
            eprintln!("attach done");
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
    }
}
