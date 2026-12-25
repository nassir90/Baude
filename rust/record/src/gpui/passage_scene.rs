//! Headless regression scene. No picks are seeded. All selections and removals
//! go through the window's normal reader and text-view mouse handlers.
use super::*;
use gpui::{MouseButton as B, PlatformInput as E};

pub(super) async fn frame(cx: &mut gpui::AsyncWindowContext) {
    // A hidden snapshot window has no display link to deliver on_next_frame.
    // Drive its draw just like snapshot::once_settled, yielding for async layout.
    cx.background_executor().timer(Duration::from_millis(16)).await;
    cx.update(|window, cx| window.draw(cx).clear(cx)).expect("reader window closed");
}

async fn wait_for_rows(scroll: &gpui::ScrollHandle, cx: &mut gpui::AsyncWindowContext) {
    for _ in 0..60 {
        scroll.scroll_to_top_of_item(28);
        frame(cx).await;
        if [30, 32].iter().all(|&ix| scroll.bounds_for_item(ix).is_some_and(|b| {
            b.size.height > px(0.) && scroll.bounds().contains(&(b.origin + scroll.offset() + gpui::point(px(42.), px(10.))))
        })) {
            return;
        }
    }
    panic!("reader did not lay out the selected rows");
}

impl Record {
    pub(super) fn passage_scene(&mut self, mode: String, window: &mut Window, cx: &mut Context<Self>) {
        if mode == "bars" {
            self.meta.first_said = Some("> Review the outline\n\nWhat does this mean?".into());
        }
        let mut records = Records::default();
        for i in 0..60 {
            let text = match (mode.as_str(), i) {
                ("numbered", 30) => "1. Review the outline\n2. Share the draft".into(),
                ("third", 30) => "```rust\nlet count = 2;\nlet next = count + 1;\nlet draft = outline;\n```".into(),
                ("list", 30) => "- Review the outline\n- Review the outline".into(),
                ("line" | "three", 30) => "Review the outline and send a draft to the team.".into(),
                ("table" | "column", 30) => "| Task | Owner |\n| --- | --- |\n| Review the outline | Mira |".into(),
                ("code", 30) => "```rust\nlet draft = outline;\n```".into(),
                _ => format!("Day {i}   Review the outline and send a draft to the team. Check the revised milestones before publication."),
            };
            let id = Some(format!("day-{i}"));
            // (prompt: one in the box of the message a chat was started with, under its heading)
            records.items.push(if mode == "prompt" && i == 30 { Said::Start { text, id } } else { Said::Assistant { text, id } });
        }
        let chat = OpenChat { path: "studio-session.jsonl".into(), title: "Project journal".into(), cwd: String::new() };
        self.tabs.push(Tab::Chat(Chat { chat, records, summaries: Default::default(), unexplained: Default::default() }));
        self.selected = self.tabs.len() - 1;
        let scroll = self.chat_scroll.clone();
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            wait_for_rows(&scroll, cx).await;
            if mode == "shared" {
                // Use the ordinary Baude chat selection path, with no Record picks.
                let start = scroll.bounds_for_item(30).unwrap().origin + scroll.offset() + gpui::point(px(42.), px(31.));
                let _ = weak.update_in(cx, |_, window, cx| {
                    gpui_kit::text::set_chat_selection(window.window_handle().window_id(), Some((start, start + gpui::point(px(100.), px(0.)))));
                    cx.notify();
                });
                for _ in 0..60 {
                    frame(cx).await;
                    let pieces = cx.update(|w, _| gpui_kit::text::shared_pieces(w.window_handle().window_id())).unwrap();
                    if pieces.iter().any(|(_, text, _)| !text.trim().is_empty()) {
                        eprintln!("Ordinary chat selection {pieces:?}");
                        return;
                    }
                }
                panic!("no ordinary chat selection appeared");
            }
            let mut drags = match mode.as_str() {
                "middle" => [(30, 75., 31., 83.), (32, 24., 10., 125.)],
                "third" => [(30, 34., 58., 109.), (32, 24., 10., 125.)],
                "column" => [(30, 398., 43., 50.), (32, 24., 10., 125.)],
                "numbered" => [(30, 37., 14., 107.), (30, 37., 34., 105.)],
                "three" => [(30, 24., 12., 50.), (30, 98., 12., 45.)],
                "wrap" => [(30, 22., 31., 100.), (32, 24., 10., 125.)],
                "list" => [(30, 26., 14., 118.), (30, 26., 38., 118.)],
                "line" => [(30, 24., 12., 96.), (30, 170., 12., 99.)],
                "table" => [(30, 33., 43., 109.), (32, 24., 10., 125.)],
                "prompt" => [(30, 24., 40., 214.), (32, 24., 10., 214.)],
                "code" => [(30, 34., 21., 109.), (32, 24., 10., 125.)],
                _ => [(30, 24., 10., 214.), (32, 24., 10., 214.)],
            }.to_vec();
            if mode == "three" { drags.push((30, 165., 12., 60.)); }
            for (step, (ix, x, y, width)) in drags.into_iter().enumerate() {
                let b = scroll.bounds_for_item(ix).unwrap();
                let pos = b.origin + scroll.offset() + gpui::point(px(x + 20.), px(y));
                let end = pos + gpui::point(px(width), px(0.));
                let modifiers = gpui::Modifiers { platform: step > 0, ..Default::default() };
                for event in [
                    E::MouseMove(gpui::MouseMoveEvent { position: pos, modifiers, ..Default::default() }),
                    E::MouseDown(gpui::MouseDownEvent { position: pos, button: B::Left, click_count: 1, modifiers, ..Default::default() }),
                    E::MouseMove(gpui::MouseMoveEvent { position: end, pressed_button: Some(B::Left), modifiers, ..Default::default() }),
                    E::MouseUp(gpui::MouseUpEvent { position: end, button: B::Left, click_count: 1, modifiers, ..Default::default() }),
                    E::MouseMove(gpui::MouseMoveEvent { position: end + gpui::point(px(41.), px(50.)), ..Default::default() }),
                ] {
                    if matches!(&event, E::MouseUp(_)) {
                        let mut ready = false;
                        for _ in 0..60 {
                            ready = cx.update(|w,c| gpui_kit::text::selected_text_view(w.window_handle().window_id(), c).is_some()).unwrap();
                            if ready { break; }
                            frame(cx).await;
                        }
                        assert!(ready, "no live selection before release on drag {step}");
                    }
                    let _ = cx.update(|w,c| { w.dispatch_event(event,c); });
                    frame(cx).await;
                }
                let _ = weak.update(cx, |this, _| eprintln!("Record selection {step} {:?}", this.meta.passages.label()));
            }
            if mode == "away" {
                scroll.scroll_to_top_of_item(40);
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
            if matches!(mode.as_str(), "wide" | "remove") {
                let old_width = scroll.bounds().size.width;
                let _ = weak.update(cx, |this,cx| { this.side = false; cx.notify(); });
                for _ in 0..60 {
                    frame(cx).await;
                    if scroll.bounds().size.width > old_width { break; }
                }
                assert!(scroll.bounds().size.width > old_width);
                wait_for_rows(&scroll, cx).await;
                if mode == "remove" {
                    let position = scroll.bounds_for_item(30).unwrap().origin + scroll.offset() + gpui::point(px(65.),px(10.));
                    let modifiers = gpui::Modifiers { platform:true, ..Default::default() };
                    for event in [
                        E::MouseMove(gpui::MouseMoveEvent { position, modifiers, ..Default::default() }),
                        E::MouseDown(gpui::MouseDownEvent { position, button:B::Left, click_count:1, modifiers, ..Default::default() }),
                        E::MouseUp(gpui::MouseUpEvent { position, button:B::Left, click_count:1, modifiers, ..Default::default() }),
                    ] {
                        let _ = cx.update(|w,c| { w.dispatch_event(event,c); });
                        frame(cx).await;
                    }
                    let _ = weak.update(cx, |this,_| {
                        assert_eq!(this.meta.marks.count(), 1);
                        assert_eq!(this.meta.passages.picks.len(), 1);
                        assert!(this.meta.passages.picks[0].contains("32"));
                        eprintln!("Record passage removal passed");
                    });
                }
            }
        }).detach();
    }
}

