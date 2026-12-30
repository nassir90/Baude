"""API 35 disposable emulator only. Run each mode separately from the project root.
    VOICE_RIG=1 LANDING=1 LTO=off sh android/build.sh
    sh test/phone_speech/build.sh
    python3 -I test/phone_speech/check.py dictation
    python3 -I test/phone_speech/check.py call
    python3 -I test/phone_speech/check.py death
    python3 -I test/phone_speech/check.py interrupt
    python3 -I test/phone_speech/check.py recents
    python3 -I test/phone_speech/check.py permission
    python3 -I test/phone_speech/check.py assist       the power button held, with Baude the digital assistant (hf-power)
    python3 -I test/phone_speech/check.py meta
"""
import contextlib, fcntl, os, pathlib, sys, threading, time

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


def assist(p):
    """The power button held with Baude the digital assistant: first use asks for the microphone; cold, warm, from another app, locked."""
    p.sh(f"cmd role add-role-holder android.app.role.ASSISTANT {p.app} 0; settings put global power_button_long_press 5")
    assert p.app in p.sh("cmd role get-role-holders android.app.role.ASSISTANT")
    p = phone.Phone(p.rig, p.serial)            # (signed in over the rig's server)
    phone.sign_in(p)
    p.sh(f"pm grant {p.app} android.permission.POST_NOTIFICATIONS")
    # First use, from the home screen: Android asks, and once allowed Meta hears at once. Held again: off, and the home screen's back.
    p.key("home")
    held(p)
    phone._till(lambda: "permission" in focus(p).lower(), lambda: "no question about the microphone: " + focus(p), 10)
    for _ in range(3):                          # (pressed as the dialog was still coming in, it's pressed again)
        p.press(p.until(lambda f: next((c for c in f.controls if c.name.startswith("While using")), None), "allow the microphone"))
        time.sleep(2)
        if "permission" not in focus(p).lower(): break
        print("          the microphone's question is still there: pressed again", flush=True)
    meta_hears(p, "Meta hearing after the microphone was allowed")
    p.shot("assist-first.png")
    held(p)
    phone._till(lambda: "Launcher" in focus(p), lambda: "held again, the home screen isn't back: " + focus(p), 8)
    stopped(p)
    # Warm, over a chat with a draft: Back shuts it, the microphone's off, the chat and its draft are as they were.
    p.sh(f"am start -W -n {p.app}/.MainActivity")
    p.go("Water the seedlings")
    p.press(p.box)
    p.type("half a thought")
    p.key("back")
    held(p)
    meta_hears(p, "Meta hearing over the chat")
    p.shot("assist-warm.png")
    p.key("back")
    f = p.until(lambda f: not any(c.role == "field" and ("Lantern" in (c.value or "") or "Ask Meta" in (c.name or "")) for c in f.controls) and f, "Meta's shell gone after Back", 8)
    stopped(p)
    assert p.app in focus(p), "Back over Meta left the app: " + focus(p)
    assert "Water the seedlings" in f.all and phone._in_box(f, "half a thought"), f.all[:400]
    # From another app: it comes over it, and held again that app's back.
    p.sh("am start -W -a android.settings.SETTINGS")
    held(p)
    meta_hears(p, "Meta hearing over Android's Settings")
    held(p)
    phone._till(lambda: "com.android.settings" in focus(p), lambda: "Settings isn't back: " + focus(p), 8)
    stopped(p)
    # The assist key goes the same way.
    p.adb("logcat", "-c")
    p.sh("input keyevent KEYCODE_ASSIST")
    meta_hears(p, "Meta hearing by the assist key")
    p.sh("input keyevent KEYCODE_ASSIST")
    phone._till(lambda: "com.android.settings" in focus(p), lambda: "Settings isn't back after the assist key: " + focus(p), 8)
    stopped(p)
    # Cold: the microphone's on in a few seconds of the press, however long the emulator takes to start an app.
    p.sh(f"am force-stop {p.app}"); p.key("home"); time.sleep(1)
    began = time.time()
    held(p)
    phone._till(lambda: active(p), "cold, the microphone never came on", 15)
    took = time.time() - began
    meta_hears(p, "Meta hearing from cold")
    print(f"          cold: the microphone on {took:.1f} s after the press (the press itself is held half a second)", flush=True)
    assert took < 4 * phone.rigs.longer(), took
    held(p)
    phone._till(lambda: "Launcher" in focus(p), "held again from cold, the home screen isn't back", 8)
    stopped(p)
    # Locked: Android's unlock first, nothing of Baude and no microphone till then; cancelled, nothing at all.
    p.sh("locksettings set-pin 1234")
    try:
        locked(p)
        held(p)
        time.sleep(3)
        assert p.app not in focus(p) and not active(p), focus(p)
        p.shot("assist-locked.png")
        p.adb("logcat", "-c")
        p.sh("input text 1234; input keyevent ENTER")
        meta_hears(p, "Meta hearing once unlocked")
        held(p)
        phone._till(lambda: "Launcher" in focus(p), "held again after unlocking, the home screen isn't back", 8)
        stopped(p)
        locked(p)
        held(p)
        time.sleep(3)
        p.key("back")
        time.sleep(2)
        assert not active(p)
        p.sh("wm dismiss-keyguard"); time.sleep(1); p.sh("input text 1234; input keyevent ENTER"); time.sleep(3)
        assert "Launcher" in focus(p) and not active(p), "after a cancelled unlock: " + focus(p)
    finally:
        p.sh("locksettings clear --old 1234")


def main(mode):
    assert mode in ("dictation", "call", "death", "interrupt", "permission", "recents", "meta", "assist")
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
