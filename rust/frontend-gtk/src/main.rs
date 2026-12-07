//! GTK 4 desktop application.

#[cfg(feature = "gtk")]
mod app;
#[cfg(feature = "gtk")]
mod chat;
#[cfg(feature = "gtk")]
mod docs_pane;
#[cfg(feature = "gtk")]
mod host_ask;
#[cfg(feature = "gtk")]
mod page_editor;
#[cfg(feature = "gtk")]
mod review_bar;
#[cfg(feature = "gtk")]
mod side_panel;
#[cfg(feature = "gtk")]
mod sidebar;
#[cfg(feature = "gtk")]
mod style;
#[cfg(feature = "gtk")]
mod widgets;

#[cfg(feature = "gtk")]
fn main() -> std::process::ExitCode {
    // (Signal's reader's tools: Claude Code starts this binary as their MCP server, relaying to the window's Signal)
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--signal-mcp") && args.len() > 2 {
        client_core::side_panel::signal::reader::mcp_relay(std::path::Path::new(&args[2]));
        return std::process::ExitCode::SUCCESS;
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