impl Record {
    pub(super) fn page_check(&mut self, mode: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Tab::Note(note)) = self.tabs.get(self.selected) else { panic!("no note") };
        let input = note.text.clone();
        let raw = input.read(cx).value();
        if mode == "routing" {
            let code = cx.new(|cx| frontend_gpui::code_view::CodeView::new(false, 1., window, cx));
            self.tabs.push(Tab::Code(CodeTab { path:"sample.rs".into(), view:code.clone() }));
            self.selected=self.tabs.len()-1;
            self.right_page=0;
            self.right_open=true;
            cx.notify();
            cx.spawn_in(window,async move |weak,cx| {
                frame(cx).await;
                let key = |cx: &mut gpui::AsyncWindowContext| {
                    let keystroke=gpui::Keystroke{key:"=".into(),modifiers:gpui::Modifiers{platform:cfg!(target_os="macos"),control:!cfg!(target_os="macos"),..Default::default()},..Default::default()};
                    cx.update(|w,c| w.dispatch_event(E::KeyDown(gpui::KeyDownEvent{keystroke,is_held:false,prefer_character_input:false}),c)).unwrap();
                };
                cx.update(|w,c|w.focus(&gpui::Focusable::focus_handle(code.read(c),c),c)).unwrap();
                frame(cx).await;
                key(cx);
                frame(cx).await;
                weak.update_in(cx,|this,w,c| {
                    assert_eq!(this.reading_zoom(),1.3);
                    this.meta.input.update(c,|i,c|i.focus(w,c));
                }).unwrap();
                frame(cx).await;
                key(cx);
                frame(cx).await;
                weak.update_in(cx,|this,w,c| {
                    assert_eq!(this.reading_zoom(),1.4);
                    this.tabs.push(Tab::Fixes);
                    this.selected=this.tabs.len()-1;
                    this.right_open=false;
                    w.focus(&this.focus,c);
                    assert!(!this.reading_shortcuts(w,c));
                    this.tabs.pop();
                    this.tabs.pop();
                    this.selected=0;
                    c.notify();
                }).unwrap();
                eprintln!("Page check passed routing");
            }).detach();
            return;
        }
        if matches!(mode.as_str(), "after" | "trailing" | "restore") {
            let at = raw.find("| Station |").unwrap();
            let (table, _) = input.read(cx).table_layout_at(at).unwrap();
            let position = gpui::point(table.left()+px(60.),table.bottom()+px(32.));
            assert!(!self.saving);
            cx.spawn_in(window, async move |weak,cx| {
                for event in [
                    E::MouseMove(gpui::MouseMoveEvent{position,..Default::default()}),
                    E::MouseDown(gpui::MouseDownEvent{position,button:B::Left,click_count:1,..Default::default()}),
                    E::MouseUp(gpui::MouseUpEvent{position,button:B::Left,click_count:1,..Default::default()}),
                ] {
                    cx.update(|w,c|w.dispatch_event(event,c)).unwrap();
                    frame(cx).await;
                }
                weak.update(cx,|this,c| {
                    let i=input.read(c);
                    assert_eq!(i.cursor(),raw.len());
                    assert!(!i.table_preview_at(at));
                    assert_eq!(raw.ends_with('\n'),mode=="trailing");
                    assert_eq!(i.value(),raw);
                    assert_eq!(this.notebook().unwrap().pages["Home"],raw.as_ref());
                    assert!(!this.saving);
                }).unwrap();
                if mode=="restore" {
                    let position=cx.update(|_,c| input.read(c).bounds_for_offset(4).unwrap().center()).unwrap();
                    for event in [
                        E::MouseMove(gpui::MouseMoveEvent{position,..Default::default()}),
                        E::MouseDown(gpui::MouseDownEvent{position,button:B::Left,click_count:1,..Default::default()}),
                        E::MouseUp(gpui::MouseUpEvent{position,button:B::Left,click_count:1,..Default::default()}),
                    ] {
                        cx.update(|w,c|w.dispatch_event(event,c)).unwrap();
                        frame(cx).await;
                    }
                    weak.update(cx,|this,c| {
                        assert!(input.read(c).table_preview_at(at));
                        assert_eq!(input.read(c).value(),raw);
                        assert!(!this.saving);
                    }).unwrap();
                }
                eprintln!("Page check passed {mode}");
            }).detach();
            return;
        }
        if mode == "typing" {
            let at = raw.len();
            assert!(input.read(cx).table_preview_at(at-1));
            input.update(cx, |i,c| { i.set_cursor(at,window,c); i.focus(window,c); });
            cx.spawn_in(window, async move |_,cx| {
                for part in ["", " |", "\n| ", "Lake", " | 4 |"] {
                    if !part.is_empty() {
                        input.update_in(cx,|i,w,c| { let n=i.value().len(); i.replace_range(n..n,part,w,c); }).unwrap();
                    }
                    frame(cx).await;
                    cx.update(|_,c| {
                        let i=input.read(c);
                        assert_eq!(i.cursor(),i.value().len());
                        assert!(!i.table_preview_at(i.cursor()-1),"last row hidden after {part}");
                    }).unwrap();
                }
                eprintln!("Page check passed typing");
            }).detach();
            return;
        }
        if mode == "proposal" {
            let start = raw.find("| North |").unwrap();
            assert!(input.read(cx).table_preview_at(start));
            *note.marks.borrow_mut() = vec![("North".into(), Some(start + 2))];
            input.update(cx, |_, cx| cx.notify());
            cx.spawn_in(window, async move |_, cx| {
                for _ in 0..12 {
                    frame(cx).await;
                    let revealed = cx.update(|_, cx| !input.read(cx).table_preview_at(start)).unwrap();
                    if revealed { break; }
                }
                assert!(!cx.update(|_, cx| input.read(cx).table_preview_at(start)).unwrap());
                assert_eq!(cx.update(|_,cx| input.read(cx).value()).unwrap(), raw);
                eprintln!("Page check passed proposal");
            }).detach();
            return;
        }
        let steps = std::env::var("RECORD_PAGE_STEPS").ok().and_then(|n| n.parse().ok()).unwrap_or(3);
        if mode == "anchor" {
            let scroll = self.note_scroll.clone();
            cx.spawn_in(window, async move |weak, cx| {
                scroll.set_offset(gpui::point(px(0.), px(-1200.)));
                frame(cx).await;
                assert!(scroll.offset().y < px(-1000.));
                let at = cx.update(|_, cx| {
                    let p = scroll.bounds().origin + gpui::point(px(100.), px(1.));
                    input.read(cx).index_for_mouse_position(p)
                }).unwrap();
                let top = |cx: &mut gpui::AsyncWindowContext| {
                    cx.update(|_, cx| input.read(cx).bounds_for_offset(at).unwrap().top()).unwrap()
                };
                let before = top(cx);
                assert!((before - scroll.bounds().top()).abs() < px(40.));
                for (key, expected) in [("=", 1.4), ("=", 1.5), ("-", 1.4)].into_iter().take(steps) {
                    let keystroke = gpui::Keystroke {
                        key: key.into(),
                        modifiers: gpui::Modifiers { platform: cfg!(target_os="macos"), control: !cfg!(target_os="macos"), ..Default::default() },
                        ..Default::default()
                    };
                    cx.update(|w,c| w.dispatch_event(E::KeyDown(gpui::KeyDownEvent{keystroke,is_held:false,prefer_character_input:false}),c)).unwrap();
                    for _ in 0..12 {
                        frame(cx).await;
                        if weak.update(cx, |this, _| this.zoom_anchor.is_none()).unwrap() {
                            frame(cx).await;
                            break;
                        }
                    }
                    weak.update(cx, |this, _| {
                        assert_eq!(this.reading_zoom(), expected);
                        assert!(this.zoom_anchor.is_none());
                    }).unwrap();
                    eprintln!("page anchor {at}: {before:?} -> {:?} after {key}", top(cx));
                    assert!((top(cx) - before).abs() < px(2.));
                }
                assert_eq!(cx.update(|_,c| input.read(c).value()).unwrap(),raw);
                eprintln!("Page check passed anchor");
            }).detach();
            return;
        }
        let scroll = self.note_scroll.clone();
        let start = raw.find("| Station |").unwrap();
        cx.spawn_in(window, async move |weak, cx| {
            let at = cx.update(|_, cx| input.read(cx).bounds_for_offset(start).unwrap()).unwrap();
            let pos = at.origin + gpui::point(px(10.), at.size.height * 2.);
            let (table,wrapped)=cx.update(|_, c| input.read(c).table_layout_at(start).unwrap()).unwrap();
            let below=raw.find("Visit the two").unwrap();
            let gap=cx.update(|_, c| input.read(c).bounds_for_offset(below).unwrap().top()).unwrap()-table.bottom();
            eprintln!("table {table:?} gap {gap:?} line {:?}",at.size.height);
            assert!(table.size.height > px(60.) && gap>=px(-1.) && gap<=at.size.height*1.6);
            if matches!(mode.as_str(), "web" | "mail" | "tel" | "rightlink") {
                let position=table.origin+gpui::point(px(26.),table.size.height/2.);
                let modifiers=gpui::Modifiers{platform:cfg!(target_os="macos"),control:!cfg!(target_os="macos"),..Default::default()};
                let calls=std::rc::Rc::new(std::cell::Cell::new(0));
                let count=calls.clone();
                let button=if mode=="rightlink" { B::Right } else { B::Left };
                let expected=if mode=="tel" { "tel:+15550100" } else if mode=="mail" { "mailto:route@example.org" } else { "https://example.org/map" };
                gpui_kit::text::set_link_opener(move |url,_,_| {
                    assert_eq!(url,expected);
                    count.set(count.get()+1);
                    true
                });
                for event in [
                    E::MouseMove(gpui::MouseMoveEvent{position,modifiers,..Default::default()}),
                    E::MouseDown(gpui::MouseDownEvent{position,modifiers,button,click_count:1,..Default::default()}),
                    E::MouseUp(gpui::MouseUpEvent{position,modifiers,button,click_count:1,..Default::default()})
                ] {
                    cx.update(|w,c|w.dispatch_event(event,c)).unwrap();
                    frame(cx).await;
                }
                assert_eq!(calls.get(),usize::from(button==B::Left));
                assert!(cx.update(|_,c|input.read(c).table_preview_at(start)).unwrap());
            } else if mode=="links" {
                // (the middle of the head and of each of its two rows, however tall this font has them)
                let row=f32::from(table.size.height)/3.;
                let [head,first,second]=[row/2.,row*1.5,row*2.5];
                let hit=|dy:f32, cx: &mut gpui::AsyncWindowContext| {
                    let p=table.origin+gpui::point(px(26.),px(dy));
                    cx.update(|_,c| input.read(c).index_for_mouse_position(p)).unwrap()
                };
                let padding=table.origin+gpui::point(px(2.),px(first));
                assert!(cx.update(|_,c| input.read(c).page_hit(padding).is_none()).unwrap());
                let padding_hits = cx.update(|_,c| [head,first,second].map(|dy| {
                    input.read(c).index_for_mouse_position(table.origin + gpui::point(px(2.),px(dy)))
                })).unwrap();
                assert!(padding_hits.windows(2).all(|pair|pair[0]<pair[1]),"{padding_hits:?}");
                let x=(8..240).find(|x| {
                    let p=table.origin+gpui::point(px(*x as f32),px(first));
                    cx.update(|_,c| input.read(c).page_hit(p).is_some_and(|i|raw[i..].starts_with("Maps"))).unwrap()
                }).expect("mixed-format Maps link");
                // (each letter of a link's label before it, past its escaped bar)
                assert!((8..240).any(|x| {
                    let p=table.origin+gpui::point(px(x as f32),px(first));
                    cx.update(|_,c| input.read(c).page_hit(p).is_some_and(|i|raw[i..].starts_with("本"))).unwrap()
                }));
                let home=raw.find("Maps").unwrap();
                let name=hit(second, cx);
                eprintln!("cell offsets {home} {name}");
                assert!(frontend_gpui::page_editor::link_at(&raw,home).is_some());
                assert_eq!(client_core::record::markdown::ref_at(&raw,name).as_deref(),Some("Rain"));
                let position=table.origin+gpui::point(px(x as f32),px(first));
                let modifiers=gpui::Modifiers{platform:cfg!(target_os="macos"),control:!cfg!(target_os="macos"),..Default::default()};
                for event in [
                    E::MouseMove(gpui::MouseMoveEvent{position,modifiers,..Default::default()}),
                    E::MouseDown(gpui::MouseDownEvent{position,modifiers,button:B::Left,click_count:1,..Default::default()}),
                    E::MouseUp(gpui::MouseUpEvent{position,modifiers,button:B::Left,click_count:1,..Default::default()})
                ] {
                    cx.update(|w,c| w.dispatch_event(event,c)).unwrap();
                    frame(cx).await;
                }
                weak.update(cx, |this,_|assert!(matches!(this.tabs.get(this.selected),Some(Tab::Note(n)) if n.page=="Maps"))).unwrap();
            } else if mode=="reflow" {
                let keystroke=gpui::Keystroke{key:"=".into(),modifiers:gpui::Modifiers{platform:cfg!(target_os="macos"),control:!cfg!(target_os="macos"),..Default::default()},..Default::default()};
                cx.update(|w,c| w.dispatch_event(E::KeyDown(gpui::KeyDownEvent{keystroke,is_held:false,prefer_character_input:false}),c)).unwrap();
                for _ in 0..5 { frame(cx).await; }
                let space=weak.update(cx, |this,_|{
                    assert_eq!(this.reading_zoom(),1.4);
                    this.body*this.reading_zoom()*frontend_gpui::page_looks::LINE_SPACE
                }).unwrap();
                cx.update(|_,c| {
                    let state=input.read(c);
                    let (table,_)=state.table_layout_at(start).unwrap();
                    let gap=state.bounds_for_offset(below).unwrap().top()-table.bottom();
                    let h=state.bounds_for_offset(start).unwrap().size.height;
                    // One blank line, with the space over it and over the paragraph after it.
                    assert!((gap-h-px(2.*space)).abs()<px(1.),"gap {gap:?} line {h:?} space {space}");
                }).unwrap();
            } else if mode=="wheel" {
                let old=scroll.offset().y;
                for event in [
                    E::MouseMove(gpui::MouseMoveEvent{position:pos,..Default::default()}),
                    E::Scroll(gpui::ScrollEvent{position:pos,delta:gpui::ScrollDelta::Pixels(gpui::point(px(0.),px(-90.))),..Default::default()})
                ] {
                    cx.update(|w,c| w.dispatch_event(event,c)).unwrap();
                    frame(cx).await;
                }
                assert!(scroll.offset().y<old);
            } else if mode=="wrap" {
                let p=table.origin+gpui::point(table.size.width-px(17.),px(17.));
                for event in [
                    E::MouseMove(gpui::MouseMoveEvent{position:p,..Default::default()}),
                    E::MouseDown(gpui::MouseDownEvent{position:p,button:B::Left,click_count:1,..Default::default()}),
                    E::MouseUp(gpui::MouseUpEvent{position:p,button:B::Left,click_count:1,..Default::default()})
                ] {
                    cx.update(|w,c| w.dispatch_event(event,c)).unwrap();
                    frame(cx).await;
                }
                for _ in 0..4 { frame(cx).await; }
                let (after,now) = cx.update(|_, c| input.read(c).table_layout_at(start).unwrap()).unwrap();
                eprintln!("wrapped {wrapped} -> {now}, height {:?} -> {:?}",table.size.height, after.size.height);
                assert!(!wrapped && now && after.size.height > table.size.height);
                cx.update(|w,c| w.dispatch_event(E::MouseMove(gpui::MouseMoveEvent{position:table.origin-gpui::point(px(1.),px(1.)),..Default::default()}),c)).unwrap();
                frame(cx).await;
                frame(cx).await;
                let resting=cx.update(|_,c|input.read(c).table_layout_at(start).unwrap().0).unwrap();
                assert_eq!(resting.size.height,after.size.height,"wrapped table jumped when hover ended");
            } else if mode=="view" || mode=="dark" || mode=="long" {
                assert!(table.contains(&pos));
            } else if matches!(mode.as_str(), "drag" | "zoom" | "menu") {
                let end = pos + gpui::point(px(50.), px(0.));
                for event in [
                    E::MouseMove(gpui::MouseMoveEvent { position: pos, ..Default::default() }),
                    E::MouseDown(gpui::MouseDownEvent { position: pos, button: B::Left, click_count: 1, ..Default::default() }),
                    E::MouseMove(gpui::MouseMoveEvent { position: end, pressed_button: Some(B::Left), ..Default::default() }),
                    E::MouseUp(gpui::MouseUpEvent { position: end, button: B::Left, click_count: 1, ..Default::default() }),
                ] {
                    cx.update(|w,c| w.dispatch_event(event,c)).unwrap();
                    frame(cx).await;
                }
                let selected = cx.update(|w,c| gpui_kit::text::selected_text_view(w.window_handle().window_id(),c)).unwrap();
                eprintln!("cell selection {selected:?}");
                assert!(selected.as_ref().is_some_and(|(_, text)| text.contains("orth")));
                if mode == "menu" {
                    let before = cx.update(|_,c|input.read(c).cursor()).unwrap();
                    for event in [
                        E::MouseDown(gpui::MouseDownEvent { position: end, button: B::Right, click_count: 1, ..Default::default() }),
                        E::MouseUp(gpui::MouseUpEvent { position: end, button: B::Right, click_count: 1, ..Default::default() }),
                    ] {
                        cx.update(|w,c| w.dispatch_event(event,c)).unwrap();
                        frame(cx).await;
                    }
                    cx.update(|w,c| {
                        assert_eq!(input.read(c).cursor(),before);
                        assert!(input.read(c).table_preview_at(start));
                        assert_eq!(gpui_kit::text::selected_text_view(w.window_handle().window_id(),c),selected);
                    }).unwrap();
                }
                if mode == "zoom" {
                    for (key, expected) in [("0", 1.), ("=", 1.1), ("-", 1.)].into_iter().take(steps) {
                        let keystroke = gpui::Keystroke { key: key.into(), modifiers: gpui::Modifiers { platform: cfg!(target_os="macos"), control: !cfg!(target_os="macos"), ..Default::default() }, ..Default::default() };
                        cx.update(|w,c| w.dispatch_event(E::KeyDown(gpui::KeyDownEvent{keystroke,is_held:false,prefer_character_input:false}),c)).unwrap();
                        for _ in 0..4 { frame(cx).await; }
                        assert!(cx.update(|_,c| input.read(c).table_preview_at(start)).unwrap());
                        weak.update(cx,|this,_|assert_eq!(this.reading_zoom(),expected)).unwrap();
                    }
                }
            } else if mode == "selection" {
                let end = raw.find("bridge").unwrap() + 6;
                input.update(cx, |i,c| i.restore_selection(2..end, false, c));
                frame(cx).await;
                assert_eq!(cx.update(|_,c| input.read(c).selection_range()).unwrap(), 2..end);
            } else {
                for event in [
                    E::MouseMove(gpui::MouseMoveEvent { position: pos, ..Default::default() }),
                    E::MouseDown(gpui::MouseDownEvent { position: pos, button: B::Left, click_count: 1, ..Default::default() }),
                    E::MouseUp(gpui::MouseUpEvent { position: pos, button: B::Left, click_count: 1, ..Default::default() }),
                ] {
                    cx.update(|w,c| w.dispatch_event(event,c)).unwrap();
                    frame(cx).await;
                }
                let caret = cx.update(|_,c| input.read(c).cursor()).unwrap();
                eprintln!("page click at {pos:?}, cursor {caret}");
                assert_eq!(caret, raw.find("| North |").unwrap());
                if mode == "change" {
                    let ix = raw.find("12 |").unwrap();
                    input.update_in(cx, |i,w,c| {
                        i.replace_range(ix..ix+2, "17", w, c);
                        i.set_cursor(raw.len(), w, c);
                    }).unwrap();
                    frame(cx).await;
                    assert_eq!(cx.update(|_,c| input.read(c).value().to_string()).unwrap(), raw.replace("12 |", "17 |"));
                    eprintln!("Page check passed change");
                    return;
                }

            }
            assert_eq!(cx.update(|_,c| input.read(c).value()).unwrap(),raw);
            eprintln!("Page check passed {mode}");
        }).detach();
    }
}

