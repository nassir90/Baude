# Voice in Baude

With the composer empty, click the gray microphone to start listening.
Hold it to search and change the defaults for Output Model, Input Model
and Voice. Choose an output first to see the compatible voices. Both
Pocket outputs support NeMo streaming, Parakeet TDT and Whisper.
Codex Realtime handles input and output together. Selecting a Codex
voice updates the signed-in Codex account across sessions.

The active microphone stays steady in silence and pulses when speech is detected. Your words appear in a translucent message as you speak.
Only the final transcript goes to the chat.

Talking over a reply silences playback immediately. The host continues its
work and queues the new message, just as it does when you type. Click the
red square to interrupt the host task as well. Short pauses are merged
before sending. The grace period is 260 ms after the recognizer finishes,
or 850 ms for likely unfinished phrases.
The microphone stays steady for two seconds before pulsing again.
Click the microphone to turn voice off. Manually switching chats ends an ordinary chat call.
Realtime starts a session immediately. Local voice waits for the first utterance.

* **Codex Voice** is available only with a Codex model selected. If it is
  the saved default, other models use Pocket CPU without changing that
  preference. Sign in to Codex CLI with ChatGPT.
  This uses the experimental v3 realtime protocol. OpenAI receives audio and
  recent visible dialogue from the destination chat. Realtime answers directly.
  Baude saves completed transcripts and replies in the thread and adds them
  to Codex context without requesting another answer. A transfer starts with
  the destination’s history and voice settings.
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

## Talking to Meta and bots

Open Meta Shell with Ctrl+/ or ⌘/. Esc hides the shell. Its composer,
conversation, model and tools are shared with the Meta page. Click its mic
to talk to Meta, or hold to pick its local speech settings. Meta supports Claude and Codex.

During a call, ask the active chat or Meta to connect you to another bot,
switch to Meta, or end the call. The agent uses the `voice` tool to list
available bots and request a change. Only the current call owner can
use it. An ambiguous destination leaves the call in place so the agent
can ask which bot you meant. Spoken transfers require a tool-capable
agent. Transcript text alone never switches or ends a call.

The active call owns the floating avatar. Its badge shows the mic
while ready, a pulsating mic during detected speech, a speaker during
playback and a stop square while the model works.

Hold the mic in a bot's chat to save settings for that host and bot.
A bot inherits the default until you choose a setting. Pocket speaker
choices are independent. Changing a Codex account voice still changes it
for the entire account. Handoffs reuse local recognition and synthesis
when both models match, with a new playback ticket and fresh turn state.
A different backend or a Codex session starts a new call.

## Frames

Use ⌘N on macOS to pick a Baude window, Multiplex terminal, Emission,
Kubernetes or Docker. The plus control splits a content frame.
Baude opens Emission in its own window. Docker and Kubernetes are read-only
views using the chosen host's current context. Use the resource selector
or refresh to reload.

Meta can call `frame` to list, open, focus, split, resize, minimize,
maximize and restore windows. For example, ask “Open a terminal frame
and split it vertically with Docker.” A voice bot on an updated daemon
can also get this single tool through the frames relay when its agent
starts with the updated tool list. An already-running agent may need a
new turn or restart to discover it. The relay checks the active host and
bot before dispatching and does not expose Meta's other tools.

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

## NVIDIA Parakeet TDT

Hold the microphone, select a Pocket output for local calls, then choose
**CPU / Parakeet TDT v3** for multilingual speech or **CPU / Parakeet TDT v2**
for English. On Apple Silicon, **MLX / Parakeet TDT v3** uses MLX Audio.
Dictation uses the selected input for final text. NeMo streaming can supply
live captions if installed. Codex Realtime still handles both directions.

Install the desired input in Settings → Dependencies → Voice, or from the
Rust directory run one of these commands.

```sh
voice/models.sh --parakeet-v3
voice/models.sh --parakeet-v2
voice/models.sh --parakeet-mlx
```

Each command includes Silero for detecting speech. The CPU options use
checksum-verified 0.6B int8 Sherpa ONNX models. The MLX option requires
Apple Silicon and uv. It downloads mlx-community/parakeet-tdt-0.6b-v3 to the
Hugging Face cache. Recognition runs locally. The original Pocket installers
remain separate for calls. Existing selections are preserved.

To run the offline audio checks after installing both CPU models, put
test_wavs/en.wav from the v3 model's Hugging Face page in its folder and run
`cargo test -p baude-voice parakeet_audio -- --ignored --nocapture`.
The dictation and call checks use the v3 English sample without a microphone.
