//! Notebooks in a zip of Markdown (recordui.export_zip): Export Notebook…, Export All Notebooks…, and the rolling
//! backup every 10 minutes. notes/<notebook>/<page>.md for every page with something on it, conversations/<notebook>.md;
//! with the chats, chats/<notebook>/<chat> (<id>).md for each chat its notes cite or name. Written whole or not at all.

use std::{
    collections::{BTreeMap, HashSet},
    io::Write,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use regex::Regex;
use serde_json::Value;

use super::{
    noun,
    pages::{LINK_RE, book_folders, file_part, page_paths},
    store::{Notebook, write_whole},
    transcripts::{CITE_SCHEME, chat_text, chat_transcripts, session_facts},
};

static REF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[^\w@])@(?:\{([^}\n]+)\}|([\w][\w.\-/]*))").unwrap());

/// A notebook's conversation with the Record, as Markdown.
pub fn conversation_text(notebook: &Notebook) -> String {
    let quoted = |text: &str| {
        if text.is_empty() {
            String::new()
        } else {
            text.lines().map(|l| format!("> {l}\n")).collect::<String>() + "\n"
        }
    };
    notebook
        .rest
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|m| {
            let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or_default();
            let who = if s("role") == "user" {
                "You".to_string()
            } else {
                noun(false)
            };
            format!("**{who}:**\n\n{}{}", quoted(s("quote")), s("text"))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Of transcripts (path, title, cwd), those a notebook's notes cite or name.
fn chats_of<'a>(
    notebook: &Notebook,
    transcripts: &'a [(PathBuf, String, String)],
) -> Vec<&'a (PathBuf, String, String)> {
    let notes = notebook
        .pages
        .values()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    let cited: HashSet<String> = Regex::new(&format!(r"{}([\w-]+)", regex::escape(CITE_SCHEME)))
        .unwrap()
        .captures_iter(&notes)
        .map(|c| c[1].to_string())
        .collect();
    let mut named: HashSet<String> = LINK_RE
        .captures_iter(&notes)
        .filter_map(|c| {
            c[1].trim_start()
                .strip_prefix('@')
                .map(|n| n.trim().to_string())
        })
        .collect();
    named.extend(
        REF_RE
            .captures_iter(&notes)
            .filter_map(|c| c.get(1).or(c.get(2)).map(|m| m.as_str().to_string())),
    );
    transcripts
        .iter()
        .filter(|t| {
            named.contains(&t.1)
                || t.0
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| cited.contains(s))
        })
        .collect()
}

/// What goes in a zip, in order: (its name, its text). extras: each notebook's chats too.
pub fn zip_entries(notebooks: &[Notebook], extras: bool) -> Vec<(String, String)> {
    let (paths, books) = (page_paths(notebooks), book_folders(notebooks));
    let transcripts: Vec<(PathBuf, String, String)> = if extras {
        chat_transcripts()
            .into_iter()
            .map(|p| {
                let (title, cwd, _) = session_facts(&p);
                (p, title, cwd)
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut texts: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut out = Vec::new();
    for n in notebooks {
        let book = &books[&n.id];
        for (name, text) in &n.pages {
            out.push((
                format!("notes/{}", paths[&(n.id.clone(), name.clone())]),
                text.clone(),
            ));
        }
        out.push((format!("conversations/{book}.md"), conversation_text(n)));
        if extras {
            for (path, title, cwd) in chats_of(n, &transcripts) {
                let session = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                let title_part = file_part(if title.is_empty() {
                    "Untitled chat"
                } else {
                    title
                });
                let text = texts
                    .entry(path.clone())
                    .or_insert_with(|| chat_text(path, title, cwd))
                    .clone();
                out.push((
                    format!(
                        "chats/{book}/{title_part} ({}).md",
                        &session[..session.len().min(8)]
                    ),
                    text,
                ));
            }
        }
    }
    out
}

/// The zip's bytes: every entry with something in it, deflated.
pub fn zip_bytes(notebooks: &[Notebook], extras: bool) -> std::io::Result<Vec<u8>> {
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, text) in zip_entries(notebooks, extras) {
        if !text.trim().is_empty() {
            out.start_file(name, opts).map_err(std::io::Error::other)?;
            out.write_all(text.as_bytes())?;
        }
    }
    Ok(out.finish().map_err(std::io::Error::other)?.into_inner())
}

/// Notebooks in a zip at path, whole or not at all. To run off the main loop: with extras it reads every chat they
/// have to do with.
pub fn export_zip(path: &Path, notebooks: &[Notebook], extras: bool) -> std::io::Result<()> {
    write_whole(path, &zip_bytes(notebooks, extras)?, None)
}

/// What export_zip makes of notebooks, (without the chats, with them), in bytes: Settings' Export rows.
pub fn zip_sizes(notebooks: &[Notebook]) -> (usize, Option<usize>) {
    let plain = zip_bytes(notebooks, false).map(|b| b.len()).unwrap_or(0);
    (plain, zip_bytes(notebooks, true).ok().map(|b| b.len()))
}

/// A size as Settings says it: "12 KB".
pub fn size_text(bytes: usize) -> String {
    match bytes {
        0..1000 => format!("{bytes} bytes"),
        1000..1_000_000 => format!("{:.0} KB", bytes as f64 / 1000.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_000_000.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn zips_what_has_words() {
        let mut n = Notebook::new("Plans");
        n.pages.insert("Home".into(), "hello".into());
        n.pages.insert("Ideas:Later".into(), "  ".into());
        n.rest.insert(
            "messages".into(),
            serde_json::json!([{"role": "user", "text": "q", "quote": "a\nb"}]),
        );
        let bytes = zip_bytes(&[n], false).unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = (0..z.len())
            .map(|i| z.by_index(i).unwrap().name().to_string())
            .collect();
        assert_eq!(names, ["notes/Plans/Home.md", "conversations/Plans.md"]);
        let mut said = String::new();
        z.by_name("conversations/Plans.md")
            .unwrap()
            .read_to_string(&mut said)
            .unwrap();
        assert_eq!(said, "**You:**\n\n> a\n> b\n\nq");
    }
}
