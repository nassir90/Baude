"""Codex's voice, beside the Rust host: its voices, a phone's call (which brings its own WebRTC), who may speak on it, how it ends.
Codex is test/fake_voice.py: nothing goes to a real one, and there's no sound."""
import base64, json, os, pathlib, signal, subprocess, sys, time
from fake_voice import made_up

FAKE = pathlib.Path(__file__).resolve().parent.parent / "fake_voice.py"


def _voice(t, **env):
    """Both hosts begun again with the stand-in for their Codex."""
    for x in t.sides:
        p = x.root / "bin/codex-voice"
        p.write_text("#!/bin/sh\n" + "".join(f"export {k}='{v}'\n" for k, v in env.items()) + f"exec '{sys.executable}' -I -S '{FAKE}' '{x.root}/voice.log' \"$@\"\n")
        p.chmod(0o755)
        x.end()
        x.env.update(BAUDE_CODEX=str(p), OPENAI_API_KEY="made-up", CODEX_API_KEY="made-up")
        x.start()
    n = type(t)(t.sides, [s.first for s in t.sides])
    n.bad, n.more = t.bad, t.more
    return n


def _heard(t):
    """What each told its Codex for the voice, one App Server after the other (a host asks others for its models, when it likes)."""
    out = []
    for s in t.sides:
        log = s.root / "voice.log"
        lines = [json.loads(x) for x in log.read_text().splitlines()] if log.exists() else []
        mine = list(dict.fromkeys(m["pid"] for m in lines if ((m.get("params") or {}).get("clientInfo") or {}).get("name") == "baude_voice"))
        out.append([{k: v for k, v in m.items() if k != "pid"} for pid in mine for m in lines if m["pid"] == pid])
    return out


def _told_codex(t, but=()):
    """The same told to both, but that a call's over: Rust's ends its Codex as it says so, which hears it or not; ours lets it hear."""
    heard = _heard(t)
    t.eq("what Codex was told", *[[m for m in h if m.get("method") != "thread/realtime/stop"] for h in heard], but=but)
    return heard


def _call(t, sdp, s=1.5, **more):
    """A call begun: each host's id of it, and what was said of it by then."""
    for c in t.conns:
        c.send({"op": "voice_call", "sdp": sdp, **more})
    got = [[m for m in c.told(s) if m.get("op") == "voice_event"] for c in t.conns]
    t.eq(f"the call of {sdp}", *got)
    return [next((m["call"] for m in g if m.get("call")), "") for g in got], got


def _say(t, calls, s=0.8, **more):
    for c, call in zip(t.conns, calls):
        c.send({"op": "voice_speak", "call": call, **more})
    got = [[m for m in c.told(s) if m.get("op") in ("voice_event", "voice_spoken", "error")] for c in t.conns]
    t.eq(f"after {more}", *got)
    return got


def voices(t):
    "the account's voices, one picked, and one there isn't"
    t = _voice(t)
    first = t.ask("voice_settings")
    assert first.get("voices") == ["vale", "cove"] and first["names"] == ["Vale", "Cove"], first
    t.ask("voice_settings", voice="vale")
    assert t.ask("voice_settings", voice="cove")["selected"] == "cove"
    assert t.ask("voice_settings", voice="nobody")["op"] == "error"
    assert t.ask("voice_settings")["selected"] == "cove"
    _told_codex(t)


def a_phones_call(t):
    "a phone's offer answered, its words and the voice's told, replies said, what Codex may not do refused, and stopped"
    t = _voice(t)
    calls, got = _call(t, "OFFER")
    assert [m["kind"] for m in got[0]] == ["call", "status", "sdp", "status"], got[0]
    talk = _say(t, calls, text="TALK")
    assert [m["kind"] for m in talk[0] if "kind" in m] == ["speech_started", "partial", "partial", "said", "caption", "speech_started", "partial"], talk[0]
    _say(t, calls, text="ASK")
    _say(t, calls, text="  ")
    _say(t, calls, opus="AQID")
    _say(t, ["nobody's"] * 2, text="x")
    other = t.new()
    _say(other, calls, stop=True)
    assert _say(t, calls, stop=True)[0][-1]["kind"] == "closed"
    _say(t, calls, text="late")
    ours = _told_codex(t)[1]
    assert ours[-1].get("method") == "thread/realtime/stop" and ours[0]["key"] == [], ours


def how_calls_end(t):
    "by Codex, by its failing, by what isn't an answer"
    t = _voice(t)
    for word in ("OOPS", "BYE", "DIES"):
        calls, _ = _call(t, "OFFER", 1.2)
        assert _say(t, calls, text=word)[0][-1]["kind"] == "closed", word
    for sdp in ("NOANSWER", "REFUSED"):
        assert _call(t, sdp, 1.2)[1][0][-1]["kind"] == "closed", sdp


def calls_that_cant_begin(t):
    "an account with no plan, no thread, no Codex, and words waiting for a call that isn't up"
    for mode in ("NOPLAN", "NOTHREAD"):
        assert _call(_voice(t, FAKE_VOICE=mode), "OFFER")[1][0][-1]["kind"] == "closed", mode
    n = _voice(t)
    calls, _ = _call(n, "SLOW")
    _say(n, calls, text="kept")
    _say(n, calls, stop=True)
    _told_codex(t)


