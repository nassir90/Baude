//! Baude host daemon entry point.

fn main() -> std::process::ExitCode {
    eprintln!(
        "Baude Rust daemon is under development (wire version {}).",
        daemon_core::wire::constants::VERSION
    );
    std::process::ExitCode::FAILURE
}
