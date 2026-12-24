//! Optional system services. Keep the Enchant handles and the language
//! server on the checker thread, and release both when the notebook closes.
use super::*;
use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_void};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
// Harper is a third-party JSON-RPC endpoint. Diagnostics are echoed verbatim
// in the code-action request, including the server's opaque data.
use serde_json::{Value, json};

type Ptr = *mut c_void;
type Word = unsafe extern "C" fn(Ptr, *const c_char, isize);
struct Dictionary {
    _lib: Library,
    broker: Ptr,
    dict: Ptr,
    check: unsafe extern "C" fn(Ptr, *const c_char, isize) -> i32,
    add: Word,
    suggest: unsafe extern "C" fn(Ptr, *const c_char, isize, *mut usize) -> *mut *mut c_char,
    free_list: unsafe extern "C" fn(Ptr, *mut *mut c_char),
    free_dict: unsafe extern "C" fn(Ptr, Ptr),
    free: unsafe extern "C" fn(Ptr),
}

impl Dictionary {
    fn open() -> Option<Self> {
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .unwrap_or_default();
        let lang = locale.split(['.', '@']).next().unwrap_or("");
        // Enchant 2's C ABI. Resolve every symbol before allocating handles,
        // and keep the library mapped until both handles have been freed.
        unsafe {
            let lib = Library::new("libenchant-2.so.2").ok()?;
            let init = *lib
                .get::<unsafe extern "C" fn() -> Ptr>(b"enchant_broker_init")
                .ok()?;
            let request = *lib
                .get::<unsafe extern "C" fn(Ptr, *const c_char) -> Ptr>(
                    b"enchant_broker_request_dict",
                )
                .ok()?;
            let mut d = Self {
                check: *lib.get(b"enchant_dict_check").ok()?,
                add: *lib.get(b"enchant_dict_add").ok()?,
                suggest: *lib.get(b"enchant_dict_suggest").ok()?,
                free_list: *lib.get(b"enchant_dict_free_string_list").ok()?,
                free_dict: *lib.get(b"enchant_broker_free_dict").ok()?,
                free: *lib.get(b"enchant_broker_free").ok()?,
                broker: init(),
                dict: std::ptr::null_mut(),
                _lib: lib,
            };
            if d.broker.is_null() {
                return None;
            }
            for tag in [
                lang,
                lang.split('_').next().unwrap_or(""),
                "en_US",
                "en_GB",
                "en",
            ] {
                if matches!(tag, "" | "C" | "POSIX") {
                    continue;
                }
                let tag = CString::new(tag).ok()?;
                d.dict = request(d.broker, tag.as_ptr());
                if !d.dict.is_null() {
                    return Some(d);
                }
            }
        }
        None
    }
    fn check(&self, line: &str) -> Vec<Finding> {
        static WORD: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"\pL+(?:['’]\pL+)*").unwrap());
        let mut hits = vec![];
        for m in WORD.find_iter(line) {
            let word = m.as_str().replace('’', "'");
            if word.chars().count() < 2 || !word.chars().any(char::is_lowercase) {
                continue;
            }
            let ptr = word.as_ptr().cast();
            let len = word.len() as isize;
            // Pointers are valid for the duration of the call. Enchant owns
            // all suggestions until free_string_list.
            unsafe {
                if (self.check)(self.dict, ptr, len) <= 0 {
                    continue;
                }
                let mut n = 0;
                let list = (self.suggest)(self.dict, ptr, len, &mut n);
                let mut fixes = vec![];
                if !list.is_null() {
                    for &s in std::slice::from_raw_parts(list, n.min(6)) {
                        if !s.is_null() {
                            fixes.push(CStr::from_ptr(s).to_string_lossy().into_owned());
                        }
                    }
                    (self.free_list)(self.dict, list);
                }
                hits.push(Finding {
                    range: m.range(),
                    grammar: false,
                    reason: String::new(),
                    fixes,
                });
            }
        }
        hits
    }
}
impl Drop for Dictionary {
    fn drop(&mut self) {
        unsafe {
            if !self.dict.is_null() {
                (self.free_dict)(self.broker, self.dict);
            }
            if !self.broker.is_null() {
                (self.free)(self.broker);
            }
        }
    }
}

