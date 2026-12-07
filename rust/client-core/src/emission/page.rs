//! The script Emission's pages are read and driven with, and its runs in frames and a REPL's (emissioncontrol.py's
//! PAGE_JS, FRAME_RUN, FRAME_PAGE, RIGHT_CLICK_JS and REPL_RUN, read out of that file as the client-core builds, as
//! the Android app's build reads them): one script for every browser, Python's, the phone's and Rust's.

include!(concat!(env!("OUT_DIR"), "/page_scripts.rs"));

/// PAGE_JS's ref naming: a frame's em names its refs after its frame's (ref_5.3).
pub const EM_REF: &str = "id = 'ref_' + (++n)";
pub const FRAME_REF: &str = "id = __fr + '.' + (++n)";
/// FRAME_RUN's answers.
pub const FRAME_CROSS: &str = "\u{2063}cross";
pub const FRAME_AT: &str = "\u{2063}at";
pub const FRAME_IN: &str = "\u{2063}in";
/// What a REPL's run answers when its text throws: its error.
pub const REPL_THREW: &str = "\u{2063}threw";
/// The last statements tried as the one whose value comes back.
pub const REPL_SPLITS: usize = 6;
/// read_page listing a frame, and what it says after a listing that has one.
pub const FRAME_LISTED: &str = "- iframe ";
pub const FRAME_NOTE: &str = "\n(What's in a frame isn't listed: give frame (its ref) to read_page, find, get_page_text, type, scroll or javascript_tool, and they work in it. Refs inside a frame need no frame.)";

/// Where a page (or frame) is on the page: a point of the frame's at x + sx * its x (CSS pixels).
pub type Offset = (f64, f64, f64, f64);
pub const NO_OFFSET: Offset = (0.0, 0.0, 1.0, 1.0);

pub fn within(outer: Offset, inner: Offset) -> Offset {
    (
        outer.0 + outer.2 * inner.0,
        outer.1 + outer.3 * inner.1,
        outer.2 * inner.2,
        outer.3 * inner.3,
    )
}

/// The frames an op works in, outermost first, or None for the page itself: a ref's own (ref_5.3 is in ref_5's
/// frame), else msg's frame (CSS selectors or refs, a frame inside another after " >> ").
pub fn frame_parts(ref_: Option<&str>, frame: Option<&str>) -> Result<Option<Vec<String>>, String> {
    let ref_ = ref_.unwrap_or("");
    let frame = frame.unwrap_or("");
    if !ref_.is_empty() && !ref_.contains('.') && !frame.trim().is_empty() {
        return Err(format!(
            "{ref_} is the page's own, not a frame's: a ref inside a frame is ref_N.M, as read_page and find give it \
             (it needs no frame)"
        ));
    }
    if !ref_.is_empty() {
        return Ok(ref_
            .rsplit_once('.')
            .map(|(frame, _)| vec![frame.to_string()]));
    }
    let parts: Vec<String> = frame
        .split(">>")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect();
    Ok((!parts.is_empty()).then_some(parts))
}

pub fn another_site(origin: &str) -> String {
    if !origin.is_empty() && origin != "null" {
        format!("from another site ({origin})")
    } else {
        "sandboxed (an origin of its own)".into()
    }
}

