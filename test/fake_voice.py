"""Stands in for Codex's App Server where a voice is asked for: no model, no account, no network, no sound.

    fake_voice.py LOG app-server        what it's told goes to LOG, a line each

The call does what its words say: TALK (in what it's given to say) has the person speak and the voice answer, ASK has it ask for
something it may not do, BYE ends the call, OOPS fails it. An offer with NOPLAN in it is of an account with no ChatGPT plan, one
with NOTHREAD gets no thread, one with NOANSWER an answer without SDP. FAKE_VOICE=ECHO: the service says back what it hears, and once
there's a file LOG.ask that it's been asked something."""
import base64, json, os, re, socket, subprocess, sys, threading, time

LOG = sys.argv[1] if __name__ == "__main__" else ""
KEPT = LOG + ".voice"


def out(**m): print(json.dumps(m), flush=True)


def told(what, **params): out(method="thread/realtime/" + what, params={"threadId": "t1", **params})


class Line:
    """The way between a host and the service, which can lose packets: each goes through it by one socket a side."""

    def __init__(self, to, loses):
        self.to, self.loses, self.back, self.cut, self.n = to, loses, None, False, {}
        self.a, self.b = (socket.socket(socket.AF_INET, socket.SOCK_DGRAM) for _ in "ab")
        for x in (self.a, self.b): x.bind((to[0], 0))
        for way in (self.a, self.b): threading.Thread(target=self.carry, args=(way,), daemon=True).start()

    def carry(self, way):
        while True:
            m, who = way.recvfrom(4096)
            if way is self.a: self.back = who
            kind = "sound" if 128 <= m[0] < 192 and not 192 <= m[1] < 224 else "dtls" if 20 <= m[0] < 64 else "ice"
            n = self.n[way, kind] = self.n.get((way, kind), 0) + 1
            # (every fifth packet of sound, and the first of the handshake)
            if self.cut or self.loses and (kind == "sound" and n % 5 == 0 or kind == "dtls" and n == 1): continue
            if way is self.a: self.b.sendto(m, self.to)
            elif self.back: self.a.sendto(m, self.back)


