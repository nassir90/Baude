"""API 35 disposable emulator only. Run each mode separately from the project root.
    VOICE_RIG=1 LANDING=1 LTO=off sh android/build.sh
    sh test/phone_speech/build.sh
    python3 -I test/phone_speech/check.py dictation
    python3 -I test/phone_speech/check.py call
    python3 -I test/phone_speech/check.py death
    python3 -I test/phone_speech/check.py interrupt
    python3 -I test/phone_speech/check.py recents
    python3 -I test/phone_speech/check.py permission
    python3 -I test/phone_speech/check.py assist       the power button held, with Baude the digital assistant: its card over other apps
    python3 -I test/phone_speech/check.py over         a dictation goes on over the chat list, and in a card over other apps
    python3 -I test/phone_speech/check.py meta
    python3 -I test/phone_speech/check.py lone         another app's dictation with Baude's recogniser the phone's, and with nothing to pass it to
"""
import contextlib, fcntl, html, json, os, pathlib, re, shlex, subprocess, sys, threading, time

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "test"))
import phone
from mac import Between
from voice_host import Provider, Sieve


class Speaking(Provider):
    """Reply on the SSH connection that asked. The rig connects to several hosts."""
    def __init__(self, path):
        self.voice, self.lock = None, threading.Lock()
        super().__init__(path)

    def pass_on(self, a, b, lock):
        def takes(line):
            if b'"voice_call"' in line:
                self.voice = a
            return self.takes(line)
        Between.pass_on(self, Sieve(a, takes if lock is None else self.gives), b, None if lock is None else self.lock)

    def say(self, line):
        with self.lock:
            self.voice.sendall(line + b"\n")


def plus(f):
    """A chat's + has a menu; Meta's opens the files."""
    return f.find("Attach: Gallery, Photo, Video or File") or f.find("Attach files")


def microphone(p):
    at = p.until(plus, "message box").rect
    p.press((at.cx + at.w + 4, at.cy))


def active(p):
    return "isForeground=true foregroundId=4 types=0x00000080" in p.sh("dumpsys activity services baude.blood/.VoiceService")


def note(p):
    return p.sh("dumpsys notification --noredact | grep 'NotificationRecord.*pkg=baude.blood .*id=4 .*channel=voice'")


def stopped(p):
    phone._till(lambda: not active(p) and not note(p), "service or notification left behind", 6)


def dark(p, mode):
    p.key("home")
    p.sh("dumpsys battery unplug; cmd power set-mode 1; input keyevent KEYCODE_SLEEP")
    time.sleep(120)
    state = p.sh("dumpsys power")
    assert "mWakefulness=Asleep" in state and "mSettingBatterySaverEnabled=true" in state
    assert active(p) and note(p), mode


def stop(p, mode, title, action):
    p.sh("input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard; sleep 1; cmd statusbar expand-notifications")
    p.see(title)
    if action.lower() not in p.now.all.lower():
        row = p.now.find(title).rect
        p.press((p.wide - 38, row.cy + 4))
    p.shot(f"voice-{mode}-notification.png")
    p.press(p.until(lambda f: next((c for c in f.controls if c.name.lower() == action.lower()), None), action))
    stopped(p)
    p.sh(f"cmd statusbar collapse; am start -W -n {p.app}/.MainActivity")


