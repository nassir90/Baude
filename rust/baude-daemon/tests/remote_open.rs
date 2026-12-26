//! Opening a chat that's on another host, as the desktop app does it (client_core's own network, mirror and history),
//! over real host processes shaped like two Macs that reach each other only through a third machine: the app's host, one
//! in the middle, and the chat's, with a slow way each side of the middle, a list of a thousand chats, and agents at
//! work in a few of them. (The whole table: --ignored how_long; the other test holds it to a bound.)
#![cfg(unix)]

mod lab;

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use client_core::{
    wire::types::{Subagents, SubagentsOp, SubagentsReply},
    chat::ChatOpenError,
    connection::Client,
    history::{ChatBlock, ChatHistory},
    network::{Network, NetworkOptions},
    side_panel::work::{self, AgentPage, Usage},
    state::HostItem,
};
use lab::{Lab, Way};
use serde_json::{Value, json};

/// The longest an opening's waited for.
const LONGEST: Duration = Duration::from_secs(100);

async fn open(network: Network, client: Client, chat: HostItem, lifetime: Weak<()>) -> Result<(), ChatOpenError> {
    client_core::opening::open(&network, &client, &chat, &lifetime, &Default::default(), true).await
}

/// One at a time: each has the machine's name, homes and time to itself.
static ALONE: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Chats on the far host.
const CHATS: usize = 1000;
/// Of them, those an agent's at work in.
const BUSY: usize = 3;

fn chat_id(n: usize) -> String {
    format!("{n:08x}-0000-4000-8000-000000000000")
}

fn words(n: usize, seed: usize) -> String {
    const WORDS: [&str; 12] =
        ["build", "the", "parser", "failed", "because", "its", "input", "was", "cut", "short", "again", "today"];
    (0..n).map(|i| WORDS[(i * 7 + seed * 5 + i / 3) % 12]).collect::<Vec<_>>().join(" ")
}

fn line(n: usize, kind: &str, content: Value) -> String {
    let role = if kind == "assistant" { "assistant" } else { "user" };
    let row = json!({"type": kind, "uuid": format!("{n:08x}-1111-4111-8111-111111111111"), "sessionId": "s",
        "timestamp": "2026-01-01T10:00:00.000Z", "cwd": "/w", "message": {"id": format!("m{n}"), "role": role, "content": content}});
    format!("{row}\n")
}

