//! Scene for the quiet notes a chat keeps (BaudeInternal#588): the open chat's settings picked and messages sent as its
//! person would, one step after another. `--scene "notes:STEP|STEP…"`, a STEP one of `send=WORDS`, `model=`, `effort=`,
//! `mode=`, `fast=on`, `idle` (its turn over), `wait=MS`, `say=WORDS` (on stderr, for whoever stops its agent or host
//! meanwhile).

use std::time::Duration;

use client_core::chat::ChatSetting;
use gpui::{Context, Window};

use super::Shell;

impl Shell {
    pub(super) fn scene_notes(&mut self, steps: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |owner, cx| {
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            for _ in 0..100 {
                wait(cx, 100).await;
                if owner.update(cx, |s, _| s.current().is_some() && !s.pending).unwrap_or(true) { break; }
            }
            wait(cx, 1500).await;
            for step in steps.split('|') {
                let (what, value) = step.split_once('=').unwrap_or((step, ""));
                let setting = match what {
                    "model" => Some(ChatSetting::Model(value.to_owned())),
                    "effort" => Some(ChatSetting::Effort(value.to_owned())),
                    "mode" => Some(ChatSetting::Mode(value.to_owned())),
                    "fast" => Some(ChatSetting::Fast(value == "on")),
                    _ => None,
                };
                if let Some(setting) = setting {
                    let _ = owner.update(cx, |s, cx| match setting {
                        // (as the model menu picks one)
                        ChatSetting::Model(value) => s.pick_provider(value, cx),
                        setting => s.setting(setting, cx),
                    });
                    wait(cx, 700).await;
                    continue;
                }
                match what {
                    "send" => {
                        let _ = owner.update_in(cx, |s, window, cx| {
                            s.composer.update(cx, |input, cx| { input.focus(window, cx); input.set_value(value.to_owned(), window, cx); });
                            s.send(window, cx);
                        });
                        wait(cx, 700).await;
                    }
                    "idle" => {
                        for _ in 0..300 {
                            if !owner.update(cx, |s, _| s.chat_busy()).unwrap_or(false) { break; }
                            wait(cx, 100).await;
                        }
                        wait(cx, 300).await;
                    }
                    "wait" => wait(cx, value.parse().unwrap_or(1000)).await,
                    "say" => eprintln!("notes: {value}"),
                    other => eprintln!("notes: no step {other:?}"),
                }
            }
            let _ = owner.update(cx, |s, _| eprintln!("notes done, said {:?}", s.failure));
        }).detach();
    }
}
