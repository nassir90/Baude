//! The mesh between real host processes: each a baude-daemon of its own state, socket and keys, linked by an ssh that
//! goes through this test, which slows the way, stalls it, cuts it or refuses it. (BAUDE_TEST_DAEMON: another build's
//! binary, to see how that one does; BAUDE_TEST_DAEMON_HOSTS: only for those of a test's hosts, a mesh being updated.)
#![cfg(unix)]

mod lab;

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    sync::{Mutex, atomic::{AtomicBool, Ordering}},
    thread,
    time::{Duration, Instant},
};

use lab::Lab;
use serde_json::{Value, json};

/// Requests of member from many at once: (those that failed, why; the slowest).
fn burst(lab: &Lab, from: &str, member: &str, at_once: usize, each: usize) -> (Vec<String>, Duration) {
    let results = Mutex::new((Vec::new(), Duration::ZERO));
    thread::scope(|s| {
        for _ in 0..at_once {
            s.spawn(|| {
                for _ in 0..each {
                    let got = lab.hello(from, member);
                    let mut r = results.lock().unwrap();
                    match got {
                        Ok(took) => r.1 = r.1.max(took),
                        Err(why) => r.0.push(why),
                    }
                }
            });
        }
    });
    results.into_inner().unwrap()
}

/// Two hosts each send the other megabytes at once over a slow way (a chat listing, a transcript): longer than a
/// silent end is waited for. The link stays, both arrive, and short requests get through meanwhile.
#[test]
fn long_messages_crossing_on_a_slow_way_keep_their_link() {
    let lab = Lab::new();
    lab.host("a", false);
    lab.host("b", false);
    let way = lab.link("a", "b");
    let (a, b) = (lab.id("a"), lab.id("b"));
    way.rate.store(100_000, Ordering::Relaxed);
    let made = way.made.load(Ordering::Relaxed);
    // (an op there's none of, refused once it's all come)
    let long = json!({"op": "nonesuch", "req": 1, "text": "x".repeat(2_500_000)});
    let slowest = Mutex::new(Duration::ZERO);
    thread::scope(|s| {
        let ask = |from: &'static str, to: String| {
            let (lab, long) = (&lab, &long);
            move || lab.ask(from, Some(&to), long)
        };
        let both = [s.spawn(ask("a", b.clone())), s.spawn(ask("b", a.clone()))];
        s.spawn(|| {
            thread::sleep(Duration::from_secs(2));
            for _ in 0..5 {
                let took = lab.hello("a", &b).expect("a short request, meanwhile");
                let mut slowest = slowest.lock().unwrap();
                *slowest = took.max(*slowest);
            }
        });
        for got in both {
            assert_eq!(got.join().unwrap().expect("a long request")["op"], "error");
        }
    });
    assert_eq!(way.made.load(Ordering::Relaxed), made, "the link was made again");
    let slowest = slowest.into_inner().unwrap();
    println!("slowest short request, meanwhile: {slowest:?}");
    assert!(slowest < Duration::from_secs(10), "{slowest:?}");
}

/// Two hosts that ssh can't link either way, known to each other through a third: linked straight, and still so once
/// the third is gone, and after one's started again with no one to tell it where the other is.
#[test]
fn members_learned_of_through_another_link_straight_and_outlive_it() {
    let lab = Lab::new();
    for name in ["a", "hub", "b"] {
        lab.host(name, true);
    }
    lab.link("a", "hub");
    lab.link("b", "hub");
    let (a, b) = (lab.id("a"), lab.id("b"));
    let took = lab.until(20, "a and b linked straight", || lab.hops("a", "b") == Some(1) && lab.hops("b", "a") == Some(1));
    println!("linked straight in {took:?}");
    lab.kill("hub");
    let (failed, slowest) = burst(&lab, "a", &b, 10, 5);
    assert!(failed.is_empty(), "{failed:?}");
    println!("50 requests with the host between them gone, the slowest {slowest:?}");
    lab.kill("a");
    lab.host("a", true);
    lab.until(20, "linked straight again after a restart", || lab.hello("b", &a).is_ok() && lab.hello("a", &b).is_ok());
}

