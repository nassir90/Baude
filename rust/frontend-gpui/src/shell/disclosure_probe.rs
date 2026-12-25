//! The disclosure-probe scene (snapshot builds): a made-up chat of folded runs, a run's kinds, a CI event and a
//! compaction, each opened and closed where it stands in the list, down the chat and at its end. Its caret and words
//! must stay on the pixel they were on. Each case's furthest move is said on stdout ("moved", in px, or "steady"),
//! and the shot's folder gets the first run with pictures closed and open.
//!
//!   frontend-gpui --session ID --scene disclosure-probe [--scene zoom:1.25] --snapshot out.png

use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

use client_core::history::{ChatBlock, CompactMeta, Compaction, ToolCall, ToolImage, ToolRun};
#[cfg(feature = "snapshot")]
use gpui::AppContext as _;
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
        background: None,
    }))
}

/// A picture made here: a plain two-tone square.
fn png() -> Arc<client_core::encoded::Encoded> {
    let mut data = Vec::new();
    image::RgbaImage::from_fn(64, 64, |x, y| if (x / 16 + y / 16) % 2 == 0 { image::Rgba([70, 130, 180, 255]) } else { image::Rgba([240, 200, 90, 255]) })
        .write_to(&mut std::io::Cursor::new(&mut data), image::ImageFormat::Png)
        .unwrap();
    Arc::new(data.into())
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
        ("", None, words(12)),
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

/// Where in the chat's window a case is tried.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Down(f32),
    End,
    OpenFromEnd(f32),
    /// Open, this far past where the chat would end were it closed.
    PastClosedEnd(f32),
}

/// Every case opened and closed twice at each place in the list, its header measured in each frame.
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
    let save = async |name: &str, cx: &mut gpui::AsyncApp| {
        frontend_gpui::snapshot::presented(cx.background_executor()).await;
        if let Ok(Ok(image)) = cx.update_window(window, |_, window, _| frontend_gpui::snapshot::image(window)) {
            let _ = image.save(shot.with_extension(format!("{name}.png")));
        }
    };
    // (the chat's rows in, and measured)
    for _ in 0..5 {
        frame(cx).await;
    }
    for (index, (name, key, _)) in cases().into_iter().enumerate() {
        let Some(key) = key else { continue };
        // (as far down its window as each of these, a part of a pixel among them; the chat's end; and opened first,
        // then that far up from the end, where closing it takes away what the list was scrolled into)
        let places = [
            Place::Down(180.), Place::Down(180.25), Place::Down(180.7), Place::End,
            Place::OpenFromEnd(0.), Place::OpenFromEnd(0.6), Place::OpenFromEnd(7.3), Place::OpenFromEnd(40.5),
            Place::PastClosedEnd(0.3), Place::PastClosedEnd(0.7), Place::PastClosedEnd(1.4), Place::PastClosedEnd(-0.6),
        ];
        for place in places {
            let opened = matches!(place, Place::OpenFromEnd(_) | Place::PastClosedEnd(_));
            // (only what's near the end can be in sight from there)
            if !matches!(place, Place::Down(_)) && !matches!(name, "late" | "last") {
                continue;
            }
            // (how far the chat scrolls with it closed)
            let mut closed_end = 0.;
            if matches!(place, Place::PastClosedEnd(_)) {
                let _ = shell.update(cx, |this, cx| {
                    this.collapse_room = None;
                    this.disclosed.remove(&(key.clone(), false));
                    this.list.remeasure();
                    this.list.scroll_to_end();
                    cx.notify();
                });
                for _ in 0..2 {
                    frame(cx).await;
                }
                closed_end = shell.update(cx, |this, _| f32::from(this.list.max_offset_for_scrollbar().y)).unwrap_or_default();
            }
            let _ = shell.update(cx, |this, cx| {
                this.collapse_room = None;
                this.disclosed.remove(&(key.clone(), false));
                if opened {
                    this.disclosed.insert((key.clone(), false));
                }
                this.list.remeasure();
                match place {
                    Place::Down(_) => {
                        this.list.pause_following_tail();
                        this.list.scroll_to(gpui::ListOffset { item_ix: index, offset_in_item: px(0.) });
                    }
                    Place::End | Place::OpenFromEnd(_) | Place::PastClosedEnd(_) => this.list.scroll_to_end(),
                }
                cx.notify();
            });
            // (scrolled once what's round it is measured)
            if !matches!(place, Place::End | Place::OpenFromEnd(0.)) {
                for _ in 0..2 {
                    frame(cx).await;
                }
                let _ = shell.update(cx, |this, cx| {
                    let end = f32::from(this.list.max_offset_for_scrollbar().y);
                    let up = match place {
                        Place::OpenFromEnd(up) => up,
                        Place::PastClosedEnd(past) => end - closed_end - past,
                        Place::Down(down) => down,
                        Place::End => 0.,
                    };
                    this.list.scroll_by(px(-up));
                    cx.notify();
                });
            }
            for _ in 0..3 {
                frame(cx).await;
            }
            let Some(at) = take(&key) else {
                println!("disclosure: {name} at {place:?}: not drawn");
                continue;
            };
            let (mut caret, mut words) = (0_f32, 0_f32);
            let mut ys = vec![f32::from(at[0].top())];
            for press in 0..4 {
                let _ = shell.update(cx, |this, cx| {
                    let weak = cx.entity().downgrade();
                    let key = key.clone();
                    cx.defer(move |cx| super::tool_cards::toggle(&weak, (key, false), index, cx));
                    let _ = this;
                });
                for n in 0..3 {
                    frame(cx).await;
                    let Some(now) = take(&key) else { continue };
                    let far = |was: f32, part: usize| {
                        let by = f32::from(now[part].center().y - at[part].center().y);
                        if by.abs() > was.abs() { by } else { was }
                    };
                    (caret, words) = (far(caret, 0), far(words, 1));
                    if n == 2 {
                        ys.push(f32::from(now[0].top()));
                    }
                }
                if place == Place::Down(180.) && press < 2 {
                    save(&format!("{name}-{}", if press == 0 { "open" } else { "closed" }), cx).await;
                }
            }
            let said = if caret.abs() < 0.01 && words.abs() < 0.01 { "steady" } else { "moved" };
            println!("disclosure: {name} at {place:?}: {said} caret {caret:.2} words {words:.2} tops {ys:?}");
        }
    }
    println!("disclosure: {frames} frames");
}
