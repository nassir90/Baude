//! Decode on a worker while the caller speaks. Only End, or a Cut in dictation, gives a phrase's final words.
use client_core::copy::say;
use super::*;
use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig};
pub(super) const MODEL: &str = "sherpa-onnx-nemo-streaming-fast-conformer-transducer-en-480ms-int8";

pub fn installed() -> bool {
    dependencies::nemo(&local::root())
}

pub enum Input {
    Audio(Vec<f32>),
    /// Sent mid-phrase: the words begun by now are one Said, those after it the next's. The recogniser hears on without
    /// a break: ending the sound there would lose the words either side of it.
    Cut,
    End,
}

pub fn listen(mut input: UnboundedReceiver<Input>, events: &Events) -> Result<()> {
    let mut decoder = decoder()?;
    let _ = events.send(Event::Status(say("voice.widget_listening", &[])));
    while let Some(frame) = input.blocking_recv() {
        if events.is_closed() {
            break;
        }
        for heard in decoder(frame) {
            let _ = events.send(heard.event);
        }
    }
    Ok(())
}

/// How much sound after a cut it takes for every word begun before it to be whole. (Mostly sooner: the next word's
/// begun, or the phrase is over.)
const KNOWN: usize = 16000 * 2;

/// How long after a word's begun the recogniser says it was, in seconds (0.3 to 0.45 as measured).
const LATE: f32 = 0.4;

pub(super) struct Heard {
    pub event: Event,
    /// Of a cut's Said: about where in the phrase's sound its last word is, and the first after it, in samples (None:
    /// none's been said).
    pub last: Option<usize>,
    pub next: Option<usize>,
}

impl From<Event> for Heard {
    fn from(event: Event) -> Self {
        Self { event, last: None, next: None }
    }
}

/// Where in a phrase's tokens (each with when it was said, in seconds; a word's first starts with a space) the first
/// word begun after `cut` is, looking from `from` on. None: none has been.
fn after(tokens: &[String], times: &[f32], from: usize, cut: f32) -> Option<usize> {
    (from..tokens.len()).find(|&i| begins(&tokens[i]) && times.get(i).is_some_and(|t| *t - LATE > cut))
}

fn begins(token: &str) -> bool {
    token.starts_with([' ', '\u{2581}'])
}

fn joined(tokens: &[String]) -> String {
    tokens.concat().replace('\u{2581}', " ").trim().to_owned()
}

/// Reuse the model across utterances. Dictation can replace the final
/// transcript with Whisper while retaining the same live captions. A phrase gives one Said, and one more for each
/// Input::Cut in it, in order.
pub(super) fn decoder() -> Result<impl FnMut(Input) -> Vec<Heard>> {
    let mut cfg = OnlineRecognizerConfig::default();
    let m = &mut cfg.model_config;
    m.transducer.encoder = local::path(MODEL, "encoder.int8.onnx");
    m.transducer.decoder = local::path(MODEL, "decoder.int8.onnx");
    m.transducer.joiner = local::path(MODEL, "joiner.int8.onnx");
    m.tokens = local::path(MODEL, "tokens.txt");
    m.num_threads = 2;
    cfg.decoding_method = Some("greedy_search".into());
    let model = OnlineRecognizer::create(&cfg).with_context(|| say("speech.streaming_unread", &[]))?;
    let mut stream = model.create_stream();
    let mut partial = String::new();
    // (the phrase's sound so far, its tokens already given, and the cuts in it whose words aren't)
    let (mut heard, mut given) = (0, 0);
    let mut cuts = std::collections::VecDeque::new();
    Ok(move |frame| {
        let done = matches!(frame, Input::End);
        match frame {
            Input::Audio(samples) => {
                heard += samples.len();
                stream.accept_waveform(16000, &samples)
            }
            Input::Cut => {
                cuts.push_back(heard);
                return Vec::new();
            }
            Input::End => {
                // Finish the final encoder chunk without waiting for more mic audio: a second, or a last word stopped at
                // its very end loses its own end.
                stream.accept_waveform(16000, &[0.; 16000]);
                stream.input_finished();
            }
        }
        if !done && !model.is_ready(&stream) && cuts.front().is_none_or(|cut| heard < cut + KNOWN) {
            return Vec::new();
        }
        while model.is_ready(&stream) {
            model.decode(&stream)
        }
        let result = model.get_result(&stream);
        let (tokens, times) = result.as_ref().map_or((&[][..], &[][..]), |r| (&r.tokens, r.timestamps.as_deref().unwrap_or_default()));
        let mut events = Vec::new();
        while let Some(&cut) = cuts.front() {
            let next = after(tokens, times, given, cut as f32 / 16000.);
            // (tokens only ever follow: one after the cut, and all before it are in)
            if next.is_none() && !done && heard < cut + KNOWN {
                break;
            }
            let to = next.unwrap_or(tokens.len());
            let at = |i: usize| (times.get(i).map_or(0., |t| t - LATE).max(0.) * 16000.) as usize;
            events.push(Heard {
                event: Event::Said(joined(&tokens[given..to])),
                last: (given..to).rfind(|&i| begins(&tokens[i])).map(at),
                next: next.map(at),
            });
            given = to;
            cuts.pop_front();
            partial.clear();
        }
        let text = match (given, &result) {
            (0, Some(r)) => r.text.trim().to_owned(),
            _ => joined(&tokens[given.min(tokens.len())..]),
        };
        if done {
            // Complete every onset, even when the detector heard only noise.
            partial.clear();
            stream = model.create_stream();
            (heard, given) = (0, 0);
            events.push(Event::Said(text).into());
        } else if !text.is_empty() && text != partial {
            partial = text;
            events.push(Event::Partial(partial.clone()).into());
        }
        events
    })
}

#[test]
fn a_cut_falls_between_words() {
    let tokens = [" that", "'s", " en", "ough", " now"].map(str::to_owned);
    let times = [0.1, 0.3, 0.6, 0.9, 1.4].map(|t| t + LATE);
    assert_eq!(after(&tokens, &times, 0, 0.7), Some(4), "a word begun is whole");
    assert_eq!(after(&tokens, &times, 0, 0.05), Some(0));
    assert_eq!(after(&tokens, &times, 4, 2.), None);
    assert_eq!(joined(&tokens[..4]), "that's enough");
}
