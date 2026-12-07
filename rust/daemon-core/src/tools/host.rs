//! The tools of an agent that runs on another host (agentproxy's ProxiedProc), as Python's hosttools: Read, Write,
//! Edit, Bash, Grep and Glob, an MCP server on stdin and stdout run on the chat's host, in the chat's folder
//! (`baude-daemon tools --cwd <folder> --only <names>`). Each is called by the agent as mcp__host__<tool>, asked for
//! first as any tool of its is.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant, UNIX_EPOCH},
};

use serde_json::{Value, json};

use super::Error;

/// The server's name: its tools are mcp__host__Read, ...
pub(crate) const NAME: &str = "host";
pub(crate) const TOOLS: [&str; 6] = ["Read", "Write", "Edit", "Bash", "Grep", "Glob"];
const READ_LINES: i64 = 2000;
const BASH_S: i64 = 120;
const BASH_MAX_S: i64 = 600;
/// Characters of a command's output, or a search's, given back.
const OUT_MAX: usize = 30000;

/// The tools of TOOLS a --tools list names (None: all of them), in TOOLS' order; another name for one of them
/// (MultiEdit, LS, Exec) as itself.
pub(crate) fn wanted(tools: Option<&[String]>) -> Vec<String> {
    let Some(tools) = tools else {
        return TOOLS.iter().map(|t| t.to_string()).collect();
    };
    let names: Vec<&str> = tools
        .iter()
        .map(|t| match t.trim() {
            "MultiEdit" => "Edit",
            "LS" => "Glob",
            "Exec" => "Bash",
            other => other,
        })
        .collect();
    TOOLS
        .iter()
        .filter(|t| names.contains(t))
        .map(|t| t.to_string())
        .collect()
}

fn schema(name: &str) -> Value {
    let s = |d: &str| json!({"type": "string", "description": d});
    let (description, properties, required) = match name {
        "Read" => (
            "Read a text file: its lines, numbered (from offset, limit of them; 2000 at most).",
            json!({"file_path": s("The file: absolute, or from the working folder"),
                   "offset": {"type": "integer", "description": "The line to start at (1 is the first)"},
                   "limit": {"type": "integer", "description": "How many lines"}}),
            json!(["file_path"]),
        ),
        "Write" => (
            "Write a file, all of it (made, or replaced).",
            json!({"file_path": {"type": "string"}, "content": {"type": "string"}}),
            json!(["file_path", "content"]),
        ),
        "Edit" => (
            "Replace text in a file: old_string, which must be there once (or every time, with replace_all), by new_string.",
            json!({"file_path": {"type": "string"}, "old_string": {"type": "string"},
                   "new_string": {"type": "string"}, "replace_all": {"type": "boolean"}}),
            json!(["file_path", "old_string", "new_string"]),
        ),
        "Bash" => (
            "Run a shell command in the working folder: its output and exit status.",
            json!({"command": {"type": "string"},
                   "timeout": {"type": "integer", "description": "Seconds (default 120, 600 at most)"}}),
            json!(["command"]),
        ),
        "Grep" => (
            "Search files for a regular expression: the matching lines, as path:line:text.",
            json!({"pattern": {"type": "string"},
                   "path": s("A folder or file (default: the working folder)"),
                   "glob": s("Only files whose names match, as *.py")}),
            json!(["pattern"]),
        ),
        _ => (
            "Files whose paths match a pattern (**/*.py, say), newest first.",
            json!({"pattern": {"type": "string"}, "path": {"type": "string"}}),
            json!(["pattern"]),
        ),
    };
    json!({"name": name, "description": description,
           "inputSchema": {"type": "object", "properties": properties, "required": required}})
}

fn os(e: io::Error, path: Option<&Path>) -> Error {
    Error::os(crate::state::os_text(&e, path))
}

fn int_or(v: &Value, default: i64) -> Result<i64, Error> {
    if !crate::state::truthy(v) {
        return Ok(default);
    }
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .ok_or_else(|| Error::value("int too large")),
        Value::Bool(b) => Ok(*b as i64),
        Value::String(s) => s
            .trim()
            .parse()
            .map_err(|_| Error::value(format!("invalid integer: {s:?}"))),
        other => Err(Error::value(format!("expected an integer, got {other}"))),
    }
}

