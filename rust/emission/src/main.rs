//! Emission, Baude's browser (emission.py): tabs of pages on a profile of their own (its cookies and logins), which a
//! Bot's browser tools drive through the profile's socket. `emission [URL] [--profile NAME | --bot ID [--name NAME]
//! [--agent]] [--no-theme] [--frontend gtk|gpui]`.

use std::{path::PathBuf, process::ExitCode};

use client_core::emission::{
    address::HOME_PAGE,
    profiles::{
        DEFAULT, add_profile, bot_profile, clear_leftovers, hand_over, lock_profile, profiles,
    },
};

#[cfg(all(feature = "gtk", feature = "gpui", target_os = "linux"))]
compile_error!(
    "On Linux Emission's frontends are built one at a time (--features gtk, or --features gpui): wry's pages are \
     WebKitGTK on GTK 3, and GTK 4 won't start in a process that has GTK 3 in it"
);


#[cfg(all(feature = "gtk", any(target_os = "linux", target_os = "macos")))]
mod gtk;

#[derive(Clone, Debug, Default)]
pub struct Launch {
    pub url: Option<String>,
    pub profile: String,
    pub bot: Option<String>,
    pub name: Option<String>,
    /// For the Bot's tools: out of sight, gone when idle.
    pub agent: bool,
    pub theme: Option<PathBuf>,
    pub dark: bool,
    pub size: Option<(i32, i32)>,
    pub frontend: Option<String>,
    /// --snapshot PATH: the window's frame saved there once it's settled, then the app quits (the snapshot feature).
    pub snapshot: Option<PathBuf>,
}

impl Launch {
    fn parse() -> Result<Self, String> {
        let mut launch = Self {
            profile: DEFAULT.into(),
            ..Self::default()
        };
        let mut no_theme = false;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
            match arg.as_str() {
                "--profile" => launch.profile = value()?,
                "--bot" => launch.bot = Some(value()?),
                "--name" => launch.name = Some(value()?),
                "--agent" => launch.agent = true,
                "--no-theme" => {
                    no_theme = true;
                    // SAFETY: before any thread is started.
                    unsafe { std::env::set_var("BAUDE_NO_THEME", "1") };
                }
                "--theme" => launch.theme = Some(value()?.into()),
                "--dark" => launch.dark = true,
                "--frontend" => launch.frontend = Some(value()?),
                "--snapshot" => launch.snapshot = Some(value()?.into()),
                "--size" => {
                    launch.size = value()?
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
                "-h" | "--help" => {
                    println!(
                        "Emission, Baude's browser\n\nemission [URL] [--profile NAME] [--bot ID [--name NAME] [--agent]] \
                         [--no-theme] [--theme PKG] [--dark] [--frontend gtk|gpui]"
                    );
                    std::process::exit(0);
                }
                other if other.starts_with("--") => return Err(format!("Unknown option {other}")),
                _ if launch.url.is_none() => launch.url = Some(arg),
                _ => return Err(format!("One address at a time: {arg}")),
            }
        }
        if launch.agent && launch.bot.is_none() {
            return Err("--agent is for a Bot's Emission: --bot too".into());
        }
        if launch.profile.trim().is_empty() {
            return Err("a profile needs a name".into());
        }
        launch.profile = launch.profile.trim().to_string();
        if launch.theme.is_none() && !no_theme {
            launch.theme = client_core::themes::picked(); // (Settings' theme, as every app draws in)
        }
        Ok(launch)
    }
}

/// On Linux with no display (or, own, whatever there is: an agent's Emission isn't put on anyone's screen), this run
/// again under a virtual one of its own (xvfb-run), or why it can't be.
#[cfg(target_os = "linux")]
fn with_display(own: bool) -> Option<String> {
    use std::os::unix::process::CommandExt;
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    if set("EMISSION_VIRTUAL_DISPLAY") || (!own && (set("DISPLAY") || set("WAYLAND_DISPLAY"))) {
        return None;
    }
    let Ok(me) = std::env::current_exe() else {
        return Some("Emission: no display".into());
    };
    let (w, h) = client_core::emission::control::SCREEN;
    let error = std::process::Command::new("xvfb-run")
        .args([
            "--auto-servernum",
            &format!("--server-args=-screen 0 {w}x{h}x24"),
        ])
        .arg(me)
        .args(std::env::args_os().skip(1))
        .env("EMISSION_VIRTUAL_DISPLAY", "1")
        .env("GDK_BACKEND", "x11")
        .exec();
    Some(format!(
        "Emission needs a display, or xvfb-run to make one: {error}"
    ))
}

#[cfg(not(target_os = "linux"))]
fn with_display(_own: bool) -> Option<String> {
    None
}

fn main() -> ExitCode {
    let mut launch = match Launch::parse() {
        Ok(launch) => launch,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    if let Some(why) = with_display(launch.agent) {
        eprintln!("{why}");
        return ExitCode::FAILURE;
    }
    if let Some(bot) = &launch.bot {
        let pid = bot_profile(bot, launch.name.as_deref());
        launch.profile = profiles()
            .into_iter()
            .find(|p| p.id == pid)
            .map(|p| p.name)
            .unwrap_or(launch.profile);
        if launch.agent && !lock_profile(&pid) {
            return ExitCode::SUCCESS; // (another Emission has it already: the tools reach that one)
        }
    } else {
        let pid = add_profile(&launch.profile);
        clear_leftovers();
        #[cfg(unix)]
        if !lock_profile(&pid) {
            // (another Emission has the profile: what this one was for handed to it, never a second on it)
            if hand_over(
                &pid,
                &[launch.url.clone().unwrap_or_else(|| HOME_PAGE.into())],
            ) {
                println!(
                    "Opened in the Emission that has the profile “{}”.",
                    launch.profile
                );
                return ExitCode::SUCCESS;
            }
            eprintln!(
                "Another Emission has the profile “{}” and didn't answer: close it first.",
                launch.profile
            );
            return ExitCode::FAILURE;
        }
    }
    let frontend = launch.frontend.clone().or_else(named_frontend).unwrap_or_else(|| {
        if cfg!(all(feature = "gtk", any(target_os = "linux", target_os = "macos"))) || !cfg!(feature = "gpui") {
            "gtk".into()
        } else {
            "gpui".into()
        }
    });
    match frontend.as_str() {
        #[cfg(all(feature = "gtk", any(target_os = "linux", target_os = "macos")))]
        "gtk" => {
            // (its own logo on the Dock, pre-Sayonara's, not the generic one; GPUI's set once its application's made)
            client_core::app_list::show_logo("emission");
            gtk::run(launch)
        }
        #[cfg(feature = "gpui")]
        "gpui" => frontend_gpui::emission::run(frontend_gpui::emission::Launch {
            profile:launch.profile, url:launch.url, size:launch.size, theme:launch.theme,
            dark:launch.dark, agent:launch.agent, snapshot:launch.snapshot,
        }),
        other => {
            eprintln!(
                "Emission wasn't built with the {other} frontend here (cargo build --features {other})"
            );
            ExitCode::FAILURE
        }
    }
}

/// The frontend this program's named for (emission-gtk, emission-gpui): the one it opens unless told otherwise.
fn named_frontend() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let stem = exe.file_stem()?.to_str()?.to_owned();
    let (_, frontend) = stem.rsplit_once('-')?;
    matches!(frontend, "gtk" | "gpui").then(|| frontend.to_owned())
}
