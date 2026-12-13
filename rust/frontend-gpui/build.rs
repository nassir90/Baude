// Development runs launch the executable without the packaged app's Info.plist.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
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