/// A host unlinked isn't linked to straight by the back door.
#[test]
fn an_unlinked_member_is_not_linked_straight() {
    let lab = Lab::new();
    for name in ["a", "hub", "b"] {
        lab.host(name, true);
    }
    lab.link("a", "hub");
    lab.link("b", "hub");
    let b = lab.id("b");
    lab.until(20, "a and b linked straight", || lab.hops("a", "b") == Some(1));
    lab.ask("a", None, &json!({"op": "unlink", "id": b, "req": 1})).unwrap();
    lab.until(5, "through the hub again", || lab.hops("a", "b") == Some(2));
    thread::sleep(Duration::from_secs(8));
    assert_eq!(lab.hops("a", "b"), Some(2));
}

/// What's at a host's own address links only with the member that has the key: not one that says it's another, one
/// that isn't known, one that signs with its own key or sends back what it was sent, or something that isn't a host.
#[test]
fn an_address_takes_only_a_member_with_its_key() {
    let lab = Lab::new();
    for name in ["a", "hub", "b"] {
        lab.host(name, true);
    }
    lab.link("a", "hub");
    lab.link("b", "hub");
    let b = lab.id("b");
    lab.until(20, "a and b linked straight", || lab.hops("a", "b") == Some(1));
    // (as b keeps a's: links.json's found)
    let address = |of: &str, by: &str| {
        let kept: Value = serde_json::from_slice(&fs::read(lab.home(by).join("state/links.json")).unwrap()).unwrap();
        let id = lab.id(of);
        kept["found"].as_array().unwrap().iter().find(|f| f["id"] == id).unwrap()["addresses"][0].as_str().unwrap().to_owned()
    };
    let at = address("a", "b");
    let say = |lines: &[&dyn Fn(&Value) -> String]| -> Value {
        let mut out = std::net::TcpStream::connect(&at).unwrap();
        out.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        let mut input = BufReader::new(out.try_clone().unwrap());
        let mut last = Value::Null;
        for line in lines {
            writeln!(out, "{}", line(&last)).unwrap();
            let mut got = String::new();
            let _ = input.read_line(&mut got);
            last = serde_json::from_str(&got).unwrap_or(Value::Null);
        }
        last
    };
    let nonce = "0123456789abcdef0123456789abcdef";
    let meet = |who: String| move |_: &Value| json!({"meet": who, "nonce": nonce}).to_string();
    let stranger = "99999999-9999-4999-8999-999999999999".to_owned();
    assert!(say(&[&meet(stranger)])["error"].as_str().unwrap().contains("not known"));
    let forged = say(&[&meet(b.clone()), &|_| json!({"sig": "A".repeat(88)}).to_string()]);
    assert!(forged["error"].as_str().unwrap().contains("isn't the member"), "{forged}");
    let reflected = say(&[&meet(b.clone()), &|got| json!({"sig": got["sig"]}).to_string()]);
    assert!(reflected["error"].as_str().unwrap().contains("isn't the member"), "{reflected}");
    // (a head's own requests, and a line without end)
    let head = say(&[&|_| json!({"op": "hello", "client": "tool", "version": 57}).to_string()]);
    assert!(head["error"].is_string() && head["server"].is_null(), "{head}");
    assert!(say(&[&|_| "x".repeat(100_000)])["host"].is_null());
    assert_eq!(lab.hops("a", "b"), Some(1), "and the link there was is as it was");
}

/// The way drops just as something's asked: it's asked once the link's back, not refused.
#[test]
fn a_request_as_a_link_drops_waits_for_it() {
    let lab = Lab::new();
    lab.host("a", false);
    lab.host("b", false);
    let way = lab.link("a", "b");
    let b = lab.id("b");
    for _ in 0..3 {
        way.cut();
        thread::sleep(Duration::from_millis(200));
        let (failed, slowest) = burst(&lab, "a", &b, 5, 1);
        assert!(failed.is_empty(), "{failed:?}");
        println!("answered {slowest:?} after the drop");
    }
}

