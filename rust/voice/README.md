# Voice in Baude GTK and GPUI

With the composer empty, click the gray microphone to start listening.
Hold it to search and change the defaults for Output Model, Input Model
and Voice. Choose an output first to see the compatible voices. Both
Pocket outputs support NeMo streaming, CPU Whisper and MLX Whisper.
Codex Realtime handles input and output together. Selecting a Codex
voice updates the signed-in Codex account across sessions.

The accent-colored microphone pulses while
listening. Your words appear in a translucent message as you speak.
Only the final transcript goes to the chat.

Talking over a reply silences playback immediately. The host continues its
work and queues the new message, just as it does when you type. Click the
red square to interrupt the host task as well. Short pauses are merged
before sending. The grace period is 260 ms after the recognizer finishes,
or 850 ms for likely unfinished phrases.
The microphone stays steady for two seconds before pulsing again.
Click the microphone to turn voice off. Switching chats ends voice.
In a new chat the first utterance starts a session on the selected host.

* **Codex Voice** is available only with a Codex model selected. If it is
  the saved default, other models use Pocket CPU without changing that
  preference. Sign in to Codex CLI with ChatGPT.
  This uses the experimental v3 realtime protocol. Audio and spoken replies
  go to OpenAI. Playback opens when Baude asks Codex to read a reply.
* **CPU / Pocket TTS** uses Silero, streaming English NeMo Fast Conformer
  by default and Pocket TTS with nine voices through sherpa-onnx. Run `voice/models.sh` from
  `rust/` to install or upgrade. Captions update during speech. Only a
  finished turn is sent to chat. Streaming text is lowercase and unpunctuated.
  Older installations without the streaming weights use Whisper base.en.
* **MLX / Pocket TTS** on Apple Silicon runs 8-bit Pocket synthesis with
  eight voices. Install uv and run `voice/models.sh --mlx`.
  This creates a Python environment for MLX Audio. Baude starts the server
  on loopback per call with offline model loading and stops it on hangup.
  With CPU input, MLX warms up in parallel with listening. A very short first
  turn may still wait for that warmup.

Both Pocket engines keep audio local. Transcripts go to the active Baude
chat and its configured model. Local speech begins at a passage boundary
as a response streams. Spoken replies skip fenced code and are
limited to the first 1,000 characters. Speech interrupts local playback.
Use headphones to avoid microphone feedback. The app does not verify the
speaker's identity. With exactly one eligible tool request pending, review
the action on screen and say “approve request” or “deny request”. Use the
existing controls for multiple requests or a question.

## Dependencies

On the local host, Settings → Dependencies → Voice checks the files used by
the desktop app. The Rust crate `sherpa-onnx` runs the CPU models. Their
weights and speaker samples live outside the binary. MLX uses an isolated
Python environment and the Hugging Face cache on Apple Silicon.

For a missing item, copy the command and run it in a terminal. The desktop
executable runs its embedded installer with `--install-voice-models cpu`
or `--install-voice-models mlx`. Each installs the whole corresponding
set. The MLX command needs `uv`. Reopen Dependencies to refresh the checks.

The default asset directory is `~/.cache/baude-voice`. Set `BAUDE_VOICE_DIR`
for both setup and launch to relocate it. MLX weights use the Hugging Face cache.

## Development

From `rust/`, with a native toolchain and CMake installed, run

```sh
cargo run --locked -p frontend-gtk --features gtk
cargo run --locked -p frontend-gpui --features runtime-shaders
cargo test --locked -p frontend-gpui --features runtime-shaders shell::voice
cargo test --locked -p baude-voice
```

After installing both model sets, run the full audio tests with
`cargo test --locked -p baude-voice --lib -- --include-ignored --test-threads=1`.
This sends synthetic speech to Codex and consumes subscription usage.

## Measuring speech latency

Run `cargo test --locked -p baude-voice latency -- --ignored --nocapture --test-threads=1`
after installing both model sets. The tests replay the same two recordings
in real time and measure the delay between the last sound above the amplitude
threshold and a finalized transcript. They also measure time from submitting
a reply to the first buffered samples after warmup. These measurements exclude
the microphone, desktop UI, chat model and physical speaker.
