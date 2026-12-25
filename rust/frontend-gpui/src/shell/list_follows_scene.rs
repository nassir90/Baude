//! Regression scene for BaudeInternal#825: what's done to a chat, or typed, and what the left bar and Open folder then
//! show. `--scene list-follows:CASE` (scenes/list-follows.sh: two throwaway hosts, "Studio" and "Desk", the fake
//! claude), what came of it on stderr. CASE: group ("Tea history" moved to Review from its row's menu, then Review
//! picked in the Groups filter), away (Delete on Desk's "Desk notes", Desk stopped by whoever runs it once
//! "list-follows away" is said), again (what a second launch lists, Desk still stopped, then started again once "list-follows back" is said), typed (words typed in New session), folder (Open folder on Desk: Down to pick "alpha",
//! "beta" typed and Return pressed at once).

use std::time::Duration;

use client_core::row_menu::{Entry, RowAction};
use gpui::{Context, Keystroke, Window};

use super::{Shell, area::Overlay, row_menu};

impl Shell {
    /// The left bar's chats, as they're listed now.
    fn scene_listed(&self) -> Vec<String> {
        self.frame.groups.iter().flat_map(|g| &g.rows)
            .map(|r| if r.unsaved { "New session".into() } else { r.chat.title.clone().flatten().unwrap_or_default() })
            .collect()
    }

    /// The item of the menu of the row titled title that does action, picked.
    fn scene_pick(&mut self, title: &str, action: RowAction, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let row = self.frame.groups.iter().flat_map(|g| &g.rows)
            .find(|r| r.chat.title.as_ref().and_then(Option::as_deref) == Some(title)).map(|r| (r.item(), r.depth));
        let Some((item, depth)) = row else { return false };
        fn has(entries: &[Vec<Entry>], wanted: &RowAction) -> bool {
            entries.iter().flatten().any(|e| match e {
                Entry::Item { action, enabled, .. } => *enabled && action == wanted,
                Entry::Group { action, .. } => action == wanted,
                Entry::Barred { .. } => false,
                Entry::Submenu { sections, .. } => has(sections, wanted),
            })
        }
        let (menu, facts) = row_menu::sections(self, &item, depth);
        let there = has(&menu, &action);
        if there {
            self.row_act(facts, action, window, cx);
        }
        there
    }

    pub(super) fn scene_list_follows(&mut self, case: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |owner, cx| {
            let _undone = frontend_gpui::snapshot::Undone::new();
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            // (again: Desk's away, so not one to start on; this machine's own is waited for)
            let name = if case == "again" { client_core::host_filter::this_machine() } else { "Desk".to_owned() };
            let Some(desk) = Shell::scene_host_named(&owner, &name, cx).await else {
                eprintln!("list-follows {case}: {name} never came");
                return;
            };
            wait(cx, 1500).await;
            let listed = |cx: &mut gpui::AsyncWindowContext| owner.update(cx, |s, _| s.scene_listed()).unwrap_or_default();
            let before = listed(cx);
            let mut done = true;
            let mut opened = String::new();
            match case.as_str() {
                "group" => {
                    done = owner.update_in(cx, |s, window, cx| s.scene_pick("Tea history", RowAction::MoveToGroup("Review".into()), window, cx)).unwrap_or(false);
                    wait(cx, 1500).await;
                    let _ = owner.update_in(cx, |s, _, cx| {
                        s.view.sidebar_groups = ["Review".to_owned()].into();
                        s.save_group_filter();
                        s.refresh(cx);
                    });
                }
                "away" => {
                    eprintln!("list-follows away");
                    for _ in 0..300 {
                        wait(cx, 100).await;
                        done = owner.update_in(cx, |s, window, cx| s.scene_pick("Desk notes", RowAction::Hide, window, cx)).unwrap_or(false);
                        if done { break; }
                    }
                }
                "typed" => {
                    let _ = owner.update_in(cx, |s, window, cx| s.composer.update(cx, |input, cx| {
                        input.focus(window, cx);
                        input.set_value("Plan the garden", window, cx);
                    }));
                }
                "folder" => {
                    let _ = owner.update_in(cx, |s, window, cx| s.ask_host_folder_for(desk.clone(), true, window, cx));
                    wait(cx, 1500).await;
                    let press = |cx: &mut gpui::AsyncWindowContext, key: Keystroke| {
                        let _ = cx.update(|window, cx| {
                            window.draw(cx).clear(cx);
                            window.dispatch_keystroke(key, cx);
                        });
                    };
                    press(cx, Keystroke::parse("down").expect("a key"));
                    wait(cx, 300).await;
                    // (no wait between: the host's answer for what's typed isn't here yet as Return's pressed)
                    for c in "beta".chars() { press(cx, Keystroke { key: c.into(), key_char: Some(c.into()), modifiers: Default::default() }); }
                    press(cx, Keystroke::parse("enter").expect("a key"));
                }
                "again" => {
                    eprintln!("list-follows back");
                    for _ in 0..400 {
                        wait(cx, 100).await;
                        if listed(cx).iter().any(|t| t == "Desk notes") { break; }
                    }
                }
                _ => done = false,
            }
            wait(cx, 4000).await;
            let _ = owner.update(cx, |s, cx| {
                let last = |path: &str| path.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned();
                if case == "folder" {
                    let asking = s.area.overlays.iter().find_map(|o| match o {
                        Overlay::HostFolder { entry, .. } => Some(entry.read(cx).value().to_string()),
                        _ => None,
                    });
                    opened = match asking {
                        Some(path) => format!("; still asking, in {:?}", last(&path)),
                        None => format!("; opened {:?}", s.remote_cwd.get(&desk).map(|p| last(p)).unwrap_or_default()),
                    };
                }
                eprintln!("list-follows {case}: done {done}, listed {before:?}, now {:?}{opened}", s.scene_listed());
            });
            eprintln!("list-follows done");
        }).detach();
    }
}