class Service:
    """The service's end of a forwarded call: our own peer, answering (FAKE_PEER). FAKE_LINE: the host reaches it only by a `Line`, LOSES or not."""

    def __init__(self, offer):
        self.p = subprocess.Popen([os.environ["FAKE_PEER"], "voice-peer", "--answer"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
        self.asked, self.line, self.how = False, None, os.environ.get("FAKE_LINE", "")
        if self.how: offer = "\r\n".join(x for x in offer.splitlines() if not x.startswith("a=candidate")) + "\r\n"
        self.say("sdp", offer)
        threading.Thread(target=self.hears, daemon=True).start()

    def say(self, what, text): print(json.dumps({"what": what, "text": text}), file=self.p.stdin, flush=True)

    def hears(self):
        for line in self.p.stdout:
            m = json.loads(line)
            with open(LOG + ".service", "a") as f: f.write(line)
            if m["what"] == "opus" and os.environ.get("FAKE_VOICE") == "ECHO":
                self.say("opus", m["text"])
                if not self.asked and os.path.exists(LOG + ".ask"):
                    self.asked = True
                    told("transcript/done", role="user", text=ASKED)
            if m["what"] != "sdp": continue
            sdp = m["text"]
            if self.how:
                at = re.search(r"a=candidate:\S+ 1 udp \d+ (\S+) (\d+)", sdp)
                self.line = Line((at[1], int(at[2])), self.how == "LOSES")
                sdp = sdp.replace(f" {at[1]} {at[2]} ", f" {at[1]} {self.line.a.getsockname()[1]} ")
            told("sdp", sdp=sdp)

    def sings(self, n=50):
        """Its voice: made-up packets, one every 20 ms."""
        for i in range(n):
            self.say("opus", base64.b64encode(made_up(0x80, i)).decode())
            time.sleep(0.02)


def made_up(who, i):
    """A packet that says whose it is and which: no sound anybody could hear."""
    return bytes([0x78, who, i]) + bytes((i * 7 + k) % 256 for k in range(40 + i))


ASKED = "Please ask Codex to say how long the lamp runs"


# An answer whose address nobody's at.
DEAF = "\r\n".join(["v=0", "o=- 1 2 IN IP4 127.0.0.1", "s=-", "t=0 0", "a=group:BUNDLE 0", "m=audio 9 UDP/TLS/RTP/SAVPF 111", "c=IN IP4 0.0.0.0", "a=ice-ufrag:abcd",
    "a=ice-pwd:abcdefghijklmnopqrstuvwx", "a=fingerprint:sha-256 " + ":".join(["AB"] * 32), "a=setup:active", "a=mid:0", "a=sendrecv", "a=rtcp-mux", "a=rtpmap:111 opus/48000/2",
    "a=candidate:1 1 udp 2130706431 10.77.0.1 9 typ host", ""])


def main():
    end = None
    for line in sys.stdin:
        m = json.loads(line)
        with open(LOG, "a") as f:
            f.write(json.dumps({"pid": os.getpid(), "key": sorted(k for k in os.environ if k in ("OPENAI_API_KEY", "CODEX_API_KEY")), "args": sys.argv[2:], **m}, sort_keys=True) + "\n")
        id, p = m.get("id"), m.get("params") or {}
        what = m.get("method", "")
        mode = os.environ.get("FAKE_VOICE", "")
        if what == "initialize": out(id=id, result={"userAgent": "fake"})
        elif what == "account/read": out(id=id, result={"account": {"type": "apikey" if mode == "NOPLAN" else "chatgpt"}})
        elif what == "thread/start": out(id=id, result={"thread": {} if mode == "NOTHREAD" else {"id": "t1"}})
        elif what == "account/voiceSettings/write":
            with open(KEPT, "w") as f: f.write(p["voice"])
            out(id=id, result={})
        elif what == "account/voiceSettings/read":
            out(method="account/updated", params={})
            now = open(KEPT).read() if os.path.exists(KEPT) else "vale"
            out(id=id, result={"selected": now, "voices": [{"voice": "vale", "name": "Vale"}, "junk", {"voice": "nameless"}, {"voice": "cove", "name": "Cove"}]})
        elif what == "thread/realtime/start":
            out(id=id, result={})
            sdp = p["transport"]["sdp"]
            if mode == "DEAF": told("sdp", sdp=DEAF)
            elif os.environ.get("FAKE_PEER"): end = Service(sdp)
            elif "NOANSWER" in sdp: told("sdp")
            elif "REFUSED" in sdp: out(id=id, error={"code": -32000, "message": "realtime isn't for this account"})
            elif "SLOW" not in sdp: told("sdp", sdp="v=0\r\nanswer to " + sdp)
        elif what == "thread/realtime/appendSpeech":
            out(id=id, result={})
            text = p["text"]
            if "TALK" in text:
                for d in ("Is the ", "lamp lit?"): told("transcript/delta", role="user", delta=d)
                told("transcript/done", role="user", text=" Is the lamp lit? ")
                told("transcript/delta", role="assistant", delta="It ")
                told("transcript/done", role="assistant", text="It is — “lit”.")
                told("transcript/delta", role="user", delta="Good")
            if "ASK" in text:
                out(id="x7", method="tool/call", params={})
                out(method="tool/told", params={})
            if "SING" in text: threading.Thread(target=end.sings, daemon=True).start()
            if "UNPLUG" in text: end.line.cut = True
            if "KILL" in text: end.p.kill()
            if "BARGE" in text: end.say("event", json.dumps({"type": "input_audio_buffer.speech_started"}))
            if "HAND" in text:
                for _ in (1, 2): told("itemAdded", item={"type": "handoff_request", "handoff_id": "a", "input_transcript": "check the lamp"})
                told("transcript/done", role="user", text="Check the lamp.")
                told("transcript/done", role="user", text="Please ask Codex to check the wick")
                out(method="turn/started", params={"threadId": "t1", "turn": {"id": "u1"}})
            if "CUT" in text: told("closed", reason="transport_closed")
            if "OOPS" in text: told("error", message="the line dropped")
            if "BYE" in text: told("closed", reason="requested")
            if "JUNK" in text: print("not json", flush=True)
            if "DIES" in text: return


if __name__ == "__main__": main()
