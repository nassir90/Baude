//! GPUI desktop application.

#[cfg(feature = "gpui")]
mod assets;
#[cfg(feature = "gpui")]
mod shell;

#[cfg(feature = "gpui")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    shell::run()
}

#[cfg(not(feature = "gpui"))]
fn main() -> std::process::ExitCode {
    eprintln!("Build with --features gpui to run the Baude desktop.");
    std::process::ExitCode::FAILURE
}
