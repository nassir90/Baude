use super::*;
use gpui::VisualContext;
use std::io::{BufRead, BufReader, Write};

thread_local! {
    pub(super) static CLOSE_AFTER_PROBE: std::cell::Cell<Option<AnyWindowHandle>> = const { std::cell::Cell::new(None) };
}

// GPUI's empty test windows do not have a native Root. The profile listener,
// takeover, window-close callback and control task still run, without WebKit.
#[gpui::test]
fn takeover_and_interrupted_commands(cx: &mut gpui::TestAppContext) {
    // Use a child process so no other test sees these paths or this app shutdown.
    if std::env::var_os("BAUDE_TEST_TAKEOVER").is_none() {
        let temp = tempfile::tempdir().unwrap();
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        for name in [
            "HOME",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
            "XDG_RUNTIME_DIR",
            "BAUDE_RUNTIME_DIR",
        ] {
            cmd.env(name, temp.path());
        }
        cmd.env("BAUDE_TEST_TAKEOVER", "1")
            .args(["takeover_and_interrupted_commands", "--nocapture"]);
        for mode in ["close", "quit", "hidden", "idle", "moved", "cancel", "personal"] {
            assert!(
                cmd.env("BAUDE_TEST_END", mode).status().unwrap().success(),
                "{mode}"
            );
        }
        return;
    }
    // Real socket replies wake the GPUI executor from Tokio.
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let first = cx.add_empty_window().window_handle();
    let other = cx.add_empty_window().window_handle();
    let last = cx.add_empty_window().window_handle();
    cx.update(|app| {
        start(first, |_| true, app);
        start(other, |_| false, app);
        start(last, |_| true, app);
    });
    let bot = "1234567890abcdef1234567890abcdef";
    let pid = bot_profile(bot, None);
    let path = profile_socket(&pid).unwrap();
    let server = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let standalone = std::thread::spawn(move || {
        for op in ["info", "quit"] {
            let (mut client, _) = server.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&client).read_line(&mut line).unwrap();
            let req: client_core::emission::protocol::RequestHead =
                serde_json::from_str(&line).unwrap();
            assert_eq!(req.op, op);
            let answer = if op == "info" {
                r#"{"agent":true,"hosted":false,"profile":"Test","pid":0,"tabs":1,"idle_s":60}"#
            } else {
                r#"{"ok":true}"#
            };
            writeln!(client, "{answer}").unwrap();
        }
    });
    CLOSE_AFTER_PROBE.set(Some(first));
    cx.spawn(move |mut app| async move { host(bot, None, &mut app).await.unwrap() })
        .detach();
    cx.run_until_parked();
    let hosted = here(bot, None).unwrap();
    assert_eq!(hosted.window, last.window_id());
    standalone.join().unwrap();
    let mode = std::env::var("BAUDE_TEST_END").unwrap();
    let mut socket = path;
    let active = cx.update(|app| {
        if mode != "personal" {
            return hosted.view.read(app).model.clone();
        }
        let pid = "personal-test";
        socket = profile_socket(pid).unwrap();
        let m = super::super::Model::new("Test".into(), pid.into(), false, true, app);
        let control = super::super::Control::new(m.clone());
        super::super::listen(&m, &control, pid, app);
        m
    });
    let mut client = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let request = if mode == "personal" {
        r#"{"op":"click","from_pane":true,"x":10,"y":10}"#
    } else {
        r#"{"op":"wait","seconds":15}"#
    };
    writeln!(client, "{request}").unwrap();
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
        if active.command.borrow().is_some() {
            break;
        }
    }
    assert!(active.command.borrow().is_some());
    let expected = match mode.as_str() {
        "personal" => {
            active.leave(None);
            "hosted browser closed"
        }
        "quit" => {
            cx.quit();
            "Baude quit"
        }
        "close" => {
            cx.update(|app| {
                last.update(app, |_, window, _| window.remove_window())
                    .unwrap()
            });
            cx.run_until_parked();
            "hosting window closed"
        }
        other => {
            let expected = cx.update(|app| {
                let view = hosted.view.read(app);
                let model = &view.model;
                match other {
                    "hidden" => {
                        view.out_of_sight();
                        let now = Instant::now();
                        let mut unseen = None;
                        assert!(!model.release_hidden(&mut unseen, now));
                        assert!(
                            model.release_hidden(&mut unseen, now + Duration::from_millis(2100))
                        );
                        assert!(here(bot, None).is_none());
                        "hidden browser"
                    }
                    "idle" => {
                        view.let_go(false);
                        "idle browser"
                    }
                    "moved" => {
                        model.leave(Some("moved"));
                        "Emission instance"
                    }
                    "cancel" => {
                        model.listener.take();
                        "command was interrupted"
                    }
                    _ => unreachable!(),
                }
            });
            cx.run_until_parked();
            expected
        }
    };
    let mut answer = String::new();
    BufReader::new(client).read_line(&mut answer).unwrap();
    eprintln!("Interrupted command: {answer}");
    assert!(answer.contains(expected));
    assert_eq!(answer.contains("Check the page before repeating it"), mode == "personal");
}
