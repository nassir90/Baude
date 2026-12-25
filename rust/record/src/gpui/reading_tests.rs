//! What Record's tabs, reloads and Meta do with the project of the chat being read: the window itself, in a process of
//! its own with folders of its own, against a scripted host.
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}},
    sync::{Arc, Mutex},
};

use client_core::side_panel::signal::glossary;
use gpui::{TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::*;
use frontend_gpui::palette::PaletteHost as _;

/// The folder a test's own process keeps everything in.
const SANDBOX: &str = "RECORD_TEST_SANDBOX";

/// Runs the test named again in a process of its own, everything it reads and writes in a new folder; there, that folder.
fn sandboxed(test: &str) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(SANDBOX) {
        return Some(dir.into());
    }
    // (a short path: a socket's is 104 bytes at most)
    let dir = tempfile::Builder::new().prefix("rec").tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut me = std::process::Command::new(std::env::current_exe().unwrap());
    me.args(["--exact", test, "--nocapture"]).env(SANDBOX, dir.path());
    for name in [
        "HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR",
        "BAUDE_RUNTIME_DIR", "CLAUDE_CONFIG_DIR", "RECORD_DATA", "BAUDE_LAUNCHERS", "BAUDE_BINS",
    ] {
        let folder = dir.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        me.env(name, folder);
    }
    me.envs([("BAUDE_SSH", "false"), ("BAUDE_GH", ""), ("BAUDE_UPDATE", "0"), ("BAUDE_KEEP_FILING", "0")]);
    me.env("KUBECONFIG", dir.path().join("none")).env("DOCKER_HOST", format!("unix://{}/none", dir.path().display()));
    me.env_remove("RECORD_ACT").env_remove("WAYLAND_DISPLAY");
    let ran = me.output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    assert!(ran.status.success() && said.contains("1 passed"), "{said}");
    None
}

/// A project of one name, and a chat had in it.
fn project(home: &Path, folder: &str, name: &str) -> String {
    let dir = home.join("projects").join(folder);
    std::fs::create_dir_all(dir.join(".baude")).unwrap();
    rusqlite::Connection::open(dir.join(".baude/signal.db")).unwrap().execute_batch(glossary::SCHEMA).unwrap();
    known(home, folder, 1, name);
    let chat = dir.join("sample.jsonl");
    let said = json!({"type": "user", "cwd": dir, "message": {"role": "user", "content": format!("Review the {folder} notes.")}});
    std::fs::write(&chat, format!("{said}\n")).unwrap();
    chat.canonicalize().unwrap().to_string_lossy().into_owned()
}

/// Another name saved in it: a file's.
fn known(home: &Path, folder: &str, id: i64, name: &str) {
    let dir = home.join("projects").join(folder);
    std::fs::write(dir.join(format!("{name}.md")), "Notes for Friday").unwrap();
    let db = rusqlite::Connection::open(dir.join(".baude/signal.db")).unwrap();
    db.execute_batch(&format!(
        "INSERT INTO entity (id,kind,canonical,status) VALUES ({id},'file','{name}.md','resolved');
         INSERT INTO alias (surface,entity_id) VALUES ('{name}',{id});
         INSERT INTO location (entity_id,role,path,line) VALUES ({id},'definition','{name}.md',1);"
    )).unwrap();
}

/// Record's window, as run() opens it.
fn open(cx: &mut TestAppContext) -> (Entity<Record>, &mut VisualTestContext) {
    cx.executor().allow_parking();
    let package = gpui_theme::load(None).unwrap();
    let dress = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_theme::apply_with_code_font(&package, ThemeMode::Light, None, cx).unwrap();
        frontend_gpui::scene::dress(&package, None, cx)
    });
    let mut record = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Record::new(Launch::default(), dress, &package, window, cx));
        record = Some(view.clone());
        Root::new(view, window, cx)
    });
    cx.simulate_resize(gpui::size(px(1100.), px(720.)));
    (record.unwrap(), cx)
}

