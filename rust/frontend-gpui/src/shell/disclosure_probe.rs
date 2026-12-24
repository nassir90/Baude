//! The disclosure-probe scene (snapshot builds): a made-up chat of folded runs, a run's kinds, a CI event and a
//! compaction, each opened and closed where it stands in the list, down the chat and at its end. Its caret and words
//! must stay on the pixel they were on. Each case's furthest move is said on stdout ("moved", in px, or "steady"),
//! and the shot's folder gets the first run with pictures closed and open.
//!
//!   frontend-gpui --session ID --scene disclosure-probe [--scene zoom:1.25] --snapshot out.png

use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

use client_core::history::{ChatBlock, CompactMeta, Compaction, ToolCall, ToolImage, ToolRun};
use gpui::{Bounds, Pixels, px};

use super::Shell;

thread_local! {
    /// Each header as last laid out, by its key: its caret, then its words.
    static HEADERS: RefCell<BTreeMap<String, Vec<Bounds<Pixels>>>> = RefCell::default();
    static SHELL: RefCell<Option<gpui::WeakEntity<Shell>>> = const { RefCell::new(None) };
}

/// A header laid out: where its caret and its words are.
pub(super) fn laid_out(key: &str, parts: Vec<Bounds<Pixels>>) {
    HEADERS.with_borrow_mut(|h| h.insert(key.to_owned(), parts));
}

/// The header last laid out under key, and forgotten.
pub(super) fn take(key: &str) -> Option<Vec<Bounds<Pixels>>> {
    HEADERS.with_borrow_mut(|h| h.remove(key))
}

pub(super) fn call(id: &str, image: bool, ended: bool) -> Arc<ChatBlock> {
    let input = serde_json::json!({ "command": format!("echo {id}") });
    Arc::new(ChatBlock::Tool(ToolCall {
        id: id.into(),
        name: "Bash".into(),
        description: format!("Say {id}"),
        body: format!("echo {id}"),
        input,
        output: ended.then(|| id.to_owned()),
        images: image.then(|| ToolImage { media_type: "image/png".into(), data: png() }).into_iter().collect(),
        failed: false,
        ended,
        interrupted: false,
    }))
}

/// A picture made here: a plain two-tone square.
fn png() -> Arc<[u8]> {
    let mut data = Vec::new();
    image::RgbaImage::from_fn(64, 64, |x, y| if (x / 16 + y / 16) % 2 == 0 { image::Rgba([70, 130, 180, 255]) } else { image::Rgba([240, 200, 90, 255]) })
        .write_to(&mut std::io::Cursor::new(&mut data), image::ImageFormat::Png)
        .unwrap();
    data.into()
}

pub(super) fn run(name: &str, calls: usize, image: bool, ended: bool) -> ToolRun {
    ToolRun((0..calls).map(|n| call(&format!("{name}-{n}"), image && n == 0, ended || n + 1 < calls)).collect())
}

/// The scene's cases: what each is called, its header's key and its block.
fn cases() -> Vec<(&'static str, Option<String>, ChatBlock)> {
    let fold_title = "CI: checks passed";
    let fold_text = "All 14 checks passed.";
    let summary = "The person asked for a **steady** header.";
    let words = |n: usize| ChatBlock::Reply("A line of the reply, long enough to wrap at some widths but not others. ".repeat(n));
    let tools = |name: &'static str, calls, image, ended| {
        let run = run(name, calls, image, ended);
        (name, Some(client_core::tool_view::run_key(&run)), ChatBlock::Tools(run))
    };
    vec![
        ("", None, ChatBlock::User("Tidy the garden notes.".into())),
        tools("plain", 3, false, true),
        ("", None, words(3)),
        tools("pictures", 3, true, true),
        ("", None, words(9)),
        tools("running", 2, false, false),
        ("", None, words(5)),
        ("fold", Some(format!("fold:{:x}", frontend_gpui::ui::hash(&format!("{fold_title}\n{fold_text}")))), ChatBlock::Fold {
            title: fold_title.into(),
            text: fold_text.into(),
        }),
        ("", None, words(4)),
        ("compaction", Some(format!("compaction:{:x}", frontend_gpui::ui::hash(summary))), ChatBlock::Compaction(Compaction {
            meta: CompactMeta { trigger: Some("auto".into()), pre_tokens: Some(184_000), post_tokens: Some(12_000), duration_ms: Some(41_000.) },
            summary: Some(summary.into()),
            ..Default::default()
        })),
        ("", None, words(20)),
        tools("late", 2, false, true),
        ("", None, words(2)),
        tools("last", 4, false, true),
    ]
}

