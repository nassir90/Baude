//! The nouns a chat's replies take as known that nothing introduced: "the platform", "the current job", when no "a
//! platform" or "a job" is said anywhere in it, and your notes don't mention one.
//!
//! A sentence's words are tagged by harper-brill (a small tagger with its data compiled in: nothing fetched, no process
//! kept running) and put together here into noun phrases. A phrase's last noun, in the singular, is what it's about.
//! That's introduced by "a" or "an" before it anywhere in the chat, or by any mention in the notes. A "the" phrase whose
//! noun isn't introduced is marked, unless it names itself: a code name (with _ in it) or a capitalised one.

mod prose;

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

use harper_brill::{BrillTagger, FreqDict, Tagger, UPOS, brill_tagger};

pub use prose::blocks;

/// What every chat has, introduced or not.
const ALWAYS_KNOWN: [&str; 3] = ["user", "conversation", "chat"];

/// One message of a chat; marked: a reply, whose phrases are looked for (what you typed only introduces).
pub struct Message {
    pub text: String,
    pub marked: bool,
}

/// A noun phrase: "the current job".
#[derive(Debug, Clone, PartialEq)]
struct Phrase {
    text: String,
    /// The word before it: "the", "a", or none.
    article: Option<Article>,
    /// It names itself: "the Save button", "the build_app step".
    named: bool,
    /// Its nouns in the singular, the last what it's about.
    nouns: Vec<String>,
    /// Those with a word in -s straight after: that may be what they do ("the server logs errors"), and then the phrase is
    /// about them.
    doers: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Article {
    The,
    A,
    Other,
}

/// Looks through one chat, again as it grows: what was read of it the last time isn't read again.
#[derive(Default)]
pub struct Tracker {
    read: HashMap<String, Arc<[Phrase]>>,
}

impl Tracker {
    /// The unexplained phrases of each message, in the order said, each once. known: the notes' pages.
    pub fn unexplained(&mut self, messages: &[Message], known: &[String]) -> Vec<Vec<String>> {
        let tagger = brill_tagger();
        // (only what's there now is kept: not a reply as it was before it grew)
        let mut before = std::mem::take(&mut self.read);
        let mut read = |text: &str| -> Arc<[Phrase]> {
            let phrases = self.read.get(text).cloned().or_else(|| before.remove(text)).unwrap_or_else(|| {
                let reader = Reader { tagger: &tagger };
                blocks(text).iter().flat_map(|block| reader.phrases_in(block)).collect()
            });
            self.read.insert(text.to_owned(), phrases.clone());
            phrases
        };
        let notes: Vec<_> = known.iter().map(|page| read(page)).collect();
        let said: Vec<_> = messages.iter().map(|m| read(&m.text)).collect();
        let mut introduced: HashSet<&str> = ALWAYS_KNOWN.into();
        introduced.extend(notes.iter().flat_map(|page| page.iter()).flat_map(|p| p.nouns.iter().map(String::as_str)));
        introduced.extend(
            said.iter().flat_map(|m| m.iter()).filter(|p| p.article == Some(Article::A)).filter_map(|p| p.nouns.last()).map(String::as_str),
        );
        messages
            .iter()
            .zip(&said)
            .map(|(message, phrases)| {
                let mut out: Vec<String> = Vec::new();
                for p in phrases.iter().filter(|_| message.marked) {
                    if p.article == Some(Article::The)
                        && !p.named
                        && !p.nouns.last().into_iter().chain(&p.doers).any(|n| introduced.contains(n.as_str()))
                        && !out.contains(&p.text)
                    {
                        out.push(p.text.clone());
                    }
                }
                out
            })
            .collect()
    }
}

struct Reader<'a> {
    tagger: &'a BrillTagger<FreqDict>,
}