/// str(v or ""): a string as it is, anything else as JSON says it.
fn str_or_empty(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v if !crate::state::truthy(v) => String::new(),
        v => v.to_string(),
    }
}

/// Text as Python's text mode reads it: \r\n and \r as \n.
fn universal(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn cut(text: &str) -> String {
    let n = text.chars().count();
    if n <= OUT_MAX {
        return text.to_owned();
    }
    let head: String = text.chars().take(OUT_MAX).collect();
    format!("{head}\n(… {} more characters)", n - OUT_MAX)
}

/// os.path.normpath of a path.
fn normpath(p: &Path) -> PathBuf {
    let abs = p.is_absolute();
    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                if parts.last().is_some_and(|l| l != "..") {
                    parts.pop();
                } else if !abs {
                    parts.push("..".into());
                }
            }
            std::path::Component::Normal(n) => parts.push(n.to_owned()),
            _ => {}
        }
    }
    let mut out = PathBuf::from(if abs { "/" } else { "" });
    for p in parts {
        out.push(p);
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

fn expanduser(p: &str) -> String {
    if p == "~" || p.starts_with("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return format!("{}{}", home.to_string_lossy(), &p[1..]);
        }
    }
    p.to_owned()
}

/// Glob match on a name (*, ?, [seq], [!seq]); a pattern glob can't parse matches only literally.
fn matches_glob(name: &str, pattern: &str) -> bool {
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: false,
        require_literal_leading_dot: false,
    };
    // (fnmatch's: `*` matches anything, `/` too, so `**` is `*`; glob's crate only takes `**` as a whole part)
    let mut pattern = pattern.to_owned();
    while pattern.contains("**") {
        pattern = pattern.replace("**", "*");
    }
    glob::Pattern::new(&pattern).map_or(name == pattern, |p| p.matches_with(name, options))
}

/// Files under where (where itself if it's a file), as os.walk finds them: hidden folders, node_modules and
/// __pycache__ left out; glob: only names that match it.
fn files(where_: &Path, glob: Option<&str>) -> Vec<PathBuf> {
    if where_.is_file() {
        return vec![where_.to_owned()];
    }
    let mut out = Vec::new();
    let mut stack = vec![where_.to_owned()];
    while let Some(root) = stack.pop() {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        let (mut dirs, mut names) = (Vec::new(), Vec::new());
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            // (os.walk: a link to a folder is listed as a folder, not gone into)
            if e.path().is_dir() {
                if !e.file_type().is_ok_and(|t| t.is_symlink())
                    && !name.starts_with('.')
                    && name != "node_modules"
                    && name != "__pycache__"
                {
                    dirs.push(e.path());
                }
            } else {
                names.push(name);
            }
        }
        for n in names {
            if glob.is_none_or(|g| matches_glob(&n, g)) {
                out.push(root.join(n));
            }
        }
        stack.extend(dirs.into_iter().rev());
    }
    out
}

struct Tools {
    cwd: PathBuf,
    only: Vec<String>,
}

impl Tools {
    fn path(&self, p: &Value) -> Result<PathBuf, Error> {
        let p = p
            .as_str()
            .filter(|p| !p.is_empty())
            .ok_or_else(|| Error::value("no path given"))?;
        Ok(normpath(&self.cwd.join(expanduser(p))))
    }

    fn call(&self, name: &str, a: &Value) -> Result<String, Error> {
        if !self.only.iter().any(|t| t == name) {
            return Err(Error::value(format!("no tool {name}")));
        }
        match name {
            "Read" => self.read(a),
            "Write" => self.write(a),
            "Edit" => self.edit(a),
            "Bash" => self.bash(a),
            "Grep" => self.grep(a),
            _ => self.glob(a),
        }
    }