def left(t):
    "an app that goes takes its call with it"
    t = _voice(t)
    other = t.new()
    _call(other, "OFFER")
    for c in other.conns:
        c.f.close()
        c.s.close()
    time.sleep(1.5)
    for s in t.sides:
        ps = subprocess.run(["ps", "-eo", "args"], capture_output=True, text=True).stdout
        assert not [x for x in ps.splitlines() if x.endswith(f"{s.root}/voice.log app-server")], f"{s.name}: Codex still runs"
    t.eq("still up", *[c.ask({"op": "voice_settings"}) for c in t.conns])


def a_desktops_call(t):
    "a call whose WebRTC is the host's: connected to the service, its words, what it hands on, a new connection when it's cut off, and stopped"
    t = _voice(t, FAKE_PEER=t.sides[1].exe)
    calls, got = _call(t, "", 6, forward=True, history=["user", "Which lamp?", "assistant", "The brass one."])
    assert [m.get("text") for m in got[0]] == [None, "signing_in", "starting", "connecting", "connected"], got[0]
    for word in ("TALK", "HAND", "BARGE"):
        _say(t, calls, text=word)
    _say(t, calls, opus="")
    _say(t, calls, opus="!")
    assert _say(t, calls, 6, text="CUT")[0][-1].get("text") == "connected"
    assert _say(t, calls, stop=True)[0][-1]["kind"] == "closed"
    _told_codex(t, but=["[].params.transport.sdp"])


def desktops_calls_that_cant_begin(t):
    "an offer with it, a history that isn't one, and a service that's never reached"
    t = _voice(t, FAKE_VOICE="DEAF")
    assert _call(t, "OFFER", 1, forward=True)[1][0][-1]["text"] == "Forwarded calls cannot supply a WebRTC offer"
    for h in (["user"], ["system", "x"], ["user", "x" * 8001]):
        _call(t, "", 0.8, forward=True, history=h)
    assert _call(t, "", 24, forward=True)[1][0][-1]["kind"] == "closed"


def _up(t, **env):
    t = _voice(t, FAKE_PEER=t.sides[1].exe, **env)
    calls, got = _call(t, "", 8, forward=True)
    assert got[0][-1].get("text") == "connected", got[0]
    return t, calls


def _numbers(packets, who):
    """Which of `made_up`'s came, each whole."""
    out = []
    for x in packets:
        m = base64.b64decode(x)
        assert m == made_up(who, m[2]), f"a packet that isn't as it was sent: {m.hex()}"
        out.append(m[2])
    return out


def _talks(t, calls, n=50):
    """Both ends talk at once, for a second: what each host's app heard, and what the service heard of it."""
    logs = [s.root / "voice.log.service" for s in t.sides]
    before = [len(x.read_text().splitlines()) for x in logs]
    for c, call in zip(t.conns, calls):
        c.send({"op": "voice_speak", "call": call, "text": "SING"})
    for i in range(n):
        for c, call in zip(t.conns, calls):
            c.send({"op": "voice_speak", "call": call, "opus": base64.b64encode(made_up(0, i)).decode()})
        time.sleep(0.02)
    app = [_numbers([m["text"] for m in c.told(1.5) if m.get("kind") == "opus"], 0x80) for c in t.conns]
    service = [_numbers([m["text"] for m in map(json.loads, x.read_text().splitlines()[k:]) if m["what"] == "opus"], 0) for x, k in zip(logs, before)]
    return app, service


def _sound_everywhere(t, what, got, all):
    for s, heard in zip(t.sides, got):
        assert heard == all, f"{s.name}: {what}: {heard}"


def a_call_with_sound(t):
    "sound both ways at once, each packet whole, in order and once"
    t, calls = _up(t)
    for _ in (1, 2):
        app, service = _talks(t, calls)
        _sound_everywhere(t, "the app heard", app, list(range(50)))
        _sound_everywhere(t, "the service heard", service, list(range(50)))
    assert _say(t, calls, stop=True)[0][-1]["kind"] == "closed"


def a_line_that_loses(t):
    "every fifth packet lost both ways, and the handshake's first: the rest is heard, as it comes"
    t, calls = _up(t, FAKE_LINE="LOSES")
    app, service = _talks(t, calls)
    left = [i for i in range(50) if i % 5 != 4]
    _sound_everywhere(t, "the app heard", app, left)
    _sound_everywhere(t, "the service heard", service, left)


def a_line_thats_cut(t):
    "the line gone in the middle of a call"
    t, calls = _up(t, FAKE_LINE="HOLDS")
    app, _ = _talks(t, calls)
    _sound_everywhere(t, "the app heard", app, list(range(50)))
    got = _say(t, calls, 45, text="UNPLUG")
    assert got[0][-1]["kind"] == "closed", got[0]


def a_peer_that_dies(t):
    "the service's end killed in the middle of a call"
    t, calls = _up(t)
    got = _say(t, calls, 45, text="KILL")
    assert got[0][-1]["kind"] == "closed", got[0]


def our_peer_dies(t):
    "our host's own WebRTC process killed in the middle of a call: the call's over, and the host isn't"
    t, calls = _up(t)
    ours = t.sides[1]
    ps = subprocess.run(["ps", "-eo", "pid,args"], capture_output=True, text=True).stdout.splitlines()
    pids = [int(x.split()[0]) for x in ps if x.split()[1:] == [str(ours.exe), "voice-peer"]]
    assert len(pids) == 1, ps
    os.kill(pids[0], signal.SIGKILL)
    got = [m for m in t.conns[1].told(2) if m.get("op") == "voice_event"]
    assert got[-1]["kind"] == "closed" and got[-1]["text"] == "WebRTC audio disconnected. Restart voice.", got
    assert t.conns[1].ask({"op": "voice_settings"}).get("voices"), "it answers no more"