impl Reader<'_> {
    fn phrases_in(&self, text: &str) -> Vec<Phrase> {
        let spans = words(text);
        let tokens: Vec<String> = spans.iter().map(|r| text[r.clone()].replace('’', "'")).collect();
        let kinds = self.kinds(&tokens);
        let mut out = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            let from = i;
            let article = (kinds[i] == Kind::Determiner).then(|| match tokens[i].to_lowercase().as_str() {
                "the" => Article::The,
                "a" | "an" => Article::A,
                _ => Article::Other,
            });
            let first = from + usize::from(article.is_some());
            let end = (first..tokens.len()).find(|&k| !matches!(kinds[k], Kind::Noun | Kind::Modifier)).unwrap_or(tokens.len());
            // (it ends in a noun: "the job running" is about the job)
            let Some(last) = (first..end).rev().find(|&k| kinds[k] == Kind::Noun) else {
                i = end.max(from + 1);
                continue;
            };
            let said = first..last + 1;
            let one = |k: usize| self.singular(&tokens[k].to_lowercase());
            let nouns = said.clone().filter(|&k| kinds[k] == Kind::Noun);
            out.push(Phrase {
                text: text[spans[from].start..spans[last].end].to_owned(),
                article,
                named: tokens[said.clone()].iter().any(|w| w.contains('_') || w.starts_with(|c: char| c.is_uppercase())),
                doers: nouns.clone().filter(|&k| k < last && tokens[k + 1].ends_with('s') && tokens[k + 1] != "'s").map(one).collect(),
                nouns: nouns.map(one).collect(),
            });
            i = last + 1;
        }
        out
    }

    /// What each word is in a noun phrase. The tagger's word for it, but a word it doesn't know, or one it takes for a verb
    /// where only a noun can be ("the build failed"), goes by its place and its ending.
    fn kinds(&self, tokens: &[String]) -> Vec<Kind> {
        let tags = self.tagger.tag_sentence(tokens);
        let mut out: Vec<Kind> = Vec::with_capacity(tokens.len());
        for (i, word) in tokens.iter().enumerate() {
            let low = word.to_lowercase();
            let before = i.checked_sub(1).map(|b| out[b]);
            let participle = low.ends_with("ing") || low.ends_with("ed");
            // ("the backend restarts the platform": an -s word between a noun and another phrase is what the noun does)
            let does = before == Some(Kind::Noun)
                && low.ends_with('s')
                && !low.ends_with("ss")
                && (tags.get(i + 1).is_some_and(|t| matches!(t, Some(UPOS::DET | UPOS::PRON | UPOS::ADV)))
                    || tokens.get(i + 1).is_some_and(|next| ["up", "out", "down", "off", "back"].contains(&next.as_str())));
            // ("the clients reconnect": a word it doesn't know after several of something is what they do)
            let many_do = before == Some(Kind::Noun) && tokens[i - 1].ends_with('s') && !low.ends_with('s');
            let kind = match tags[i] {
                // (a possessive: "the platform's backend", "the jobs' logs"; any other ' is a quote's)
                _ if low == "'s" || low == "'" && i > 0 && tokens[i - 1].ends_with('s') => Kind::Modifier,
                _ if !low.contains(char::is_alphanumeric) || APART.contains(&low.as_str()) || SHORT.iter().any(|end| low.ends_with(end)) => Kind::Other,
                _ if !low.contains(char::is_alphabetic) => Kind::Modifier,
                Some(UPOS::DET) => Kind::Determiner,
                Some(UPOS::ADJ | UPOS::NUM) => Kind::Modifier,
                Some(UPOS::NOUN | UPOS::PROPN) | None if does => Kind::Other,
                Some(UPOS::NOUN | UPOS::PROPN) => Kind::Noun,
                Some(UPOS::VERB) if participle => Kind::Modifier,
                // ("the build failed", "the old build failed"; but "the first runs hourly", "the job's done")
                Some(UPOS::VERB) if before == Some(Kind::Determiner) => Kind::Noun,
                Some(UPOS::VERB) if before == Some(Kind::Modifier) && !low.ends_with('s') && !tokens[i - 1].starts_with('\'') => Kind::Noun,
                None if low.ends_with("ly") || many_do => Kind::Other,
                None if participle => Kind::Modifier,
                None => Kind::Noun,
                Some(_) => Kind::Other,
            };
            out.push(kind);
        }
        out
    }

    /// A noun in the singular ("caches" → "cache"), so one is known by the other.
    fn singular(&self, noun: &str) -> String {
        if let Some((_, one)) = IRREGULAR.iter().find(|(many, _)| *many == noun) {
            return (*one).to_owned();
        }
        let one = noun.strip_suffix('s').unwrap_or(noun);
        // (status, analysis; but menus, and the short names of things: apis, gpus)
        let whole = SAME.contains(&noun) || noun.ends_with("ss") || noun.ends_with("ias")
            || (noun.ends_with("us") || noun.ends_with("is")) && one.len() > 3 && !self.knows(one);
        if noun.len() < 4 || !noun.ends_with('s') || whole {
            return noun.to_owned();
        }
        if let Some(stem) = noun.strip_suffix("ies") {
            return if stem.len() < 2 || self.knows(one) && !self.knows(&format!("{stem}y")) { one.to_owned() } else { format!("{stem}y") };
        }
        let Some(stem) = noun.strip_suffix("es") else { return one.to_owned() };
        let hisses = ["ss", "sh", "ch", "x", "zz", "us", "ias", "o"].iter().any(|end| stem.ends_with(end));
        if hisses && !self.knows(one) { stem.to_owned() } else { one.to_owned() }
    }

    fn knows(&self, word: &str) -> bool {
        self.tagger.tag_sentence(&[word.to_owned()])[0].is_some()
    }
}

