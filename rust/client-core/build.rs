//! Embeds schema/copy: the words every app shows (`client_core::copy`); and Emission's page scripts,
//! schema/emission/*.js as the Android app's build reads them, so every browser runs the same script
//! (`client_core::emission::page`).

use std::{env, fs, path::Path};

fn main() -> std::io::Result<()> {
    let source = Path::new("../../schema/copy");
    println!("cargo:rerun-if-changed={}", source.display());
    let mut names = fs::read_dir(source)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<Result<Vec<_>, _>>()?;
    names.sort();
    let mut code = String::from("pub(crate) const GROUPS: &[(&str, &str)] = &[\n");
    for name in names {
        let name = name.to_string_lossy();
        if let Some(group) = name
            .strip_suffix(".json")
            .filter(|_| !name.starts_with('.'))
        {
            code.push_str(&format!(
                "({group:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../schema/copy/\", {name:?}))),\n"
            ));
        }
    }
    code.push_str("];\n");
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("copy.rs"),
        code,
    )?;
    built_from();
    page_scripts()
}

/// What this build is (app_update.rs reads it, BaudeInternal#701): a release's (BAUDE_RELEASE 0.1.N, set by CI), or,
/// built in a checkout, its commit and its folder (BAUDE_BUILT_COMMIT, BAUDE_BUILT_CHECKOUT): built again as its
/// HEAD moves (a pull, a commit, a checkout).
fn built_from() {
    println!("cargo:rerun-if-env-changed=BAUDE_RELEASE");
    println!("cargo:rerun-if-env-changed=BAUDE_COMMIT");
    if env::var_os("BAUDE_COMMIT").is_some_and(|c| !c.is_empty()) {
        return;
    }
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(args).current_dir(env!("CARGO_MANIFEST_DIR")).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|s| !s.is_empty())
    };
    let (Some(commit), Some(top), Some(dir)) = (
        git(&["rev-parse", "HEAD"]),
        git(&["rev-parse", "--show-toplevel"]),
        git(&["rev-parse", "--absolute-git-dir"]),
    ) else {
        return;
    };
    println!("cargo:rustc-env=BAUDE_BUILT_COMMIT={commit}");
    println!("cargo:rustc-env=BAUDE_BUILT_CHECKOUT={top}");
    // (HEAD's log moves with every commit, pull and checkout; a path that isn't there would build this every time)
    for file in ["HEAD", "logs/HEAD"] {
        let path = Path::new(&dir).join(file);
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

/// The page scripts every browser runs (schema/emission/*.js, the Android app's too), as Rust string constants.
fn page_scripts() -> std::io::Result<()> {
    let mut code = String::new();
    for (name, file) in [
        ("PAGE_JS", "page.js"),
        ("FRAME_RUN", "frame.js"),
        ("FRAME_PAGE", "frame-page.js"),
        ("RIGHT_CLICK_JS", "right-click.js"),
        ("REPL_RUN", "repl.js"),
    ] {
        let path = Path::new("../../schema/emission").join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let value = fs::read_to_string(&path)?;
        code.push_str(&format!("pub const {name}: &str = {value:?};\n"));
    }
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("page_scripts.rs"),
        code,
    )
}
