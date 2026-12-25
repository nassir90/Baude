//! A host whose answer to one message is lost (BaudeInternal#743): stands between an app and a real daemon, passing
//! lines both ways, till a line that sends a message (input, queue, inbox_say, start) holds the words given. Then every
//! connection's dropped with no answer to it passed on, and none's taken for a while.
//!
//!   lossy-host LISTEN DAEMON WORDS AWAY_MS taken|lost|slow [old]
//!
//! taken: the daemon's given the message first; lost: it never gets there; slow (#762): it does, and nothing's lost, only
//! that connection's next lines held back AWAY_MS, no other's. old: said to be a host that takes no message once by its id.
//! Says what it does on stderr.

use std::{
    io::{BufRead, BufReader, Write},
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Now {
    done: bool,
    /// Taken no connection till then; what's open meanwhile hears nothing.
    away: Option<Instant>,
    open: Vec<UnixStream>,
}

fn sends(line: &str) -> bool {
    ["input", "queue", "inbox_say", "start"].iter().any(|op| line.contains(&format!("\"op\":\"{op}\"")))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (args, old) = match args.as_slice() {
        [first @ .., last] if last == "old" => (first, true),
        all => (all, false),
    };
    let [listen, daemon, words, away, how] = args else {
        eprintln!("lossy-host LISTEN DAEMON WORDS AWAY_MS taken|lost|slow [old]");
        std::process::exit(2);
    };
    let away = Duration::from_millis(away.parse().expect("AWAY_MS"));
    let (taken, slow) = (how != "lost", how == "slow");
    let now = Arc::<Mutex<Now>>::default();
    for app in UnixListener::bind(listen).expect("LISTEN").incoming().flatten() {
        let gone = |now: &Now| now.away.is_some_and(|till| till > Instant::now());
        if gone(&now.lock().unwrap()) {
            continue;
        }
        let Ok(host) = UnixStream::connect(daemon) else { continue };
        now.lock().unwrap().open.extend([app.try_clone().unwrap(), host.try_clone().unwrap()]);
        let (mut to_host, mut to_app) = (host.try_clone().unwrap(), app.try_clone().unwrap());
        let (asked, words) = (now.clone(), words.clone());
        let held = Arc::<AtomicBool>::default();
        let hold = held.clone();
        thread::spawn(move || {
            for line in BufReader::new(app).lines().map_while(Result::ok) {
                let this = {
                    let mut now = asked.lock().unwrap();
                    let this = !now.done && sends(&line) && line.contains(&words);
                    if this {
                        now.done = true;
                        if !slow { now.away = Some(Instant::now() + away); }
                    }
                    this
                };
                if this && slow {
                    eprintln!("lossy-host: taken, its answer {} ms late", away.as_millis());
                    hold.store(true, Ordering::SeqCst);
                }
                if (!this || taken) && writeln!(to_host, "{line}").is_err() {
                    break;
                }
                if this && !slow {
                    thread::sleep(Duration::from_millis(300));
                    eprintln!("lossy-host: {} and its answer lost, away {} ms", if taken { "taken" } else { "never got there" }, away.as_millis());
                    for open in asked.lock().unwrap().open.drain(..) {
                        let _ = open.shutdown(Shutdown::Both);
                    }
                }
            }
            let _ = to_host.shutdown(Shutdown::Both);
        });
        let heard = now.clone();
        thread::spawn(move || {
            for line in BufReader::new(host).lines().map_while(Result::ok) {
                if gone(&heard.lock().unwrap()) {
                    continue;
                }
                if held.swap(false, Ordering::SeqCst) { thread::sleep(away); }
                let line = if old { line.replace("\"takes_once\":true", "\"takes_once\":false") } else { line };
                if writeln!(to_app, "{line}").is_err() {
                    break;
                }
            }
            let _ = to_app.shutdown(Shutdown::Both);
        });
    }
}
