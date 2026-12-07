use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::constants;
use serde_json::{Value, json};

use crate::{
    server::{Server, error, reply},
    state::{Session, bot_dir, mkdir, now, shorten, tidy, write_atomic, write_strict},
};

pub(crate) fn set(server: &Server, session: &mut Session, msg: &Value) -> Result<Value, String> {
    let bot = &msg["bot"];
    if bot.is_null() {
        session.meta.as_object_mut().unwrap().shift_remove("bot");
    } else {
        let name = tidy(bot["name"].as_str().unwrap_or_default(), 80);
        if name.is_empty() {
            return Err("a Bot has a name".into());
        }
        let picture = bot["picture"].as_str();
        let data = picture
            .filter(|picture| !picture.is_empty())
            .map(|picture| {
                if picture.len() > (constants::BOT_PICTURE_MAX as usize).div_ceil(3) * 4 {
                    return Err("the picture is too big (2 MB at most)".to_owned());
                }
                let bytes = STANDARD
                    .decode(picture)
                    .map_err(|e| format!("invalid base64 picture: {e}"))?;
                if bytes.len() > constants::BOT_PICTURE_MAX as usize {
                    return Err("the picture is too big (2 MB at most)".into());
                }
                Ok(bytes)
            })
            .transpose()?;
        let root = server.dir.join("bots");
        let before = bot_dir(&server.dir, &session.meta);
        let mut folder = before.clone();
        let previous_name = session.meta["bot"]["name"].as_str();
        if previous_name != Some(name.as_str()) && !session.busy {
            let base: String = name
                .chars()
                .map(|c| {
                    if c.is_control() || "/\\:*?\"<>|()[]{}".contains(c) {
                        '-'
                    } else {
                        c
                    }
                })
                .collect();
            let base = shorten(base.trim_matches([' ', '.']), 64);
            let base = if base.is_empty() {
                "Bot"
            } else {
                base.trim_matches([' ', '.'])
            };
            let taken = |name: &str| {
                server.sessions.values().any(|session| {
                    session.meta["bot_folder"]
                        .as_str()
                        .is_some_and(|f| f.to_lowercase() == name.to_lowercase())
                })
            };
            mkdir(&root).map_err(|e| e.to_string())?;
            if let Some((name, to)) = (1..100).find_map(|index| {
                let name = if index == 1 {
                    base.to_owned()
                } else {
                    format!("{base} {index}")
                };
                let to = root.join(&name);
                (!taken(&name) && (to == before || to.symlink_metadata().is_err()))
                    .then_some((name, to))
            }) && to != before
            {
                if before.is_dir() {
                    let old = session.meta["bot_folder"].clone();
                    session.meta["bot_folder"] = json!(name);
                    session.meta["bot_moving"] = json!(before.file_name());
                    session.save(&server.dir).map_err(|e| e.to_string())?;
                    if let Err(issue) = fs::rename(&before, &to) {
                        session.meta["bot_folder"] = old;
                        session
                            .meta
                            .as_object_mut()
                            .unwrap()
                            .shift_remove("bot_moving");
                        let _ = session.save(&server.dir);
                        return Err(issue.to_string());
                    }
                } else {
                    mkdir(&to).map_err(|e| e.to_string())?;
                }
                folder = to;
                session.meta["bot_folder"] = json!(name);
                session
                    .meta
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("bot_moving");
            }
        }
        let since = session.meta["bot"]["since"].as_f64().unwrap_or_else(now);
        session.meta["bot"] = json!({"name":name,"since":since});
        for key in ["bot_child_done", "bot_child_archive_at"] {
            session.meta.as_object_mut().unwrap().shift_remove(key);
        }
        docs(&folder).map_err(|e| e.to_string())?;
        let seen = folder.join("memory.seen.md");
        if !seen.exists() {
            write_atomic(&seen, b"").map_err(|e| e.to_string())?;
        }
        let path = folder.join("picture");
        if let Some(bytes) = data {
            write_strict(&path, &bytes, None).map_err(|e| e.to_string())?;
        } else if picture == Some("") && path.symlink_metadata().is_ok() {
            fs::remove_file(path).map_err(|e| e.to_string())?;
        }
    }
    session.save(&server.dir).map_err(|e| e.to_string())?;
    Ok(reply(
        msg,
        "bot_set",
        json!({"session":session.listing(&server.dir)}),
    ))
}