/// Two hosts between two others: with one's way stalled (nothing said, nothing gets through), then cut, what's asked
/// goes by the other.
#[test]
fn a_dead_relay_is_gone_round() {
    let lab = Lab::new();
    for name in ["a", "h1", "h2", "b"] {
        lab.host(name, false);
    }
    let ways = [lab.link("a", "h1"), lab.link("a", "h2")];
    lab.link("b", "h1");
    lab.link("b", "h2");
    let b = lab.id("b");
    lab.until(10, "a reaches b", || lab.hello("a", &b).is_ok());
    for way in &ways {
        way.stalled.store(true, Ordering::Relaxed);
        let (failed, slowest) = burst(&lab, "a", &b, 10, 1);
        assert!(failed.is_empty(), "stalled: {failed:?}");
        println!("one of two relays stalled: the slowest {slowest:?}");
        way.cut();
        way.stalled.store(false, Ordering::Relaxed);
        let (failed, slowest) = burst(&lab, "a", &b, 10, 2);
        assert!(failed.is_empty(), "cut: {failed:?}");
        println!("one of two relays cut: the slowest {slowest:?}");
        lab.until(30, "both relays back", || lab.hops("a", "h1") == Some(1) && lab.hops("a", "h2") == Some(1));
    }
}

/// Many at once through a relay, for a while.
#[test]
fn many_requests_at_once_through_a_relay_are_all_answered() {
    let lab = Lab::new();
    for name in ["a", "hub", "b"] {
        lab.host(name, false);
    }
    lab.link("a", "hub");
    lab.link("b", "hub");
    let b = lab.id("b");
    lab.until(10, "a reaches b", || lab.hello("a", &b).is_ok());
    let (failed, slowest) = burst(&lab, "a", &b, 40, 25);
    assert!(failed.is_empty(), "{} of 1000 failed: {:?}", failed.len(), failed.first());
    println!("1000 requests, 40 at once: the slowest {slowest:?}");
}

/// What a's machine does as the network comes back.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    /// Nothing: its addresses are as they were (the other end's network it was, or a Wi-Fi that kept them).
    Nothing,
    /// It was given another address a moment before.
    Moves,
    /// It woke a moment before: its wall clock's ten minutes on, and nothing else has changed.
    Wakes,
}

/// The way to the host between two others gone for a while (a's way, or both's), then back, with no one touching
/// anything: how long till each of the two reaches the other again.
fn back_after(outage: u64, both: bool, then: Then) -> Duration {
    let lab = Lab::new();
    for name in ["a", "hub", "b"] {
        lab.host(name, false);
    }
    let mut ways = vec![lab.link("a", "hub")];
    let other = lab.link("b", "hub");
    if both {
        ways.push(other);
    }
    let (a, b) = (lab.id("a"), lab.id("b"));
    lab.until(10, "a reaches b", || lab.hops("a", "b") == Some(2) && lab.hops("b", "a") == Some(2));
    ways.iter().for_each(|w| w.gone(true));
    thread::sleep(Duration::from_secs(outage));
    assert_eq!((lab.hops("a", "b"), lab.hops("b", "a")), (None, None));
    // (said while the network's still gone: it's this that has it tried, not a retry due just then. One
    // link or two: b's own, learned of from hub, may be down by then too)
    let (network, said) = match then {
        Then::Nothing => ("192.0.2.1\n", None),
        Then::Moves => ("192.0.2.77\n", Some("mesh: the network changed: ")),
        Then::Wakes => ("192.0.2.1\nslept 600\n", Some("mesh: woke: ")),
    };
    fs::write(lab.home("a").join("network"), network).unwrap();
    if let Some(said) = said {
        lab.until(10, said, || fs::read_to_string(lab.home("a").join("log")).unwrap().contains(said));
    }
    ways.iter().for_each(|w| w.gone(false));
    let took = lab.until(400, "each reached again", || lab.hops("a", "b") == Some(2) && lab.hops("b", "a") == Some(2));
    assert!(lab.hello("a", &b).is_ok() && lab.hello("b", &a).is_ok());
    println!("gone {outage} s, {}: back in {:.1} s", if both { "both ways" } else { "one way" }, took.as_secs_f64());
    took
}

/// The longest between two tries at a link made by hand (backoff::RETRY_S's last, and its spread), and time to make it.
const RETRIED: Duration = Duration::from_secs(25);

