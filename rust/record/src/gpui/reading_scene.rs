use super::*;
use frontend_gpui::palette::PaletteHost;

impl Record {
    pub(super) fn reading_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join("projects");
        assert!(dir.join(".reading-fixture").is_file());
        let id = self.store.add("Planning");
        self.show(Some(&id), window, cx);
        for folder in ["Studio", "Garden"] {
            self.open_chat(
                dir.join(folder).join("sample.jsonl").to_str().unwrap(),
                true,
                cx,
            );
        }
        let garden = self.selected;
        let old = self.project.generation;
        self.open_note("Plan", true, window, cx);
        let note = self.selected;
        assert!(note > garden);
        cx.spawn_in(window, async move |me, cx| {
            for (step, word, other) in [
                (0, "Sunflower", "Lighthouse"),
                (1, "Lighthouse", "Sunflower"),
                (2, "Sunflower", "Lighthouse"),
            ] {
                for _ in 0..100 {
                    if me.update(cx, |this, _| !this.project.loading).unwrap() {
                        break;
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(10))
                        .await;
                }
                me.update_in(cx, |this, window, cx| {
                    assert!(!this.project.loading);
                    assert!(matches!(this.tabs[this.selected], Tab::Note(_)));
                    if step == 1 {
                        this.names_loaded(old, Loaded::default(), cx);
                        assert!(!this.project.names.is_empty());
                    }
                    let folder = if step == 1 { "Studio" } else { "Garden" };
                    assert_eq!(
                        this.project.folder.as_ref().unwrap().as_str(),
                        dir.join(folder).canonicalize().unwrap().to_string_lossy()
                    );
                    let items = this.palette_space().0;
                    assert!(items.iter().any(|i| i.surface == word));
                    assert!(!items.iter().any(|i| i.surface == other));
                    frontend_gpui::ref_list::follow(this, "@", 1, Some(""), None);
                    let typed = format!("@{word}");
                    frontend_gpui::ref_list::follow(this, &typed, typed.len(), Some("@"), None);
                    assert!(
                        this.at_list
                            .as_ref()
                            .unwrap()
                            .shown
                            .iter()
                            .any(|r| r.item.surface == word)
                    );
                    match step {
                        0 => {
                            this.open_chat(
                                dir.join("Studio/sample.jsonl").to_str().unwrap(),
                                true,
                                cx,
                            );
                            this.pick_tab(note, cx);
                        }
                        1 => {
                            this.close_tab(note, cx);
                            assert_eq!(this.selected, garden);
                            this.open_note("Plan", true, window, cx);
                        }
                        _ => {
                            // Model names saved after an empty initial load. Use the actual note input
                            // to test that the asynchronous reply updates the already-open list.
                            this.project.names.clear();
                            this.at_list = None;
                            this.at_last = None;
                            let Tab::Note(n) = &this.tabs[this.selected] else {
                                panic!()
                            };
                            let input = n.text.clone();
                            input.update(cx, |t, cx| t.set_value("", window, cx));
                            this.at_follow(&input, "Plan", cx);
                            for part in ["@", "Sun"] {
                                input.update(cx, |t, cx| {
                                    let at = t.cursor();
                                    t.replace_range(at..at, part.to_owned(), window, cx);
                                });
                                this.at_follow(&input, "Plan", cx);
                            }
                            assert!(this.project.loading);
                        }
                    }
                })
                .unwrap();
            }
            for _ in 0..100 {
                if me
                    .update(cx, |this, _| {
                        !this.project.loading
                            && this.at_list.as_ref().is_some_and(|l| {
                                l.shown.iter().any(|r| r.item.surface == "Sunflower")
                            })
                    })
                    .unwrap()
                {
                    // A cached result outlives its file. Dispatch the real palette
                    // choice and require feedback even with the reader off.
                    let file = dir.join("Garden/Sunflower.md");
                    std::fs::rename(&file, file.with_extension("moved")).unwrap();
                    let list = me.update_in(cx, |this, window, cx| {
                        let list = window.root::<Root>().unwrap().unwrap().read(cx).notification.clone();
                        list.update(cx, |list, cx| list.clear(window, cx));
                        frontend_gpui::signal_ui::enter(cx.entity_id());
                        frontend_gpui::signal_ui::set_signal(this, Some(false), Some(false), false, cx);
                        let item = this.palette_space().0.into_iter().find(|i| i.surface == "Sunflower").unwrap();
                        this.palette_open(&item, window, cx);
                        list
                    }).unwrap();
                    for _ in 0..200 {
                        if cx.update(|_, cx| list.read(cx).notifications().iter().any(|n| {
                            n.read(cx).message_text() == Some("The saved file for @Sunflower is no longer at that location.")
                        })).unwrap() {
                            eprintln!("Reading check passed");
                            return;
                        }
                        cx.background_executor().timer(std::time::Duration::from_millis(10)).await;
                        cx.update(|w, c| w.draw(c).clear(c)).unwrap();
                    }
                    panic!("A stale palette pick gave no feedback");
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(10))
                    .await;
                cx.update(|w, c| w.draw(c).clear(c)).unwrap();
            }
            panic!("The open @ list did not pick up Sunflower");
        })
        .detach();
    }
}

impl Record {
    pub(super) fn late_host_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = std::path::PathBuf::from(std::env::var("RECORD_DATA").unwrap());
        assert!(dir.join(".late-host-fixture").is_file());
        let listing = |picture: bool| hosted::Listing {
            books: vec![Notebook::new("Original")],
            rows: hosted::tree(&[], &[hosted::BotSession {
                id: "forecast".into(), name: "Forecast".into(), parent: None, picture: Some("1".into()),
            }]),
            pictures: if picture {
                vec![("forecast".into(), "1".into(), include_bytes!("../../../packaging/icons/baude-512@2x.png").to_vec())]
            } else {
                vec![]
            },
        };
        self.reading = true;
        self.pick_host("Studio".into(), window, cx);
        let stamp = self.hosted.stamp();
        self.took_host(listing(true), stamp);
        let (old, had) = self.drawer.request();
        assert_eq!(had.len(), 1);
        self.pick_host("Garden".into(), window, cx);
        self.pick_host("Studio".into(), window, cx);
        self.host_listed("Studio", old, stamp, Ok(listing(false)), cx);
        assert!(!self.read_once && self.drawer.rows.is_empty() && self.drawer.faces.is_empty());
        let (fresh, had) = self.drawer.request();
        assert!(had.is_empty());
        self.host_listed("Studio", fresh, self.hosted.stamp(), Ok(listing(true)), cx);
        assert!(self.read_once && self.drawer.rows.len() == 1 && self.drawer.faces.len() == 1);
        eprintln!("Late host check passed");
    }
}
