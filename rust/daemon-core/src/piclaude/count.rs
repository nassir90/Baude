//! How full the window is, through a turn. pi counts what the session holds as the last reply's usage (the tokens of
//! its request and of what it said, as the server counted them) and what's been added since at 4 characters a
//! token. A model's tokenizer can take far more than that (Qwen's took 1.4 times as many for a file of numbers):
//! MLX's server says how many tokens each request holds before it reads it (Tally::flight), and for the others how
//! many the server counted for what was added, against pi's estimate, is learned as the session goes (ratio).

use super::pi::{Content, Message, Part, PiContextUsage};

/// What pi counts an image as, in characters.
pub(crate) const IMAGE_CHARS: i64 = 4800;
/// Characters added between two of the server's counts, at least, for the ratio to be learned from them.
const RATIO_FROM: i64 = 2000;

fn len(s: &Option<String>) -> i64 {
    s.as_deref().map_or(0, |s| s.chars().count() as i64)
}

pub(crate) fn content_chars(c: &Content) -> i64 {
    match c {
        Content::Text(t) => t.chars().count() as i64,
        Content::Parts(parts) => parts_chars(parts),
        Content::None(()) => 0,
    }
}

pub(crate) fn parts_chars(parts: &[Part]) -> i64 {
    parts
        .iter()
        .map(|p| match p.kind.as_str() {
            "text" => len(&p.text),
            "image" => IMAGE_CHARS,
            _ => 0,
        })
        .sum()
}

/// (any JSON: a tool call's input or result, counted as text)
fn compact(v: &Option<serde_json::Value>) -> i64 {
    v.as_ref().map_or(4, |v| {
        serde_json::to_string(v).map_or(0, |s| s.chars().count() as i64)
    })
}

/// A message's characters, as pi estimates its tokens from them (4 a token), an image as IMAGE_CHARS.
pub(crate) fn chars(m: &Message) -> i64 {
    match m.role.as_str() {
        "system" => {
            content_chars(&m.content)
                + m.sections
                    .iter()
                    .flatten()
                    .map(|(_, v)| len(v))
                    .sum::<i64>()
                + m.tools_added
                    .as_ref()
                    .filter(|t| super::truthy(t))
                    .map_or(0, |_| compact(&m.tools_added))
        }
        "assistant" => match &m.content {
            Content::Parts(parts) => parts
                .iter()
                .map(|b| match b.kind.as_str() {
                    "toolCall" => len(&b.name) + compact(&b.arguments),
                    "text" => len(&b.text),
                    _ => len(&b.thinking),
                })
                .sum(),
            _ => 0,
        },
        "bashExecution" => len(&m.command) + len(&m.output),
        "branchSummary" | "compactionSummary" => len(&m.summary),
        _ => content_chars(&m.content),
    }
}

/// What a reply's usage says its request held and it said, as pi counts it (0: a reply pi doesn't count from).
pub(crate) fn counted_of(m: &Message) -> i64 {
    if m.role != "assistant" || matches!(m.stop_reason.as_deref(), Some("aborted" | "error")) {
        return 0;
    }
    let u = m.usage.unwrap_or_default();
    u.total_tokens
        .filter(|t| *t != 0)
        .unwrap_or(u.input + u.output + u.cache_read + u.cache_write)
}

/// The session's count, as it goes.
#[derive(Debug, Default)]
pub(crate) struct Tally {
    /// Characters added to the session, all told (messages sent, tools' results; images as pi counts them).
    chars: i64,
    /// The last reply's usage, all of it (what pi's count starts from), and chars then.
    counted: Option<i64>,
    counted_at: i64,
    /// Nothing but tools' results added since the count: what the ratio's learned from.
    results_only: bool,
    /// The server's tokens for what was added, over pi's estimate of them.
    ratio: Option<f64>,
    /// pi's estimate of what's left once it's summarised, or of a session taken up again.
    estimated: Option<i64>,
    estimated_at: i64,
    /// The tokens of the request in flight, as MLX's server says, and chars then.
    sent: Option<i64>,
    sent_at: i64,
    pub compacting: bool,
    /// The tokens of the last reply's request (still in flight a moment after it's said).
    last_prompt: Option<i64>,
}

impl Tally {
    pub(crate) fn sent_message(&mut self, chars: i64) {
        self.chars += chars;
        self.results_only = false;
    }

    pub(crate) fn tool_result(&mut self, chars: i64) {
        self.chars += chars;
    }

    pub(crate) fn compaction_started(&mut self) {
        self.compacting = true;
        self.sent = None;
    }

    pub(crate) fn compaction_ended(&mut self, estimated: Option<Option<i64>>) {
        self.compacting = false;
        if let Some(est) = estimated {
            self.counted = None;
            self.sent = None;
            self.estimated = est;
            self.estimated_at = self.chars;
        }
    }

    /// A revert: counted again once it's done (recount).
    pub(crate) fn forget(&mut self) {
        self.counted = None;
        self.estimated = None;
        self.sent = None;
    }

