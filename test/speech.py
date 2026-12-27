"""Stands in for baude-speech (desktop/speech) in tests: hears what a test writes down for it, never sound.

Speaks its lines (views/voice/README.md). In the folder BAUDE_SPEECH_AT it reads `says`, a line of JSON each:
{say: words}, {decode: seconds its final words take}, {missing: why its models aren't there}, {fail: why}, {die: last words}, {quiet: true: nothing
final ever comes}; and writes `got`, a line for each thing asked of it, with how much sound had come by then.
In a call {spoken: seconds} is how long each thing it reads aloud sounds for: silence, 0.2 s unless it's said.
Words close as the real one's do: after 0.72 s with nothing said, or at once at a route or a stop. Captions run a word behind.
"""
import base64, json, os, pathlib, queue, sys, threading, time

AT = pathlib.Path(os.environ["BAUDE_SPEECH_AT"])
PAUSE = 0.72


def tell(**d):
    sys.stdout.write(json.dumps(d) + "\n")
    sys.stdout.flush()


def lines(came):
    """Everything asked, in order."""
    raw = sys.stdin.buffer
    while True:
        head = raw.read(5)
        if len(head) < 5:
            return came.put(None)
        body = raw.read(int.from_bytes(head[1:], "little"))
        came.put(json.loads(body) if head[:1] == b"J" else len(body))


def main():
    came = queue.Queue()
    threading.Thread(target=lines, args=(came,), daemon=True).start()
    says, got = AT / "says", open(AT / "got", "a", buffering=1)
    says.touch()
    # (what the last one had read isn't said twice)
    seen = AT / "seen"
    at = int(seen.read_text()) if seen.exists() else 0
    to, sound, words, since, decode, missing, quiet, spoken = 0, 0, "", 0.0, 0.05, "", False, 0.2
    going = False   # (a phrase goes on past a send: it ends as one, with nothing more said in it too)

    def close():
        nonlocal words, going
        if words or going:
            going = False
            time.sleep(decode)
            if not quiet:
                tell(to=to, what="said", text=words)
            words = ""

    while True:
        try:
            x = came.get(timeout=0.01)
        except queue.Empty:
            x = 0
        if x is None:
            return
        with open(says) as f:
            f.seek(at)
            for line in iter(f.readline, ""):
                if not line.endswith("\n"):
                    break
                d = json.loads(line)
                if "say" in d and not to:
                    break   # (said as it was starting: heard once it listens)
                at = f.tell()
                seen.write_text(str(at))
                spoken = d.get("spoken", spoken)
                decode, missing, quiet = d.get("decode", decode), d.get("missing", missing), d.get("quiet", quiet)
                if "fail" in d:
                    tell(to=to, what="failed", text=d["fail"])
                    words = ""
                if "die" in d:
                    sys.stderr.write(d["die"] + "\n")
                    os._exit(1)
                if "say" in d and to:
                    if not words and not going:
                        tell(to=to, what="onset")
                    words, since = f"{words} {d['say']}".strip(), time.time()
                    if " " in words:
                        tell(to=to, what="partial", text=words.rsplit(" ", 1)[0])
        if isinstance(x, dict):
            got.write(json.dumps({**x, "sound": sound}) + "\n")
            if x["do"] == "check":
                tell(what="checked", text=missing)
            elif x["do"] == "say" and to:
                tell(what="sound", turn=x["turn"], rate=24000, pcm=base64.b64encode(bytes(int(24000 * spoken) * 2)).decode())
                tell(what="spoke", turn=x["turn"])
            elif x["do"] in ("dictate", "call"):
                to = x["to"]
                if missing:
                    tell(to=to, what="missing", text=missing, picked=missing != "Silero VAD")
                    to = 0
                else:
                    tell(to=to, what="open")
                    if x["do"] == "call":
                        tell(what="spoke", turn=0)
            elif x["do"] == "onward" and to:
                # (the words begun are the message's, the phrase goes on for the next)
                tell(to=to, what="cut")
                if words:
                    tell(to=x["to"], what="onset")
                    time.sleep(decode)
                    if not quiet:
                        tell(to=to, what="said", text=words)
                    words, going, since = "", True, time.time()
                tell(to=to, what="done")
                to = x["to"]
            elif x["do"] in ("route", "stop") and to:
                tell(to=to, what="cut")
                close()
                tell(to=to, what="done")
                to = x.get("to", 0)
        else:
            sound += x
        if (words or going) and time.time() - since >= PAUSE:
            close()


main()