def run(rig, serial, mode):
    p = phone.Phone(rig, serial, sign_in=False)
    p.sh("wm size 1080x2400; wm density 420")
    p = phone.Phone(rig, serial, sign_in=False)
    for apk, pkg in ((ROOT / "android/baude.apk", p.app), (ROOT / ".tmp/recognizer/words.apk", "test.speech")):
        result = p.adb("install", "--no-incremental", "-r", str(apk))
        # (signed with another key than the one there: this emulator's own, so it's put there afresh)
        if b"Success" not in result:
            p.adb("uninstall", pkg)
            result = p.adb("install", "--no-incremental", str(apk))
        assert b"Success" in result, result
    p.sh(f"am force-stop {p.app}; pm clear {p.app}; cmd uimode night " + ("no" if mode in ("permission", "recents") else "yes"))
    p.sh("pm grant test.speech android.permission.RECORD_AUDIO")
    if mode == "assist":
        return assist(p)
    if mode == "lone":
        return lone(p)
    if mode in ("call", "interrupt", "recents"):
        p.sh(f"pm grant {p.app} android.permission.RECORD_AUDIO; pm grant {p.app} android.permission.POST_NOTIFICATIONS; am start -W -n {p.app}/.MainActivity")
        with contextlib.closing(Speaking(rig.d["sockets"]["workshop"])) as by:
            by.on_codex = rig.ids["scratch"]
            with phone._sshd(p, relay_to=by.dir + "/host.sock") as (port, keys, fingerprint, server):
                phone._by_ssh(p, port, keys, fingerprint, fresh=True)
                p.see("Juniper", 50)
                p.go("Repaint the hands")
                microphone(p)
                phone._till(lambda: by.req, "no call")
                by.tell("connected", "connected")
                by.tell("partial", "Cedar boat")
                phone._till(lambda: by.heard >= 50, "no packets at the fake voice host")
                assert active(p) and note(p)
                if mode == "recents":
                    # The emulator's own simulated mobile network. Capture is silenced by Android.
                    number = "5550102"
                    assert b"OK" in p.adb("emu", "gsm", "call", number)
                    try:
                        time.sleep(2)
                        assert b"OK" in p.adb("emu", "gsm", "accept", number)
                        time.sleep(3)
                        assert active(p) and note(p)
                    finally:
                        p.adb("emu", "gsm", "cancel", number)
                    time.sleep(2)
                    assert active(p) and note(p)
                    p.sh(f"am start -W -n {p.app}/.MainActivity; sleep 1; input keyevent APP_SWITCH; sleep 1")
                    p.shot("voice-recents.png")
                    p.sh("input swipe 520 1560 520 180 230")
                    stopped(p)
                    return
                if mode == "interrupt":
                    p.key("home")
                    p.sh("cmd statusbar expand-notifications")
                    p.press("Voice on Repaint")
                    p.see("Repaint the hands")
                    assert active(p)
                    p.key("home")
                    server.stop()
                    stopped(p)
                    server.start()
                    phone._till(server.on, "no reconnection", 35)
                    time.sleep(3)
                    stopped(p)
                    return
                before = by.heard
                dark(p, mode)
                assert by.heard - before >= 5000, by.heard - before
                stop(p, mode, "Voice on Repaint", "End voice")
                phone._till(lambda: any(m.get("stop") for m in by.had), "host wasn't told to stop")
                end = by.heard
                time.sleep(1)
                assert by.heard == end
        return

    p.sh(f"pm grant {p.app} android.permission.RECORD_AUDIO; pm grant {p.app} android.permission.POST_NOTIFICATIONS; am start -W -n {p.app}/.MainActivity")
    with phone._sshd(p) as (port, keys, fingerprint, _):
        phone._by_ssh(p, port, keys, fingerprint, fresh=True)
        p.see("Juniper", 50)
        if mode == "meta": talks_with_meta(p)
        elif mode == "over": goes_over(p)
        else: dictate(p, mode)


def talked(p):
    """What Speech.java has said of a call with Meta, in order (no words of what's said)."""
    return [l.split("BaudeTalk: ", 1)[1].strip() for l in p.adb("logcat", "-d", "-s", "BaudeTalk:I").decode(errors="replace").splitlines() if "BaudeTalk: " in l]


