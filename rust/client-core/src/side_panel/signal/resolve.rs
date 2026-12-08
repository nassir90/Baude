//! How Signal settles a name (signalresolve.SignalResolve, lookup's finders): each resolver reads the repository (git,
//! its files) and returns a Ref whose locations are anchored afterwards. Only reads: nothing here writes the folder.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::LazyLock,
};

use regex::Regex;
use serde::Deserialize;

use super::{
    names,
    refs::{Loc, Ref, RefData, ToolField},
};
use crate::side_panel::files::{git, git_out};

/// The code files a code name is looked for in (REF_CODE_PATHS).
const CODE_PATHS: &[&str] = &[
    "*.py", "*.pyi", "*.ts", "*.tsx", "*.js", "*.jsx", "*.mjs", "*.cjs", "*.rs", "*.go", "*.sql",
];
const CODE_EXT: &[&str] = &[
    ".py", ".pyi", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".rs", ".go",
];
/// The most of a file read (BLOB_LIMIT).
pub const BLOB_LIMIT: usize = 4 << 20;

/// A folder's repository as the resolvers read it: its top (or the folder outside git), its files and folders.
pub struct Repo {
    pub folder: String,
    pub root: String,
    pub top: Option<String>,
    pub github: Option<String>,
    files: Option<(Vec<String>, Vec<String>, HashMap<String, Vec<String>>)>,
    routes: Option<Vec<(String, i64, Vec<String>, String)>>,
    prefixes: Option<Vec<(String, String)>>,
}

fn rx(p: &str) -> Regex {
    Regex::new(p).expect("a resolver's pattern")
}

/// The GitHub repository (owner/name) a checkout's origin is, if it's on GitHub (gitview.github_repo).
pub fn github_repo(top: &str) -> Option<String> {
    let url = git_out(top, &["remote", "get-url", "origin"])?;
    static GH: LazyLock<Regex> =
        LazyLock::new(|| rx(r"github\.com[:/]([\w.-]+/[\w.-]+?)(?:\.git)?/?$"));
    GH.captures(url.trim()).map(|c| c[1].to_owned())
}

pub fn is_test(path: &str) -> bool {
    let base = path.rsplit('/').next().unwrap_or(path);
    ["/tests/", "/test/", "/__tests__/"]
        .iter()
        .any(|d| format!("/{path}").contains(d))
        || base.starts_with("test_")
        || base.contains(".test.")
        || base.contains(".spec.")
}

impl Repo {
    pub fn new(folder: &str) -> Self {
        let top = crate::side_panel::files::repo_top(folder);
        let root = top.clone().unwrap_or_else(|| folder.to_owned());
        let github = top.as_deref().and_then(github_repo);
        Self {
            folder: folder.to_owned(),
            root,
            top,
            github,
            files: None,
            routes: None,
            prefixes: None,
        }
    }

    /// The repository's files (tracked and untracked, not ignored), its folders, and its files by name.
    fn files(&mut self) -> &(Vec<String>, Vec<String>, HashMap<String, Vec<String>>) {
        if self.files.is_none() {
            let list: Vec<String> = if self.top.is_some() {
                git_out(
                    &self.root,
                    &["ls-files", "--cached", "--others", "--exclude-standard"],
                )
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
            } else {
                walk(&self.root, 10_000)
            };
            let mut dirs: Vec<String> = Vec::new();
            let mut by_name: HashMap<String, Vec<String>> = HashMap::new();
            for f in &list {
                by_name
                    .entry(f.rsplit('/').next().unwrap_or(f).to_owned())
                    .or_default()
                    .push(f.clone());
                let mut d = f.as_str();
                while let Some((parent, _)) = d.rsplit_once('/') {
                    if !dirs.iter().any(|x| x == parent) {
                        dirs.push(parent.to_owned());
                    }
                    d = parent;
                }
            }
            self.files = Some((list, dirs, by_name));
        }
        self.files.as_ref().unwrap()
    }

    /// git grep over the folder's files: [(path, line, text)] (lookup._grep). Outside a git checkout, never the home
    /// folder or / (every file under them read); its lines read as they come and the search stopped at limit, or
    /// after GREP_MOST, so a big folder neither holds the caller nor fills memory.
    pub fn grep(&self, args: &[&str], paths: &[&str], limit: usize) -> Vec<(String, i64, String)> {
        use std::io::BufRead as _;
        const GREP_MOST: std::time::Duration = std::time::Duration::from_secs(5);
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        if self.top.is_none()
            && (home.as_deref() == Some(Path::new(&self.root))
                || Path::new(&self.root) == Path::new("/"))
        {
            return Vec::new();
        }
        let mut cmd = git();
        cmd.arg("-C").arg(&self.root).args(["grep", "-n", "-I"]);
        if self.top.is_some() {
            cmd.arg("--untracked");
        } else {
            cmd.arg("--no-index");
        }
        cmd.args(args).arg("--");
        if paths.is_empty() {
            cmd.arg(".");
        } else {
            cmd.args(paths);
        }
        cmd.args([
            ":(exclude)*.lock",
            ":(exclude)*-lock.json",
            ":(exclude)*.min.js",
            ":(exclude).baude",
        ]);
        let Ok(mut child) = cmd
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if limit == 0 {
            let _ = child.kill();
            let _ = child.wait();
            return out;
        }
        // (a watchdog stops it after GREP_MOST even while it says nothing, as reading waits on it)
        let stdout = child.stdout.take();
        let child = std::sync::Arc::new(std::sync::Mutex::new(child));
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let watched = child.clone();
        std::thread::spawn(move || {
            if done_rx.recv_timeout(GREP_MOST).is_err() {
                let _ = watched.lock().unwrap().kill();
            }
        });
        if let Some(stdout) = stdout {
            let mut reader = std::io::BufReader::new(stdout);
            let mut raw = Vec::new();
            // (bytes, read as text lossily: a line that isn't UTF-8 doesn't end the search)
            while matches!(reader.read_until(b'\n', &mut raw), Ok(n) if n > 0) {
                let line = String::from_utf8_lossy(&raw);
                let line = line.trim_end_matches(['\n', '\r']);
                let mut parts = line.splitn(3, ':');
                if let (Some(path), Some(Ok(n))) = (parts.next(), parts.next().map(str::parse)) {
                    out.push((path.to_owned(), n, parts.next().unwrap_or("").to_owned()));
                }
                raw.clear();
                if out.len() >= limit {
                    break;
                }
            }
        }
        let _ = done_tx.send(());
        let mut child = child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
        out
    }

    fn text(&self, path: &str) -> String {
        std::fs::read(Path::new(&self.root).join(path))
            .map(|b| String::from_utf8_lossy(&b[..b.len().min(BLOB_LIMIT)]).into_owned())
            .unwrap_or_default()
    }

    fn exists(&self, rel: &str) -> bool {
        Path::new(&self.root).join(rel).exists()
    }

    fn base_name(&self) -> String {
        crate::side_panel::files::base(&self.root)
    }

    // ---------------------------------------------------------------------------------------------- resolvers --

    /// A name's lookup by its kind (_resolve).
    pub fn resolve(
        &mut self,
        surface: &str,
        kind: &str,
        touched: &[String],
        agents: &Agents,
    ) -> Ref {
        let mut r = match kind {
            "commit" => self.commit(surface),
            "branch" => self
                .branch(surface)
                .unwrap_or_else(|| self.file(surface, touched)),
            "pr" => self.pr(surface),
            "env" | "constant" => self.name(surface),
            "route" => self.route(surface),
            "cli" => self.cli(surface),
            "symbol" => self.symbol(surface, touched),
            "k8s" => {
                let r = self.kube(surface);
                if r.status == "not_found" && surface.contains('/') {
                    let other = self
                        .branch(surface)
                        .unwrap_or_else(|| self.file(surface, touched));
                    if other.status != "not_found" {
                        other
                    } else {
                        r
                    }
                } else {
                    r
                }
            }
            "config" => self.config(surface).unwrap_or_else(|| {
                let mut r = Ref::new(surface, "config", "not_found");
                r.reason = "no YAML key or Helm helper has this name".into();
                r
            }),
            "tool" => tool(surface),
            "subagent" | "skill" => agents.definition(surface, kind),
            _ => self.file(surface, touched),
        };
        r.surface = surface.to_owned();
        r
    }

