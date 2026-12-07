use std::{env, fs, path::Path};

fn main() -> std::io::Result<()> {
    let source = Path::new("../../schema/tokens");
    println!("cargo:rerun-if-changed={}", source.display());
    let mut names = fs::read_dir(source)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<Result<Vec<_>, _>>()?;
    names.sort();
    let mut code = String::from("pub const DOCUMENTS: &[(&str, &str)] = &[\n");
    for name in names {
        let name = name.to_string_lossy();
        if name.ends_with(".json") && !name.starts_with('.') {
            code.push_str(&format!(
                "({name:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../schema/tokens/\", {name:?}))),\n"
            ));
        }
    }
    code.push_str("];\n");
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("tokens.rs"),
        code,
    )
}
