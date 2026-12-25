//! What the first chat shown needs once in this process, made ready on a thread of its own as the window starts: the
//! patterns that find names, links and pull requests in a reply, and those that colour code. Each is compiled the
//! first time it's used, which was the window's thread in the middle of a long chat's first frame (BaudeInternal#582).

use std::collections::BTreeMap;

use crate::side_panel::{code, signal};

/// A reply with a name of each shape in it, so that every pattern a reply is read with is used: one that's a name of
/// one kind goes no further than that kind's pattern, so those that look like none are what reach the last ones.
const REPLY: &str = "The `api` Deployment and the `staging` context: see [the page](https://example.com/a), \
https://github.com/some/thing/pull/12, some/thing#12, PR #12, issue #12 or src/a/b.rs:12 with the Bash tool.\n\n\
- `Bash` `call()` `one.two` `snake_case` `CamelCase` `UPPER_CASE` `GET /v1/a` `…/v1/a` `a1b2c3d` `a1b2c3d..b1c2d3e` `1234567`\n\
- `{ a, b }` `a: b` `?a=b&c=d` `a[\"b\"] = c` `.Values.a.b` `spec.a[0].b` `Deployment/api` `some-name` `feature/x` `src/a/`\n\
- `python -m one.two` `A=1 make a` `cargo test --lib` `./run.sh a.py` `--flag` `--flag=1 a` `#12` `<a>` `a b c` `word` `~/a/b.txt` `a*`\n\n\
> 1. quoted **text**, UPPER_CASE, call() and /tmp/a.png\n\n\
```bash\nGET /v1/a\n```\n";

/// The languages most code in a chat is in, a little of each.
const CODE: [(&str, &str); 5] = [
    ("bash", "# a\nfor f in *.rs; do grep -n \"a $f\" 'b' | head -5 && echo \"$(ls)\" > /dev/null; done\nif [ -f a ]; then exit 1; fi\n"),
    ("json", "{\"a\": [1, true, null, \"b\\n\"]}\n"),
    ("py", "# a\nimport os\n\n@a\ndef f(x: int = 1) -> str:\n    \"\"\"b\"\"\"\n    return f\"{x}\" if x else [y for y in 'c']\n\nclass A(B):\n    pass\n"),
    ("rs", "// a\nuse a::b;\n\n#[derive(Debug)]\npub struct A<'a> { b: &'a str }\n\nimpl A<'_> {\n    fn f(&self) -> Option<u32> { let x = vec![1, 2]; format!(\"{x:?}\\n\"); Some(1) }\n}\n"),
    ("js", "// a\nimport a from 'b';\nconst f = async (x) => { await a(`b ${x}`); return { c: [1, /d/g] }; };\nclass A extends B { m() { if (this.x) {} } }\n"),
];

/// All of it, on the thread that asks.
fn ready() {
    let (names, media) = (signal::names::candidates(REPLY, &[], &[], &mut BTreeMap::new()), crate::linked_media::linked(REPLY, None, None));
    let hits = signal::names::catalogue_hits(REPLY, &|_| None);
    let scan = signal::links::scan(REPLY);
    let links = crate::links::candidates_on(REPLY, None, None);
    let pulls = (crate::pull_links::bare(REPLY, "some/thing"), crate::pull_links::pill("https://github.com/some/thing/pull/12", "PR #12", false));
    let coloured = CODE.map(|(lang, text)| code::spans(text, lang, false).len());
    std::hint::black_box((names, media, hits, scan, links, pulls, coloured));
}

/// All of it, on a thread of its own. What a chat drawn meanwhile needs first is made by whichever gets to it first.
pub fn ahead() {
    if let Err(e) = std::thread::Builder::new().name("ready-ahead".into()).spawn(ready) {
        eprintln!("baude: the first chat's patterns weren't made ahead: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names in a reply unlike REPLY, read after it, need no pattern that isn't there already (names.rs's, run alone).
    #[test]
    fn a_first_reply_needs_no_pattern_that_wasnt_made_ahead() {
        ready();
        let compiled = || signal::names::COMPILED.with_borrow_mut(std::mem::take);
        compiled();
        let spans = [
            "Read", "loop.py:11", "tick()", "STALE_AFTER", "POST /v1/private/jobs/claim", "0a1b2c3", "fix/y", "services/runner/", "PR #482",
            "orders-api", "npm run build", "done", "JobQueue.claim()", "python -m a.b.c", "kubectl get pods", "x = y(1)", "status: ready",
            "{ id, name }", "?q=1", "deploy/web", "metadata.labels.app", ".Values.image.tag", "12345678", "two words", "--all", "é",
        ];
        for s in spans {
            let _ = signal::names::candidates(&format!("In `{s}` and {s} here, the `{s}` Service"), &[], &[], &mut BTreeMap::new());
            let missing = compiled();
            assert!(missing.is_empty(), "{s}: {missing:#?}");
        }
    }
}