pub(crate) fn picture(server: &Server, session: &Session, msg: &Value) -> io::Result<Value> {
    let path = bot_dir(&server.dir, &session.meta).join("picture");
    let picture = match fs::read(path) {
        Ok(data) => Some(STANDARD.encode(data)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    Ok(reply(
        msg,
        "bot_picture",
        json!({"session":session.session_id(),"picture":picture}),
    ))
}

pub(crate) fn memory(server: &Server, session: &Session, msg: &Value) -> io::Result<Value> {
    let folder = bot_dir(&server.dir, &session.meta);
    let path = docs(&folder)?;
    let seen_path = folder.join("memory.seen.md");
    let mtime = |path: &Path| {
        fs::metadata(path)
            .ok()
            .map(|st| i128::from(st.mtime()) * 1_000_000_000 + i128::from(st.mtime_nsec()))
    };
    let mut stale = false;
    if let Some(text) = msg["text"].as_str() {
        stale = msg
            .get("base_mtime")
            .is_some_and(|base| *base != json!(mtime(&path)));
        if !stale {
            write_strict(&path, text.as_bytes(), None)?;
            if let Some(seen) = msg["seen"].as_str() {
                write_strict(&seen_path, seen.as_bytes(), None)?;
            }
        }
    }
    let text = fs::read_to_string(&path)?;
    let seen = match fs::read_to_string(&seen_path) {
        Ok(seen) => seen,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            write_atomic(&seen_path, text.as_bytes())?;
            text.clone()
        }
        Err(error) => return Err(error),
    };
    let mut fields = json!({"session":session.session_id(),"text":text,"seen":seen,"mtime":mtime(&path),"path":path});
    if stale {
        fields["error"] = json!("the Bot changed its memory since it was read");
        Ok(reply(msg, "error", fields))
    } else {
        version(&folder)?;
        Ok(reply(msg, "memory", fields))
    }
}

fn docs(folder: &Path) -> io::Result<PathBuf> {
    let docs = folder.join("docs");
    if docs.symlink_metadata().is_ok_and(|st| st.is_symlink()) {
        return Err(io::Error::other("Bot docs cannot be a link"));
    }
    mkdir(&docs)?;
    let home = docs.join("Home.md");
    if home.symlink_metadata().is_ok_and(|st| st.is_symlink()) {
        return Err(io::Error::other("Bot memory cannot be a link"));
    }
    for old in [docs.join("memory.md"), folder.join("memory.md")] {
        if old.symlink_metadata().is_ok_and(|st| st.is_file()) {
            let mut merged = fs::read_to_string(&home).unwrap_or_default();
            if !merged.trim().is_empty() {
                merged.push_str("\n\n");
            }
            merged.push_str(&fs::read_to_string(&old)?);
            write_atomic(&home, merged.as_bytes())?;
            fs::remove_file(old)?;
        }
    }
    if !home.exists() {
        write_atomic(&home, b"")?;
    }
    Ok(home)
}

fn version(folder: &Path) -> io::Result<()> {
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(args)
            .output()
    };
    let check = |args: &[&str]| {
        let output = git(args)?;
        if output.status.success() {
            Ok(())
        } else {
            Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            ))
        }
    };
    if !folder.join(".git").exists() {
        check(&["init", "-q"])?;
    }
    check(&["add", "-A", "--", "docs"])?;
    match git(&["diff", "--cached", "--quiet", "--", "docs"])?
        .status
        .code()
    {
        Some(0) => Ok(()),
        Some(1) => check(&[
            "-c",
            "user.name=Baude",
            "-c",
            "user.email=baude@localhost",
            "commit",
            "-q",
            "-m",
            "Update Bot docs",
            "--only",
            "--",
            "docs",
        ]),
        _ => Err(io::Error::other("could not check Bot docs")),
    }
}

pub(crate) fn recover(dir: &Path, session: &mut Session) -> io::Result<()> {
    let Some(old) = session.meta["bot_moving"].as_str().filter(|name| {
        let mut parts = Path::new(name).components();
        matches!(parts.next(), Some(std::path::Component::Normal(_))) && parts.next().is_none()
    }) else {
        return Ok(());
    };
    let before = dir.join("bots").join(old);
    let after = bot_dir(dir, &session.meta);
    if before.is_dir() && !after.exists() {
        fs::rename(before, after)?;
    }
    session
        .meta
        .as_object_mut()
        .unwrap()
        .shift_remove("bot_moving");
    session.save(dir)
}

pub(crate) fn not_a_bot(msg: &Value) -> Value {
    error(msg, "ValueError: not a Bot")
}

pub(crate) fn docs_key(
    dir: &Path,
    sessions: &std::collections::BTreeMap<String, Session>,
) -> String {
    fn walk(hash: &mut sha1_smol::Sha1, root: &Path) {
        let mut files: Vec<_> = fs::read_dir(root).into_iter().flatten().flatten().collect();
        files.sort_by_key(|file| file.file_name());
        for file in &files {
            if let Ok(stat) = fs::metadata(file.path())
                && stat.is_file()
            {
                let modified =
                    i128::from(stat.mtime()) * 1_000_000_000 + i128::from(stat.mtime_nsec());
                hash.update(
                    format!("{}:{modified}:{};", file.path().display(), stat.len()).as_bytes(),
                );
            }
        }
        for file in files {
            if file.file_type().is_ok_and(|ty| ty.is_dir()) {
                walk(hash, &file.path());
            }
        }
    }
    let mut dirs: Vec<_> = sessions
        .values()
        .filter(|s| s.meta["bot"].is_object())
        .map(|s| bot_dir(dir, &s.meta).join("docs"))
        .collect();
    dirs.sort();
    let mut hash = sha1_smol::Sha1::new();
    for dir in dirs {
        walk(&mut hash, &dir);
    }
    hash.digest().to_string()[..12].to_owned()
}
