//! Baude host daemon entry point.

use std::{
    env, io, os::unix::process::CommandExt, path::PathBuf, process::ExitCode, time::Duration,
};

use daemon_core::{Options, connect, runtime_dir, serve};

fn main() -> ExitCode {
    // (started as pi-claude, a link to this binary: local models' chats; one binary, so an update updates both)
    if env::args_os()
        .next()
        .and_then(|a| {
            std::path::Path::new(&a)
                .file_name()
                .map(|n| n == "pi-claude")
        })
        .unwrap_or(false)
    {
        return daemon_core::piclaude::main();
    }
    // (a chat's tool servers: chat-tools, mesh-tools, emission-tools, multiplex-tools; no runtime, no daemon)
    let args: Vec<String> = env::args().skip(1).collect();
    if let Some(code) = daemon_core::tools::run(&args) {
        return ExitCode::from(code as u8);
    }
    if let Some(path) = daemon_core::widened_path() {
        // SAFETY: no other thread is running yet; the runtime starts below.
        unsafe { env::set_var("PATH", path) };
    }
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .and_then(|runtime| runtime.block_on(run()));
    if let Err(error) = result {
        eprintln!("baude-headless: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

async fn run() -> io::Result<()> {
    let mut args = env::args().skip(1).peekable();
    // (as Python's baude-headless takes them: `[--auto-update] connect`, for ssh)
    let mut auto_update = false;
    if args.peek().is_some_and(|s| s == "--auto-update") {
        let mut rest = env::args().skip(2);
        if rest.next().is_some_and(|s| s == "connect") {
            args.next();
            auto_update = true;
        }
    }
    match args.peek().map(String::as_str) {
        Some("socket") => {
            println!("{}", runtime_dir().join("host.sock").display());
            return Ok(());
        }
        Some("connect") => {
            rolled_back(false)?;
            return connect(&runtime_dir().join("host.sock"), auto_update).await;
        }
        Some("--version") => {
            println!(
                "baude-daemon {} ({}, {})",
                daemon_core::install::RELEASE.unwrap_or(env!("CARGO_PKG_VERSION")),
                daemon_core::install::COMMIT
                    .map_or("a checkout's build", |c| &c[..12.min(c.len())]),
                daemon_core::install::TARGET,
            );
            return Ok(());
        }
        Some("install") => {
            let rest: Vec<String> = args.skip(1).collect();
            println!("{}", daemon_core::install::install(&rest)?);
            return Ok(());
        }
        Some("fix") => {
            // (one round of a feedback's fix: Feedback's Fix, started by the host as a process of its own)
            let rest: Vec<String> = args.skip(1).collect();
            let reply = rest
                .iter()
                .find_map(|a| a.strip_prefix("--reply="))
                .map(str::to_owned);
            let Some(key) = rest.iter().find(|a| !a.starts_with("--")) else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "usage: baude-daemon fix KEY [--reply=TEXT]",
                ));
            };
            let checkout = env::current_dir()?;
            std::process::exit(daemon_core::fixes::round(&checkout, key, reply.as_deref()));
        }
        Some("oneshot") => {
            // (one chat, started or carried on, its claude's lines streamed: the baude-oneshot command)
            let rest: Vec<String> = args.skip(1).collect();
            std::process::exit(daemon_core::oneshot::run(&rest).await);
        }
        Some(command) if daemon_core::cli::COMMANDS.contains(&command) => {
            // (a host's chats and the mesh, from a terminal: daemon_core::cli)
            let command = command.to_owned();
            let rest: Vec<String> = args.skip(1).collect();
            return daemon_core::cli::run(&command, &rest).await;
        }
        Some("mcp-relay") => {
            // (an agent run here's MCP server, relayed to its caller: agentproxy's --mcp-config names this)
            let rest: Vec<String> = args.skip(1).collect();
            let [flag, socket, run, name, token] = rest.as_slice() else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "usage: baude-daemon mcp-relay --socket PATH RUN NAME TOKEN",
                ));
            };
            if flag != "--socket" {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "mcp-relay: --socket PATH first",
                ));
            }
            return daemon_core::mcp_relay(std::path::Path::new(socket), run, name, token).await;
        }
        Some("uninstall") => {
            println!("{}", daemon_core::install::uninstall()?);
            return Ok(());
        }
        Some("quit") => {
            // (--socket picks the host; anything else refused, so a mistyped quit never stops this machine's own)
            let rest: Vec<String> = args.skip(1).collect();
            let socket = match rest
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .as_slice()
            {
                [] => runtime_dir().join("host.sock"),
                ["--socket", path] => PathBuf::from(path),
                [one] if one.starts_with("--socket=") => PathBuf::from(&one["--socket=".len()..]),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("quit takes only --socket PATH, not: {}", rest.join(" ")),
                    ));
                }
            };
            return quit(&socket).await;
        }
        Some("serve") => {
            args.next();
        }
        _ => {}
    }
    rolled_back(true)?;
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(a, b)| (a, Some(b)));
        let mut value = || {
            inline
                .map(str::to_owned)
                .or_else(|| args.next())
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, format!("{flag} needs a value"))
                })
        };
        match flag {
            "--state" => options.state = PathBuf::from(value()?),
            "--socket" => options.socket = PathBuf::from(value()?),
            "--name" => options.name = Some(value()?),
            "--group" => options.group = Some(value()?),
            "--idle-minutes" => options.idle = duration(&value()?, 60.0)?,
            "--exit-after-hours" => options.exit = duration(&value()?, 3600.0)?,
            "--auto-update" => options.auto_update = true,
            "--follow-checkout" => options.follow_checkout = true,
            "--no-menu-bar" | "--advertise" | "--no-advertise" => {}
            "--help" | "-h" => {
                println!(
                    "Usage: baude-daemon [serve|socket|connect|quit|install|uninstall|--version] [--state DIR] [--socket PATH] [--name NAME] [--group NAME] [--idle-minutes N] [--exit-after-hours N]"
                );
                return Ok(());
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unrecognized argument: {arg}"),
                ));
            }
        }
    }
    if serve(options).await? {
        // (the binary an update built, else this one: daemon_core::restart_exe)
        let exe = match daemon_core::restart_exe() {
            Some(exe) => exe,
            None => env::current_exe()?,
        };
        let failed = std::process::Command::new(&exe)
            .args(env::args_os().skip(1))
            .exec();
        // (a release that won't start after all: the one it replaced put back and started)
        if daemon_core::restart_exe().is_some()
            && daemon_core::install::follows_site()
            && let Some(back) = daemon_core::release::roll_back()
        {
            eprintln!(
                "baude-daemon: couldn't start {} ({failed}): rolled back to the binary it replaced",
                exe.display()
            );
            return Err(std::process::Command::new(back)
                .args(env::args_os().skip(1))
                .exec());
        }
        return Err(failed);
    }
    Ok(())
}

