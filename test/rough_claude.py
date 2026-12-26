"""The fake Claude, and what an agent does on a bad day. Its cues beside fake_claude.py's:

  RUBBISH 20     lines that aren't JSON, JSON that isn't a message, bytes that aren't text, then its answer
  HALF           half a line of JSON, and dead                        HALVES 5   its answer's lines written in pieces, 5 ms apart
  ENDLESS 8      a line of 8 MB that never ends, and dead             HANG       says nothing more and heeds nothing, not SIGTERM either
  SHUTS          closes what it says and stays                        TWICE      says its turn's over twice
  LEAVES         ends well in the middle of its turn, saying nothing  NOISE 5    5 MB on stderr
  CHILD 600      leaves a child of its own that heeds no SIGTERM      BIG 4      a tool's answer of 4 MB
"""
import json, os, signal, subprocess, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fake_claude
from fake_claude import ARGS, Fake


class Rough(Fake):
    def raw(self, b):
        with self.lock:
            sys.stdout.flush()
            while b:
                b = b[os.write(1, b):]

    def do_rubbish(self, n=20):
        kinds = [b"Segmentation fault\n", b"{}\n", b"[]\n", b"null\n", b"7\n", b"\n", b"{\"type\":7}\n", b"{\"type\":\"assistant\"}\n", b"{\"type\":\"assistant\",\"message\":[]}\n",
                 b"{\"type\":\"user\",\"message\":{\"content\":{}}}\n", b"\xff\xfe\x00\x01\n", b"{\"type\":\"result\"\n", b"{\"type\":\"stream_event\",\"event\":null}\n",
                 b"{\"type\":\"control_response\"}\n", b"{\"type\":\"control_request\",\"request_id\":null,\"request\":{\"subtype\":\"nothing\"}}\n", b"{\"type\":\"system\",\"subtype\":[]}\n",
                 b"[" * 3000 + b"\n", b"{\"type\":\"rate_limit_event\",\"rate_limit_info\":\"x\"}\n"]
        for i in range(n):
            self.raw(kinds[i % len(kinds)])
        self.say("After the rubbish, an answer.")

    def do_half(self):
        self.raw(b'{"type":"assistant","message":{"id":"msg_half","role":"assistant","content":[{"type":"text","text":"Half a')
        os._exit(1)

    def do_halves(self, n=5):
        plain = self.out

        def out(obj):
            b = (json.dumps(obj, separators=(",", ":"), ensure_ascii=False) + "\n").encode()
            for i in range(0, len(b), 97):
                self.raw(b[i:i + 97])
                time.sleep(0.005)
        self.out = out
        try:
            self.say("In pieces: " + "漢字 é 🏮 " * n, 0)
        finally:
            self.out = plain

    def do_endless(self, mb=8):
        self.raw(b'{"type":"assistant","message":"' + b"x" * (mb << 20))
        os._exit(1)

    def do_hang(self):
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        while True:
            time.sleep(60)

    def do_shuts(self):
        self.say("I say no more.")
        sys.stdout.flush()
        os.close(1)
        while True:
            self.take(60)

    def do_twice(self):
        self.say("Over, and over.")
        self.ended("done")

    def do_leaves(self):
        os._exit(0)

    def do_noise(self, mb=5):
        for _ in range(mb * 16):
            os.write(2, (b"warning: " + b"n" * 118 + b"\n") * 512)
        self.say("That was noisy.")

    def do_child(self, s=600):
        subprocess.Popen([sys.executable, "-I", "-S", "-c", f"import signal, time; signal.signal(15, signal.SIG_IGN); time.sleep({s})"], stdin=subprocess.DEVNULL)
        self.say("One's left at work.")

    def do_big(self, mb=4):
        t = self.call("Bash", {"command": "cat big"})
        self.back(t, "0123456789abcde\n" * (mb << 16))
        self.say("That was big.")


if __name__ == "__main__":
    if ("--input-format" in ARGS or "-p" in ARGS or "--print" in ARGS) and fake_claude.arg("--agent") != "signal-reader":
        try:
            Rough().run()
        except (BrokenPipeError, OSError):
            os._exit(0)
    else:
        os.execv(sys.executable, [sys.executable, "-I", "-S", os.path.join(os.path.dirname(os.path.abspath(__file__)), "fake_claude.py"), *ARGS])
