//! GTK 4 desktop application.

#[cfg(feature = "gtk")]
mod app;
#[cfg(feature = "gtk")]
mod chat;
#[cfg(feature = "gtk")]
mod databases;
#[cfg(feature = "gtk")]
mod dialogs;
#[cfg(feature = "gtk")]
mod fade;
#[cfg(feature = "gtk")]
mod main_menu;
#[cfg(feature = "gtk")]
mod resources;
#[cfg(feature = "gtk")]
mod settings;
#[cfg(feature = "gtk")]
mod sidebar;
#[cfg(feature = "gtk")]
mod style;
#[cfg(feature = "gtk")]
mod widgets;

#[cfg(feature = "gtk")]
fn main() -> std::process::ExitCode {
    app::run()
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