def talks_with_meta(p):
    """10-73: Meta's microphone on the phone talks: each canned phrase goes to Meta by itself, its answer is only shown, not read in the phone's own
    voice where it has one, and it listens again; a chat's box still only dictates."""
    p.adb("logcat", "-c")
    p.press(p.until(lambda f: f.find("=Meta"), "Meta on Home"))
    p.until(lambda f: f.find("=Rotate"), "Meta's page")
    microphone(p)
    phone._till(lambda: "call" in talked(p), "no call with Meta: " + repr(talked(p)), 10)
    phone._till(lambda: "cue listen" in talked(p), "no sound that it listens: " + repr(talked(p)), 10)
    # (Lantern 1 is heard 1.2 s in: it goes by itself, never into the box)
    p.until(lambda f: f.find("Lantern 1", kind="text") and not phone._in_box(f, "Lantern"), "Lantern 1 sent to Meta by itself", 20)
    phone._till(lambda: "cue sent" in talked(p), "no sound that it went: " + repr(talked(p)), 5)
    p.until(lambda f: "short answer" in f.all, "Meta's answer", 40)
    p.shot("voice-meta-phone.png")
    # (its answer is only shown, unless Settings has it speak)
    assert not any(x.startswith("speaks") for x in talked(p)), "the answer was read aloud: " + repr(talked(p))
    # (listening again: the next phrase goes too, as a turn of its own)
    p.until(lambda f: f.find("Lantern 2", kind="text") and not phone._in_box(f, "Lantern"), "Lantern 2 sent to Meta by itself", 40)
    assert active(p) and note(p)
    print("told:", talked(p)[:14])
    p.shot("voice-meta-phone-again.png")
    # (a chat's box only dictates, and sends nothing by itself)
    microphone_off = p.until(plus, "Meta's box").rect
    p.press((microphone_off.cx + microphone_off.w + 4, microphone_off.cy))
    stopped(p)
    p.key("back")
    p.go("Water the seedlings")
    microphone(p)
    p.until(lambda f: phone._in_box(f, "Lantern"), "dictation into the chat's box")
    time.sleep(8)
    assert phone._in_box(p.now, "Lantern"), "the chat's dictation was sent by itself"


def dictate(p, mode):
    p.go("Water the seedlings")
    microphone(p)
    p.until(lambda f: phone._in_box(f, "Lantern 1"), "foreground dictation")
    assert active(p) and note(p)
    if mode == "permission":
        p.shot("voice-permission.png")
        p.key("home")
        p.sh(f"pm revoke {p.app} android.permission.RECORD_AUDIO")
        stopped(p)
        p.again()
        p.see("Juniper", 30)
        p.go("Ask about the frost")
        microphone(p)
        p.press(p.until(lambda f: next((c for c in f.controls if c.name.replace("’", "'").startswith("Don't allow")), None), "deny microphone"))
        stopped(p)
        return
    if mode == "death":
        p.key("home")
        p.quit()
        stopped(p)
        assert not p.sh(f"pidof {p.app}").strip()
        phone._till(lambda: "test.speech/.Words" not in p.sh("dumpsys activity services test.speech"), "recognizer still running", 10)
        return
    dark(p, mode)
    stop(p, mode, "Water the seedlings", "Stop dictating")
    p.until(lambda f: f.find("Water the seedlings") and phone._in_box(f, "Lantern 22"), "background words in the same box")
    p.shot("voice-draft.png")


def floating(p):
    """The card over another app: where it is on the screen, or None."""
    m = re.search(r"Window #\d+ Window\{[^}]*Baude voice card\}.*?\n(?=  Window #|\Z)", p.sh("dumpsys window windows"), re.S)
    f = m and re.search(r"\bframe=\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\]", m.group(0))
    return tuple(int(n) for n in f.groups()) if f else None