    fn read(&self, a: &Value) -> Result<String, Error> {
        let path = self.path(&a["file_path"])?;
        let start = int_or(&a["offset"], 1)?.max(1);
        let count = int_or(&a["limit"], READ_LINES)?.clamp(1, READ_LINES);
        let bytes = fs::read(&path).map_err(|e| os(e, Some(&path)))?;
        let text = universal(&String::from_utf8_lossy(&bytes));
        let mut out = Vec::new();
        for (i, line) in text.split_inclusive('\n').enumerate() {
            let n = i as i64 + 1;
            if n >= start + count {
                break;
            }
            if n >= start {
                out.push(format!("{n:6}\t{}", line.trim_end_matches('\n')));
            }
        }
        Ok(if out.is_empty() {
            "(no lines there)".into()
        } else {
            out.join("\n")
        })
    }

    fn write(&self, a: &Value) -> Result<String, Error> {
        let path = self.path(&a["file_path"])?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| os(e, Some(dir)))?;
        }
        fs::write(&path, str_or_empty(&a["content"])).map_err(|e| os(e, Some(&path)))?;
        Ok(format!("wrote {}", path.display()))
    }

    fn edit(&self, a: &Value) -> Result<String, Error> {
        let path = self.path(&a["file_path"])?;
        let (old, new) = (
            str_or_empty(&a["old_string"]),
            str_or_empty(&a["new_string"]),
        );
        let bytes = fs::read(&path).map_err(|e| os(e, Some(&path)))?;
        let text = String::from_utf8(bytes).map_err(|e| Error::value(e.to_string()))?;
        let text = universal(&text);
        let found = if old.is_empty() {
            0
        } else {
            text.matches(old.as_str()).count()
        };
        if found == 0 {
            return Err(Error::value(format!(
                "old_string isn't in {}",
                path.display()
            )));
        }
        let all = crate::state::truthy(&a["replace_all"]);
        if found > 1 && !all {
            return Err(Error::value(format!(
                "old_string is in {} {found} times: give more of it, or replace_all",
                path.display()
            )));
        }
        let changed = if all {
            text.replace(old.as_str(), &new)
        } else {
            text.replacen(old.as_str(), &new, 1)
        };
        fs::write(&path, changed).map_err(|e| os(e, Some(&path)))?;
        Ok(format!(
            "edited {} ({} replaced)",
            path.display(),
            if all { found } else { 1 }
        ))
    }

    fn bash(&self, a: &Value) -> Result<String, Error> {
        let timeout = int_or(&a["timeout"], BASH_S)?.clamp(1, BASH_MAX_S);
        let mut child = Command::new("/bin/bash")
            .args(["-c", &str_or_empty(&a["command"])])
            .current_dir(&self.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| os(e, Some(Path::new("/bin/bash"))))?;
        let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let read_out = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = out.read_to_end(&mut b);
            b
        });
        let read_err = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = err.read_to_end(&mut b);
            b
        });
        let until = Instant::now() + Duration::from_secs(timeout as u64);
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| os(e, None))? {
                break Some(status);
            }
            if Instant::now() >= until {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let (out, err) = (
            read_out.join().unwrap_or_default(),
            read_err.join().unwrap_or_default(),
        );
        let Some(status) = status else {
            // (Python's TimeoutExpired keeps what was said as bytes, never given back)
            return Ok(format!("{}\n(stopped after {timeout} s)", cut("")));
        };
        let (out, err) = (
            universal(&String::from_utf8_lossy(&out)),
            universal(&String::from_utf8_lossy(&err)),
        );
        let mut said = out.clone();
        if !err.is_empty() {
            if !out.is_empty() {
                said.push('\n');
            }
            said.push_str(&err);
        }
        use std::os::unix::process::ExitStatusExt;
        let code = status
            .code()
            .unwrap_or_else(|| -status.signal().unwrap_or(0));
        Ok(cut(&said)
            + &if code != 0 {
                format!("\n(exit status {code})")
            } else {
                String::new()
            })
    }

    fn grep(&self, a: &Value) -> Result<String, Error> {
        let dot = json!(".");
        let where_ = self.path(if crate::state::truthy(&a["path"]) {
            &a["path"]
        } else {
            &dot
        })?;
        let pattern = str_or_empty(&a["pattern"]);
        let glob = a["glob"].as_str().filter(|g| !g.is_empty());
        if let Ok(rg) = which::which("rg") {
            let mut args: Vec<String> = ["-n", "--no-heading", "--color", "never"]
                .map(String::from)
                .to_vec();
            if let Some(g) = glob {
                args.extend(["-g".into(), g.to_owned()]);
            }
            args.extend(["-e".into(), pattern, where_.display().to_string()]);
            let p = Command::new(&rg)
                .args(&args)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| os(e, Some(&rg)))?;
            let out = cut(&universal(&String::from_utf8_lossy(&p.stdout)));
            if !out.is_empty() {
                return Ok(out);
            }
            let err = universal(&String::from_utf8_lossy(&p.stderr))
                .trim()
                .to_owned();
            return Ok(if p.status.code() == Some(1) || err.is_empty() {
                "(no matches)".into()
            } else {
                err
            });
        }
        let re = regex::Regex::new(&pattern).map_err(|e| Error::value(e.to_string()))?;
        let (mut out, mut size) = (Vec::new(), 0usize);
        for path in files(&where_, glob) {
            let Ok(bytes) = fs::read(&path) else { continue };
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            for (i, line) in universal(&text).split_inclusive('\n').enumerate() {
                if re.is_match(line) {
                    let said = format!("{}:{}:{}", path.display(), i + 1, line.trim_end());
                    size += said.chars().count();
                    out.push(said);
                }
            }
            if size > OUT_MAX {
                break;
            }
        }
        let said = cut(&out.join("\n"));
        Ok(if said.is_empty() {
            "(no matches)".into()
        } else {
            said
        })
    }

    fn glob(&self, a: &Value) -> Result<String, Error> {
        let dot = json!(".");
        let where_ = self.path(if crate::state::truthy(&a["path"]) {
            &a["path"]
        } else {
            &dot
        })?;
        let pattern = if crate::state::truthy(&a["pattern"]) {
            str_or_empty(&a["pattern"])
        } else {
            "*".into()
        };
        let mut tops = vec![pattern.clone()];
        if let Some(rest) = pattern.strip_prefix("**/") {
            tops.push(rest.to_owned()); // (**/*.py: the top folder's too)
        }
        let mtime = |p: &Path| {
            fs::metadata(p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0.0, |d| d.as_secs_f64())
        };
        let mut found: Vec<(f64, PathBuf)> = files(&where_, None)
            .into_iter()
            .filter(|p| {
                let rel = pathdiff(p, &where_);
                tops.iter().any(|t| matches_glob(&rel, t))
            })
            .map(|p| (mtime(&p), p))
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let said = cut(&found
            .iter()
            .map(|(_, p)| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n"));
        Ok(if said.is_empty() {
            "(no files)".into()
        } else {
            said
        })
    }
}

/// os.path.relpath(p, base) for p under base (base itself if it's a file: its name).
fn pathdiff(p: &Path, base: &Path) -> String {
    match p.strip_prefix(base) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.display().to_string(),
        Ok(_) => ".".into(),
        Err(_) => p.display().to_string(),
    }
}

/// `tools --cwd <folder> [--only <names>]`: the host tools' MCP server till stdin ends.
pub(crate) fn serve(cwd: &str, only: Option<Vec<String>>) {
    let cwd = expanduser(cwd);
    let cwd = fs::canonicalize(&cwd).unwrap_or_else(|_| normpath(Path::new(&cwd)));
    let tools = Arc::new(Tools {
        cwd,
        only: wanted(only.as_deref()),
    });
    let list = json!(tools.only.iter().map(|n| schema(n)).collect::<Vec<_>>());
    super::mcp::serve(
        NAME,
        "Host",
        list,
        Arc::new(move |name: &str, args: Value, _cancel| {
            tools
                .call(name, &args)
                .map(|text| Some(json!({"content": [{"type": "text", "text": text}]})))
        }),
    );
}

#[cfg(test)]
mod glob_tests {
    #[test]
    fn globs_match_as_fnmatch_does() {
        assert!(super::matches_glob("src/main.rs", "**.rs"));
        assert!(super::matches_glob("a/x/b", "a**b"));
        assert!(super::matches_glob("src/lib.rs", "*.rs"));
        assert!(!super::matches_glob("src/lib.py", "*.rs"));
    }
}
