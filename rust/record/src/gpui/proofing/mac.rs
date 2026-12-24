use super::*;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{NSArray, NSRange, NSString, NSValue};

pub struct Checker;
impl Checker {
    pub fn new() -> Self {
        Self
    }
    pub fn status(&self) -> Option<&'static str> {
        None
    }
    pub fn learn(&mut self, word: &str) {
        objc2::rc::autoreleasepool(|_| {
            NSSpellChecker::sharedSpellChecker().learnWord(&NSString::from_str(word))
        });
    }

    pub fn check(&mut self, line: &str) -> Vec<Finding> {
        objc2::rc::autoreleasepool(|_| {
            let checker = NSSpellChecker::sharedSpellChecker();
            let text = NSString::from_str(line);
            let all = NSRange::new(0, line.encode_utf16().count());
            let mut out = vec![];
            // NSString and its result ranges use UTF-16. No word count requested.
            let results = unsafe {
                checker
                    .checkString_range_types_options_inSpellDocumentWithTag_orthography_wordCount(
                        &text,
                        all,
                        2 | 4,
                        None,
                        0,
                        None,
                        std::ptr::null_mut(),
                    )
            };
            for found in results.iter() {
                let r = found.range();
                if found.resultType().0 == 2 {
                    let Some(range) = utf16_range(line, r.location, r.length) else {
                        continue;
                    };
                    let guesses = checker
                        .guessesForWordRange_inString_language_inSpellDocumentWithTag(
                            r, &text, None, 0,
                        );
                    out.push(Finding {
                        range,
                        grammar: false,
                        reason: String::new(),
                        fixes: guesses
                            .iter()
                            .flat_map(|a| a.iter())
                            .take(6)
                            .map(|s| s.to_string())
                            .collect(),
                    });
                } else if let Some(details) = found.grammarDetails() {
                    for d in details.iter() {
                        let get = |key| d.objectForKey(&NSString::from_str(key));
                        let Some(value) =
                            get("NSGrammarRange").and_then(|v| v.downcast::<NSValue>().ok())
                        else {
                            continue;
                        };
                        // AppKit defines NSGrammarRange as an NSRange relative to the sentence.
                        let part = unsafe { value.rangeValue() };
                        let Some(start) = r.location.checked_add(part.location) else {
                            continue;
                        };
                        let Some(range) = utf16_range(line, start, part.length.max(1)) else {
                            continue;
                        };
                        let reason = get("NSGrammarUserDescription")
                            .and_then(|v| v.downcast::<NSString>().ok())
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        let options = get("NSGrammarCorrections")
                            .and_then(|v| v.downcast::<NSArray<AnyObject>>().ok());
                        let fixes = options
                            .iter()
                            .flat_map(|a| a.iter())
                            .filter_map(|s| s.downcast::<NSString>().ok())
                            .take(6)
                            .map(|s| s.to_string())
                            .collect();
                        out.push(Finding {
                            range,
                            grammar: true,
                            reason,
                            fixes,
                        });
                    }
                }
            }
            out
        })
    }
}