def goes_over(p):
    """Dictating into a chat's box, then back to the chat list: it goes on, on a card there, which is dragged and pauses, and its name is the way
    back. Home with Android not letting Baude over other apps: it goes on, and back in Baude it's offered. Allowed: over the home screen and
    another app a card, dragged and kept where it's left; a tap opens the chat; and what's said there is sent from it."""
    over = f"appops set {p.app} SYSTEM_ALERT_WINDOW "
    p.sh(over + "deny")
    chat = "Repaint the hands"
    p.go(chat)
    microphone(p)
    p.until(lambda f: phone._in_box(f, "Lantern 1"), "dictation in the chat")
    p.key("back")
    f = p.until(lambda f: f.find("Inbox") and f.find("Cancel transcription") and f, "the card over the chat list", 8)
    assert active(p) and note(p), "the microphone went off with the chat left"
    p.until(lambda f: f.find("Lantern 2"), "what's heard on the card", 15)
    p.shot("over-list.png")
    was = p.now.find("Cancel transcription").rect
    p.sh(f"input swipe {p.px(was.cx + 60, was.cy)} {p.px(was.cx + 60, was.cy - 250)} 600")
    now = p.until(lambda f: f.find("Cancel transcription") and abs(f.find("Cancel transcription").rect.cy - was.cy + 250) < 40 and f, "the card dragged up").find("Cancel transcription").rect
    p.press("Pause transcription")
    p.see("Resume transcription", 5)
    p.press("Resume transcription")
    p.see("Pause transcription", 5)
    time.sleep(1)
    f = p.until(lambda f: f.find("Cancel transcription") and f, "the card")
    now = f.find("Cancel transcription").rect
    p.shot("over-list-dragged.png")
    p.press((now.cx + 10, now.cy - 26))          # (its name)
    p.until(lambda f: phone._in_box(f, "Lantern 1") and not f.find("Cancel transcription"), "the chat again, its words in its box, no card")
    assert active(p)
    p.key("home")
    time.sleep(2)
    assert active(p) and not floating(p), f"not allowed over other apps: microphone {active(p)}, card {floating(p)}"
    p.sh(f"am start -W -n {p.app}/.MainActivity")
    p.see("Show voice controls over other apps?", 6)
    p.shot("over-asked.png")
    p.press("=Allow")
    phone._till(lambda: "settings" in focus(p).lower(), lambda: "Allow didn't open Android's page: " + focus(p), 8)
    time.sleep(1); p.shot("over-android.png")
    p.sh(over + "allow")
    p.key("home")
    phone._till(lambda: floating(p), "no card over the home screen", 8)
    time.sleep(6)
    p.shot("over-home.png")
    a = floating(p)
    x, y = (a[0] + a[2]) // 2, a[1] + 40
    p.sh(f"input swipe {x} {y} {x - 60} {y - 900} 700")
    b = floating(p)
    assert abs(a[1] - 900 - b[1]) < 60, f"dragged from {a} to {b}"
    p.sh("am start -W -a android.intent.action.DIAL")      # (Android hides every such card over its own Settings)
    time.sleep(1)
    assert floating(p), "no card over the dialer"
    p.shot("over-dialer.png")
    pt = 420 / 160 * 1.2
    b = floating(p)
    tap(p, (b[2] - 60, b[1] + 40))
    p.until(lambda f: phone._in_box(f, "Lantern 1"), "the chat from the card")
    assert p.app in focus(p) and not floating(p) and active(p)
    p.key("home")
    phone._till(lambda: floating(p), "no card the second time", 8)
    c = floating(p)
    assert abs(c[1] - b[1]) < 60, f"it was left at {b} and comes back at {c}"
    tap(p, (c[2] - round((11 + 14) * pt), c[1] + 137))
    assert phone._on_host(p, "Lantern 1", "user", 20, "what was sent from the card") == 1
    assert "auncher" in focus(p) and floating(p) and active(p), "sent, it's listened on, as on the Mac: " + focus(p)
    d = floating(p)
    tap(p, (d[0] + round((11 + 44 + 10 + 14) * pt), d[1] + 137))
    time.sleep(1)
    p.shot("over-paused.png")
    tap(p, (d[0] + round((11 + 44 + 10 + 34 + 14) * pt), d[1] + 137))
    phone._till(lambda: not floating(p), "the card after its ×", 8)
    stopped(p)
    p.sh(f"am start -W -n {p.app}/.MainActivity")
    p.until(lambda f: f.find("Lantern 1", kind="text") and not phone._in_box(f, "Lantern 1 "), "sent, in the chat")


def focus(p): return p.sh("dumpsys window | grep mCurrentFocus")


def meta_hears(p, what, s=20):
    """Baude's in front with the microphone on and shown, and the rig's recogniser has given it a phrase (Lantern n) since the last press:
    in Meta's box where it's dictated, sent to Meta by itself where it's a call (hf-talk's)."""
    heard = lambda: "RigWords" in p.adb("logcat", "-d", "-s", "RigWords:I").decode(errors="replace")
    phone._till(lambda: p.app in focus(p) and active(p) and note(p) and heard(), lambda: f"{what}: in front {focus(p).strip()}, microphone {active(p)}, shown {bool(note(p))}, heard {heard()}", s)


