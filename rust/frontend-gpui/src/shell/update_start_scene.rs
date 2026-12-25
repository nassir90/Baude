//! A restart onto a new version that crashes as it starts, or comes up (BaudeInternal#720), for
//! rust/scenes/update-start.sh: BAUDE_SCENE_UPDATE says what's done (Asked, as JSON) and is read by every process it
//! goes through, each saying which version it is as its window opens. The first writes a draft and restarts; the last,
//! once its start's settled, says what it has and draws its window. Its windows stay off the screen.
use std::time::{Duration, Instant};

use client_core::{app_start, app_update::{self, App, Found}};
use gpui::{Context, Window};

use super::{Shell, app_update as updates};

const ASKED: &str = "BAUDE_SCENE_UPDATE";
/// Set by the first process, to when it went for its restart (ms): those after it do nothing but say how it went.
const AGAIN: &str = "BAUDE_SCENE_UPDATED";
const DRAFT: &str = "Notes for the garden: water the tomatoes";

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Do {
    /// Update → Restart & Update.
    Update,
    /// ☰ → Restart Baude → Restart without updating.
    Without,
    /// Left alone.
    Nothing,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct Asked {
    #[serde(rename = "do")]
    does: Do,
    /// How long the last process is followed at least.
    #[serde(default)]
    follow_s: u64,
    /// In a new chat's box: what's written there only a restart keeps, its host has none of it.
    #[serde(default)]
    new_chat: bool,
    /// Restarted onto a file the system hasn't checked, as before BaudeInternal#792.
    #[serde(default)]
    unchecked: bool,
    /// Its picture.
    shot: std::path::PathBuf,
    #[serde(default)]
    dark: bool,
}

/// Whether this process is one of the scene's: its windows stay off the screen.
pub(super) fn going() -> bool {
    std::env::var_os(ASKED).is_some()
}

impl Shell {
    pub(super) fn scene_update_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(asked) = std::env::var(ASKED) else { return };
        let asked: Asked = serde_json::from_str(&asked).expect("BAUDE_SCENE_UPDATE");
        #[cfg(target_os = "macos")]
        std::mem::forget(frontend_gpui::emission::Awake::new("its scene is going"));
        Self::scene_keep_drawn(window, cx);
        let running = app_update::running_code(App::Gpui);
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let restarted = std::env::var(AGAIN).ok().and_then(|at| at.parse::<u128>().ok());
        match restarted {
            Some(at) => eprintln!("update-scene opened: {running}, {} ms after the restart", now().saturating_sub(at)),
            None => eprintln!("update-scene opened: {running}"),
        }
        // (a version made to end so long after its window's opened: a file beside its program says how)
        let beside = client_core::restart::program_path().and_then(|p| Some(p.parent()?.to_path_buf())).expect("its folder");
        let after = |name: &str| std::fs::read_to_string(beside.join(name)).ok()?.trim().parse().ok().map(Duration::from_millis);
        for (wait, quits) in [(after("crash-after"), false), (after("quit-after"), true)] {
            let Some(wait) = wait else { continue };
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(wait).await;
                eprintln!("update-scene {}: {running}", if quits { "quits" } else { "crashes" });
                if !quits {
                    std::process::exit(1);
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        }
        let first = restarted.is_none();
        // SAFETY: a scene's own process, as its window opens.
        unsafe { std::env::set_var(AGAIN, now().to_string()) };
        cx.spawn_in(window, async move |owner, cx| {
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            let start = Instant::now();
            // (its chat shown, or a new one's host picked)
            while !owner
                .update(cx, |s, _| if asked.new_chat { s.network.read(|app| app.hosts.remotes.values().any(|r| r.info.is_some())) } else { s.history_key.is_some() && s.host_draft_open() })
                .unwrap_or(false)
            {
                assert!(start.elapsed() < Duration::from_secs(60), "the chat never came");
                wait(cx, 100).await;
            }
            if first && asked.does != Do::Nothing {
                // (Update is there to press)
                while !matches!(updates::found(), Found::Ready(_)) {
                    assert!(start.elapsed() < Duration::from_secs(120), "the update was never offered");
                    wait(cx, 100).await;
                }
                if asked.unchecked {
                    let program = app_update::suite_restart("baude").expect("a newer version in place").program;
                    let copy = program.with_extension("copy");
                    std::fs::copy(&program, &copy).and_then(|_| std::fs::rename(&copy, &program)).expect("a copy of it");
                }
                // SAFETY: as above.
                unsafe { std::env::set_var(AGAIN, now().to_string()) };
                let _ = owner.update_in(cx, |s, window, cx| {
                    s.composer.update(cx, |input, cx| input.set_value(DRAFT, window, cx));
                    let ready = app_update::suite_restart("baude").expect("a newer version in place");
                    // (as those buttons do it)
                    match asked.does {
                        Do::Update => s.restart_update(ready, window, cx),
                        _ => {
                            let code = ready.code;
                            s.restart_app(window, cx);
                            s.decline_update(code, true, window, cx);
                        }
                    }
                });
                eprintln!("update-scene: the restart didn't go");
                return;
            }
            // (kept, or back on the one before and saying why it isn't on the new one)
            let settled = || {
                let back = std::iter::successors(Some(running + 1), |c| Some(c + 1)).take(5).any(|c| app_start::failed(App::Gpui, c));
                !app_start::unconfirmed(App::Gpui) && (!back || matches!(updates::found(), Found::Failed(_)))
            };
            while start.elapsed() < Duration::from_secs(asked.follow_s) || (!settled() && start.elapsed() < Duration::from_secs(30)) {
                wait(cx, 200).await;
            }
            let _ = owner.update_in(cx, |s, window, cx| {
                eprintln!("update-scene ends: {running}, held {:?}, box {:?}, bar {:?}", updates::held(), s.composer.read(cx).value(),
                    match updates::found() { Found::Failed(why) => why, Found::Ready(r) => format!("ready {}", r.code), other => format!("{other:?}") });
                let package = frontend_gpui::theme::load(None).expect("the theme");
                let mode = if asked.dark { gpui_kit::ThemeMode::Dark } else { gpui_kit::ThemeMode::Light };
                let _ = frontend_gpui::theme::apply_with_code_font(&package, mode, None, cx);
                window.refresh();
            });
            wait(cx, 1000).await;
            let _ = cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                match frontend_gpui::snapshot::image(window) {
                    Ok(image) => image.save(&asked.shot).expect("the picture"),
                    Err(error) => eprintln!("update-scene: {error}"),
                }
                cx.quit();
            });
        })
        .detach();
    }
}
