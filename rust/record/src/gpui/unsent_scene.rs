//! The app started with changes its host hasn't taken (tests/unsent.sh writes them), and a notebook deleted here that
//! its host keeps: what's said, and what each row's marked with.
use super::passage_scene::frame;
use super::*;

const TRIPS: &str = "Old trips";

impl Record {
    fn unsent_listing(&mut self) {
        let books = [("a", "Field notebook"), ("b", "Recipes"), ("c", TRIPS)].map(|(id, name)| {
            let mut book = Notebook::new(name);
            (book.id, book.fresh) = (id.into(), false);
            book.pages = [("Home", "Bring a map."), ("Plan", "Meet on Wednesday.")].map(|(p, t)| (p.into(), t.into())).into();
            book
        });
        let stamp = self.hosted.stamp();
        self.took_host(hosted::Listing { books: books.into(), ..Default::default() }, stamp);
    }

    /// waiting, marked: what's said as it starts. deleted: Old trips deleted here, which its host won't.
    /// look:MODE: the same with nothing checked, for a picture of an older build.
    pub(super) fn unsent_scene(&mut self, mode: String, window: &mut Window, cx: &mut Context<Self>) {
        assert!(std::path::PathBuf::from(std::env::var("RECORD_DATA").unwrap()).join(".unsent-fixture").is_file());
        self.side = true;
        cx.spawn_in(window, async move |weak, cx| {
            let said = |cx: &mut gpui::AsyncWindowContext| {
                cx.update(|window, cx| {
                    let list = window.root::<Root>().unwrap().unwrap().read(cx).notification.clone();
                    let said = list.read(cx).notifications();
                    said.iter().filter_map(|n| n.read(cx).message_text().map(str::to_owned)).collect::<Vec<_>>()
                }).unwrap()
            };
            let at_first = said(cx);
            let (look, mode) = mode.strip_prefix("look:").map_or((false, mode.as_str()), |mode| (true, mode));
            weak.update(cx, |this, cx| {
                this.unsent_listing();
                if mode == "deleted" {
                    this.hosted.delete("c");
                    let out = this.hosted.outgoing().into_iter().find(|o| o.id == "c").unwrap();
                    assert!(out.change.drop.is_some());
                    let why = hosted::Failure::Refused(say("hosts.notebook_missing", &[]), vec![]);
                    this.wrote_tx.send(hosted::Progress::Finished(("Studio".into(), "c".into(), None, Err(why), vec![]))).unwrap();
                    this.writes_back(cx);
                    this.unsent_listing();
                }
                cx.notify();
            }).unwrap();
            for _ in 0..4 { frame(cx).await; }
            let now = said(cx);
            eprintln!("Unsent: said at first {at_first:?}, now {now:?}");
            if !look {
                let waiting = say("hosts.pending_notes", &[("host", "Studio".into())]);
                assert_eq!(at_first, if mode == "waiting" { vec![waiting] } else { vec![] });
                weak.update(cx, |this, _| {
                    let marks = ["a", "b", "c"].map(|id| this.hosted.mark(id, "It", "Studio", &[]));
                    eprintln!("Unsent: marks {marks:?}");
                    assert!(marks[0].is_some() && marks[1].is_none());
                    let kept = "Studio didn’t delete Old trips.".to_owned();
                    assert_eq!(marks[2], (mode == "deleted").then_some(kept.clone()));
                    assert_eq!(now.contains(&kept), mode == "deleted");
                    assert!(this.hosted.has("c"));
                }).unwrap();
                eprintln!("Unsent check passed");
            }
            // (said again for the picture, taken at the sixth second: by then it's gone)
            cx.background_executor().timer(std::time::Duration::from_millis(3500)).await;
            let _ = cx.update(|window, cx| now.into_iter().for_each(|text| window.push_notification(toast_of(text), cx)));
        }).detach();
    }
}