    /// A reply's usage: the tokens its request held and it said, as the server counted them. How many what was
    /// added since the last count took, over pi's estimate of them, is learned from it: once enough was added to
    /// tell, tools' results only.
    pub(crate) fn measured(&mut self, m: &Message) {
        let total = counted_of(m);
        if total == 0 {
            return;
        }
        let prompt = total - m.usage.map_or(0, |u| u.output);
        let added = self.chars - self.counted_at;
        if let Some(counted) = self.counted
            && self.results_only
            && added >= RATIO_FROM
            && prompt > counted
        {
            let r = ((prompt - counted) as f64 / (added as f64 / 4.0)).clamp(0.5, 3.0);
            self.ratio = Some(self.ratio.map_or(r, |was| (was + r) / 2.0));
        }
        self.counted = Some(total);
        self.counted_at = self.chars;
        self.results_only = true;
        self.estimated = None;
        self.sent = None;
        self.last_prompt = Some(prompt);
    }

    /// How many tokens the session holds: the request in flight's, as MLX's server says, and what's been added since;
    /// else from pi's contextUsage (u), what was added since the last reply's count in the ratio the server's
    /// counted such things. Since pi summarised (it says null till a reply's counted it), or a summarised session's
    /// taken up again, pi's estimate of what's left and what's come since, in that ratio too.
    pub(crate) fn used(&self, u: Option<PiContextUsage>) -> i64 {
        let r = self.ratio.unwrap_or(1.0);
        if let Some(sent) = self.sent {
            return (sent as f64 + (self.chars - self.sent_at) as f64 / 4.0 * r).round() as i64;
        }
        let Some(u) = u else {
            return 0;
        };
        let Some(tokens) = u.tokens else {
            return ((self.estimated.unwrap_or(0) as f64
                + (self.chars - self.estimated_at) as f64 / 4.0)
                * r)
                .round() as i64;
        };
        match self.counted {
            Some(c) if tokens >= c => (c as f64 + (tokens - c) as f64 * r).round() as i64,
            _ => (tokens as f64 * r).round() as i64,
        }
    }

    /// Where pi's count of the session starts, read from its messages: the last reply it counts and what came after;
    /// and its estimate of all of them (a session taken up again, or reverted).
    pub(crate) fn recount(&mut self, msgs: &[Message]) {
        let last = msgs.iter().rposition(|m| counted_of(m) != 0);
        let system = msgs.iter().rfind(|m| m.role == "system");
        let whole: i64 = system
            .into_iter()
            .chain(msgs.iter().filter(|m| m.role != "system"))
            .map(|m| (chars(m) + 3).div_euclid(4))
            .sum();
        self.estimated = Some(whole);
        self.estimated_at = self.chars;
        self.sent = None;
        match last {
            None => self.counted = None,
            Some(i) => {
                let after = &msgs[i + 1..];
                self.counted = Some(counted_of(&msgs[i]));
                self.counted_at = self.chars - after.iter().map(chars).sum::<i64>();
                self.results_only = after.iter().all(|m| m.role == "toolResult");
            }
        }
    }

    /// MLX's server's count of the request in flight (n; sure: it's this chat's for certain): taken, Some(n), if
    /// it's new and, when not sure, near what's expected.
    pub(crate) fn flight(&mut self, n: i64, sure: bool) -> Option<i64> {
        if n == 0 || Some(n) == self.sent || Some(n) == self.last_prompt || self.compacting {
            return None;
        }
        if !sure && let Some(counted) = self.counted {
            let expected = counted as f64
                + (self.chars - self.counted_at) as f64 / 4.0 * self.ratio.unwrap_or(1.0);
            if (n as f64 - expected).abs() > expected / 4.0 {
                return None;
            }
        }
        self.sent = Some(n);
        self.sent_at = self.chars;
        Some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::piclaude::pi::PiUsage;

    fn reply(input: i64, output: i64) -> Message {
        Message {
            role: "assistant".into(),
            usage: Some(PiUsage {
                input,
                output,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn counts_from_the_last_reply_and_learns_the_ratio() {
        let mut t = Tally::default();
        t.sent_message(400);
        t.measured(&reply(1000, 100));
        // tools' results only, 4000 characters (1000 by pi's estimate) that took 2000 tokens
        t.tool_result(4000);
        t.measured(&reply(3100, 50));
        assert_eq!(t.ratio, Some(2.0));
        // pi says 3150 + 250 (1000 characters more): those 250 count twice
        let used = t.used(Some(PiContextUsage {
            tokens: Some(3400),
            context_window: None,
        }));
        assert_eq!(used, 3150 + 500);
        // MLX's server says what the request in flight holds: taken, and what's added after it in the ratio
        assert_eq!(t.flight(3700, true), Some(3700));
        t.tool_result(400);
        assert_eq!(t.used(None), 3700 + 200);
        // not sure it's this chat's, and far from what's expected: passed over
        assert_eq!(t.flight(90000, false), None);
    }

    #[test]
    fn errors_and_aborts_arent_counted() {
        let mut m = reply(10, 5);
        assert_eq!(counted_of(&m), 15);
        m.stop_reason = Some("error".into());
        assert_eq!(counted_of(&m), 0);
    }

    #[test]
    fn a_summarised_session_is_estimated() {
        let mut t = Tally::default();
        t.measured(&reply(5000, 10));
        t.compaction_ended(Some(Some(1200)));
        t.sent_message(800);
        assert_eq!(
            t.used(Some(PiContextUsage {
                tokens: None,
                context_window: None
            })),
            1400
        );
    }
}
