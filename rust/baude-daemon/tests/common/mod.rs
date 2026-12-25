//! What tests of Baude's programs together share: each started in a home of its own, and ended with the test.

use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
};

pub struct Running(pub Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A program that keeps what it has in home.
pub fn at_home(program: &Path, home: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state-home"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("BAUDE_RUNTIME_DIR", home.join("run"))
        .env_remove("CLAUDE_CONFIG_DIR");
    command
}

/// A host process of home's, listening on socket, with what more is made of its command.
pub fn host(home: &Path, socket: &Path, more: impl FnOnce(&mut Command)) -> Running {
    let mut command = at_home(Path::new(env!("CARGO_BIN_EXE_baude-daemon")), home);
    command
        .args(["serve", "--name", "test", "--group", "test", "--state"])
        .arg(home.join("state"))
        .arg("--socket")
        .arg(socket)
        .env("BAUDE_SSH", "false")
        .stdout(Stdio::piped());
    more(&mut command);
    let mut child = command.spawn().unwrap();
    let mut banner = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut banner).unwrap();
    assert!(banner.contains("\"test\""), "{banner}");
    Running(child)
}
