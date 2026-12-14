//! Multiplex: Baude's terminal, a window of its own with tabs of terminals (multiplex.py). Each is one a Bot can
//! find, read and type into with its terminal tools (through this process's socket, client_core::terminal::link),
//! its edges glowing while it does. Drawn by gtk-rs (VTE) or GPUI (alacritty_terminal).
//!
//!     multiplex [--cwd DIR] [--title TITLE] [--empty] [-- COMMAND ...]

use std::{path::PathBuf, process::ExitCode};

use client_core::copy::say;

#[cfg(feature = "gpui")]
mod gpui;
#[cfg(feature = "gtk")]
mod gtk;

pub const APP_ID: &str = "dev.baude.Multiplex";

#[derive(Clone, Debug, Default)]
pub struct Launch {
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub title: Option<String>,
    /// No tab yet (a Bot's open makes its first): gone a minute on if none was asked for.
    pub empty: bool,
    pub theme: Option<PathBuf>,
    pub dark: bool,
    pub size: Option<(i32, i32)>,
    pub frontend: Option<String>,
    /// --install (true) or --uninstall: done, and nothing else.
    pub install: Option<bool>,
}

impl Launch {
    fn parse() -> Result<Self, String> {
        let mut launch = Self { cwd: std::env::current_dir().unwrap_or_else(|_| client_core::terminal::pty::home()), ..Self::default() };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
            match arg.as_str() {
                "--cwd" => {
                    let cwd = value()?;
                    let cwd = match cwd.strip_prefix("~") {
                        Some(rest) => client_core::terminal::pty::home().join(rest.trim_start_matches('/')),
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
                "--install" | "--uninstall" => {
                    let adding = arg == "--install";
                    if launch.install.is_some_and(|had| had != adding) {
                        return Err("Use --install or --uninstall, not both".into());
                    }
                    launch.install = Some(adding);
                }
                "--size" => {
                    let size = value()?;
                    launch.size = size
                        .split_once('x')
                        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                        .filter(|(w, h): &(i32, i32)| *w > 0 && *h > 0);
                    if launch.size.is_none() {
                        return Err("Use --size WIDTHxHEIGHT".into());
                    }
                }
                "-ApplePersistenceIgnoreState" => {
                    let _ = value();
                }
                "--" => {
                    launch.command.extend(args.by_ref());
                }
                "-h" | "--help" => {
                    let where_ = install_place();
                    println!(
                        "Multiplex, Baude's terminal\n\nmultiplex [--cwd DIR] [--title TITLE] [--empty] [--theme PKG] \
                         [--dark] [--frontend gtk|gpui] [-- COMMAND ...]\n       multiplex --install | --uninstall\n\n  \
                         --install    {}\n  --uninstall  {}",
                        say("install.install_help", &[("where", where_.as_str().into())]),
                        say("install.uninstall_help", &[("where", where_.as_str().into())]),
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

/// Where --install puts the four apps, as the command line says it.
fn install_place() -> String {
    say(if cfg!(target_os = "macos") { "install.applications" } else { "install.application_menu" }, &[])
}

/// --install (true) or --uninstall: Baude, Record, Emission and Multiplex in the platform's list of apps, for this
/// user, together, or taken out (multiplex.py's); what was written or removed said. The exit code.
fn install(adding: bool) -> i32 {
    use client_core::{app_list, prefs::GeneralSettings};
    let done = if adding {
        let accent = client_core::state::Settings::load_default().ok().and_then(|s| s.accent().map(str::to_owned));
        app_list::install_all(accent.as_deref())
    } else {
        app_list::uninstall_all()
    };
    match done {
        Ok(paths) if paths.is_empty() && !adding => println!("{}", say("install.not_installed", &[])),
        Ok(paths) => {
            let key = if adding { "install.installed" } else { "install.removed" };
            for path in paths {
                println!("{}", say(key, &[("path", path.display().to_string().as_str().into())]));
            }
        }
        Err(error) => {
            eprintln!("multiplex: {error}");
            return 1;
        }
    }
    0
}

/// On Linux with no display, this run again under a virtual one of its own (xvfb-run), or why it can't be.
#[cfg(target_os = "linux")]
fn with_display() -> Option<String> {
    use std::os::unix::process::CommandExt;
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    if set("MULTIPLEX_VIRTUAL_DISPLAY") || set("DISPLAY") || set("WAYLAND_DISPLAY") {
        return None;
    }
    let Ok(me) = std::env::current_exe() else { return Some("Multiplex: no display".into()) };
    let error = std::process::Command::new("xvfb-run")
        .args(["--auto-servernum", "--server-args=-screen 0 1280x800x24"])
        .arg(me)
        .args(std::env::args_os().skip(1))
        .env("MULTIPLEX_VIRTUAL_DISPLAY", "1")
        .env("GDK_BACKEND", "x11")
        .exec();
    Some(format!("Multiplex needs a display, or xvfb-run to make one: {error}"))
}

#[cfg(not(target_os = "linux"))]
fn with_display() -> Option<String> {
    None
}

fn main() -> ExitCode {
    let launch = match Launch::parse() {
        Ok(launch) => launch,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    if let Some(adding) = launch.install {
        return ExitCode::from(install(adding) as u8);
    }
    if let Some(why) = with_display() {
        eprintln!("{why}");
        return ExitCode::FAILURE;
    }
    #[cfg(unix)]
    if !launch.empty {
        let argv = (!launch.command.is_empty()).then_some(launch.command.as_slice());
        if client_core::terminal::link::hand_over(argv, &launch.cwd, launch.title.as_deref()) {
            return ExitCode::SUCCESS;
        }
    }
    let frontend = launch.frontend.clone().or_else(named_frontend).unwrap_or_else(|| {
        if cfg!(all(feature = "gtk", target_os = "linux")) || !cfg!(feature = "gpui") { "gtk".into() } else { "gpui".into() }
    });
    match frontend.as_str() {
        #[cfg(feature = "gtk")]
        "gtk" => {
            // (its own logo on the Dock, pre-Sayonara's, not the generic one; GPUI's set once its application's made)
            client_core::app_list::show_logo("multiplex");
            gtk::run(launch)
        }
        #[cfg(feature = "gpui")]
        "gpui" => gpui::run(launch),
        other => {
            eprintln!("Multiplex wasn't built with the {other} frontend (cargo build --features {other})");
            ExitCode::FAILURE
        }
    }
}

/// The frontend this program's named for (multiplex-gtk, multiplex-gpui): the one it opens unless told otherwise.
fn named_frontend() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let stem = exe.file_stem()?.to_str()?.to_owned();
    let (_, frontend) = stem.rsplit_once('-')?;
    matches!(frontend, "gtk" | "gpui").then(|| frontend.to_owned())
}
