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
    page_scripts()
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
