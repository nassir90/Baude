//! GTK 4 desktop application.

#[cfg(feature = "gtk")]
mod app;
#[cfg(feature = "gtk")]
mod chat;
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
