use super::prose;

/// Only stable passages go to TTS. The final message replaces streaming
/// blocks (even their indices may change), so track text instead of indices.
#[derive(Default)]
pub(super) struct Narration {
    joined: Option<String>,
    spoken: String,
    generation: Option<u64>,
    last_len: usize,
}

impl Narration {
    pub fn join(&mut self, current: &str) {
        self.joined = Some(current.to_owned());
    }
    pub fn next(&mut self, text: &str, settled: bool, generation: u64) -> Option<String> {
        // Joining a running reply must not read its existing prefix aloud.
        let text = if let Some(prefix) = self.joined.as_deref() {
            match text.strip_prefix(prefix) {
                Some(tail) => tail,
                None => {
                    if settled {
                        *self = Self::default();
                    }
                    return None;
                }
            }
        } else {
            text
        };
        if !settled && self.last_len == text.len() {
            return None;
        }
        self.last_len = text.len();
        let cleaned = prose(text);
        if self.generation.is_some_and(|id| id != generation) {
            // The caller spoke over this reply. Never restart its tail.
            if settled {
                *self = Self::default();
            }
            return None;
        }
        let rest = cleaned.strip_prefix(&self.spoken);
        if settled {
            let tail = rest.unwrap_or(&cleaned).trim().to_owned();
            *self = Self::default();
            return (!tail.is_empty()).then_some(tail);
        }
        let rest = rest?;
        let min = if self.spoken.is_empty() { 40 } else { 115 };
        let boundary = rest
            .char_indices()
            .filter(|(i, c)| {
                *i >= min
                    && matches!(c, '.' | '!' | '?' | ';' | ':')
                    && rest[*i + 1..].starts_with(char::is_whitespace)
            })
            .map(|(i, _)| i + 1)
            .next_back()?;
        let passage = rest[..boundary].trim().to_owned();
        self.spoken.push_str(&rest[..boundary]);
        self.generation = Some(generation);
        Some(passage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIRST: &str = "I found the slow part of the speech recognition pipeline.";
    #[test]
    fn joining_a_reply_skips_prior_text_and_resets() {
        let mut n = Narration::default();
        n.join(FIRST);
        assert_eq!(n.next(FIRST, false, 0), None);
        assert_eq!(
            n.next(&format!("{FIRST} Next."), true, 0).as_deref(),
            Some("Next.")
        );
        n.join("partial");
        assert_eq!(n.next("rewritten final", true, 0), None);
        assert_eq!(n.next("New.", true, 0).as_deref(), Some("New."));
    }
    #[test]
    fn streams_once_and_skips_code() {
        let mut n = Narration::default();
        assert_eq!(n.next("I found", false, 0), None);
        let text = format!("{FIRST} Now we can test it.\n```sh\nsecret\n```");
        assert_eq!(n.next(&text, false, 0).as_deref(), Some(FIRST));
        assert_eq!(n.next(&text, false, 0), None);
        assert_eq!(
            n.next(&text, true, 0).as_deref(),
            Some("Now we can test it.")
        );
    }
    #[test]
    fn interruption_discards_later_tokens() {
        let mut n = Narration::default();
        let text = format!("{FIRST} More words.");
        assert!(n.next(&text, false, 1).is_some());
        assert_eq!(n.next(&text, true, 2), None);
        assert_eq!(n.next("Next turn.", true, 2).as_deref(), Some("Next turn."));
    }
}
