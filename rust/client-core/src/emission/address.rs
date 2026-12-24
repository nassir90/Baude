//! What's typed in Emission's address bar, as a page to open (emissioncore.address), and a page's PDF's name and
//! place (emissionlink.pdf_name, pdf_path).

use std::path::{Path, PathBuf};

pub const HOME_PAGE: &str = "https://duckduckgo.com/";
pub const SEARCH: &str = "https://duckduckgo.com/?q=";

fn quote(text: &str, plus: bool) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(b as char)
            }
            b'/' if !plus => out.push('/'),
            b' ' if plus => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A single, script-safe filename for an Emission viewer URL.
pub fn pdf_component(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or("");
    quote(
        if matches!(name, "" | "." | "..") {
            "document.pdf"
        } else {
            name
        },
        false,
    )
}

/// A server can send an attachment as a generic download. A specific non-PDF
/// Content-Type still takes priority over a misleading filename.
pub fn pdf_response(mime: &str, name: &str) -> bool {
    match mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "application/pdf" | "application/x-pdf" => true,
        "application/octet-stream"
        | "binary/octet-stream"
        | "application/download"
        | "application/force-download"
        | "application/x-download"
        | "application/unknown" => name.to_ascii_lowercase().ends_with(".pdf"),
        _ => false,
    }
}

/// The host of "//text", as urlsplit has it: lowercased, no user, no port, an IPv6 address without its brackets.
fn host_of(text: &str) -> String {
    let rest = text.split(['/', '?', '#']).next().unwrap_or("");
    let rest = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
    let host = if let Some(v6) = rest.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        rest.split(':').next().unwrap_or("")
    };
    host.to_lowercase()
}

/// A URL as it is; a path as a file; a local host (localhost, *.localhost, *.local) or an IP address given http://,
/// another host https://; anything else searched for.
pub fn address(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return HOME_PAGE.into();
    }
    if text.starts_with('/') || text.starts_with('~') {
        let path = match text.strip_prefix('~') {
            Some(rest) => crate::folders::home()
                .join(rest.trim_start_matches('/'))
                .display()
                .to_string(),
            None => text.to_string(),
        };
        return format!("file://{}", quote(&path, false));
    }
    if text.contains("://")
        || ["about:", "file:", "data:"]
            .iter()
            .any(|p| text.starts_with(p))
    {
        return text.into();
    }
    if !text.contains(' ') {
        let host = host_of(text);
        let local = host.parse::<std::net::IpAddr>().is_ok()
            || host == "localhost"
            || host.ends_with(".localhost")
            || host.ends_with(".local");
        if local {
            return format!("http://{text}");
        }
        if host.contains('.') {
            return format!("https://{text}");
        }
    }
    format!("{SEARCH}{}", quote(text, true))
}

/// The site of a URL, www. aside: what a tab without a title is called.
pub fn domain(url: &str) -> String {
    let after = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = host_of(after);
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

/// A page's PDF's file name: its title (else its site, else "page"), with what a file name can't have taken out.
pub fn pdf_name(title: &str, url: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut name = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        name = domain(url);
    }
    let name: String = name.trim_start_matches('.').chars().take(120).collect();
    let name = name.trim();
    format!("{}.pdf", if name.is_empty() { "page" } else { name })
}

/// This user's Downloads folder.
pub fn downloads_folder() -> PathBuf {
    let home = crate::folders::home();
    // (XDG's user-dirs, where it names one)
    if let Ok(dirs) = std::fs::read_to_string(home.join(".config/user-dirs.dirs")) {
        for line in dirs.lines() {
            if let Some(value) = line.strip_prefix("XDG_DOWNLOAD_DIR=") {
                let value = value
                    .trim_matches('"')
                    .replace("$HOME", &home.display().to_string());
                return PathBuf::from(value);
            }
        }
    }
    home.join("Downloads")
}

/// Where a page's PDF goes: asked, a file (.pdf added; never one there already) or a folder; none, Downloads, named
/// after the page and made unique.
pub fn pdf_path(asked: Option<&str>, title: &str, url: &str) -> Result<PathBuf, String> {
    let asked = asked.unwrap_or("");
    let expanded = match asked.strip_prefix('~') {
        Some(rest) => crate::folders::home().join(rest.trim_start_matches('/')),
        None => PathBuf::from(asked),
    };
    let mut path = downloads_folder().join(&expanded);
    if asked.is_empty() || asked.ends_with('/') || path.is_dir() {
        path = path.join(pdf_name(title, url));
        let stem = path.with_extension("");
        let mut n = 2;
        while path.exists() {
            path = PathBuf::from(format!("{} ({n}).pdf", stem.display()));
            n += 1;
        }
    } else {
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        {
            path = PathBuf::from(format!("{}.pdf", path.display()));
        }
        if path.exists() {
            return Err(format!(
                "{} is there already: give another path",
                path.display()
            ));
        }
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    Ok(std::path::absolute(&path).unwrap_or(path))
}

/// Where a download goes: the Downloads folder, under the name the site gave (its last part only), made unique.
pub fn download_path(suggested: &str) -> PathBuf {
    let base = suggested.replace('\\', "/");
    let name = base
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim()
        .trim_start_matches('.');
    let name = if name.is_empty() { "download" } else { name };
    let folder = downloads_folder();
    let _ = std::fs::create_dir_all(&folder);
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let mut path = folder.join(name);
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    path
}

pub fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_response_uses_the_mime_or_a_generic_download_name() {
        assert!(pdf_response("Application/PDF; charset=binary", "export"));
        assert!(pdf_response("application/x-pdf", "output.bin"));
        assert!(pdf_response("application/octet-stream", "Field notes.PDF"));
        assert!(!pdf_response("text/html", "report.pdf"));
        assert!(!pdf_response("application/octet-stream", "report.pdf.zip"));
        assert_eq!(
            pdf_component("../../Sam's notes.pdf"),
            "Sam%27s%20notes.pdf"
        );
        assert_eq!(pdf_component(".."), "document.pdf");
    }

    #[test]
    fn addresses_as_emission_reads_them() {
        assert_eq!(address(""), HOME_PAGE);
        assert_eq!(address("example.com"), "https://example.com");
        assert_eq!(
            address("shop.localhost:8080/cart"),
            "http://shop.localhost:8080/cart"
        );
        assert_eq!(address("127.0.0.1:3000"), "http://127.0.0.1:3000");
        assert_eq!(address("rust gtk"), "https://duckduckgo.com/?q=rust+gtk");
        assert_eq!(address("about:blank"), "about:blank");
        assert_eq!(address("/tmp/a b.html"), "file:///tmp/a%20b.html");
        assert_eq!(address("localhost"), "http://localhost");
        assert_eq!(address("word"), "https://duckduckgo.com/?q=word");
    }

    #[test]
    fn pdf_names() {
        assert_eq!(
            pdf_name("Cart: totals / pay", "https://x.y"),
            "Cart totals pay.pdf"
        );
        assert_eq!(
            pdf_name("", "https://www.shop.example/a"),
            "shop.example.pdf"
        );
        assert_eq!(pdf_name("", ""), "page.pdf");
    }
}
