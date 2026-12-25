//! Emission, Baude's browser: tabs of pages on a profile of their own (its cookies and logins), which a
//! Bot's browser tools drive through the profile's socket. `emission [URL] [--profile NAME | --bot ID [--name NAME]
//! [--agent]] [--no-theme]`.

use client_core::{app_list::LauncherCommand, startup::{VirtualDisplay, window_size}};
use std::{path::PathBuf, process::ExitCode};

use client_core::emission::{
    address::HOME_PAGE,
    profiles::{
        DEFAULT, add_profile, bot_profile, clear_leftovers, hand_over, lock_profile, profiles,
    },
};


#[derive(Clone, Debug, Default)]
pub struct Launch {
    launcher: Option<LauncherCommand>,
    pub url: Option<String>,
    pub profile: String,
    pub bot: Option<String>,
    pub name: Option<String>,
    /// For the Bot's tools: out of sight, gone when idle.
    pub agent: bool,
    pub theme: Option<PathBuf>,
    /// The theme's Settings', not one given here.
    pub settings_theme: bool,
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
                flag if LauncherCommand::consume(flag, &mut launch.launcher)? => {}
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
                "--snapshot" => launch.snapshot = Some(frontend_gpui::snapshot::to(value()?)?),
                "--size" => launch.size = Some(window_size(&value()?)?),
                "-ApplePersistenceIgnoreState" => {
                    let _ = value();
                }
                "-h" | "--help" => {
                    println!(
                        "Emission, Baude's browser\n\nemission [URL] [--profile NAME] [--bot ID [--name NAME] [--agent]] \
                         [--no-theme] [--theme PKG] [--dark]\n       emission --install | --uninstall\n\n{}",
                        LauncherCommand::help(),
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
            launch.settings_theme = true;
            launch.theme = client_core::themes::picked(); // (Settings' theme, as every app draws in)
        }
        Ok(launch)
    }
}

fn main() -> ExitCode {
    let mut launch = match Launch::parse() {
        Ok(launch) => launch,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    if let Some(command) = launch.launcher {
        return command.exit_code("emission");
    }
    // (an agent's isn't put on anyone's screen)
    let (w, h) = client_core::emission::control::SCREEN;
    let display = VirtualDisplay { app: "Emission", mark: "EMISSION_VIRTUAL_DISPLAY", screen: (w as u32, h as u32), always: launch.agent };
    if let Some(why) = display.start() {
        eprintln!("{why}");
        return ExitCode::FAILURE;
    }
    #[cfg(target_os = "linux")]
    client_core::startup::graphics_can_draw();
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
    // (GPUI is the one frontend; --frontend gpui still taken, as launchers that name it pass it)
    let frontend = launch.frontend.clone().unwrap_or_else(|| "gpui".into());
    match frontend.as_str() {
        #[cfg(feature = "gpui")]
        "gpui" => frontend_gpui::emission::run(frontend_gpui::emission::Launch {
            profile:launch.profile, url:launch.url, size:launch.size, theme:launch.theme,
            settings_theme:launch.settings_theme,
            dark:launch.dark, agent:launch.agent, snapshot:launch.snapshot,
        }),
        other => {
            eprintln!("Emission has no {other} frontend: GPUI is its one (cargo build --features gpui)");
            ExitCode::FAILURE
        }
    }
}
