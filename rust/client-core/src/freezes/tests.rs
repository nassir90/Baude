use super::*;

#[test]
fn a_functions_name_is_its_own_alone() {
    for (name, said) in [
        ("<frontend_gpui::shell::Shell>::refresh", "frontend_gpui::shell::Shell::refresh"),
        ("<a::B as c::D<e::F>>::f::<g::H, i>::{closure#0}", "a::B::f"),
        ("<a::B<c> as core::ops::Fn(u8) -> u8>::f", "a::B::f"),
        ("client_core::network::read::<fn() -> u8, x>::inner", "client_core::network::read::inner"),
        ("a::b::{{closure}}::c", "a::b::c"),
        ("_ZN11client_core7network3one17h0123456789abcdefE", "client_core::network::one"),
        ("__psynch_mutexwait", "__psynch_mutexwait"),
    ] {
        assert_eq!(plain(name), said);
    }
    assert!(ours("client_core::a") && ours("baude_wire::b") && !ours("gpui::app::App::run") && !ours("read"));
}

fn one(seconds: f64, ended: bool) -> Freeze {
    let place = Place { share: 1., functions: vec!["read".into(), "client_core::a::b".into()] };
    Freeze { at: 1., seconds, worked: 0.5, waited: 0.25, ended, build: None, places: vec![place] }
}

#[test]
fn theyre_kept_the_newest_first_and_no_more_than_so_many() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("baude/baude-freezes.jsonl");
    assert!(read(&path).is_empty());
    keep(&path, &one(1., false)).unwrap();
    assert!(read(&path).is_empty(), "it's going on");
    keep(&path, &one(1.5, true)).unwrap();
    assert!(read(&path) == [one(1.5, true)] && !going_on(&path).exists());
    // (the app went while it was frozen: kept as it next starts, once)
    keep(&path, &one(4., false)).unwrap();
    keep_last(&path, |_| true).unwrap();
    assert_eq!(read(&path).len(), 1, "another of it, open still");
    keep_last(&path, |_| false).unwrap();
    keep_last(&path, |_| false).unwrap();
    assert_eq!(read(&path), [one(4., false), one(1.5, true)]);
    assert_eq!(read(&path)[0].places[0].function(), Some("client_core::a::b"));
    // (a line cut short takes none of the next with it)
    std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"{\"at\": 1").unwrap();
    keep(&path, &one(2., true)).unwrap();
    assert_eq!(read(&path)[0], one(2., true));
    let line = serde_json::to_string(&one(0., true)).unwrap().len() as u64 + 2;
    for n in 0..2 * MOST / line {
        keep(&path, &one(n as f64, true)).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() <= MOST);
    }
    let kept = read(&path);
    assert_eq!(kept[0].seconds, (2 * MOST / line - 1) as f64);
    assert!(kept.len() as u64 > MOST / line / 3);
}

/// How long one was is as the window's thread said it, however late that's noticed.
#[test]
fn how_long_it_was_is_its_own_word() {
    let beats = Beats::new();
    beats.beat(false);
    let began = beats.last.load(SeqCst);
    std::thread::sleep(Duration::from_millis(5));
    beats.beat(false);
    assert_eq!(beats.done(began), None, "nothing long");
    let began = beats.last.load(SeqCst);
    std::thread::sleep(LONG);
    beats.beat(true);
    let till = beats.last.load(SeqCst) & !1;
    std::thread::sleep(Duration::from_millis(20));
    beats.beat(false);
    assert_eq!(beats.done(began), Some(till));
}

#[cfg(target_os = "macos")]
mod a_thread {
    use super::*;

    #[inline(never)]
    fn works_and_works(till: Instant) -> u64 {
        let mut n = 0u64;
        while Instant::now() < till {
            n = std::hint::black_box(n.wrapping_mul(31).wrapping_add(7));
        }
        n
    }

    #[inline(never)]
    fn waits_and_waits(long: Duration) {
        std::thread::sleep(long);
        std::hint::black_box(());
    }

    /// What's told of a thread that does this, its beats its own.
    fn told_of(does: impl FnOnce(&Beats) + Send) -> Vec<Freeze> {
        let (beats, stop) = (Beats::new(), AtomicBool::new(false));
        let (say, hear) = std::sync::mpsc::channel();
        let mut all = Vec::new();
        std::thread::scope(|s| {
            let (beats, stop) = (&beats, &stop);
            let (go, went) = std::sync::mpsc::channel::<()>();
            s.spawn(move || {
                say.send(mac::Window::this()).unwrap();
                went.recv().unwrap();
                does(beats);
                stop.store(true, SeqCst);
                beats.beat(false);
            });
            let thread = hear.recv().unwrap();
            let all = &mut all;
            s.spawn(move || {
                mac::hurried();
                beats.looks.set(std::thread::current()).unwrap();
                go.send(()).unwrap();
                watch(beats, &thread, stop, |f| all.push(f));
            });
        });
        all
    }

    fn in_it<'a>(f: &'a Freeze, name: &str) -> Option<&'a Place> {
        f.places.iter().find(|p| p.functions.iter().any(|x| x.ends_with(name)))
    }

    #[test]
    fn a_window_that_stands_still_is_told_with_how_long_and_what_it_was_doing() {
        let all = told_of(|beats| {
            // (busy, one short thing after another; at rest for long: neither's a freeze)
            for _ in 0..20 {
                beats.beat(false);
                std::thread::sleep(Duration::from_millis(20));
            }
            beats.beat(true);
            std::thread::sleep(LONG * 2);
            beats.beat(false);
            works_and_works(Instant::now() + Duration::from_millis(1000));
            beats.beat(true);
            std::thread::sleep(Duration::from_millis(50));
            beats.beat(false);
            waits_and_waits(Duration::from_millis(3000));
            beats.beat(false);
        });
        // (a busy machine can hold up what's short too: what's looked for is among what's told)
        let worked = all.iter().find(|f| f.ended && in_it(f, "works_and_works").is_some()).unwrap_or_else(|| panic!("{all:#?}"));
        assert!(worked.seconds >= 1., "{worked:#?}");
        assert!(worked.waited < 0.5, "{worked:#?}");
        let place = in_it(worked, "works_and_works").unwrap();
        assert!(place.function().unwrap().starts_with("client_core::freezes::tests::a_thread::"), "{place:#?}");
        let waited: Vec<_> = all.iter().filter(|f| in_it(f, "waits_and_waits").is_some()).collect();
        // (one that lasts is told while it does, then as it ends)
        assert!(waited.iter().any(|f| !f.ended && f.seconds >= 1.), "{all:#?}");
        let waited = waited.iter().find(|f| f.ended).unwrap_or_else(|| panic!("{all:#?}"));
        assert!(waited.seconds >= 3. && waited.waited > 0.5 && waited.worked < 0.5, "{waited:#?}");
    }

    /// What it costs the window's thread while nothing's wrong (run alone, optimised, for its numbers).
    #[test]
    fn a_beat_costs_next_to_nothing() {
        let beats = Beats::new();
        let begun = Instant::now();
        for n in 0..1_000_000 {
            beats.beat(n % 2 == 0);
        }
        let each = begun.elapsed() / 1_000_000;
        println!("a beat: {each:?}");
        assert!(each < Duration::from_micros(5), "{each:?}");
    }
}
