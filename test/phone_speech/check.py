"""API 35 disposable emulator only. Run each mode separately from the project root.
    VOICE_RIG=1 LANDING=1 LTO=off sh android/build.sh
    sh test/phone_speech/build.sh
    python3 -I test/phone_speech/check.py dictation
    python3 -I test/phone_speech/check.py call
    python3 -I test/phone_speech/check.py death
    python3 -I test/phone_speech/check.py interrupt
    python3 -I test/phone_speech/check.py recents
    python3 -I test/phone_speech/check.py permission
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


def microphone(p):
    at = p.until(lambda f: f.find("Attach files"), "message box").rect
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
    for apk in (ROOT / "android/baude.apk", ROOT / ".tmp/recognizer/words.apk"):
        result = p.adb("install", "--no-incremental", "-r", str(apk))
        assert b"Success" in result, result
    p.sh(f"am force-stop {p.app}; pm clear {p.app}; cmd uimode night " + ("no" if mode in ("permission", "recents") else "yes"))
    p.sh("pm grant test.speech android.permission.RECORD_AUDIO")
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
        dictate(p, mode)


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


def main(mode):
    assert mode in ("dictation", "call", "death", "interrupt", "permission", "recents")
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
