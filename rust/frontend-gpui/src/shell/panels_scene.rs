//! Scenes for the window's bars and tabs, each said on stderr as it goes:
//! - panels:front: Ongoing Feedback's tab opened over the chat, then the chat already open picked again; opened again,
//!   then New session. The tab in front is said after each.
//! - panels:maximise[:PNG]: Maximise, then again, the width each bar's drawn at said a frame; a frame part of the way
//!   there kept in PNG.
//! - running:N:M: the status bar as with N processes and M subagents running in the background.

use std::time::{Duration, Instant};

use client_core::side_panel::RunningTask;
use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, Context, WeakEntity};

use super::Shell;

/// What running:N:M asks, if it's there.
pub fn running(scene: &[String]) -> Option<Vec<RunningTask>> {
    let (processes, subagents) = scene.iter().find_map(|s| s.strip_prefix("running:")?.split_once(':'))?;
    let tasks = |n: &str, subagent| (1..=n.parse().unwrap_or(0)).map(move |n: usize| RunningTask { description: format!("Task {n}"), subagent });
    Some(tasks(processes, false).chain(tasks(subagents, true)).collect())
}

impl Shell {
    pub(super) fn panels_scene(scene: &[String], window: AnyWindowHandle, cx: &mut Context<Self>) {
        let Some(asked) = scene.iter().find_map(|s| s.strip_prefix("panels:")).map(str::to_owned) else { return };
        cx.spawn(async move |weak, cx| {
            // (the chat it's opened on read first)
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(20)
                && !weak.read_with(cx, |this, _| this.history_key.is_some() && !this.shown.is_empty()).unwrap_or(true)
            {
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            match asked.split_once(':') {
                None if asked == "front" => drop(front(&weak, window, cx).await),
                None => drop(maximise(&weak, window, None, cx).await),
                Some((_, path)) => drop(maximise(&weak, window, Some(path), cx).await),
            }
            eprintln!("panels: done");
        })
        .detach();
    }
}

async fn front(weak: &WeakEntity<Shell>, window: AnyWindowHandle, cx: &mut AsyncApp) -> Option<()> {
    let said = |what: &str, cx: &mut AsyncApp| {
        weak.read_with(cx, |this, _| {
            let chat = this.view.selected_chat.as_ref().map(|c| c.id.clone()).unwrap_or_default();
            eprintln!("panels: {what}: the chat's tab in front: {}, of {} tabs, on {chat}", this.chat_tab_shown(), this.main_tabs.tabs.len());
        })
        .ok()
    };
    let chat = weak.read_with(cx, |this, _| this.view.selected_chat.clone()).ok()??;
    weak.update(cx, |this, cx| this.open_fixes_tab(cx)).ok()?;
    said("Ongoing Feedback opened", cx)?;
    cx.update_window(window, |_, window, cx| weak.update(cx, |this, cx| this.open_chat(chat.clone(), window, cx))).ok()?.ok()?;
    said("the open chat clicked", cx)?;
    weak.update(cx, |this, cx| this.open_fixes_tab(cx)).ok()?;
    cx.update_window(window, |_, window, cx| weak.update(cx, |this, cx| this.on_new_session(&super::main_menu::NewSession, window, cx))).ok()?.ok()?;
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(20) && weak.read_with(cx, |this, _| this.view.selected_chat.as_ref() == Some(&chat)).ok()? {
        cx.background_executor().timer(Duration::from_millis(50)).await;
    }
    said("New session", cx)
}

async fn maximise(weak: &WeakEntity<Shell>, window: AnyWindowHandle, path: Option<&str>, cx: &mut AsyncApp) -> Option<()> {
    for way in ["maximised", "back"] {
        weak.update(cx, |this, cx| this.toggle_maximised(cx)).ok()?;
        let since = Instant::now();
        let mut widths = Vec::new();
        while since.elapsed() < Duration::from_millis(260) {
            cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx)).ok()?;
            widths.push(weak.read_with(cx, |this, _| format!("{:.0}/{:.0}", this.left_edge(), this.panel_width_now())).ok()?);
            #[cfg(feature = "snapshot")]
            if let Some(path) = path.filter(|_| way == "maximised" && widths.len() == 3) {
                match cx.update_window(window, |_, window, _| frontend_gpui::snapshot::image(window)).ok()? {
                    Ok(image) => drop(image.save(path)),
                    Err(error) => eprintln!("panels: the frame: {error}"),
                }
            }
            cx.background_executor().timer(Duration::from_millis(16)).await;
        }
        eprintln!("panels: {way}, the chat's left edge/the side panel's width: {}", widths.join(" "));
    }
    let _ = path;
    Some(())
}