/// text as a REPL reads it, as async function bodies to try in turn (emissioncontrol.repl_bodies): all of it one
/// expression; then, from the last statement back, the statements before one and that one returned; then all of it.
pub fn repl_bodies(text: &str) -> Vec<String> {
    let text = text.trim().trim_end_matches(';').trim_end();
    let b: Vec<char> = text.chars().collect();
    let n = b.len();
    let mut splits: Vec<usize> = Vec::new();
    let (mut depth, mut i) = (0i32, 0usize);
    let starts = |i: usize, s: &str| s.chars().enumerate().all(|(k, c)| b.get(i + k) == Some(&c));
    while i < n {
        let c = b[i];
        if matches!(c, '\'' | '"' | '`') {
            let mut j = i + 1;
            while j < n && b[j] != c {
                j += if b[j] == '\\' { 2 } else { 1 };
            }
            i = j + 1;
            continue;
        }
        if starts(i, "//") {
            i = (i..n).find(|&k| b[k] == '\n').unwrap_or(n);
            continue;
        }
        if starts(i, "/*") {
            i = (i + 2..n.saturating_sub(1))
                .find(|&k| b[k] == '*' && b[k + 1] == '/')
                .map_or(n, |k| k + 2);
            continue;
        }
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = (depth - 1).max(0);
                if c == '}' && depth == 0 {
                    splits.push(i + 1);
                }
            }
            ';' if depth == 0 => splits.push(i + 1),
            '\n' if depth == 0 => {
                let before = b[..i].iter().collect::<String>().trim_end().chars().last();
                let after = b[i..]
                    .iter()
                    .collect::<String>()
                    .trim_start()
                    .chars()
                    .next();
                if let (Some(before), Some(after)) = (before, after)
                    && !"+-*/%&|^.,?:=<>([{!~".contains(before)
                    && !"+-*/%&|^.,?:=<>)]}([`".contains(after)
                {
                    splits.push(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    let mut bodies = vec![format!("return ({text}\n);")];
    let mut lasts: Vec<String> = Vec::new();
    splits.sort_unstable();
    splits.dedup();
    for &at in splits.iter().rev() {
        let head: String = b[..at].iter().collect();
        let last: String = b[at..].iter().collect::<String>().trim().to_string();
        if !last.is_empty() && !lasts.contains(&last) && lasts.len() < REPL_SPLITS {
            lasts.push(last.clone());
            bodies.push(format!("{head}\nreturn ({last}\n);"));
        }
    }
    bodies.push(text.to_string());
    bodies
}

/// What a page that couldn't be opened shows (the same on every engine).
pub fn failure_page(url: &str, why: &str) -> String {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#x27;")
    };
    format!(
        "<!doctype html><meta charset=utf-8><title>Couldn't open this page</title><style>body{{font:15px \
         system-ui,sans-serif;margin:3em auto;max-width:36em;color:#333}}@media(prefers-color-scheme:dark){{body{{\
         background:#1e1e1e;color:#ddd}}}}h1{{font-size:20px}}code{{word-break:break-all}}</style><h1>Couldn't open this \
         page</h1><p>{}</p><p><code>{}</code></p>",
        esc(why),
        esc(url)
    )
}

/// The script every page of a Bot's is given for its console (the tools' console op reads it).
pub const CONSOLE_JS: &str = r#"
(() => {
  const K = Symbol.for('emission.console');
  if (window[K]) return;
  try { performance.setResourceTimingBufferSize(2000); } catch (e) {}
  const log = [];
  Object.defineProperty(window, K, {value: log});
  const put = (level, text) => { log.push({level, text: String(text).slice(0, 2000), at: Date.now()});
    if (log.length > 300) log.shift(); };
  const show = x => { try { return typeof x === 'string' ? x : JSON.stringify(x); } catch (e) { return String(x); } };
  for (const level of ['log', 'info', 'warn', 'error', 'debug']) {
    const was = console[level];
    console[level] = function (...a) { try { put(level, a.map(show).join(' ')); } catch (e) {} return was.apply(this, a); };
  }
  addEventListener('error', e => put('error', e.message + (e.filename ? ' (' + e.filename + ':' + e.lineno + ')' : '')));
  addEventListener('unhandledrejection', e => put('error', 'unhandled rejection: ' + show(e.reason)));
})();
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scripts_are_emissions() {
        assert!(PAGE_JS.contains("globalThis.__em"));
        assert!(PAGE_JS.contains(EM_REF));
        assert!(FRAME_RUN.contains("__SPEC__") && FRAME_RUN.contains("\\u2063cross"));
        assert!(FRAME_PAGE.contains("__PATH__"));
        assert!(RIGHT_CLICK_JS.contains("contextmenu"));
        assert!(REPL_RUN.contains("\\u2063threw") && REPL_RUN.contains("BODY"));
        let core = include_str!("../../../../emissioncore.py");
        assert!(
            core.contains(CONSOLE_JS.trim_start_matches('\n')),
            "emissioncore.py's CONSOLE_JS has changed"
        );
        let python = include_str!("../../../../emissioncontrol.py");
        for line in [
            "EM_REF = \"id = 'ref_' + (++n)\"",
            "FRAME_REF = \"id = __fr + '.' + (++n)\"",
            "FRAME_CROSS, FRAME_AT, FRAME_IN = \"\\u2063cross\", \"\\u2063at\", \"\\u2063in\"",
            "REPL_SPLITS = 6",
            "FRAME_LISTED = \"- iframe \"",
        ] {
            assert!(
                python.contains(line),
                "emissioncontrol.py has changed: {line}"
            );
        }
    }

    #[test]
    fn a_repl_tries_the_last_statement() {
        let bodies = repl_bodies("const a = 1;\na + 1");
        assert_eq!(bodies[0], "return (const a = 1;\na + 1\n);");
        assert!(bodies.iter().any(|b| b.ends_with("return (a + 1\n);")));
        assert_eq!(bodies.last().unwrap(), "const a = 1;\na + 1");
    }

    #[test]
    fn frames_by_ref_or_selector() {
        assert_eq!(
            frame_parts(Some("ref_5.3"), None).unwrap(),
            Some(vec!["ref_5".into()])
        );
        assert_eq!(
            frame_parts(None, Some("iframe#a >> ref_2")).unwrap(),
            Some(vec!["iframe#a".into(), "ref_2".into()])
        );
        assert!(frame_parts(Some("ref_5"), Some("x")).is_err());
        assert_eq!(frame_parts(None, None).unwrap(), None);
    }
}