    pub fn file(&mut self, surface: &str, touched: &[String]) -> Ref {
        static AT: LazyLock<Regex> = LazyLock::new(|| rx(r"^(.*?)(?::(\d+)(?::\d+)?)?$"));
        let c = AT.captures(surface).unwrap();
        let path = c[1].to_owned();
        let line = c.get(2).and_then(|m| m.as_str().parse::<i64>().ok());
        let want = path.strip_prefix("./").unwrap_or(&path).to_owned();
        let is_dir = want.ends_with('/');
        let want = want.trim_end_matches('/').to_owned();
        let root = self.root.clone();
        let here = Path::new(&self.folder)
            .join(&want)
            .strip_prefix(&root)
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
        let expanded = if let Some(rest) = want.strip_prefix("~/") {
            format!("{}/{rest}", std::env::var("HOME").unwrap_or_default())
        } else {
            want.clone()
        };
        let mut hits: Vec<String> = if expanded.starts_with('/') {
            vec![expanded.clone()]
        } else if self.exists(&want) {
            vec![want.clone()]
        } else if let Some(h) = here.filter(|h| !h.starts_with("..") && self.exists(h)) {
            vec![h]
        } else {
            let (files, dirs, by_name) = self.files();
            let ends = |f: &String| *f == want || f.ends_with(&format!("/{want}"));
            if is_dir {
                dirs.iter().filter(|d| ends(d)).cloned().collect()
            } else if want.contains('/') {
                let f: Vec<String> = files.iter().filter(|f| ends(f)).cloned().collect();
                if f.is_empty() {
                    dirs.iter().filter(|d| ends(d)).cloned().collect()
                } else {
                    f
                }
            } else {
                let f = by_name.get(&want).cloned().unwrap_or_default();
                if f.is_empty() {
                    dirs.iter()
                        .filter(|d| d.rsplit('/').next() == Some(want.as_str()))
                        .cloned()
                        .collect()
                } else {
                    f
                }
            }
        };
        hits.retain(|h| {
            Path::new(&root).join(h).exists() || h.starts_with('/') && Path::new(h).exists()
        });
        hits.sort_by_key(|h| (h.len(), h.clone()));
        if hits.len() > 1 {
            let mine: Vec<String> = hits
                .iter()
                .filter(|h| touched.iter().any(|t| t.ends_with(&format!("/{h}"))))
                .cloned()
                .collect();
            if mine.len() == 1 {
                hits = mine;
            }
        }
        if hits.len() > 1
            && let Some(n) = line
        {
            let long: Vec<String> = hits
                .iter()
                .filter(|h| self.text(h).lines().count() as i64 >= n)
                .cloned()
                .collect();
            if !long.is_empty() {
                hits = long;
            }
        }
        if hits.is_empty() {
            let mut r = Ref::new(surface, "file", "not_found");
            r.reason = format!(
                "no file or folder in {} ends with {want} (files git ignores, like build output, aren't searched)",
                self.base_name()
            );
            return r;
        }
        let locs: Vec<Loc> = hits
            .iter()
            .take(40)
            .map(|h| {
                let dir = Path::new(&root).join(h).is_dir();
                let mut l = Loc::new(if dir { "folder" } else { "file" }, h, line);
                l.resolver = Some("files".into());
                l
            })
            .collect();
        if hits.len() == 1 {
            let mut r = Ref::new(surface, "file", "resolved");
            r.canonical = format!(
                "{}{}",
                hits[0],
                line.map(|n| format!(":{n}")).unwrap_or_default()
            );
            r.locations = locs;
            return r;
        }
        let mut r = Ref::new(surface, "file", "ambiguous");
        r.reason = format!("{} files end with {want}", hits.len());
        r.locations = locs;
        r
    }

