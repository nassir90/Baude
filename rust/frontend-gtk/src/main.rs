//! GTK 4 desktop application.

#[cfg(feature = "gtk")]
mod app;
#[cfg(feature = "gtk")]
mod pictures;
#[cfg(feature = "gtk")]
mod media;
#[cfg(feature = "gtk")]
mod lightbox;
#[cfg(feature = "gtk")]
mod layout;
#[cfg(feature = "gtk")]
mod filters;
#[cfg(feature = "gtk")]
mod ask;
#[cfg(feature = "gtk")]
mod attachtray;
#[cfg(feature = "gtk")]
mod chat;
#[cfg(feature = "gtk")]
mod chatselect;
#[cfg(feature = "gtk")]
mod corners;
#[cfg(feature = "gtk")]
mod feedback;
#[cfg(feature = "gtk")]
mod inbox;
#[cfg(feature = "gtk")]
mod meta;
#[cfg(feature = "gtk")]
mod metashell;
#[cfg(feature = "gtk")]
mod notify;
#[cfg(feature = "gtk")]
mod shared;
#[cfg(feature = "gtk")]
mod sidebar;
#[cfg(feature = "gtk")]
mod style;
#[cfg(feature = "gtk")]
mod widgets;

#[cfg(feature = "gtk")]
fn main() -> std::process::ExitCode {
    // (Meta's MCP server, as its Claude Code session runs it: its calls relayed to this app's socket)
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--meta-relay") {
        let Some(relay) = baude_mcp::relay::Relay::from_args(&args[2..]) else {
            eprintln!("--meta-relay NAME TITLE SAID SOCKET TOKEN");
            return std::process::ExitCode::FAILURE;
        };
        return match baude_mcp::relay::run(relay) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                std::process::ExitCode::FAILURE
            }
        };
    }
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
            include_str!("inbox.rs"),
            include_str!("meta.rs"),
            include_str!("metashell.rs"),
            include_str!("shared.rs"),
            include_str!("feedback.rs"),
            include_str!("notify.rs"),
            include_str!("ask.rs"),
            include_str!("attachtray.rs"),
            include_str!("lightbox.rs"),
            include_str!("media.rs"),
            include_str!("pictures.rs"),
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