pub(super) fn scene_blocks(scene: &[String]) -> Option<Vec<Arc<ChatBlock>>> {
    scene.iter().any(|s| s == "disclosure-probe").then(|| cases().into_iter().map(|(_, _, b)| Arc::new(b)).collect())
}

pub(super) fn of(scene: &[String], shell: gpui::WeakEntity<Shell>) {
    if scene.iter().any(|s| s == "disclosure-probe") {
        SHELL.set(Some(shell));
    }
}

/// Every case opened and closed three times at each place in the list, its header measured in each frame.
#[cfg(feature = "snapshot")]
pub(super) async fn measure(window: gpui::AnyWindowHandle, shot: &std::path::Path, cx: &mut gpui::AsyncApp) {
    let Some(shell) = SHELL.take() else { return };
    let mut frames = 0;
    let mut frame = async |cx: &mut gpui::AsyncApp| {
        let _ = cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        frames += 1;
        cx.background_executor().timer(std::time::Duration::from_millis(5)).await;
    };
    let save = |name: &str, cx: &mut gpui::AsyncApp| {
        if let Ok(Ok(image)) = cx.update_window(window, |_, window, _| window.render_to_image()) {
            let _ = image.save(shot.with_extension(format!("{name}.png")));
        }
    };
    for (index, (name, key, _)) in cases().into_iter().enumerate() {
        let Some(key) = key else { continue };
        // (as far down its window as each of these, a part of a pixel among them; None, the chat's end)
        for place in [Some(180.), Some(180.25), Some(180.5), Some(180.8), None] {
            let _ = shell.update(cx, |this, cx| {
                this.collapse_room = None;
                match place {
                    Some(down) => {
                        this.list.pause_following_tail();
                        this.list.scroll_to(gpui::ListOffset { item_ix: index, offset_in_item: px(0.) });
                        this.list.scroll_by(px(-down));
                    }
                    None => this.list.scroll_to_end(),
                }
                cx.notify();
            });
            for _ in 0..4 {
                frame(cx).await;
            }
            let Some(at) = take(&key) else {
                if place.is_some() {
                    println!("disclosure: {name} at {place:?}: not drawn");
                }
                continue;
            };
            let (mut caret, mut words) = (0_f32, 0_f32);
            let mut ys = vec![f32::from(at[0].top())];
            for press in 0..6 {
                let _ = shell.update(cx, |this, cx| {
                    let weak = cx.entity().downgrade();
                    let key = key.clone();
                    cx.defer(move |cx| super::tool_cards::toggle(&weak, (key, false), index, cx));
                    let _ = this;
                });
                for n in 0..4 {
                    frame(cx).await;
                    let Some(now) = take(&key) else { continue };
                    let far = |was: f32, part: usize| {
                        let by = f32::from(now[part].center().y - at[part].center().y);
                        if by.abs() > was.abs() { by } else { was }
                    };
                    (caret, words) = (far(caret, 0), far(words, 1));
                    if n == 3 {
                        ys.push(f32::from(now[0].top()));
                    }
                }
                if place == Some(180.) && press < 2 {
                    save(&format!("{name}-{}", if press == 0 { "open" } else { "closed" }), cx);
                }
            }
            let said = if caret.abs() < 0.01 && words.abs() < 0.01 { "steady" } else { "moved" };
            println!("disclosure: {name} at {place:?}: {said} caret {caret:.2} words {words:.2} tops {ys:?}");
        }
    }
    println!("disclosure: {frames} frames");
}