impl Record {
    pub(super) fn check_decisions(&mut self, mode: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Tab::Note(note)) = self.tabs.get(self.selected) else { panic!() };
        let page = note.page.clone();
        let input = note.text.clone();
        let original = input.read(cx).value();
        self.save_now();
        let id=self.current.clone().unwrap();
        cx.spawn_in(window,async move |weak,cx|{
            let mut ready = false;
            for _ in 0..60 {
                frame(cx).await;
                ready=cx.update(|_,c| {
                    let i=input.read(c);
                    i.has_review_space() && i.bounds_for_offset(original.find("Bring").unwrap()).is_some()
                }).unwrap();
                if ready { break; }
            }
            assert!(ready,"no review rows in the input");
            frame(cx).await;
            weak.update(cx,|this,c| {
                let shown = input.read(c).value();
                if mode=="list" { assert!(shown.contains("- Bring"), "fixture must retain a pasted hyphen"); }
                assert_eq!(client_core::markdown_box::to_markdown(&shown),original.as_ref());
                assert_eq!(this.notebook().unwrap().pages[&page],original.as_ref());
                assert_eq!(client_core::record::store::Store::open().find(&id).unwrap().pages[&page],original.as_ref());
            }).unwrap();
            let key=|key:&str,cx:&mut gpui::AsyncWindowContext|{
                let keystroke=gpui::Keystroke{key:key.into(),modifiers:gpui::Modifiers{platform:key=="z" && cfg!(target_os="macos"),control:key=="z" && !cfg!(target_os="macos"),..Default::default()},..Default::default()};
                cx.update(|w,c| w.dispatch_event(E::KeyDown(gpui::KeyDownEvent{keystroke,is_held:false,prefer_character_input:false}),c)).unwrap();
            };
            let bounds = |key: &str| super::edits::CONTROLS.with_borrow(|m| *m.get(key).unwrap_or_else(|| panic!("missing {key}: {:?}", m.keys())));
            if let Some(target) = match mode.as_str() {
                "card" => Some("card-e1-true"),
                "accept" => Some("page-Tuesday-true"),
                "reject" => Some("page-Tuesday-false"),
                "unmatched" => Some("page-a map-false"),
                "green" => Some("green-Tuesday"),
                "delete"|"restore" => Some("Archive"),
                _ => None,
            } {
                let position=bounds(target).center();
                for event in [
                    E::MouseMove(gpui::MouseMoveEvent{position,..Default::default()}),
                    E::MouseDown(gpui::MouseDownEvent{position,button:B::Left,click_count:1,..Default::default()}),
                    E::MouseUp(gpui::MouseUpEvent{position,button:B::Left,click_count:1,..Default::default()}),
                ] {
                    cx.update(|w,c|w.dispatch_event(event,c)).unwrap();
                    frame(cx).await;
                }
            }
            match mode.as_str() {
                "delete"|"restore" => {
                    if mode == "delete" {
                        frame(cx).await;
                        let body = bounds("removed-body");
                        let start = gpui::point(body.left() + px(1.), body.center().y);
                        let end = gpui::point(body.right() - px(1.), start.y);
                        for event in [
                            E::MouseMove(gpui::MouseMoveEvent { position: start, ..Default::default() }),
                            E::MouseDown(gpui::MouseDownEvent { position: start, button: B::Left, click_count: 1, ..Default::default() }),
                            E::MouseMove(gpui::MouseMoveEvent { position: end, pressed_button: Some(B::Left), ..Default::default() }),
                            E::MouseUp(gpui::MouseUpEvent { position: end, button: B::Left, click_count: 1, ..Default::default() }),
                        ] {
                            cx.update(|w,c| w.dispatch_event(event,c)).unwrap();
                            frame(cx).await;
                        }
                        let (view, text) = cx.update(|w,c| {
                            gpui_kit::text::selected_text_view(w.window_handle().window_id(), c)
                        }).unwrap().expect("deleted page text must be selectable");
                        assert!(view.contains("removed-body"), "{view}");
                        assert!(text.contains("previous trail crosses the old bridge"), "{text}");
                    }
                    weak.update_in(cx,|this,w,c| {
                        assert!(matches!(this.tabs.get(this.selected),Some(Tab::Deleted(p,t)) if p=="Archive" && t.contains("old bridge")));
                        assert!(!this.notebook().unwrap().pages.contains_key("Archive"));
                        if mode=="restore" {
                            this.meta_undo(w,c);
                            assert!(this.notebook().unwrap().pages.contains_key("Archive"));
                            assert!(!this.tabs.iter().any(|t|matches!(t,Tab::Deleted(..))));
                        }
                    }).unwrap();
                }
                "step" => {
                    for (forward, word) in [(true, "Tuesday"), (true, "a map"), (true, "Tuesday"), (false,"a map")] {
                        weak.update_in(cx,|this,w,c| this.step_edit(forward,w,c)).unwrap();
                        frame(cx).await;
                        cx.update(|_,c| assert_eq!(input.read(c).cursor(),original.find(word).unwrap()+word.len())).unwrap();
                    }
                }
                "table" => {
                    cx.update(|_,c| { assert!(!input.read(c).table_preview_at(original.find("Tuesday").unwrap())); assert!(bounds("green-Tuesday").size.width>px(1.)); }).unwrap();
                }
                "unmatched" => weak.update(cx,|this,_| {
                    assert_eq!(this.edits.len(),1);
                    assert_eq!(this.edits[0].id,"Tuesday");
                }).unwrap(),
                "duplicate" => {
                    input.update_in(cx,|i,w,c|i.replace_range(0..7,"Friday",w,c)).unwrap();
                    frame(cx).await;
                    weak.update(cx,|this,_|assert_eq!(this.edits[0].gone, Some(true))).unwrap();
                    input.update_in(cx,|i,w,c|{ i.set_cursor(i.text().len(),w,c); i.focus(w,c); }).unwrap();
                    frame(cx).await;
                    key("tab",cx);
                    frame(cx).await;
                    weak.update(cx,|this,c| {
                        assert_eq!(this.edits.len(),2);
                        assert!(!input.read(c).value().contains("Wednesday"));
                    }).unwrap();
                }
                "down" => {
                    let at=original.find("Tuesday").unwrap();
                    input.update_in(cx,|i,w,c|{ i.set_cursor(at,w,c); i.focus(w,c); }).unwrap();
                    frame(cx).await;
                    key("down",cx);
                    frame(cx).await;
                    cx.update(|_,c| assert!(input.read(c).cursor()>=original.find("| Station").unwrap())).unwrap();
                    key("up",cx);
                    frame(cx).await;
                    cx.update(|_,c| assert!((at-2..=at+7).contains(&input.read(c).cursor()))).unwrap();
                }
                "accept"|"reject"|"keys"|"rename"|"card"|"green"|"list" => {
                    if mode=="green" {
                        key("tab",cx);
                        frame(cx).await;
                    }
                    if mode=="keys" || mode=="rename" || mode=="list" {
                        input.update_in(cx,|i,w,c|{ i.set_cursor(original.find("Tuesday").unwrap()+1,w,c); i.focus(w,c); }).unwrap();
                        frame(cx).await;
                        key("tab",cx);
                        frame(cx).await;
                    }
                    weak.update(cx,|this,c|{
                        assert_eq!(this.edits.len(),1);
                        let expected = if mode=="reject" { original.to_string() } else { original.replace("Tuesday","Wednesday") };
                        assert_eq!(client_core::markdown_box::to_markdown(&input.read(c).value()),expected);
                        assert_eq!(this.notebook().unwrap().pages[&page],expected);
                    }).unwrap();
                    if mode=="keys" {
                        key("z",cx);
                        frame(cx).await;
                        input.update_in(cx,|i,w,c| {
                            assert_eq!(i.value(),original);
                            i.set_cursor(original.find("a map").unwrap()+1,w,c);
                        }).unwrap();
                        key("escape",cx);
                        frame(cx).await;
                        weak.update(cx,|this,c|{
                            assert!(this.edits.is_empty());
                            assert_eq!(input.read(c).value(),original);
                            assert_eq!(this.notebook().unwrap().pages[&page],original.as_ref());
                        }).unwrap();
                    }
                }
                "meta" => assert!(bounds("card-e1-true").size.width > px(0.)),
                "long" => cx.update(|_,c|{
                    let first=input.read(c).bounds_for_offset(0).unwrap();
                    assert!(bounds("page-Tuesday-true").top()>first.top()+px(40.));
                    assert!(bounds("page-a map-false").top()>bounds("page-Tuesday-true").top());
                }).unwrap(),
                "page"|"two"|"quote"|"newline" => {
                    let green=bounds("green-Tuesday");
                    let word=cx.update(|_,c|input.read(c).bounds_for_offset(original.find("Tuesday").unwrap()).unwrap()).unwrap();
                    if matches!(mode.as_str(),"quote"|"newline") {
                        assert!(green.top()>word.top() && green.top()-word.top()<px(32.));
                    } else {
                        assert!((green.top()-word.top()).abs()<px(3.) && green.left()>word.left());
                    }
                    assert!(bounds("green-a map").top()>green.top());
                    if mode == "newline" || mode == "quote" {
                        weak.update(cx, |this,_| {
                            let Some(Tab::Note(note)) = this.tabs.get(this.selected) else { panic!() };
                            assert_eq!(note.marks.borrow().len(), if mode == "newline" { 1 } else { 2 });
                        }).unwrap();
                    }
                }
                _ => panic!("unknown review case"),
            }
            eprintln!("Decision check passed {mode}");
        }).detach();
    }
}
