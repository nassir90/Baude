//! Embeds schema/copy: the words every app shows (`client_core::copy`).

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
    )
}
