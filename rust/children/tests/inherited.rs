//! A program that replaces itself with children running and ended, as Baude restarting in place does.
#![cfg(unix)]
use std::{os::unix::process::CommandExt, process::{Command, Stdio}, time::Duration};

const AGAIN: &str = "BAUDE_CHILDREN_AGAIN";

/// This process's children that have ended and nobody's waited for.
fn ended() -> usize {
    let me = std::process::id().to_string();
    let out = Command::new("ps").args(["-axo", "ppid=,stat="]).output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once(char::is_whitespace).map(|_| l.split_whitespace().collect::<Vec<_>>()))
        .filter(|f| f.len() == 2 && f[0] == me && f[1].starts_with('Z'))
        .count()
}

/// Run as a child of its own (the exec replaces the whole test program), which says how many it counted.
#[test]
fn a_program_restarted_in_place_collects_what_it_was_left() {
    if std::env::var_os(AGAIN).is_some_and(|v| v == "2") {
        // (three ended as it was replaced, three end now, one's still going; and one of its own, whose status is its own)
        baude_children::inherited();
        let own = Command::new("sh").args(["-c", "exit 7"]).spawn().unwrap().wait().unwrap();
        assert_eq!(own.code(), Some(7));
        baude_children::leave(Command::new("true").spawn().unwrap());
        drop(baude_children::Kept::new(Command::new("sleep").arg("600").spawn().unwrap()));
        // (those ending at 2 s, then none left to collect; the one that goes on isn't waited for)
        std::thread::sleep(Duration::from_millis(2500));
        assert!((0..50).any(|_| ended() == 0 || { std::thread::sleep(Duration::from_millis(100)); false }), "{} left", ended());
        return;
    }
    let mut me = Command::new(std::env::current_exe().unwrap());
    me.args(["--exact", "a_program_restarted_in_place_collects_what_it_was_left"]);
    if std::env::var_os(AGAIN).is_some() {
        // (none holding this program's output open: the test waits for its end)
        let started: Vec<_> = ["0", "0", "0", "2", "2", "2", "60"].iter().map(|s| Command::new("sleep").arg(s).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()).collect();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!((started.len(), ended()), (7, 3));
        panic!("{}", me.env(AGAIN, "2").exec());
    }
    let out = me.env(AGAIN, "1").output().unwrap();
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}
