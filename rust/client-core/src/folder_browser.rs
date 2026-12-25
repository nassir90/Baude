//! Open a folder on another host: a path typed, the host's folders listed under it as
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

/// Of a folder's entries (name, whether a folder), the folders shown for the part typed (its case not minded), sorted,
/// ".." first (not at a root); hidden ones once a "." is typed, or all of them shown (Ctrl+H).
pub fn shown(dir: &str, part: &str, entries: &[(String, bool)], hidden: bool) -> Vec<String> {
    let lower = part.to_lowercase();
    let mut out: Vec<String> = entries
        .iter()
        .filter(|(name, is_dir)| {
            *is_dir && name.to_lowercase().starts_with(&lower) && (hidden || !name.starts_with('.') || part.starts_with('.'))
        })
        .map(|(name, _)| name.clone())
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    if !is_root(dir) && part.is_empty() {
        out.insert(0, "..".to_owned());
    }
    out
}

/// Tab in the path, as GTK's file chooser and a shell complete it: the path typed,
/// the part its folders are listed for (listing_for's) and the folders listed (".." left out). The path a folder
/// with no "/" yet: it, with one; one folder its last part begins: that one, with a "/" to go on into it; several:
/// as much as all of them share; nothing more to put: None (a bell).
pub fn completion(typed: &str, part: &str, names: &[String]) -> Option<String> {
    let names: Vec<&String> = names.iter().filter(|n| *n != "..").collect();
    if typed.trim().is_empty() {
        return None;
    }
    if part.is_empty() && !typed.ends_with('/') && !typed.ends_with('\\') {
        return Some(format!("{typed}/"));
    }
    if !typed.to_lowercase().ends_with(&part.to_lowercase()) {
        return None;
    }
    let stem: String = {
        let keep = typed.chars().count() - part.chars().count();
        typed.chars().take(keep).collect()
    };
    match names.as_slice() {
        [] => None,
        [one] => Some(format!("{stem}{one}/")),
        [first, ..] => {
            let lower: Vec<Vec<char>> = names.iter().map(|n| n.to_lowercase().chars().collect()).collect();
            let shared = (0..lower[0].len()).take_while(|&i| lower.iter().all(|n| n.get(i) == lower[0].get(i))).count();
            (shared > part.chars().count()).then(|| format!("{stem}{}", first.chars().take(shared).collect::<String>()))
        }
    }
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

/// What's typed and listed in the dialog, and what its path field's keys do, the same in every app.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chooser {
    /// The host's home.
    pub home: String,
    /// The folder listed, and the part of a name those listed begin with (listing_for's).
    pub dir: String,
    pub part: String,
    pub rows: Vec<String>,
    /// The row Up and Down picked.
    pub picked: Option<usize>,
    /// Hidden folders shown.
    pub hidden: bool,
}

/// The path field's keys, as file choosers have them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    /// Tab.
    Complete,
    Up,
    Down,
    Enter,
    /// Alt+Up (⌘↑): the folder above.
    Above,
    /// Alt+Down (⌘↓): into the one picked, or the only one.
    Into,
    /// Alt+Home (⌘⇧H).
    Home,
    /// Ctrl+H, Alt+. (⌘⇧.).
    Hidden,
}

/// What a key did.
#[derive(Clone, Debug, PartialEq)]
pub enum Did {
    /// Nothing more to do: the row picked may be another.
    Stay,
    /// The path to have in the field, its folders listed.
    Go(String),
    /// The same path's folders to list again.
    List,
    /// Open pressed.
    Open,
}

impl Chooser {
    pub fn new(home: String) -> Self {
        Self { home, ..Default::default() }
    }

    /// The path the field starts with: a folder's, its "/" there to list what's in it.
    pub fn first(start: &str) -> String {
        format!("{}/", start.trim_end_matches('/'))
    }

    /// What to list for what's typed now, the row picked let go of (it was picked in the list before).
    pub fn listing(&mut self, typed: &str) -> (String, String) {
        self.picked = None;
        listing_for(typed, &self.home)
    }

    /// A host's answer for the folder and part asked for (None: it has no such folder, nothing listed).
    pub fn listed(&mut self, dir: String, part: String, entries: Option<&[(String, bool)]>) {
        self.rows = entries.map(|e| shown(&dir, &part, e, self.hidden)).unwrap_or_default();
        self.picked = None;
        self.dir = dir;
        self.part = part;
    }