/// Turn n of an agent's chat: it says something, runs a tool, and is given what it printed (every tenth, a picture).
fn turn(n: usize) -> String {
    let tool = format!("t{n}");
    let result = match n % 10 {
        9 => json!([{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORw0KGgoA".repeat(25_000)}}]),
        4 => json!(words(9_000, n)),
        _ => json!(words(500, n)),
    };
    line(n * 3, "assistant", json!([{"type": "text", "text": format!("Step {n}. {}", words(60, n))}]))
        + &line(n * 3 + 1, "assistant", json!([{"type": "tool_use", "id": tool, "name": "Bash", "input": {"command": "make"}}]))
        + &line(n * 3 + 2, "user", json!([{"type": "tool_result", "tool_use_id": tool, "content": result}]))
}

/// A long chat, about 30 MB: thousands of messages, large outputs, pictures; at its end a few plain turns.
fn long_chat() -> String {
    let mut all = line(1_000_000, "user", json!("Make the parser faster"));
    for n in 0..750 {
        all += &turn(n);
    }
    for n in 0..3 {
        all += &line(900_000 + n, "assistant", json!([{"type": "text", "text": format!("Done, part {n}. {}", words(80, n))}]));
    }
    all
}

/// What an agent says and does in a while: a few hundred KB.
fn went_on() -> String {
    (0..60).map(|n| turn(2_000_000 + n)).collect::<String>()
        + &line(7, "assistant", json!([{"type": "text", "text": "Finished later"}]))
}

/// A picture an agent read, this many bytes of it.
fn picture(n: usize, bytes: usize) -> String {
    let source = json!({"type": "base64", "media_type": "image/png", "data": "iVBORw0KGgoA".repeat(bytes / 12)});
    line(7_000_000 + n, "user", json!([{"type": "tool_result", "tool_use_id": "seen", "content": [{"type": "image", "source": source}]}]))
}

fn append(set: &Set, chat: &HostItem, rows: &str) {
    fs::OpenOptions::new().append(true).open(set.transcript("far", &chat.id)).unwrap().write_all(rows.as_bytes()).unwrap();
}

/// The far host's chats written: a thousand kept, the first ones long.
fn furnish(home: &Path, chats: usize, long: usize) {
    let (sessions, project) = (home.join("state/sessions"), home.join(".claude/projects/-w"));
    fs::create_dir_all(&sessions).unwrap();
    fs::create_dir_all(&project).unwrap();
    let whole = home.join("long.jsonl");
    fs::write(&whole, long_chat()).unwrap();
    for n in 0..chats {
        let id = chat_id(n);
        let transcript = project.join(format!("{id}.jsonl"));
        if n < long {
            // (cloned by the file system where it can: no room taken)
            fs::copy(&whole, &transcript).unwrap();
        } else {
            fs::write(&transcript, line(n, "user", json!(words(20, n)))).unwrap();
        }
        let tokens = |k: usize| json!({"name": words(2, k), "tokens": 1000 + k, "color": "promptBorder"});
        let meta = json!({"id": id, "cwd": "/w/some/project/folder", "title": words(8, n), "created": 1.7e9 + n as f64,
            "said": 1.7e9 + n as f64, "model": "claude-opus-5-5", "effort": "high", "mode": "auto", "group": "work",
            "path": transcript, "prompt": words(60, n),
            "context_usage": {"totalTokens": 100_000, "maxTokens": 200_000, "percentage": 50, "model": "claude-opus-5-5",
                "categories": (0..8).map(tokens).collect::<Vec<_>>()}});
        fs::write(sessions.join(format!("{id}.json")), meta.to_string()).unwrap();
    }
}

struct Set {
    lab: Lab,
    near: Arc<Way>,
    far: Arc<Way>,
    network: Network,
    rt: tokio::runtime::Runtime,
    far_id: String,
    here_id: String,
    working: Arc<AtomicBool>,
}

/// One opening: from the click, when each thing came.
#[derive(Clone, Debug)]
struct Opened {
    /// Any text at all in sight.
    text: Duration,
    /// The chat's own newest message in sight.
    newest: Duration,
    whole: Duration,
    /// When the chat's host had the request, and the first of its page had come as far as the machine in the middle.
    asked: Option<Duration>,
    page: Option<Duration>,
    /// What came from the chat's host before the newest message was in sight.
    bytes: usize,
    /// How many times its host didn't answer in time, and was asked again.
    failed: usize,
}

impl Set {
    fn new(long: usize) -> Set {
        let lab = Lab::new();
        for name in ["here", "far"] {
            fs::create_dir_all(lab.home(name)).unwrap();
            furnish(&lab.home(name), if name == "far" { CHATS } else { 20 }, if name == "far" { long } else { 11 });
        }
        for name in ["here", "middle", "far"] {
            lab.host(name, false);
        }
        // (each Mac goes to the middle; neither takes anyone in)
        let near = lab.link("here", "middle");
        let far = lab.link("far", "middle");
        lab.until(30, "here has far in its mesh", || lab.hops("here", "far") == Some(2));
        lab.lets("far", "here", "host_write");
        let (here_id, far_id) = (lab.id("here"), lab.id("far"));
        // (one test at a time has these: the app's own folders and its machine's host)
        // SAFETY: set before this test starts any thread that reads the environment.
        unsafe {
            std::env::set_var("BAUDE_RUNTIME_DIR", lab.home("here").join("run"));
            std::env::set_var("XDG_DATA_HOME", lab.home("app"));
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        let network = {
            let _in = rt.enter();
            Network::start(NetworkOptions { home: Some(lab.home("app-net")), ..Default::default() }).unwrap()
        };
        eprintln!("hosts linked, the app started");
        let set = Set { lab, near, far, network, rt, far_id, here_id, working: Arc::default() };
        set.lists(&set.key(&set.far_id), CHATS);
        set.lists(&set.key(&set.here_id), 20);
        set.work();
        set
    }

    /// Waits till the app lists the host at key's chats.
    fn lists(&self, key: &str, chats: usize) {
        let began = Instant::now();
        while self.network.read(|app| app.hosts.remotes.get(key).map_or(0, |r| r.chats.len())) < chats {
            assert!(began.elapsed() < Duration::from_secs(60), "{key} isn't listed: {}", self.state());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Which of a chat's bytes the app has.
    fn held(&self, chat: &HostItem) -> String {
        self.network.read(|app| {
            let r = &app.hosts.remotes[&chat.host];
            let size = r.chats.iter().find(|c| c.id == chat.id).map(|c| c.size.clone());
            let t = r.transcripts.get(&chat.id);
            let pages = t.map(|t| t.chunks.values().map(|c| (c.offset, c.next)).collect::<Vec<_>>());
            format!("listed {size:?}, held {pages:?} of {:?}", t.map(|t| t.size))
        })
    }

    /// What the app has of each host.
    fn state(&self) -> String {
        self.network.read(|app| {
            let each = app.hosts.remotes.iter().map(|(k, r)| format!("{k}: {:?}, {} chats", r.state.link, r.chats.len()));
            each.collect::<Vec<_>>().join("\n")
        })
    }

    fn key(&self, id: &str) -> String {
        let began = Instant::now();
        loop {
            if let Some(key) = self.network.read(|app| {
                app.hosts.remotes.values().find(|r| r.info.as_ref().is_some_and(|i| i.id == id)).map(|r| r.key.clone())
            }) {
                return key;
            }
            assert!(began.elapsed() < Duration::from_secs(60), "the app doesn't know {id}: {}", self.state());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Agents at work in a few of the far host's chats: each writes a turn a second.
    fn work(&self) {
        let project = self.lab.home("far").join(".claude/projects/-w");
        self.working.store(true, Ordering::Relaxed);
        let working = self.working.clone();
        std::thread::spawn(move || {
            let mut n = 1_000_000;
            while working.load(Ordering::Relaxed) {
                for k in 1..=BUSY {
                    n += 10; // (no pictures)
                    if let Ok(mut f) = fs::OpenOptions::new().append(true).open(project.join(format!("{}.jsonl", chat_id(CHATS - k)))) {
                        let _ = f.write_all(turn(n).as_bytes());
                    }
                }
                std::thread::sleep(Duration::from_millis(1000));
            }
        });
    }

    fn slow(&self, delay: u64, megabits: f64) {
        for way in [&self.near, &self.far] {
            way.delay.store(delay, Ordering::Relaxed);
            way.rate.store((megabits * 125_000.0) as u64, Ordering::Relaxed);
        }
    }

    fn transcript(&self, host: &str, id: &str) -> PathBuf {
        self.lab.home(host).join(format!(".claude/projects/-w/{id}.jsonl"))
    }

    /// chat clicked, and shown till all of it that's asked for is there. newest: what its last message says.
    fn open(&self, chat: &HostItem, newest: &str) -> Opened {
        let lifetime = Arc::new(());
        self.far.watch();
        self.near.watch();
        let mut changes = self.network.changes();
        let click = Instant::now();
        self.network.chat_opened(chat);
        let mut client = self.network.client(&chat.host).expect("reached");
        let (mut text, mut last, mut failed) = (None, None, 0);
        self.rt.block_on(async {
            let weak = Arc::downgrade(&lifetime);
            let mut opening = Box::pin(open(self.network.clone(), client.clone(), chat.clone(), weak.clone()));
            let mut opened = false;
            let mut why = Vec::new();
            let mut history = ChatHistory::default();
            while !opened || last.is_none() {
                let has = self.network.read(|app| {
                    let t = app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?;
                    Some(history.snapshot(t))
                });
                if let Some(update) = has {
                    if let Some(mut anew) = history.page_reader(&update) {
                        anew.apply_snapshot(update);
                        history = anew;
                    } else {
                        history.apply_snapshot(update);
                    }
                    let said = |b: &ChatBlock| match b { ChatBlock::Reply(t) | ChatBlock::User(t) => t.clone(), _ => String::new() };
                    if text.is_none() && history.blocks.iter().any(|b| !said(b).is_empty()) {
                        text = Some(click.elapsed());
                    }
                    if last.is_none() && history.blocks.iter().any(|b| said(b).contains(newest)) {
                        last = Some(click.elapsed());
                    }
                }
                assert!(click.elapsed() < LONGEST, "{} never opened: {why:?}, answered {opened}, {}\n{}\n{}", chat.id, self.held(chat), self.state(), self.lab.logs());
                tokio::select! {
                    got = &mut opening, if !opened => { match got {
                        Ok(()) => opened = true,
                        // (asked again, as the app does)
                        Err(e) => {
                            why.push((click.elapsed(), format!("{e:?}")));
                            failed += 1;
                            while self.network.client(&chat.host).is_none() && click.elapsed() < LONGEST {
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                            client = self.network.client(&chat.host).expect("reached again");
                            opening = Box::pin(open(self.network.clone(), client.clone(), chat.clone(), weak.clone()));
                        }
                    }}
                    _ = changes.changed() => {}
                    () = tokio::time::sleep(Duration::from_millis(500)) => {}
                }
            }
        });
        let whole = click.elapsed();
        let newest = last.unwrap();
        let seen = self.far.watched();
        if std::env::var("OPEN_TRACE").is_ok() {
            // (what each machine sent toward the app, the frames as they began: ms since the click)
            for (name, mut seen) in [("chat's host -> middle", seen.clone()), ("middle -> app's host", { let [a, b] = self.near.watched(); [b, a] })] {
                let (mut all, mut ends) = (Vec::new(), Vec::new());
                for (at, bytes) in seen[0].drain(..) {
                    all.extend_from_slice(&bytes);
                    ends.push((all.len(), (at - click).as_millis()));
                }
                let when = |at: usize| ends.iter().find(|(end, _)| *end > at).map_or(0, |(_, t)| *t);
                println!("  {name}: size listed {:?}", self.network.read(|app| app.session(chat).and_then(|s| s.size.clone())));
                let mut from = 0;
                for l in all.split_inclusive(|b| *b == b'\n') {
                    let head: String = String::from_utf8_lossy(l).chars().filter(|c| *c != '\\').take(110).collect();
                    println!("    {:>5}-{:<5} {:>7} B  {}", when(from), when(from + l.len() - 1), l.len(), head.trim_end());
                    from += l.len();
                }
            }
        }
        let found = |lane: usize, what: &str| {
            let mut all = Vec::new();
            for (at, bytes) in &seen[lane] {
                let from = all.len();
                all.extend_from_slice(bytes);
                let start = from.saturating_sub(what.len());
                if all[start..].windows(what.len()).any(|w| w == what.as_bytes()) {
                    return Some(*at - click);
                }
            }
            None
        };
        let opened = Opened {
            failed,
            text: text.unwrap(),
            newest,
            whole,
            asked: found(1, r#""op":"transcript""#),
            page: found(0, r#"\"data\":\""#),
            bytes: seen[0].iter().filter(|(at, _)| *at - click <= newest).map(|(_, b)| b.len()).sum(),
        };
        // (left, as a window leaves it)
        let _ = self.rt.block_on(client.detach_chat(&chat.id));
        let _in = self.rt.enter();
        self.network.chat_left(chat);
        opened
    }

    /// The app quit and started again: only its copies on disk are left of what it had read.
    fn restart(&mut self) {
        std::thread::sleep(Duration::from_millis(500)); // (its copies written)
        self.start();
        self.lists(&self.key(&self.far_id), CHATS);
        self.lists(&self.key(&self.here_id), 20);
    }

    fn start(&mut self) {
        let _in = self.rt.enter();
        self.network = Network::start(NetworkOptions { home: Some(self.lab.home("app-net")), ..Default::default() }).unwrap();
    }

    /// restart: how long till the first of the far host's chats was listed, a chat of its opened then had its text, and
    /// every chat was listed (from the app starting).
    fn restart_opening(&mut self, chat: &str, newest: &str) -> [Duration; 3] {
        std::thread::sleep(Duration::from_millis(500)); // (its copies written)
        let began = Instant::now();
        self.start();
        let key = self.key(&self.far_id);
        self.lists(&key, 1);
        let first = began.elapsed();
        let text = began.elapsed() + self.open(&HostItem { host: key.clone(), id: chat.into() }, newest).text;
        self.lists(&key, CHATS);
        [first, text, began.elapsed()]
    }
}

impl Drop for Set {
    fn drop(&mut self) {
        self.working.store(false, Ordering::Relaxed);
    }
}

fn row(name: &str, all: &[Opened]) {
    let of = |f: &dyn Fn(&Opened) -> Option<Duration>| {
        let mut v: Vec<u128> = all.iter().filter_map(f).map(|d| d.as_millis()).collect();
        v.sort();
        if v.is_empty() { "-".into() } else { format!("{}/{}", v[v.len() / 2], v[v.len() - 1]) }
    };
    let mut bytes: Vec<usize> = all.iter().map(|o| o.bytes / 1000).collect();
    bytes.sort();
    println!(
        "| {name} | {} | {} | {} | {} | {} | {} | {} | {} |",
        all.len(), of(&|o| o.asked), of(&|o| o.page), of(&|o| Some(o.text)), of(&|o| Some(o.newest)), of(&|o| Some(o.whole)), bytes[bytes.len() / 2], all.iter().map(|o| o.failed).sum::<usize>()
    );
}

/// A chat on another host, opened over a slow way with agents at work there, has its newest text soon: its page waits
/// behind no list of all that host's chats (it was 3 s and more: BaudeInternal#767). One opened before is there at once.
#[test]
fn a_chat_on_another_host_opens_soon_while_agents_work_there() {
    let _alone = alone();
    const OPENS: usize = 5;
    let mut set = Set::new(OPENS + 1);
    set.slow(40, 5.0);
    std::thread::sleep(Duration::from_secs(4));
    let far = set.key(&set.far_id);
    let chats: Vec<_> = (0..OPENS).map(|n| HostItem { host: far.clone(), id: chat_id(n) }).collect();
    let median = |mut all: Vec<Opened>| {
        all.sort_by_key(|o| o.newest);
        all.swap_remove(OPENS / 2)
    };
    let cold = median(chats.iter().map(|c| set.open(c, "Done, part 2")).collect());
    assert!(cold.newest < Duration::from_millis(1500), "{cold:?}");
    assert!(cold.bytes < 500_000, "{cold:?}");
    // (a chat whose end is one long line, a picture's, isn't blank)
    let pictured = HostItem { host: far.clone(), id: chat_id(OPENS) };
    append(&set, &pictured, &picture(1, 600_000));
    std::thread::sleep(Duration::from_secs(2));
    // (nor is one whose opening was cut short, the picture's end all that had come)
    let size = fs::metadata(set.transcript("far", &pictured.id)).unwrap().len();
    let client = set.network.client(&far).unwrap();
    set.rt.block_on(client.read_chat_from(&pictured.id, size - 20_000)).unwrap();
    set.open(&pictured, "Done, part 2");
    set.restart();
    for chat in &chats {
        append(&set, chat, &went_on());
    }
    std::thread::sleep(Duration::from_secs(6));
    let again = median(chats.iter().map(|c| set.open(c, "Finished later")).collect());
    assert!(again.text < Duration::from_millis(300) && again.newest < Duration::from_millis(1500), "{again:?}");
}

/// A subagent's page opened: when its newest text was there, then all it needs (its numbers too), and how much its host
/// had sent by then.
#[derive(Debug)]
struct Page {
    newest: Duration,
    whole: Duration,
    kb: usize,
    usage: Usage,
}

/// A subagent of a chat of the far host's written: this many turns, then what it said last.
fn subagent(set: &Set, chat: &HostItem, turns: usize) -> PathBuf {
    let dir = set.transcript("far", &chat.id).with_extension("").join("subagents");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("agent-a1.meta.json"), r#"{"agentType":"general","description":"Look","toolUseId":"t1"}"#).unwrap();
    let last = line(5, "assistant", json!([{"type": "text", "text": "Looked at it all"}]));
    fs::write(dir.join("agent-a1.jsonl"), (0..turns).map(turn).chain([last]).collect::<String>()).unwrap();
    dir.join("agent-a1.jsonl")
}

impl Set {
    /// Its page opened, as the app does it, and shut. last: what it said last.
    fn page(&self, chat: &HostItem, last: &str) -> Page {
        let client = self.network.client(&chat.host).unwrap();
        let lifetime = Arc::new(());
        let mut files = work::Subagents::default();
        files.show(Some(AgentPage { call: "t1", task: None, counted: true }));
        self.far.watch();
        let click = Instant::now();
        let mut newest = None;
        self.rt.block_on(async {
            while let Some(ask) = files.ask(chat, Some("1")) {
                let weak = Arc::downgrade(&lifetime);
                let mut fetch = Box::pin(work::fetch_subagents(&self.network, &client, chat, ask, &weak));
                let got = loop {
                    let got = tokio::select! {
                        got = &mut fetch => Some(got.unwrap()),
                        () = tokio::time::sleep(Duration::from_millis(5)) => None,
                    };
                    while let Some(reading) = files.read(&self.network) {
                        files.come(reading.run());
                    }
                    if newest.is_none()
                        && files.blocks().iter().any(|b| matches!(&**b, ChatBlock::Reply(t) if t.contains(last)))
                    {
                        newest = Some(click.elapsed());
                    }
                    if let Some(got) = got { break got }
                };
                files.take(&self.network, got);
            }
        });
        let whole = click.elapsed();
        let [sent, _] = self.far.watched();
        let page = Page { newest: newest.unwrap(), whole, kb: sent.iter().map(|(_, b)| b.len()).sum::<usize>() / 1000, usage: files.usage() };
        self.network.chat_left(files.item().unwrap());
        page
    }

    /// The same as it was: the names, then the transcript from its start, answer by answer (BaudeInternal#781). When the
    /// first of those was there, and how much of it that was; when all was.
    fn page_from_its_start(&self, chat: &HostItem) -> (Duration, u64, Duration) {
        let client = self.network.client(&chat.host).unwrap();
        let click = Instant::now();
        let mut first = None;
        for (metas, name) in [(Some(true), None), (None, Some("agent-a1.jsonl".to_owned()))] {
            let mut ask = Subagents { op: SubagentsOp::Value, req: None, trace: None, session: chat.id.clone(), have: None, limit: None, before: None, name, metas };
            loop {
                let got: SubagentsReply = self.rt.block_on(client.call(&ask)).unwrap();
                let next = got.files.unwrap()[0].next.clone().unwrap();
                if ask.name.is_some() {
                    first.get_or_insert((click.elapsed(), next.as_i64().unwrap() as u64));
                }
                if got.more != Some(true) { break }
                ask.have = Some([("agent-a1.jsonl".to_owned(), vec![json!(next), json!(0)])].into_iter().collect());
            }
        }
        let (soon, bytes) = first.unwrap();
        (soon, bytes, click.elapsed())
    }
}

/// A subagent's page on another host opens at its newest, not once all of its transcript's been read (it was 2.7 s for
/// 2.3 MB: BaudeInternal#781), and its numbers are still those of all of it.
#[test]
fn a_subagents_page_on_another_host_opens_at_its_newest() {
    let _alone = alone();
    const OPENS: usize = 5;
    let set = Set::new(OPENS);
    let far = set.key(&set.far_id);
    let chats: Vec<_> = (0..OPENS).map(|n| HostItem { host: far.clone(), id: chat_id(n) }).collect();
    chats.iter().for_each(|chat| drop(subagent(&set, chat, 60)));
    set.slow(40, 10.0);
    std::thread::sleep(Duration::from_secs(1));
    let mut pages: Vec<_> = chats.iter().map(|chat| set.page(chat, "Looked at it all")).collect();
    pages.sort_by_key(|p| p.newest);
    let page = &pages[OPENS / 2];
    assert!(page.newest < Duration::from_millis(1200), "{pages:?}");
    assert!(pages.iter().all(|p| p.usage.tool_uses == 60), "{pages:?}");
    // (gone back to, 2 MB more of it since: its newest first again, not what came between)
    let more = (100..160).map(turn).chain([line(6, "assistant", json!([{"type": "text", "text": "And then the rest"}]))]).collect::<String>();
    let file = set.transcript("far", &chats[0].id).with_extension("").join("subagents/agent-a1.jsonl");
    fs::OpenOptions::new().append(true).open(file).unwrap().write_all(more.as_bytes()).unwrap();
    let again = set.page(&chats[0], "And then the rest");
    assert!(again.newest < Duration::from_millis(1200) && again.kb < 1000 && again.usage.tool_uses == 120, "{again:?}");
    // (one there's no file of: refused, not said to be empty)
    let client = set.network.client(&far).unwrap();
    let none = set.rt.block_on(client.read_chat_before(&format!("{}/agent-none.jsonl", chats[0].id), 9));
    assert!(matches!(none, Err(client_core::connection::Error::Refused { .. })), "{none:?}");
}

/// What's felt next to an opening: the list of another host's chats coming in as the app starts, a chat clicked while
/// another's picture is still on its way, and a subagent's page (its files' names, then its transcript from its start).
#[test]
#[ignore = "a bench, a minute long"]
fn how_long_what_is_beside_an_opening_takes() {
    let _alone = alone();
    const EACH: usize = 5;
    let mut set = Set::new(2 * EACH);
    set.slow(40, 10.0);
    let took = |mut all: Vec<Duration>| {
        all.sort();
        format!("{}/{} ms", all[all.len() / 2].as_millis(), all[all.len() - 1].as_millis())
    };
    // (one of its newest, never opened, clicked as soon as there's a list)
    let starts: Vec<_> = (0..EACH).map(|n| { let n = CHATS - 10 - n; set.restart_opening(&chat_id(n), &words(20, n)) }).collect();
    println!("(40 ms a link, 10 Mbit; median/worst of {EACH})");
    for (k, till) in ["the first of another host's chats is listed", "one clicked then has its text", "its chats are all listed"].iter().enumerate() {
        println!("the app started, till {till}: {}", took(starts.iter().map(|s| s[k]).collect()));
    }
    let far = set.key(&set.far_id);
    let chat = |n: usize| HostItem { host: far.clone(), id: chat_id(n) };
    (0..EACH).for_each(|n| append(&set, &chat(n), &picture(n, 1_200_000)));
    std::thread::sleep(Duration::from_secs(3));
    let switched = (0..EACH).map(|n| {
        // (shown its text, and left for the next with its picture still coming)
        let client = set.network.client(&far).unwrap();
        let (network, first, lifetime) = (set.network.clone(), chat(n), Arc::new(()));
        let weak = Arc::downgrade(&lifetime);
        set.rt.spawn(async move { let _ = open(network, client, first, weak).await; });
        std::thread::sleep(Duration::from_millis(900));
        drop(lifetime);
        let next = set.open(&chat(EACH + n), "Done, part 2").newest;
        std::thread::sleep(Duration::from_secs(5));
        next
    }).collect();
    println!("a chat clicked with the last one's 1.2 MB picture still coming, till its text: {}", took(switched));
    // (turn about, each transcript read once each way; a longer one takes longer only from its start)
    for (turns, each) in [(60, EACH), (240, 1)] {
        let chats: Vec<_> = (0..each).map(chat).collect();
        let sizes: Vec<_> = chats.iter().map(|chat| fs::metadata(subagent(&set, chat, turns)).unwrap().len() / 1000).collect();
        set.restart();
        let (was, now): (Vec<_>, Vec<_>) = chats.iter().map(|chat| (set.page_from_its_start(chat), set.page(chat, "Looked at it all"))).unzip();
        println!("a subagent's page, its transcript {} KB: from its start, till the first {} KB are there {}, till all of it is {}",
            sizes[0], was[0].1 / 1000, took(was.iter().map(|w| w.0).collect()), took(was.iter().map(|w| w.2).collect()));
        println!("  from its end, till its newest text {}, till no more is asked for {}, {} KB sent, {:?}",
            took(now.iter().map(|p| p.newest).collect()), took(now.iter().map(|p| p.whole).collect()), now[0].kb, now[0].usage);
    }
}

/// The same hosts kept up for the app itself to be opened on (its cycle-chats scene says how long each took to be in
/// sight): how to start it is written to $OPEN_LAB, and they're let go of as that file is removed. ($WAYS: the one way.)
#[test]
#[ignore = "for a person, or the app's own scene"]
fn hosts_for_the_app_to_open_chats_on() {
    let _alone = alone();
    let Ok(at) = std::env::var("OPEN_LAB") else { return };
    let set = Set::new(40);
    let way = std::env::var("WAYS").unwrap_or("10:20".into());
    let (delay, megabits) = way.split_once(':').unwrap();
    set.slow(delay.parse().unwrap(), megabits.parse().unwrap());
    let home = |name: &str| set.lab.home(name).display().to_string();
    let said = [("HOME", home("app-home")), ("XDG_DATA_HOME", home("app-data")), ("XDG_CONFIG_HOME", home("app-config")),
        ("XDG_STATE_HOME", home("app-state")), ("XDG_CACHE_HOME", home("app-cache")), ("BAUDE_RUNTIME_DIR", home("here/run"))];
    fs::write(&at, said.map(|(k, v)| format!("export {k}='{v}'\n")).concat()).unwrap();
    while Path::new(&at).exists() {
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
#[ignore = "a bench, minutes long"]
fn how_long_a_chat_on_another_host_takes_to_open() {
    let _alone = alone();
    let each: usize = std::env::var("OPENS").ok().and_then(|n| n.parse().ok()).unwrap_or(10);
    let ways: Vec<(u64, f64)> = std::env::var("WAYS").map_or_else(
        |_| vec![(10, 20.0), (40, 20.0), (10, 5.0), (40, 5.0)],
        |w| w.split(',').map(|w| { let (d, m) = w.split_once(':').unwrap(); (d.parse().unwrap(), m.parse().unwrap()) }).collect(),
    );
    let mut set = Set::new(each * ways.len());
    let far = set.key(&set.far_id);
    let listing = set.network.read(|app| serde_json::to_string(&app.hosts.remotes[&far].chats).unwrap().len());
    println!("list of the far host's chats: {} KB", listing / 1000);
    println!("(ms, median/worst)\n| open | n | host has request | page starts | first text | newest text | page complete | KB before newest | timed out |\n|---|---|---|---|---|---|---|---|---|");
    let here = set.key(&set.here_id);
    let local: Vec<_> = (0..each).map(|n| set.open(&HostItem { host: here.clone(), id: chat_id(n) }, "Done, part 2")).collect();
    row("this machine, cold", &local);
    for (w, (delay, megabits)) in ways.iter().enumerate() {
        set.slow(*delay, *megabits);
        std::thread::sleep(Duration::from_secs(5));
        let name = format!("{delay} ms a link, {megabits} Mbit");
        let chats: Vec<_> = (0..each).map(|n| HostItem { host: far.clone(), id: chat_id(w * each + n) }).collect();
        row(&format!("{name}: cold"), &chats.iter().map(|c| set.open(c, "Done, part 2")).collect::<Vec<_>>());
        row(&format!("{name}: gone back to"), &chats.iter().map(|c| set.open(c, "Done, part 2")).collect::<Vec<_>>());
        set.restart();
        row(&format!("{name}: after a restart"), &chats.iter().map(|c| set.open(c, "Done, part 2")).collect::<Vec<_>>());
        // (its agent went on meanwhile, a few hundred KB)
        for c in &chats {
            append(&set, c, &went_on());
        }
        set.restart();
        std::thread::sleep(Duration::from_secs(8));
        row(&format!("{name}: after a restart, grown"), &chats.iter().map(|c| set.open(c, "Finished later")).collect::<Vec<_>>());
        // (NO_PICTURE: for a build that never shows such a chat)
        if std::env::var("NO_PICTURE").is_err() {
            for c in &chats {
                append(&set, c, &picture(3, 1_200_000));
            }
            set.restart();
            // (as one never opened: its copy let go of)
            let _ = fs::remove_dir_all(set.lab.home("app/baude/mirrors"));
            std::thread::sleep(Duration::from_secs(3));
            row(&format!("{name}: cold, ends in a 1.2 MB picture"), &chats.iter().map(|c| set.open(c, "Finished later")).collect::<Vec<_>>());
        }
    }
}
