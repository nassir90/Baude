//! A program run to its end, as Python's subprocess.run(capture_output=True, timeout=…, input=…): its output and
//! exit code, or `TimedOut` (its process killed) once the timeout's passed. Blocking: called off the runtime's thread.
#![allow(dead_code)] // (used as the area ports land)

use std::{
    io::{self, Write},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

pub(crate) struct Output {
    /// None: killed by a signal (Python's returncode is then -signal: `signal`).
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Output {
    /// Python's returncode: the exit code, or minus the signal that ended it.
    pub fn returncode(&self) -> i32 {
        self.code.unwrap_or_else(|| -self.signal.unwrap_or(0))
    }
}

/// What subprocess.TimeoutExpired says: "Command '[…]' timed out after N seconds".
pub(crate) fn timed_out(argv: &[String], timeout: Duration) -> io::Error {
    let listed: Vec<String> = argv.iter().map(|a| py_repr(a)).collect();
    let secs = timeout.as_secs_f64();
    let secs = if secs.fract() == 0.0 {
        format!("{}", secs as u64)
    } else {
        format!("{secs}")
    };
    io::Error::new(
        io::ErrorKind::TimedOut,
        format!(
            "Command '[{}]' timed out after {secs} seconds",
            listed.join(", ")
        ),
    )
}

/// Python's repr of a str: single quotes unless it has one and no double quote.
pub(crate) fn py_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Runs command (its stdout and stderr captured; stdin given input, or none) to its end, or till timeout.
pub(crate) fn run(
    command: &mut Command,
    input: Option<&[u8]>,
    timeout: Option<Duration>,
) -> io::Result<Output> {
    let argv: Vec<String> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let pid = child.id();
    if let Some(input) = input {
        let mut stdin = child.stdin.take().expect("piped stdin");
        let input = input.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let got = match timeout {
        Some(timeout) => match rx.recv_timeout(timeout) {
            Ok(got) => got,
            Err(_) => {
                // SAFETY: kill(2) on the child's pid, which is still ours (its wait hasn't returned).
                unsafe { libc::kill(pid as i32, libc::SIGKILL) };
                let _ = rx.recv();
                return Err(timed_out(&argv, timeout));
            }
        },
        None => rx.recv().map_err(io::Error::other)?,
    }?;
    use std::os::unix::process::ExitStatusExt;
    Ok(Output {
        code: got.status.code(),
        signal: got.status.signal(),
        stdout: got.stdout,
        stderr: got.stderr,
    })
}
