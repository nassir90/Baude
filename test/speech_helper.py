"""The helper that hears speech (desktop/speech/speech.m), with a stand-in for its library: no model, no microphone, no sound. On a Mac: it's built here
with clang, into .tmp. Whole seconds of made-up speech go through it in a moment.

    python3 -I test/speech_helper.py            # all of it, or the names of some
"""
import json, os, pathlib, shutil, struct, subprocess, sys, threading, time

TOP = pathlib.Path(__file__).resolve().parent.parent
AT = TOP / ".tmp" / "speech_helper"
RATE = 16000
STREAMING, WHISPER = "sherpa-onnx-nemo-streaming-fast-conformer-transducer-en-480ms-int8", "sherpa-onnx-whisper-base.en"
V2, V3, POCKET = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8", "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8", "sherpa-onnx-pocket-tts-int8-2026-01-26"
TRANSDUCER = ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"]
FILES = {STREAMING: TRANSDUCER, V2: TRANSDUCER, V3: TRANSDUCER, "": ["silero_vad.onnx", "alba.wav"],
         WHISPER: ["base.en-encoder.int8.onnx", "base.en-decoder.int8.onnx", "base.en-tokens.txt"],
         POCKET: ["lm_flow.int8.onnx", "lm_main.int8.onnx", "encoder.onnx", "decoder.int8.onnx", "text_conditioner.onnx", "vocab.json", "token_scores.json"]}


def build():
    AT.mkdir(parents=True, exist_ok=True)
    subprocess.run(["clang", "-O1", "-Wall", "-Wextra", "-Werror", "-fobjc-arc", "-mmacosx-version-min=14.0", str(TOP / "desktop/speech/speech.m"),
                    "-x", "c", str(TOP / "test/hosts/fake_sherpa.c"), "-framework", "Foundation", "-o", str(AT / "helper")], check=True)
    shutil.rmtree(AT / "models", ignore_errors=True)
    for model, names in FILES.items():
        (AT / "models" / model).mkdir(parents=True, exist_ok=True)
        for n in names:
            (AT / "models" / model / n).write_text("made up")


class Helper:
    def __init__(self, without=(), **env):
        self.models = AT / "models"
        if without:
            self.models = AT / "fewer"
            shutil.rmtree(self.models, ignore_errors=True)
            shutil.copytree(AT / "models", self.models)
            for x in without:
                (self.models / x).unlink()
        self.p = subprocess.Popen([str(AT / "helper")], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  env={"HOME": str(AT), "BAUDE_VOICE_DIR": str(self.models), **env})
        self.said = []
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.p.stdout:
            self.said.append((time.time(), json.loads(line)))

    def give(self, kind, body):
        self.p.stdin.write(kind + struct.pack("<I", len(body)) + body)
        self.p.stdin.flush()

    def ask(self, **d):
        self.give(b"J", json.dumps(d).encode())

    def sound(self, samples):
        for i in range(0, len(samples), 320):
            part = samples[i:i + 320]
            self.give(b"A", struct.pack(f"<{len(part)}h", *(round(x * 32768) for x in part)))

    def wait(self, what, to, s=15):
        end = time.time() + s
        while time.time() < end:
            for t, d in list(self.said):
                if d["what"] == what and d.get("to") == to:
                    return t
            time.sleep(0.005)
        raise AssertionError(f"no {what} for {to}: {[d for _, d in self.said][-8:]}")

    def words(self, to):
        return " ".join(d["text"] for _, d in self.said if d["what"] == "said" and d["to"] == to).split()

    def end(self):
        self.p.stdin.close()
        return self.p.wait(5)


def speech(n, gap=0.1, before=0.3, after=1.2, pause=None):
    """n words, and when each begins. `pause`: (after how many of them, how long)."""
    out, starts = [0.0] * int(before * RATE), []
    for i in range(n):
        starts.append(len(out) / RATE)
        out += [0.10 + i / 100] * int(0.2 * RATE) + [0.0] * int(gap * RATE)
        if pause and i + 1 == pause[0]:
            out += [0.0] * int(pause[1] * RATE)
    return out + [0.0] * int(after * RATE), starts


def bare(words):
    return [w.lower().strip(".") for w in words]


