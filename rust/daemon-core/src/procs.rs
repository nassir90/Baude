//! A program run to its end, as Python's subprocess.run(capture_output=True, timeout=…, input=…): its output and
//! exit code, or `TimedOut` (its process killed) once the timeout's passed. Blocking: called off the runtime's thread.
#![allow(dead_code)] // (used as the area ports land)

use std::{
    io::{self, Read, Write},
    process::{Child, Command, ExitStatus, Stdio},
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

/// Python's repr of a str.
pub(crate) fn py_repr(text: &str) -> String {
    baude_wire::request::repr(&serde_json::Value::String(text.to_owned()))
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

/// A run's end: its exit status, or killed at its timeout; its output (stdout and stderr together) all the same.
pub(crate) struct Merged {
    pub status: Option<ExitStatus>,
    pub output: Vec<u8>,
}

impl Merged {
    /// Python's returncode: the exit code, or minus the signal that ended it.
    pub fn returncode(&self) -> i32 {
        use std::os::unix::process::ExitStatusExt;
        self.status
            .map_or(-9, |s| s.code().unwrap_or_else(|| -s.signal().unwrap_or(0)))
    }
}

/// argv run with nothing on its stdin and its stdout and stderr in one pipe, read till it ends (status Some), or
/// killed once timeout's passed (status None) and read till then.
pub(crate) fn run_merged(argv: &[String], timeout: Duration) -> io::Result<Merged> {
    let (mut reader, writer) = io::pipe()?;
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let spawned = command.spawn();
    drop(command); // (the pipe's writing ends ours no more: its end read once the program's gone)
    let mut child: Child = spawned?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = reader.read_to_end(&mut out);
        let _ = tx.send(out);
    });
    match rx.recv_timeout(timeout) {
        Ok(output) => Ok(Merged {
            status: Some(child.wait()?),
            output,
        }),
        Err(_) => {
            let _ = child.kill();
            let output = rx.recv().unwrap_or_default();
            let _ = child.wait();
            Ok(Merged {
                status: None,
                output,
            })
        }
    }
}
