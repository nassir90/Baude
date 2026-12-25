//! Record, Baude's notebooks: a notebook per subject, each of pages of notes in Markdown drawn as they
//! read and saved as they're typed, [[linked]] to each other; the Claude Code chats on this machine read beside them,
//! their passages cited in the notes. Drawn by GPUI.
//!
//!     record [--host HOST] [--notebook NAME_OR_ID] [--chat TRANSCRIPT.jsonl] [--theme PKG | --no-theme] [--dark]

use client_core::{app_list::LauncherCommand, startup::window_size};
use std::{path::PathBuf, process::ExitCode};

mod version;

#[cfg(feature = "gpui")]
mod gpui;

pub use client_core::record::APP_ID;

#[derive(Clone, Debug, Default)]
pub struct Launch {
    launcher: Option<LauncherCommand>,
    previous_build: Option<String>,
    /// The notebook to open, by name (else the one open last).
    pub notebook: Option<String>,
    pub host: Option<String>,
    /// A Claude Code chat's transcript (.jsonl) to read, in a tab.
    pub chat: Option<String>,
    pub theme: Option<PathBuf>,
    pub dark: bool,
    pub size: Option<(i32, i32)>,
    pub frontend: Option<String>,
    /// --snapshot PATH: the window's frame saved there once it's settled, then the app quits (the snapshot feature).
    pub snapshot: Option<PathBuf>,
    /// --scene NAME (again for more): terminal[:TEXT], ☰ → Terminal opened, TEXT typed with Enter.
    pub scene: Vec<String>,
    /// The window a restart kept, to come back as it was.
    pub kept: Option<client_core::record::kept_window::KeptWindow>,
}

impl Launch {
    /// A scene's or a picture's run: nothing of it is told to the desktop.
    pub(crate) fn still(&self) -> bool {
        self.snapshot.is_some() || !self.scene.is_empty()
    }

    fn parse() -> Result<Self, String> {
        let mut launch = Self::default();
        let mut no_theme = false;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
            match arg.as_str() {
                flag if LauncherCommand::consume(flag, &mut launch.launcher)? => {}
                "--notebook" => launch.notebook = Some(value()?),
                "--chat" => launch.chat = Some(value()?),
                "--host" => launch.host = Some(value()?),
                "--no-theme" => {
                    no_theme = true;
                    // SAFETY: before any thread is started.
                    unsafe { std::env::set_var("BAUDE_NO_THEME", "1") };
                }
                "--theme" => launch.theme = Some(value()?.into()),
                "--snapshot" => launch.snapshot = Some(frontend_gpui::snapshot::to(value()?)?),
                "--scene" => launch.scene.push(value()?),
                "--dark" => launch.dark = true,
                "--frontend" => launch.frontend = Some(value()?),
                "--size" => launch.size = Some(window_size(&value()?)?),
                "-ApplePersistenceIgnoreState" => {
                    let _ = value();
                }
                "-h" | "--help" => {
                    println!(
                        "Record, Baude's notebooks\n\nrecord [--host HOST] [--notebook NAME_OR_ID] [--theme PKG | --no-theme] [--dark] \
                         [--size WxH]\n       record --install | --uninstall\n\n{}",
                        LauncherCommand::help(),
                    );
                    std::process::exit(0);
                }
                other => return Err(format!("Unknown option {other}")),
            }
        }
        if launch.theme.is_none() && !no_theme {
            launch.theme = client_core::themes::picked(); // (Settings' theme, as every app draws in)
        }
        Ok(launch)
    }
}

const PREVIOUS_BUILD: &str = "BAUDE_RECORD_PREVIOUS_BUILD";

fn main() -> ExitCode {
    let previous_build = std::env::var(PREVIOUS_BUILD).ok();
    // SAFETY: startup is still single threaded. Children must not inherit a restart.
    unsafe { std::env::remove_var(PREVIOUS_BUILD) };
    let mut launch = match Launch::parse() {
        Ok(launch) => launch,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    launch.previous_build = previous_build;
    // (where it was, whatever it was first started for)
    if let Some(kept) = client_core::restart::take_named::<client_core::record::kept_window::KeptWindow>() {
        (launch.host, launch.notebook, launch.chat) = (Some(kept.host.clone()), kept.notebook.clone(), None);
        launch.kept = Some(kept);
    }
    baude_children::inherited();
    if let Some(command) = launch.launcher {
        return command.exit_code("record");
    }
    #[cfg(target_os = "linux")]
    client_core::startup::graphics_can_draw();
    // (a Record's running here already: what this one was started for handed to it, as two would each save
    // records.json over the other's)
    let open = match (&launch.chat, &launch.notebook) {
        (Some(chat), _) => client_core::record_launch::Open::Chat(chat),
        (None, Some(notebook)) => client_core::record_launch::Open::Notebook { host: launch.host.as_deref().unwrap_or_default(), notebook },
        (None, None) => client_core::record_launch::Open::Nothing,
    };
    if launch.snapshot.is_some()
        && (client_core::record_launch::running() || matches!(client_core::record::listen::take_place(), Ok(false)))
    {
        eprintln!("--snapshot: Record is open here: close it first, or give this run a home of its own.");
        return ExitCode::FAILURE;
    }
    match client_core::record_launch::place_or_hand_over(open, client_core::record_launch::ANSWERS_WITHIN) {
        client_core::record_launch::Start::Here => {}
        client_core::record_launch::Start::Handed => return ExitCode::SUCCESS,
        client_core::record_launch::Start::NoAnswer => {
            eprintln!("Another Record is running here and didn't answer: close it first.");
            return ExitCode::FAILURE;
        }
    }
    // (GPUI is the one frontend; --frontend gpui still taken, as launchers that name it pass it)
    let frontend = launch.frontend.clone().unwrap_or_else(|| "gpui".into());
    match frontend.as_str() {
        #[cfg(feature = "gpui")]
        "gpui" => gpui::run(launch),
        other => {
            eprintln!("Record has no {other} frontend: GPUI is its one (cargo build --features gpui)");
            ExitCode::FAILURE
        }
    }
}
