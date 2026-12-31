# Voice

What `rust/voice` and the Rust app's use of it do, in the order the owner meets it. Each part lands as it works.

## Who does what

| | |
|---|---|
| `client/dictation.blood` | What a held Space means, how heard words go into a box, when they're sent, the last words following a message out. No clock, sound or window of its own: told the time and what was heard, so its tests need neither. |
| `client/call.blood` | Talking with a chat: when a turn's sent, what of a reply is read aloud, being spoken over, which models were chosen. |
| `client/turns.blood` | Talking with Meta with no hands: when a spoken turn is over by how its words end (a silence only proposes it), what Meta's told with each spoken turn (answer short; "…" for a thought that isn't finished), and the sounds that say it's listening, sent, waiting or failed. Measured in `turns_tests.blood`. |
| `views/voice/` | The keys, the microphone button, the card, the picker; which box is dictated into. |
| `views/voice/boxes.blood` | Which boxes can be spoken into, and what each says of itself: a box is an `Into`, and offers its events to `typed`; the microphone, the held key's chip and the corner they're in. |
| `views/voice/again.blood` | The microphone back on after the app starts itself again, what of a dictation an automatic restart waits for, and what's said when a model isn't here. |
| `views/voice/over_picture.blood` | The microphone over an open picture, the card it opens, and the chats under its name. |
| `desktop/native/speech.m` | The microphone, the sound that's played, and the helper's process. |
| `desktop/native/card.m` | The card over other apps: shows what `views/voice/card.blood` says and tells what's pressed on it. |
| `views/voice/shot.blood`, `desktop/native/shot.m`, `mark.m` | The card's screenshot: the picture of the screen the card's on, without the card, laid over that screen to choose a part of and draw on (the card stays over it, and its send gives the picture as it is), then attached to the box and named `[Image 1]` among the words where it was taken. Texts written on it (T) are typed, pasted and spoken into while they have the keys, and follow its name in the box: `[Image 1, at A: …]` by a letter (L, or N for numbers) beside it, else `[Image 1, top left: …]`. macOS asks once whether Baude may. |
| `desktop/native/models.m` | Which models are here, and getting them: `--install-voice-models cpu`, `tinyasr`, `parakeet-v2` or `parakeet-v3`, in a terminal, as `rust/voice/models.sh`. `BAUDE_VOICE_LIST` names a test's own files. |
| `desktop/speech/` | The helper, `baude-speech`: finds speech (Silero), hears words (NeMo streaming, tinyasr, Parakeet, Whisper), reads aloud (Pocket). A program of its own, so a model of 600 MB, or a crash in one, isn't in the app. Links sherpa-onnx 2.0.4, as the Rust app does. |
| `client/codex_call.blood`, `views/voice/codex.blood` | A Codex call: what the host says of it, and what's sent there. `desktop/native/opus.m` packs and opens its sound with the Mac's own Opus. |
| The host | A Codex call: `voice_call`, `voice_speak`, `voice_event`. The app only sends and plays its sound. |

`BAUDE_VOICE_DIR` is where the models are (`~/.cache/baude-voice` without it), the same folder and names as the Rust app's: whoever has them there has them here. `BAUDE_SPEECH` names another helper; the tests' (`test/speech.py`) hears what a test writes down for it, and no test opens a microphone or makes a sound.

## Order

1. **Dictating into the message box.** Space held in it (190 ms Dictate), its chip, words as they're said, Enter or Space held sends and it goes on, Shift+Space sends by itself after a pause, Esc and the button stop it with the words kept. Following the chat in front. What's said when the models aren't there.
2. **The button and the picker.** The microphone where Send is while there's nothing to send; held, which models hear and speak, for this chat.
3. **Talking with an agent on this computer.** Call and Call →, replies read aloud, speaking over them, permissions asked aloud.
4. **Codex calls**, through the chat's host.
5. **Away from the box.** The floating card, the pill over another chat's box, the waves in the list, the microphone over a picture.
6. **Other boxes.** Inbox replies, Feedback, Meta.
7. **Getting the models.** The rows in Settings → Dependencies, and the download with its progress, only when asked for.
8. **Web and Android.** Rust's web app has no voice. Android's goes through a host's Codex, but for Meta: the phone's own recogniser hears and its own speech engine reads the replies (`Speech.java`, `call`), listening paused while it reads.



