//! Regression scene for BaudeInternal#751: a host picked beside New session, then a message sent, and which host it
//! was that got the session. `--scene new-host:CASE:HOST` (a mesh of throwaway hosts, no agent of anybody's: the fake
//! claude), what came of it on stderr. CASE: draft (picked with the launch's own New session open), typed (its words
//! written before the pick), at-once (sent in the same breath as the pick),
//! then-new (picked, then New session pressed), new-then (New session pressed, then picked),
//! gone (as then-new, the host stopped by whoever runs it once "new-host picking" is said; sent again after it's refused).

use std::time::Duration;

use client_core::state::HostItem;
use gpui::{Context, Window};

use super::Shell;

const WORDS: &str = "Which host is this";

impl Shell {
    /// The key of the host called name, once it's reached and the launch's own New session is open.
    pub(super) async fn scene_host_named(owner: &gpui::WeakEntity<Self>, name: &str, cx: &mut gpui::AsyncWindowContext) -> Option<String> {
        for _ in 0..600 {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let key = owner.update(cx, |s, _| {
                let ready = !s.pending && s.view.selected_chat.is_some();
                s.frame.new_hosts.iter().find(|h| ready && h.name == name).map(|h| h.remote.clone())
            }).ok().flatten();
            if key.is_some() { return key; }
        }
        None
    }

    pub(super) fn scene_new_host(&mut self, spec: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |owner, cx| {
            let _undone = frontend_gpui::snapshot::Undone::new();
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            let (case, name) = spec.split_once(':').unwrap_or((&spec, ""));
            let key = Shell::scene_host_named(&owner, name, cx).await;
            let Some(key) = key else {
                eprintln!("new-host {case}: {name} never came");
                return;
            };
            wait(cx, 700).await;
            let before = owner.update(cx, |s, _| s.view.selected_chat.clone()).ok().flatten();
            let write = |s: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                s.composer.update(cx, |input, cx| { input.focus(window, cx); input.set_value(WORDS, window, cx); });
            };
            let press = |s: &mut Shell, cx: &mut Context<Shell>| { let cwd = s.cwd.clone(); s.start(cwd, cx); };
            if case == "typed" { let _ = owner.update_in(cx, write); }
            if case == "new-then" { let _ = owner.update_in(cx, |s, _, cx| press(s, cx)); wait(cx, 700).await; }
            if case == "gone" { eprintln!("new-host picking"); wait(cx, 3000).await; }
            let _ = owner.update_in(cx, |s, _, cx| { s.pick_new_host(key.clone(), cx); s.refresh(cx); });
            if case != "at-once" { wait(cx, 700).await; }
            if matches!(case, "then-new" | "gone") { let _ = owner.update_in(cx, |s, _, cx| press(s, cx)); wait(cx, 700).await; }
            if case != "typed" { let _ = owner.update_in(cx, write); }
            if case != "at-once" { wait(cx, 100).await; }
            let _ = owner.update_in(cx, |s, window, cx| s.send(window, cx));
            for again in [case == "gone", false] {
                wait(cx, 4000).await;
                // (given up on by now, or soon)
                for _ in 0..200 {
                    if !owner.update(cx, |s, _| s.pending).unwrap_or(false) { break; }
                    wait(cx, 100).await;
                }
                if !again { break; }
                let _ = owner.update_in(cx, |s, window, cx| s.send(window, cx));
            }
            let _ = owner.update(cx, |s, cx| {
                let named = |host: &str| s.network.read(|app| app.hosts.remotes.get(host).and_then(|r| r.label().map(str::to_owned))).unwrap_or_default();
                let landed: Vec<String> = s.network.read(|app| app.hosts.remotes.iter().filter(|(_, r)| {
                    r.chats.iter().any(|c| c.title.clone().flatten().is_some_and(|t| t.contains(WORDS)))
                }).map(|(k, _)| k.clone()).collect::<Vec<_>>()).iter().map(|k| named(k)).collect();
                let open = |c: &Option<HostItem>| c.as_ref().map(|c| named(&c.host));
                eprintln!("new-host {case}: picked {name:?}, open before {:?}, open now {:?}, landed on {landed:?}, box {:?}, said {:?}",
                    open(&before), open(&s.view.selected_chat), s.composer.read(cx).value(), s.failure);
            });
            eprintln!("new-host done");
        }).detach();
    }
}
