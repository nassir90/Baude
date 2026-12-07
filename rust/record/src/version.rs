//! "Version {commit}" and the day it was made, from the checkout Record runs from (Settings' Version row).

pub fn version() -> (String, String) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["log", "-1", "--format=%h%x09%cd", "--date=format:%-d %b %Y"])
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let (commit, date) = text.split_once('\t').unwrap_or((&text, ""));
            (format!("Version {commit}"), date.to_string())
        }
        _ => ("Version unknown".into(), "Not a git checkout".into()),
    }
}