def held(p):
    p.adb("logcat", "-c")
    p.sh("input keyevent --longpress KEYCODE_POWER")


def locked(p):
    p.sh("input keyevent SLEEP"); time.sleep(1); p.sh("input keyevent WAKEUP"); time.sleep(2)
    assert "isKeyguardShowing=true" in p.sh("dumpsys window | grep isKeyguardShowing")


def card_at(p):
    """The assistant's card: what it says (as TalkBack reads it) and where it is, or None with none up."""
    x = p.sh("uiautomator dump /sdcard/w.xml >/dev/null 2>&1; cat /sdcard/w.xml")
    m = re.search(r'content-desc="(Meta[^"]*)"[^>]*bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', x)
    return (html.unescape(m.group(1)), tuple(int(n) for n in m.groups()[1:])) if m else None


def card_says(p):
    c = card_at(p)
    return c[0] if c else None


def carded(p, what, s=10):
    phone._till(lambda: "VoiceInteractionSession" in focus(p) and card_at(p), lambda: f"{what}: no card, {focus(p).strip()}", s)


def card_button(p, which):
    """A button of the card's, at 420 dpi: pause and end left, beside the face; a screenshot and Baude full screen on the right."""
    _, (left, top, right, bottom) = card_at(p)
    pt, y = 420 / 160 * 1.2, top + 137
    return {"pause": (left + round((11 + 44 + 10 + 14) * pt), y), "end": (left + round((11 + 44 + 10 + 34 + 14) * pt), y),
            "shot": (right - round((11 + 28 + 34 - 14) * pt), y), "up": (right - round((11 + 14) * pt), y)}[which]


def tap(p, at): p.sh(f"input tap {at[0]} {at[1]}")


def resumed(p): return p.sh("dumpsys activity activities | grep -E 'topResumedActivity|ResumedActivity:' | head -3")


def back_to(p, app, what):
    phone._till(lambda: app in focus(p) and not card_at(p), lambda: f"{what}: {focus(p).strip()}", 8)


def say(p, words):
    """What the rig's recogniser hears next, in place of Lantern n."""
    p.sh("am broadcast -n 'test.speech/.Words$Say' --es said " + shlex.quote(words))


def answered(p, what, s=40):
    phone._till(lambda: "short answer" in (card_says(p) or ""), lambda: f"{what}: the card says {card_says(p)!r}, told {talked(p)[-6:]}", s)


