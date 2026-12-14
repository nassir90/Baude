//! Record, Baude's notebooks (record.py): a notebook per subject, each of pages of notes in Markdown drawn as they
//! read and saved as they're typed, [[linked]] to each other; the Claude Code chats on this machine read beside them,
//! their passages cited in the notes. Drawn by gtk-rs or GPUI.
//!
//!     record [--notebook NAME] [--chat TRANSCRIPT.jsonl] [--theme PKG | --no-theme] [--dark] [--frontend gtk|gpui]

use std::{path::PathBuf, process::ExitCode};

mod version;

#[cfg(feature = "gpui")]
mod gpui;
#[cfg(feature = "gtk")]
mod gtk;

pub use client_core::record::APP_ID;

#[derive(Clone, Debug, Default)]
pub struct Launch {
    /// The notebook to open, by name (else the one open last).
    pub notebook: Option<String>,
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
}

impl Launch {
    fn parse() -> Result<Self, String> {
        let mut launch = Self::default();
        let mut no_theme = false;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
            match arg.as_str() {
                "--notebook" => launch.notebook = Some(value()?),
                "--chat" => launch.chat = Some(value()?),
                "--host" => {
                    let _ = value()?; // (another host's notebooks: this machine's only, as yet)
                }
                "--no-theme" => {
                    no_theme = true;
                    // SAFETY: before any thread is started.
                    unsafe { std::env::set_var("BAUDE_NO_THEME", "1") };
                }
                "--theme" => launch.theme = Some(value()?.into()),
                "--snapshot" => launch.snapshot = Some(value()?.into()),
                "--scene" => launch.scene.push(value()?),
                "--dark" => launch.dark = true,
                "--frontend" => launch.frontend = Some(value()?),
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
                        "Record, Baude's notebooks\n\nrecord [--notebook NAME] [--theme PKG | --no-theme] [--dark] \
                         [--size WxH] [--frontend gtk|gpui]"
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

fn main() -> ExitCode {
    let launch = match Launch::parse() {
        Ok(launch) => launch,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    // (a Record's running here already: what this one was started for handed to it, as two would each save
    // records.json over the other's)
    let open = match (&launch.chat, &launch.notebook) {
        (Some(chat), _) => client_core::record_launch::Open::Chat(chat),
        (None, Some(notebook)) => client_core::record_launch::Open::Notebook { host: "", notebook },
        (None, None) => client_core::record_launch::Open::Nothing,
    };
    if client_core::record_launch::hand_over(open).is_some() {
        return ExitCode::SUCCESS;
    }
    let frontend = launch.frontend.clone().or_else(named_frontend).unwrap_or_else(|| {
        if cfg!(all(feature = "gtk", target_os = "linux")) || !cfg!(feature = "gpui") {
            "gtk".into()
        } else {
            "gpui".into()
        }
    });
    match frontend.as_str() {
        #[cfg(feature = "gtk")]
        "gtk" => {
            // (its own logo on the Dock, pre-Sayonara's, not the generic one; GPUI's set once its application's made)
            client_core::app_list::show_logo("record");
            gtk::run(launch)
        }
        #[cfg(feature = "gpui")]
        "gpui" => gpui::run(launch),
        other => {
            eprintln!(
                "Record wasn't built with the {other} frontend here (cargo build --features {other})"
            );
            ExitCode::FAILURE
        }
    }
}

/// The frontend this program's named for (record-gtk, record-gpui): the one it opens unless told otherwise.
fn named_frontend() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let stem = exe.file_stem()?.to_str()?.to_owned();
    let (_, frontend) = stem.rsplit_once('-')?;
    matches!(frontend, "gtk" | "gpui").then(|| frontend.to_owned())
}