/// Waits (10 s at most) till this is so, the window drawn as it goes.
fn till(cx: &mut VisualTestContext, record: &Entity<Record>, what: &str, so: impl Fn(&Record) -> bool) {
    for _ in 0..1000 {
        cx.run_until_parked();
        if record.read_with(cx, |r, _| so(r)) { return; }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("not in 10 s: {what}");
}

/// The project whose names are here, once they're in, and what the lists find of `both`.
fn reads(cx: &mut VisualTestContext, record: &Entity<Record>, folder: &str, both: [&str; 2]) -> Vec<String> {
    till(cx, record, folder, |r| !r.project.loading);
    record.read_with(cx, |r, _| {
        let at = r.project.folder.clone().unwrap_or_default();
        assert!(at.ends_with(&format!("/projects/{folder}")), "{at}, not {folder}");
        let found = r.palette_space().0;
        both.into_iter().filter(|name| found.iter().any(|i| i.surface == *name)).map(str::to_owned).collect()
    })
}

const WORDS: [&str; 2] = ["Lighthouse", "Sunflower"];

#[gpui::test]
fn tabs_and_reloads_read_the_chat_last_picked(cx: &mut TestAppContext) {
    let Some(_) = sandboxed("gpui::reading_tests::tabs_and_reloads_read_the_chat_last_picked") else { return };
    let home = client_core::folders::home();
    let (studio, garden) = (project(&home, "Studio", "Lighthouse"), project(&home, "Garden", "Sunflower"));
    let (record, cx) = open(cx);
    let act = |cx: &mut VisualTestContext, f: &mut dyn FnMut(&mut Record, &mut Window, &mut Context<Record>)| {
        cx.update(|window, cx| record.update(cx, |r, cx| f(r, window, cx)));
    };
    act(cx, &mut |r, w, cx| {
        let id = r.store.add("Planning");
        r.show(Some(&id), w, cx);
        r.open_chat(&studio, true, cx);
    });
    let stale = record.read_with(cx, |r, _| r.project.generation);
    // (another chat before the first one's names are in, then a note: the last chat's)
    act(cx, &mut |r, w, cx| {
        r.open_chat(&garden, true, cx);
        r.open_note("Plan", true, w, cx);
    });
    assert_eq!(reads(cx, &record, "Garden", WORDS), ["Sunflower"]);
    let (note, tabs) = record.read_with(cx, |r, _| (r.selected, r.tabs.len()));

    // A chat already open is its own tab picked again, and the note then reads that one.
    act(cx, &mut |r, _, cx| r.open_chat(&studio, true, cx));
    assert_eq!(record.read_with(cx, |r, _| r.tabs.len()), tabs);
    act(cx, &mut |r, _, cx| r.pick_tab(note, cx));
    // (what was asked for a chat left since comes back as this one's is awaited: nothing's taken of it)
    act(cx, &mut |r, _, cx| {
        assert!(r.project.loading);
        r.names_loaded(stale, Default::default(), cx);
    });
    assert_eq!(reads(cx, &record, "Studio", WORDS), ["Lighthouse"]);

    // The note closed: the chat beside it shown, and read from then on.
    act(cx, &mut |r, w, cx| {
        r.close_tab(note, cx);
        assert!(matches!(&r.tabs[r.selected], Tab::Chat(c) if c.chat.path == garden));
        r.open_note("Plan", true, w, cx);
    });
    assert_eq!(reads(cx, &record, "Garden", WORDS), ["Sunflower"]);

    // A name saved since: in the @ list as it's opened, without another chat being picked.
    known(&home, "Garden", 2, "Sunrise");
    let text = record.read_with(cx, |r, _| match &r.tabs[r.selected] {
        Tab::Note(n) => n.text.clone(),
        _ => panic!("the note isn't shown"),
    });
    for typed in ["@", "Sun"] {
        cx.update(|w, cx| text.update(cx, |t, cx| {
            let at = t.cursor();
            t.replace_range(at..at, typed, w, cx);
        }));
        cx.run_until_parked();
    }
    till(cx, &record, "the new name in the open list", |r| {
        r.at_list.as_ref().is_some_and(|l| ["Sunflower", "Sunrise"].iter().all(|n| l.shown.iter().any(|s| s.item.surface == *n)))
    });
    // (and it's by the line being written, never over it)
    let (list, line) = (cx.debug_bounds("at-pop").expect("drawn"), text.read_with(cx, |t, _| t.bounds_for_offset(0).unwrap()));
    assert!(list.top() >= line.bottom() || list.bottom() <= line.top(), "{list:?} over {line:?}");

    // A name picked whose file has gone meanwhile says so.
    let file = home.join("projects/Garden/Sunflower.md");
    std::fs::remove_file(file).unwrap();
    act(cx, &mut |r, w, cx| {
        let item = r.palette_space().0.into_iter().find(|i| i.surface == "Sunflower").unwrap();
        r.palette_open(&item, w, cx);
    });
    let toasts = cx.update(|w, cx| w.root::<Root>().unwrap().unwrap().read(cx).notification.clone());
    for _ in 0..1000 {
        cx.run_until_parked();
        let said = toasts.read_with(cx, |list, cx| list.notifications().iter().any(|n| {
            n.read(cx).message_text() == Some("The saved file for @Sunflower is no longer at that location.")
        }));
        if said { return; }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("a name whose file has gone gave no feedback");
}

/// This machine's host: what each chat's started with or told kept, one asking to be refused refused.
fn host(asks: Arc<Mutex<Vec<String>>>) {
    let path = Path::new(&std::env::var_os("BAUDE_RUNTIME_DIR").unwrap()).join("host.sock");
    let listener = UnixListener::bind(&path).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let serve = move |socket: UnixStream, asks: Arc<Mutex<Vec<String>>>| {
        let mut out = socket.try_clone().unwrap();
        for line in BufReader::new(socket).lines().map_while(Result::ok) {
            let Ok(asked) = serde_json::from_str::<Value>(&line) else { continue };
            let req = &asked["req"];
            let answer = match asked["op"].as_str() {
                Some("hello") => json!({"op": "hello", "req": req, "server": {"id": "11111111-1111-4111-8111-111111111111", "name": "Desk"}}),
                Some("subscribe") => json!({"op": "sessions", "req": req, "sessions": []}),
                Some("start") => {
                    let prompt = asked["prompt"].as_str().unwrap_or_default().to_owned();
                    let refused = prompt.contains("refuse this");
                    asks.lock().unwrap().push(prompt);
                    if refused { json!({"op": "error", "req": req, "error": "no room"}) }
                    else { json!({"op": "started", "req": req, "session": {"id": "22222222-2222-4222-8222-222222222222"}}) }
                }
                Some("input") => {
                    asks.lock().unwrap().push(asked["msg"]["message"]["content"].as_str().unwrap_or_default().to_owned());
                    json!({"op": "accepted", "req": req, "session": asked["session"]})
                }
                _ => continue,
            };
            if writeln!(out, "{answer}").is_err() { return; }
        }
    };
    std::thread::spawn(move || {
        for socket in listener.incoming().map_while(Result::ok) {
            let asks = asks.clone();
            std::thread::spawn(move || serve(socket, asks));
        }
    });
}

#[gpui::test]
fn a_question_sent_while_names_load_is_said_whatever_chat_is_picked(cx: &mut TestAppContext) {
    let Some(_) = sandboxed("gpui::reading_tests::a_question_sent_while_names_load_is_said_whatever_chat_is_picked") else { return };
    let home = client_core::folders::home();
    let (studio, garden) = (project(&home, "Studio", "Lighthouse"), project(&home, "Garden", "Sunflower"));
    let asks = Arc::new(Mutex::new(Vec::new()));
    host(asks.clone());
    let (record, cx) = open(cx);
    till(cx, &record, "the host reached", |r| r.own_host().is_some_and(|h| r.network.client(&h).is_some()));
    let planning = record.update(cx, |r, _| {
        let id = r.store.add("Planning");
        r.store.find_mut(&id).unwrap().pages.insert(HOME.into(), "The week's plan".into());
        id
    });
    let boxed = |cx: &mut VisualTestContext| record.read_with(cx, |r, cx| (r.meta.input.read(cx).value().to_string(), r.meta.passages.label()));
    let quote = Some("Ask about Lighthouse and Sunflower".to_owned());
    let nothing = (String::new(), None);

    for (question, refused) in [("Why refuse this?", true), ("Why then?", false), ("And after?", false)] {
        let before = asks.lock().unwrap().len();
        // (a passage of Studio's, sent as its names start loading; Garden and another notebook picked before they're in)
        cx.update(|w, cx| record.update(cx, |r, cx| {
            r.show(Some(&planning), w, cx);
            r.open_chat(&studio, true, cx);
            r.reload_project(cx);
            let Some(Tab::Chat(c)) = r.tabs.get(r.selected) else { panic!("the chat isn't shown") };
            r.meta.passages = client_core::record::meta::Passages::of_chat(&c.chat);
            r.meta.passages.pick(quote.as_ref().unwrap(), true);
            r.meta.input.update(cx, |i, cx| i.set_value(question, w, cx));
            assert!(r.project.loading);
            r.meta_send(w, cx);
            // It's taken from the box and shown as said, being answered, at once.
            assert!(r.meta.sending());
            let shown = r.meta.shown_going();
            assert!(shown.as_ref().is_some_and(|said| said.ends_with(question)), "{shown:?}");
            r.open_chat(&garden, true, cx);
            let other = r.store.add("Packing");
            r.show(Some(&other), w, cx);
        }));
        assert_eq!(boxed(cx), nothing);
        till(cx, &record, "answered", |r| !r.meta.sending());
        // It's sent once, with the names of the chat it quotes.
        let sent = asks.lock().unwrap()[before..].to_vec();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].contains(question) && sent[0].contains("[project names in it]\n- Lighthouse:"), "{}", sent[0]);
        assert!(!sent[0].contains("- Sunflower:"), "{}", sent[0]);
        // (and told of the notebook and chat it was sent beside, not those picked since)
        let told = sent[0].contains("name=\"Planning\"") && sent[0].contains("projects/Studio\n");
        // (a later one isn't told again: it's the same notebook)
        assert_eq!(told, question != "And after?", "{}", sent[0]);
        assert!(!sent[0].contains("Packing"), "{}", sent[0]);
        if refused {
            // (not taken: all of it back in the box, and not shown as said)
            assert_eq!(boxed(cx), (question.to_owned(), quote.clone()));
            assert_eq!(record.read_with(cx, |r, _| r.meta.first_said.clone()), None);
        } else {
            assert_eq!(boxed(cx), nothing, "{:?}", record.read_with(cx, |r, _| r.meta.why().map(str::to_owned)));
        }
        assert_eq!(reads(cx, &record, "Garden", WORDS), ["Sunflower"]);
    }
}