#[test]
fn a_short_outage_is_got_over() {
    assert!(back_after(8, false, Then::Nothing) < RETRIED);
}

/// (the waits don't grow with it: they were a minute long by now, then five)
#[test]
fn a_longer_outage_is_got_over_as_soon() {
    assert!(back_after(75, true, Then::Nothing) < RETRIED);
}

#[test]
#[ignore = "minutes long"]
fn a_long_outage_is_got_over_as_soon() {
    assert!(back_after(200, true, Then::Nothing) < RETRIED);
}

/// Another address, or a wake from sleep: tried at once, not at the next retry.
#[test]
fn a_change_of_network_is_acted_on_at_once() {
    let took = back_after(45, false, Then::Moves);
    assert!(took < Duration::from_secs(8), "{took:?}");
}

/// (as the clocks say it, looked at every 5 s: the machine doesn't really sleep)
#[test]
fn a_wake_from_sleep_is_acted_on_soon() {
    let took = back_after(45, false, Then::Wakes);
    assert!(took < Duration::from_secs(8), "{took:?}");
}

/// A link that only looks alive (its connection's network went from under it, and it's told nothing) is let go of and
/// made again soon after its machine is on another; one that's there is kept.
#[test]
fn a_link_that_only_looks_alive_is_made_again() {
    let lab = Lab::new();
    for name in ["a", "hub", "b"] {
        lab.host(name, false);
    }
    let dead = lab.link("a", "hub");
    let fine = lab.link("a", "b");
    let (made, kept) = (dead.made.load(Ordering::Relaxed), fine.made.load(Ordering::Relaxed));
    dead.strand();
    let began = Instant::now();
    fs::write(lab.home("a").join("network"), "192.0.2.77\n").unwrap();
    lab.until(30, "a new connection to hub", || dead.made.load(Ordering::Relaxed) > made);
    let hub = lab.id("hub");
    lab.until(10, "a reaches hub", || lab.hello("a", &hub).is_ok());
    let took = began.elapsed();
    println!("a link that only looked alive made again in {:.1} s", took.as_secs_f64());
    assert!(took < Duration::from_secs(10), "{took:?}\n{}", lab.logs());
    assert_eq!(fine.made.load(Ordering::Relaxed), kept, "the link that was there was let go of");
}

/// A link that takes longer to make than what's asked waits between looks: it's made, however often it's asked for.
#[test]
fn a_slow_link_is_made_while_its_asked_for() {
    let lab = Lab::new();
    lab.host("a", false);
    lab.host("b", false);
    let way = lab.link("a", "b");
    let b = lab.id("b");
    way.gone(true);
    fs::write(way.down.with_file_name("slow"), "4").unwrap();
    // (long enough down that asking for it is reason to try)
    thread::sleep(Duration::from_secs(12));
    way.gone(false);
    let done = AtomicBool::new(false);
    let took = thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| while !done.load(Ordering::Relaxed) {
                let _ = lab.hello("a", &b);
                thread::sleep(Duration::from_millis(300));
            });
        }
        let began = Instant::now();
        while lab.hops("a", "b") != Some(1) && began.elapsed() < Duration::from_secs(40) {
            thread::sleep(Duration::from_millis(100));
        }
        done.store(true, Ordering::Relaxed);
        began.elapsed()
    });
    println!("a link 4 s in the making, asked for all the while: {:.1} s", took.as_secs_f64());
    assert!(took < RETRIED, "{took:?}\n{}", lab.logs());
}

