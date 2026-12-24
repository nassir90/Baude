//! A host whose answer to one message is lost (BaudeInternal#743): stands between an app and a real daemon, passing
//! lines both ways, till a line that sends a message (input, queue, inbox_say, start) holds the words given. Then every
//! connection's dropped with no answer to it passed on, and none's taken for a while.
//!
//!   lossy-host LISTEN DAEMON WORDS AWAY_MS taken|lost
//!
//! taken: the daemon's given the message first; lost: it never gets there. Says what it does on stderr.

use std::{
    io::{BufRead, BufReader, Write},
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    sync::{Arc, Mutex},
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
    let [listen, daemon, words, away, how] = args.as_slice() else {
        eprintln!("lossy-host LISTEN DAEMON WORDS AWAY_MS taken|lost");
        std::process::exit(2);
    };
    let away = Duration::from_millis(away.parse().expect("AWAY_MS"));
    let taken = how == "taken";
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
        thread::spawn(move || {
            for line in BufReader::new(app).lines().map_while(Result::ok) {
                let this = {
                    let mut now = asked.lock().unwrap();
                    let this = !now.done && sends(&line) && line.contains(&words);
                    if this {
                        (now.done, now.away) = (true, Some(Instant::now() + away));
                    }
                    this
                };
                if (!this || taken) && writeln!(to_host, "{line}").is_err() {
                    break;
                }
                if this {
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
                if writeln!(to_app, "{line}").is_err() {
                    break;
                }
            }
            let _ = to_app.shutdown(Shutdown::Both);
        });
    }
}
