use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Cursor, Write},
    path::Path,
};
use zip::{ZipWriter, write::SimpleFileOptions};

fn add(zip: &mut ZipWriter<Cursor<Vec<u8>>>, root: &Path, dir: &Path) {
    let mut paths: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().unwrap().to_str().unwrap();
        if name.starts_with('.') {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());
        let kind = path.symlink_metadata().unwrap().file_type();
        if kind.is_dir() {
            add(zip, root, &path);
        } else {
            assert!(kind.is_file());
            let part = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            zip.start_file(
                part,
                SimpleFileOptions::default().last_modified_time(zip::DateTime::default()),
            )
            .unwrap();
            zip.write_all(&fs::read(path).unwrap()).unwrap();
        }
    }
}

fn main() {
    let out = env::var_os("OUT_DIR").unwrap();
    let mut catalog = String::from("&[");
    for name in ["Claude", "IceWM", "XP"] {
        let root = Path::new("../../themes").join(name.to_ascii_lowercase());
        println!("cargo:rerun-if-changed={}", root.display());
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        add(&mut zip, &root, &root);
        let bytes = zip.finish().unwrap().into_inner();
        let hash: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let file = format!("{name}-{hash}.baudetheme");
        fs::write(Path::new(&out).join(&file), bytes).unwrap();
        catalog.push_str(&format!(
            r#"({name:?}, {file:?}, include_bytes!({file:?})), "#
        ));
    }
    catalog.push(']');
    fs::write(Path::new(&out).join("catalog.rs"), catalog).unwrap();
}
