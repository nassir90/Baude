//! Somebody else changes the page that's being typed in. Keys go through the window as typed ones do. The host is a
//! notebook store of its own: it takes what's sent as another machine's Record would (Store::take_changes).
use super::passage_scene::frame;
use gpui::{EntityInputHandler as _, Focusable as _};
use super::*;
use std::collections::BTreeMap;

const PAGE: &str = "Plan";
const WAS: &str = "Bring a map.\n\nMeet at the station on Tuesday.\n\nThe ferry leaves at eight.";

struct Host {
    store: Store,
    id: String,
}

impl Host {
    fn new(id: &str) -> Self {
        let dir = std::path::PathBuf::from(std::env::var("RECORD_DATA").unwrap());
        assert!(dir.join(".typed-over-fixture").is_file());
        let mut store = Store::at(dir.join("host.json"));
        let made = store.add("Field notebook");
        let book = store.find_mut(&made).unwrap();
        book.id = id.into();
        book.pages.insert(PAGE.into(), WAS.into());
        Self { store, id: id.into() }
    }

    fn says(&self) -> &str {
        &self.store.find(&self.id).unwrap().pages[PAGE]
    }

    fn writes(&mut self, from: &str, to: &str) {
        let text = self.says().replacen(from, to, 1);
        assert_ne!(text, self.says());
        self.store.find_mut(&self.id).unwrap().pages.insert(PAGE.into(), text);
    }
}

impl Record {
    fn take_listing(&mut self, host: &Host) {
        let books = host.store.notebooks.iter().filter(|b| b.id == host.id).cloned().collect();
        let stamp = self.hosted.stamp();
        self.took_host(hosted::Listing { books, ..Default::default() }, stamp);
    }

    fn page_input(&self) -> Entity<InputState> {
        let Some(Tab::Note(n)) = self.tabs.get(self.selected) else { panic!("the page isn't open") };
        assert_eq!(n.page, PAGE);
        n.text.clone()
    }

    /// What's unsent, sent: whether the host took it. A Bot's docs refuse the same line changed twice.
    fn send_to(&mut self, host: &mut Host, refuse: bool) -> bool {
        // (the window's own saves go nowhere here)
        for out in self.hosted.outgoing() {
            if refuse {
                let why = say("hosts.page_conflict", &[("page", PAGE.into())]);
                let sent = out.now.as_ref().map(|(_, p)| p.clone());
                self.hosted.failure(&out.id, sent.as_ref(), &hosted::Failure::Refused(why, vec![PAGE.into()]));
                self.hosted.received(&out.id, out.now, false, &[]);
                return false;
            }
            assert!(host.store.take_changes(std::slice::from_ref(&out.change)));
            self.hosted.received(&out.id, out.now, true, &[]);
        }
        true
    }