struct Harper {
    process: Child,
    messages: std::sync::mpsc::Receiver<Value>,
    next: u64,
}
impl Drop for Harper {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
fn receive(reader: &mut impl BufRead) -> Option<Value> {
    let mut len = None;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).ok()? == 0 {
            return None;
        }
        if header.trim().is_empty() {
            break;
        }
        if let Some((key, value)) = header.split_once(':')
            && key.eq_ignore_ascii_case("Content-Length")
        {
            len = value.trim().parse::<usize>().ok();
        }
    }
    let mut bytes = vec![0; len.filter(|n| *n <= 16 * 1024 * 1024)?];
    reader.read_exact(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}
/// (spelling is Enchant's; a heading in sentence case isn't a mistake, as macOS has it)
fn config() -> Value {
    json!({"linters":{"SpellCheck":false,"spell_check":false,"UseTitleCase":false}})
}
impl Harper {
    fn start() -> Option<Self> {
        let mut process = Command::new("harper-ls")
            .arg("--stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdout = BufReader::new(process.stdout.take()?);
        let (tx, messages) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while let Some(v) = receive(&mut stdout) {
                if tx.send(v).is_err() {
                    break;
                }
            }
        });
        let mut h = Self {
            process,
            messages,
            next: 0,
        };
        let settings = json!({"harper-ls":config()});
        h.request("initialize",json!({"processId":std::process::id(),"rootUri":null,
            "capabilities":{"general":{"positionEncodings":["utf-16"]},"textDocument":{"publishDiagnostics":{},
            "codeAction":{"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix"]}}}},
            "workspace":{"configuration":true}},"initializationOptions":settings}))?;
        h.notify("initialized", json!({}))?;
        h.notify(
            "workspace/didChangeConfiguration",
            json!({"settings":settings}),
        )?;
        Some(h)
    }
    fn send(&mut self, mut packet: Value) -> Option<()> {
        packet["jsonrpc"] = json!("2.0");
        let body = serde_json::to_string(&packet).ok()?;
        let input = self.process.stdin.as_mut()?;
        write!(input, "Content-Length: {}\r\n\r\n{}", body.len(), body).ok()?;
        input.flush().ok()
    }
    fn notify(&mut self, method: &str, params: Value) -> Option<()> {
        self.send(json!({"method":method,"params":params}))
    }
    fn request(&mut self, method: &str, params: Value) -> Option<Value> {
        self.next += 1;
        let id = self.next;
        self.send(json!({"id":id,"method":method,"params":params}))?;
        self.wait(|v| v["id"] == id && v["method"].is_null())?
            .get("result")
            .cloned()
    }
    fn wait(&mut self, accept: impl Fn(&Value) -> bool) -> Option<Value> {
        let until = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let v = self
                .messages
                .recv_timeout(until.checked_duration_since(std::time::Instant::now())?)
                .ok()?;
            if !v["method"].is_null() && !v["id"].is_null() {
                let result = if v["method"] == "workspace/configuration" {
                    Value::Array(
                        v["params"]["items"]
                            .as_array()?
                            .iter()
                            .map(|_| config())
                            .collect(),
                    )
                } else {
                    Value::Null
                };
                self.send(json!({"id":v["id"],"result":result}))?;
            } else if accept(&v) {
                return Some(v);
            }
        }
    }
    fn check(&mut self, line: &str) -> Option<Vec<Finding>> {
        self.next += 1;
        let uri = format!(
            "file:///tmp/record-proof-{}-{}.md",
            std::process::id(),
            self.next
        );
        let doc = json!({"uri":uri});
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument":{"uri":uri,"languageId":"markdown","version":1,"text":line}}),
        )?;
        let v = self.wait(|v| {
            v["method"] == "textDocument/publishDiagnostics" && v["params"]["uri"] == uri
        })?;
        let mut hits = vec![];
        for diag in v["params"]["diagnostics"].as_array()? {
            let r = &diag["range"];
            let start = r["start"]["character"].as_u64()? as usize;
            let end = r["end"]["character"].as_u64()? as usize;
            let Some(range) = utf16_range(line, start, end.saturating_sub(start).max(1)) else {
                continue;
            };
            if beside_whats_masked(line, &range, diag["code"].as_str().unwrap_or_default()) {
                continue;
            }
            let actions = self.request(
                "textDocument/codeAction",
                json!({"textDocument":doc,"range":r,"context":{"diagnostics":[diag]}}),
            )?;
            let mut fixes = vec![];
            for action in actions.as_array().into_iter().flatten() {
                for change in action["edit"]["changes"][uri.as_str()]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    if change["range"] == *r
                        && let Some(s) = change["newText"].as_str()
                        && !fixes.iter().any(|f| f == s)
                        && fixes.len() < 6
                    {
                        fixes.push(s.to_string());
                    }
                }
            }
            hits.push(Finding {
                range,
                grammar: true,
                reason: diag["message"].as_str().unwrap_or_default().into(),
                fixes,
            });
        }
        self.notify("textDocument/didClose", json!({"textDocument":doc}))?;
        Some(hits)
    }
}

