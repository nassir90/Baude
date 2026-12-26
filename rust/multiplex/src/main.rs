//! Multiplex: Baude's terminal, a window of its own with tabs of terminals. Each is one a Bot can
//! find, read and type into with its terminal tools (through this process's socket, client_core::terminal::link),
//! its edges glowing while it does. Drawn by GPUI (alacritty_terminal).
//!
//!     multiplex [--cwd DIR] [--title TITLE] [--empty] [-- COMMAND ...]

use client_core::{app_list::LauncherCommand, startup::{VirtualDisplay, window_size}};
use std::{path::PathBuf, process::ExitCode};

#[cfg(feature = "gpui")]
mod gpui;

pub const APP_ID: &str = "dev.baude.Multiplex";

#[derive(Clone, Debug, Default)]
pub struct Launch {
    launcher: Option<LauncherCommand>,
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub title: Option<String>,
    /// No tab yet (a Bot's open makes its first): gone a minute on if none was asked for.
    pub empty: bool,
    pub theme: Option<PathBuf>,
    pub dark: bool,
    pub size: Option<(i32, i32)>,
    pub frontend: Option<String>,
    /// --snapshot PATH: the window's frame saved there once it's settled, then the app quits (the snapshot feature).
    pub snapshot: Option<PathBuf>,
}

impl Launch {
    fn parse() -> Result<Self, String> {
        let mut launch = Self { cwd: std::env::current_dir().unwrap_or_else(|_| client_core::terminal::pty::home()), ..Self::default() };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
            match arg.as_str() {
                flag if LauncherCommand::consume(flag, &mut launch.launcher)? => {}
                "--cwd" => {
                    let cwd = value()?;
                    let cwd = match cwd.strip_prefix("~") {
                        Some(rest) => client_core::terminal::pty::home().join(rest.trim_start_matches(std::path::is_separator)),
                        None => PathBuf::from(cwd),
                    };
                    launch.cwd = std::path::absolute(&cwd).unwrap_or(cwd);
                }
                "--title" => launch.title = Some(value()?),
                "--empty" => launch.empty = true,
                "--no-theme" => {
                    launch.theme = None;
                    // SAFETY: before any thread is started.
                    unsafe { std::env::set_var("BAUDE_NO_THEME", "1") };
                }
                "--theme" => launch.theme = Some(value()?.into()),
                "--dark" => launch.dark = true,
                "--frontend" => launch.frontend = Some(value()?),
                #[cfg(feature = "snapshot")]
                "--snapshot" => launch.snapshot = Some(frontend_gpui::snapshot::to(value()?)?),
                "--size" => launch.size = Some(window_size(&value()?)?),
                "-ApplePersistenceIgnoreState" => {
                    let _ = value();
                }
                "--" => {
                    launch.command.extend(args.by_ref());
                }
                "-h" | "--help" => {
                    println!(
                        "Multiplex, Baude's terminal\n\nmultiplex [--cwd DIR] [--title TITLE] [--empty] [--theme PKG] \
                         [--dark] [-- COMMAND ...]\n       multiplex --install | --uninstall\n\n{}",
                        LauncherCommand::help(),
                    );
                    std::process::exit(0);
                }
                other if other.starts_with("--") => return Err(format!("Unknown option {other}")),
                _ => {
                    launch.command.push(arg);
                    launch.command.extend(args.by_ref());
                }
            }
        }
        if launch.theme.is_none() {
            launch.theme = client_core::themes::picked();  // (Settings' theme, as every app draws in)
        }
        Ok(launch)
    }
}

fn main() -> ExitCode {
    let launch = match Launch::parse() {
        Ok(launch) => launch,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    if let Some(command) = launch.launcher {
        return command.exit_code("multiplex");
    }
    let display = VirtualDisplay { app: "Multiplex", mark: "MULTIPLEX_VIRTUAL_DISPLAY", screen: (1280, 800), always: false };
    if let Some(why) = display.start() {
        eprintln!("{why}");
        return ExitCode::FAILURE;
    }
    #[cfg(target_os = "linux")]
    client_core::startup::graphics_can_draw();
    if !launch.empty && launch.snapshot.is_none() {
        let argv = (!launch.command.is_empty()).then_some(launch.command.as_slice());
        if client_core::terminal::link::hand_over(argv, &launch.cwd, launch.title.as_deref()) {
            return ExitCode::SUCCESS;
        }
    }
    // (GPUI is the one frontend; --frontend gpui still taken, as launchers that name it pass it)
    let frontend = launch.frontend.clone().unwrap_or_else(|| "gpui".into());
    match frontend.as_str() {
        #[cfg(feature = "gpui")]
        "gpui" => gpui::run(launch),
        other => {
            eprintln!("Multiplex has no {other} frontend: GPUI is its one (cargo build --features gpui)");
            ExitCode::FAILURE
        }
    }
}