/// Another host's restart, asked of it through the mesh: what waits and what runs there, as that host itself says it;
/// one forced only by a member its rules let (none, unless set), and what's running left be otherwise.
#[test]
fn another_hosts_restart_is_told_and_forced_only_as_its_rules_let() {
    let lab = Lab::new();
    lab.host("a", false);
    lab.host("b", false);
    lab.link("a", "b");
    let (a, b) = (lab.id("a"), lab.id("b"));
    // (a terminal someone's at on b)
    let mut terminal = UnixStream::connect(lab.socket("b")).unwrap();
    terminal.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    writeln!(terminal, "{}", json!({"op": "terminal", "req": 1, "title": "Release build", "argv": ["/bin/sleep", "600"]})).unwrap();
    let mut terminal = BufReader::new(terminal);
    let mut line = String::new();
    terminal.read_line(&mut line).unwrap();
    assert!(line.contains("terminal_opened"), "{line}");

    let status = |member: Option<&str>| {
        let host = if member.is_some() { "a" } else { "b" };
        lab.ask(host, member, &json!({"op": "restart_status", "req": 3})).unwrap()
    };
    let force = || lab.ask("a", Some(&b), &json!({"op": "restart", "do": "now", "req": 4}));
    let rule = |capability: &str, rule: Value| {
        let got = lab.ask("b", None, &json!({"op": "access_set", "capability": capability, "rule": rule, "req": 5})).unwrap();
        assert_ne!(got["op"], "error", "{got}");
    };

    let quiet = status(Some(&b));
    assert_eq!((&quiet["op"], &quiet["pending"]), (&json!("restart_status"), &json!(false)), "{quiet}");
    let pended = lab.ask("b", None, &json!({"op": "restart", "do": "free", "req": 2})).unwrap();
    assert_eq!(pended["op"], "restart_pending", "{pended}");
    let (here, mut there) = (status(None), status(Some(&b)));
    println!("b says itself: {here}\nb says to a:   {there}");
    assert_eq!((&there["pending"], &there["blockers"][0]["name"]), (&json!(true), &json!("Release build")));
    assert_eq!((&here["may_restart"], &there["may_restart"]), (&json!(true), &json!(false)));
    there["may_restart"] = json!(true);
    assert_eq!(here, there, "the same said to both, but whether it's theirs to restart");

    // (a member who may not see its terminals is told there's one, not which)
    rule("shell", json!({"who": "nobody"}));
    assert_eq!(status(Some(&b))["blockers"], json!([{"kind": "terminal", "name": ""}]));
    assert_eq!(status(None)["blockers"], here["blockers"]);

    // (one nobody's at any more: nothing waits for it, and it's said that a restart ends it)
    let left = lab.ask("b", None, &json!({"op": "terminal", "req": 6, "title": "Index rebuild", "argv": ["/bin/sleep", "600"]})).unwrap();
    assert_eq!(left["op"], "terminal_opened", "{left}");
    lab.until(10, "left running", || status(None)["left"][0]["name"] == "Index rebuild");
    assert_eq!(status(None)["blockers"], here["blockers"]);
    assert_eq!(status(Some(&b))["left"], json!([{"kind": "terminal", "name": ""}]));

    let refused = force().unwrap();
    println!("forced by a, not let: {refused}");
    assert_eq!((&refused["op"], &refused["code"]), (&json!("error"), &json!("access_denied")), "{refused}");
    thread::sleep(Duration::from_secs(1));
    assert_eq!(status(None)["blockers"], here["blockers"], "what was running still is");

    rule("access_write", json!({"who": "chosen", "members": [a]}));
    assert_eq!(status(Some(&b))["may_restart"], true);
    let forced = force();
    println!("forced by a, let: {forced:?}");
    assert!(!matches!(&forced, Ok(got) if got["op"] == "error"), "{forced:?}");
    let mut rest = String::new();
    while terminal.read_line(&mut rest).expect("b went on running") > 0 {}
}

