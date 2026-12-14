//! GTK 4 desktop application.

#[cfg(feature = "gtk")]
fn main() -> std::process::ExitCode {
    // (a panic anywhere, a task's too, kept in <state>/baude/baude-panics.log and sent to Telemetry → Errors)
    client_core::crash::install("baude");
    // (the commands in ~/.local/bin written again from this app's programs as it starts: Emission and the others
    // always found, never said not to be installed; pre-Sayonara's bins.refresh)
    std::thread::spawn(|| {
        if let Err(e) = client_core::app_list::refresh_bins() {
            eprintln!("baude: the commands in ~/.local/bin weren't written: {e}");
        }
    });
    baude_voice::init_tls();
    if let Some(code) = baude_voice::dependencies::install_command() {
        std::process::exit(code);
    }
    // (Signal's reader's tools: Claude Code starts this binary as their MCP server, relaying to the window's Signal)
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--signal-mcp") && args.len() > 2 {
        client_core::side_panel::signal::reader::mcp_relay(std::path::Path::new(&args[2]));
        return std::process::ExitCode::SUCCESS;
    }
    use_packaged_gtk_data();
    // (before GTK: "monospace" the code font, the bundled fonts found: fontsetup.setup, as Python's start did; without
    // it macOS drew code in the system's proportional font)
    {
        use client_core::prefs::GeneralSettings;
        let font = client_core::state::Settings::load_default()
            .map(|s| s.code_font())
            .unwrap_or_else(|_| client_core::prefs::DEFAULT_CODE_FONT.to_owned());
        client_core::fonts::setup_fontconfig(&font);
    }
    frontend_gtk::run()
}

/// A macOS package carries GTK's data (GSettings schemas, icon themes) in Contents/Resources/share, which GTK doesn't
/// look in by itself (rust/packaging/macos-gtk-runtime.sh). On Windows GTK finds the package's ..\share already.
#[cfg(feature = "gtk")]
fn use_packaged_gtk_data() {
    let Some(share) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("../Resources/share")))
        .filter(|share| share.join("glib-2.0/schemas/gschemas.compiled").is_file())
    else {
        return;
    };
    // SAFETY: the first thing main does, before any other thread starts.
    unsafe {
        std::env::set_var("GSETTINGS_SCHEMA_DIR", share.join("glib-2.0/schemas"));
        std::env::set_var("XDG_DATA_DIRS", share);
    }
}

#[cfg(not(feature = "gtk"))]
fn main() -> std::process::ExitCode {
    eprintln!("Build Baude with --features gtk.");
    std::process::ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    /// Every say("group.key") the frontend makes is a message schema/copy has (a missing one stops it, debug builds).
    #[test]
    fn says_only_known_messages() {
        let sources = [
            include_str!("app.rs"),
            include_str!("chat.rs"),
            include_str!("sidebar.rs"),
            include_str!("widgets.rs"),
            include_str!("side_panel/mod.rs"),
            include_str!("side_panel/artifacts.rs"),
            include_str!("side_panel/browser.rs"),
            include_str!("side_panel/files.rs"),
            include_str!("side_panel/views.rs"),
            include_str!("side_panel/git.rs"),
            include_str!("side_panel/memory.rs"),
            include_str!("side_panel/processes.rs"),
            include_str!("side_panel/side_questions.rs"),
            include_str!("side_panel/signal.rs"),
            include_str!("side_panel/subagents.rs"),
            include_str!("side_panel/tasks.rs"),
            include_str!("side_panel/widgets.rs"),
            include_str!("dialogs.rs"),
            include_str!("main_menu.rs"),
            include_str!("settings/mod.rs"),
            include_str!("settings/subscriptions.rs"),
            include_str!("settings/deps.rs"),
            include_str!("settings/telemetry.rs"),
            include_str!("settings/access.rs"),
            include_str!("settings/hosts_filter.rs"),
        ];
        let mut seen = 0;
        for source in sources {
            for piece in source.split("say(\"").skip(1) {
                let key = &piece[..piece.find('"').unwrap()];
                assert!(
                    client_core::copy::has(key),
                    "no message {key} in schema/copy"
                );
                seen += 1;
            }
        }
        assert!(seen > 10);
    }
}