def pressed(input, at, without=(), pause=None):
    """Sends pressed at those moments of ten words said on end; what each message has."""
    sound, starts = speech(10, pause=pause)
    h = Helper(without)
    h.ask(do="dictate", to=1, input=input)
    h.wait("open", 1)
    was = 0
    for i, t in enumerate(at):
        h.sound(sound[was:int(t * RATE)])
        was = int(t * RATE)
        h.ask(do="onward", to=i + 2)
    h.sound(sound[was:])
    h.ask(do="stop")
    for to in range(1, len(at) + 2):
        h.wait("done", to)
    got = [h.words(to) for to in range(1, len(at) + 2)]
    assert h.end() == 0
    return got, starts


def anywhere(input, without=(), exact=True):
    for k in range(4, 34):
        at = k / 10 + 0.013
        for more in ([], [at + 0.15]):
            got, starts = pressed(input, [at, *more], without)
            assert bare(sum(got, [])) == [f"w{i}" for i in range(10)], f"{input}, sent at {at}: {got}"
            if exact:
                ends = [at, *more, 99]
                want = [[f"w{i}" for i, t in enumerate(starts) if (0 if j == 0 else ends[j - 1]) < t <= e] for j, e in enumerate(ends)]
                assert [bare(g) for g in got] == want, f"{input}, sent at {at}: {got}, not {want}"


def sent_anywhere_streaming():
    "A send at any moment of running speech: words begun before it are whole in its message, the rest in the next, each once"
    anywhere("streaming")


def sent_anywhere_parakeet():
    "The same where another model writes the words, with the streaming one's captions to tell them apart"
    anywhere("parakeet-v3")
    anywhere("whisper")


def sent_without_captions():
    "The same with no streaming model here: the recording's parted where it's quietest, never in a word"
    anywhere("whisper", [f"{STREAMING}/tokens.txt"], exact=False)


def sent_in_a_pause():
    "Sent in a pause, both messages are written by the model picked, full stops and all; nothing's made up of the silence"
    got, starts = pressed("whisper", [1.75], pause=(5, 0.5))
    assert got == [["W0", "W1", "W2", "W3", "W4."], ["W5", "W6", "W7", "W8", "W9."]], got
    sound, _ = speech(3, after=0.4)
    h = Helper()
    h.ask(do="dictate", to=1, input="whisper")
    h.wait("open", 1)
    h.sound(sound)
    h.ask(do="onward", to=2)
    h.sound([0.0] * RATE)
    h.wait("done", 1)
    h.ask(do="stop")
    h.wait("done", 2)
    assert (h.words(1), h.words(2)) == (["W0", "W1", "W2."], []), h.said
    h.end()


def captions_while_it_reads():
    "The words are shown as they're said while the picked model's still being read, and its own take their place once it is"
    sound, _ = speech(6)
    h = Helper(FAKE_READS="1.5")
    h.ask(do="dictate", to=1, input="parakeet-v3")
    h.wait("open", 1)
    h.sound(sound)
    first, last = h.wait("partial", 1), h.wait("said", 1)
    assert last - first > 1, f"the first words came {last - first:.1f} s before the last"
    assert h.words(1) == ["W0", "W1", "W2", "W3", "W4", "W5."], h.said
    loads = [d["on"] for _, d in h.said if d["what"] == "loading"]
    assert loads == [True, False], loads
    h.end()


def unread_said_at_once():
    "A model that's here and can't be read is said as dictation starts, not as the first phrase ends"
    for input, why in (("parakeet-v3", "Could not load Parakeet TDT"), ("whisper", "Could not load Whisper")):
        h = Helper(FAKE_UNREAD="1")
        h.ask(do="dictate", to=1, input=input)
        h.wait("failed", 1)
        assert [d["text"] for _, d in h.said if d["what"] == "failed"] == [why], h.said
        h.end()


