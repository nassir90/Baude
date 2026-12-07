//! GPUI desktop application.

#[cfg(feature = "gpui")]
mod assets;
#[cfg(feature = "gpui")]
mod shell;

#[cfg(feature = "gpui")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // (Meta's tools: the relay its agent runs, passing them to the window's socket)
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--meta-relay") {
        let Some(relay) = baude_mcp::relay::Relay::from_args(&args[2..]) else {
            return Err("--meta-relay NAME TITLE SAID SOCKET TOKEN".into());
        };
        baude_mcp::relay::run(relay)?;
        return Ok(());
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    shell::run()
}

#[cfg(not(feature = "gpui"))]
fn main() -> std::process::ExitCode {
    eprintln!("Build with --features gpui to run the Baude desktop.");
    std::process::ExitCode::FAILURE
}
