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

/// What this build is (app_update.rs reads it, BaudeInternal#701), always embedded: a release's (BAUDE_RELEASE 0.1.N,
/// set by CI: BAUDE_BUILT_RELEASE) and its commit (BAUDE_COMMIT, CI's), or, built in a checkout, its commit, whether it
/// had uncommitted changes as it was built, and its folder (BAUDE_BUILT_COMMIT, BAUDE_BUILT_DIRTY,
/// BAUDE_BUILT_CHECKOUT); and when its commit was made (BAUDE_BUILT_AT, seconds). Built again as the checkout's HEAD
/// moves (a pull, a commit, a checkout). commits.txt: a release's commits, newest first, empty in any other build.
fn built_from() {
    println!("cargo:rerun-if-env-changed=BAUDE_RELEASE");
    println!("cargo:rerun-if-env-changed=BAUDE_COMMIT");
    let given = |name: &str| env::var(name).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(args).current_dir(env!("CARGO_MANIFEST_DIR")).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    // (a release's only as main's are named, 0.1.N; any other (a -dev build's) built as the checkout it's in)
    let release = given("BAUDE_RELEASE").filter(|r| r.strip_prefix("0.1.").is_some_and(|n| n.parse::<u64>().is_ok()));
    if let Some(release) = &release {
        println!("cargo:rustc-env=BAUDE_BUILT_RELEASE={release}");
    }
    let commits = |log: String| fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("commits.txt"), log).unwrap();
    commits(String::new());
    let Some(commit) = given("BAUDE_COMMIT").or_else(|| git(&["rev-parse", "HEAD"]).filter(|c| !c.is_empty())) else {
        return;
    };
    println!("cargo:rustc-env=BAUDE_BUILT_COMMIT={commit}");
    if let Some(at) = git(&["log", "-1", "--format=%ct", &commit]).filter(|a| a.parse::<i64>().is_ok()) {
        println!("cargo:rustc-env=BAUDE_BUILT_AT={at}");
    }
    if release.is_some() {
        // (a release has no checkout to ask: its history goes with it, as the phone's does, for Changelog)
        commits(git(&["log", "--format=%h%x1f%ct%x1f%p%x1f%s", &commit]).unwrap_or_default());
        return;
    }
    let (Some(top), Some(dir)) = (
        git(&["rev-parse", "--show-toplevel"]).filter(|t| !t.is_empty()),
        git(&["rev-parse", "--absolute-git-dir"]).filter(|d| !d.is_empty()),
    ) else {
        return;
    };
    println!("cargo:rustc-env=BAUDE_BUILT_CHECKOUT={top}");
    // (as it was when this was built: what's changed since without a commit isn't watched, or every edit rebuilt it)
    let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    println!("cargo:rustc-env=BAUDE_BUILT_DIRTY={}", if dirty { "1" } else { "0" });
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
