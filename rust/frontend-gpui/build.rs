fn main() {
    // (assets.rs has the whole folder: an icon put there or taken out builds it again)
    println!("cargo:rerun-if-changed=../../schema/icons");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    notifier();
    // Development runs launch the executable without the packaged app's Info.plist.
    let file = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("voice.plist");
    std::fs::write(&file, r#"<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>ie.mpts.baude.gpui</string>
<key>CFBundleName</key><string>Baude</string>
<key>NSMicrophoneUsageDescription</key><string>Talk to the assistant in the selected Baude chat.</string>
</dict></plist>"#).unwrap();
    println!(
        "cargo:rustc-link-arg-bin=frontend-gpui=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        file.display()
    );
}

/// The notifier (tools/notifier), compiled with the Swift of the Command Line Tools a Mac's build needs anyway: kept in
/// Baude's own program (notices/notifier.rs), so every build of it has one.
fn notifier() {
    let source = "../../tools/notifier/main.swift";
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={source}");
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        _ => "x86_64",
    };
    let program = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("notifier");
    let status = std::process::Command::new("xcrun")
        .args(["swiftc", "-O", "-target", &format!("{arch}-apple-macos13"), source, "-o"])
        .arg(program)
        .status()
        .expect("xcrun swiftc (xcode-select --install)");
    assert!(status.success(), "{source} didn't compile");
}