## The helper's lines

In: one byte, `J` or `A`, four of length (little end first), then JSON or 16-bit 16 kHz mono sound. Out: a line of JSON each.

| in | |
|---|---|
| `{do: "dictate", to, input}` | Hear for `to`, a number, with `input` (`streaming`, `tinyasr`, `parakeet-v3`, `parakeet-v2`, `whisper`, `parakeet-mlx`, `whisper-mlx`). |
| `{do: "route", to}` | What's said from here on is another's. The phrase being said ends here. |
| `{do: "onward", to}` | What it was heard for is sent: the words being said go whole with that, and what's said after them is `to`'s. The sound isn't cut. |
| `{do: "stop"}` | No more sound: finish what was said. |
| `{do: "call", to, input, voice}` | As `dictate`, and read aloud in `voice` what `say` gives. |
| `{do: "say", turn, text}` | Read this aloud, unless `turn` is past: one more each time the person speaks, or stops it. |
| `{do: "hush", turn}` | Quiet; it's this turn now. |
| `{do: "check", input, voice}` | Whether these models are on this computer. |
| `{do: "cue", what}` | A sound that says how a call with Meta is (`listen`, `sent`, `waiting`, `failed`): the shell plays its `sound` (a WAV, base64) and gives the helper only its name, which a test's writes down. |

| out | |
|---|---|
| `{to, what: "open"}` | Its models are there: the microphone is opened now, not before. |
| `{to, what: "onset"}` | Somebody's speaking. |
| `{to, what: "partial" \| "said", text}` | The phrase so far; the whole of it. |
| `{to, what: "cut"}` | No phrase begins for `to` any more. |
| `{to, what: "done"}` | All of `to`'s words are given. |
| `{what: "sound", turn, rate, pcm}` | A piece of what's read aloud. `{what: "spoke", turn}`: all of it's made. Neither reaches the app. |
| `{what: "checked", text}` | Which of the chosen models isn't on this computer, by its name in the picker, or why it can't be known; "" when all are. |
| `{to, what: "missing", text, picked}` | A model that isn't on this computer, by its name, and whether it's one that's picked (Silero VAD isn't). In place of `open`: nothing's been heard. |
| `{what: "loading", on}` | The model that has the last word is being read: a phrase's words are later than usual, and it's waited for. Captions come meanwhile. |
| `{to, what: "failed", text}` | Why it stopped, or why it can't begin: no `open` came, and the microphone was never on. |

The app gets the same lines as `speech` news, and three of the shell's own: `{what: "receiving", on}`, the microphone gives sound; `{what: "speaking", on}`, a reply's being heard; `{what: "gone", text}`, the helper ended.

`desktop/speech/build.sh` links the library the Rust app's build left on this computer and fetches nothing. `library.sha256` is the one looked through: its archives name no function that opens a connection or starts a program but `popen`, in Kaldi's file reader, for paths ending in `|`; ours never do.


For tinyasr, `TINYASR_SRC` names a local clone of [tinyasr](https://github.com/dkaraush/tinyasr) (by default `../tinyasr/src` beside this work copy). The build takes only the sources of the commit in `build.sh`, checks the archive against `tinyasr.sha256`, then builds offline. Without the clone or Cargo the helper reports the choice missing. Install in Dependencies gets the English-capable en-ru-uk model and its own Silero under `tinyasr/`: the shared Silero still marks Baude's pauses but isn't the version tinyasr can read. A live session per phrase, language `en`, gives captions and revises them at the end. Its own end-of-turn events never send.