/// Never in a noun phrase, whatever the tagger has them as ("the 3 are fine", "the new one works").
const APART: [&str; 11] = ["are", "be", "been", "former", "had", "is", "latter", "one", "ones", "was", "were"];

/// How a word with a verb's short form ends: "the user can't", "the job'll".
const SHORT: [&str; 6] = ["n't", "'ll", "'re", "'ve", "'d", "'m"];

/// One of them already.
const SAME: [&str; 10] = ["atlas", "axis", "canvas", "gas", "iris", "lens", "news", "plus", "series", "species"];

const IRREGULAR: [(&str, &str); 21] = [
    ("analyses", "analysis"),
    ("axes", "axis"),
    ("canvases", "canvas"),
    ("children", "child"),
    ("criteria", "criterion"),
    ("feet", "foot"),
    ("halves", "half"),
    ("hypotheses", "hypothesis"),
    ("indices", "index"),
    ("knives", "knife"),
    ("leaves", "leaf"),
    ("lenses", "lens"),
    ("lives", "life"),
    ("matrices", "matrix"),
    ("men", "man"),
    ("mice", "mouse"),
    ("quizzes", "quiz"),
    ("shelves", "shelf"),
    ("vertices", "vertex"),
    ("wolves", "wolf"),
    ("women", "woman"),
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Determiner,
    /// An adjective, a number, a participle, a possessive's 's.
    Modifier,
    Noun,
    Other,
}

/// Where each word and mark of a text is. A name stays whole (build_app, client-side, main.rs, and/or); a possessive's 's is a
/// word of its own.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    for word in text.split_whitespace() {
        let at = word.as_ptr() as usize - text.as_ptr() as usize;
        let mut from = 0;
        for (i, c) in word.char_indices() {
            let next = i + c.len_utf8();
            let within = word[..i].ends_with(char::is_alphanumeric) && word[next..].starts_with(char::is_alphanumeric);
            let possessive = matches!(c, '\'' | '’') && matches!(&word[next..].trim_end_matches(|c: char| !c.is_alphanumeric()), &"s" | &"");
            let joins = c.is_alphanumeric() || c == '_' || within && !matches!(c, ',' | ';' | '(' | ')' | '[' | ']' | '"' | '“' | '”' | '—' | '…');
            if joins && !possessive {
                continue;
            }
            if from < i {
                out.push(at + from..at + i);
            }
            if possessive {
                let end = if word[next..].starts_with('s') { next + 1 } else { next };
                out.push(at + i..at + end);
                from = end;
            } else {
                out.push(at + i..at + next);
                from = next;
            }
            // (what's after a possessive's s is only marks, and they aren't looked at)
            if possessive {
                for (k, c) in word[from..].char_indices() {
                    out.push(at + from + k..at + from + k + c.len_utf8());
                }
                from = word.len();
                break;
            }
        }
        if from < word.len() {
            out.push(at + from..at + word.len());
        }
    }
    out
}

/// Where phrases are said in a text as it's drawn: whole words, a line's break the same as a space, the longest phrase there is
/// at each place.
pub fn find(phrases: &[String], text: &str) -> Vec<Range<usize>> {
    let whole = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut before = None;
    let mut done = 0;
    for (at, c) in text.char_indices() {
        if at >= done
            && !before.is_some_and(whole)
            && let Some(end) = phrases.iter().filter_map(|p| said_at(p, text, at)).filter(|&end| !text[end..].starts_with(whole)).max()
        {
            out.push(at..end);
            done = end;
        }
        before = Some(c);
    }
    out
}

/// Where phrase ends, if it's said at byte at of text.
fn said_at(phrase: &str, text: &str, at: usize) -> Option<usize> {
    let mut rest = &text[at..];
    for (i, word) in phrase.split(' ').enumerate() {
        if i > 0 {
            let next = rest.trim_start();
            if next.len() == rest.len() {
                return None;
            }
            rest = next;
        }
        rest = rest.strip_prefix(word)?;
    }
    Some(text.len() - rest.len())
}

#[cfg(test)]
mod tests;
