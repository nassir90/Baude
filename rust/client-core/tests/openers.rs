//! What an app opens elsewhere (a page, a file) is collected once its opener's ended (BaudeInternal#774). Its own
//! program: the PATH it puts a stand-in opener on is the whole process's.
#![cfg(unix)]
use std::{os::unix::fs::PermissionsExt, process::Command, time::Duration};

#[test]
fn whats_opened_elsewhere_leaves_no_ended_programs() {
    let dir = tempfile::tempdir().unwrap();
    let opened = dir.path().join("opened");
    for name in ["open", "xdg-open"] {
        let to = dir.path().join(name);
        std::fs::write(&to, format!("#!/bin/sh\necho \"$@\" >> '{}'\n", opened.display())).unwrap();
        std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // SAFETY: the only test of this program, before it starts any thread.
    unsafe { std::env::set_var("PATH", format!("{}:/usr/bin:/bin", dir.path().display())) };
    let file = opened.display().to_string();
    for _ in 0..5 {
        client_core::html_links::open_in_browser("https://example.com");
        client_core::side_panel::files::launch(&file, true);
        client_core::side_panel::files::launch(&file, false);
    }
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(std::fs::read_to_string(&opened).unwrap().lines().count(), 15);
    let out = Command::new("/bin/ps").args(["-axo", "ppid=,stat="]).output().unwrap();
    let me = std::process::id().to_string();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    let ended = said.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).filter(|f| f[0] == me && f[1].starts_with('Z'));
    assert_eq!(ended.count(), 0);
}
