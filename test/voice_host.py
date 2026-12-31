"""A host signed in to Codex, for the checks of a call through one (checks/voice.py): the rig's own, but for the voice."""
import json
from mac import Between


class Provider(Between):
    """The rig's host, but for Codex's voice, which this stands in for: it keeps what it was asked, and `tell` is what the voice does."""

    def __init__(self, to):
        self.req, self.had, self.heard, self.on_codex = None, [], 0, ""
        super().__init__(to)

    def pass_on(self, a, b, lock):
        # (the app has more than one line here: what's said back goes down the one that asked)
        mine = next((x for x in self.all if x[0] is a), None)
        a = Sieve(a, (lambda line: self.takes_on(mine, line)) if lock is None else self.gives)
        super().pass_on(a, b, lock)

    def takes_on(self, mine, line):
        if b'"voice_' in line and mine:
            self.now = mine
        return self.takes(line)

    def takes(self, line):
        """What the app says, but what the stand-in answers itself."""
        d = json.loads(line) if b'"voice_' in line or b"realtime_message" in line else {}
        op = d.get("op")
        if op == "voice_call":
            self.req = d["req"]
            self.had.append(d)
            self.tell("call", call="c1")
            self.tell("status", "signing_in")
        elif op == "voice_speak":
            if "opus" in d:
                self.heard += 1
            else:
                self.had.append(d)
        elif op == "voice_settings":
            self.had.append(d)
            self.say(json.dumps({"op": "voice_choices", "req": d["req"], "selected": d.get("voice") or "vale", "voices": ["vale", "cove"], "names": ["Vale", "Cove"]}).encode())
        elif op == "input":
            self.had.append(d["msg"])
            self.say(json.dumps({"op": "accepted", "req": d["req"]}).encode())
        else:
            return line
        return None

    def gives(self, line):
        """What the host says, that one chat of its being on a Codex model."""
        if not self.on_codex or self.on_codex.encode() not in line or b'"model"' not in line:
            return line
        def put(x):
            for y in x if isinstance(x, list) else x.values():
                if isinstance(y, (dict, list)):
                    put(y)
            if isinstance(x, dict) and x.get("id") == self.on_codex and "model" in x:
                x["model"] = "codex/gpt-5.4"
        d = json.loads(line)
        put(d)
        return json.dumps(d).encode() + b"\n"

    def tell(self, kind, text="", **more):
        self.say(json.dumps({"op": "voice_event", "req": self.req, "kind": kind, "text": text, **more}).encode())


class Through(Provider):
    """The rig's host as it is, its voice too: only that one chat is on a Codex model."""

    def takes(self, line): return line


class Sieve:
    """A side's lines, as the stand-in lets them by."""

    def __init__(self, s, by):
        self.s, self.by = s, by

    def makefile(self, how):
        return (y for y in (self.by(x) for x in self.s.makefile(how)) if y)

    def shutdown(self, how):
        self.s.shutdown(how)


