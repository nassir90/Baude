//! Decode on a worker while the caller speaks. Only End can submit a turn.
use super::*;
use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig};
pub(super) const MODEL: &str = "sherpa-onnx-nemo-streaming-fast-conformer-transducer-en-480ms-int8";

pub fn installed() -> bool {
    dependencies::nemo(&local::root())
}

pub enum Input {
    Audio(Vec<f32>),
    End,
}

pub fn listen(mut input: UnboundedReceiver<Input>, events: &Events) -> Result<()> {
    let mut decoder = decoder()?;
    let _ = events.send(Event::Status("Listening".into()));
    while let Some(frame) = input.blocking_recv() {
        if events.is_closed() {
            break;
        }
        if let Some(event) = decoder(frame) {
            let _ = events.send(event);
        }
    }
    Ok(())
}

/// Reuse the model across utterances. Dictation can replace the final
/// transcript with Whisper while retaining the same live captions.
pub(super) fn decoder() -> Result<impl FnMut(Input) -> Option<Event>> {
    let mut cfg = OnlineRecognizerConfig::default();
    let m = &mut cfg.model_config;
    m.transducer.encoder = local::path(MODEL, "encoder.int8.onnx");
    m.transducer.decoder = local::path(MODEL, "decoder.int8.onnx");
    m.transducer.joiner = local::path(MODEL, "joiner.int8.onnx");
    m.tokens = local::path(MODEL, "tokens.txt");
    m.num_threads = 2;
    cfg.decoding_method = Some("greedy_search".into());
    let model = OnlineRecognizer::create(&cfg).context("Failed to load streaming voice model")?;
    let mut stream = model.create_stream();
    let mut partial = String::new();
    Ok(move |frame| {
        let done = matches!(frame, Input::End);
        match frame {
            Input::Audio(samples) => stream.accept_waveform(16000, &samples),
            Input::End => {
                // Finish the final encoder chunk without waiting for more mic audio.
                stream.accept_waveform(16000, &[0.; 8000]);
                stream.input_finished();
            }
        }
        if !done && !model.is_ready(&stream) {
            return None;
        }
        while model.is_ready(&stream) {
            model.decode(&stream)
        }
        let text = model
            .get_result(&stream)
            .map(|r| r.text.trim().to_owned())
            .unwrap_or_default();
        if done {
            // Complete every onset, even when the detector heard only noise.
            partial.clear();
            stream = model.create_stream();
            Some(Event::Said(text))
        } else if !text.is_empty() && text != partial {
            partial = text;
            Some(Event::Partial(partial.clone()))
        } else {
            None
        }
    })
}