def assist(p):
    """The power button held with Baude the digital assistant (a VoiceInteractionService): first use asks for the microphone in Baude
    itself; then over any other app a card, with that app staying in front, Meta hearing from the press and its answer on the card;
    Back, held again or a tap outside closes it; maximised, Baude's up with the call still hearing, and Meta opens panes there; cold;
    locked, nothing goes before it's unlocked and what was said meanwhile is heard."""
    p.sh(f"cmd role add-role-holder android.app.role.ASSISTANT {p.app} 0; settings put global power_button_long_press 5")
    assert p.app in p.sh("cmd role get-role-holders android.app.role.ASSISTANT")
    p.sh(f"pm grant {p.app} android.permission.POST_NOTIFICATIONS; am start -W -n {p.app}/.MainActivity")
    with phone._sshd(p) as (port, keys, fingerprint, _):
        phone._by_ssh(p, port, keys, fingerprint, fresh=True)
        p.see("Juniper", 50)
        # First use, from the home screen: Baude itself, where Android asks; once allowed Meta hears at once. Held again: the home screen.
        p.key("home")
        held(p)
        phone._till(lambda: "permission" in focus(p).lower(), lambda: "no question about the microphone: " + focus(p), 10)
        for _ in range(3):                          # (pressed as the dialog was still coming in, it's pressed again)
            p.press(p.until(lambda f: next((c for c in f.controls if c.name.startswith("While using")), None), "allow the microphone"))
            time.sleep(2)
            if "permission" not in focus(p).lower(): break
            print("          the microphone's question is still there: pressed again", flush=True)
        meta_hears(p, "Meta hearing after the microphone was allowed")
        held(p)
        phone._till(lambda: "Launcher" in focus(p), lambda: "held again, the home screen isn't back: " + focus(p), 8)
        stopped(p)
        # Over another app: the card, that app still in front; what's said goes to Meta by itself and its answer's on the card.
        p.sh("am start -W -a android.settings.SETTINGS")
        held(p)
        carded(p, "the card over Android's Settings")
        phone._till(lambda: "cue sent" in talked(p), lambda: "nothing sent to Meta: " + repr(talked(p)), 15)
        answered(p, "Meta's answer on the card")
        assert "com.android.settings" in resumed(p) and p.app not in resumed(p), resumed(p)
        p.shot("assist-card.png")
        # (its screenshot: the app in front, given to Meta with the next thing said)
        tap(p, card_button(p, "shot"))
        carded(p, "the card again after its screenshot")
        phone._till(lambda: "screenshot kept for Meta" in p.adb("logcat", "-d", "-s", "BaudeAssist:I").decode(errors="replace"), "no screenshot kept", 8)
        p.key("back")
        back_to(p, "com.android.settings", "Back over the card")
        stopped(p)
        # Held again, or a tap outside: it goes too.
        held(p)
        carded(p, "the card, held")
        held(p)
        back_to(p, "com.android.settings", "held again")
        held(p)
        carded(p, "the card, held once more")
        tap(p, (540, 500))
        back_to(p, "com.android.settings", "a tap outside the card")
        stopped(p)
        # Meta asked to bring a chat up while the card's over another app: Baude comes up with it; held again, Settings is back.
        say(p, 'APP go_to {"to": "ask about the frost"}')
        held(p)
        carded(p, "the card, for Meta to bring a chat up")
        phone._till(lambda: p.app in focus(p) and "VoiceInteractionSession" not in focus(p), lambda: "Meta brought a chat up, Baude isn't up: " + focus(p), 25)
        p.until(lambda f: f.find("Ask about the frost") and not f.find("Juniper") and f, "the chat Meta brought up from the card", 10)
        held(p)
        phone._till(lambda: "com.android.settings" in focus(p), lambda: "held after Meta brought Baude up, Settings isn't back: " + focus(p), 8)
        stopped(p)
        # Maximised: Baude's up with Meta's shell, the call still hearing; Meta opens panes there; held again, Settings is back.
        held(p)
        carded(p, "the card to maximise")
        phone._till(lambda: "cue sent" in talked(p), lambda: "nothing sent to Meta before maximising: " + repr(talked(p)), 15)
        tap(p, card_button(p, "up"))
        phone._till(lambda: p.app in focus(p) and "VoiceInteractionSession" not in focus(p), lambda: "maximised, Baude isn't up: " + focus(p), 8)
        p.until(lambda f: "Ask Meta" in f.all and "Turn microphone off" in f.all and f, "Meta's shell, maximised, its microphone still on", 10)
        p.adb("logcat", "-c")
        say(p, 'APP go_to {"to": "repaint the hans"}')
        phone._till(lambda: "cue sent" in talked(p), lambda: "maximised, nothing more sent to Meta: " + repr(talked(p)), 15)
        p.until(lambda f: f.find("Repaint the hands") and f, "the chat Meta brought up, maximised", 20)
        # (Meta's still listening, and it says so over the chat's box: what's heard, Pause, the end)
        p.until(lambda f: "Go to Call" in f.all and f, "that Meta's listening, over the chat Meta brought up", 10)
        p.adb("logcat", "-c")
        say(p, 'APP go_to {"to": "water the seedlings", "beside": true}')
        try:
            phone._till(lambda: "cue sent" in talked(p), lambda: "maximised, the second phrase wasn't sent: " + repr(talked(p)) + " " + focus(p), 20)
            # (two chats on the phone's screen, one over the other, each with its box)
            p.until(lambda f: f.all.count("Attach: Gallery, Photo, Video or File") >= 2 and f.all.count("Go to Call") == 1 and f, "a pane beside it, Meta listening shown once, over the pane in use", 30)
        except Exception:
            p.shot("assist-maximised-failed.png")
            print("          told:", talked(p), p.adb("logcat", "-d", "-s", "RigWords:I", "BaudeTalk:I").decode(errors="replace")[-1500:], flush=True)
            raise
        assert "test.speech" in p.sh("dumpsys activity services test.speech"), "the recogniser stopped as Baude came up"
        time.sleep(3)                           # (no notification comes, Meta's answers being for the call)
        assert "android.title=String (Meta)" not in p.sh("dumpsys notification --noredact | grep 'android.title=String (Meta)'"), "a notification of Meta's while talking with it"
        p.shot("assist-maximised-panes.png")
        held(p)
        phone._till(lambda: "com.android.settings" in focus(p), lambda: "held after maximising, Settings isn't back: " + focus(p), 8)
        stopped(p)
        # Baude in front with its Settings open: Settings closes and Meta's shell is in sight, not under it.
        p.sh(f"am start -W -n {p.app}/.MainActivity")
        for _ in range(4):                      # (the chats Meta brought up, gone back from to the list)
            if p.until(lambda f: f.all and f, "a look").find("Inbox"): break
            p.key("back"); time.sleep(1)
        phone._menu(p, "Settings")
        p.until(lambda f: f.find("Subscriptions"), "Baude's Settings")
        held(p)
        meta_hears(p, "Meta hearing over Baude's Settings")
        p.until(lambda f: "Ask Meta" in f.all and not f.find("Subscriptions") and f, "Meta's shell in sight, Settings gone", 8)
        p.shot("assist-over-dialer.png")
        p.key("back")
        stopped(p)
        # Baude in front: Meta's shell over it, as before; Back shuts it and a draft's as it was.
        p.go("Water the seedlings")
        p.press(p.box)
        p.type("half a thought")
        p.key("back")
        held(p)
        meta_hears(p, "Meta hearing over the chat")
        p.key("back")
        f = p.until(lambda f: not any(c.role == "field" and ("Lantern" in (c.value or "") or "Ask Meta" in (c.name or "")) for c in f.controls) and f, "Meta's shell gone after Back", 8)
        stopped(p)
        assert "Water the seedlings" in f.all and phone._in_box(f, "half a thought"), f.all[:400]
        # Cold: Baude not running; the card at once, the app in front stays, Meta answers on it. From here Android's largest font (200%)
        # size: the card over the lock keeps the look the card had last, so it's in that size too.
        p.sh("settings put system font_scale 2.0")
        p.sh(f"am force-stop {p.app}; am start -W -a android.settings.SETTINGS")
        time.sleep(1)
        began = time.time()
        held(p)
        carded(p, "the card from cold")
        print(f"          cold: the card up {time.time() - began:.1f} s after the press (held half a second)", flush=True)
        answered(p, "Meta's answer from cold", 60)
        assert "com.android.settings" in focus(p) or "VoiceInteractionSession" in focus(p), focus(p)
        assert p.app not in resumed(p).split("topResumedActivity")[-1].splitlines()[0], resumed(p)
        p.shot("assist-card-cold.png")
        p.key("back")
        back_to(p, "com.android.settings", "Back from cold")
        stopped(p)
        # Locked: the card asks to unlock; nothing goes to Meta till then; unlocked, what was said meanwhile is heard and answered.
        p.sh("locksettings set-pin 1234")
        try:
            locked(p)
            held(p)
            time.sleep(3)
            # (its window takes no keys there, so the lock's is the one uiautomator reads: Baude's log says it's up)
            assert "card over the lock, saying to unlock" in p.adb("logcat", "-d", "-s", "BaudeAssist:I").decode(errors="replace"), "no card over the lock"
            assert "cue sent" not in talked(p) and "call" not in talked(p), talked(p)
            p.shot("assist-locked.png")
            # (all of what it says drawn, none of it cut, read off the picture: a reader's text has all of it however it's drawn)
            if sys.platform == "darwin":
                sentence = json.loads((ROOT / "schema/copy/voice.json").read_text())["messages"]["card_locked"]
                seen = " ".join(subprocess.run(["swift", str(pathlib.Path(__file__).parent / "read.swift"), str(ROOT / ".tmp/shots/assist-locked.png")], capture_output=True, text=True, timeout=180).stdout.split())
                plain = lambda t: re.sub(r"[’']", "'", t)
                assert plain(sentence) in plain(seen), f"the card over the lock doesn't show all it says: {seen!r}"
            p.sh("wm dismiss-keyguard"); time.sleep(1); p.sh("input text 1234; input keyevent ENTER")
            phone._till(lambda: "cue sent" in talked(p), lambda: "unlocked, nothing sent to Meta: " + repr(talked(p)), 20)
            answered(p, "Meta's answer once unlocked")
            p.key("back")
            time.sleep(2)
            stopped(p)
        finally:
            p.sh("locksettings clear --old 1234; settings put system font_scale 1.0")