/// Is a word blamed for what's hidden next to it (proofing::masked's spaces)? The article before a `code`, and the word
/// after one that starts a sentence: Harper can't see what either goes with. (Two spaces are ones someone typed.)
fn beside_whats_masked(line: &str, word: &std::ops::Range<usize>, rule: &str) -> bool {
    let hidden = |spaces: usize, all: bool| spaces > if all { 1 } else { 2 };
    let (before, after) = (&line[..word.start], &line[word.end..]);
    match rule {
        "AnA" => hidden(after.len() - after.trim_start().len(), after.trim().is_empty()),
        "SentenceCapitalization" => {
            hidden(before.len() - before.trim_end().len(), before.trim().is_empty())
        }
        _ => false,
    }
}

pub struct Checker {
    dict: Option<Dictionary>,
    harper: Option<Harper>,
}
impl Checker {
    pub fn new() -> Self {
        Self {
            dict: Dictionary::open(),
            harper: Harper::start(),
        }
    }
    pub fn status(&self) -> Option<&'static str> {
        match (self.dict.is_some(), self.harper.is_some()) {
            (true, true) => None,
            (true, false) => Some("proofing.grammar"),
            (false, true) => Some("proofing.spelling"),
            _ => Some("proofing.missing"),
        }
    }
    pub fn learn(&mut self, word: &str) {
        if let Some(d) = &self.dict {
            let word = word.replace('’', "'");
            unsafe {
                (d.add)(d.dict, word.as_ptr().cast(), word.len() as isize);
            }
        }
    }
    pub fn check(&mut self, line: &str) -> Vec<Finding> {
        let mut hits = self
            .dict
            .as_ref()
            .map(|d| d.check(line))
            .unwrap_or_default();
        if let Some(h) = &mut self.harper {
            if let Some(grammar) = h.check(line) {
                for g in grammar {
                    if !hits.iter().any(|x| x.range == g.range) {
                        hits.push(g);
                    }
                }
            } else {
                self.harper = None;
            }
        }
        hits
    }
}

#[cfg(test)]
#[test]
fn a_word_isnt_blamed_for_whats_hidden_beside_it() {
    let beside = |source: &str, word: &str, rule: &str| {
        let line = masked(source);
        let at = line.find(word).unwrap();
        beside_whats_masked(&line, &(at..at + word.trim_end().len()), rule)
    };
    assert!(beside("Add a `verbose` option.", "a ", "AnA"));
    assert!(beside("It has an 8 GB disk.", "an ", "AnA"));
    assert!(beside("It broke. `cargo` was missing.", "was", "SentenceCapitalization"));
    assert!(beside("We met at noon. 3 people came late.", "people", "SentenceCapitalization"));
    assert!(beside("3 people came late.", "people", "SentenceCapitalization"));
    assert!(!beside("Add a option to `cargo`.", "a ", "AnA"));
    assert!(!beside("It broke.  was it `cargo`?", "was", "SentenceCapitalization"));
    assert!(!beside("Run `cargo` could of it.", "could", "Other"));
}

#[cfg(test)]
#[test]
fn unavailable_services_and_header_framing() {
    let mut checker = Checker {
        dict: None,
        harper: None,
    };
    assert_eq!(checker.status(), Some("proofing.missing"));
    assert!(checker.check("prose").is_empty());
    let mut stream = &b"Content-Length: 8\r\n\r\n{\"id\":1}"[..];
    assert_eq!(receive(&mut stream).unwrap()["id"], 1);
    assert!(receive(&mut stream).is_none());
}
