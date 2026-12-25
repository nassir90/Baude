//! Scenes for the names ⌘K, the @ list and a Signal link's places show (BaudeInternal#588): `--scene names:pick=WORDS`
//! (⌘K opened, WORDS typed, the first name opened once the folder's have come; never one that opens the browser),
//! `names:places` (the places of a name found in several), `names:time` (how long a search over them takes, on stderr).

use std::time::{Duration, Instant};

use client_core::{ref_search::RefTarget, side_panel::signal::refs::{Loc, Ref}};
use frontend_gpui::{palette::PaletteOps as _, ref_list::{AtHost as _, PICK_LIMIT}};
use gpui::{Context, Window};

use super::Shell;

impl Shell {
    pub(super) fn scene_names(&mut self, step: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |owner, cx| {
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            for _ in 0..200 {
                wait(cx, 100).await;
                if owner.update(cx, |s, _| s.current().is_some() && !s.pending).unwrap_or(true) { break; }
            }
            wait(cx, 1500).await;
            if step == "places" {
                let _ = owner.update_in(cx, |s, window, cx| {
                    let mut r = Ref::new("compose.yaml", "file", "ambiguous");
                    r.locations = [("definition", "deploy/compose.yaml", Some(3)), ("definition", "deploy/staging/compose.yaml", Some(3)), ("reference", "docs/running.md", Some(41))]
                        .map(|(role, path, line)| Loc::new(role, path, line)).to_vec();
                    frontend_gpui::signal_ui::show_definition(s, r, window, cx);
                });
                return;
            }
            let words = step.strip_prefix("pick=").unwrap_or_default().to_owned();
            let _ = owner.update_in(cx, |s, window, cx| s.open_palette(&words, window, cx));
            let opened = Instant::now();
            for _ in 0..600 {
                wait(cx, 50).await;
                if owner.update(cx, |s, _| !s.names_loading()).unwrap_or(true) { break; }
            }
            eprintln!("names: all came after {} ms", opened.elapsed().as_millis());
            if step == "time" {
                let _ = owner.update(cx, |s, _| {
                    for query in ["", "m", "mod", "src mod", "settings"] {
                        let start = Instant::now();
                        for _ in 0..10 { s.at_search(query, PICK_LIMIT); }
                        let (_, matched, total) = s.at_search(query, PICK_LIMIT);
                        eprintln!("names: {query:?}: {matched} out of {total}, {:.1} ms", start.elapsed().as_secs_f64() * 1000. / 11.);
                    }
                });
                return;
            }
            wait(cx, 300).await;
            let _ = owner.update_in(cx, |s, window, cx| {
                let web = s.palette.as_ref().and_then(|p| p.picked()).is_none_or(|item| {
                    matches!(&item.target, RefTarget::Name { found: Some(f), .. } if f.github.is_some())
                });
                if web { eprintln!("names: not opened"); } else { s.palette_choose(0, window, cx); }
            });
        }).detach();
    }
}
