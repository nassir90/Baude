//! The meta-long:TURNS scene, for measuring what a new message costs Meta's page once its conversation's long: a made-up
//! conversation of TURNS turns (a question, two tool calls, an answer) shown on Meta's page, then NEW more messages, one
//! at a time. For each, how long the window's thread was at work (the processor's own count) reading it, and drawing the
//! frame after it, with how many of the rows drawn before are still the same ones. No agent's started and nothing's sent.

/// The turns the scene asks, if it's one.
pub fn turns(scene: &[String]) -> Option<usize> {
    scene.iter().find_map(|s| s.strip_prefix("meta-long:")?.parse().ok())
}

/// The conversation the meta-open:CHAT scene opens (frontend_gpui::opening_probe).
pub fn opens(scene: &[String]) -> Option<String> {
    #[cfg(feature = "snapshot")]
    return frontend_gpui::opening_probe::chat(scene);
    #[cfg(not(feature = "snapshot"))]
    scene.iter().find(|_| false).cloned()
}

#[cfg(feature = "snapshot")]
mod run {
    use std::{sync::Arc, time::{Duration, Instant}};

    use client_core::{network::said_frame, state::HostItem};
    use frontend_gpui::opening_probe::{Shown, measure};
    use gpui::{AnyWindowHandle, AppContext as _, Context};
    use serde_json::{Value, json};

    use super::super::{Aside, Shell, cycle_probe::worked, switch_probe::ms};

    /// How many messages are added, each measured.
    const NEW: usize = 40;

    fn asked(n: usize) -> Value {
        said_frame(&format!("question-{n}"), &format!("Question {n}: which of the garden notes are about watering?"), &[])
    }

    fn answered(n: usize) -> Vec<Value> {
        let call = |k: usize| json!({"type": "tool_use", "id": format!("call-{n}-{k}"), "name": "Bash", "input": {"command": format!("ls notes/{n}/{k}")}});
        let gave = |k: usize| json!({"type": "tool_result", "tool_use_id": format!("call-{n}-{k}"), "content": "beds.md\nseeds.md\nwatering.md\n".repeat(12)});
        let says = |id: &str, content: Value| json!({"type": "assistant", "uuid": format!("{id}-{n}"), "message": {"id": format!("{id}-{n}"), "role": "assistant", "content": content}});
        vec![
            says("calls", json!([call(0), call(1)])),
            json!({"type": "user", "uuid": format!("gave-{n}"), "message": {"role": "user", "content": [gave(0), gave(1)]}}),
            says("answer", json!([{"type": "text", "text": format!("Two of them, in folder {n}:\n\n- **watering.md**, what each bed needs in a dry week\n- **beds.md**, which names the beds by the tap\n\nThe others are about seeds.")}])),
            json!({"type": "result", "subtype": "success", "uuid": format!("over-{n}"), "is_error": false, "total_cost_usd": 0.01}),
        ]
    }

    fn middle(mut all: Vec<Duration>) -> String {
        all.sort();
        format!("middle {:.2} ms, most {:.2} ms", ms(all[all.len() / 2]), ms(all[all.len() - 1]))
    }

    impl Shell {
        /// The meta-open:CHAT scene: the conversation taken up again as the last one is once Meta's page is looked at.
        pub(in crate::shell) fn meta_open(chat: String, window: AnyWindowHandle, cx: &mut Context<Self>) {
            frontend_gpui::snapshot::stay_awake();
            cx.spawn(async move |weak, cx| {
                // (what the window reads as it opens, let be over)
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = weak.update(cx, |this, cx| {
                    this.area.settings.meta_chats = Some(vec![chat]);
                    this.show_aside(Aside::Meta, cx);
                    this.refresh(cx);
                });
                let look = |cx: &mut gpui::AsyncApp| weak.update(cx, |this, _| Shown::of(&this.meta.blocks)).unwrap_or_default();
                let up = |cx: &mut gpui::AsyncApp| {
                    let _ = weak.update(cx, |this, cx| {
                        this.meta.list().scroll_to(gpui::ListOffset::default());
                        cx.notify();
                    });
                };
                measure(window, look, up, cx).await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        }

        pub(in crate::shell) fn meta_long(turns: usize, window: AnyWindowHandle, cx: &mut Context<Self>) {
            frontend_gpui::snapshot::stay_awake();
            cx.spawn(async move |weak, cx| {
                let since = Instant::now();
                let host = loop {
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    let there = weak.update(cx, |this, _| this.frame.local.clone().filter(|h| this.network.client(h).is_some()));
                    match there {
                        Ok(Some(host)) => break host,
                        Ok(None) if since.elapsed() < Duration::from_secs(30) => {}
                        _ => return eprintln!("meta-long: no host"),
                    }
                };
                // (what the window reads as it opens, let be over)
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let chat = HostItem { host, id: "scene-meta-long".into() };
                // Its reading, and the frame after: each at work on the window's thread.
                let shown = |cx: &mut gpui::AsyncApp| {
                    let began = worked();
                    weak.update(cx, |this, cx| this.meta_refresh(cx)).ok()?;
                    let read = worked() - began;
                    cx.update_window(window, |_, window, cx| {
                        window.simulate_next_frame(cx);
                        window.refresh();
                        let began = worked();
                        window.draw(cx).clear(cx);
                        (read, worked() - began)
                    }).ok()
                };
                let _ = weak.update(cx, |this, cx| {
                    this.network.scene_frames(&chat, (0..turns).flat_map(|n| std::iter::once(asked(n)).chain(answered(n))).collect());
                    *this.meta.link.chat.borrow_mut() = Some(chat.clone());
                    this.aside = Some(Aside::Meta);
                    cx.notify();
                });
                let Some(first) = shown(cx) else { return };
                let (mut reads, mut frames, mut kept) = (Vec::new(), Vec::new(), usize::MAX);
                for n in turns..turns + NEW {
                    // (your message, then all of its answer)
                    for step in [vec![asked(n)], answered(n)] {
                        let Ok(before) = weak.update(cx, |this, _| {
                            this.network.scene_frames(&chat, step);
                            this.meta.blocks.clone()
                        }) else { return };
                        let Some((read, frame)) = shown(cx) else { return };
                        reads.push(read);
                        frames.push(frame);
                        let Ok(same) = weak.update(cx, |this, _| before.iter().zip(this.meta.blocks.iter()).filter(|(a, b)| Arc::ptr_eq(a, b)).count()) else { return };
                        kept = kept.min(same);
                        cx.background_executor().timer(Duration::from_millis(16)).await;
                    }
                }
                let rows = weak.update(cx, |this, _| this.meta.blocks.len()).unwrap_or_default();
                eprintln!("meta-long: {turns} turns, {rows} rows at the end; opened: read {:.1} ms, frame {:.1} ms", ms(first.0), ms(first.1));
                eprintln!("meta-long: each of {} new messages: reading {}; the frame after {}; rows kept as they were: at least {kept}", reads.len(), middle(reads), middle(frames));
                cx.update(|cx| cx.quit());
            })
            .detach();
        }
    }
}