def missing_named():
    "Each model, with each of its files away in turn: it's named, before anything's opened; with all there it opens"
    names = {"streaming": (STREAMING, "CPU / NeMo Streaming"), "whisper": (WHISPER, "CPU / Whisper Base"), "parakeet-v2": (V2, "CPU / Parakeet TDT v2"), "parakeet-v3": (V3, "CPU / Parakeet TDT v3")}
    for input, (model, name) in names.items():
        for f in [f"{model}/{n}" for n in FILES[model]] + ["silero_vad.onnx"]:
            h = Helper([f])
            h.ask(do="dictate", to=1, input=input)
            h.wait("missing", 1)
            vad = f == "silero_vad.onnx"
            assert [d for _, d in h.said] == [{"to": 1, "what": "missing", "text": "Silero VAD" if vad else name, "picked": not vad}], h.said
            h.end()
        h = Helper()
        h.ask(do="dictate", to=1, input=input)
        h.wait("open", 1)
        h.end()
    h = Helper([f"{POCKET}/vocab.json"])
    h.ask(do="call", to=1, input="streaming", voice="alba")
    h.wait("missing", 1)
    assert h.said[0][1]["text"] == "CPU / Pocket TTS", h.said
    h.end()


def another_chat():
    "What's said as another chat's gone to stays with the one before, up to there; nothing of it crosses over"
    sound, _ = speech(8)
    h = Helper()
    h.ask(do="dictate", to=1, input="streaming")
    h.wait("open", 1)
    h.sound(sound[:int(1.5 * RATE)])
    h.ask(do="route", to=2)
    h.sound(sound[int(1.5 * RATE):])
    h.ask(do="stop")
    h.wait("done", 2)
    assert (h.words(1), h.words(2)) == (["w0", "w1", "w2", "w3"], ["w4", "w5", "w6", "w7"]), (h.words(1), h.words(2))
    h.end()


def ends_at_once():
    "The app gone while it reads a model, or in the middle of a sentence: it ends, without a crash"
    for wait in (0, 0.2):
        h = Helper(FAKE_READS="20")
        h.ask(do="dictate", to=1, input="parakeet-v3")
        h.wait("open", 1)
        h.sound(speech(4)[0][:RATE])
        time.sleep(wait)
        t = time.time()
        code = h.end()
        assert code == 0 and time.time() - t < 1, code


def installs():
    "Parakeet's four files come each on its own, checked by its own sum; an older archive goes; one that isn't what it should be is refused and thrown away"
    import hashlib
    home, there = AT / "installed", AT / "server"
    for d in (home, there): shutil.rmtree(d, ignore_errors=True); d.mkdir()
    rows = []
    for n in TRANSDUCER:
        (there / n).write_text(f"made up {n}")
        rows.append({"name": f"{V3}/{n}", "hash": hashlib.sha256((there / n).read_bytes()).hexdigest(), "url": (there / n).as_uri()})
    app = pathlib.Path(os.environ.get("BAUDE_DESKTOP") or TOP / "desktop/baude")
    def run():
        (AT / "list.json").write_text(json.dumps({"parakeet-v3": rows}))
        return subprocess.run([str(app), "--install-voice-models", "parakeet-v3"], capture_output=True, text=True, timeout=30, env={"HOME": str(AT), "BAUDE_VOICE_DIR": str(home), "BAUDE_VOICE_LIST": str(AT / "list.json")})
    good = rows[2]["hash"]
    rows[2]["hash"] = "0" * 64
    r = run()
    assert r.returncode != 0 and not (home / V3 / TRANSDUCER[2]).exists(), (r.returncode, r.stdout, r.stderr)
    rows[2]["hash"] = good
    for old in (f"{V3}.tar.bz2", f"{V3}.tar.bz2.part"): (home / old).write_text("old")
    r = run()
    left = sorted(str(f.relative_to(home)) for f in home.rglob("*") if f.is_file())
    assert r.returncode == 0 and left == sorted(f"{V3}/{n}" for n in TRANSDUCER), (r.returncode, left, r.stdout[-300:], r.stderr[-300:])


ALL = [sent_anywhere_streaming, sent_anywhere_parakeet, sent_without_captions, sent_in_a_pause, captions_while_it_reads, unread_said_at_once, missing_named, another_chat, ends_at_once, installs]

if __name__ == "__main__":
    build()
    bad = 0
    for f in ALL:
        if len(sys.argv) > 1 and f.__name__ not in sys.argv[1:]:
            continue
        try:
            f()
            print(f"ok      {f.__name__}: {f.__doc__}")
        except AssertionError as e:
            bad += 1
            print(f"FAILED  {f.__name__}: {str(e)[:600]}")
    sys.exit(bad > 0)