    pub fn key(&mut self, typed: &str, key: Key) -> Did {
        let (dir, part) = listing_for(typed, &self.home);
        // (the rows are those for what's typed now, not an older listing's, the new one still on its way)
        let current = (&dir, &part) == (&self.dir, &self.part);
        // (the one picked, else the only folder listed)
        let real = || self.rows.iter().filter(|n| *n != "..");
        let target = self.picked.and_then(|p| self.rows.get(p)).or_else(|| real().next().filter(|_| real().count() == 1));
        let go_in = || target.map_or(Did::Stay, |name| Did::Go(into(&self.dir, name)));
        let n = self.rows.len();
        match key {
            Key::Complete | Key::Up | Key::Down | Key::Into if !current || n == 0 => Did::Stay,
            Key::Complete => completion(typed, &self.part, &self.rows).map_or(Did::Stay, Did::Go),
            Key::Up => {
                self.picked = Some(self.picked.map_or(n - 1, |p| p.saturating_sub(1)));
                Did::Stay
            }
            // (at first the first folder past "..")
            Key::Down => {
                self.picked = Some(self.picked.map_or(usize::from(self.rows[0] == ".." && n > 1), |p| (p + 1).min(n - 1)));
                Did::Stay
            }
            Key::Enter if self.picked.is_some() => go_in(),
            Key::Enter => Did::Open,
            Key::Above => Did::Go(into(&dir, "..")),
            Key::Into => go_in(),
            Key::Home => Did::Go(Self::first(&self.home)),
            Key::Hidden => {
                self.hidden = !self.hidden;
                Did::List
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_fields_keys() {
        let mut c = Chooser::new("/home/n".into());
        let entries = [("a".to_owned(), true), ("b".to_owned(), true), (".git".to_owned(), true)];
        c.listed("/x".into(), String::new(), Some(&entries));
        assert_eq!(c.rows, ["..", "a", "b"]);
        assert_eq!(c.key("/x/", Key::Enter), Did::Open);
        assert_eq!((c.key("/x/", Key::Down), c.picked), (Did::Stay, Some(1)));
        assert_eq!(c.key("/x/", Key::Enter), Did::Go("/x/a/".into()));
        assert_eq!((c.key("/x/", Key::Down), c.key("/x/", Key::Down), c.picked), (Did::Stay, Did::Stay, Some(2)));
        assert_eq!(c.key("/x/", Key::Into), Did::Go("/x/b/".into()));
        assert_eq!(c.key("/x/", Key::Above), Did::Go("/".into()));
        assert_eq!(c.key("/x/a/", Key::Above), Did::Go("/x/".into()));
        assert_eq!(c.key("/x/", Key::Home), Did::Go("/home/n/".into()));
        assert_eq!((c.key("/x/", Key::Hidden), c.hidden), (Did::List, true));
        c.listed("/x".into(), String::new(), Some(&entries));
        assert_eq!(c.rows, ["..", ".git", "a", "b"]);
        assert_eq!((c.key("/x/", Key::Up), c.picked), (Did::Stay, Some(3)));
        // (another path typed: Return opens it, its listing there yet or not)
        assert_eq!(c.listing("/x/b"), ("/x".into(), "b".into()));
        assert_eq!(c.key("/x/b", Key::Enter), Did::Open);
        // (what's typed since, not listed yet: nothing to complete it from)
        c.listed("/x".into(), "a".into(), Some(&entries));
        assert_eq!(c.key("/x/a", Key::Complete), Did::Go("/x/a/".into()));
        for key in [Key::Complete, Key::Up, Key::Down, Key::Into] {
            assert_eq!((c.key("/x/b", key), c.picked), (Did::Stay, None), "{key:?}");
        }
        c.listed("/gone".into(), String::new(), None);
        assert_eq!((c.rows.len(), c.key("/gone/", Key::Down)), (0, Did::Stay));
    }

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
        assert_eq!(shown("/x", "", &e, false), ["..", "a", "b"]);
        assert_eq!(shown("/x", ".", &e, false), [".git"]);
        assert_eq!(shown("/x", "", &e, true), ["..", ".git", "a", "b"]);
        assert_eq!(shown("/x", "A", &e, false), ["a"]);
        assert_eq!(into("/x/y", ".."), "/x/");
        assert_eq!(into("/x", ".."), "/");
        assert_eq!(into("/x", "a"), "/x/a/");
    }

    #[test]
    fn tab_completes_as_a_shell_does() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(completion("~", "", &names(&["a"])), Some("~/".into()));
        assert_eq!(completion("~/pro", "pro", &names(&["projects"])), Some("~/projects/".into()));
        assert_eq!(completion("~/p", "p", &names(&["photos", "photo-book"])), Some("~/photo".into()));
        assert_eq!(completion("~/photo", "photo", &names(&["photos", "photo-book"])), None);
        assert_eq!(completion("~/x/", "", &names(&["..", "only"])), Some("~/x/only/".into()));
        assert_eq!(completion("~/x/", "", &names(&[".."])), None);
    }

    #[test]
    fn windows_paths_and_relative_ones() {
        assert_eq!(listing_for("C:\\Users\\", "C:\\Users\\n"), ("C:/Users".into(), "".into()));
        assert_eq!(listing_for("C:/", "C:/Users/n"), ("C:/".into(), "".into()));
        assert_eq!(listing_for("C:/Us", "C:/Users/n"), ("C:/".into(), "Us".into()));
        assert_eq!(into("C:/Users", ".."), "C:/");
        assert_eq!(shown("C:/", "", &[], false), Vec::<String>::new());
        assert_eq!(untilde("projects/x", "/home/n"), "/home/n/projects/x");
        assert_eq!(listing_for("pro", "/home/n"), ("/home/n".into(), "pro".into()));
    }
}
