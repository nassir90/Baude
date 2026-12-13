//! Open a folder on another host (windowremote.ask_host_folder): a path typed, the host's folders listed under it as
//! it's typed (its list_dir): those in the folder typed (ending in /), else those of its parent its last part begins,
//! ".." first, for the one above; hidden ones only once a "." is typed.

/// Whether p is a root: "/" or a Windows drive's ("C:/").
fn is_root(p: &str) -> bool {
    p == "/" || (p.len() == 3 && p.ends_with(":/") && p.as_bytes()[0].is_ascii_alphabetic())
}

/// A root kept as it is ("/", "C:/"), else its trailing "/"s gone; a bare drive ("C:") its root.
fn folder(p: &str) -> String {
    let p = p.trim_end_matches('/');
    match p {
        "" => "/".to_owned(),
        d if d.len() == 2 && d.ends_with(':') => format!("{d}/"),
        d => d.to_owned(),
    }
}

/// The path typed, absolute, "/" between its parts (a Windows host's "\" too: it takes either): "~" the host's
/// home, one with no root from the home (as the listing reads it), nothing typed the home.
pub fn untilde(typed: &str, home: &str) -> String {
    let t = typed.trim().replace('\\', "/");
    let home = home.replace('\\', "/");
    if t.is_empty() || t == "~" {
        return home;
    }
    let drive = t.len() >= 2 && t.as_bytes()[1] == b':' && t.as_bytes()[0].is_ascii_alphabetic();
    if t.starts_with('/') || drive {
        return t;
    }
    let rest = t.strip_prefix("~/").unwrap_or(&t);
    format!("{}/{rest}", home.trim_end_matches('/'))
}

/// The folder Open opens for the path typed: absolute, a root kept as it is, no trailing "/".
pub fn opened(typed: &str, home: &str) -> String {
    folder(&untilde(typed, home))
}

/// What to list for the path typed: the folder to ask the host for, and the part of a name its folders must begin with.
pub fn listing_for(typed: &str, home: &str) -> (String, String) {
    let full = untilde(typed, home);
    if full.ends_with('/') || typed.trim().is_empty() || typed.trim() == "~" || is_root(&full) {
        return (folder(&full), String::new());
    }
    match full.rsplit_once('/') {
        Some((dir, part)) => (folder(&format!("{dir}/")), part.to_owned()),
        None => (folder(&full), String::new()),
    }
}

/// Of a folder's entries (name, whether a folder), the folders shown for the part typed, sorted, ".." first (not at a
/// root).
pub fn shown(dir: &str, part: &str, entries: &[(String, bool)]) -> Vec<String> {
    let mut out: Vec<String> = entries
        .iter()
        .filter(|(name, is_dir)| *is_dir && name.starts_with(part) && (!name.starts_with('.') || part.starts_with('.')))
        .map(|(name, _)| name.clone())
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    if !is_root(dir) && part.is_empty() {
        out.insert(0, "..".to_owned());
    }
    out
}

/// The path once a listed folder's picked: gone into, with a "/" to list what's in it ("..": the folder above).
pub fn into(dir: &str, name: &str) -> String {
    if name == ".." {
        return match dir.trim_end_matches('/').rsplit_once('/') {
            Some((up, _)) => {
                let up = folder(&format!("{up}/"));
                if is_root(&up) { up } else { format!("{up}/") }
            }
            None => folder(dir),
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

    #[test]
    fn windows_paths_and_relative_ones() {
        assert_eq!(listing_for("C:\\Users\\", "C:\\Users\\n"), ("C:/Users".into(), "".into()));
        assert_eq!(listing_for("C:/", "C:/Users/n"), ("C:/".into(), "".into()));
        assert_eq!(listing_for("C:/Us", "C:/Users/n"), ("C:/".into(), "Us".into()));
        assert_eq!(into("C:/Users", ".."), "C:/");
        assert_eq!(shown("C:/", "", &[]), Vec::<String>::new());
        assert_eq!(untilde("projects/x", "/home/n"), "/home/n/projects/x");
        assert_eq!(listing_for("pro", "/home/n"), ("/home/n".into(), "pro".into()));
    }
}
