//! Baude host daemon entry point.

use std::{
    env, io, os::unix::process::CommandExt, path::PathBuf, process::ExitCode, time::Duration,
};

use daemon_core::{Options, connect, runtime_dir, serve};

fn main() -> ExitCode {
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
    if args.peek().is_some_and(|s| s == "socket") {
        println!("{}", runtime_dir().join("host.sock").display());
        return Ok(());
    }
    if args.peek().is_some_and(|s| s == "connect") {
        return connect(&runtime_dir().join("host.sock")).await;
    }
    if args.peek().is_some_and(|s| s == "serve") {
        args.next();
    }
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
                    "Usage: baude-daemon [serve|socket|connect] [--state DIR] [--socket PATH] [--name NAME] [--group NAME] [--idle-minutes N] [--exit-after-hours N]"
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
        return Err(std::process::Command::new(exe)
            .args(env::args_os().skip(1))
            .exec());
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