/// What a member is told of a host's pending restart unasked (hello, subscribe, what's pushed after) names no more than
/// restart_status does: with its terminals not the member's to see, that there's one, never which or what it runs.
#[test]
fn what_holds_a_restart_is_named_only_to_who_may_see_it() {
    const SECRET: [&str; 2] = ["Release build", "/bin/sleep 612"];
    let lab = Lab::new();
    lab.host("a", false);
    lab.host("b", false);
    lab.link("a", "b");
    let b = lab.id("b");
    let open = |host: &str| {
        let out = UnixStream::connect(lab.socket(host)).unwrap();
        out.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        BufReader::new(out)
    };
    let tell = |to: &mut BufReader<UnixStream>, msg: Value| writeln!(to.get_mut(), "{msg}").unwrap();
    // (the first line that says something of b's restart)
    let restart = |from: &mut BufReader<UnixStream>, now: &dyn Fn(&Value) -> bool| loop {
        let mut line = String::new();
        assert!(from.read_line(&mut line).expect("told in time") > 0, "the host hung up");
        let got: Value = serde_json::from_str(&line).unwrap();
        if now(&got["server"]["restart"]) {
            return (got["server"]["restart"].clone(), line);
        }
    };
    let rule = |who: &str| {
        let set = json!({"op": "access_set", "capability": "shell", "rule": {"who": who}, "req": 5});
        assert_ne!(lab.ask("b", None, &set).unwrap()["op"], "error");
    };
    let mut terminal = open("b");
    tell(&mut terminal, json!({"op": "terminal", "req": 1, "title": SECRET[0], "argv": ["/bin/sleep", "612"]}));
    terminal.read_line(&mut String::new()).unwrap();
    rule("nobody");

    // (a member's app and one on b itself, both listening as the restart's asked for)
    let (mut member, mut here) = (open("a"), open("b"));
    tell(&mut member, json!({"op": "relay", "to": b, "req": 0}));
    for head in [&mut member, &mut here] {
        tell(head, json!({"op": "subscribe", "req": 1}));
    }
    // (changes: as the phone and the desktop take them)
    let mut changes = open("a");
    tell(&mut changes, json!({"op": "relay", "to": b, "req": 0}));
    tell(&mut changes, json!({"op": "subscribe", "changes": true, "req": 1}));
    // (each answered before the restart's asked for, so what they're told of it next is pushed to them)
    for head in [&mut member, &mut here, &mut changes] {
        loop {
            let mut line = String::new();
            assert!(head.read_line(&mut line).expect("answered in time") > 0, "the host hung up");
            let got: Value = serde_json::from_str(&line).unwrap();
            if got["op"] == "sessions" {
                assert!(got["server"]["restart"].is_null(), "{line}");
                break;
            }
        }
    }
    assert_eq!(lab.ask("b", None, &json!({"op": "restart", "do": "free", "req": 2})).unwrap()["op"], "restart_pending");

    let hidden = json!([{"kind": "terminal", "name": ""}]);
    let pending = |r: &Value| r.is_object();
    for (what, head) in [("pushed", &mut member), ("pushed as changes", &mut changes)] {
        let (got, line) = restart(head, &pending);
        println!("{what} to a member not let: {got}");
        assert_eq!(got["blockers"], hidden, "{what}");
        assert!(SECRET.iter().all(|s| !line.contains(s)), "{what}: {line}");
    }
    assert_eq!(restart(&mut here, &pending).0["blockers"][0]["name"], SECRET[0], "an app on the host itself is told all");
    let hello = lab.ask("a", Some(&b), &json!({"op": "hello", "client": "tool", "version": 57, "req": 1})).unwrap();
    assert_eq!(hello["server"]["restart"]["blockers"], hidden, "hello");
    let listed = lab.ask("a", Some(&b), &json!({"op": "subscribe", "req": 1})).unwrap();
    assert_eq!(listed["server"]["restart"]["blockers"], hidden, "subscribe");
    let status = lab.ask("a", Some(&b), &json!({"op": "restart_status", "req": 3})).unwrap();
    assert_eq!(status["blockers"], hidden, "the same as it's told when it asks");

    // (let see them after all: told at once, by name)
    rule("everybody");
    let named = |r: &Value| r["blockers"][0]["name"] == SECRET[0];
    restart(&mut member, &named);
    restart(&mut changes, &named);
}