def client_says(p):
    # (logcat pads the tag: "I Client  : ready")
    return [m.group(1).strip() for l in p.adb("logcat", "-d", "-s", "Client:I").decode(errors="replace").splitlines() if (m := re.search(r" Client\s*: (.*)", l))]


def lone(p):
    """Baude the digital assistant names its own recogniser, which passes every request on to the phone's other one: another app's
    dictation goes on as before; with no other recogniser there, it fails at once as it would with none, and doesn't hang."""
    assert b"Success" in p.adb("install", "-r", str(ROOT / ".tmp/recognizer/client.apk"))
    p.sh("pm grant test.client android.permission.RECORD_AUDIO")
    p.sh(f"cmd role add-role-holder android.app.role.ASSISTANT {p.app} 0; settings put secure voice_recognition_service {p.app}/.Recognizer")
    listed = p.sh("cmd package query-services --brief -a android.speech.RecognitionService").split()
    others = {l.split("/")[0] for l in listed if "/" in l and p.app not in l}
    google = {o for o in others if o.startswith("com.google.")}
    try:
        # (Google's dictation, which it goes to on a phone, needs an account the emulator hasn't: with it off, the words rig's is the other one)
        for o in google: p.sh(f"pm disable-user --user 0 {o}")
        # (without Baude's own microphone, it says so at once)
        p.adb("logcat", "-c")
        p.sh("am start -W -n test.client/.Dictate")
        phone._till(lambda: any(x.startswith("error") for x in client_says(p)), lambda: "no microphone for Baude, dictation hangs: " + repr(client_says(p)), 5)
        p.sh(f"am force-stop test.client; pm grant {p.app} android.permission.RECORD_AUDIO")
        p.adb("logcat", "-c")
        p.sh("am start -W -n test.client/.Dictate")
        phone._till(lambda: "ready" in client_says(p), lambda: "passed on, another app's dictation isn't heard: " + repr(client_says(p)), 15)
        p.sh("am force-stop test.client")
        for o in others - google: p.sh(f"pm disable-user --user 0 {o}")
        p.adb("logcat", "-c")
        began = time.time()
        p.sh("am start -W -n test.client/.Dictate")
        phone._till(lambda: any(x.startswith("error") for x in client_says(p)), lambda: "with no other recogniser, dictation hangs: " + repr(client_says(p)), 5)
        print(f"          alone: {client_says(p)} in {time.time() - began:.1f} s (others: {sorted(others)})", flush=True)
        assert "ready" not in client_says(p), client_says(p)
    except Exception:
        (ROOT / ".tmp/lone-logcat.txt").write_bytes(p.adb("logcat", "-d")); raise
    finally:
        for o in others: p.sh(f"pm enable --user 0 {o}")


def main(mode):
    assert mode in ("dictation", "call", "death", "interrupt", "permission", "recents", "meta", "assist", "lone", "over")
    work = ROOT.parent.parent / "baude-blood/.work"
    with open(work / "scroll-turn") as turn:
        fcntl.flock(turn, fcntl.LOCK_EX)
        assert not (work / "quiet").exists()
        phone.one()
        phone.PORT = 5652
        serial = phone.boot("blood-chats")
        rig = phone.rigs.Rig(f"phone{os.getpid()}")
        try:
            rig.up(owner=os.getpid())
            run(rig, serial, mode)
            print("passed", mode)
        finally:
            rig.down()
            phone.run(phone.ADB, "-s", serial, "emu", "kill")
            phone.GOING.wait(20)


if __name__ == "__main__":
    main(sys.argv[1])
