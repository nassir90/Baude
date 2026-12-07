//! GTK 4 desktop application.

#[cfg(feature = "gtk")]
mod app;
#[cfg(feature = "gtk")]
mod ask_card;
#[cfg(feature = "gtk")]
mod ask_media;
#[cfg(feature = "gtk")]
mod chat_select;
#[cfg(feature = "gtk")]
mod chat_chrome;
#[cfg(feature = "gtk")]
mod chrome_menus;
#[cfg(feature = "gtk")]
mod code_view;
#[cfg(feature = "gtk")]
mod composer;
#[cfg(feature = "gtk")]
mod glossary;
#[cfg(feature = "gtk")]
mod lightbox;
#[cfg(feature = "gtk")]
mod dialogs;
#[cfg(feature = "gtk")]
mod main_menu;
#[cfg(feature = "gtk")]
mod settings;
#[cfg(feature = "gtk")]
mod sidebar;
#[cfg(feature = "gtk")]
mod style;
#[cfg(feature = "gtk")]
mod transcript;
#[cfg(feature = "gtk")]
mod widgets;

#[cfg(feature = "gtk")]
fn main() -> std::process::ExitCode {
    use_packaged_gtk_data();
    app::run()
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
            include_str!("lightbox.rs"),
            include_str!("ask_card.rs"),
            include_str!("ask_media.rs"),
            include_str!("chat_select.rs"),
            include_str!("glossary.rs"),
            include_str!("code_view.rs"),
            include_str!("transcript.rs"),
            include_str!("sidebar.rs"),
            include_str!("widgets.rs"),
            include_str!("chat_chrome.rs"),
            include_str!("chrome_menus.rs"),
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