/// An ask revised through the mesh, its picture a file of the host's (BaudeInternal#771): it isn't read. (Raising one
/// for another host's chat is refused whatever's in it.)
#[test]
fn a_members_ask_shows_no_file_of_the_host() {
    let lab = Lab::new();
    lab.host("a", false);
    let (chat, state) = ("11111111-1111-4111-8111-111111111111", lab.home("b").join("state"));
    fs::create_dir_all(state.join("sessions")).unwrap();
    fs::set_permissions(&state, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    fs::write(state.join(format!("sessions/{chat}.json")), json!({"id": chat}).to_string()).unwrap();
    lab.host("b", false);
    lab.link("a", "b");
    let file = lab.home("b").join("dot.png");
    fs::write(&file, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x03\x08\x06\0\0\0").unwrap();
    let b = lab.id("b");
    let rule = json!({"op": "access_set", "capability": "manage_write", "rule": {"who": "chosen", "members": [lab.id("a")]}, "req": 5});
    assert_ne!(lab.ask("b", None, &rule).unwrap()["op"], "error");
    let raise = json!({"op": "inbox_raise", "req": 1, "session": chat, "body": "Which?", "buttons": [{"label": "OK"}]});
    // (by the chat's own tools, on b)
    let mut own = UnixStream::connect(lab.socket("b")).unwrap();
    own.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    writeln!(own, "{}\n{raise}", json!({"op": "hello", "client": "tool", "version": 57, "as": chat, "req": 0})).unwrap();
    let raised = BufReader::new(own).lines().map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap()).find(|got| got["req"] == 1).unwrap();
    assert_eq!(raised["op"], "inbox_raised", "{raised}");
    let refused = lab.ask("a", Some(&b), &raise).unwrap();
    assert_eq!(refused["code"], "access_denied", "{refused}");
    let revise = |picture: Value| {
        lab.ask("a", Some(&b), &json!({"op": "inbox_revise", "req": 1, "ask": raised["ask"], "pictures": [picture]})).unwrap()
    };
    let refused = revise(json!({"name": "dot.png", "path": file}));
    println!("{refused}");
    assert!(refused["op"] == "error" && refused["error"].as_str().unwrap().contains("dot.png"), "{refused}");
    assert!(!state.join("incoming").exists() && !state.join("inbox/pictures").exists());
    // (its bytes, which it has itself, it may give)
    let given = revise(json!({"name": "dot.png", "data": "iVBORw0KGgoAAAANSUhEUgAAAAIAAAADCAYAAAA="}));
    assert_eq!(given["op"], "inbox_raised", "{given}");
}

/// The host that keeps the Shared docs gone, another still there: the one that read them goes on showing its last copy,
/// to read only, and still does started again; never an empty notebook in their place, nor one begun beside them.
#[test]
fn shared_docs_stay_to_be_read_while_the_host_that_keeps_them_is_gone() {
    let lab = Lab::new();
    for name in ["a", "attic", "c"] {
        lab.host(name, false);
    }
    let docs = |host: &str, more: Value| {
        let mut ask = json!({"op": "bot_docs", "session": "shared", "req": 1});
        ask.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        lab.ask(host, None, &ask).unwrap()
    };
    let wrote = docs("attic", json!({"action": "write", "path": "Plans.md", "text": "Sow in March"}));
    assert_eq!(wrote["op"], "bot_docs", "{wrote}");
    lab.link("a", "attic");
    lab.link("a", "c");
    // (started again with its links known, it looks for the docs once they're up: with none, not for 5 min)
    lab.kill("a");
    lab.host("a", false);
    let copied = || docs("a", json!({"action": "read", "path": "Plans.md", "copy": true}));
    lab.until(60, "the docs read by a", || copied()["text"] == "Sow in March");
    let read_only = || {
        let got = copied();
        assert_eq!((&got["text"], &got["copy_of"]), (&json!("Sow in March"), &json!("attic")), "{got}");
        let refused = docs("a", json!({"action": "write", "path": "New.md", "text": "mine"}));
        assert_eq!(refused["op"], "error", "{refused}");
        assert!(refused["error"].as_str().unwrap().contains("attic keeps the Shared docs"), "{refused}");
    };
    read_only();
    // (an app that doesn't ask for a copy isn't given one for the notebook itself)
    assert_eq!(docs("a", json!({"action": "list"}))["copy_of"], Value::Null);
    lab.kill("attic");
    lab.kill("a");
    lab.host("a", false);
    lab.until(20, "a and c linked again", || lab.hops("a", "c") == Some(1));
    read_only();
    // (looked for again with c there, which has none: 20 s after it started)
    thread::sleep(Duration::from_secs(25));
    read_only();
    // (its keeper back, and what's changed there read)
    lab.host("attic", false);
    docs("attic", json!({"action": "write", "path": "Plans.md", "text": "Sow in April"}));
    lab.until(90, "the change read by a", || copied()["text"] == "Sow in April");
}
