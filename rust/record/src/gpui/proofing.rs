//! Record note proofing. Only the worker touches dictionaries and native
//! checkers. All offsets returned to the editor are source byte offsets.
use super::*;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::LazyLock,
};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac::Checker;
#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "linux")]
use linux::Checker;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
struct Checker;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
impl Checker {
    fn new() -> Self {
        Self
    }
    fn learn(&mut self, _: &str) {}
    fn status(&self) -> Option<&'static str> {
        Some("proofing.unsupported")
    }
    fn check(&mut self, _: &str) -> Vec<Finding> {
        vec![]
    }
}

#[derive(Clone, Debug)]
struct Finding {
    range: Range<usize>,
    grammar: bool,
    reason: String,
    fixes: Vec<String>,
}

fn utf16_range(line: &str, start: usize, len: usize) -> Option<Range<usize>> {
    let mut units = 0;
    let mut first = None;
    let end = start.checked_add(len)?;
    for (i, c) in line.char_indices() {
        if units == start {
            first = Some(i);
        }
        if units == end && len > 0 {
            return Some(first?..i);
        }
        units += c.len_utf16();
    }
    if units == end && len > 0 {
        Some(first?..line.len())
    } else {
        None
    }
}

fn masked(text: &str) -> String {
    static SKIP: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r#"\x60[^\x60\n]*\x60?|\[\[[^\]\n]*\]\]|\]\([^)\s]*\)?|<?\b(?:https?://|www\.)[^\s<>"]*>?|[\w.+-]+@[\w-]+\.[\w.-]+|@\{[^}\n]*\}?|[@#][\w./:-]+|[^\s\[\]\(\)]*[/\\]\S*|\w*[^\W_]_[^\W_]\w*|\b[a-z]+[A-Z]\w*|\b\w*\d\w*"#).unwrap()
    });
    let lines: Vec<_> = text.split('\n').collect();
    let mut blank = vec![false; lines.len()];
    for (a, b, _) in client_core::markdown_box::fence_spans(&lines, None) {
        blank[a..=b].fill(true);
    }
    lines
        .into_iter()
        .zip(blank)
        .map(|(line, code)| {
            if code {
                " ".repeat(line.len())
            } else {
                SKIP.replace_all(line, |m: &regex::Captures| " ".repeat(m[0].len()))
                    .into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Is a finding about the words written, and not about the spaces masked put in their place? Harper marks those (nine
/// spaces where there should be one), and a word said twice with code or a link between. One about a whole sentence (too
/// long, say) stands, whatever's in it.
fn about_whats_written(masked: &str, found: Range<usize>, written: &str) -> bool {
    const SENTENCE: usize = 8;
    let (Some(said), Some(wrote)) = (masked.get(found.clone()), written.get(found)) else { return false };
    let words = said.split_whitespace().count();
    words > 0 && (said == wrote || words >= SENTENCE)
}

type ResultSet = (Vec<Finding>, Option<&'static str>);
enum Job {
    Check(String, tokio::sync::oneshot::Sender<ResultSet>),
    Learn(String),
    Status(tokio::sync::oneshot::Sender<Option<&'static str>>),
}
fn worker() -> std::sync::mpsc::Sender<Job> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut checker = Checker::new();
        let mut cache: HashMap<String, Vec<Finding>> = HashMap::new();
        for job in rx {
            let (text, reply) = match job {
                Job::Status(reply) => {
                    let _ = reply.send(checker.status());
                    continue;
                }
                Job::Learn(word) => {
                    checker.learn(&word);
                    cache.clear();
                    continue;
                }
                Job::Check(text, reply) => (text, reply),
            };
            let mut offset = 0;
            let mut results = vec![];
            for line in masked(&text).split('\n') {
                if reply.is_closed() {
                    break;
                }
                if !line.trim().is_empty() {
                    if cache.len() >= 4000 {
                        cache.clear();
                    }
                    let hits = cache
                        .entry(line.to_owned())
                        .or_insert_with(|| checker.check(line));
                    for hit in hits {
                        let mut item = hit.clone();
                        item.range.start += offset;
                        item.range.end += offset;
                        if about_whats_written(line, hit.range.clone(), &text[offset..]) {
                            results.push(item);
                        }
                    }
                }
                offset += line.len() + 1;
            }
            let _ = reply.send((results, checker.status()));
        }
    });
    tx
}

#[derive(Default)]
struct Page {
    task: Option<gpui::Task<()>>,
    checked: String,
    hits: Vec<Finding>,
}

#[derive(Default)]
pub(super) struct Proofing {
    pages: HashMap<gpui::EntityId, Rc<RefCell<Page>>>,
    ignored: HashSet<(String, String)>,
    sender: Option<std::sync::mpsc::Sender<Job>>,
    pub(super) status: Option<String>,
}

impl Record {
    pub(super) fn proofing_status(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if self
            .proofing
            .sender
            .get_or_insert_with(worker)
            .send(Job::Status(tx))
            .is_ok()
        {
            cx.spawn(async move |owner, c| {
                if let Ok(status) = rx.await {
                    let _ = owner.update(c, |r, c| {
                        r.proofing.status = status.map(|key| say(key, &[]));
                        c.notify();
                    });
                }
            })
            .detach();
        }
    }

    pub(super) fn attach_proofing(&mut self, input: &Entity<InputState>, cx: &mut Context<Self>) {
        let page = Rc::new(RefCell::new(Page::default()));
        self.proofing.pages.insert(input.entity_id(), page.clone());
        let marks = page.clone();
        let body = input.downgrade();
        let owner = cx.weak_entity();
        input.update(cx, |i, _| {
            i.decorate(
                Rc::new(move |text, _| {
                    let p = marks.borrow();
                    if p.checked != text {
                        return vec![];
                    }
                    p.hits
                        .iter()
                        .map(|h| {
                            let color =
                                gpui::rgb(if h.grammar { 0x3584e4 } else { 0xe01b24 }).into();
                            (
                                h.range.clone(),
                                gpui::HighlightStyle {
                                    underline: Some(gpui::UnderlineStyle {
                                        thickness: px(1.2),
                                        color: Some(color),
                                        wavy: true,
                                    }),
                                    ..Default::default()
                                },
                            )
                        })
                        .collect()
                }),
                Rc::new(move |at, text, _| {
                    let p = page.borrow();
                    if p.checked != text {
                        return vec![];
                    }
                    let Some(hit) = p.hits.iter().find(|h| h.range.contains(&at)) else {
                        return vec![];
                    };
                    let mut items = vec![];
                    if !hit.reason.is_empty() {
                        items.push(PopupMenuItem::new(hit.reason.clone()).disabled(true));
                    }
                    for fix in &hit.fixes {
                        let (body, range, fix, expected) = (
                            body.clone(),
                            hit.range.clone(),
                            fix.clone(),
                            text.to_owned(),
                        );
                        items.push(PopupMenuItem::new(fix.clone()).on_click(move |_, w, c| {
                            let _ = body.update(c, |i, c| {
                                if i.value().as_ref() == expected {
                                    i.replace_range(range.clone(), fix.clone(), w, c);
                                }
                            });
                        }));
                    }
                    for learn in [false, true] {
                        if learn && hit.grammar {
                            continue;
                        }
                        let (owner, word, reason) = (
                            owner.clone(),
                            text[hit.range.clone()].to_owned(),
                            hit.reason.clone(),
                        );
                        let label = say(
                            if learn {
                                "proofing.learn"
                            } else {
                                "proofing.ignore"
                            },
                            &[],
                        );
                        items.push(PopupMenuItem::new(label).on_click(move |_, _, c| {
                            let _ = owner.update(c, |r, c| {
                                if learn && let Some(sender) = &r.proofing.sender {
                                    let _ = sender.send(Job::Learn(word.clone()));
                                }
                                r.proofing.ignored.insert((word.clone(), reason.clone()));
                                r.refresh_proofing(c);
                            });
                        }));
                    }
                    items
                }),
            )
        });
        cx.subscribe(input, |r, input, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change) {
                r.proof(&input, c);
            }
        })
        .detach();
        let id = input.entity_id();
        cx.observe_release(input, move |r, _, _| {
            r.proofing.pages.remove(&id);
        })
        .detach();
        self.proof(input, cx);
    }

    fn proof(&mut self, input: &Entity<InputState>, cx: &mut Context<Self>) {
        let Some(page) = self.proofing.pages.get(&input.entity_id()).cloned() else {
            return;
        };
        *page.borrow_mut() = Page::default();
        if !self.store.spell_check {
            input.update(cx, |_, c| c.notify());
            return;
        }
        let sender = self.proofing.sender.get_or_insert_with(worker).clone();
        let body = input.downgrade();
        let weak = Rc::downgrade(&page);
        page.borrow_mut().task = Some(cx.spawn(async move |owner, c| {
            c.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let Ok(text) = body.update(c, |i, _| i.value().to_string()) else {
                return;
            };
            let (tx, rx) = tokio::sync::oneshot::channel();
            if sender.send(Job::Check(text.clone(), tx)).is_err() {
                return;
            }
            let Ok((mut hits, status)) = rx.await else {
                return;
            };
            let _ = owner.update(c, |r, c| {
                let Some(page) = weak.upgrade() else { return };
                hits.retain(|h| {
                    !r.proofing
                        .ignored
                        .contains(&(text[h.range.clone()].to_owned(), h.reason.clone()))
                });
                let mut p = page.borrow_mut();
                p.checked = text;
                p.hits = hits;
                r.proofing.status = status.map(|key| say(key, &[]));
                let _ = body.update(c, |_, c| c.notify());
                c.notify();
            });
        }));
    }

    pub(super) fn refresh_proofing(&mut self, cx: &mut Context<Self>) {
        let inputs: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|t| {
                if let Tab::Note(n) = t {
                    Some(n.text.clone())
                } else {
                    None
                }
            })
            .collect();
        for input in inputs {
            self.proof(&input, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_ranges_exclude_half_surrogates() {
        let s = "🤔 é wrng";
        assert_eq!(&s[utf16_range(s, 5, 4).unwrap()], "wrng");
        assert_eq!(utf16_range(s, 1, 1), None);
        assert_eq!(utf16_range(s, 5, 100), None);
    }
    #[test]
    fn ignores_markup_without_moving_prose() {
        let source = "👁 \x60bäd\x60 [[page]] @name #123 https://example.com snake_case fooBar brigde\n\x60\x60\x60rust\nbrigde\n\x60\x60\x60\n[words](https://example.com)";
        let masked = masked(source);
        assert_eq!(source.len(), masked.len());
        assert_eq!(source.find("brigde"), masked.find("brigde"));
        assert_eq!(masked.matches("brigde").count(), 1);
        assert!(masked.contains("words"));
        for skip in ["bäd", "page", "name", "123", "https", "snake", "fooBar"] {
            assert!(!masked.contains(skip));
        }
    }
    #[test]
    fn whats_masked_is_nobodys_mistake() {
        let source = "Skip the \x60code\x60 the end is is here for all.";
        let masked = masked(source);
        let shown = |words: std::ops::Range<usize>| about_whats_written(&masked, words, source);
        let at = |s: &str| source.find(s).unwrap();
        // (the spaces in its place, those with the words' own beside them, a word on each side of it)
        assert!(!shown(at("\x60code")..at("\x60 the") + 1));
        assert!(!shown(at(" \x60code")..at("the end")));
        assert!(!shown(at("the")..at(" end")));
        assert!(shown(at("is is")..at(" here")));
        assert!(shown(0..source.len()), "the whole sentence");
    }
}

#[cfg(feature = "snapshot")]
impl Record {
    pub(super) fn proof_scene(
        &mut self,
        mode: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui::{MouseButton, PlatformInput};
        let Some(Tab::Note(note)) = self.tabs.get(self.selected) else {
            panic!("expected a note")
        };
        let input = note.text.clone();
        let page = self.proofing.pages[&input.entity_id()].clone();
        cx.spawn_in(window, async move |owner, c| {
            for _ in 0..180 {
                if !page.borrow().checked.is_empty() {
                    break;
                }
                c.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                c.update(|w, c| w.draw(c).clear(c)).unwrap();
            }
            let at = {
                let p = page.borrow();
                assert!(!p.checked.is_empty(), "no checker response");
                let typo = p.checked.find("brigde").unwrap();
                let hit = p
                    .hits
                    .iter()
                    .find(|h| h.range.start == typo && !h.grammar)
                    .expect("spelling");
                assert!(hit.fixes.iter().any(|s| s == "bridge"), "{:?}", hit.fixes);
                assert!(
                    p.hits
                        .iter()
                        .any(|h| h.grammar && p.checked[h.range.clone()].contains("the"))
                );
                assert!(
                    p.hits
                        .iter()
                        .all(|h| h.range.start < p.checked.find("Skip").unwrap())
                );
                // (nor the heading, in sentence case)
                #[cfg(target_os = "linux")]
                assert!(p.hits.iter().all(|h| h.range.start >= typo), "{:?}", p.hits);
                typo + 2
            };
            if mode == "off" {
                owner
                    .update(c, |r, c| {
                        r.store.spell_check = false;
                        r.refresh_proofing(c);
                        r.save_now()
                    })
                    .unwrap();
                assert!(page.borrow().hits.is_empty());
                assert!(!client_core::record::store::Store::open().spell_check);
            } else if mode == "menu" || mode == "fix" {
                let position = c
                    .update(|_, c| input.read(c).bounds_for_offset(at).unwrap().center())
                    .unwrap();
                for event in [
                    PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position,
                        ..Default::default()
                    }),
                    PlatformInput::MouseDown(gpui::MouseDownEvent {
                        position,
                        button: MouseButton::Right,
                        click_count: 1,
                        ..Default::default()
                    }),
                    PlatformInput::MouseUp(gpui::MouseUpEvent {
                        position,
                        button: MouseButton::Right,
                        click_count: 1,
                        ..Default::default()
                    }),
                ] {
                    c.update(|w, c| {
                        w.dispatch_event(event, c);
                        w.draw(c).clear(c);
                    })
                    .unwrap();
                }
                if mode == "fix" {
                    assert_eq!(
                        page.borrow()
                            .hits
                            .iter()
                            .find(|h| h.range.contains(&at))
                            .unwrap()
                            .fixes[0],
                        "bridge"
                    );
                    let position = c
                        .update(|w, _| gpui_kit::scene::place("menu:bridge", w).expect("the fix in the menu").center())
                        .unwrap();
                    for event in [
                        PlatformInput::MouseMove(gpui::MouseMoveEvent {
                            position,
                            ..Default::default()
                        }),
                        PlatformInput::MouseDown(gpui::MouseDownEvent {
                            position,
                            button: MouseButton::Left,
                            click_count: 1,
                            ..Default::default()
                        }),
                        PlatformInput::MouseUp(gpui::MouseUpEvent {
                            position,
                            button: MouseButton::Left,
                            click_count: 1,
                            ..Default::default()
                        }),
                    ] {
                        c.update(|w, c| {
                            w.dispatch_event(event, c);
                            w.draw(c).clear(c);
                        })
                        .unwrap();
                    }
                    c.update(|_, c| assert!(input.read(c).value().contains("the bridge after")))
                        .unwrap();
                }
            }
            eprintln!("Proofing passed {mode}");
        })
        .detach();
    }
}