    pub fn commit(&mut self, surface: &str) -> Ref {
        let span = names::commit_range(surface);
        let Some(top) = self.top.clone() else {
            let mut r = Ref::new(surface, "commit", "not_found");
            r.reason = "this folder isn't in a git repository".into();
            return r;
        };
        let want = span
            .as_ref()
            .map_or(surface.to_owned(), |(_, to)| to.clone());
        let sha = git_out(
            &top,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{want}^{{commit}}"),
            ],
        )
        .unwrap_or_default();
        let base = match &span {
            Some((from, _)) if !sha.is_empty() => git_out(
                &top,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{from}^{{commit}}"),
                ],
            )
            .unwrap_or_default(),
            _ => String::new(),
        };
        if sha.is_empty() || (span.is_some() && base.is_empty()) {
            let mut r = Ref::new(surface, "commit", "not_found");
            r.reason = "no commit with this hash in this repository or the others this chat worked in (it may be another kind of hash)".into();
            return r;
        }
        let info = git_out(
            &top,
            &[
                "show",
                "-s",
                "--format=%H%x00%an%x00%aI%x00%cI%x00%s%x00%P",
                &sha,
            ],
        )
        .unwrap_or_default();
        let mut f: Vec<&str> = info.split('\0').collect();
        f.resize(6, "");
        let (full, author, adate, cdate, subject, parents) = (f[0], f[1], f[2], f[3], f[4], f[5]);
        let stat = if !base.is_empty() {
            git_out(&top, &["diff", "--shortstat", &base, &sha])
        } else if let Some(p) = parents.split_whitespace().next() {
            git_out(&top, &["diff", "--shortstat", p, &sha])
        } else {
            git_out(&top, &["show", "--shortstat", "--format=", &sha])
        }
        .unwrap_or_default();
        let num = |pat: &str| {
            rx(pat)
                .captures(&stat)
                .and_then(|c| c[1].parse::<i64>().ok())
                .unwrap_or(0)
        };
        let refs: Vec<String> = git_out(
            &top,
            &[
                "for-each-ref",
                "--contains",
                &sha,
                "--format=%(refname)",
                "refs/heads",
                "refs/remotes",
            ],
        )
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
        let branches: Vec<String> = refs
            .iter()
            .filter_map(|r| r.strip_prefix("refs/heads/"))
            .map(str::to_owned)
            .collect();
        let remotes: Vec<String> = refs
            .iter()
            .filter_map(|r| r.strip_prefix("refs/remotes/"))
            .filter(|r| !r.ends_with("/HEAD"))
            .map(str::to_owned)
            .collect();
        let mut data = RefData {
            sha: Some(full.to_owned()),
            author: Some(author.to_owned()),
            date: Some(adate.to_owned()),
            committed: Some(cdate.to_owned()),
            subject: Some(subject.to_owned()),
            files: Some(num(r"(\d+) files? changed")),
            added: Some(num(r"(\d+) insertions?")),
            removed: Some(num(r"(\d+) deletions?")),
            branches: Some(branches.into_iter().take(12).collect()),
            remotes: Some(remotes.iter().take(12).cloned().collect()),
            pushed: Some(!remotes.is_empty()),
            ..RefData::default()
        };
        if span.is_some() {
            let count = git_out(&top, &["rev-list", "--count", &format!("{base}..{sha}")])
                .and_then(|c| c.trim().parse::<i64>().ok())
                .unwrap_or(0);
            data.range = Some(base.clone());
            data.count = Some(count);
        }
        if let Some(gh) = &self.github
            && !remotes.is_empty()
        {
            let url = if span.is_some() {
                format!("https://github.com/{gh}/compare/{base}...{full}")
            } else {
                format!("https://github.com/{gh}/commit/{full}")
            };
            data.url = Some(url);
        }
        if refs.is_empty() {
            data.rewritten = Some(true);
            let log = git_out(
                &top,
                &[
                    "log",
                    "--all",
                    "-F",
                    &format!("--grep={subject}"),
                    "--format=%H%x00%s",
                    "-n",
                    "50",
                ],
            )
            .unwrap_or_default();
            for row in log.lines() {
                let (c, s) = row.split_once('\0').unwrap_or((row, ""));
                if s == subject && c != full {
                    data.successor = Some(c.to_owned());
                    break;
                }
            }
        }
        let mut r = Ref::new(surface, "commit", "resolved");
        r.canonical = if span.is_some() {
            format!("{base}..{full}")
        } else {
            full.to_owned()
        };
        r.data = data;
        r
    }

    pub fn branch(&mut self, surface: &str) -> Option<Ref> {
        let top = self.top.clone()?;
        let (git_ref, sha) = [
            format!("refs/heads/{surface}"),
            format!("refs/remotes/{surface}"),
        ]
        .into_iter()
        .find_map(|r| {
            git_out(&top, &["rev-parse", "--verify", "--quiet", &r])
                .filter(|s| !s.is_empty())
                .map(|s| (r, s))
        })?;
        let remote = git_ref.starts_with("refs/remotes/");
        let name = if remote {
            surface.split_once('/').map_or(surface, |(_, n)| n)
        } else {
            surface
        }
        .to_owned();
        let log =
            git_out(&top, &["log", "-1", "--format=%H%x00%s%x00%cI", &git_ref]).unwrap_or_default();
        let mut f: Vec<&str> = log.split('\0').collect();
        f.resize(3, "");
        let upstream = if remote {
            String::new()
        } else {
            git_out(
                &top,
                &[
                    "rev-parse",
                    "--abbrev-ref",
                    &format!("{surface}@{{upstream}}"),
                ],
            )
            .unwrap_or_default()
        };
        let base = if upstream.is_empty() {
            git_out(
                &top,
                &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
            )
            .unwrap_or_default()
        } else {
            upstream.clone()
        };
        let pushed = remote
            || git_out(
                &top,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/remotes/origin/{name}"),
                ],
            )
            .is_some_and(|s| !s.is_empty());
        let mut data = RefData {
            git_ref: Some(git_ref.clone()),
            name: Some(name.clone()),
            sha: Some(sha),
            subject: Some(f[1].to_owned()),
            date: Some(f[2].to_owned()),
            upstream: Some(upstream),
            base: Some(base.clone()),
            pushed: Some(pushed),
            ..RefData::default()
        };
        if !base.is_empty() && base != surface {
            let counts = git_out(
                &top,
                &[
                    "rev-list",
                    "--left-right",
                    "--count",
                    &format!("{base}...{git_ref}"),
                ],
            )
            .unwrap_or_default();
            let c: Vec<i64> = counts
                .split_whitespace()
                .filter_map(|n| n.parse().ok())
                .collect();
            if c.len() == 2 {
                data.behind = Some(c[0]);
                data.ahead = Some(c[1]);
            }
        }
        if let Some(gh) = &self.github
            && pushed
        {
            data.url = Some(format!("https://github.com/{gh}/tree/{name}"));
        }
        let mut r = Ref::new(surface, "branch", "resolved");
        r.canonical = git_ref;
        r.data = data;
        Some(r)
    }

    pub fn pr(&mut self, surface: &str) -> Ref {
        static PR: LazyLock<Regex> = LazyLock::new(|| rx(r"(?:([\w.-]+/[\w.-]+))?#(\d+)$"));
        let c = PR.captures(surface);
        let repo = c
            .as_ref()
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_owned())
            .or_else(|| self.github.clone());
        let (Some(c), Some(repo)) = (c, repo) else {
            let mut r = Ref::new(surface, "pr", "not_found");
            r.reason = "no GitHub repository to look it up in".into();
            return r;
        };
        let n: i64 = c[2].parse().unwrap_or(0);
        let mut r = Ref::new(surface, "pr", "resolved");
        r.canonical = format!("{repo}#{n}");
        r.data.number = Some(n);
        r.data.repo = Some(repo.clone());
        r.data.url = Some(format!("https://github.com/{repo}/pull/{n}"));
        r
    }

    /// pydantic settings classes' env_prefix: their fields are read from PREFIX_FIELD (_env_prefixes).
    fn env_prefixes(&mut self) -> Vec<(String, String)> {
        if self.prefixes.is_none() {
            let re = rx(r#"env_prefix\s*=\s*["']([A-Za-z0-9_]+)["']"#);
            let found = self
                .grep(
                    &[
                        "-E",
                        r#"env_prefix[[:space:]]*=[[:space:]]*["'][A-Za-z0-9_]+["']"#,
                    ],
                    &["*.py"],
                    3000,
                )
                .into_iter()
                .filter_map(|(p, _, t)| re.captures(&t).map(|c| (p, c[1].to_owned())))
                .collect();
            self.prefixes = Some(found);
        }
        self.prefixes.clone().unwrap()
    }

    /// An UPPER_SNAKE name: an env var if something sets or reads it, else a constant if it's defined (_name).
    pub fn name(&mut self, name: &str) -> Ref {
        let mut hits: Vec<(String, i64, &'static str, String)> = self
            .grep(&["-w", "-F", "-e", name], &[], 3000)
            .into_iter()
            .map(|(p, n, t)| {
                let role = name_role(&p, &t, name);
                (p, n, role, String::new())
            })
            .collect();
        for (path, prefix) in self.env_prefixes() {
            if name.to_uppercase().starts_with(&prefix.to_uppercase()) && name.len() > prefix.len()
            {
                let field = name[prefix.len()..].to_lowercase();
                let re = rx(&format!(r"^\s*{}\s*[:=]", regex::escape(&field)));
                for (i, line) in self.text(&path).lines().enumerate() {
                    if re.is_match(line) {
                        hits.push((
                            path.clone(),
                            i as i64 + 1,
                            "read",
                            format!("settings field {field} (env_prefix {prefix})"),
                        ));
                    }
                }
            }
        }
        let order = ["read", "set", "secret source", "defined", "used", "doc"];
        let cap = |r: &str| match r {
            "secret source" | "defined" | "used" => 10,
            "doc" => 3,
            _ => 20,
        };
        let total = hits.len();
        hits.sort_by_key(|(p, n, role, _)| {
            (
                order.iter().position(|o| o == role).unwrap_or(9),
                !CODE_EXT.iter().any(|e| p.ends_with(e)),
                is_test(p),
                p.clone(),
                *n,
            )
        });
        let mut locs: Vec<Loc> = Vec::new();
        let mut taken: BTreeMap<&str, usize> = BTreeMap::new();
        for (p, n, role, note) in hits {
            if locs.iter().any(|l| l.path == p && l.line == Some(n))
                || taken.get(role).copied().unwrap_or(0) >= cap(role)
            {
                continue;
            }
            *taken.entry(role).or_default() += 1;
            let mut l = Loc::new(role, &p, Some(n)).note(&note);
            l.resolver = Some("grep".into());
            locs.push(l);
        }
        if locs
            .iter()
            .any(|l| ["secret source", "set", "read"].contains(&l.role.as_str()))
        {
            let mut r = Ref::new(name, "env", "resolved");
            r.locations = locs;
            return r;
        }
        let defs: Vec<&Loc> = locs.iter().filter(|l| l.role == "defined").collect();
        if !defs.is_empty() {
            let mut r = Ref::new(name, "constant", "resolved");
            r.canonical = if defs.len() == 1 {
                format!("{}::{name}", defs[0].path)
            } else {
                name.to_owned()
            };
            r.locations = locs;
            return r;
        }
        let mut r = Ref::new(name, "env", "not_found");
        if !locs.is_empty() {
            r.reason =
                format!("only mentioned ({total} places): nothing sets, reads or defines it");
            r.locations = locs;
        } else {
            r.reason = format!("not in any file in {}", self.base_name());
        }
        r
    }

    /// A code name: its definitions (def, class, function, const, a field, a table or column) (_symbol, without a
    /// language server).
    pub fn symbol(&mut self, surface: &str, touched: &[String]) -> Ref {
        let name = rx(r"\[[^\]]*\]")
            .replace_all(&rx(r"\([^()]*\)$").replace(surface, ""), "")
            .into_owned();
        let parts: Vec<&str> = name.split('.').collect();
        let last = parts.last().copied().unwrap_or("").to_owned();
        if last.is_empty() || names::span(surface).is_some() {
            return self.excerpt(surface);
        }
        let words = self.grep(&["-w", "-F", "-e", &last], CODE_PATHS, 30000);
        let mut defs: Vec<(String, i64, &'static str)> = words
            .iter()
            .filter_map(|(p, n, t)| def_role(p, t, &last).map(|r| (p.clone(), *n, r)))
            .collect();
        if surface.ends_with(')') {
            defs.retain(|d| {
                ["function", "method", "class", "variable", "re-export"].contains(&d.2)
            });
        }
        let non_test: Vec<_> = defs.iter().filter(|d| !is_test(&d.0)).cloned().collect();
        if !non_test.is_empty() {
            defs = non_test;
        }
        let stem = |p: &str| {
            p.rsplit('/')
                .next()
                .unwrap_or(p)
                .split('.')
                .next()
                .unwrap_or("")
                .to_owned()
        };
        let loc = |p: &str, n: i64, role: &str, note: &str| {
            let mut l = Loc::new(role, p, Some(n)).note(note);
            l.resolver = Some("grep".into());
            l
        };
        if parts.len() >= 2 {
            let owner = parts[parts.len() - 2];
            // (module.name: in that module; Class.method: under that class)
            let mine: Vec<Loc> = defs
                .iter()
                .filter(|(p, n, _)| {
                    stem(p) == owner
                        || p.rsplit('/').nth(1) == Some(owner)
                        || self.in_class(p, *n, owner)
                })
                .map(|(p, n, r)| loc(p, *n, r, ""))
                .collect();
            if !mine.is_empty() {
                return symbol_ref(surface, &name, mine, touched);
            }
            let used: Vec<(String, i64)> = self
                .grep(&["-F", "-e", &name], CODE_PATHS, 3000)
                .into_iter()
                .map(|(p, n, _)| (p, n))
                .collect();
            if !used.is_empty() {
                let mut r = Ref::new(surface, "symbol", "resolved");
                r.canonical = name.clone();
                r.locations = used
                    .iter()
                    .take(8)
                    .map(|(p, n)| loc(p, *n, "used", ""))
                    .collect();
                return r;
            }
            let mut r = Ref::new(surface, "symbol", "not_found");
            r.reason =
                format!("no module {owner} defines {last}, and {name} isn't used in any code file");
            return r;
        }
        if !defs.is_empty() {
            return symbol_ref(
                surface,
                &name,
                defs.iter().map(|(p, n, r)| loc(p, *n, r, "")).collect(),
                touched,
            );
        }
        // (a module or package of that name)
        let (files, dirs, _) = self.files();
        let mods: Vec<Loc> = files
            .iter()
            .filter(|f| CODE_EXT.iter().any(|e| f.ends_with(e)) && stem(f) == last)
            .map(|f| Loc::new("module", f, None))
            .chain(
                dirs.iter()
                    .filter(|d| d.rsplit('/').next() == Some(last.as_str()))
                    .map(|d| Loc::new("folder", d, None)),
            )
            .collect();
        if !mods.is_empty() {
            return symbol_ref(surface, &name, mods, touched);
        }
        if let Some(conf) = self.config(surface) {
            return conf;
        }
        let mut r = Ref::new(surface, "symbol", "not_found");
        r.locations = words
            .iter()
            .take(8)
            .map(|(p, n, _)| loc(p, *n, "used", ""))
            .collect();
        r.reason = if words.is_empty() {
            "not in any code file".into()
        } else {
            format!(
                "used in {} places but defined in no code file (a JSON field, a config key?)",
                words.len()
            )
        };
        r
    }

    /// Whether line n of path is inside class owner (its nearest less-indented class line).
    fn in_class(&self, path: &str, n: i64, owner: &str) -> bool {
        let text = self.text(path);
        let lines: Vec<&str> = text.lines().collect();
        let Some(at) = lines.get((n - 1) as usize) else {
            return false;
        };
        let mut indent = at.len() - at.trim_start().len();
        let class = rx(&format!(
            r"^\s*(?:export\s+)?(?:pub\s+)?(?:class|struct|impl|interface)\s+{}\b",
            regex::escape(owner)
        ));
        for line in lines[..(n - 1) as usize].iter().rev() {
            if line.trim().is_empty() {
                continue;
            }
            let ind = line.len() - line.trim_start().len();
            if ind < indent {
                if class.is_match(line) {
                    return true;
                }
                if ind == 0 {
                    return false;
                }
                indent = ind;
            }
        }
        false
    }

    /// A piece of code as written (ref_span's excerpt and the rest): where it's written, if anywhere.
    fn excerpt(&mut self, surface: &str) -> Ref {
        let text = names::key(surface);
        let hits = self.grep(&["-F", "-e", &text], CODE_PATHS, 200);
        if hits.is_empty() {
            let mut r = Ref::new(surface, "symbol", "not_found");
            r.reason = "this code isn't written anywhere in the repository".into();
            return r;
        }
        let locs: Vec<Loc> = hits
            .iter()
            .take(12)
            .map(|(p, n, _)| Loc::new("code", p, Some(*n)))
            .collect();
        let mut r = Ref::new(
            surface,
            "symbol",
            if locs.len() == 1 {
                "resolved"
            } else {
                "ambiguous"
            },
        );
        if locs.len() > 1 {
            r.reason = format!("written in {} places", hits.len());
        }
        r.locations = locs;
        r
    }

    /// FastAPI handlers with their full paths (decorator + APIRouter prefix + include_router prefix) (_build_routes).
    fn routes(&mut self) -> Vec<(String, i64, Vec<String>, String)> {
        if let Some(r) = &self.routes {
            return r.clone();
        }
        let prefix_re = rx(r#"prefix\s*=\s*[rf]?["']([^"']*)["']"#);
        let mut routers: HashMap<String, Vec<(i64, String, String)>> = HashMap::new();
        for (path, n, t) in self.grep(
            &[
                "-E",
                r"[A-Za-z_][A-Za-z0-9_]*[[:space:]]*=[[:space:]]*APIRouter\(",
            ],
            &["*.py"],
            3000,
        ) {
            if let Some(c) = rx(r"([A-Za-z_]\w*)\s*=\s*APIRouter\(").captures(&t) {
                let p = prefix_re
                    .captures(&t)
                    .map(|p| p[1].to_owned())
                    .unwrap_or_default();
                routers
                    .entry(path)
                    .or_default()
                    .push((n, c[1].to_owned(), p));
            }
        }
        let mut includes: Vec<(String, String)> = Vec::new();
        for (_, _, t) in self.grep(&["-E", r"include_router\("], &["*.py"], 3000) {
            if let Some(c) = rx(r"include_router\(\s*([\w.]+)").captures(&t) {
                let p = prefix_re
                    .captures(&t)
                    .map(|p| p[1].to_owned())
                    .unwrap_or_default();
                includes.push((c[1].to_owned(), p));
            }
        }
        let verbs = "get|post|put|patch|delete|head|options|api_route|websocket";
        let deco = rx(&format!(
            r#"@(\w+)\.({verbs})\(\s*(?:path\s*=\s*)?[rf]?["']([^"']*)["']"#
        ));
        let mut out = Vec::new();
        for (path, n, t) in self.grep(
            &["-E", &format!(r"@[A-Za-z_][A-Za-z0-9_]*\.({verbs})\(")],
            &["*.py"],
            3000,
        ) {
            let Some(c) = deco.captures(&t) else { continue };
            let (var, verb, route) = (c[1].to_owned(), c[2].to_owned(), c[3].to_owned());
            let methods = if verb == "api_route" {
                rx(r#"["'](\w+)["']"#)
                    .captures_iter(t.split("methods").nth(1).unwrap_or(""))
                    .map(|m| m[1].to_uppercase())
                    .collect()
            } else {
                vec![verb.to_uppercase()]
            };
            let own = routers
                .get(&path)
                .and_then(|rs| {
                    rs.iter()
                        .filter(|r| r.1 == var && r.0 < n)
                        .next_back()
                        .or_else(|| rs.iter().find(|r| r.1 == var))
                })
                .map(|r| r.2.clone())
                .unwrap_or_default();
            let stem = path
                .rsplit('/')
                .next()
                .unwrap_or(&path)
                .trim_end_matches(".py")
                .to_owned();
            let mut prefixes: Vec<String> = includes
                .iter()
                .filter(|(token, _)| {
                    [
                        format!("{stem}.{var}"),
                        format!("{stem}_router"),
                        format!("{stem}_{var}"),
                    ]
                    .contains(token)
                        || (var != "router" && *token == var)
                })
                .map(|(_, p)| p.clone())
                .collect();
            if prefixes.is_empty() {
                prefixes.push(String::new());
            }
            let text = self.text(&path);
            let fn_name = text
                .lines()
                .skip(n as usize)
                .take(15)
                .find_map(|l| {
                    rx(r"^\s*(?:async\s+)?def\s+(\w+)")
                        .captures(l)
                        .map(|c| c[1].to_owned())
                })
                .unwrap_or_default();
            for inc in prefixes {
                let full = rx(r"/{2,}")
                    .replace_all(&format!("{inc}{own}{route}"), "/")
                    .into_owned();
                for m in &methods {
                    out.push((
                        path.clone(),
                        n,
                        vec![
                            m.clone(),
                            if full.is_empty() {
                                "/".into()
                            } else {
                                full.clone()
                            },
                        ],
                        fn_name.clone(),
                    ));
                }
            }
        }
        self.routes = Some(out.clone());
        out
    }

    /// An HTTP route: its handler (_route).
    pub fn route(&mut self, surface: &str) -> Ref {
        let t = names::key(surface);
        let (method, path) = match t.split_once(' ') {
            Some((m, p)) if names::METHODS.split('|').any(|x| x == m) => {
                (Some(m.to_owned()), p.to_owned())
            }
            _ => (None, t.clone()),
        };
        let path = path
            .trim_start_matches("…")
            .trim_start_matches("...")
            .to_owned();
        let tail = path
            .trim_end_matches("…")
            .trim_end_matches("...")
            .to_owned();
        let hits: Vec<Loc> = self
            .routes()
            .into_iter()
            .filter(|(_, _, mp, _)| method.as_ref().is_none_or(|m| *m == mp[0]))
            .filter(|(_, _, mp, _)| {
                mp[1] == path
                    || mp[1].ends_with(&path)
                    || (path.ends_with('…') && mp[1].starts_with(&tail))
            })
            .map(|(p, n, mp, f)| {
                let mut l = Loc::new("handler", &p, Some(n)).note(&if f.is_empty() {
                    format!("{} {}", mp[0], mp[1])
                } else {
                    format!("{f}: {} {}", mp[0], mp[1])
                });
                l.resolver = Some("routes".into());
                l
            })
            .collect();
        if hits.is_empty() {
            let mut r = Ref::new(surface, "route", "not_found");
            r.reason =
                "no handler for this route (FastAPI routers, OpenAPI files, nginx locations)"
                    .into();
            return r;
        }
        let mut r = Ref::new(
            surface,
            "route",
            if hits.len() == 1 {
                "resolved"
            } else {
                "ambiguous"
            },
        );
        if hits.len() > 1 {
            r.reason = format!("{} handlers match", hits.len());
        }
        r.locations = hits;
        r
    }

    /// A command or flag: the script it runs, the module, where a flag's defined (_cli, simplified).
    pub fn cli(&mut self, surface: &str) -> Ref {
        match names::command(surface) {
            Some(("file", f)) | Some(("module", f)) => {
                let path = if surface.contains(" -m ") {
                    format!("{}.py", f.replace('.', "/"))
                } else {
                    f
                };
                let mut r = self.file(&path, &[]);
                r.kind = "cli".into();
                r.surface = surface.to_owned();
                r
            }
            Some(("flag", flag)) => {
                let hits = self.grep(
                    &[
                        "-F",
                        "-e",
                        &format!("\"{flag}\""),
                        "-e",
                        &format!("'{flag}'"),
                    ],
                    &[],
                    50,
                );
                if hits.is_empty() {
                    let mut r = Ref::new(surface, "cli", "not_found");
                    r.reason = format!("no code defines {flag}");
                    return r;
                }
                let mut r = Ref::new(
                    surface,
                    "cli",
                    if hits.len() == 1 {
                        "resolved"
                    } else {
                        "ambiguous"
                    },
                );
                if hits.len() > 1 {
                    r.reason = format!("{} places define {flag}", hits.len());
                }
                r.locations = hits
                    .iter()
                    .take(12)
                    .map(|(p, n, _)| Loc::new("flag", p, Some(*n)))
                    .collect();
                r
            }
            _ => {
                // (an npm script: npm run x, the scripts in package.json)
                if let Some(c) = rx(r"^(?:npm|pnpm|yarn)\s+(?:run\s+)?([\w:.-]+)$")
                    .captures(&names::key(surface))
                {
                    let script = c[1].to_owned();
                    let hits = self.grep(
                        &["-F", "-e", &format!("\"{script}\":")],
                        &["package.json", "*/package.json"],
                        20,
                    );
                    if !hits.is_empty() {
                        let mut r = Ref::new(surface, "cli", "resolved");
                        r.locations = hits
                            .iter()
                            .take(4)
                            .map(|(p, n, _)| Loc::new("script", p, Some(*n)))
                            .collect();
                        return r;
                    }
                }
                let mut r = Ref::new(surface, "cli", "not_found");
                r.reason = "not a command this repository defines".into();
                r
            }
        }
    }

    /// A Kubernetes object the manifests define, by name (and kind) (_kube, without rendering charts).
    pub fn kube(&mut self, surface: &str) -> Ref {
        let (kind, name) = match names::kube(surface) {
            Some(("object", k, n)) => (Some(k), n),
            Some(("name", n, _)) => (None, n),
            _ => (None, names::key(surface)),
        };
        let files: Vec<String> = self
            .files()
            .0
            .iter()
            .filter(|f| f.ends_with(".yaml") || f.ends_with(".yml"))
            .cloned()
            .collect();
        let kind_re = rx(r"^kind:\s*(\w+)");
        let name_re = rx(&format!(
            r"^\s+name:\s*['\x22]?{}['\x22]?\s*$",
            regex::escape(&name)
        ));
        let mut hits = Vec::new();
        for f in files.iter().take(4000) {
            let text = self.text(f);
            let mut current: Option<(String, i64)> = None;
            let mut in_meta = false;
            for (i, line) in text.lines().enumerate() {
                if line.starts_with("---") {
                    current = None;
                    in_meta = false;
                }
                if let Some(c) = kind_re.captures(line) {
                    current = Some((c[1].to_owned(), i as i64 + 1));
                }
                if line.starts_with("metadata:") {
                    in_meta = true;
                } else if !line.starts_with(' ') && !line.is_empty() {
                    in_meta = line.starts_with("metadata:");
                }
                if in_meta
                    && name_re.is_match(line)
                    && let Some((k, _)) = &current
                    && kind.as_ref().is_none_or(|want| want == k)
                {
                    hits.push((f.clone(), i as i64 + 1, k.clone()));
                }
            }
        }
        // (a compose service of that name)
        if hits.is_empty() {
            for f in files.iter().filter(|f| f.contains("compose")) {
                let text = self.text(f);
                let svc = rx(&format!(r"^  {}:\s*$", regex::escape(&name)));
                if let Some(i) = text.lines().position(|l| svc.is_match(l)) {
                    let mut r = Ref::new(surface, "service", "resolved");
                    r.locations
                        .push(Loc::new("compose service", f, Some(i as i64 + 1)));
                    return r;
                }
            }
            let mut r = Ref::new(surface, "k8s", "not_found");
            r.reason = format!(
                "no manifest in {} defines {}{name}",
                self.base_name(),
                kind.map(|k| format!("a {k} ")).unwrap_or_default()
            );
            return r;
        }
        let mut r = Ref::new(
            surface,
            "k8s",
            if hits.len() == 1 {
                "resolved"
            } else {
                "ambiguous"
            },
        );
        r.data.kind = Some(hits[0].2.clone());
        r.data.name = Some(name);
        if hits.len() > 1 {
            r.reason = format!("{} manifests define it", hits.len());
        }
        r.locations = hits
            .iter()
            .take(12)
            .map(|(p, n, k)| Loc::new(k, p, Some(*n)))
            .collect();
        r
    }

    /// A YAML key path (a config key) where it's written (_config, simplified): its last key's line in YAML files.
    pub fn config(&mut self, surface: &str) -> Option<Ref> {
        let name = names::key(surface);
        let path = match names::kube(&name) {
            Some(("values", k, _)) | Some(("field", k, _)) => k,
            _ => name.clone(),
        };
        let keys: Vec<&str> = path.split('.').filter(|k| !k.is_empty()).collect();
        if keys.len() < 2 || keys.iter().any(|k| !rx(r"^[A-Za-z_][\w-]*$").is_match(k)) {
            return None;
        }
        let last = *keys.last()?;
        let hits = self.grep(
            &["-E", &format!(r"^[[:space:]]*{last}:")],
            &["*.yaml", "*.yml"],
            400,
        );
        let mut locs = Vec::new();
        for (p, n, _) in hits {
            let text = self.text(&p);
            if yaml_path_at(&text, n as usize).ends_with(&keys.join(".")) {
                locs.push(Loc::new("key", &p, Some(n)));
            }
        }
        if locs.is_empty() {
            return None;
        }
        let mut r = Ref::new(
            surface,
            "config",
            if locs.len() == 1 {
                "resolved"
            } else {
                "ambiguous"
            },
        );
        if locs.len() > 1 {
            r.reason = format!("{} files set it", locs.len());
        }
        r.locations = locs;
        Some(r)
    }
}

/// The dotted key path of a YAML line (1-based), by its indents.
fn yaml_path_at(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let Some(line) = lines.get(n.wrapping_sub(1)) else {
        return String::new();
    };
    let key_of = |l: &str| {
        l.trim_start()
            .trim_start_matches("- ")
            .split(':')
            .next()
            .unwrap_or("")
            .trim()
            .to_owned()
    };
    let mut path = vec![key_of(line)];
    let mut indent = line.len() - line.trim_start().len();
    for l in lines[..n - 1].iter().rev() {
        if l.trim().is_empty() || l.trim_start().starts_with('#') {
            continue;
        }
        let ind = l.len() - l.trim_start().len();
        if ind < indent && l.trim_end().ends_with(':') {
            path.push(key_of(l));
            indent = ind;
        }
        if ind == 0 && indent == 0 {
            break;
        }
    }
    path.reverse();
    path.join(".")
}

/// A symbol's definitions as a Ref: one is resolved; several are ambiguous, the session's own file's first.
fn symbol_ref(surface: &str, name: &str, mut locs: Vec<Loc>, touched: &[String]) -> Ref {
    locs.sort_by_key(|l| !touched.iter().any(|t| t.ends_with(&format!("/{}", l.path))));
    let defs: Vec<&Loc> = locs.iter().filter(|l| l.role != "used").collect();
    let mut r = Ref::new(
        surface,
        "symbol",
        if defs.len() <= 1 {
            "resolved"
        } else {
            "ambiguous"
        },
    );
    r.canonical = match defs.first() {
        Some(d) if defs.len() == 1 => format!("{}::{name}", d.path),
        _ => name.to_owned(),
    };
    if defs.len() > 1 {
        r.reason = format!("{} definitions", defs.len());
    }
    locs.truncate(30);
    r.locations = locs;
    r
}

/// What a line does with an UPPER_SNAKE name (ref_name_role).
pub fn name_role(path: &str, text: &str, name: &str) -> &'static str {
    let base = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let n = regex::escape(name);
    if path.to_lowercase().contains("doppler") {
        return "secret source";
    }
    if (base.starts_with(".env") || base.ends_with(".env"))
        && rx(&format!(r"^\s*(export\s+)?{n}\s*=")).is_match(text)
    {
        return "set";
    }
    if (base.ends_with(".yaml") || base.ends_with(".yml"))
        && (rx(&format!(r#"^\s*-?\s*["']?{n}["']?\s*[:=]"#)).is_match(text)
            || rx(&format!(r#"^\s*-?\s*name:\s*["']?{n}["']?\s*(#.*)?$"#)).is_match(text))
    {
        return "set";
    }
    if (base.starts_with("dockerfile")
        || base.ends_with(".dockerfile")
        || base.ends_with(".containerfile"))
        && rx(&format!(r"^\s*(ENV|ARG)\s+{n}\b")).is_match(text)
    {
        return "set";
    }
    if [".sh", ".bash", ".zsh", ".envrc"]
        .iter()
        .any(|e| base.ends_with(e))
        && rx(&format!(r"^\s*(export\s+)?{n}=")).is_match(text)
    {
        return "set";
    }
    if rx(&format!(
        r#"environ(?:\.get)?\s*[\[(]\s*["']{n}["']|getenv\(\s*["']{n}["']|env::var\(\s*"{n}"|process\.env(?:\.{n}\b|\[\s*["']{n}["'])|import\.meta\.env\.{n}\b|(?:validation_)?alias\s*=\s*["']{n}["']"#
    ))
    .is_match(text)
    {
        return "read";
    }
    let code = CODE_EXT.iter().any(|e| base.ends_with(e));
    if !code && rx(&format!(r"\$\{{?{n}\b")).is_match(text) {
        return "read";
    }
    if code && rx(&format!(r"^\s*(?:export\s+)?(?:pub\s+)?(?:(?:const|let|var|static|final)\s+)?{n}\s*(?::[^=]*)?=([^=]|$)")).is_match(text) {
        return "defined";
    }
    if base.ends_with(".md") || base.ends_with(".rst") || base.ends_with(".txt") {
        return "doc";
    }
    "used"
}

/// What kind of definition of name a line is, or None (ref_def_role).
pub fn def_role(path: &str, text: &str, name: &str) -> Option<&'static str> {
    let n = regex::escape(name);
    let m = |p: &str| rx(p).is_match(text);
    if m(&format!(
        r#"(?i)(create_table\(|__tablename__\s*=|CREATE\s+TABLE\s+(IF NOT EXISTS\s+)?)\s*["']?{n}\b"#
    )) {
        return Some("table");
    }
    if m(&format!(r#"(Column|ForeignKey)\(\s*["']{n}["']"#)) {
        return Some("column");
    }
    if m(&format!(r"^\s*(async\s+)?def\s+{n}\s*\(")) {
        return Some(if text.starts_with([' ', '\t']) {
            "method"
        } else {
            "function"
        });
    }
    if m(&format!(r"^\s*class\s+{n}\b")) || m(&format!(r"\b(class|struct|trait)\s+{n}\b")) {
        return Some("class");
    }
    if m(&format!(r"\b(interface|type|enum)\s+{n}\b")) {
        return Some("type");
    }
    if m(&format!(r"\b(function|fn|func)\s+(\([^)]*\)\s*)?{n}\b")) {
        return Some("function");
    }
    if m(&format!(r"^(export\s+)?(const|let|var)\s+{n}\b")) || m(&format!(r"^{n}\s*(:[^=]*)?=[^=]"))
    {
        return Some("variable");
    }
    if m(&format!(r"self\.{n}\s*(:[^=]*)?=[^=]")) {
        return Some("attribute");
    }
    if m(&format!(
        r"^\s+(readonly\s+|public\s+|private\s+)?{n}\??\s*:"
    )) && !path.ends_with(".sql")
    {
        return Some("field");
    }
    None
}

/// A folder's files outside git, breadth first, up to most.
fn walk(root: &str, most: usize) -> Vec<String> {
    const SKIP: &[&str] = &[
        "node_modules",
        "__pycache__",
        "target",
        "build",
        "dist",
        "venv",
        "vendor",
        ".git",
        ".baude",
    ];
    let mut out = Vec::new();
    let mut queue = std::collections::VecDeque::from([String::new()]);
    while let Some(rel) = queue.pop_front() {
        let Ok(read) = std::fs::read_dir(Path::new(root).join(&rel)) else {
            continue;
        };
        for e in read.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if !SKIP.contains(&name.as_str()) {
                    queue.push_back(path);
                }
            } else {
                out.push(path);
                if out.len() >= most {
                    return out;
                }
            }
        }
    }
    out
}

// ----------------------------------------------------------------------------------- Claude Code's own names --

/// Claude Code's tools as Signal describes them, with no schema fetched (its catalogue's built-ins).
pub fn tool(surface: &str) -> Ref {
    let name = surface.trim_end_matches(" tool").to_owned();
    let name = if name == "Task" {
        "Agent".to_owned()
    } else {
        name
    };
    let known = tool_catalog().is_some_and(|(t, _, _)| t.contains_key(&name));
    if !known && !names::TOOL_NAMES.contains(&name.as_str()) && !name.starts_with("mcp__") {
        let mut r = Ref::new(surface, "tool", "not_found");
        r.reason = "no tool by this name in Claude Code".into();
        return r;
    }
    let mut r = Ref::new(surface, "tool", "resolved");
    r.canonical = name.clone();
    r.data.tool = Some(name.clone());
    if let Some((tools, cli, sdk)) = tool_catalog()
        && let Some(entry) = tools.get(&name)
    {
        r.data.description = entry.description.clone();
        r.data.permission = entry.permission;
        r.data.anchor = entry.anchor.clone();
        r.data.source = entry.source.clone();
        r.data.input = entry.input.clone();
        r.data.input_text = entry.input_text.clone();
        r.data.output_text = entry.output_text.clone();
        r.data.cli = Some(cli);
        r.data.sdk = sdk;
        return r;
    }
    let (desc, asks) = match name.as_str() {
        "Agent" => (
            "Launches a subagent to handle a task on its own, in its own context; only its final message comes back",
            false,
        ),
        "Bash" => ("Runs a shell command", true),
        "Read" => ("Reads a file", false),
        "Write" => ("Writes a file", true),
        "Edit" | "MultiEdit" => ("Edits a file by replacing exact text", true),
        "Glob" => ("Finds files by name pattern", false),
        "Grep" => ("Searches file contents (ripgrep)", false),
        "TodoWrite" => ("Keeps a structured task list for the session", false),
        "WebFetch" => ("Fetches a web page and reads it with a prompt", true),
        "WebSearch" => ("Searches the web", true),
        "NotebookEdit" => ("Edits a Jupyter notebook's cell", true),
        "Skill" => ("Runs one of the skills available here", false),
        _ => ("", false),
    };
    if !desc.is_empty() {
        r.data.description = Some(desc.into());
        r.data.permission = Some(asks);
    }
    r
}

/// A subagent type or skill definition read from `.claude/agents` or `.claude/skills`.
#[derive(Clone, Debug, Default)]
pub struct AgentDef {
    pub name: Option<String>,
    pub description: Option<String>,
    pub model: Option<String>,
    pub tools: Option<String>,
    pub built_in: bool,
    pub path: Option<String>,
}

/// The subagent types and skills defined here (.claude/agents, .claude/skills; the user's too) and built in.
#[derive(Default, Clone)]
pub struct Agents {
    pub agents: BTreeMap<String, AgentDef>,
    pub skills: BTreeMap<String, AgentDef>,
}

impl Agents {
    pub fn read(root: &str) -> Self {
        let mut out = Self::default();
        for (name, desc) in names::SUBAGENTS_BUILT_IN {
            out.agents.insert(
                (*name).into(),
                AgentDef {
                    description: Some((*desc).into()),
                    built_in: true,
                    ..AgentDef::default()
                },
            );
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let claude =
            std::env::var("CLAUDE_CONFIG_DIR").unwrap_or_else(|_| format!("{home}/.claude"));
        for base in [format!("{root}/.claude"), claude] {
            if let Ok(read) = std::fs::read_dir(format!("{base}/agents")) {
                for e in read.flatten() {
                    let p = e.path();
                    if p.extension().is_some_and(|x| x == "md") {
                        let mut d = frontmatter(&p);
                        let name = d.name.clone().unwrap_or_else(|| {
                            p.file_stem()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned()
                        });
                        d.path = Some(p.to_string_lossy().into_owned());
                        out.agents.entry(name).or_insert(d);
                    }
                }
            }
            if let Ok(read) = std::fs::read_dir(format!("{base}/skills")) {
                for e in read.flatten() {
                    let p = e.path().join("SKILL.md");
                    if p.exists() {
                        let mut d = frontmatter(&p);
                        d.path = Some(p.to_string_lossy().into_owned());
                        out.skills
                            .entry(e.file_name().to_string_lossy().into_owned())
                            .or_insert(d);
                    }
                }
            }
        }
        out
    }

    pub fn agent_names(&self) -> Vec<String> {
        self.agents.keys().cloned().collect()
    }

    pub fn skill_names(&self) -> Vec<String> {
        self.skills.keys().cloned().collect()
    }

    /// A subagent type's or skill's card (_definition).
    pub fn definition(&self, surface: &str, kind: &str) -> Ref {
        let found = if kind == "subagent" {
            self.agents.get(surface)
        } else {
            self.skills.get(surface)
        };
        let Some(d) = found else {
            let mut r = Ref::new(surface, kind, "not_found");
            r.reason = format!(
                "no {} by this name here",
                if kind == "subagent" {
                    "subagent type"
                } else {
                    "skill"
                }
            );
            return r;
        };
        let mut r = Ref::new(surface, kind, "resolved");
        r.data.name = d.name.clone();
        r.data.description = d.description.clone();
        r.data.model = d.model.clone();
        r.data.tools = d.tools.clone();
        r.data.built_in = d.built_in.then_some(true);
        r.data.path = d.path.clone();
        if let Some(path) = &d.path {
            r.locations.push(Loc::new("definition", path, Some(1)));
        }
        r
    }
}

/// A markdown file's YAML frontmatter as flat strings.
fn frontmatter(path: &Path) -> AgentDef {
    let mut out = AgentDef::default();
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    let mut lines = text.lines();
    if lines.next() != Some("---") {
        return out;
    }
    for line in lines {
        if line == "---" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let val = v.trim().trim_matches('"').to_owned();
            match k.trim() {
                "name" => out.name = Some(val),
                "description" => out.description = Some(val),
                "model" => out.model = Some(val),
                "tools" => out.tools = Some(val),
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles() {
        assert_eq!(name_role("a/.env", "SVC_X=1", "SVC_X"), "set");
        assert_eq!(
            name_role("a/b.py", "x = os.environ[\"SVC_X\"]", "SVC_X"),
            "read"
        );
        assert_eq!(
            name_role("a/b.py", "STALE_AFTER = 600", "STALE_AFTER"),
            "defined"
        );
        assert_eq!(
            name_role("compose.yaml", "      SVC_X: ${SVC_X}", "SVC_X"),
            "set"
        );
        assert_eq!(def_role("a.py", "def tick():", "tick"), Some("function"));
        assert_eq!(
            def_role("a.py", "    def claim(self):", "claim"),
            Some("method")
        );
        assert_eq!(
            def_role("a.py", "class JobQueue:", "JobQueue"),
            Some("class")
        );
        assert_eq!(def_role("a.py", "tick()", "tick"), None);
    }

    #[test]
    fn yaml_paths() {
        let text = "runner:\n  timeout: 30\n  other: 1\n";
        assert_eq!(yaml_path_at(text, 2), "runner.timeout");
    }
}

// ------------------------------------------------------------------------------ tool schemas (ToolCatalog) --

/// Where tool schemas are kept, a folder per Claude Code version (signalrefs.tool_dir).
pub fn tool_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share")
        })
        .join("baude/tool-schemas")
}

/// The installed Claude Code's version (claude --version), or None.
pub fn claude_version() -> Option<String> {
    static VERSION: LazyLock<Option<String>> = LazyLock::new(|| {
        let exe = std::env::var("BAUDE_CLAUDE").unwrap_or_else(|_| "claude".into());
        let out = std::process::Command::new(exe)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .output()
            .ok()?;
        rx(r"\b\d+\.\d+\.\d+\b")
            .find(&String::from_utf8_lossy(&out.stdout))
            .map(|m| m.as_str().to_owned())
    });
    VERSION.clone()
}

/// Parsed SDK/docs metadata for one Claude Code tool.
#[derive(Clone, Debug, Default)]
pub struct ToolInfo {
    pub description: Option<String>,
    pub permission: Option<bool>,
    pub anchor: Option<String>,
    pub source: Option<String>,
    pub input: Option<Vec<ToolField>>,
    pub input_text: Option<String>,
    pub output_text: Option<String>,
}

/// The top-level fields of a generated TypeScript interface body (_ts_fields).
fn ts_fields(body: &str) -> Vec<ToolField> {
    let lines: Vec<&str> = body.split('\n').collect();
    let field = rx(r#"^  ("?[\w$-]+"?)(\??): (.*)$"#);
    let (mut out, mut doc, mut i) = (Vec::new(), String::new(), 0);
    while i < lines.len() {
        let line = lines[i];
        if line.starts_with("  /**") {
            let mut chunk = vec![line];
            while !lines[i].contains("*/") && i + 1 < lines.len() {
                i += 1;
                chunk.push(lines[i]);
            }
            let strip = rx(r"^\s*(/\*\*|\*/|\*)\s?");
            doc = chunk
                .iter()
                .map(|c| strip.replace(c, "").replace("*/", "").trim().to_owned())
                .collect::<Vec<_>>()
                .join(" ")
                .trim()
                .to_owned();
        } else if let Some(c) = field.captures(line) {
            let mut text = c[3].to_owned();
            let mut depth = text.matches('{').count() as i64 - text.matches('}').count() as i64;
            while (depth > 0 || !text.trim_end().ends_with(';')) && i + 1 < lines.len() {
                i += 1;
                text.push('\n');
                text.push_str(lines[i]);
                depth +=
                    lines[i].matches('{').count() as i64 - lines[i].matches('}').count() as i64;
            }
            let typ = rx(r"\s+")
                .replace_all(&rx(r"(?s)/\*\*.*?\*/").replace_all(&text, ""), " ")
                .trim()
                .trim_end_matches(';')
                .trim()
                .to_owned();
            out.push(ToolField {
                name: c[1].trim_matches('"').to_owned(),
                kind: typ,
                required: c[2].is_empty(),
                doc: std::mem::take(&mut doc),
            });
        } else if !line.trim().is_empty() && !line.starts_with("  ") {
            doc.clear();
        }
        i += 1;
    }
    out
}

/// {tool: ToolInfo} from the SDK's sdk-tools.d.ts (tool_parse_sdk).
fn parse_sdk(text: &str) -> BTreeMap<String, ToolInfo> {
    let head = rx(r"(?m)^export (?:interface (\w+) \{|type (\w+) =)");
    let starts: Vec<(usize, String, bool)> = head
        .captures_iter(text)
        .map(|c| {
            let m = c.get(0).unwrap();
            let iface = c.get(1).is_some();
            (
                m.start(),
                c.get(1).or(c.get(2)).unwrap().as_str().to_owned(),
                iface,
            )
        })
        .collect();
    let mut tools: BTreeMap<String, ToolInfo> = BTreeMap::new();
    let next_doc = rx(r"(?s)\n/\*\*(?:[^*]|\*[^/])*\*/\s*$");
    for (k, (at, name, iface)) in starts.iter().enumerate() {
        let end = starts.get(k + 1).map_or(text.len(), |s| s.0);
        let chunk = next_doc.replace(&text[*at..end], "").trim_end().to_owned();
        for (suffix, is_input) in [("Input", true), ("Output", false)] {
            if !name.ends_with(suffix) || name == "ToolInputSchemas" || name == "ToolOutputSchemas"
            {
                continue;
            }
            let base = &name[..name.len() - suffix.len()];
            let tool = match base {
                "FileRead" => "Read",
                "FileEdit" => "Edit",
                "FileWrite" => "Write",
                "Mcp" => continue,
                "ListMcpResources" => "ListMcpResourcesTool",
                "ReadMcpResource" => "ReadMcpResourceTool",
                other => other,
            };
            let entry = tools.entry(tool.to_owned()).or_default();
            if is_input {
                if *iface && let (Some(a), Some(b)) = (chunk.find('{'), chunk.rfind('}')) {
                    entry.input = Some(ts_fields(&chunk[a + 1..b]));
                }
                entry.input_text = Some(chunk.trim().to_owned());
            } else {
                entry.output_text = Some(chunk.trim().to_owned());
            }
        }
    }
    tools
}

/// {tool: ToolInfo} from the docs' tools reference table (tool_parse_docs).
fn parse_docs(text: &str) -> BTreeMap<String, ToolInfo> {
    let row = rx(r"(?m)^\| `([\w-]+)` \| (.*?) \| (Yes|No)[^|]*\|\s*$");
    let mut out = BTreeMap::new();
    for c in row.captures_iter(text) {
        let desc = c[2].to_owned();
        let anchor = rx(r"\(#([\w-]+)\)")
            .captures(&desc)
            .map(|a| a[1].to_owned());
        let desc = rx(r"\[([^\]]+)\]\([^)]*\)")
            .replace_all(&desc, "$1")
            .into_owned();
        let desc = rx(r"\s*See [^.|]*(behavior|tool)[^.|]*(\.|$)")
            .replace_all(&desc, "")
            .trim()
            .to_owned();
        out.insert(
            c[1].to_owned(),
            ToolInfo {
                description: Some(desc),
                permission: Some(&c[3] == "Yes"),
                anchor,
                ..ToolInfo::default()
            },
        );
    }
    out
}

/// The tools of the installed Claude Code from the cached SDK types and docs (ToolCatalog.load): their data, and the
/// CLI and SDK versions they're of.
pub fn tool_catalog() -> Option<(BTreeMap<String, ToolInfo>, String, Option<String>)> {
    let root = tool_dir();
    let mut folder = claude_version()
        .map(|v| root.join(v))
        .filter(|f| f.is_dir());
    if folder.is_none() {
        let mut older: Vec<String> = std::fs::read_dir(&root)
            .ok()?
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        older.sort_by_key(|v| {
            v.split('.')
                .map(|x| x.parse::<u64>().unwrap_or(0))
                .collect::<Vec<_>>()
        });
        folder = older.last().map(|v| root.join(v));
    }
    let folder = folder?;
    let sdk = std::fs::read_to_string(folder.join("sdk-tools.d.ts"))
        .map(|t| parse_sdk(&t))
        .unwrap_or_default();
    let docs = std::fs::read_to_string(folder.join("tools-reference.md"))
        .map(|t| parse_docs(&t))
        .unwrap_or_default();
    let mut tools: BTreeMap<String, ToolInfo> = BTreeMap::new();
    for name in sdk.keys().chain(docs.keys()) {
        let mut entry = docs.get(name).cloned().unwrap_or_default();
        if let Some(s) = sdk.get(name) {
            if s.input.is_some() {
                entry.input = s.input.clone();
            }
            if s.input_text.is_some() {
                entry.input_text = s.input_text.clone();
            }
            if s.output_text.is_some() {
                entry.output_text = s.output_text.clone();
            }
        }
        entry.source = Some("anthropic".into());
        tools.insert(name.clone(), entry);
    }
    let sdk_version = std::fs::read_to_string(folder.join("sdk-version"))
        .ok()
        .map(|s| s.trim().to_owned());
    let cli = folder.file_name()?.to_string_lossy().into_owned();
    (!tools.is_empty()).then_some((tools, cli, sdk_version))
}

#[derive(Deserialize)]
struct NpmLatest {
    version: Option<String>,
}

/// The Agent SDK's types and the docs' tools reference fetched for this CLI into tool_dir() (tool_fetch: curl and
/// tar, from npm's registry): Ok(what happened) or Err(why).
pub fn tool_fetch() -> Result<String, String> {
    let cli = claude_version().unwrap_or_else(|| "unknown".into());
    let parts: Vec<&str> = cli.split('.').collect();
    let version = (parts.len() == 3 && parts[0] == "2" && parts[1] == "1")
        .then(|| format!("0.3.{}", parts[2]));
    let folder = tool_dir().join(&cli);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let base = "https://registry.npmjs.org/@anthropic-ai/claude-agent-sdk";
    let get = |url: &str, to: &std::path::Path| {
        std::process::Command::new("curl")
            .args(["-fsSL", "--max-time", "60", "-A", "baude", "-o"])
            .arg(to)
            .arg(url)
            .status()
            .is_ok_and(|s| s.success())
    };
    let tgz = folder.join("sdk.tgz");
    let mut sdk = version.clone();
    if !sdk
        .as_ref()
        .is_some_and(|v| get(&format!("{base}/-/claude-agent-sdk-{v}.tgz"), &tgz))
    {
        let latest = folder.join("latest.json");
        if !get(&format!("{base}/latest"), &latest) {
            return Err("couldn't fetch the tool schemas: npm's registry didn't answer".into());
        }
        let v = std::fs::read_to_string(&latest)
            .ok()
            .and_then(|t| serde_json::from_str::<NpmLatest>(&t).ok())
            .and_then(|j| j.version)
            .ok_or("couldn't fetch the tool schemas: no version")?;
        let _ = std::fs::remove_file(&latest);
        if !get(&format!("{base}/-/claude-agent-sdk-{v}.tgz"), &tgz) {
            return Err("couldn't fetch the tool schemas".into());
        }
        sdk = Some(v);
    }
    let ok = std::process::Command::new("tar")
        .args(["-xzf"])
        .arg(&tgz)
        .args(["-C"])
        .arg(&folder)
        .args([
            "--strip-components=1",
            "package/sdk-tools.d.ts",
            "package/manifest.json",
        ])
        .status()
        .is_ok_and(|s| s.success());
    let _ = std::fs::remove_file(&tgz);
    if !ok {
        return Err("couldn't fetch the tool schemas: the package wasn't readable".into());
    }
    let _ = std::fs::write(folder.join("sdk-version"), sdk.clone().unwrap_or_default());
    get(
        "https://code.claude.com/docs/en/tools-reference.md",
        &folder.join("tools-reference.md"),
    );
    Ok(format!(
        "Agent SDK {} and the tools reference",
        sdk.unwrap_or_default()
    ))
}

// ------------------------------------------------------------------- where a name runs (lookupkube.kube_running) --

/// A workload running in one of your local clusters.
#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    pub context: String,
    pub namespace: String,
    pub kind: String,
    pub name: String,
    pub state: String,
    pub ok: bool,
}

impl Running {
    /// "<kind> <name> · <context> · <namespace> · <state>".
    pub fn text(&self) -> String {
        format!(
            "{} {} · {} · {} · {}",
            self.kind, self.name, self.context, self.namespace, self.state
        )
    }

    pub fn tip(&self) -> String {
        format!(
            "Open it in the Kubernetes view: {}, namespace {}",
            self.context, self.namespace
        )
    }
}

#[derive(Default, Deserialize)]
struct KubeConfig {
    #[serde(default)]
    clusters: Vec<KubeClusterEntry>,
    #[serde(default)]
    contexts: Vec<KubeContextEntry>,
}

#[derive(Default, Deserialize)]
struct KubeClusterEntry {
    name: Option<String>,
    cluster: Option<KubeClusterDetail>,
}

#[derive(Default, Deserialize)]
struct KubeClusterDetail {
    server: Option<String>,
}

#[derive(Default, Deserialize)]
struct KubeContextEntry {
    name: Option<String>,
    context: Option<KubeContextDetail>,
}

#[derive(Default, Deserialize)]
struct KubeContextDetail {
    cluster: Option<String>,
}

#[derive(Default, Deserialize)]
struct KubeList {
    #[serde(default)]
    items: Vec<KubeObject>,
}

#[derive(Default, Deserialize)]
struct KubeObject {
    #[serde(default)]
    metadata: KubeMetadata,
    #[serde(default)]
    spec: KubeSpec,
    #[serde(default)]
    status: KubeStatus,
}

#[derive(Default, Deserialize)]
struct KubeMetadata {
    name: Option<String>,
    namespace: Option<String>,
}

#[derive(Default, Deserialize)]
struct KubeSpec {
    suspend: Option<bool>,
    replicas: Option<i64>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KubeStatus {
    desired_number_scheduled: Option<i64>,
    number_ready: Option<i64>,
    ready_replicas: Option<i64>,
}

/// Where workloads called one of names run in your local clusters (a context whose API server is on this machine,
/// never a remote one; only reads: kubectl get --raw); nothing without kubectl. Blocking: call off the main loop.
pub fn kube_running(names: &[String]) -> Vec<Running> {
    let kubectl = std::env::var("BAUDE_KUBECTL").unwrap_or_else(|_| "kubectl".into());
    let run = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new(&kubectl)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let Some(config) = run(&["config", "view", "-o", "json"]) else {
        return Vec::new();
    };
    let config: KubeConfig = serde_json::from_str(&config).unwrap_or_default();
    let servers: BTreeMap<String, String> = config
        .clusters
        .into_iter()
        .filter_map(|c| Some((c.name?, c.cluster?.server?)))
        .collect();
    let local = |server: &str| {
        let host = server
            .split("://")
            .nth(1)
            .unwrap_or(server)
            .split(['/', ':'])
            .next()
            .unwrap_or("");
        matches!(
            host,
            "localhost" | "0.0.0.0" | "host.docker.internal" | "kubernetes.docker.internal"
        ) || host.ends_with(".localhost")
            || host.starts_with("127.")
    };
    let contexts: Vec<String> = config
        .contexts
        .into_iter()
        .filter(|c| {
            c.context
                .as_ref()
                .and_then(|d| d.cluster.as_deref())
                .and_then(|n| servers.get(n))
                .is_some_and(|s| local(s))
        })
        .filter_map(|c| c.name)
        .collect();
    const RUNS: &[(&str, &str)] = &[
        ("Deployment", "/apis/apps/v1/deployments"),
        ("StatefulSet", "/apis/apps/v1/statefulsets"),
        ("DaemonSet", "/apis/apps/v1/daemonsets"),
        ("CronJob", "/apis/batch/v1/cronjobs"),
    ];
    let mut out = Vec::new();
    for context in contexts {
        for (kind, path) in RUNS {
            let Some(list) = run(&[
                "--context",
                &context,
                "get",
                "--raw",
                path,
                "--request-timeout=5s",
            ]) else {
                continue;
            };
            let list: KubeList = serde_json::from_str(&list).unwrap_or_default();
            for o in list.items {
                let name = o.metadata.name.unwrap_or_default();
                if !names.contains(&name) {
                    continue;
                }
                let (state, ok) = if *kind == "CronJob" {
                    if o.spec.suspend == Some(true) {
                        (crate::copy::say("lookup.kube_suspended", &[]), false)
                    } else {
                        (crate::copy::say("lookup.kube_not_run_yet", &[]), true)
                    }
                } else {
                    let (want, ready) = if *kind == "DaemonSet" {
                        (
                            o.status.desired_number_scheduled.unwrap_or(0),
                            o.status.number_ready.unwrap_or(0),
                        )
                    } else {
                        (
                            o.spec.replicas.unwrap_or(1),
                            o.status.ready_replicas.unwrap_or(0),
                        )
                    };
                    if want == 0 {
                        (crate::copy::say("lookup.kube_scaled_to_0", &[]), false)
                    } else {
                        (
                            crate::copy::say(
                                "lookup.kube_ready",
                                &[("ready", ready.into()), ("want", want.into())],
                            ),
                            ready >= want,
                        )
                    }
                };
                out.push(Running {
                    context: context.clone(),
                    namespace: o.metadata.namespace.unwrap_or_default(),
                    kind: (*kind).to_owned(),
                    name,
                    state,
                    ok,
                });
            }
        }
    }
    out
}
