//! Open a folder on another host (windowremote.ask_host_folder): a path typed, the host's folders listed under it as
//! it's typed (its list_dir): those in the folder typed (ending in /), else those of its parent its last part begins,
//! ".." first, for the one above; hidden ones only once a "." is typed.

/// The path typed, absolute: "~" the host's home, nothing typed the home.
pub fn untilde(typed: &str, home: &str) -> String {
    let t = typed.trim();
    if t.is_empty() || t == "~" {
        return home.to_owned();
    }
    match t.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", home.trim_end_matches('/')),
        None => t.to_owned(),
    }
}

/// What to list for the path typed: the folder to ask the host for, and the part of a name its folders must begin with.
pub fn listing_for(typed: &str, home: &str) -> (String, String) {
    let full = untilde(typed, home);
    if full.ends_with('/') || typed.trim().is_empty() || typed.trim() == "~" {
        return (full.trim_end_matches('/').to_owned().max("/".to_owned()), String::new());
    }
    match full.rsplit_once('/') {
        Some(("", part)) => ("/".to_owned(), part.to_owned()),
        Some((dir, part)) => (dir.to_owned(), part.to_owned()),
        None => (home.to_owned(), full),
    }
}

/// Of a folder's entries (name, whether a folder), the folders shown for the part typed, sorted, ".." first (not at /).
pub fn shown(dir: &str, part: &str, entries: &[(String, bool)]) -> Vec<String> {
    let mut out: Vec<String> = entries
        .iter()
        .filter(|(name, is_dir)| *is_dir && name.starts_with(part) && (!name.starts_with('.') || part.starts_with('.')))
        .map(|(name, _)| name.clone())
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    if dir != "/" && part.is_empty() {
        out.insert(0, "..".to_owned());
    }
    out
}

/// The path once a listed folder's picked: gone into, with a "/" to list what's in it ("..": the folder above).
pub fn into(dir: &str, name: &str) -> String {
    if name == ".." {
        return match dir.trim_end_matches('/').rsplit_once('/') {
            Some(("", _)) | None => "/".to_owned(),
            Some((up, _)) => format!("{up}/"),
        };
    }
    format!("{}/{name}/", dir.trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_listed_for_what_is_typed() {
        assert_eq!(listing_for("~/pro", "/home/n"), ("/home/n".into(), "pro".into()));
        assert_eq!(listing_for("~/projects/", "/home/n"), ("/home/n/projects".into(), "".into()));
        assert_eq!(listing_for("", "/home/n"), ("/home/n".into(), "".into()));
        assert_eq!(listing_for("/us", "/home/n"), ("/".into(), "us".into()));
        assert_eq!(listing_for("/", "/home/n"), ("/".into(), "".into()));
    }

    #[test]
    fn folders_shown_and_gone_into() {
        let e = vec![("b".to_owned(), true), (".git".to_owned(), true), ("a".to_owned(), true), ("f.txt".to_owned(), false)];
        assert_eq!(shown("/x", "", &e), ["..", "a", "b"]);
        assert_eq!(shown("/x", ".", &e), [".git"]);
        assert_eq!(into("/x/y", ".."), "/x/");
        assert_eq!(into("/x", ".."), "/");
        assert_eq!(into("/x", "a"), "/x/a/");
    }
}
