//! Embeds schema/copy: the words every app shows (`client_core::copy`); and Emission's page scripts, read out of
//! emissioncontrol.py as the Android app's build reads them, so every browser runs the same script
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

/// emissioncontrol.py's PAGE_JS, FRAME_RUN, FRAME_PAGE, RIGHT_CLICK_JS and REPL_RUN, as Rust string constants.
fn page_scripts() -> std::io::Result<()> {
    let source = Path::new("../../emissioncontrol.py");
    println!("cargo:rerun-if-changed={}", source.display());
    let text = fs::read_to_string(source)?;
    let mut code = String::new();
    for name in [
        "PAGE_JS",
        "FRAME_RUN",
        "FRAME_PAGE",
        "RIGHT_CLICK_JS",
        "REPL_RUN",
    ] {
        let (raw, start) = [
            (true, format!("\n{name} = r\"\"\"")),
            (false, format!("\n{name} = \"\"\"")),
        ]
        .into_iter()
        .find_map(|(raw, head)| text.find(&head).map(|at| (raw, at + head.len())))
        .unwrap_or_else(|| panic!("emissioncontrol.py has no {name}"));
        let end = start + text[start..].find("\"\"\"").expect("its end");
        let body = &text[start..end];
        let value = if raw {
            body.to_string()
        } else {
            unescape(body)
        };
        code.push_str(&format!("pub const {name}: &str = {value:?};\n"));
    }
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("page_scripts.rs"),
        code,
    )
}

/// A Python string's escapes (those the scripts use) undone.
fn unescape(body: &str) -> String {
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some('\'') => out.push('\''),
            Some('"') => out.push('"'),
            Some('\n') => {}
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}
