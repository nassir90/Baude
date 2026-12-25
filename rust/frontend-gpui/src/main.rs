//! GPUI desktop application.

#[cfg(feature = "gpui")]
mod assets;
#[cfg(feature = "gpui")]
mod shell;

#[cfg(feature = "gpui")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    client_core::app_start::watch();
    baude_children::inherited();
    baude_voice::init_tls();
    if let Some(code) = baude_voice::dependencies::install_command() {
        std::process::exit(code);
    }
    // (Signal's reader's tools: Claude Code starts this binary as their MCP server, relaying to the window's Signal)
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--signal-mcp") && args.len() > 2 {
        client_core::side_panel::signal::reader::mcp_relay(std::path::Path::new(&args[2]));
        return Ok(());
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    #[cfg(target_os = "linux")]
    client_core::startup::graphics_can_draw();
    shell::run()
}

#[cfg(not(feature = "gpui"))]
fn main() -> std::process::ExitCode {
    eprintln!("Build with --features gpui to run the Baude desktop.");
    std::process::ExitCode::FAILURE
}
