//! A Bot's browser watched and driven from end to end, by the programs themselves: a host process, the Emission it
//! starts for the Bot, and Baude's Browser page's own code watching through the host. Asks for a built Emission
//! (BAUDE_TEST_EMISSION, its program), and does nothing without one: on Windows it's .github/workflows/windows-check.yml's.

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use baude_wire::types::{BotRef, Emission, EmissionOp, EmissionReply};
use client_core::{
    connection::{Client, Connection, Endpoint, Identity},
    emission::profiles,
    side_panel::browser::watch::{Frame, Said, Watch, Whose},
};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

mod common;
use common::host;

const BOT: &str = "1234567890abcdef1234567890abcdef";
/// The first page's colour, what it's clicked to, and the second's.
const GREEN: [u8; 3] = [0, 160, 80];
const RED: [u8; 3] = [200, 30, 30];
const BLUE: [u8; 3] = [30, 60, 200];

fn css([r, g, b]: [u8; 3]) -> String {
    format!("rgb({r},{g},{b})")
}

/// Two pages of one colour each, the first another colour once it's clicked: their address, and the paths asked for.
fn site() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let asks = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let asks = Arc::clone(&asks);
            std::thread::spawn(move || {
                let mut head = String::new();
                let mut lines = BufReader::new(stream.try_clone().unwrap());
                while lines.read_line(&mut head).is_ok_and(|n| n > 2) {}
                asks.lock().unwrap().extend(head.split_whitespace().nth(1).map(str::to_owned));
                let (title, colour) = if head.starts_with("GET /second") { ("Second", BLUE) } else { ("First", GREEN) };
                let page = format!(
                    "<!doctype html><title>{title}</title><style>html,body{{margin:0;height:100%}}\
                     h1{{margin:0;padding:24px;font:32px sans-serif;color:white}}</style>\
                     <body style=\"background:{}\" onclick=\"document.body.style.background='{}';\
                     document.querySelector('h1').append(', clicked')\"><h1>{title} page</h1>",
                    css(colour),
                    css(RED)
                );
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                    page.len()
                );
                let _ = stream.flush();
                let _ = stream.read(&mut [0]);
            });
        }
    });
    (address, asked)
}

/// A Bot's tool's call, as its host passes it on.
async fn tool(client: &Client, call: Value) -> BTreeMap<String, Value> {
    let ask = Emission {
        op: EmissionOp::Value,
        req: None,
        trace: None,
        bot: Some(BotRef { id: BOT.into(), name: Some(Some("Example".into())) }),
        default: None,
        call: Some(call.as_object().unwrap().clone().into_iter().collect()),
    };
    let reply = client.call_or_error::<Emission, EmissionReply>(&ask).await.unwrap();
    reply.unwrap_or_else(|e| panic!("{call}: {}", e.error)).result.unwrap()
}

/// The colour in the middle of a picture, and its size.
fn middle(jpeg: &[u8]) -> ([u8; 3], (u32, u32)) {
    let picture = image::load_from_memory(jpeg).unwrap().into_rgb8();
    let (w, h) = picture.dimensions();
    (picture.get_pixel(w / 2, h / 2).0, (w, h))
}

fn like(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 12)
}

/// A picture kept to be looked at, where BAUDE_TEST_PICTURES names a folder.
fn kept(what: &str, jpeg: &[u8]) {
    if let Some(folder) = std::env::var_os("BAUDE_TEST_PICTURES").map(PathBuf::from) {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{}.jpg", what.replace([' ', ',', '\''], "-"))), jpeg).unwrap();
    }
}

/// The first frame that's right, each acked as the Browser page does.
async fn frame(watch: &Watch, said: &mut UnboundedReceiver<((), Said)>, what: &str, right: impl Fn(&Frame) -> bool) -> Frame {
    let began = Instant::now();
    let end = began + Duration::from_secs(60);
    let mut last = String::from("no frame");
    loop {
        let left = end.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, said.recv()).await {
            Err(_) => panic!("{what}: not in a minute; last, {last}"),
            Ok(None) => panic!("{what}: the watch went"),
            Ok(Some((_, Said::Ended(why)))) => panic!("{what}: ended: {why:?}"),
            Ok(Some((_, Said::State(state)))) => println!("state: {:?} {:?}", state.view, state.now.flatten().map(|n| (n.title, n.url))),
            Ok(Some((_, Said::Frame(f)))) => {
                watch.ack(f.seq);
                last = format!("{}x{} of {:?}, {:?}", f.w, f.h, f.view, middle(&f.jpeg).0);
                if right(&f) {
                    println!("{what}: {last}, after {} ms", began.elapsed().as_millis());
                    kept(what, &f.jpeg);
                    return f;
                }
            }
        }
    }
}