    pub(super) fn typed_over_scene(&mut self, mode: String, window: &mut Window, cx: &mut Context<Self>) {
        self.reading = true;
        self.side = true;
        let id = if mode.starts_with("same") { "bot:trip" } else { "trip" };
        let mut host = Host::new(id);
        if mode != "here" {
            self.pick_host("Studio".into(), window, cx);
            self.take_listing(&host);
        } else {
            self.store.notebooks = host.store.notebooks.clone();
        }
        self.show(Some(id), window, cx);
        self.open_note(PAGE, true, window, cx);
        let input = self.page_input();
        cx.spawn_in(window, async move |weak, cx| {
            let keys = async |keys: &[&'static str], cx: &mut gpui::AsyncWindowContext| {
                for key in keys {
                    let mut stroke = gpui::Keystroke::parse(*key).ok().expect("a key");
                    if key.chars().count() == 1 { stroke.key_char = Some((*key).into()); }
                    cx.update(|w, c| w.dispatch_keystroke(stroke, c)).unwrap();
                    frame(cx).await;
                }
            };
            let caret_after = |words: &str, cx: &mut gpui::AsyncWindowContext| {
                cx.update(|w, c| input.update(c, |i, c| {
                    let at = i.value().find(words).unwrap() + words.len();
                    i.focus(w, c);
                    i.set_cursor(at, w, c);
                })).unwrap();
            };
            for _ in 0..5 { frame(cx).await; }
            caret_after("on Tuesday", cx);
            frame(cx).await;
            keys(&["!"], cx).await;
            if mode != "here" {
                weak.update(cx, |this, _| { this.send_to(&mut host, false); }).unwrap();
                assert!(host.says().contains("Tuesday!."), "typing isn't reaching the page: {}", host.says());
            }

            if mode == "composing" {
                input.update_in(cx, |i, w, c| i.replace_and_mark_text_in_range(None, "?", None, w, c)).unwrap();
            }

            // Somebody else writes in the page.
            if mode.starts_with("same") {
                host.writes("Tuesday!.", "Wednesday.");
                host.writes("a map", "a map and a torch");
                keys(&["?"], cx).await;
                weak.update(cx, |this, _| assert!(!this.send_to(&mut host, true))).unwrap();
                weak.update(cx, |this, cx| { this.take_listing(&host); cx.notify(); }).unwrap();
            } else {
                host.writes("a map", "a map and a torch");
                host.writes("eight", "nine");
                weak.update_in(cx, |this, window, cx| {
                    if mode == "here" {
                        let (taken, _wait) = tokio::sync::oneshot::channel();
                        let change = hosted::pages_change(id.into(),
                            BTreeMap::from([(PAGE.to_owned(), Some(host.says().to_owned()))]),
                            BTreeMap::from([(PAGE.to_owned(), WAS.to_owned())]));
                        this.asked(client_core::record::listen::Request::Notes { changes: vec![change], taken }, window, cx);
                    } else {
                        this.take_listing(&host);
                    }
                    cx.notify();
                }).unwrap();
            }
            // (at-once: a key before the window's drawn again)
            if mode != "at-once" { for _ in 0..3 { frame(cx).await; } }
            if mode == "same" {
                eprintln!("Typed over: shown");
                return;
            }
            if mode == "same-accept" || mode == "same-reject" {
                caret_after("Tuesday!?", cx);
                for _ in 0..3 { frame(cx).await; }
                keys(&[if mode == "same-accept" { "tab" } else { "escape" }], cx).await;
            } else if mode == "composing" {
                input.update_in(cx, |i, w, c| {
                    assert!(i.is_composing() && !i.value().contains("torch"), "written over what's being composed");
                    i.unmark_text(w, c);
                }).unwrap();
            } else {
                keys(&["?"], cx).await;
            }
            for _ in 0..3 { frame(cx).await; }
            let shown = input.read_with(cx, |i, _| i.value().to_string());
            let said = if mode == "here" {
                weak.update(cx, |this, _| this.store.find(id).unwrap().pages[PAGE].clone()).unwrap()
            } else {
                weak.update(cx, |this, cx| {
                    this.send_to(&mut host, false);
                    this.take_listing(&host);
                    cx.notify();
                }).unwrap();
                host.says().to_owned()
            };
            eprintln!("Typed over: the page's box {shown:?}");
            eprintln!("Typed over: its host has   {said:?}");
            let line = match mode.as_str() { "same-accept" => "Wednesday.", _ => "Tuesday!?." };
            assert!(said.contains(line), "what was typed is lost");
            assert!(said.contains("a map and a torch"), "somebody else's change is lost");
            assert!(mode.starts_with("same") || said.contains("nine"), "somebody else's change is lost");
            for _ in 0..3 { frame(cx).await; }
            cx.update(|w, c| {
                let i = input.read(c);
                assert_eq!(i.value().as_ref(), said, "the page shows another text than its host's");
                assert!(i.focus_handle(c).is_focused(w), "the page lost the focus");
                if !mode.starts_with("same") {
                    assert_eq!(i.cursor(), said.find("Tuesday!?").unwrap() + 9, "the caret moved");
                }
            }).unwrap();
            if !mode.starts_with("same") && mode != "composing" {
                let undo = if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" };
                keys(&[undo], cx).await;
                let undone = input.read_with(cx, |i, _| i.value().to_string());
                eprintln!("Typed over: undone         {undone:?}");
                assert!(!undone.contains('?') && undone.contains("torch") && undone.contains("nine"), "undo took back another's change");
            }
            eprintln!("Typed over check passed");
        }).detach();
    }
}