/// An update that didn't stay up rolled back at this start (daemon_core::release::at_start): the binary it replaced
/// started in this one's place, with these arguments. Otherwise nothing.
fn rolled_back(serving: bool) -> io::Result<()> {
    match daemon_core::release::at_start(serving) {
        Some(back) => Err(std::process::Command::new(back)
            .args(env::args_os().skip(1))
            .exec()),
        None => Ok(()),
    }
}

/// `quit`: this machine's host process stopped (its sessions kept), as Python's baude-headless quit does.
async fn quit(socket: &std::path::Path) -> io::Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let Ok(mut stream) = tokio::net::UnixStream::connect(socket).await else {
        println!("no host process is running here");
        return Ok(());
    };
    stream
        .write_all(b"{\"op\": \"quit\", \"req\": 1}\n")
        .await?;
    // (its reply to req 1, or the connection closed as it stops; what it sends first, its hello, passed over)
    let mut lines = BufReader::new(stream).lines();
    let answer = tokio::time::timeout(Duration::from_secs(10), async {
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            if msg["req"] == 1 {
                return Some(msg);
            }
        }
        None
    })
    .await;
    match answer {
        Ok(Some(msg)) if msg["op"] == "error" || !msg["error"].is_null() => {
            let said = msg["error"].as_str().unwrap_or("it refused");
            eprintln!("the host process here didn't stop: {said}");
            std::process::exit(1);
        }
        Ok(_) => println!("the host process here is stopping (its chats are kept)"),
        Err(_) => {
            eprintln!("asked the host process here to stop: it didn't answer in 10 s");
            std::process::exit(1);
        }
    }
    Ok(())
}

fn duration(value: &str, unit: f64) -> io::Result<Duration> {
    value
        .parse::<f64>()
        .ok()
        .and_then(|n| Duration::try_from_secs_f64(n * unit).ok())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid duration: {value}"),
            )
        })
}