/// A profile's Emission asked to go, and gone: the Bot's is a program of its own, that outlives its host.
fn gone(pid: &str) {
    let socket = profiles::profile_socket(pid).unwrap();
    baude_pipe::ask_line(&socket, b"{\"op\":\"quit\"}\n", Duration::from_secs(10)).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while baude_pipe::answers(&socket) {
        assert!(Instant::now() < end, "Emission didn't go when it was asked to");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Emission open on a profile, started again on it: the address goes to the one that's open, and the second's done.
/// (Its window's on the screen: on GitHub's machine only)
#[cfg(windows)]
fn a_second_launch_goes_to_the_first(home: &std::path::Path, emission: &std::path::Path, site: &str, asked: &Mutex<Vec<String>>) {
    let launch = |path: &str| {
        let mut command = common::at_home(emission, home);
        command.args(["--profile", "Example", "--no-theme"]).arg(format!("{site}{path}"));
        command
    };
    let opened = |path: &str| {
        let end = Instant::now() + Duration::from_secs(60);
        while !asked.lock().unwrap().iter().any(|p| p == path) {
            assert!(Instant::now() < end, "{path} wasn't opened in a minute");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    // (what it says goes beside what the Bot's says, as its host keeps that)
    let said = home.join("data/baude/emission/launched.log");
    let mut first = common::Running(launch("/one").stderr(std::fs::File::create(said).unwrap()).spawn().unwrap());
    opened("/one");
    let second = launch("/two").output().unwrap();
    println!("a second launch: {:?} {}", second.status, String::from_utf8_lossy(&second.stdout).trim());
    assert!(second.status.success() && String::from_utf8_lossy(&second.stdout).contains("Opened in the Emission that has"));
    opened("/two");
    assert!(first.0.try_wait().unwrap().is_none(), "the first's still there");
    // (Quit Baude's last step)
    client_core::restart::quit_emissions();
    let end = Instant::now() + Duration::from_secs(20);
    while first.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "Emission didn't go as Baude was quit");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// What each Emission said, by its log.
fn said_by_emission(home: &std::path::Path) -> Vec<(PathBuf, String)> {
    let logs = std::fs::read_dir(home.join("data/baude/emission")).into_iter().flatten().flatten().map(|entry| entry.path());
    logs.filter(|path| path.extension().is_some_and(|x| x == "log"))
        .map(|path| (path.clone(), std::fs::read_to_string(&path).unwrap_or_default()))
        .collect()
}

#[test]
fn a_bots_page_is_seen_through_its_host_and_driven() {
    let Some(emission) = std::env::var_os("BAUDE_TEST_EMISSION").map(PathBuf::from) else {
        return println!("skipped: BAUDE_TEST_EMISSION names no Emission");
    };
    assert!(emission.is_file(), "{}", emission.display());
    let folder = tempfile::tempdir().unwrap();
    // (as its host has it: how long a socket's path is says where it's put)
    #[cfg(unix)]
    let home = &folder.path().canonicalize().unwrap();
    #[cfg(windows)]
    let home = folder.path();
    // (the sockets' names are made from these, here as in the host and Emission)
    // SAFETY: the one test of this program, before it starts a thread.
    unsafe {
        std::env::set_var("BAUDE_RUNTIME_DIR", home.join("run"));
        std::env::set_var("XDG_DATA_HOME", home.join("data"));
    }
    let socket = home.join("run/host.sock");
    let _host = host(home, &socket, |host| {
        host.env("BAUDE_EMISSION_BIN", &emission);
    });
    let (site, _asked) = site();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        runtime.block_on(async {
            let endpoint = Endpoint::Unix(socket.clone());
            let connection = Connection::connect(&endpoint, &Identity::default()).await.unwrap();
            let client = &connection.client;

            // (its host starts Emission for it, out of sight)
            tool(client, json!({"op": "navigate", "url": site})).await;
            let shot = tool(client, json!({"op": "screenshot"})).await;
            let bytes = |shot: &BTreeMap<String, Value>| {
                use base64::Engine;
                base64::engine::general_purpose::STANDARD.decode(shot["image"].as_str().unwrap()).unwrap()
            };
            let (colour, size) = middle(&bytes(&shot));
            kept("the tool's screenshot", &bytes(&shot));
            println!("the tool's screenshot: {size:?} {colour:?}");
            assert!(like(colour, GREEN), "{colour:?}");

            let whose = Whose { id: BOT.into(), name: "Example".into(), default: false };
            let (out, mut said) = tokio::sync::mpsc::unbounded_channel();
            let mut watch = Watch::start(&tokio::runtime::Handle::current(), endpoint.clone(), whose, (640, 480), false, (), out);
            let first = frame(&watch, &mut said, "the first page", |f| like(middle(&f.jpeg).0, GREEN)).await;
            assert_eq!(middle(&first.jpeg).1, (first.w, first.h));
            assert!(first.w <= 640 && first.h <= 480);
            let own = first.view.unwrap();

            tool(client, json!({"op": "click", "x": 100, "y": 100})).await;
            frame(&watch, &mut said, "the first page, clicked", |f| like(middle(&f.jpeg).0, RED)).await;

            tool(client, json!({"op": "navigate", "url": format!("{site}/second")})).await;
            frame(&watch, &mut said, "the second page", |f| like(middle(&f.jpeg).0, BLUE)).await;

            // (two more tabs, and back to it: each opens its own page)
            let mut tabs = Vec::new();
            for _ in 0..2 {
                tabs.push(tool(client, json!({"op": "new_tab", "url": site})).await["tab"].clone());
            }
            frame(&watch, &mut said, "a third tab", |f| like(middle(&f.jpeg).0, GREEN)).await;
            for tab in tabs {
                tool(client, json!({"op": "close_tab", "tab": tab})).await;
            }
            frame(&watch, &mut said, "the second page again", |f| like(middle(&f.jpeg).0, BLUE)).await;

            // (shown larger: the frames asked for at that size)
            watch.resize((1000, 900));
            let larger = frame(&watch, &mut said, "the second page, larger", |f| f.w > 640 || f.h > 480).await;
            assert!(larger.w <= 1000 && larger.h <= 900);

            // (the page made the watcher's size, and the Bot's own again once it's let go of)
            tool(client, json!({"op": "resize", "width": 500, "height": 400, "from_pane": true})).await;
            let near = |view: Option<(u32, u32)>, (w, h): (u32, u32)| view.is_some_and(|v| v.0.abs_diff(w) <= 2 && v.1.abs_diff(h) <= 2);
            frame(&watch, &mut said, "the page at the watcher's size", |f| {
                near(f.view, (500, 400)) && like(middle(&f.jpeg).0, BLUE)
            })
            .await;
            tool(client, json!({"op": "resize", "restore": true, "from_pane": true})).await;
            frame(&watch, &mut said, "the page at its own size", |f| near(f.view, own) && like(middle(&f.jpeg).0, BLUE)).await;
        })
    }));
    drop(runtime);
    if ran.is_err() {
        said_by_emission(home).iter().for_each(|(path, log)| println!("{}:\n{log}", path.display()));
    }
    let left = std::panic::catch_unwind(|| gone(&profiles::bot_profile_id(BOT)));
    if let Err(why) = ran {
        std::panic::resume_unwind(why);
    }
    left.unwrap();
    #[cfg(windows)]
    a_second_launch_goes_to_the_first(home, &emission, &site, &_asked);
    // (a window answers what it's sent while a page is made in it)
    let logs = said_by_emission(home);
    assert!(!logs.is_empty());
    let mut refused = 0;
    for (path, log) in &logs {
        let times = log.lines().filter(|line| line.contains("already borrowed")).count();
        println!("{}: kept from what its window was sent {times} times", path.file_name().unwrap().display());
        if times > 0 {
            println!("{log}");
        }
        refused += times;
    }
    assert_eq!(refused, 0, "Emission's windows answer while a page is made");
}
