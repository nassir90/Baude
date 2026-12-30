#!/usr/bin/env python3
"""The Android app as a person uses it, on an emulator started for it with no window and ended after.

    ./android/build.sh && python3 -I test/phone.py [PART]…      parts: sign_in accounts chat words shared_draft find rename_keys send allow deny back away held menu copy link attach camera camera_killed gallery meta_camera meta_camera_killed inbox_camera inbox_camera_killed new_camera new_camera_killed gallery_killed restart_send pictures web_picture films outlives told nothing_standing picker_keys back_keys keyboard sizes returns viewer over microphone held_microphone taken_back own_errors code_font picks_picture cards rows turned share pages others this_phone agents browser ssh ssh_four ssh_password updates hourly again assistant
    … sign_in hourly_tap    install from the hourly notification after process death, even without Wi-Fi
    … cold_starts --apk FILE    twenty force-stops and launches, saving logcat on failure
    … ssh_offline_answers    SSH-only permission and Inbox button across offline restarts
    … ssh_edge --apk FILE    owner build: uncached list, 10,000 turns, table and silence on paced EDGE (five minutes connected)
    … ssh_shortcuts    launcher conversations and direct share on an SSH-only installation
    … ssh_notifications    an SSH-only installation, Android 13 and later
    … sign_in chat_apk    install from a reply
    BAUDE_DAEMON=... python3 -I test/phone.py kotlin --apk FILE    Kotlin 0.1.247 on our daemon
    … sign_in upgrade [--next-apk FILE]    replace a signed-in app offline     … sign_in composition    type through an IME
    … --serial emulator-5570    on one that's running        --keep    leaves it running, and says its name
    … --software-gpu            on Mac use SwiftShader in place of the host GPU
    … --avd NAME                another than blood-chats        --apk FILE    another app than android/baude.apk: an older one, to see a part fail

It finds things by what a screen reader gets, a second a look. Pictures are in .tmp/shots/phone-*.png.
"""
import base64, contextlib, fcntl, hashlib, json, os, pathlib, re, shutil, signal, socket, subprocess, sys, tempfile, threading, time
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from person import *

SDK = next((p for p in (pathlib.Path(os.environ.get("ANDROID_HOME") or "/none"), pathlib.Path.home() / "Library/Android/sdk", pathlib.Path.home() / "Android/Sdk") if p.exists()), None) or sys.exit("no Android SDK on this machine")
ADB = SDK / "platform-tools/adb"
os.environ["ANDROID_HOME"] = str(SDK)
GOING = None                                    # the emulator, from the moment it's started
OWN = None                                      # what the emulator and its adb keep, where they aren't to touch the person's


def apart():
    """Linux: a phone, an adb server and their folders of our own, held to the group's limit; the SDK there is the owner's, only read."""
    global OWN                                  # (on the disk: /tmp is memory there, and a phone takes 7 GB of room, most of it never written)
    OWN = pathlib.Path(tempfile.mkdtemp(prefix="bb-avd-", dir=HERE.parent / ".tmp"))
    (OWN / "owner").write_text(json.dumps([os.getpid(), rigs.born(os.getpid())]))      # (`rig.sweep` ends it when that's gone)
    image = next(iter(sorted(SDK.glob("system-images/android-*/google_apis/x86_64"))), None) or sys.exit("no system image in the SDK there")
    (OWN / "phone.avd").mkdir()
    (OWN / "phone.ini").write_text(f"avd.ini.encoding=UTF-8\npath={OWN}/phone.avd\ntarget={image.parts[-3]}\n")
    (OWN / "phone.avd/config.ini").write_text(f"""AvdId=phone
PlayStore.enabled=false
abi.type=x86_64
avd.ini.encoding=UTF-8
disk.dataPartition.size=2G
hw.cpu.arch=x86_64
hw.cpu.ncore=3
hw.gpu.enabled=yes
hw.gpu.mode=swiftshader_indirect
hw.keyboard=no
hw.lcd.density=320
hw.lcd.height=1920
hw.lcd.width=864
hw.ramSize=2048
image.sysdir.1={image.relative_to(SDK)}/
tag.id=google_apis
""")
    Phone.env = {**os.environ, "HOME": str(OWN), "ANDROID_USER_HOME": str(OWN), "ANDROID_EMULATOR_HOME": str(OWN), "ANDROID_AVD_HOME": str(OWN), "ANDROID_ADB_SERVER_PORT": str(rigs.free()), "TMPDIR": str(OWN)}
    return "phone"


BUILDS = None                                   # the builders' lock, once we have it


PHONE = None                                    # the lock every copy's phone is started under: the emulator has it too, so one left running (--keep) keeps it


PORT = 5580                                     # where to look for a free one from: each turn its own, so two that start at once don't take the same


def one():
    """Three phones at a time on a Mac and one on Linux, of all work copies: more slow each other till all fail. Whoever has them is said."""
    global PHONE, PORT
    if os.environ.get("FIRST"):                 # (the coordinator's word only: a fourth, beside those that wait)
        PORT = 5670
        return
    if os.environ.get("ROAD"):                  # (the coordinator's word only: one beside the others, taken in turns by those who try the road)
        PHONE, PORT = open(rigs.TMP / "bb-phone-road.lock", "a+"), 5660
        print("the road's phone, in turn", flush=True)
        fcntl.flock(PHONE, fcntl.LOCK_EX)
        return
    locks = [open(rigs.TMP / ("bb-phone.lock" if not n else f"bb-phone{n}.lock"), "a+") for n in range(3 if rigs.MAC else 1)]
    told = False
    with open(rigs.TMP / "bb-phone-line", "a") as line:     # (in the order they came: who looked once a second got it by luck, and one waited two hours while five who came after it had theirs)
        try:
            fcntl.flock(line, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print("waiting for a phone, others before this one", flush=True)
            fcntl.flock(line, fcntl.LOCK_EX)
        while not PHONE:
            for n, lock in enumerate(locks):
                try:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    continue
                PHONE, PORT = lock, 5580 + 30 * n
                break
            else:
                if not told:
                    [l.seek(0) for l in locks]
                    print("waiting for a phone, next: " + "; ".join(l.read().strip() or "somebody" for l in locks) + " have them", flush=True)
                    told = True
                time.sleep(1)
    [l.close() for l in locks if l is not PHONE]
    PHONE.truncate(0)
    PHONE.write(f"{HERE.parent.name}, pid {os.getpid()}, since {time.strftime('%H:%M:%S')}")
    PHONE.flush()


def room():
    """Linux: an emulator takes 3 GB; with less than that left of the group's limit it would slow every other builder there to a crawl, so it isn't started.
    A build takes as much: a phone waits its turn among them (sandboxed-blood), and has it till it's ended."""
    global BUILDS
    lock = pathlib.Path(f"/run/user/{os.getuid()}/bb-build0")
    if lock.parent.is_dir():
        BUILDS = open(lock, "a")
        with open(lock.with_name("bb-build-line"), "a") as line:    # (in the order they came: tools/turn.pl)
            fcntl.flock(line, fcntl.LOCK_EX)
            fcntl.flock(BUILDS, fcntl.LOCK_EX)
        time.sleep(1)                           # (what the last one had is given back)
    said = subprocess.run(["systemctl", "--user", "show", "baudeblood.slice", "-p", "MemoryMax", "-p", "MemoryCurrent"], capture_output=True, text=True).stdout
    n = dict(l.split("=") for l in said.split())
    if n.get("MemoryMax", "").isdigit() and int(n["MemoryMax"]) - int(n.get("MemoryCurrent") or 0) < 3 << 30:
        sys.exit(f"no room for a phone now: {int(n['MemoryCurrent']) >> 20} of {int(n['MemoryMax']) >> 20} MB are in use by the builders here, and it takes 3 GB")


def run(*a):
    try:
        return subprocess.run([str(x) for x in a], env=Phone.env, capture_output=True, text=True, timeout=120)
    except subprocess.TimeoutExpired:           # (a phone that hangs is ended all the same)
        return subprocess.CompletedProcess(a, 1, "", "no answer in two minutes")


def kept(serial):
    """What the phone, the emulator and the screen say, kept for whoever looks: .tmp/phone.log and .tmp/shots/phone-now.png."""
    at = HERE.parent / ".tmp"
    said = [run(ADB, "-s", serial, "shell", c).stdout for c in ("logcat -d -t 3000", "dumpsys input_method | head -60", "dumpsys meminfo -s baude.blood; cat /proc/meminfo | head -5; uptime")]
    (at / "phone.log").write_text("\n=====\n".join(said + [(OWN / "log").read_text(errors="replace")[-6000:] if OWN else ""]))
    (at / "shots").mkdir(exist_ok=True)
    with contextlib.suppress(subprocess.TimeoutExpired):
        (at / "shots/phone-now.png").write_bytes(subprocess.run([str(ADB), "-s", serial, "exec-out", "screencap", "-p"], env=Phone.env, capture_output=True, timeout=60).stdout)
    print("          kept: .tmp/phone.log, .tmp/shots/phone-now.png", flush=True)


def graphics(avd, software):
    # All three Mac slots boot read-only. Keep custom AVD choices and the
    # headless Linux rig's settings. Never edit a user's persistent config.
    if OWN:
        return ["-gpu", "swiftshader_indirect", "-no-metrics", "-memory", "2048"]
    if rigs.MAC and (software or avd == "blood-chats"):
        return ["-read-only", "-gpu", "swiftshader_indirect" if software else "host"]
    return ["-read-only"]


def boot(avd, software=False):
    """An emulator of our own, nothing of it kept: its serial."""
    global GOING
    for port in range(PORT, 5680, 2):
        if port == 5600: continue
        with socket.socket() as a, socket.socket() as b:
            try:
                a.bind(("127.0.0.1", port)), b.bind(("127.0.0.1", port + 1))
                break
            except OSError:
                continue
    bus = f"/run/user/{os.getuid()}"
    held = ["/usr/bin/env", f"XDG_RUNTIME_DIR={bus}", "/usr/bin/systemd-run", "--user", "--scope", "--quiet", "--collect", "--slice=baudeblood.slice"] if OWN and os.path.exists(bus + "/systemd/private") else []
    log = open(OWN / "log", "w") if OWN else subprocess.DEVNULL
    p = GOING = subprocess.Popen([*held, str(SDK / "emulator/emulator"), "-avd", avd, "-port", str(port), "-no-window", "-no-audio", "-no-boot-anim", "-no-snapshot", *graphics(avd, software)],
                         stdout=log, stderr=log, start_new_session=True, env=Phone.env, pass_fds=[PHONE.fileno()] if PHONE else [])
    serial, end = f"emulator-{port}", time.time() + 150 * rigs.longer()
    while run(ADB, "-s", serial, "shell", "getprop sys.boot_completed").stdout.strip() != "1":
        if p.poll() is not None or time.time() > end:
            sys.exit(f"the emulator {avd} didn't start" + (": " + (OWN / "log").read_text()[-1500:] if OWN else ""))
        time.sleep(1)
    adb = lambda cmd: run(ADB, "-s", serial, "shell", cmd).stdout
    adb("settings put global window_animation_scale 0; settings put global transition_animation_scale 0; settings put global animator_duration_scale 0; settings put global hide_error_dialogs 1; settings put secure show_ime_with_hard_keyboard 1")
    while "Launcher" not in (front := adb("dumpsys window | grep mCurrentFocus")) and time.time() < end:
        if "Not Responding" in front:           # (Android's own bars, slow to start on a busy machine: it asks, over everything, till it's told to wait)
            wait = re.search(r'text="Wait"[^>]*bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', adb("uiautomator dump /sdcard/w.xml >/dev/null 2>&1; cat /sdcard/w.xml"))
            if wait:
                x0, y0, x1, y1 = map(int, wait.groups())
                adb(f"input tap {(x0 + x1) // 2} {(y0 + y1) // 2}")
        time.sleep(1)
    return serial


def sign_in(p):
    "Signing in brings the list, and Android's own question about notifications, once"
    if p.until(lambda f: f.find("Juniper") or "to send you notifications" in f.all and "ask", "the list, or Android's question", 20) == "ask":
        p.press("=Allow")
    p.see("Juniper", 20)


def _top_buttons(p, first):
    names = (first, "Meta shell: ask Meta from here", "=Menu")
    f = p.until(lambda f: all(f.find(n) for n in names) and f, "the toolbar with Meta before the menu")
    buttons = [f.find(n).rect for n in names]
    for i, b in enumerate(reversed(buttons)):
        if abs(b.cx - (p.wide - 23 - 34 * i)) > 1 or abs(b.cy - buttons[0].cy) > 1:
            raise Wrong(f"toolbar buttons misplaced: {buttons}")


def chat(p):
    "A chat opens at its newest message, and Back is the list"
    _top_buttons(p, "This phone")
    p.go("Repaint the hands")
    p.box
    p.shot("phone-chat.png")
    for _ in range(2):                          # (where the keyboard's up the first puts it away)
        p.key("back")
        time.sleep(1)
        if p.until(lambda f: f.all and f, "anything on the screen").find("Inbox"):
            return
    raise Wrong("Back, pressed twice, leaves the chat where it is")


def words(p):
    "A screen reader gets a chat's words, and the send button's name"
    p.go("Repaint the hands")
    p.box
    p.press(p.box)
    p.type("x")                                 # (an empty box has the microphone there)
    time.sleep(3)                               # (its words come from its host)
    f = p.until(lambda f: f, "a look")
    lacks = [what for what, there in (("the chat's words", len(f.all) > 400), ("Send", f.find("Send"))) if not there]
    if lacks:
        raise Wrong(f"it doesn't get {' or '.join(lacks)}: {f.all[:300]}")
    p.key("backspace")
    time.sleep(2)                               # (what's written is kept a moment later)


def shared_draft(p):
    "After a restart, edits from a phone with the first launch's identity still reach the box"
    title = "Repaint the hands"
    p.go(title)
    p.press(p.box)
    p.type("lantern")
    with contextlib.closing(p.rig.host("workshop")) as h:
        chat = _chat_id(p, h, title)

        def saved():
            d = h.ask("attach", session=chat).get("draft") or {}
            return d if d.get("text") == "lantern" and d.get("head") else None

        first = _till(saved, "the host never received the phone's draft", 10)
        p.again()
        p.go(title)
        p.until(lambda f: _in_box(f, "lantern"), "the draft restored")
    # (nothing answered the host's pings while the app started again: it has let that connection go)
    with contextlib.closing(p.rig.host("workshop")) as h:
        h.ask("draft_save", session=chat, epoch=first.get("epoch", 0), text="window", head=first["head"])
        p.until(lambda f: _in_box(f, "window") and not _in_box(f, "lantern"), "the other phone's edit", 8)
        h.ask("draft_save", session=chat, epoch=first.get("epoch", 0), text="", head=first["head"])


def _send(p, text):
    """Typed and sent."""
    p.press(p.box)
    p.type(text)
    p.shot("phone-typing.png")
    _press_send(p)
    p.until(lambda f: f.all and not _in_box(f, text), "the box empty again")


def _press_send(p):
    """The button at the end of the box, whether it has a name or not (`words`)."""
    send, box = p.now.find("Send"), p.box
    p.press((send.rect.cx, send.rect.cy) if send else (p.wide - 29, box.rect.cy))


def _in_box(f, text): return any(text in (c.value or "") for c in f.controls if c.role == "field")


def _on_host(p, text, kind, s, what):
    """How many of a chat's lines of a kind have `text`, as its host keeps them, once there's one."""
    end = time.time() + s * rigs.longer()
    while not (n := sum(text in json.dumps(r) and r.get("type") == kind for r in p.rig.said("scratch"))):
        if time.time() > end:
            raise Wrong(f"{what} never came")
        time.sleep(0.5)
    return n


def _blue(p):
    """The middle of the topmost blue button in the picture, for one a screen reader isn't told of (`words`)."""
    import side
    at = p.shot("phone-look.png")
    w, h = side.png_size(at)
    px = subprocess.run([side.FFMPEG, "-v", "error", "-i", str(at), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, check=True).stdout
    rows = []
    for y in range(int(90 * p.dp), h, 2):
        xs = [x for x in range(0, w, 2) if px[(y * w + x) * 3] < 90 and 110 < px[(y * w + x) * 3 + 1] < 160 and px[(y * w + x) * 3 + 2] > 200]
        if len(xs) * 2 > 30 * p.dp:
            rows.append((y, xs[len(xs) // 2]))
        elif len(rows) * 2 > 16 * p.dp:
            break
        else:
            rows = []
    return rows and (rows[len(rows) // 2][1] / p.dp, rows[len(rows) // 2][0] / p.dp)


def _answers(p): return sum("The short answer is" in json.dumps(r) and r.get("type") == "assistant" for r in p.rig.said("scratch"))


def send(p):
    "A message sent is with its host, once, and answered"
    p.go("Repaint the hands")
    was = _answers(p)
    _send(p, "is the lamp lit")
    if (n := _on_host(p, "is the lamp lit", "user", 20, "the message")) != 1:
        raise Wrong(f"the host has it {n} times")
    p.until(lambda f: _answers(p) > was, "its answer", 20)
    p.shot("phone-sent.png")


def allow(p):
    "A permission is answered"
    p.go("Repaint the hands")
    _send(p, "ASK")
    named = p.until(lambda f: f.find("Allow") or _blue(p), "Allow")
    p.press((named.rect.cx, named.rect.cy) if hasattr(named, "rect") else named)
    _on_host(p, "Done, one file.", "assistant", 15, "what it says once it's let")
    p.shot("phone-allowed.png")


def deny(p):
    "A screen reader gets the names of a permission's buttons, Allow and Deny, and Deny answers it"
    p.go("Repaint the hands")
    _send(p, "ASK")
    named = lambda f, name: next((c for c in f.controls if c.role == "button" and tidy(c.name).startswith(name)), None)
    p.press(p.until(lambda f: named(f, "Allow") and named(f, "Deny"), "buttons called Allow and Deny", 20))
    p.until(lambda f: not named(f, "Deny"), "the permission answered")
    _home(p)


def _home(p):
    """Back until the list's there: with the keyboard up the first only puts it away."""
    for _ in range(2):
        p.key("back")
        time.sleep(1)
        if p.until(lambda f: f.all and f, "anything on the screen").find("Inbox"):
            return
    raise Wrong("Back, pressed twice, leaves the chat where it is")


def back(p):
    "Back shuts what's open over a chat, then goes to the list, and never stops a turn; from the list it leaves the app"
    p.go("Repaint the hands")
    _send(p, "SLOW 1500")
    p.show("The clock keeps", 20)
    if "mInputShown=true" in p.sh("dumpsys input_method | grep mInputShown"):
        p.key("back")
    p.press("=Menu")
    p.show("Wrap long lines", 6)
    p.key("back")
    p.until(lambda f: "Wrap long lines" not in f.all and "The clock keeps" in f.all, "the chat, its menu shut")
    p.key("back")
    p.see("Inbox")
    time.sleep(2)
    if any("nterrupted" in json.dumps(r) for r in p.rig.said("scratch")[-6:]):
        raise Wrong("Back stopped the turn")
    p.go("Repaint the hands")
    p.until(lambda f: f.find("Stop"), "the turn, going on still", 10)
    p.press("Stop")
    _home(p)
    p.key("back")
    end = time.time() + 8 * rigs.longer()
    while p.app in p.sh("dumpsys window | grep mCurrentFocus"):
        if time.time() > end:
            raise Wrong("Back at the list doesn't leave the app")
        time.sleep(0.3)
    p.sh(f"am start -W -n {p.app}/.MainActivity")
    p.see("Inbox", 20)


def away(p):
    "What's written while the server is away stays, and goes once it's back, by itself or by one press, once"
    p.go("Repaint the hands")
    was = _answers(p)
    t = threading.Thread(target=p.rig.bounce, args=("server", 8 * rigs.longer()))
    t.start()
    try:
        p.press(p.box)
        p.type("written while away")
        _press_send(p)
        p.shot("phone-away.png")
    finally:
        t.join()
    time.sleep(6 * rigs.longer())
    if _in_box(p.until(lambda f: f.all and f, "anything on the screen"), "written while away"):
        _press_send(p)
    if (n := _on_host(p, "written while away", "user", 60, "the message")) != 1:
        raise Wrong(f"the host has it {n} times")
    p.until(lambda f: _answers(p) > was, "its answer", 40)


def again(p):
    "Closed and started again it's signed in still"
    p.again()
    p.see("Juniper", 20)


def _front(p): return tidy(p.sh("dumpsys window | grep mCurrentFocus"))


def _hers(p, s=12):
    """Baude in front again, from whatever Android put over it."""
    end = time.time() + s * rigs.longer()
    while p.app not in _front(p):
        if time.time() > end:
            raise Wrong(f"Baude isn't in front again: {_front(p)}")
        p.key("back")
        time.sleep(0.5)


def _held(p, at, *wants, **how):
    """Held still, and the menu that opens has these in it."""
    p.hold(at, **how)
    return p.until(lambda f: all(f.find(w) for w in wants) and f, f"a menu with {', '.join(wants)}")


def _away_menu(p, one):
    p.key("back")
    p.until(lambda f: f.all and not f.find(one), "the menu closed by Back")


def _web_link(p):
    """The link to a page in the last line of a message (a reader is told of the whole message, not of its links)."""
    f = p.until(lambda f: f.find("Read the log", kind="text"), "the message with links")
    # The last paragraph starts with the link, regardless of earlier line breaks.
    return f.rect.x + 36, f.rect.bottom - 12


def motion(p):
    """Finger-to-screen travel and glide at 120 Hz in a private API 35 emulator."""
    if GOING is None or not os.environ.get("BAUDE_BUTTER"):
        raise Wrong("motion needs its own emulator and BAUDE_BUTTER=1")
    from motion.run import probe
    sign_in(p)
    probe(p, SDK, "blood", home=True)
    p.go("Harbour text")
    probe(p, SDK, "blood")
    if os.environ.get("MOTION_KOTLIN"):
        result = run(ADB, "-s", p.serial, "install", "-r", os.environ["MOTION_KOTLIN"])
        if result.returncode:
            raise Wrong(result.stderr)
        k = Phone(p.rig, p.serial, sign_in=False)
        with kotlin_host(k):
            probe(k, SDK, "kotlin", home=True)
            k.sh("input tap 353 810; sleep .4; input text Harbour%stext; sleep .4; input keyevent BACK")
            hit = k.until(lambda f: next((c for c in f.lines if tidy(c.text) == "Harbour text" and c.rect.cy*k.dp > 950), None), "Harbour text result")
            k.press((hit.rect.cx, hit.rect.cy))
            k.see("Harbour study")
            probe(k, SDK, "kotlin")


def butterbench(p):
    "Scroll the made-up chats on the display clock, with a BUTTERBENCH=1 trial"
    import butterbench as b
    sign_in(p)
    for kind in b.kinds():
        if kind == "list":
            p.see("Juniper",30)
            time.sleep(2)
        else:
            p.go("Harbour "+kind)
        if kind not in ("text","list"):
            p.press("Show more")
            time.sleep(.8)
            p.shot(f"butter-open-{kind}.png")
        for lap,profile in b.trials():
            path = b.start("phone", kind, profile, lap)
            p.sh("run-as baude.blood rm -f files/butterbench.csv")
            since = p.sh("date +%s.%3N").strip()
            profile, update = b.playing(p.rig,kind,profile)
            p.sh(f"am start -W -n baude.blood/.MainActivity --es butterbench {profile}")
            end = time.time() + 30
            time.sleep(1)
            display = p.sh("dumpsys display | grep -m1 DisplayDeviceInfo")
            path.with_suffix(".display").write_text(display)
            while True:
                time.sleep(0.5)
                if p.sh("run-as baude.blood test -s files/butterbench.csv && echo ready").strip()=="ready":
                    break
                if time.time() >= end:
                    raise Wrong("No CSV. Build with BUTTERBENCH=1 sh android/build.sh")
            csv = p.sh("run-as baude.blood cat files/butterbench.csv")
            if update: update.result(timeout=10)
            b.finish(path, csv)
            path.with_suffix(".players").write_text(p.sh(f"logcat -d -T {since} -b main -s ButterBench:I"))
            path.with_suffix(".memory").write_text(p.sh("dumpsys meminfo baude.blood"))
        p.shot(f"butter-{kind}.png")
        p.again()


def drag_rows(p):
    "Capture rows moving under a finger, then drag the revealed thumb without releasing"
    import concurrent.futures
    sign_in(p)
    with concurrent.futures.ThreadPoolExecutor(1) as pool:
        drag = pool.submit(p.sh, f"input swipe {p.px(95, 571)} {p.px(95, 254)} 2400")
        time.sleep(1.5)
        p.shot("rows-moving.png")
        drag.result()
    p.shot("rows-still.png")
    p.again()


def drag_thumb(p):
    "A held chat scrollbar follows a finger all the way up the screen"
    sign_in(p)
    p.go("Harbour text")
    p.box
    time.sleep(1)
    p.sh(f"input swipe {p.px(100, 240)} {p.px(100, 400)} 500")
    x = p.wide - 13
    offsets = []
    p.sh(f"input motionevent DOWN {p.px(x, 595)}")
    try:
        for y in [595, 380, 240]:
            p.sh(f"input motionevent MOVE {p.px(x, y)}")
            time.sleep(.3)
            shot = p.shot(f"thumb-{y}.png")
            # At the held x the grey thumb is contiguous against white.
            # Measure the grab offset, including on the way past new rows.
            column = subprocess.check_output(["ffmpeg", "-loglevel", "error", "-i", str(shot),
                "-vf", f"format=gray,crop=1:ih:{round(x*p.dp)}:0", "-f", "rawvideo", "-"])
            at = round(y*p.dp)
            if at >= len(column) or column[at] >= 190:
                raise Wrong(f"No thumb at the finger at {at}px")
            top = at
            while top and column[top-1] < 190:
                top -= 1
            offsets.append(at-top)
        if max(offsets)-min(offsets) > 2:
            raise Wrong(f"Thumb moved under the finger: {offsets}px")
        print(f"          finger from top of thumb {offsets}px")
    finally:
        p.sh(f"input motionevent UP {p.px(x, 240)}")


def scroll_rate(p):
    "On a high-refresh AVD the UI surface requests full rate during a drag and releases it afterwards"
    import concurrent.futures
    sign_in(p)

    print(p.sh("dumpsys SurfaceFlinger | grep -m1 '^GLES:'")[:220],flush=True)

    def usage():
        value = subprocess.check_output(["ps","-o","time=","-p",str(GOING.pid)],text=True)
        return sum(float(field)*60**i for i,field in enumerate(reversed(value.strip().split(":"))))

    def sample():
        info = p.sh("dumpsys display | grep -m1 DisplayDeviceInfo; dumpsys SurfaceFlinger | grep 'SurfaceView.*baude.blood.*requestedFrameRate'")
        hz = re.search(r"renderFrameRate ([0-9.]+)", info)
        modes = re.findall(r"fps=([0-9.]+)", info.splitlines()[0])
        if not hz or not modes:
            raise Wrong("No refresh rate in dumpsys display")
        return float(hz[1]), max(map(float, modes)), "requestedFrameRate" in info

    with concurrent.futures.ThreadPoolExecutor(1) as pool:
        before, began = usage(), time.monotonic()
        drag = pool.submit(p.sh, f"input swipe {p.px(100, 560)} {p.px(100, 190)} 3200")
        time.sleep(1.5)
        moving, peak, voted = sample()
        drag.result()
        print(f"Emulator CPU {100*(usage()-before)/(time.monotonic()-began):.1f}%",flush=True)
    time.sleep(2)
    idle, _, held = sample()
    p.again()
    print(f"          peak {peak:.1f} Hz, moving {moving:.1f} Hz, idle {idle:.1f} Hz")
    if peak > 61 and (moving + 1 < peak or not voted or held):
        raise Wrong(f"surface vote during scroll {voted}, after {held}, moving {moving} of {peak} Hz")


def every(p):
    "The list shows every chat of a group, however many, with nothing to press for more"
    was, seen = None, {}
    for _ in range(40):
        f = p.until(lambda f: f.find("Inbox") and f, "the list")
        short = next((l.text for l in f.lines if re.fullmatch(r"(Show )?\d+ more|Show more", tidy(l.text))), None)
        if short:
            raise Wrong(f"the list is cut short: {short!r}")
        if f.all == was:
            break
        was = f.all
        seen.update((tidy(l.text), 1) for l in f.lines)
        p.sh(f"input swipe {p.px(40, 640)} {p.px(40, 330)} 900")
        time.sleep(0.5)
    print(f"          {len(seen)} different lines down the list", flush=True)
    p.shot("phone-every.png")


def find(p):
    "Find in chat is in a chat's menu: what's typed there is counted in the chat"
    p.go("Repaint the hands")
    p.press("=Menu")
    p.press("Find in chat")
    p.until(lambda f: any(c.role == "field" and "ind in chat" in (c.name or "") + (c.value or "") for c in f.controls) or f.find("No matches"), "the find bar")
    _keyboard(p, True, "Find did not open the keyboard")
    # "hands" is in the title only. Search the body.
    p.type("the")
    p.until(lambda f: re.search(r"\d+ (of|/) \d+", f.all), "how many there are")
    p.shot("phone-find.png")
    _back_from_typing(p, "Find")


def _back_from_typing(p, where):
    p.key("back")
    _keyboard(p, False, f"Back left the keyboard up in {where}")
    time.sleep(.8)
    if _up(p):
        raise Wrong(f"the keyboard came back in {where}")


def rename_keys(p):
    "Rename offers the keyboard once, and stays open without it after Back"
    p.hold(p.until(lambda f: f.find("Water the seedlings"), "a chat's row"))
    p.press("Rename")
    p.see("=Cancel")
    _keyboard(p, True, "Rename did not open the keyboard")
    p.shot("phone-rename-keys.png")
    _back_from_typing(p, "Rename")
    p.see("=Cancel")
    p.key("back")
    p.see("Inbox")
    if _up(p):
        raise Wrong("the keyboard came back on closing Rename")


def folder(p):
    "Open folder lists the host's folders, a pressed one's own in it"
    p.press("Open folder")
    p.until(lambda f: f.find("projects"), "the host's folders")
    p.shot("phone-folder.png")
    p.press("projects")
    p.until(lambda f: f.find("clock"), "what's in projects")
    p.key("back")


def held(p):
    "A finger held on a chat, a Bot or a chat's words opens its menu, and Back closes it"
    f = p.until(lambda f: f.find("Inbox") and f.find("Juniper") and f, "the list")
    bot = f.find("Juniper")
    _held(p, (bot.rect.cx, bot.rect.cy), "Archive")
    p.shot("phone-held-bot.png")
    _away_menu(p, "Archive")
    row = p.until(lambda f: f.find("Order bulbs for spring"), "a chat's row")
    _held(p, (row.rect.cx, row.rect.cy), "Archive", "Rename")
    p.shot("phone-held-row.png")
    _away_menu(p, "Archive")
    if not p.now.find("Inbox"):
        raise Wrong("held, it was opened too")


def held_box(p):
    "Held, the message box's menu is over the finger, its foot's left at it, with the keyboard there; Select All takes the words, and held again they can be copied"
    p.go("Repaint the hands")
    p.press(p.box)
    p.sh("input text lanterns%sby%sthe%sdoor")
    p.until(lambda f: _in_box(f, "lanterns by the door"), "what's typed")
    time.sleep(1)
    r = p.box
    x, y = 90, getattr(r, "rect", r).cy
    def over(name):
        f = _held(p, (x, y), "Copy", "Select All", "Paste")
        p.shot(f"phone-held-box-{name}.png")
        rows = [f.find(w).rect for w in ("Cut", "Copy", "Paste", "Select All")]
        foot, left = max(r.bottom for r in rows), min(r.x for r in rows)
        if not y - 40 <= foot <= y - 8:
            raise Wrong(f"held at {y:.0f}, its menu ends at {foot:.0f}")
        if not x - 4 <= left <= x + 16:
            raise Wrong(f"held at {x:.0f} across, its menu begins at {left:.0f}")
    over("word")
    p.press("Select All")
    time.sleep(1)
    over("all")
    key_up = lambda: "mInputShown=true" in p.sh("dumpsys input_method")
    if not key_up():
        raise Wrong("the keyboard went as the menu opened")
    # (typed on, the menu goes and the box has it, in place of what was picked)
    p.sh("input text oars")
    p.until(lambda f: _in_box(f, "oars") and not f.find("Select All"), "what's typed over a menu, in the box")
    if p.box.value != "oars" or not key_up():
        raise Wrong(f"the box has {p.box.value!r}, the keyboard {'is' if key_up() else 'has gone'}")
    p.hold((x, y))
    p.until(lambda f: f.find("Select All"), "the menu")
    p.press("Select All")
    time.sleep(1)
    p.hold((x, y))
    p.press("=Cut")
    p.until(lambda f: not _in_box(f, "oars"), "an empty box")


def copy(p):
    "Words held are taken, more of them as the finger moves, and Copy puts them on the phone's clipboard"
    p.go("Repaint the hands")
    p.box
    _send(p, "lanterns")
    _on_host(p, "lanterns", "user", 20, "the message")
    said = p.until(lambda f: next((l for l in f.lines if tidy(l.text) == "lanterns"), None), "the message in the chat")
    p.until(lambda f: not f.find("Stop"), "the end of the answer", 20)
    time.sleep(2)                               # (the words move as the answer comes)
    said = p.until(lambda f: next((l for l in f.lines if tidy(l.text) == "lanterns"), None), "the message, lying still")
    _held(p, (p.wide - 50, said.rect.cy), "Copy", "Select All")
    p.shot("phone-held-words.png")
    p.press("Copy")
    time.sleep(8)                               # (Android's own chip about the clipboard lies over the box)
    p.hold(p.box)
    p.until(lambda f: f.find("Paste"), "Android's own Paste over the box")
    p.press("Paste")
    p.until(lambda f: _in_box(f, "lanterns"), "what was copied, in the box")
    p.shot("phone-pasted.png")


def copy_links(p):
    "A chat copied whole and pasted in the box keeps where its links lead"
    p.go("Order bulbs for spring")
    p.box
    _send(p, "SAY See [the rota](https://example.com/rota) first.")
    line = lambda f: next((l for l in reversed(f.lines) if tidy(l.text).startswith("See the rota")), None)
    p.until(line, "the reply", 20)
    p.until(lambda f: not f.find("Stop"), "the end of the answer", 20)
    time.sleep(2)
    for one in ("Select All", "Copy"):
        said = p.until(line, "the reply, lying still")
        _held(p, (p.wide - 50, said.rect.cy), "Copy", "Select All")
        p.press(one)
        time.sleep(1)
    time.sleep(8)                               # (Android's own chip about the clipboard lies over the box)
    p.hold(p.box)
    p.until(lambda f: f.find("Paste"), "the box's menu")
    p.press("Paste")
    p.until(lambda f: _in_box(f, "[the rota](https://example.com/rota)"), "the link, in the box")
    p.shot("phone-pasted-links.png")


def link(p):
    "A link pressed opens in the phone's browser, and its menu copies it"
    p.go("Files by their names")
    p.box
    p.press(_web_link(p))
    end = time.time() + 15 * rigs.longer()
    while p.app in _front(p):
        if time.time() > end:
            p.shot("phone-link.png")
            raise Wrong(f"nothing opened: {_front(p)}")
        time.sleep(0.5)
    _hers(p)
    _held(p, _web_link(p), "Copy Link")
    p.shot("phone-held-link.png")


def _push(p, **files):
    """Files on the phone, in its Downloads, by their names there."""
    for name, data in files.items():
        name = name.replace("_", "-").replace("--", ".")
        p.rig.root.joinpath(name).write_bytes(data)
        p.adb("push", str(p.rig.root / name), "/sdcard/Download/" + name)
    p.sh("content call --uri content://media --method scan_volume --arg external_primary")


def _attach(p, *names):
    for name in names:
        _plus(p, "File")
        p.until(lambda f: p.app not in _front(p), "Android's picker")
        try:
            p.until(lambda f: f.find(name), name, 6)
        except Wrong:                           # (it opens where it was last, or at Recent; Downloads is in its drawer)
            p.press("Show roots")
            p.press("Downloads")
        p.shot("phone-picker.png")
        p.press(name)
        p.until(lambda f: p.app in _front(p) and f.all, "Baude again")


def _colourful(p, x0, y0, x1, y1):
    """How many pixels in that part of the screen (in its points) have colour, not grey: a picture, not words or icons."""
    raw = subprocess.run([ADB, "-s", p.serial, "exec-out", "screencap"], capture_output=True, env=p.env).stdout
    w, h, at = int.from_bytes(raw[:4], "little"), int.from_bytes(raw[4:8], "little"), 16
    k = w / p.wide
    n = 0
    for y in range(max(0, int(y0 * k)), min(h, int(y1 * k)), 2):
        for x in range(max(0, int(x0 * k)), min(w, int(x1 * k)), 2):
            r, g, b = raw[at + (y * w + x) * 4: at + (y * w + x) * 4 + 3]
            n += max(r, g, b) - min(r, g, b) > 40
    return n


def _where(p, colour):
    """The middle of what's that colour on the screen, or None."""
    raw = subprocess.run([ADB, "-s", p.serial, "exec-out", "screencap"], capture_output=True, env=p.env).stdout
    w, h, at = int.from_bytes(raw[:4], "little"), int.from_bytes(raw[4:8], "little"), 16
    hits = [(x, y) for y in range(0, h, 8) for x in range(0, w, 8) if all(abs(raw[at + (y * w + x) * 4 + c] - colour[c]) < 12 for c in range(3))]
    if len(hits) < 40:
        return None
    x, y = hits[len(hits) // 2]
    return x * p.wide / w, y * p.wide / w


def attach(p):
    "A picture and a file are attached with Android's picker, seen on the box, and sent"
    _push(p, lamp_room__png=rigs.png(4000, 3000, (90, 140, 200)), oil__txt=b"The oil is in the cellar.\r\n", lamp__pdf=b"%PDF-1.4\n%%EOF")
    p.go("Repaint the hands")
    p.press(p.box)
    p.type("look at these")                     # (first: a file of words is put in at the caret)
    _attach(p, "lamp-room.png", "oil.txt", "lamp.pdf")
    p.until(lambda f: f.find("oil.txt"), "the file on the box")
    p.shot("phone-attached.png")
    _press_send(p)
    _on_host(p, "look at these", "user", 20, "the message")
    row = next(json.dumps(r) for r in p.rig.said("scratch") if "look at these" in json.dumps(r) and r.get("type") == "user")
    lacks = [w for w in ("image/", "oil in the cellar" if "oil in the cellar" in row else "The oil is in the cellar") if w not in row]
    if lacks:
        raise Wrong(f"its host has it without {lacks}: {row[:300]}")
    p.shot("phone-attached-sent.png")
    if os.getenv("BAUDE_DAEMON"):
        blocks = json.loads(row)["message"]["content"]
        paths = re.findall(r"<path>([^<]+)</path>", row)
        if len(paths) != 2 or sum(b["type"] == "image" for b in blocks) != 1 or sum(b["type"] == "document" for b in blocks) != 1:
            raise Wrong("expected one inline image and one file in the agent's input")
        path = pathlib.Path(next(v for v in paths if v.endswith("lamp-room.png")))
        if p.rig.root.resolve() not in path.resolve().parents or path.name != "lamp-room.png":
            raise Wrong("wrong original path")
        phone = p.sh("sha256sum /sdcard/Download/lamp-room.png").split()[0]
        if hashlib.sha256(path.read_bytes()).hexdigest() != phone:
            raise Wrong("host and phone photos differ")
        if "baude-original" in p.now.all or any(path in p.now.all for path in paths):
            raise Wrong("file path visible in chat")
        print("          original", path.name, phone)
        for name in ("lamp.pdf", "oil.txt"):
            file = path.parent / name
            if str(file) not in row or file.read_bytes() != (p.rig.root / name).read_bytes():
                raise Wrong("missing or changed " + name)
        p.adb("root")
        p.adb("wait-for-device")
        point = _where(p, (90, 140, 200))
        if not point:
            raise Wrong("missing picture in chat")
        p.press(point)
        p.see("Close")
        p.shot("phone-original-large.png")
        p.press("=Open")
        given = f"/data/data/{p.app}/cache/copied/given.png"
        _till(lambda: p.sh(f"sha256sum {given} 2>/dev/null").split()[:1] == [phone], "opened a preview", 15)
        _hers(p)


PLUS = "Attach: Gallery, Photo, Video or File"   # (the box's + on a phone)


def _plus(p, which):
    """The box's + on a phone, and one of its menu: Gallery, Photo, Video or File."""
    p.press(PLUS)
    p.until(lambda f: f.find("Gallery") and f.find("Photo") and f.find("Video") and f.find("File"), "the + menu")
    p.shot("phone-plus-menu.png")
    p.press(which)


def _camera_up(p):
    p.until(lambda f: p.app not in _front(p) and (f.find("Shutter") or f.find("Shutter button")), "the camera, in front", 30)


def _shutter(p):
    p.press(next(n for n in ("Shutter", "Shutter button") if p.now.find(n)))


def _camera_done(p):
    p.until(lambda f: f.find("Done") or f.find("OK"), "the camera's review", 20)
    p.shot("phone-camera-review.png")
    p.press("Done" if p.now.find("Done") else "OK")


def camera(p):
    "+ on the phone offers Gallery, Photo, Video and File; a photo and a video taken by the phone's camera go in the box they were taken for, and with the message"
    p.go("Repaint the hands")
    p.press(p.box)
    p.type("screw loose")
    _plus(p, "Photo")
    _camera_up(p)
    p.shot("phone-camera.png")
    _shutter(p)
    _camera_done(p)
    p.until(lambda f: p.app in _front(p) and re.search(r"Remove photo-\d{8}-\d{6}\.jpg", f.all), "the photo on the box", 20)
    p.until(lambda f: _in_box(f, "screw loose"), "the words still in the box")
    p.shot("phone-camera-photo.png")
    _plus(p, "Video")
    _camera_up(p)
    _shutter(p)
    time.sleep(3)
    _shutter(p)
    _camera_done(p)
    p.until(lambda f: p.app in _front(p) and re.search(r"Remove video-\d{8}-\d{6}\.mp4", f.all), "the video on the box", 20)
    p.shot("phone-camera-video.png")
    cross = next(c for c in p.now.controls if re.match(r"Remove video-", c.name or "")).rect
    photo = next(c for c in p.now.controls if re.match(r"Remove photo-", c.name or "")).rect      # (its chip is left of the video's)
    if _colourful(p, photo.x + photo.w + 2, cross.cy - 18, cross.x, cross.cy + 18) < 60:
        raise Wrong("the video's chip has no picture of it")
    _press_send(p)
    _on_host(p, "screw loose", "user", 60, "the message with its photo and video")
    row = next(json.dumps(r) for r in p.rig.said("scratch") if "screw loose" in json.dumps(r) and r.get("type") == "user")
    if "image/jpeg" not in row:
        raise Wrong(f"the photo didn't go as a picture: {row[:300]}")
    video = re.search(r"Attached file: \[(video-[\d-]+\.mp4)\]\(<([^>]+)>\)", row)
    if not video or not pathlib.Path(video[2]).is_file() or pathlib.Path(video[2]).stat().st_size < 10000:
        raise Wrong(f"the video isn't on the host: {[b.get('text', b.get('type')) for b in json.loads(row)['message']['content']]}"[:1500])
    print("          video on the host,", pathlib.Path(video[2]).stat().st_size, "bytes")
    if os.getenv("BAUDE_DAEMON"):
        blocks = json.loads(row)["message"]["content"]
        film = next((b["text"] for b in blocks if b.get("type") == "text" and b["text"].startswith("<baude-film")), "")
        frames = sum(b.get("type") == "image" for b in blocks) - 1
        if not film or frames < 2 or video[2] not in film or "<baude-frame>0:0" not in row:
            raise Wrong(f"the agent didn't get frames of the video with their times and its path: {film[:400]!r}, {frames} frames")
        print("          the agent got", frames, "frames:", film.splitlines()[1][:160])
        p.until(lambda f: "screw loose" in f.all and not _in_box(f, "screw loose"), "the message in the chat")
        time.sleep(3)
        p.shot("phone-camera-sent.png")
        if "<baude-f" in p.now.all:
            raise Wrong("what the agent got of the video shows in the chat")


def camera_killed(p):
    "Android ends the app while the camera's in front: the photo still comes to the box it was taken for, and what was written there stays"
    p.go("Repaint the hands")
    p.press(p.box)
    p.type("the left wheel")
    time.sleep(3)                               # (the draft's kept on the disk)
    _plus(p, "Photo")
    _camera_up(p)
    time.sleep(4)                               # (the app is stopped and its state kept, as it is long before Android wants its memory)
    p.adb("root")                               # (as Android's own does when it wants the memory: the app's activity is kept, its process isn't)
    p.adb("wait-for-device")
    p.sh(f"kill -9 $(pidof {p.app})")
    _till(lambda: not p.sh(f"pidof {p.app}").strip(), "Android ending the app behind the camera", 10)
    p.shot("phone-camera-killed-before.png")
    print("          tasks:", tidy(p.sh("dumpsys activity activities | grep -E 'Task\\{|ActivityRecord' | head -12"))[:900])
    p.sh("logcat -c")
    _shutter(p)
    _camera_done(p)
    time.sleep(3)
    print("          after:", tidy(p.sh("logcat -d | grep -E 'ActivityTaskManager|ActivityManager' | grep -iE 'baude|camera2|remov|Start proc|died' | tail -15"))[:1500])
    p.until(lambda f: p.app in _front(p) and re.search(r"Remove photo-\d{8}-\d{6}\.jpg", f.all), "the photo on the box after the app was ended", 40)
    p.until(lambda f: _in_box(f, "the left wheel") and "Repaint the hands" in f.all, "the chat it was taken for, with its words", 20)
    p.shot("phone-camera-killed.png")


def gallery(p):
    "Gallery opens Android's photo picker, a dozen photos and videos are taken from it at once, with no leave to read storage asked for"
    _push(p, **{f"bolt_{n}__png": rigs.png(800 + n, 600, (30, 160, 10 * n)) for n in range(12)})
    p.go("Repaint the hands")
    p.press(p.box)
    p.type("a dozen photos")
    _plus(p, "Gallery")
    p.until(lambda f: p.app not in _front(p) and (f.find("Photos") or f.find("Albums")), "Android's photo picker", 20)
    p.shot("phone-gallery.png")
    pics = [c for c in p.now.controls if re.search(r"^Photo taken", c.name or "")]
    if len(pics) < 12:
        raise Wrong(f"the picker hasn't the dozen photos: {p.now.all[:400]}")
    for c in pics[:9]:
        p.press((c.rect.cx, c.rect.cy))
    # (the picker's own bar lies over the row after those)
    w, h = p.now.size
    p.shot("phone-gallery-nine.png")
    x, y = pics[4].rect.cx, pics[4].rect.cy
    p.sh(f"input swipe {p.px(x, y)} {p.px(x, max(y - 300, 60))} 700")
    p.rest(1.5)
    p.shot("phone-gallery-more.png")
    tiles = lambda f: [c for c in f.controls if re.search(r"^Photo taken", c.name or "")]
    add = p.until(lambda f: f.find("Add (9)"), "nine chosen").rect
    pics = p.until(lambda f: len(tiles(f)) >= 12 and tiles(f)[-1].rect.cy < add.y and tiles(f), "the last photos over the picker's bar")
    for c in pics[-3:]:
        p.press((c.rect.cx, c.rect.cy))
    add = p.until(lambda f: next((n for n in ("Add (12)", "Add") if f.find(n)), None), "the picker's Add")
    p.press(add)
    # (the picker names what it gives by its number, not as it was called)
    p.until(lambda f: p.app in _front(p) and len(set(re.findall(r"Remove \S+\.png", f.all))) >= 9, "the photos on the box", 40)
    p.rest(2)
    p.shot("phone-gallery-attached.png")
    _press_send(p)
    _on_host(p, "a dozen photos", "user", 60, "the message with its photos")
    row = next(r for r in p.rig.said("scratch") if "a dozen photos" in json.dumps(r) and r.get("type") == "user")
    went = sum(x.get("type") == "image" for x in row["message"]["content"])
    if went < 12:                               # (a photo an earlier part left on that box goes too)
        raise Wrong(f"{went} of 12 photos went")
    if "android.permission.READ_MEDIA_IMAGES" in p.sh(f"dumpsys package {p.app} | grep -i permission"):
        raise Wrong("the app asks for leave to read the phone's photos")


def _said_anywhere(p, text, s, what):
    """The first user row with `text` in any chat its host keeps (Meta's chat has no name of the rig's)."""
    end = time.time() + s * rigs.longer()
    while True:
        for f in [*(p.rig.root / "claude/projects").glob("*/*.jsonl"), *(p.rig.root / "attic/claude/projects").glob("*/*.jsonl")]:
            for x in f.read_text().splitlines():
                if text in x and '"type": "user"' in x.replace('"type":"user"', '"type": "user"'):
                    return json.loads(x)
        if time.time() > end:
            raise Wrong(f"{what} never came")
        time.sleep(0.5)


def _photo_taken(p, killed=False):
    """+, Photo, and the camera's shutter: Android ends the app behind the camera first, where `killed`."""
    _plus(p, "Photo")
    _camera_up(p)
    if killed:
        time.sleep(4)                           # (the app is stopped and its state kept)
        p.adb("root")
        p.adb("wait-for-device")
        p.sh(f"kill -9 $(pidof {p.app})")
        _till(lambda: not p.sh(f"pidof {p.app}").strip(), "Android ending the app behind the camera", 10)
    _shutter(p)
    _camera_done(p)
    p.until(lambda f: p.app in _front(p) and re.search(r"Remove photo-\d{8}-\d{6}\.jpg", f.all), "the photo on the box" + (" after the app was ended" if killed else ""), 40)


def _meta_open(p):
    p.press("Meta shell")
    p.until(lambda f: f.find("Ask Meta") and _up(p), "Meta's input with its keyboard")


def meta_camera(p):
    "Meta's box on the phone has the same + menu: a photo taken from it is on its box, and goes to Meta with what's said"
    _meta_open(p)
    p.type("what bolt is this")
    _photo_taken(p)
    p.until(lambda f: any("what bolt is this" in (c.value or "") for c in f.controls if c.role == "field"), "the words still in Meta's box")
    p.shot("phone-meta-photo.png")
    _press_send(p)
    row = _said_anywhere(p, "what bolt is this", 60, "Meta's message with its photo")
    if not any(b.get("type") == "image" for b in row["message"]["content"] if isinstance(b, dict)):
        raise Wrong(f"the photo didn't go to Meta as a picture: {json.dumps(row)[:300]}")


def meta_camera_killed(p):
    "Android ends the app while the camera's in front of Meta's box: the photo comes back to Meta's box"
    _meta_open(p)
    p.type("the stripped thread")
    p.key("back")
    _photo_taken(p, killed=True)
    p.until(lambda f: re.search(r"Remove photo-\d{8}-\d{6}\.jpg", f.all) and _in_box(f, "the stripped thread"), "Meta, with the photo and the words on its box", 20)
    p.shot("phone-meta-killed.png")


def _ask_open(p, title):
    h = p.rig.host("workshop")
    with contextlib.closing(h):
        with h.as_(p.rig.ids["scratch"]) as own:
            own.ask("inbox_raise", session=p.rig.ids["scratch"], title=title, body="Send a picture of it.", buttons=[{"label": "Later"}])
    p.press("Inbox")
    p.press(title)
    p.until(lambda f: f.find(title) and f.find("Later") and f.find(PLUS), "the ask, its box with a +")


def inbox_camera(p):
    "An ask's box in the Inbox has the same + menu on the phone: a photo taken from it is on that box, and goes with the reply"
    _ask_open(p, "Which hinge squeaks?")
    _photo_taken(p)
    p.until(lambda f: f.find("Which hinge squeaks?"), "the ask again")
    p.shot("phone-inbox-photo.png")
    box = next(c for c in p.now.controls if c.role == "field")
    p.press((box.rect.cx, box.rect.cy))
    p.type("the top one")
    p.press(p.until(lambda f: next((c for c in f.controls if (c.name or "").startswith("Send to")), None), "the reply's Send"))
    row = _said_anywhere(p, "the top one", 60, "the reply with its photo")
    if not any(b.get("type") == "image" for b in row["message"]["content"] if isinstance(b, dict)):
        raise Wrong(f"the photo didn't go with the reply: {json.dumps(row)[:300]}")


def inbox_camera_killed(p):
    "Android ends the app while the camera's in front of an ask's box: the photo comes back to that ask's box"
    _ask_open(p, "Which latch sticks?")
    _photo_taken(p, killed=True)
    p.until(lambda f: f.find("Which latch sticks?"), "the ask, with the photo on its box", 30)
    p.shot("phone-inbox-killed.png")


def _new_shot(p, which, killed=False):
    """New session, then +, then Photo or Video, as in any chat."""
    p.until(lambda f: f.find("Inbox") and f.find("New session"), "the list")
    if p.now.find("New session from the camera: Photo or Video"):
        raise Wrong("a camera button beside New session")
    p.shot("phone-new-camera-menu.png")
    p.press("New session")
    p.until(lambda f: any(c.role == "field" for c in f.controls), "the new session's box")
    _plus(p, which)
    _camera_up(p)
    if killed:
        time.sleep(4)
        p.adb("root")
        p.adb("wait-for-device")
        p.sh(f"kill -9 $(pidof {p.app})")
        _till(lambda: not p.sh(f"pidof {p.app}").strip(), "Android ending the app behind the camera", 10)
    _shutter(p)
    if which == "Video":
        time.sleep(3)
        _shutter(p)
    _camera_done(p)
    shot = r"photo-\d{8}-\d{6}\.jpg" if which == "Photo" else r"video-\d{8}-\d{6}\.mp4"
    p.until(lambda f: p.app in _front(p) and re.search("Remove " + shot, f.all), f"the {which.lower()} on a new session's box", 40)


def new_camera(p):
    "New session, then + and Photo: what's taken is on the new session's box, and goes with its first message"
    _new_shot(p, "Photo")
    p.shot("phone-new-camera.png")
    box = next(c for c in p.now.controls if c.role == "field")
    p.press((box.rect.cx, box.rect.cy))
    p.type("a new crack in the frame")
    _press_send(p)
    row = _said_anywhere(p, "a new crack in the frame", 60, "the new session's first message with its photo")
    if not any(b.get("type") == "image" for b in row["message"]["content"] if isinstance(b, dict)):
        raise Wrong(f"the photo didn't go with it: {json.dumps(row)[:300]}")


def new_camera_killed(p):
    "Android ends the app while the camera's in front for a new session: the video comes back to the new session's box"
    _new_shot(p, "Video", killed=True)
    p.shot("phone-new-camera-killed.png")
    box = next(c for c in p.now.controls if c.role == "field")
    p.press((box.rect.cx, box.rect.cy))
    p.type("the gate swings shut")
    _press_send(p)
    row = _said_anywhere(p, "the gate swings shut", 90, "the new session's first message with its video")
    if not re.search(r"Attached file: \[video-[\d-]+\.mp4\]", json.dumps(row)):
        raise Wrong(f"the video didn't go with it: {json.dumps(row)[:400]}")


def gallery_killed(p):
    "What's picked from the gallery is kept: Android ends the app before it's sent, and the photo and the video still go with the message"
    import side
    film = p.rig.root / "tide-film.mp4"
    subprocess.run([side.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=640x360:d=4:r=15", "-pix_fmt", "yuv420p", str(film)], check=True)
    p.adb("push", str(film), "/sdcard/Download/tide-film.mp4")
    _push(p, tide_chart__png=rigs.png(900, 600, (200, 120, 40)))
    p.go("Water the seedlings")
    p.press(p.box)
    p.type("the tide table")
    time.sleep(3)                               # (the draft's kept on the disk)
    _plus(p, "Gallery")
    p.until(lambda f: p.app not in _front(p) and (f.find("Photos") or f.find("Albums")), "Android's photo picker", 20)
    video = p.until(lambda f: next((c for c in f.controls if re.search(r"^Video taken", c.name or "")), None), "the video in the picker")
    p.press((video.rect.cx, video.rect.cy))
    photo = next(c for c in p.now.controls if re.search(r"^Photo taken", c.name or ""))
    p.press((photo.rect.cx, photo.rect.cy))
    p.press(p.until(lambda f: next((n for n in ("Add (2)", "Add") if f.find(n)), None), "the picker's Add"))
    p.until(lambda f: p.app in _front(p) and len(re.findall(r"Remove \S+\.(?:png|mp4)", f.all)) >= 2, "the photo and the video on the box", 40)
    p.shot("phone-gallery-kept-before.png")
    p.key("home")
    time.sleep(3)
    p.adb("root")
    p.adb("wait-for-device")
    p.sh(f"kill -9 $(pidof {p.app})")
    _till(lambda: not p.sh(f"pidof {p.app}").strip(), "Android ending the app", 10)
    p.sh(f"am start -W -n {p.app}/.MainActivity")
    p.until(lambda f: f.find("Inbox") or f.find(PLUS), "the app back", 30)
    if not p.now.find(PLUS):
        p.go("Water the seedlings")
    p.until(lambda f: len(re.findall(r"Remove \S+\.(?:png|mp4)", f.all)) >= 2 and _in_box(f, "the tide table"), "the photo, the video and the words still on the box", 30)
    p.shot("phone-gallery-kept.png")
    _press_send(p)
    row = _said_anywhere(p, "the tide table", 90, "the message with what was picked")
    text = json.dumps(row)
    film_at = re.search(r"Attached file: \[[^\]]+\.mp4\]\(<([^>]+)>\)", text)
    if "image/" not in text or not film_at or pathlib.Path(film_at[1]).stat().st_size != film.stat().st_size:
        raise Wrong(f"what was picked didn't all go, whole: {text[:500]}")


def restart_send(p):
    "Both Android kills during a pictured draft, a lost session start and after delivery leave one session and one message"
    import signal
    sign_in(p)
    p.adb("root")
    p.adb("wait-for-device")
    root = f"/data/data/{p.app}/files/kept"
    def index():
        return json.loads(p.sh(f"cat {root}/drafts.json 2>/dev/null") or "{}")

    def end(how):
        if how == "kill":
            p.key("home")
            time.sleep(3)
        p.sh(f"am {how} {p.app}")
        _till(lambda: not p.sh(f"pidof {p.app}").strip(), f"am {how} didn't end the app", 8)

    def launch():
        p.sh(f"am start -W -n {p.app}/.MainActivity")
        p.until(lambda f: f.find("Inbox") or f.find("New session") or f.find(PLUS), "the app back", 30)

    def rows(sid):
        return [r for r in p.rig.said(sid) if r.get("type") == "user" and words in json.dumps(r)]

    for n, how in enumerate(("kill", "force-stop")):
        words = f"road picture {n}"
        name = f"trip{n}.png"
        _push(p, **{f"trip{n}__png": rigs.png(420, 300, (42, 133, 170 + n))})
        if not p.now.find("Inbox"): _home(p)
        if "Workshop" not in _host_pick(p).text:
            p.press(_host_pick(p))
            p.press("=Workshop")
        p.press("=New session")
        p.press(p.box)
        p.type(words)
        _attach(p, name)

        def draft():
            return next((d for d in index().get("drafts", []) if d.get("text") == words and d.get("files")), None)
        d = _till(draft, "no draft with its picture")
        if not d.get("target") or d["target"] == "phone": raise Wrong("the draft lacks its chosen host")
        ref = d["files"][0]["source"]["stored"]
        if not re.fullmatch("[a-zA-Z0-9_-]{43}", ref): raise Wrong("not a stored picture")
        part = f"{root}/draft-files/{ref}"
        stamp = p.sh(f"stat -c '%i %Y' {part}").strip()
        if not re.fullmatch(r"\d+ \d+", stamp): raise Wrong("missing picture on disk")
        p.press(f"Remove {name}")
        _till(lambda: p.sh(f"test ! -e {part} && echo gone").strip() == "gone", "removed picture still on disk")
        end(how)
        launch()
        if p.now.find("Inbox"): p.press("=New session")
        p.until(lambda f: _in_box(f, words) and not f.find(f"Remove {name}"), "the draft without the removed picture")
        _attach(p, name)
        _till(draft, "no draft after reattaching")
        stamp = p.sh(f"stat -c '%i %Y' {part}").strip()
        end(how)
        launch()
        if p.now.find("Inbox"): p.press("=New session")
        p.until(lambda f: _in_box(f, words) and (f.find(name) or f.find("Remove")), "words and picture restored", 20)
        p.see("Workshop", 30)
        # Freeze only this rig's server. The host can still be asked directly.
        pid, born = p.rig.d["pids"]["server"]
        if rigs.born(pid) != born: raise Wrong("the rig's server went away")
        os.kill(pid, signal.SIGSTOP)
        try:
            _press_send(p)
            pending = _till(lambda: next((m for m in index().get("unsent", []) if m.get("text") == words and m.get("opening")), None), "the pending start on disk", 10)
            if pending["host"] != d["target"]: raise Wrong("the restored draft changed host")
            if p.sh(f"stat -c '%i %Y' {part}").strip() != stamp: raise Wrong("the queue rewrote the picture")
            end(how)
        finally:
            os.kill(pid, signal.SIGCONT)

        # Ensure the session already exists, but its answer never reached the killed app.
        with contextlib.closing(p.rig.host()) as h:
            start = pending["opening"]
            sid = h.ask(**start)["session"]["id"]
            launch()
            _till(lambda: rows(sid), "the first message after restart", 60)
            _till(lambda: not any(m.get("id") == pending["id"] and not m.get("has") for m in index().get("unsent", [])), "host acknowledgement", 30)
            _till(lambda: p.sh(f"test ! -e {part} && echo gone").strip() == "gone", "sent picture still in draft storage", 30)
            end(how)
            launch()
            if not p.now.find("Inbox"): _home(p)
            p.see("Juniper", 30)
            matches = [i for i, c in h.chats().items() if c.get("start_key") == start["start_key"]]
            sent = rows(sid)
            if matches != [sid] or len(sent) != 1 or "image/" not in json.dumps(sent[0]):
                raise Wrong(f"{how}: sessions {matches}, {len(sent)} messages, expected one with its picture")


def halfway(p):
    "A file on a chat's box, and what's written for a new session, are there once Android has closed the app"
    _push(p, lamp_room__png=rigs.png(4000, 3000, (90, 140, 200)))
    p.go("Repaint the hands")
    p.press(p.box)
    p.type("half a thought")
    _attach(p, "lamp-room.png")
    p.until(lambda f: f.find("lamp-room.png") or f.find("Remove"), "the picture on the box")
    p.shot("phone-halfway-chat.png")
    p.again()
    p.press("New session")
    p.press(p.until(lambda f: next((c for c in f.controls if c.role == "field"), None), "a new session's box"))
    p.type("a new one half written")
    time.sleep(1.5)
    p.shot("phone-halfway-new.png")
    p.key("home")
    time.sleep(1.5)
    p.sh(f"am kill {p.app}")
    p.sh(f"am start -W -n {p.app}/.MainActivity")
    time.sleep(4)
    p.shot("phone-halfway-back.png")
    wrong = []
    if p.until(lambda f: f.find("Inbox") or "a new one half written" in f.all, "the app back"):
        if "a new one half written" not in p.now.all:
            p.press("New session")              # (it opens on the list: a new session is no chat to come back to)
    try:
        p.until(lambda f: "a new one half written" in f.all, "the new session's words", 15)
        p.shot("phone-halfway-words.png")
    except Wrong as e:
        wrong.append(str(e)[:250])
    p.again()
    p.go("Repaint the hands")
    p.box
    time.sleep(2)
    p.shot("phone-halfway-still.png")
    f = p.until(lambda f: f.all and f, "the chat")
    if "half a thought" not in f.all:
        wrong.append("the chat's words are gone")
    if not (f.find("lamp-room.png") or f.find("Remove")):
        wrong.append("its picture is gone: " + f.all[-300:])
    _keyboard(p, True, "Rename did not open the keyboard")
    _back_from_typing(p, "Rename")
    p.shot("phone-rows-selected.png")
    p.press("=Cancel")
    p.see("Inbox")
    if wrong:
        raise Wrong(" | ".join(wrong))


def pictures(p):
    "A picture opens, and a finger drawn across it brings the next or the one before, and stops at the ends"
    red, green = (200, 40, 40), (40, 150, 60)
    _push(p, red_lamp__png=rigs.png(640, 420, red), green_lamp__png=rigs.png(640, 420, green))
    p.go("Order bulbs for spring")
    p.press(p.box)
    p.type("two lamps")
    _attach(p, "red-lamp.png", "green-lamp.png")
    _press_send(p)
    p.until(lambda f: "two lamps" in f.all and not _in_box(f, "two lamps"), "the message")
    time.sleep(4)
    p.shot("phone-pictures.png")
    at = _where(p, red)
    if not at:
        raise Wrong("the red picture isn't in the chat")
    p.press(at)
    p.until(lambda f: f.find("Close"), "the picture, opened")
    p.shot("phone-picture-1.png")
    for i, (a, b, now, what) in enumerate(((300, 60, green, "the next"), (300, 60, green, "the last still"), (60, 300, red, "the first again")), 2):
        p.sh(f"input swipe {p.px(a, 420)} {p.px(b, 420)} 200")
        time.sleep(1.5)
        p.shot(f"phone-picture-{i}.png")
        if not _where(p, now):
            raise Wrong(f"drawn from {a} to {b}, it isn't {what}")
    p.key("back")
    p.until(lambda f: f.find("Message") or p.box, "the chat again")


def signs(p):
    "In the light look the clock and the battery are white over a picture opened large, and dark again once it's closed"
    violet = (120, 60, 190)
    def band():
        """The darkest and the lightest in the top of the screen, where the clock is."""
        raw = subprocess.run([ADB, "-s", p.serial, "exec-out", "screencap"], capture_output=True, env=p.env).stdout
        w, at = int.from_bytes(raw[:4], "little"), 16
        lights = [sum(raw[at + (y * w + x) * 4 + c] for c in range(3)) // 3 for y in range(int(8 * p.dp), int(20 * p.dp), 2) for x in range(int(8 * p.dp), int(100 * p.dp), 2)]
        return min(lights), max(lights)
    was = "yes" in p.sh("cmd uimode night")
    p.sh("cmd uimode night no")
    try:
        _push(p, dusk_lamp__png=rigs.png(640, 420, violet))
        p.go("Order bulbs for spring")
        p.press(p.box)
        p.type("one at dusk")
        _attach(p, "dusk-lamp.png")
        _press_send(p)
        p.until(lambda f: "one at dusk" in f.all and not _in_box(f, "one at dusk"), "the message")
        time.sleep(4)
        low, high = band()
        if high < 200 or low > 130:
            raise Wrong(f"the clock isn't dark on a light page to begin with: {low} to {high}")
        p.press(_where(p, violet) or (200, 400))
        p.until(lambda f: f.find("Close"), "the picture, opened")
        time.sleep(1)
        p.shot("phone-signs-open.png")
        low, high = band()
        if low > 60 or high < 180:
            raise Wrong(f"the clock can't be seen over the picture opened large: {low} to {high}")
        p.key("back")
        p.until(lambda f: f.find("Message") or p.box, "the chat again")
        time.sleep(1)
        low, high = band()
        if high < 200 or low > 130:
            raise Wrong(f"the clock stays white on the light page: {low} to {high}")
    finally:
        p.sh(f"cmd uimode night {'yes' if was else 'no'}")


def web_picture(p):
    "A picture a reply names on the web is fetched and drawn, not only linked; the web here is a folder of the test's own"
    blue = (40, 80, 200)
    at = p.rig.root / "lantern.png"
    at.write_bytes(rigs.png(480, 320, blue))
    there = f"/sdcard/Android/data/{p.app}/files/test-web"
    p.sh(f"mkdir -p {there}")
    p.adb("push", str(at), there + "/lantern.png")
    p.sh(f"chmod 777 {there}; chmod 666 {there}/lantern.png")   # (the shell's own, else, and not the app's to read)
    try:
        p.go("Order bulbs for spring")
        p.press(p.box)
        p.type("SAY ![A lantern](https://pictures.example/lantern.png)")
        _press_send(p)
        p.until(lambda f: _where(p, blue), "the picture from the web", 40)
        p.shot("phone-web-picture.png")
    finally:
        p.sh(f"rm -r {there}")


def queued_buttons(p):
    "A queued message's three buttons, long message or short, are as large as each other, evenly spaced, by its bubble and wholly on the screen; Edit puts it back"
    p.go("Repaint the hands")
    _send(p, "SLOW 900")
    said = {"short": "oil the hinge", "long": "count every boat in the harbour before the tide turns and write down which of them has a lamp lit at the stern"}
    names = ("Delete this queued", "Send now", "Edit: put this")
    for text in said.values():
        _send(p, text)
    time.sleep(2)
    for which, text in said.items():
        row = p.until(lambda f: f.find(" ".join(text.split()[:2])), "the queued message")
        p.press((p.wide - 45, row.rect.cy))     # (its row is as wide as the chat, its bubble at the right)
        p.until(lambda f: all(f.find(n) for n in names), f"the {which} one's three buttons", 8)
        time.sleep(0.5)
        p.shot(f"phone-queued-{which}.png")
        r = [p.now.find(n).rect for n in names]
        if r[0].x < 4 or any(abs(b.w - r[0].w) > 0.6 or abs(b.cy - r[0].cy) > 0.6 or b.w < 34 for b in r) or abs((r[1].cx - r[0].cx) - (r[2].cx - r[1].cx)) > 0.6 or r[1].cx - r[0].cx < r[0].w - 0.6:
            raise Wrong(f"the {which} one's buttons are at {[(b.x, b.cy, b.w, b.h) for b in r]}")
    p.press(names[2])
    p.until(lambda f: _in_box(f, said["long"]), "its words back in the box", 10)


def drawer(p):
    "The wrench asks for the keyboard once. Moving the drawer leaves the list and chat alone, and Back dismisses it."
    for home in (True, False):
        if not home:
            p.go("Juniper")
            p.box
        def ask():
            p.press("Meta shell")
            p.until(lambda f: f.find("Ask Meta") and _up(p), "Meta's input with its keyboard")
            return max((c.rect for c in p.frames[-1].controls if c.role == "field"), key=lambda r: r.cy)
        def slide(box, dy):
            p.sh(f"input swipe {p.px(85, box.cy)} {p.px(85, box.cy + dy)} 420")
        slide(ask(), 135)
        p.gone("Ask Meta")
        p.see("Meta shell")
        ask()
        p.key("back")
        p.until(lambda f: f.find("Ask Meta") and not _up(p), "the drawer without its keyboard")
        p.key("back")
        p.gone("Ask Meta")
        p.see("Inbox" if home else "Juniper")
        slide(ask(), -150)
        p.until(lambda f: f.find("Ask Meta") and not f.find("Meta shell"), "Meta in full")
        p.shot("phone-meta-full-" + ("list" if home else "chat") + ".png")
        p.again()
        p.see("Inbox")


def other_pane(p):
    "A chat opens below the list and the two swap and close from the active bar"
    p.press("=Menu")
    p.press("Open in Other Pane")
    p.press("Search chats")
    p.type("Juniper")
    row = p.until(lambda f: f.find("=Its browser") if f.find("Juniper") and f.find("Workshop") and not f.find("Terminal on") else None, "Juniper in the picker")
    p.press((row.rect.cx - 100, row.rect.cy))
    def both(f):
        names = [c.rect.cy for c in f.controls if c.name == "Juniper's browser on this phone"]
        return names and f.find("Inbox") and f
    f = p.until(both, "the bot and the list")
    y = f.find("Inbox").rect.cy
    p.press("=Menu")
    p.press("Swap Panes")
    p.until(lambda f: both(f) and f.find("Inbox").rect.cy > y + 100, "the list below the chat")
    p.shot("phone-other-pane.png")
    p.press("=Menu")
    p.press("Close Other Pane")
    p.gone("Inbox")
    p.see("Juniper's browser on this phone")


def menu(p):
    "A menu's rows are told apart by a screen reader, each pressed by its name; what's typed as a list opens is in its search"
    p.press("=Menu")
    p.until(lambda f: f.find("Kubernetes"), "the menu")
    p.shot("phone-menu-top.png")
    p.sh(f"input swipe {p.px(200, 480)} {p.px(200, 160)} 300")
    f = p.until(lambda f: f.find("Settings") and f, "the menu's rows")
    p.shot("phone-menu.png")
    long = [c.name for c in f.controls if "Settings" in (c.name or "") and "Changelog" in c.name]
    if long or not f.find("Changelog"):
        raise Wrong(f"the rows are read as one: {long[:1] or f.all[:300]}")
    p.press("Changelog")
    p.until(lambda f: not f.find("Settings") and f.find("Changelog"), "Changelog, opened by its row")
    p.shot("phone-menu-row.png")
    p.again()
    at = p.until(lambda f: f.find("Inbox") and f.find("=Attic"), "the host's button")
    lost = []
    for i in range(3):
        x, y = p.px(at.rect.cx, at.rect.cy).split()
        p.sh(f"input tap {x} {y}; input text zzq")
        time.sleep(1.5)
        p.shot(f"phone-menu-typed-{i + 1}.png")
        f = p.until(lambda f: f.all and f, "the list")
        if not any("zzq" in (c.value or "") or "zzq" in (c.name or "") for c in f.controls) and "zzq" not in f.all:
            lost.append(f.all[-200:])
        for _ in range(2):
            p.key("back")
            time.sleep(0.6)
        p.again()
        p.until(lambda f: f.find("Inbox"), "the list of chats")
    if lost:
        raise Wrong(f"letters were lost {len(lost)} times of 3: {lost[0]}")


def outlives(p):
    "What's set, and a message written while the server is away, are there once Android has closed the app; the message goes once"
    p.press("=Menu")
    was_on = p.until(lambda f: (c := f.find("Full-width text")) and c, "the menu").on
    p.press("Full-width text")
    time.sleep(1)
    p.shot("phone-kept-pressed.png")
    p.press("=Menu")
    p.until(lambda f: (c := f.find("Full-width text")) and c.on != was_on, "Full-width text the other way, once pressed")
    p.shot("phone-kept-set.png")
    p.key("back")
    p.go("Repaint the hands")
    p.box
    was, gone = _answers(p), 45 * rigs.longer()
    t = threading.Thread(target=p.rig.bounce, args=("server", gone))
    t.start()
    try:
        time.sleep(2)
        p.press(p.box)
        p.type("kept through the dark")
        _press_send(p)
        p.shot("phone-kept-waits.png")
        p.key("home")                           # (put away, then ended by Android: not a word is said to it)
        time.sleep(1)
        p.sh(f"am kill {p.app}")
        p.again()
        time.sleep(3)
        p.shot("phone-kept-alone.png")
        if not t.is_alive():
            raise Wrong("the server was back before the app was looked at")
        p.go("Repaint the hands")               # (from the list it kept)
        p.until(lambda f: "kept through the dark" in f.all, "what was written, in the chat still")
        p.shot("phone-kept-there.png")
    finally:
        t.join()
    if (n := _on_host(p, "kept through the dark", "user", 60, "the message")) != 1:
        raise Wrong(f"the host has it {n} times")
    p.until(lambda f: _answers(p) > was, "its answer", 40)
    time.sleep(5)
    if (n := _on_host(p, "kept through the dark", "user", 1, "the message")) != 1:
        raise Wrong(f"the host has it {n} times in the end")
    p.again()
    p.press("=Menu")
    row = p.until(lambda f: f.find("Full-width text"), "the menu")
    if row.on == was_on:
        raise Wrong("Full-width text is as it was before it was set")
    p.press("Full-width text")


def _notes(p): return [m for m in re.findall(r"android\.title=String \((.*?)\)", p.sh("dumpsys notification --noredact")) if m]


def _ours(p): return p.sh("dumpsys notification --noredact | grep -c 'NotificationRecord.*pkg=baude.blood'").strip() not in ("", "0")


def nothing_standing(p):
    "Joined to its hosts, in front and put away, the app has no notification that stays and no service that runs"
    p.sh(f"pm grant {p.app} android.permission.POST_NOTIFICATIONS")
    p.again()
    p.until(lambda f: f.find("Inbox"), "the list")
    for where in ("in front", "put away"):
        if where == "put away":
            p.key("home")
        time.sleep(6)
        if _ours(p):
            raise Wrong(f"{where}, it has a notification up: {_notes(p)}")
        runs = p.sh(f"dumpsys activity services {p.app}")
        if "ServiceRecord{" in runs:
            raise Wrong(f"{where}, it has a service: {runs[:300]}")


def told(p):
    "With the app put away an agent's question is told of; pressed it opens the chat; and seen, it's taken back"
    p.sh(f"pm grant {p.app} android.permission.POST_NOTIFICATIONS")
    p.again()
    p.go("Repaint the hands")
    p.box
    for n in range(2):
        _send(p, "WORK 4 ASK")             # (asked once the app is put away, and before Android holds it still)
        p.key("home")
        end = time.time() + 30 * rigs.longer()
        while not _ours(p):
            if time.time() > end:
                raise Wrong(f"nothing's told of. There: {_notes(p)}")
            time.sleep(1)
        p.sh("cmd statusbar expand-notifications")
        time.sleep(1.5)
        p.shot(f"phone-told-{n + 1}.png")
        if n == 0:
            at = p.until(lambda f: f.find("Manage") and f.find("Repaint the hands"), "the notification").rect
            # (as long as a finger's: Android's shade passes over a tap that's no time at all)
            p.sh(f"input swipe {p.px(at.cx, at.cy)} {p.px(at.cx, at.cy)} 90")
        else:                                   # (opened from its icon: seen all the same)
            p.sh("cmd statusbar collapse")
            p.sh(f"am start -W -n {p.app}/.MainActivity")
        named = p.until(lambda f: p.app in _front(p) and (f.find("Allow") or _blue(p)), "the chat with its question", 20)
        end = time.time() + 15 * rigs.longer()
        while _ours(p):
            if time.time() > end:
                raise Wrong(f"it's seen and still told of: {_notes(p)}")
            time.sleep(1)
        p.press((named.rect.cx, named.rect.cy) if hasattr(named, "rect") else named)
        time.sleep(3)
    p.shot("phone-told-open.png")


def share(p):
    "Words and a picture shared from another app go in the chat that's picked, and a share can be let go of"
    p.rig.root.joinpath("harbour.png").write_bytes(rigs.png(640, 420, (200, 120, 60)))
    p.adb("push", str(p.rig.root / "harbour.png"), "/sdcard/Download/harbour.png")
    p.sh("content call --uri content://media --method scan_volume --arg external_primary")
    text = lambda words: p.sh(f"am start -W -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT '{words}' -n {p.app}/.MainActivity")
    text("from another app")
    p.until(lambda f: f.find("Share") and f.find("Cancel"), "the Share banner")
    p.shot("phone-share-banner.png")
    p.press("Cancel")
    p.until(lambda f: f.all and not f.find("Cancel"), "the banner gone")
    p.sh(f"am start -W -n {p.app}/.MainActivity")
    text("not after all")
    p.until(lambda f: f.find("Share") and f.find("Cancel"), "the Share banner")
    p.key("back")
    p.until(lambda f: f.all and not f.find("Cancel"), "the banner gone by Back")
    p.sh(f"am start -W -n {p.app}/.MainActivity")
    p.go("Repaint the hands")
    p.press(p.box)
    p.type("first of all")
    p.until(lambda f: _in_box(f, "first of all"), "what's written before")
    p.again()
    text("shared to a chat")
    p.until(lambda f: f.find("Share") and f.find("Cancel"), "the Share banner")
    p.go("Repaint the hands")
    p.until(lambda f: _in_box(f, "shared to a chat"), "what was shared, in the box")
    p.until(lambda f: re.search(r"first of all\s+shared to a chat", f.all), "it after what was there")
    p.shot("phone-shared.png")
    rows = p.sh("content query --uri content://media/external/images/media --projection _id:_display_name")
    n = re.search(r"_id=(\d+), _display_name=harbour", rows)
    if not n:
        raise Wrong(f"the phone hasn't the picture: {rows[-200:]}")
    at = f"content://media/external/images/media/{n[1]}"
    # (named as its data too: only an app's own share hands on the right to read what's in its extras)
    p.sh(f"am start -W -a android.intent.action.SEND -d {at} -t image/png --eu android.intent.extra.STREAM {at} --grant-read-uri-permission -n {p.app}/.MainActivity")
    time.sleep(2)
    p.shot("phone-share-picture.png")
    if not p.now.find("Cancel"):
        p.until(lambda f: f.find("Cancel"), "the Share banner for a picture")
    p.go("Repaint the hands")
    time.sleep(2)
    p.shot("phone-shared-picture.png")
    if any("shared to a chat" in json.dumps(r) for r in p.rig.said("scratch")):
        raise Wrong("it was sent before Send was pressed")
    _press_send(p)
    end = time.time() + 20 * rigs.longer()
    while not any("image/" in json.dumps(r) and "shared to a chat" in json.dumps(r) for r in p.rig.said("scratch")):
        if time.time() > end:
            raise Wrong("the picture never came to the host with its words")
        time.sleep(0.5)
    p.sh("dumpsys shortcut")
    said = p.sh(f"dumpsys shortcut -p {p.app}")
    if "Juniper" not in said:
        raise Wrong(f"no Bot is in the share sheet: {said[-400:]}")


def _along(p, name, way=1):
    """Pressed in the bar of pages along the foot, drawn along till it's there."""
    tall = int(re.findall(r"\d+x(\d+)", p.sh("wm size"))[-1]) / p.dp
    for _ in range(5):
        f = p.until(lambda f: f.all and f, "the foot")
        hit = next((c for c in f.controls if (c.name or "").startswith(name) and c.rect.y > tall - 110 and 8 < c.rect.cx < p.wide - 8), None)
        if hit:
            return p.press((hit.rect.cx, hit.rect.cy))
        y = tall - 60
        p.sh(f"input swipe {p.px(300 if way > 0 else 90, y)} {p.px(90 if way > 0 else 300, y)} 400")
        time.sleep(1)
    raise Wrong(f"{name} isn't at the foot: {[c.name for c in f.controls if c.rect.y > tall - 110]}")


def travel_files(p):
    "Large Android text: distinguish file endings, read the selected file and retain it sideways"
    here = p.rig.root / "home/projects/clock"
    stem = "lengthy-name-for-the-minute-hand-and-the-hours-of-the-day"
    for ext in ("py", "txt"):
        (here / (stem + "." + ext)).write_text("hours = 24" if ext == "py" else "plain words")
    p.go("Fix the slow clock")
    p.box
    _along(p, "Files")
    scale = p.sh("settings get system font_scale").strip()
    rotation = p.sh("settings get system user_rotation").strip()
    auto = p.sh("settings get system accelerometer_rotation").strip()
    try:
        p.sh("settings put system font_scale 2.0")
        time.sleep(3)
        p.shot("phone-tree-large.png")
        p.press(p.until(lambda f: next((c for c in f.controls if stem + ".py" in (c.name or "")), None), "the script in Files"))
        p.see("Wrap long lines")
        p.shot("phone-script-large.png")
        p.sh("settings put system accelerometer_rotation 0; settings put system user_rotation 1")
        time.sleep(4)
        p.shot("phone-script-sideways.png")
        p.press("Wrap long lines")
        p.sh("settings put system user_rotation 0")
        time.sleep(3)
        p.key("back")
        p.see("Read the folders again")
        p.see("lamp.py")
    finally:
        p.sh(f"settings put system user_rotation {rotation}; settings put system accelerometer_rotation {auto}; settings put system font_scale {scale}")
        time.sleep(3)


def travel_git(p):
    "A Git commit and its file by touch on the phone"
    import git_repo
    git_repo.make(p.rig.root)
    p.go("Fix the slow clock")
    p.box
    _along(p, "Git")
    was = "yes" in p.sh("cmd uimode night")
    try:
        p.sh("cmd uimode night no")
        time.sleep(3)
        p.shot("phone-git-log.png")
        row = p.see("The wheels, each in", 15)
        p.rig.stop("server")
        try:
            time.sleep(2)
            p.press(row)
            p.shot("phone-git-offline.png")
        finally:
            p.rig.start("server")
        p.press(p.see("hands.py", 30))
        p.shot("phone-git-diff.png")
        p.press("Back to the commit")
        p.see("hands.py")
    finally:
        p.sh(f"cmd uimode night {'yes' if was else 'no'}")


def selection_tap(p):
    "A tap away from the message box's text menu releases the word before the next letter"
    p.go("Repaint the hands")
    p.press(p.box)
    draft = "alpha beta gamma delta"
    p.type(draft)
    r = p.box.rect
    _held(p, (r.x + 65, r.cy), "Cut", "Copy")
    p.press((8, 120))
    p.gone("=Cut")
    p.shot("phone-selection-tap.png")
    p.sh("input text Z")
    p.until(lambda f: any("Z" in c.value and c.value.replace("Z", "") == draft
                          for c in f.controls if c.role == "field" and c.value),
            "an insertion leaving the whole draft intact")
    p.again()


def memory_tap(p):
    "Tapping low in a Bot's memory and typing inserts one character without replacing the preceding lines"
    p.go("Juniper")
    _along(p, "Memory")
    sheet = p.see("Standing orders").rect
    p.press((sheet.cx, sheet.cy))
    p.type("Z")
    p.shot("phone-memory-tap.png")
    p.until(lambda f: "Z" in f.all and "# Juniper" in f.all.replace("Z", "") and
            "Standing orders" in f.all.replace("Z", "") and "Oil before dusk" in f.all.replace("Z", ""),
            "the inserted letter and the lines on both sides of the caret")
    p.key("back")
    p.again()


def memory_hold(p):
    "Holding Accept or Reject decides every proposed edit on the page before the finger lifts"
    docs = p.rig.root / "data/baude/server/bots/Juniper/docs"
    home = docs / "Home.md"
    seen = docs.parent / "memory.seen.md"
    before = seen.read_text()
    proposal = home.read_text().replace("I look after the lamps.", "I tend the lanterns.")
    home.write_text(proposal)
    p.go("Juniper")
    _along(p, "Memory")
    p.see("I tend the lanterns")
    for action, path, expected in (("Accept", seen, proposal), ("Reject", home, proposal)):
        button = p.until(lambda f: f.find("=" + action) if f.find("Next change") else None, action)
        xy = p.px(button.rect.cx, button.rect.cy)
        p.sh(f"input swipe {xy} {xy} 1100")
        p.until(lambda f: not f.find("Next change") and path.read_text() == expected, action + " all", 8)
        if action == "Accept":
            p.again()
            home.write_text(before)
            p.go("Juniper")
            _along(p, "Memory")
            p.see("I look after the lamps")
    p.again()


def pages(p):
    "A chat's pages are along the foot, pressed and flicked between; what it runs on is under its name; Settings is flicked through"
    p.go("Repaint the hands")
    p.box
    p.shot("phone-pages-chat.png")
    _along(p, "Files")
    p.until(lambda f: not f.find("Message") and f, "the Files page")
    p.shot("phone-pages-files.png")
    _along(p, "Chat", -1)
    p.box
    flick = lambda a, b, y=300: (p.sh(f"input swipe {p.px(a, y)} {p.px(b, y)} 120"), time.sleep(1.5))
    flick(300, 60)
    p.until(lambda f: not any(c.role == "field" and (c.name or "").startswith("Message") for c in f.controls) and f, "the next page, flicked to")
    p.shot("phone-pages-flicked.png")
    flick(60, 300)
    p.box
    p.shot("phone-pages-back.png")
    p.again()
    p.press("=Menu")
    p.until(lambda f: f.find("Kubernetes"), "the menu")
    p.sh(f"input swipe {p.px(200, 480)} {p.px(200, 160)} 300")
    p.press("Settings")
    p.until(lambda f: f.find("Subscriptions"), "Settings")
    p.shot("phone-settings-1.png")
    flick(300, 60)
    p.shot("phone-settings-2.png")


def others(p):
    "The rest of what a phone reaches opens and has something on it: Git, Signal, Shared, Meta, Changelog, Mesh, Ongoing Feedback, Kubernetes"
    empty = []
    def seen(name, *wants):
        time.sleep(1.5)
        f = p.until(lambda f: f.all and f, name)
        p.shot(f"phone-other-{name.split()[0].lower()}.png")
        if not any(w in f.all for w in wants):
            empty.append(f"{name}: {f.all[:160]}")
        p.again()
        p.until(lambda f: f.find("Inbox"), "the list")
    for name, *wants in (("Shared", "Shared"), ("Meta", "Ask Meta")):
        p.press(name)
        seen(name, *wants)
    for name, *wants in (("Changelog", "Changelog"), ("Mesh", "Attic"), ("Ongoing Feedback", "Feedback"), ("Kubernetes", "Kubernetes", "Contexts", "kubectl")):
        p.press("=Menu")
        p.until(lambda f: f.find("Kubernetes"), "the menu")
        if name != "Kubernetes":
            p.sh(f"input swipe {p.px(200, 480)} {p.px(200, 160)} 300")
            time.sleep(1.5)
            p.shot("phone-menu-foot.png")
        p.press(name)
        seen(name, *wants)
    for name, *wants in (("Git", "Commit", "No changes", "Changes", "history", "repository"), ("Signal", "Signal")):
        p.go("Repaint the hands")
        p.box
        _along(p, name)
        seen(name, *wants)
    if empty:
        raise Wrong("nothing on: " + " | ".join(empty))


def films(p):
    "An ask's video and GIF move in its card; pressed, the video plays large with its bar, and Back is the ask"
    import base64, side
    def data(name):
        at = p.rig.root / name
        subprocess.run([side.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=320x180:d=3:r=10", *(["-pix_fmt", "yuv420p"] if name.endswith("4") else []), str(at)], check=True)
        return base64.b64encode(at.read_bytes()).decode()
    h = p.rig.host("workshop")
    with contextlib.closing(h):
        with h.as_(p.rig.ids["scratch"]) as own:
            own.ask("inbox_raise", session=p.rig.ids["scratch"], title="Which clip?", body="![Clip](clip.mp4)\n\n![Dots](dots.gif)", buttons=[{"label": "First"}],
                    pictures=[{"name": n, "data": data(n)} for n in ("clip.mp4", "dots.gif")])
    p.press("Inbox")
    p.press("Which clip?")
    p.until(lambda f: f.find("Which clip?") and f.find("First"), "the ask")
    if "mInputShown=true" in p.sh("dumpsys input_method | grep mInputShown"):
        raise Wrong("the keyboard came up by itself")
    def parts(name):                            # (the picture's rows, less Android's own bar with its clock)
        at = p.shot(f"phone-{name}.png")
        w, tall = side.png_size(at)
        px = subprocess.run([side.FFMPEG, "-v", "error", "-i", str(at), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, check=True).stdout
        return [px[y * w * 3:(y + 1) * w * 3] for y in range(int(60 * p.dp), tall, 4)]
    time.sleep(3)
    looks = [parts(f"film-{i}") for i in range(3)]
    # (each picture is what's between rows of one colour, which are the ground)
    moves, tall = [], []
    for rows in zip(*looks):
        if all(r == r[:3] * (len(r) // 3) for r in rows):
            if len(tall) > 50:
                moves.append(any(tall))
            tall = []
        else:
            tall.append(rows[0] != rows[1] or rows[1] != rows[2])
    if moves != [True, True]:
        raise Wrong(f"the two of them move: {moves}")
    p.press((170, 270))                         # (the video, first in the card)
    p.until(lambda f: "1 / 2" in f.all, "the clip, large")
    top = p.until(lambda f: f.find("More actions"), "what else can be done with it").rect
    if top.y < 24:                              # (Android's clock is that tall)
        raise Wrong(f"its bar is under Android's clock: {top}")
    if not p.until(lambda f: re.search(r"0:03 / 0:03", f.all), "it to end", 8):
        return
    p.press(p.until(lambda f: next((c for c in f.controls if c.role == "button" and (c.name or "").startswith("Play")), None), "its button"))
    a, b = parts("film-large-1"), parts("film-large-2")
    if a == b:
        raise Wrong("large, it stands still")
    p.press("More actions")
    p.until(lambda f: "Share" in f.all, "its menu")
    p.shot("phone-film-menu.png")
    p.key("back")
    p.until(lambda f: "Share" not in f.all, "the menu closed")
    p.key("back")
    p.until(lambda f: f.find("First"), "the ask again")


def film_speed(p):
    "A film held down on its right half goes twice as fast till it's let go of, on its left half as fast, and plays on"
    import base64, side
    at = p.rig.root / "pace.mp4"
    subprocess.run([side.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=320x180:d=90:r=10", "-f", "lavfi", "-i", "sine=f=440:d=90", "-pix_fmt", "yuv420p", str(at)], check=True)
    h = p.rig.host("workshop")
    with contextlib.closing(h):
        with h.as_(p.rig.ids["scratch"]) as own:
            own.ask("inbox_raise", session=p.rig.ids["scratch"], title="How fast?", body="![Clip](pace.mp4)", buttons=[{"label": "First"}],
                    pictures=[{"name": "pace.mp4", "data": base64.b64encode(at.read_bytes()).decode()}])
    p.press("Inbox")
    p.press("How fast?")
    p.until(lambda f: f.find("How fast?") and f.find("First"), "the ask")
    time.sleep(3)
    p.press((170, 270))
    def second(f):
        return next((int(m[1]) * 60 + int(m[2]) for m in [re.search(r"(\d+):(\d\d) / 1:30", f.all)] if m), None)
    p.until(lambda f: (second(f) or 0) >= 1, "it plays, large", 15)
    w, h = (int(n) / p.dp for n in re.findall(r"(\d+)x(\d+)", p.sh("wm size"))[-1])
    for x, said, more in ((0.75, "2×", 7), (0.25, "0.5×", -3.5)):
        p.until(lambda f: second(f) is not None, "its time")
        a, began = second(p.now), time.time()
        t = threading.Thread(target=p.hold, args=((w * x, h / 2), 7))
        t.start()
        p.until(lambda f: said in f.all, f"{said} while it's held", 5)
        p.shot(f"phone-film-{said[:-1]}.png")
        t.join()
        p.until(lambda f: said not in f.all and f.find("Pause"), "its usual speed, and still playing", 5)
        went, took = second(p.now) - a, time.time() - began
        if abs(went - took - more) > 2:         # (seconds are said whole, and a look at the phone takes one)
            raise Wrong(f"held 7 s of {took:.1f} at {said} it went {went} s")
    p.press((w / 2, h / 2))
    p.until(lambda f: f.find("Play") or "Play pace.mp4" in f.all or any((c.name or "").startswith("Play") for c in f.controls), "a tap pauses it", 5)


RELAY = """import os, socket, sys, threading
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1])
def back():
    import time
    while (b := s.recv(65536)):
        if len(sys.argv) == 2:
            os.write(1, b)
            continue
        # The emulator's network profile alone needn't limit loopback traffic.
        for at in range(0, len(b), 2048):
            chunk = b[at:at+2048]
            time.sleep(len(chunk) / 14800)
            while os.path.exists(sys.argv[2]): time.sleep(.25)
            os.write(1, chunk)
    os._exit(0)
threading.Thread(target=back, daemon=True).start()
while (b := os.read(0, 65536)): s.sendall(b)
"""


class _Sshd:
    """That server: `stop` ends it and every connection on it (only processes it started itself), as a network that's gone does."""
    def __init__(self, at): self.at, self.going = at, None
    def start(self): self.going = subprocess.Popen(["/usr/sbin/sshd", "-D", "-f", str(self.at / "conf")], stderr=subprocess.DEVNULL)
    def on(self):
        kids, of = [], {}
        for l in subprocess.run(["ps", "-axo", "pid=,ppid="], capture_output=True, text=True).stdout.splitlines():
            pid, up = map(int, l.split())
            of.setdefault(up, []).append(pid)
        look = [self.going.pid]
        while look:
            more = of.get(look.pop(), [])
            kids += more; look += more
        return kids
    def stop(self):
        if not self.going:
            return
        kids = self.on()
        self.going.terminate(); self.going.wait(10)
        for pid in kids:
            with contextlib.suppress(ProcessLookupError, PermissionError):
                os.kill(pid, signal.SIGTERM)
        self.going = None


@contextlib.contextmanager
def _sshd(p, connect=False, edge=False, relay_to=None):
    """An ssh server of ours that only this computer can reach, with keys of its own; whatever it's asked to run, it's joined to the test's host. Says its port and its file of keys."""
    at = pathlib.Path(tempfile.mkdtemp(prefix="bb-ssh-"))
    try:
        with contextlib.closing(p.rig.host("workshop")) as h:
            way = relay_to or h.path
        subprocess.run(["ssh-keygen", "-q", "-t", "ecdsa", "-N", "", "-f", str(at / "host")], check=True)
        (at / "keys").touch(0o600)
        (at / "relay.py").write_text(RELAY)
        command = f"{sys.executable} -I {at}/relay.py {way}"
        if edge:
            command += f" {at}/silent"
        if connect:
            import shlex
            command = shlex.join(["env", "-i", *(f"{k}={v}" for k, v in rigs.env_of(p.rig.root).items()), str(rigs.DAEMON), "connect"])
        with socket.create_server(("127.0.0.1", 0)) as s:
            port = s.getsockname()[1]
        (at / "conf").write_text("\n".join([f"ListenAddress 127.0.0.1", f"Port {port}", f"HostKey {at}/host", f"AuthorizedKeysFile {at}/keys", "PidFile none", "UsePAM no", "PasswordAuthentication no",
            "KbdInteractiveAuthentication no", "AllowTcpForwarding no", "PermitTTY no", "PermitUserRC no", "StrictModes no", f"ForceCommand exec {command}", ""]))
        server = _Sshd(at)
        server.start()
        try:
            yield port, at / "keys", subprocess.run(["ssh-keygen", "-lf", str(at / "host.pub")], capture_output=True, text=True).stdout.split()[1], server
        finally:
            server.stop()
    finally:
        shutil.rmtree(at, ignore_errors=True)


@contextlib.contextmanager
def kotlin_host(p):
    import getpass
    p.app = "dev.baude.android"
    p.dp = int(re.findall(r"\d+", p.sh("wm density"))[-1]) / 160
    p.wide = int(re.findall(r"(\d+)x\d+", p.sh("wm size"))[-1]) / p.dp
    p.again()
    if p.until(lambda f: f.find("=Allow") and "yes" or f.find("Add a host") and "ready", "startup", 40) == "yes":
        p.press("=Allow")
    p.press("This phone")
    p.see("Key Material")
    if p.now.find("=Make Key"):
        p.press("=Make Key")
    p.see("=New Key", 20)
    m = re.search(r"ecdsa-sha2-nistp256\s*([A-Za-z0-9+/=\s]+?)\s*baude@", "".join(l.text for l in p.now.lines))
    with _sshd(p, connect=True) as (port, keys, fingerprint, _):
        keys.write_text("ecdsa-sha2-nistp256 " + re.sub(r"\s", "", m[1]) + " made@test\n")
        p.key("back")
        p.press("Add a host")
        p.see("=Add")
        p.press(p.box)                          # (no page brings the keyboard by being opened: its box pressed does)
        p.type(f"{getpass.getuser()}@10.0.2.2:{port}")
        p.press("=Add")
        p.see("=Yes", 40)
        p.press("=Yes")
        p.see("Juniper", 60)
        yield


def kotlin(p):
    """The Kotlin fallback reaches Workshop by SSH and Attic through it, answers an ask and sends a picture."""
    with kotlin_host(p):
        p.press("Workshop")
        p.press("=Attic")
        p.see("Mend the attic window", 60)
        p.press("Mend the attic window")
        p.press(p.box)
        p.type("ASK")
        p.press("=Send")
        p.see("=Allow", 40)
        p.press("=Allow")
        p.see("Done, one file.", 40)
        _push(p, lamp_room__png=rigs.png(4000, 3000, (90, 140, 200)))
        _attach(p, "lamp-room.png")
        p.press(p.box)
        p.type("lamp on the shelf")
        p.press("=Send")
        p.see("The short answer is", 40)
        rows = [json.dumps(r) for r in p.rig.said("attic/scratch", "attic") if r.get("type") == "user" and "lamp on the shelf" in json.dumps(r)]
        if len(rows) != 1 or "image/png" not in rows[0]:
            raise Wrong("Attic hasn't got the picture and its words once")


def _by_ssh(p, port, keys, print_, fresh=False, user=None):
    """Signed out, this phone's key made and put on that server, which is added by its address and trusted."""
    import getpass
    if not fresh:
        _menu(p, "Sign out")
    p.see("=This phone", 40)
    if fresh:
        time.sleep(2)  # Android's splash can cover the first press
    p.press("=This phone")
    if fresh and p.until(lambda f: f.find("Key Material") and "key" or f.find("Server address") and "form", "the phone or the form", 30) == "form":
        p.press("=This phone")
    p.see("Key Material", 30)
    if p.now.find("=Make Key"):
        p.press("=Make Key")
    p.see("=New Key", 20)
    m = re.search(r"ecdsa-sha2-nistp256\s*([A-Za-z0-9+/=\s]+?)\s*baude@", " ".join(l.text for l in p.now.lines))
    if not m:
        raise Wrong(f"a screen reader isn't told the key: {p.now.all[:300]}")
    keys.write_text("ecdsa-sha2-nistp256 " + re.sub(r"\s", "", m[1]) + " made@test\n")
    p.press("=Back")
    p.see("New session")
    p.shot("phone-ssh-alone.png")
    at = _host_pick(p).rect
    _held(p, (at.cx, at.cy), "Add Host")
    p.press("Add Host")
    p.see("=Add")
    p.press(p.box)                              # (no page brings the keyboard by being opened: its box pressed does)
    p.type(f"{user or getpass.getuser()}@10.0.2.2:{port}")
    p.press("=Add")
    p.see("The authenticity of host", 40)
    if print_ not in re.sub(r"\s", "", p.now.all):
        raise Wrong("the fingerprint asked about isn't the host's")
    p.shot("phone-ssh-key.png")
    p.press("=Yes")


FAR = "Mend the attic window"               # (a chat on Attic, which only Workshop's mesh reaches)


def scroll_phone(p):
    """The first SSH host keeps the phone's measurements even with collection off, including a chat on the second host."""
    p.sh(f"am force-stop {p.app}; pm clear {p.app}; pm grant {p.app} android.permission.POST_NOTIFICATIONS; am start -W -n {p.app}/.MainActivity")
    folder = p.rig.root / "data/baude/server/telemetry"
    path = folder / "scroll.jsonl"
    with contextlib.closing(p.rig.host()) as h:
        h.ask("telemetry_set", on=False)
    with _sshd(p) as (port, keys, fingerprint, _):
        _by_ssh(p, port, keys, fingerprint, fresh=True)
        p.see("Juniper", 60)
        p.see("Willow", 60)
        p.sh("settings put system peak_refresh_rate 120; settings put system min_refresh_rate 120")
        for screen in [1, 2]:
            if screen == 2:
                p.go("Four hundred turns upstairs")
                p.see("Night 400", 40)
            for ms in [550, 170, 400]:
                y, end = (500, 220) if screen == 1 else (200, 530)
                p.sh(f"input swipe {p.px(160,y)} {p.px(160,end)} {ms}")
                time.sleep(2)
            if not path.exists():
                raise Wrong(f"no measurements at {path}, {list(p.rig.root.rglob('scroll.jsonl'))}")
            rows = [r for r in map(json.loads, path.read_text().splitlines()) if r['screen'] == screen]
            for r in rows:
                print(screen, {k:r.get(k) for k in ('hz','frames','glide','travel','timing','shown','hookMeanNs','hooks','input','trail','dragError','glideError')}, flush=True)

            if len(rows)<3 or not any(r['travel'] and r['glide'] for r in rows):
                raise Wrong("missing drag or glide")
            for r in rows[-3:]:
                assert len(r['worst'])==5 and r['hookMeanNs'] < 1e7/r['hz'] and r['rows'] > 0
                if r.get("trail") and r["trail"][0] > 60000:
                    raise Wrong(f"content didn't follow the drag: {r['trail']}")
                assert not any(word in str(r) for word in ('Juniper','Workshop','Attic','Willow','lamp','upstairs'))
        assert not (p.rig.root / "attic/data/baude/server/telemetry/scroll.jsonl").exists()


def ssh_edge(p):
    """Cold SSH listing and long transcripts at 14,800 bytes/s: both hosts stay up five minutes, then notice silence."""
    def network(speed, delay):
        for what, value in (("speed", speed), ("delay", delay)):
            if b"OK" not in p.adb("emu", "network", what, value):
                raise Wrong(f"couldn't set network {what} to {value}")

    def links():
        return _kept_there(p, "links/*")

    def check_up():
        rows = links()
        if len({r.get("host") for r in rows if r.get("kind") == "up"}) < 2:
            raise Wrong("no link telemetry for both hosts")
        for r in rows:
            if r.get("kind") == "down":
                raise Wrong(f"lost a busy host: {r}")

    p.adb("root")
    p.adb("wait-for-device")
    wifi = p.sh("settings get global wifi_on").strip()
    data = p.sh("settings get global mobile_data").strip()
    try:
        p.sh(f"am force-stop {p.app}; pm clear {p.app}; pm grant {p.app} android.permission.POST_NOTIFICATIONS; "
             f"svc wifi disable; svc data enable; am start -W -n {p.app}/.MainActivity")
        network("edge", "edge")
        with _sshd(p, edge=True) as (port, keys, fingerprint, server):
            _by_ssh(p, port, keys, fingerprint, fresh=True)
            start = time.monotonic()
            p.see("Juniper", 45)
            p.see("Willow", 45)
            print(f"          EDGE: both hosts in {time.monotonic() - start:.1f} s", flush=True)
            until = time.monotonic() + 300
            p.shot("phone-edge-list.png")
            for title, words, name in (("Ten thousand turns", "Night 10000", "long"),
                                       ("Forty columns, three hundred rows", "Build report", "table")):
                p.go(title)
                p.until(lambda f: words in f.all.replace(",", ""), title + " readable", 50)
                p.shot(f"phone-edge-{name}.png")
                p.sh(f"input swipe {p.px(170, 230)} {p.px(170, 610)} 180")
                time.sleep(1)
                p.shot(f"phone-edge-{name}-up.png")
                check_up()
                _home(p)
            while (left := until - time.monotonic()) > 0:
                time.sleep(min(15, left))
                check_up()
            # Stop only replies. The SSH socket is still open and writes still succeed.
            (server.at / "silent").touch()
            silent = time.monotonic()
            while time.monotonic() - silent < 30:
                down = [r for r in links() if r.get("kind") == "down"]
                # Losing the direct connection can also end the second channel with EOF.
                if len({r.get("host") for r in down}) >= 2 and any(r.get("reason") == "let_go" for r in down):
                    print(f"          EDGE: silence noticed in {time.monotonic() - silent:.1f} s", flush=True)
                    break
                time.sleep(.5)
            else:
                raise Wrong("silent hosts still connected after 30 seconds")
    finally:
        network("full", "none")
        p.sh(f"svc wifi {'enable' if wifi == '1' else 'disable'}; svc data {'disable' if data == '0' else 'enable'}")


def ssh_shortcuts(p):
    """Pixel Launcher on a fresh SSH phone. Open two different Bots, then share directly to the first."""
    p.sh(f"pm clear {p.app}; pm grant {p.app} android.permission.POST_NOTIFICATIONS; am start -W -n {p.app}/.MainActivity")
    with _sshd(p) as (port, keys, fingerprint, server):
        _by_ssh(p, port, keys, fingerprint, fresh=True)
        p.see("Juniper", 50)
        p.see("Willow", 50)
        sid = p.rig.ids["juniper"]
        dump = lambda: p.sh(f"dumpsys shortcut -p {p.app}")
        _till(lambda: "shortLabel=Juniper" in dump(), "no SSH Bot shortcuts")
        info = dump().split("ShortcutInfo {id=" + sid + ",")[-1].split("ShortcutInfo {")[0]
        if not all(token in info for token in ("Dyn", "Liv", "baude.blood.MainActivity", "baude.blood.BOT", "persons=[android.app.Person", "LocusId", "bitmapPath=/")):
            raise Wrong("missing conversation data: " + info[:1300])

        w, h = map(int, re.findall(r"(\d+)x(\d+)", p.sh("wm size"))[-1])
        def menu():
            p.key("home")
            p.sh(f"input swipe {w//2} {h*4//5} {w//2} {h//6} 350")
            p.see("=Baude")
            _held(p, "=Baude", "Juniper", "Willow")

        def chat(name):
            p.until(lambda f: f.find(name) and not f.find("New session") and any(c.role == "field" for c in f.controls), name + " chat", 25)

        p.quit()
        menu()
        p.shot("phone-bot-menu.png")
        p.press("Juniper")
        chat("Juniper")
        p.shot("phone-bot-cold.png")
        menu()
        p.press("Willow")
        chat("Willow")
        p.shot("phone-bot-warm.png")
        target = f"--es android.intent.extra.shortcut.ID {sid} -n {p.app}/.MainActivity"
        p.sh(f"am start -W -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT 'Across the water' {target}")
        p.until(lambda f: f.find("Juniper") and _in_box(f, "Across the water"), "the share in Juniper's box")
        p.shot("phone-bot-share.png")
        import uuid
        p.key("home")
        time.sleep(1)
        with contextlib.closing(p.rig.host("workshop")) as host:
            host.ask("input", session=sid, msg={"type":"user", "uuid":str(uuid.uuid4()), "message":{"role":"user", "content":"WORK 3"}})
            _till(lambda: sid in p.sh("dumpsys notification --noredact | grep shortcut="), "Bot notification had no matching shortcut id", 22)
            p.sh("cmd statusbar expand-notifications")
            time.sleep(1)
            p.shot("phone-bot-note.png")
            p.sh("cmd statusbar collapse")
            host.ask("bot", session=sid, bot={"name":"Maple"})
            time.sleep(2)
            p.sh(f"am start -W -n {p.app}/.MainActivity")
            p.see("Maple", 25)
            _till(lambda: "shortLabel=Maple" in dump(), "name change not published")
            host.ask("archive", session=sid)
            _till(lambda: not re.search(r"ShortcutInfo \{id=" + sid + r", flags=[^\n]+Dyn", dump()), "archived Bot still published")


def ssh_notifications(p):
    """First SSH host on a clean phone: ask once. With the screen off a finished turn and an ask both arrive."""
    if int(p.sh("getprop ro.build.version.sdk")) < 33:
        raise Wrong("notification permission needs Android 13 or later")
    import uuid
    for allow in (True, False):
        p.sh(f"pm clear {p.app}; am start -W -n {p.app}/.MainActivity")
        with _sshd(p) as (port, keys, fingerprint, server):
            _by_ssh(p, port, keys, fingerprint, fresh=True)
            p.until(lambda f: "to send you notifications" in f.all or f.find("Juniper"), "first host", 50)
            p.see("to send you notifications", 12)
            button = "=Allow" if allow else "=Don’t allow"
            p.press(button)
            time.sleep(2)
            if p.until(lambda f: f.all and f, "the permission answer").find("to send you notifications"):
                p.press(button)
            p.see("Juniper", 40)
            state = p.sh(f"dumpsys package {p.app} | grep POST_NOTIFICATIONS")
            if "granted=" + str(allow).lower() not in state or "USER_SET" not in state:
                raise Wrong("notification permission wasn't recorded: " + state)
            print("          notification permission " + ("allowed" if allow else "denied"), flush=True)
            if not allow:
                server.stop()
                time.sleep(2)
                server.start()
                _till(lambda: server.on(), "SSH didn't reconnect", 50)
                time.sleep(4)
                p.see("Juniper", 15)
                if p.now.find("to send you notifications"):
                    raise Wrong("the same permission was asked twice")
                continue
            p.go("Repaint the hands")
            p.box
            p.key("home")
            p.sh("input keyevent KEYCODE_SLEEP")
            try:
                with contextlib.closing(p.rig.host("workshop")) as h:
                    for command, text in (("WORK 3", "Repaint the hands"), ("ASK", "List the files")):
                        h.ask("input", session=p.rig.ids["scratch"], msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": command}})
                        _till(lambda: text in p.sh("dumpsys notification --noredact | grep -E 'android.(title|text)='"), lambda: f"no notification for {text}: {_notes(p)}", 45)
                        if "mWakefulness=Asleep" not in p.sh("dumpsys power"):
                            raise Wrong("the screen wasn't off")
                        print("          asleep: " + text, flush=True)
            finally:
                p.sh("input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard")
            p.sh(f"am start -W -n {p.app}/.MainActivity")
            if p.until(lambda f: f.find("=Allow") and "ask" or f.find("Inbox") and "list", "chat or list", 40) == "list":
                p.go("Repaint the hands")
            p.see("=Allow", 30)
            p.press("=Allow")
            p.see("Done, one file.", 30)


def ssh(p):
    "With no server: one host is added by address and its key asked about; its chats are listed and, through it, those of every member of its mesh, each written to and answered; one member down says so and holds up nobody, and is there again as it's back; the ssh cut and the app started without a network it shows them all, and it's all there again by itself"
    def answered(chat, which, words):
        p.go(chat)
        _send(p, words)
        key = "attic/scratch" if which == "attic" else "scratch"
        end = time.time() + 40 * rigs.longer()
        while not (n := sum(words in json.dumps(r) and r.get("type") == "user" for r in p.rig.said(key, which) or [])):
            if time.time() > end:
                raise Wrong(f"{which} never had {words!r}")
            time.sleep(1)
        if n != 1:
            raise Wrong(f"{which} has {words!r} {n} times")
        _home(p)
    with _sshd(p) as (port, keys, print_, server):
        _by_ssh(p, port, keys, print_)
        p.see("Juniper", 60)
        p.see("Willow", 60)                     # (Attic's own Bot)
        p.shot("phone-ssh.png")
        answered("Repaint the hands", "workshop", "by ssh alone")
        answered(FAR, "attic", "through the other")
        print("verified SSH delivery on Workshop and Attic", flush=True)
        p.go(FAR)
        p.shot("phone-ssh-member.png")
        _home(p)
        p.rig.stop("attic")
        answered("Repaint the hands", "workshop", "one is down")
        p.go(FAR)
        p.until(lambda f: f.find("Lost the connection to Attic") or f.find("Can't connect to Attic"), "Attic offline", 60)
        p.shot("phone-ssh-member-down.png")
        _home(p)
        p.rig.start("attic")
        p.rig.save()
        answered(FAR, "attic", "back again")
        server.stop()
        time.sleep(5)
        server.start()
        answered(FAR, "attic", "after the cut")
        if p.now.find("The authenticity of host"):
            raise Wrong("its key is asked about again")

        print("verified member recovery and SSH reconnection", flush=True)
        p.go(FAR)
        _send(p, "ASK")
        choice = p.until(lambda f: f.find("Allow") or _blue(p), "Allow", 30)
        p.press((choice.rect.cx, choice.rect.cy) if hasattr(choice, "rect") else choice)
        def received(kind, *words):
            return any(r.get("type") == kind and all(w in json.dumps(r) for w in words)
                       for r in p.rig.said("attic/scratch", "attic"))
        p.until(lambda f: received("assistant", "Done, one file."), "Attic's answer", 30)
        _push(p, blue_roof__png=rigs.png(640, 420, (90, 140, 200)), roof__txt=b"Replace the broken tiles.")
        p.press(p.box)
        p.type("roof repair")
        _attach(p, "blue-roof.png", "roof.txt")
        p.see("roof.txt")
        _press_send(p)
        p.until(lambda f: received("user", "roof repair", "image/", "Replace the broken tiles"), "picture and file on Attic", 40)

        print("verified ask, picture and file on Attic", flush=True)
        _home(p)
        if _host_pick(p).text != "Attic":
            p.press(_host_pick(p))
            p.press("=Attic")
        _menu(p, "Terminal", low=False)
        p.until(lambda f: f.find("=Esc") or f.find("=Ctrl"), "terminal keys")
        time.sleep(2)
        p.type('echo roof > "$HOME/roof-test"')
        p.key("enter")
        rigs.wait(lambda: (pathlib.Path(p.rig.env("attic")["HOME"]) / "roof-test").exists(), "terminal on Attic", 30)
        print("verified terminal on Attic", flush=True)
        server.stop()
        time.sleep(5)
        p.again()
        p.see("Juniper", 30)
        p.see("Willow", 10)
        p.shot("phone-ssh-no-network.png")
        server.start()
        answered(FAR, "attic", "after offline start")


def ssh_password(p):
    "On a trusted host accepting passwords the phone installs its public key once, then signs in with it"
    import phone_password
    phone_password.run(p, _by_ssh, Wrong)


def ssh_four(p):
    "Two more hosts join over one SSH login. The fourth needs a grant, stays readable when its intermediary goes down and receives a message after recovery."
    extra = rigs.Rig(f"more{os.getpid()}")
    try:
        extra.up(small=True, server=False, owner=os.getpid())
        chats = {}
        for which, title in (("workshop", "Blue shutters"), ("attic", "Green door")):
            with contextlib.closing(extra.host(which)) as h:
                chat = h.ask("start", cwd=extra.env(which)["HOME"], model="claude-opus-5-6", attach=False)["session"]
                if isinstance(chat, dict):
                    chat = chat["id"]
                h.ask("rename", session=chat, title=title)
                chats[which] = chat, title
        with _sshd(p) as (port, keys, print_, server):
            _by_ssh(p, port, keys, print_)
            p.see("Juniper", 60)
            p.see("Willow", 60)
            with contextlib.closing(p.rig.host()) as h:
                h.ask("link", where={"via": "unix", "path": extra.d["sockets"]["workshop"]})
                carrier = h.ask("hello", client="test")["server"]["id"]
            def four():
                with contextlib.closing(p.rig.host()) as h:
                    return len(h.ask("hello", client="test")["server"]["mesh"]["members"]) >= 3
            rigs.wait(four, "three mesh members", 30)
            with contextlib.closing(extra.host("attic")) as h:
                h.ask("access_set", who="machine:" + carrier, level="host_write")
            for which, (chat, title) in chats.items():
                p.go(title)
                words = "paint the " + title.lower()
                _send(p, words)
                rigs.wait(lambda: any(r.get("type") == "user" and words in json.dumps(r) for r in extra.said(chat, which)), title, 30)
                _home(p)
            print("verified two more hosts, including the two-hop grant", flush=True)
            extra.stop("workshop")
            p.go("Green door")
            p.until(lambda f: "Lost the connection" in f.all or "Can't connect" in f.all, "two-hop host offline", 45)
            p.see("paint the green door")
            p.shot("phone-two-hop-down.png")
            extra.start("workshop")
            extra.save()
            _send(p, "paint the frame")
            rigs.wait(lambda: any(r.get("type") == "user" and "paint the frame" in json.dumps(r)
                                  for r in extra.said(chats["attic"][0], "attic")), "two-hop recovery", 60)
    finally:
        extra.down()


def far_film(p):
    "A film of 40 MB on another host has its first picture before it's played; pressed it plays long before it's all here, its bar grey over the parts that are, and goes on from where it's put"
    import side
    chat = p.rig.ids["attic/scratch"]
    with contextlib.closing(p.rig.host("attic")) as h:
        at = pathlib.Path(h.chats()[chat]["cwd"]) / "lanterns.mp4"
        at.parent.mkdir(parents=True, exist_ok=True)
        # (red for its first second; what says where everything is comes at its end, as a camera writes it)
        subprocess.run([side.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=1280x720:d=40:r=24,noise=alls=70:allf=t,drawbox=c=0xd02010:t=fill:enable='lt(t,1)'",
                        "-c:v", "libx264", "-preset", "ultrafast", "-b:v", "8M", "-pix_fmt", "yuv420p", str(at)], check=True)
        size = at.stat().st_size
        if size < 30_000_000:
            raise Wrong(f"it's only {size} bytes")
        h.ask("input", session=chat, msg={"type": "user", "message": {"role": "user", "content": "SAY The walk with the lanterns is lanterns.mp4 now."}})
    p.go("Mend the attic window")
    p.until(lambda f: "lanterns.mp4" in f.all, "the message that names it", 20)
    def look(name):
        shot = p.shot(f"phone-{name}.png")
        w, tall = side.png_size(shot)
        return w, tall, subprocess.run([side.FFMPEG, "-v", "error", "-i", str(shot), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, check=True).stdout
    def reds(l):
        w, tall, px = l
        return [(x, y) for y in range(int(60 * p.dp), tall, 12) for x in range(0, w, 12) if px[(y * w + x) * 3] > 170 and px[(y * w + x) * 3 + 1] < 70 and px[(y * w + x) * 3 + 2] < 60]
    end = time.time() + 20
    while len(at_red := reds(look("far-film-face"))) < 60:
        if time.time() > end:
            raise Wrong(f"its first picture isn't there before it's played: {len(at_red)} red spots")
        time.sleep(1)
    x, y = at_red[len(at_red) // 2]
    p.press((x / p.dp, y / p.dp))
    began = time.time()
    playing = lambda f: (m := re.search(r"0:(\d\d) / 0:(39|40)", f.all)) and int(m[1])
    p.until(lambda f: (playing(f) or 0) >= 1, "it to play", 20)
    print(f"          a film of {size / 1e6:.0f} MB plays {time.time() - began:.1f} s after it's pressed", flush=True)
    def bar(name):
        """Its line, left to right: grey (here), dim (not), or the accent's (played)."""
        w, tall, px = look(name)
        mute = p.now.find("Mute").rect
        row = int(mute.cy * p.dp)
        left, right = int(p.now.find("Pause").rect.right * p.dp), int(p.now.find("Pause").rect.right * p.dp + (p.wide - 32 - 56 - 90) * p.dp)
        out = []
        for x in range(left + 12, right, 3):
            r, g, b = px[(row * w + x) * 3:(row * w + x) * 3 + 3]
            out.append("played" if b > r + 40 else "here" if r > 95 else "not")
        return out
    first = bar("far-film-plays")
    if "here" not in first or "not" not in first:
        raise Wrong(f"its bar doesn't show how much is here: {first[::8]}")
    line = p.now.find("Pause").rect
    to = line.right + (p.wide - 32 - 56 - 90) * 0.7
    p.press((to, line.cy))
    at_ = p.until(lambda f: (n := playing(f)) and n > 20 and n, "it to go on from there", 25)
    p.until(lambda f: (playing(f) or 0) > at_, "it to play there", 20)
    p.shot("phone-far-film-later.png")
    p.key("back")
    p.until(lambda f: "lanterns.mp4" in f.all, "the chat again")


def far_clip(p):
    "A clip of 5 MB on another host moves soon after it is pressed, goes on from wherever it is put, and from there too once it has come to its end"
    import side
    chat = p.rig.ids["attic/scratch"]
    with contextlib.closing(p.rig.host("attic")) as h:
        at = pathlib.Path(h.chats()[chat]["cwd"]) / "harbour.mp4"
        at.parent.mkdir(parents=True, exist_ok=True)
        # (what says where everything is comes at its end, as a camera writes it; a whole picture each ten seconds, as in recordings of screens)
        subprocess.run([side.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=960x540:d=25:r=30,noise=alls=18:allf=t", "-f", "lavfi", "-i", "sine=f=330:d=25",
                        "-c:v", "libx264", "-preset", "veryfast", "-b:v", "1500k", "-maxrate", "1500k", "-bufsize", "3M", "-g", "300", "-pix_fmt", "yuv420p", "-c:a", "aac", str(at)], check=True)
        size = at.stat().st_size
        h.ask("input", session=chat, msg={"type": "user", "message": {"role": "user", "content": "SAY The harbour is harbour.mp4 now."}})
    p.go("Mend the attic window")
    p.until(lambda f: "harbour.mp4" in f.all, "the message that names it", 20)
    time.sleep(6)      # (its first picture, which reads some of it by itself)
    playing = lambda f: (m := re.search(r"0:(\d\d) / 0:2[45]", f.all)) and int(m[1])
    p.press("Play harbour.mp4")
    p.until(lambda f: (playing(f) or 0) >= 6, "it to play", 40)
    line = p.now.find("Pause").rect
    def put(share):
        p.press((line.right + 12 + (p.wide - 32 - 56 - 90 - 12) * share, line.cy))
        return int(share * 25)
    # (paused, it stays where it's put, and goes on from there; how wide its line is is a guess)
    p.press((line.cx, line.cy))
    p.until(lambda f: "Play harbour.mp4" in f.all, "it to be paused")
    for share in (0.1, 0.7, 0.2, 0.8):
        to = put(share)
        p.until(lambda f: (n := playing(f)) is not None and abs(n - to) <= 2, f"it to be at {to} s", 15)
    p.press((line.cx, line.cy))
    p.until(lambda f: (playing(f) or 0) > 21, "it to go on from there", 20)
    p.until(lambda f: (playing(f) or 0) >= 24 and "Play harbour.mp4" in f.all, "its end", 20)
    to = put(0.3)
    p.until(lambda f: to < (playing(f) or 0) < 24 and "Pause" in f.all, "it to go on from where it's put, once it has ended", 20)
    p.shot("phone-far-clip.png")
    p.key("back")


def big_film(p):
    "A tall film of 20 Mbit a second on another host, whose first picture alone is half a megabyte, plays soon after it is pressed, also from its middle"
    import side
    chat = p.rig.ids["attic/scratch"]
    with contextlib.closing(p.rig.host("attic")) as h:
        at = pathlib.Path(h.chats()[chat]["cwd"]) / "trestle.mp4"
        at.parent.mkdir(parents=True, exist_ok=True)
        # (what says where everything is comes first, as an editor's export has it, and the first pictures before any sound: the player begins while
        # it still waits for more)
        subprocess.run([side.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=1080x1920:d=20:r=24,noise=alls=60:allf=t", "-f", "lavfi", "-i", "sine=f=330:d=20",
                        "-c:v", "libx264", "-preset", "veryfast", "-bf", "3", "-b:v", "20M", "-maxrate", "24M", "-bufsize", "20M", "-pix_fmt", "yuv420p", "-c:a", "aac",
                        "-movflags", "+faststart", str(at)], check=True)
        h.ask("input", session=chat, msg={"type": "user", "message": {"role": "user", "content": "SAY The trestle is trestle.mp4 now."}})
    p.go("Mend the attic window")
    p.until(lambda f: "trestle.mp4" in f.all, "the message that names it", 20)
    time.sleep(6)      # (its first picture, which reads some of it by itself)
    playing = lambda f: (m := re.search(r"0:(\d\d) / 0:(?:19|20)", f.all)) and int(m[1])
    p.press("Play trestle.mp4")
    p.until(lambda f: (playing(f) or 0) >= 4, "it to play", 30)
    p.shot("phone-big-film.png")
    line = p.now.find("Pause").rect
    p.press((line.right + 12 + (p.wide - 32 - 56 - 90 - 12) * 0.7, line.cy))
    p.until(lambda f: (playing(f) or 0) >= 16, "it to go on from there", 25)
    p.key("back")
    p.until(lambda f: "0:20" not in f.all or "trestle.mp4" in f.all, "the chat again", 10)


def this_phone(p):
    "This phone: a key made in Android's keystore is an ssh key, whole; a new one takes its place once it's said so; its name is kept over a restart"
    def page():
        p.press("=This phone")
        p.see("Key Material")
    def line():
        """The key's line as it's on the clipboard, and what ssh-keygen says of it."""
        p.press("=Copy")
        whole = "".join(l.text for l in p.now.lines)
        m = re.search(r"ecdsa-sha2-nistp256\s*([A-Za-z0-9+/=\s]+?)\s*baude@[A-Za-z0-9._-]+", whole)
        if not m:
            raise Wrong(f"no key on the page: {whole[:300]}")
        key = "ecdsa-sha2-nistp256 " + re.sub(r"\s", "", m[1]) + " made@test"
        said = subprocess.run(["ssh-keygen", "-l", "-f", "-"], input=key + "\n", capture_output=True, text=True)
        if said.returncode or "(ECDSA)" not in said.stdout or not said.stdout.startswith("256 "):
            raise Wrong("ssh-keygen doesn't take it")
        return said.stdout.split()[1]
    page()
    p.press("=Make Key")
    p.see("New Key", 20)
    p.shot("phone-this.png")
    first = line()
    p.press("=Share")
    p.until(lambda f: "ChooserActivity" in _front(p) or "intentresolver" in _front(p), "Android's share sheet", 20)
    p.shot("phone-share-key.png")
    p.key("back")
    p.see("Key Material")
    p.press("=New Key")
    p.see("Make a new key?")
    p.press("=Cancel")
    if line() != first:
        raise Wrong("Cancel made another key")
    p.press("=New Key")
    p.press("=Make Key")
    p.until(lambda f: not f.find("Make a new key?") and f.find("New Key"), "the new key", 20)
    second = line()
    if second == first:
        raise Wrong("New Key left the old one")
    p.press("Name ")
    p.see("Rename ")
    p.key("ctrl+a")
    p.type("Hall phone")
    p.press("=Rename")
    p.see("Name Hall phone")
    p.again()
    page()
    p.see("Name Hall phone")
    if line() != second:
        raise Wrong("its key isn't the one it had before it was started again")


PAGE = """<!doctype html><meta name=viewport content="width=device-width"><title>The clock shop</title><body style="font:18px sans-serif;margin:20px">
<h1>The clock shop</h1><label>Which clock <input id=which></label> <button onclick="said.textContent = 'Mended: ' + which.value">Mend it</button><p id=said>Nothing yet</p>
<button onclick="said.textContent = confirm('Sell it?') ? 'Sold' : 'Kept'">Sell it</button><p style="margin-top:1500px">The far end</p>"""


def browser(p):
    "A Bot's browser on the phone: its tools read, type, click, scroll and see a page there, at the phone's own size; its person's touch is told; closed, the host's told"
    import http.server
    class Site(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200); self.send_header("Content-Type", "text/html"); self.end_headers(); self.wfile.write(PAGE.encode())
        def log_message(self, *_): pass
    site = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
    threading.Thread(target=site.serve_forever, daemon=True).start()
    @contextlib.contextmanager
    def on():
        with contextlib.closing(p.rig.host()) as h:     # (one for each thing asked: a host ends one that leaves its pings)
            yield h
    def chats():
        with on() as h: return h.chats().values()
    bot = next(s for s in chats() if (s.get("bot") or {}).get("name") == "Juniper")
    def listed(): return next(s for s in chats() if s["id"] == bot["id"]).get("on_phone")
    def does(op, **m):
        with on() as h: r = h.ask("emission", bot={"id": bot["id"], "name": "Juniper"}, call={"op": op, **m})
        if "error" in r or "error" in (r.get("result") or {}):
            raise Wrong(f"{op}: {json.dumps(r)[:400]}")
        return r["result"]
    def within(ready, what, s=30):
        end = time.time() + s * rigs.longer()
        while not (got := ready()):
            if time.time() > end:
                raise Wrong(f"{what} never came")
            time.sleep(0.5)
        return got
    try:
        p.adb("reverse", f"tcp:{site.server_address[1]}", f"tcp:{site.server_address[1]}")
        p.go("Juniper")
        p.box
        _top_buttons(p, "Juniper's browser on this phone")
        p.press("=Browser", kind="control")
        lock = p.see("=Read-only", kind="control").rect
        if abs(p.wide - lock.right - 6) > 1:
            raise Wrong(f"Browser toolbar right edge at {lock.right} on a phone {p.wide} wide")
        p.shot("phone-browser-page.png")
        p.press("Juniper's browser on this phone")
        within(listed, "its host saying its browser's on a phone")
        got = does("navigate", url=f"http://127.0.0.1:{site.server_address[1]}/")
        if got["title"] != "The clock shop" or "on a phone now" not in got.get("note", ""):
            raise Wrong(f"navigate answered {json.dumps(got)[:300]}")
        page = does("read_page")["page"]
        ref = lambda name: re.search(name + r".*?(ref_p\d+)", page)[1]
        does("type", ref=ref("textbox"), text="Grandfather é")
        if "Mended: Grandfather é" not in json.dumps(does("click", ref=ref("Mend it")), ensure_ascii=False) + does("get_text")["text"]:
            raise Wrong("what was typed and pressed isn't on the page")
        shot = does("screenshot")
        pathlib.Path(HERE.parent / ".tmp/shots/phone-browser-seen.png").write_bytes(base64.b64decode(shot["image"]))
        size = does("javascript", text="innerWidth")["result"]
        if abs(size - p.wide * 1.2) > 14 or shot["width"] >= shot["height"]:
            raise Wrong(f"its page is {size} wide on a phone {p.wide * 1.2:.0f} wide")
        if does("scroll", dy=900)["scrolled"]["y"] < 300:
            raise Wrong("the wheel didn't turn")
        does("scroll", dy=-2000)
        does("click", ref=ref("Sell it"))
        p.see("Sell it?")
        p.shot("phone-browser.png")
        p.press("=OK")
        within(lambda: "Sold" in does("get_text")["text"], "the person's OK")
        if len(does("save_pdf").get("path", "")) < 5:
            raise Wrong("no PDF")
        # (a touch of its person's is told once)
        p.press("Mend it")
        if "touched the page" not in does("tabs").get("note", ""):
            raise Wrong("the Bot isn't told of a touch")
        # (its person's passwords: taken from a browser's CSV into a file that says none of them)
        said = base64.b64encode(b'name,url,username,password\r\n"The shop",https://shop.example/login,juniper,"made, up"\r\n,http://plain.example,x,y\r\n').decode()
        p.sh(f"echo {said} | base64 -d > /sdcard/Download/passwords.csv")
        p.press("=Juniper")
        p.press("=Import Chrome or Firefox passwords…")
        p.press("Show roots")                   # (Android's own picker of files)
        p.press("=Downloads")
        p.press("passwords.csv")
        p.see("=Juniper", 15)
        p.press("=Juniper")
        p.shot("phone-browser-passwords.png")
        p.press("=Fill saved password…")
        p.shot("phone-browser-fill.png")
        p.sh("rm /sdcard/Download/passwords.csv")
        p.sh("input keyevent 4")
        within(lambda: not listed(), "its host hearing it's closed")
        p.box
        # (last: the link through adb goes as it starts again)
        p.adb("root")
        time.sleep(3)
        kept = within(lambda: p.sh("ls /data/data/baude.blood/no_backup | grep vault"), "the passwords kept").strip()
        if "shop" in (held := p.sh(f"base64 /data/data/baude.blood/no_backup/{kept}; strings /data/data/baude.blood/no_backup/{kept}")) or not held:
            raise Wrong("the passwords are kept as they are")
    finally:
        site.shutdown()


def upgrade(p):
    """The next signed APK replaces this one offline. Its SSH host, key, unsent message and next draft survive."""
    code = int(re.search(r"versionCode=(\d+)", p.sh("dumpsys package baude.blood"))[1])
    if p.next_apk:
        apk = pathlib.Path(p.next_apk)
    else:
        apk = p.rig.root / "upgrade.apk"
        subprocess.run(["sh", str(HERE.parent / "android/build.sh"), "--again", str(apk)], env={**os.environ, "CODE": str(code + 1)}, check=True)
    with _sshd(p) as (port, keys, fingerprint, server):
        _by_ssh(p, port, keys, fingerprint)
        p.see("Juniper", 60)
        p.go("Repaint the hands")
        p.box
        server.stop()
        try:
            time.sleep(2)
            _send(p, "the lamp is in the attic")
            p.press(p.box)
            p.type("another thought")
            p.key("back")
            p.key("home")
            time.sleep(2)
            if any("the lamp is in the attic" in json.dumps(r) for r in p.rig.said("scratch")):
                raise Wrong("the message went before replacement")
            result = p.adb("install", "-r", str(apk))
            if b"Success" not in result:
                raise Wrong(f"couldn't replace the APK: {result}")
            after = int(re.search(r"versionCode=(\d+)", p.sh("dumpsys package baude.blood"))[1])
            if after <= code:
                raise Wrong(f"the version didn't go up: {code} to {after}")
            print(f"          installed {after} over {code}", flush=True)
            p.again()
        finally:
            server.start()
        p.see("Juniper", 60)
        p.go("Repaint the hands")
        p.until(lambda f: _in_box(f, "another thought"), "the draft after replacement")
        if _on_host(p, "the lamp is in the attic", "user", 60, "the queued message") != 1:
            raise Wrong("the queued message came more than once")


def chat_apk(p):
    """Pressing a new APK in a reply brings Android's installer and the draft survives the update."""
    code = int(re.search(r"versionCode=(\d+)", p.sh("dumpsys package baude.blood"))[1])
    with contextlib.closing(p.rig.host("workshop")) as h:
        chat = p.rig.ids["scratch"]
        at = pathlib.Path(h.chats()[chat]["cwd"]) / "later.apk"
        at.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["sh", str(HERE.parent / "android/build.sh"), "--again", str(at)], env={**os.environ, "CODE": str(code + 1)}, check=True)
        h.ask("input", session=chat, msg={"type": "user", "message": {"role": "user", "content": "SAY Install [later.apk](./later.apk)"}})
    p.go("Repaint the hands")
    p.press(p.box)
    p.type("keep this thought")
    p.key("back")
    _keyboard(p, False, "the keyboard still covers the reply")
    time.sleep(2)
    p.see("later.apk")
    p.shot("phone-apk-link.png")
    link = max((l for l in p.now.lines if "later.apk" in l.text), key=lambda l: l.rect.cy).rect
    p.press((76, link.cy))  # "later.apk" after "Install " (a reader gets the whole row)
    p.until(lambda f: f.find("=Settings") or f.find("=Update") or "Allow from this source" in f.all, "Android's installer", 100)
    p.shot("phone-apk-install.png")
    if p.now.find("=Settings"):
        p.press("=Settings")
        p.see("Allow from this source", 30)
    if "Allow from this source" in p.now.all:
        p.press("Allow from this source")
        p.key("back")
    p.see("=Update", 45)
    p.press("=Update")
    _till(lambda: f"versionCode={code + 1} " in p.sh("dumpsys package baude.blood"), "the update didn't take", 90)
    # Android publishes the version before it finishes stopping the old activity.
    time.sleep(4)
    p.sh(f"am start -W -n {p.app}/.MainActivity")
    p.see("Juniper", 40)
    p.go("Repaint the hands")
    p.until(lambda f: _in_box(f, "keep this thought"), "the draft after updating")


def updates(p):
    "It finds a newer version of itself that's signed, says Update, and once that's pressed Android puts it in place; one by another key never is"
    import http.server
    sys.path.insert(0, str(HERE))
    from signing import signed
    seed, there = b"made up for tests, never a key..", HERE.parent / ".tmp/feed"
    shutil.rmtree(there, ignore_errors=True)
    there.mkdir(parents=True)
    got = []
    code = int(re.search(r"versionCode=(\d+)", p.sh("dumpsys package baude.blood"))[1])
    made = subprocess.run(["sh", str(HERE.parent / "android/build.sh"), "--again", str(there / "next.apk")], env={**os.environ, "CODE": str(code + 1), "NAME": "1.0.next"}, capture_output=True, text=True)
    if made.returncode:
        raise Wrong("no next version to find: " + made.stderr[-300:])
    body = (there / "next.apk").read_bytes()
    r = dict(code=code + 1, name="1.0.next", file="sent/next.apk", size=len(body), sha=hashlib.sha256(body).hexdigest())
    public, sig = signed(seed, f"baude app 1\nbaude.blood\nandroid-arm64\n{r['code']}\n{r['name']}\n{r['file']}\n{r['size']}\n{r['sha']}\n\n\n\n".encode())
    def feed(by): (there / "apps.json").write_text(json.dumps({"apps": [{"app": "baude.blood", "target": "android-arm64", "versionCode": r["code"], "versionName": r["name"], "file": r["file"], "size": r["size"], "sha256": r["sha"], "sig": base64.b64encode(by).decode()}]}))
    class Site(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a): super().__init__(*a, directory=str(there))
        def log_message(self, how, *a): got.append(how % a)
        def do_GET(self):
            # (as GitHub does with a release's files: they lie somewhere else)
            if not self.path.startswith("/sent/"): return super().do_GET()
            self.send_response(302)
            self.send_header("Location", self.path[5:])
            self.end_headers()
    site = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
    threading.Thread(target=site.serve_forever, daemon=True).start()
    port = site.server_address[1]
    try:
        p.adb("root")                           # (adb starts again, and its links with it)
        time.sleep(3)
        p.adb("reverse", f"tcp:{port}", f"tcp:{port}")
        at = "/data/data/baude.blood/files/kept/settings.json"
        def settings():
            p.sh("am force-stop baude.blood")
            now = json.loads(p.sh(f"cat {at} 2>/dev/null") or "{}")
            now["update_feed"] = {"url": f"http://127.0.0.1:{port}/apps.json", "key": base64.b64encode(public).decode()}
            said = base64.b64encode(json.dumps(now).encode()).decode()
            p.sh(f"mkdir -p $(dirname {at}); echo {said} | base64 -d > {at}; chown -R $(stat -c %U:%G /data/data/baude.blood) /data/data/baude.blood/files/kept; restorecon -R /data/data/baude.blood/files")
            p.sh("am start -W -n baude.blood/.MainActivity")
        feed(sig[:-1] + bytes([sig[-1] ^ 1]))
        settings()
        end = time.time() + 60 * rigs.longer()
        while not any("apps.json" in g for g in got):
            if time.time() > end:
                raise Wrong(f"the feed was never asked for: {p.sh(f'ls -lZ {at}; cut -c1-300 {at}')}")
            time.sleep(1)
        time.sleep(6)                           # (a version that isn't signed as it should be is said in Settings, and never fetched)
        p.see("Juniper")
        if p.now.find("=Update") or any("next.apk" in g for g in got):
            raise Wrong("one signed with another key is offered, or was fetched")
        feed(sig)
        p.sh("appops set baude.blood REQUEST_INSTALL_PACKAGES allow")
        settings()
        p.until(lambda f: f.find("=Update"), "Update at the list's foot", 60)
        p.shot("phone-update.png")
        p.press("=Update")
        end = time.time() + 90 * rigs.longer()
        while f"versionCode={code + 1} " not in p.sh("dumpsys package baude.blood"):
            if time.time() > end:
                raise Wrong(f"it's still version {code}")
            if (yes := p.sh("uiautomator dump /sdcard/w.xml >/dev/null 2>&1; cat /sdcard/w.xml")) and "Do you want to update this app" in yes:
                p.press("=Update")
            time.sleep(2)
        # (Android says the new version before it has ended the old one, and ends what's opened meanwhile with it. That's no crash: a crash is said)
        p.sh("logcat -b crash -c")
        for again in (True, False):
            time.sleep(3)
            p.sh("am start -W -n baude.blood/.MainActivity")
            try:
                p.see("Juniper", 30)
                break
            except Wrong:
                crash = p.sh("logcat -b crash -d")
                if "baude.blood" in crash:
                    raise Wrong("the new version crashed: " + crash[-1500:])
                if not again:
                    raise
        if p.now.find("=Update"):
            raise Wrong("it says Update still")
    finally:
        site.shutdown()


def _host_pick(p):
    """The button beside New session that says the host: its tip says what it is."""
    f = p.until(lambda f: f.find("The host a new session is made on"), "the host picker") and p.now
    n = next(i for i, l in enumerate(f.lines) if "The host a new session is made on" in l.text)
    return f.lines[n + 1]                       # (the host's name on it)


class _Feed:
    """A made-up release site on this machine, with a made-up key; what the phone fetched from it is in `got`."""
    def __init__(self, p):
        import http.server
        sys.path.insert(0, str(HERE))
        from signing import signed
        self.p, self.signed, self.got = p, signed, []
        self.there = HERE.parent / ".tmp/feed"
        shutil.rmtree(self.there, ignore_errors=True)
        self.there.mkdir(parents=True)
        me = self
        class Site(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *a): super().__init__(*a, directory=str(me.there))
            def log_message(self, *_): me.got.append(self.path)
            def do_GET(self):
                if not self.path.startswith("/sent/"): return super().do_GET()
                self.send_response(302)
                self.send_header("Location", self.path[5:])
                self.end_headers()
        self.site = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
        threading.Thread(target=self.site.serve_forever, daemon=True).start()
        self.port, self.public = self.site.server_address[1], ""
        p.adb("root")                           # (adb starts again, and its links with it)
        time.sleep(3)
        p.adb("reverse", f"tcp:{self.port}", f"tcp:{self.port}")
        self.has(None)

    def code(self): return int(re.search(r"versionCode=(\d+)", self.p.sh(f"dumpsys package {self.p.app}"))[1])

    def has(self, code, good=True):
        """The site has that version, signed as the app is and by the key it was told of, or (not `good`) by nobody it knows. None: nothing newer."""
        apps, body = [], b"-"
        if code:
            made = subprocess.run(["sh", str(HERE.parent / "android/build.sh"), "--again", str(self.there / f"v{code}.apk")], env={**os.environ, "CODE": str(code), "NAME": f"1.0.{code}"}, capture_output=True, text=True)
            if made.returncode:
                raise Wrong("no next version to find: " + made.stderr[-300:])
            body = (self.there / f"v{code}.apk").read_bytes()
        name, file, sha = f"1.0.{code}", f"sent/v{code}.apk", hashlib.sha256(body).hexdigest()
        self.public, sig = self.signed(b"made up for tests, never a key..", f"baude app 1\n{self.p.app}\nandroid-arm64\n{code}\n{name}\n{file}\n{len(body)}\n{sha}\n\n\n\n".encode())
        if code:
            sig = sig if good else sig[:-1] + bytes([sig[-1] ^ 1])
            apps = [{"app": self.p.app, "target": "android-arm64", "versionCode": code, "versionName": name, "file": file, "size": len(body), "sha256": sha, "sig": base64.b64encode(sig).decode()}]
        (self.there / "apps.json").write_text(json.dumps({"apps": apps}))

    def told(self, metered=False):
        """The app's told where to look, and started again."""
        at, p = f"/data/data/{self.p.app}/files/kept/settings.json", self.p
        p.sh(f"am force-stop {p.app}")
        now = json.loads(p.sh(f"cat {at} 2>/dev/null") or "{}")
        if metered: now["metered_updates"] = True
        now["update_feed"] = {"url": f"http://127.0.0.1:{self.port}/apps.json", "key": base64.b64encode(self.public).decode()}
        said = base64.b64encode(json.dumps(now).encode()).decode()
        p.sh(f"mkdir -p $(dirname {at}); echo {said} | base64 -d > {at}; chown -R $(stat -c %U:%G /data/data/{p.app}) /data/data/{p.app}/files/kept; restorecon -R /data/data/{p.app}/files")
        p.sh(f"am start -W -n {p.app}/.MainActivity")

    def looks(self):
        """The hourly look, now, the app ended by Android before it; what the site was asked for by it."""
        p = self.p
        p.key("home")
        time.sleep(1)
        p.sh(f"am kill {p.app}")
        _till(lambda: not p.sh(f"pidof {p.app}").strip(), "Android didn't end it", 10)
        n = len(self.got)
        said = p.sh(f"cmd jobscheduler run -f {p.app} {0x0BA0DE}")
        _till(lambda: len(self.got) > n, f"it never looked: {tidy(said)}", 20)
        time.sleep(5)
        return self.got[n:]


def hourly_tap(p):
    "Update from a notification reaches a restored activity and installs without a second tap inside the app"
    hourly(p, tap_only=True)


def hourly(p, tap_only=False):
    "A newer version is found by an hourly look with the app ended, told of once, and put in place from the notification's Update, which says so after; one by another key isn't, and on a metered network none is fetched till the switch in Settings is on"
    def metered(on):
        p.sh(f"svc data disable; cmd netpolicy set metered-network AndroidWifi {str(on).lower()}")
        wifi = lambda: next((l for l in p.sh("dumpsys connectivity").splitlines() if "NetworkAgentInfo" in l and "WIFI" in l and "VALIDATED" in l), "") or next((l for l in p.sh("dumpsys connectivity").splitlines() if "NetworkAgentInfo" in l and "WIFI" in l), "")
        _till(lambda: (l := wifi()) and ("NOT_METERED" in l) != on, lambda: f"the network isn't metered {on}: {wifi()[:300]}", 40)
    def shade(name):
        p.sh("cmd statusbar expand-notifications")
        time.sleep(1.5)
        p.shot("phone-hourly-shade.png")
        # Android's whole shade also matches the notification by its children's words.
        at = p.until(lambda f: f.find(name, kind="text"), f"{name} in the shade").rect
        p.sh(f"input tap {p.px(at.cx, at.cy)}")
    p.sh(f"pm grant {p.app} android.permission.POST_NOTIFICATIONS; appops set {p.app} REQUEST_INSTALL_PACKAGES allow")
    feed = _Feed(p)
    ready = lambda: any("A new version is ready" in n for n in _notes(p))
    try:
        was = feed.code()
        feed.told(metered=tap_only)
        _till(lambda: feed.got, "it never looked at the site", 30)
        time.sleep(2)
        feed.has(was + 1, good=False)
        feed.looks()
        if ready() or any(".apk" in g for g in feed.got):
            raise Wrong(f"one signed by another key was taken: {feed.got}")
        feed.has(was + 1)
        if not tap_only:
            metered(True)
            if any(".apk" in g for g in feed.looks()) or ready():
                raise Wrong("it was fetched on a metered network")
            metered(False)
        feed.looks()
        _till(ready, lambda: f"nothing's told of: {_notes(p)}, fetched {feed.got}", 20)
        shade("=Update")
        _till(lambda: feed.code() == was + 1, "it's the old version still", 60)
        _till(lambda: any("Baude updated" in n for n in _notes(p)), lambda: f"nothing says it was updated: {_notes(p)}", 20)
        if ready():
            raise Wrong("in place, it's still told of as ready")
        shade("Baude updated")
        p.until(lambda f: f.find("Juniper"), "the new one, opened from there", 30)
        if tap_only: return
        metered(True)
        feed.has(was + 2)
        n = len(feed.got)
        p.again()
        p.until(lambda f: f.find("=Update"), "Update at the list's foot, not fetched yet", 40)
        if any(".apk" in g for g in feed.got[n:]):
            raise Wrong("in front, it was fetched on a metered network")
        at = _setting(p, "Update on metered connections")
        p.press((p.wide - 45, at.rect.cy))
        p.shot("phone-hourly-switch.png")
        _till(lambda: any(".apk" in g for g in feed.got[n:]), "the switch is on, and nothing's fetched", 30)
    finally:
        feed.site.shutdown()
        if not tap_only: p.sh("cmd netpolicy set metered-network AndroidWifi false; svc data enable")


def agents(p):
    "A chat that runs on the phone: its model is one a host of the mesh serves; a file it writes is asked about first; This phone lists it, moves it to its trash and brings it back"
    import http.server
    asked = []
    class Model(http.server.BaseHTTPRequestHandler):
        """Made up: writes a file when first asked, says so once it's written."""
        def log_message(self, *_): pass
        def do_GET(self):
            body = b'{"object":"list","data":[{"id":"quill","object":"model"}]}'
            self.send_response(200); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
        def do_POST(self):
            q = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            asked.append(q)
            done = q["messages"][-1]["role"] == "tool"
            says = [{"content": "The note "}, {"content": "is kept."}] if done else [{"tool_calls": [{"index": 0, "id": "c1", "function": {"name": "Write", "arguments": json.dumps({"file_path": "note.txt", "content": "wind it"})}}]}]
            self.send_response(200); self.send_header("Content-Type", "text/event-stream"); self.end_headers()
            for d in says:
                self.wfile.write(b"data: " + json.dumps({"id": "a", "choices": [{"delta": d}]}).encode() + b"\n\n"); self.wfile.flush(); time.sleep(0.2)
            self.wfile.write(b"data: " + json.dumps({"id": "a", "choices": [{"delta": {}, "finish_reason": "stop" if done else "tool_calls"}], "usage": {"prompt_tokens": 9, "completion_tokens": 3}}).encode() + b"\n\ndata: [DONE]\n\n")
    site = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        with contextlib.closing(p.rig.host("workshop")) as h:
            h.ask("endpoint_add", id="quills", url=f"http://127.0.0.1:{site.server_address[1]}/v1", name="Quills")
        name = p.sh("settings get global device_name").strip()
        p.press("=This phone")
        name = re.search(r"Name (.+)", next(c.name for c in p.see("Name ") and p.now.controls if (c.name or "").startswith("Name ")))[1]
        p.press("=Back")
        p.see("New session")
        p.press(_host_pick(p))
        p.press(f"={name}")
        p.press("=New session")
        p.see("quill", 30)
        p.shot("phone-agents-new.png")
        box = p.until(lambda f: next((c for c in f.controls if c.role == "field"), None), "the message box")
        p.press(box)
        p.type("Keep a note about the clock")
        _press_send(p)
        p.see("=Allow", 40)
        p.shot("phone-agents-ask.png")
        if not asked or [m["role"] for m in asked[0]["messages"]] != ["system", "user"] or "note about the clock" not in json.dumps(asked[0]["messages"][1]):
            raise Wrong(f"the model was asked {json.dumps(asked)[:400]}")
        p.press("=Allow")
        p.see("The note is kept.", 40)
        p.shot("phone-agents.png")
        if asked[-1]["messages"][-1].get("content") != "Wrote note.txt (7 bytes)":
            raise Wrong(f"its tool answered {asked[-1]['messages'][-1]}")
        p.again()                               # (the app ended: the chat is on the phone, not in the app's memory)
        p.press("=This phone")
        p.see("=Chats", 20)
        p.see("Keep a note about the clock")
        p.shot("phone-agents-page.png")
        p.press("=Move to Trash")
        p.see("this phone's trash")
        p.press(next(c for c in reversed(p.now.controls) if (c.name or "").strip() == "Move to Trash"))
        p.see("=Restore", 20)
        p.shot("phone-agents-trash.png")
        p.press("=Restore")
        p.until(lambda f: not f.find("=Restore") and f.find("Keep a note about the clock"), "the chat back in its list", 20)
        p.press("Keep a note about the clock")
        p.see("The note is kept.", 20)
    finally:
        site.shutdown()


def _menu(p, name, low=True):
    """That row of the main menu, which is longer than the screen: `low` for one near its end."""
    p.press("=Menu")
    p.until(lambda f: f.find("Kubernetes"), "the menu")
    if low:
        p.sh(f"input swipe {p.px(200, 480)} {p.px(200, 160)} 300")
        time.sleep(1.5)
    p.press(name)


# ------------------------------------------------------------------------------------------------------------- Hey Meta --
WAKE_SAID = HERE.parent / ".tmp/wake-said"      # (test/wake/said.py's: macOS's voices under road noise made by ffmpeg)
WAKE_DIR = "/sdcard/Android/data/baude.blood/files/wake"


def _wake_on(p):
    return "isForeground=true foregroundId=7 types=0x00000080" in p.sh("dumpsys activity services baude.blood/.Wake")


def _wake_say(p, wav):
    """The rig build's microphone (WAKE_RIG=1): this file is what it hears next."""
    p.adb("push", str(wav), WAKE_DIR + "/say.tmp")
    p.sh(f"mv {WAKE_DIR}/say.tmp {WAKE_DIR}/say.wav")


def _back_till_quiet(p):
    """Back, as many times as it takes (the keyboard may be up over Meta's box first), till Meta has stopped listening."""
    for _ in range(3):
        p.key("back")
        try:
            return _till(lambda: not _mic_on(p), "", 5)
        except Wrong:
            pass
    raise Wrong("Meta still listening after Back")


def _wake_heard(p):
    return p.adb("logcat", "-d", "-s", "Baude:I").decode(errors="replace").count("Hey Meta heard")


def _wake_row(p):
    _menu(p, "Settings")
    p.until(lambda f: f.find("Subscriptions"), "Settings")
    p.press("General")
    time.sleep(1)
    for _ in range(8):
        f = p.until(lambda f: f.all and f, "Settings")
        if any(c.name == "Hey Meta" and c.role not in ("", "text", "label") for c in f.controls):
            return
        p.sh(f"input swipe {p.px(200, 600)} {p.px(200, 300)} 500")
        time.sleep(1)
    raise Wrong("no Hey Meta row in Settings")


def hey_meta(p):
    "Hey Meta: Settings' switch asks for the microphone and notifications and listens, shown in use; heard with another app in front, Baude comes up over it with Meta listening, which hears what was said straight after it; with the screen off, the screen comes on and the same; talk without it wakes nothing; after an update one tap on a notification has it listening again; the notification's Turn Off ends it"
    if not (HERE.parent / "android/out/Wake.java").exists():
        raise Wrong("needs the rig build: WAKE_RIG=1 OWNER=0 sh android/build.sh")
    subprocess.run([sys.executable, "-I", str(HERE / "wake/said.py"), str(WAKE_SAID)], check=True)
    app = p.app
    p.sh(f"pm revoke {app} android.permission.RECORD_AUDIO; pm revoke {app} android.permission.POST_NOTIFICATIONS; appops set {app} SYSTEM_ALERT_WINDOW default")
    p.again()
    _wake_row(p)
    p.shot("phone-hey-meta-off.png")
    switch = lambda f: next((c for c in f.controls if c.name == "Hey Meta" and c.role not in ("", "text", "label")), None)
    p.press(p.until(switch, "Hey Meta's switch"))
    # (Android asks for each, there and then)
    for _ in range(2):
        allow = p.until(lambda f: next((c for c in f.controls if (c.name or "").replace("’", "'") in ("While using the app", "Allow")), None), "Android asking for the microphone, then notifications")
        p.press(allow)
        time.sleep(1)
    _till(lambda: _wake_on(p), "no microphone service with its notification", 20)
    note = p.sh("dumpsys notification --noredact | grep -A3 'pkg=baude.blood .*id=7 '")
    if "channel=wake" not in note:
        raise Wrong("no Hey Meta notification: " + note[:300])
    p.until(lambda f: f.find("Display over other apps", kind="text"), "the row asking for Display over other apps")
    p.sh(f"input swipe {p.px(200, 600)} {p.px(200, 350)} 500")
    time.sleep(1)
    p.shot("phone-hey-meta-on.png")
    p.press("=Allow")
    p.until(lambda f: "Display over other apps" in f.all and app not in _front(p), "Android's page for Display over other apps", 10)
    p.sh(f"appops set {app} SYSTEM_ALERT_WINDOW allow")
    p.key("back")
    p.until(lambda f: f.find("Hey Meta") and not f.find("Display over other apps", kind="text"), "the row once it's allowed", 15)
    p.key("back")
    p.until(lambda f: f.find("Inbox"), "the list, Settings closed")
    # (another app in front: Android's Settings)
    p.adb("logcat", "-c")
    p.sh("am start -W -a android.settings.SETTINGS")
    _till(lambda: app not in _front(p), "Android's settings in front")
    _wake_say(p, WAKE_SAID / "hey-meta-garden-road.wav")
    _till(lambda: _wake_heard(p) == 1, "Hey Meta not heard", 15)
    _till(lambda: app in _front(p), "Baude not brought up over the other app", 10)
    p.shot("phone-hey-meta-up.png")
    # (Meta listening, the power button's way in; what was said straight after the words is the first it hears)
    _till(lambda: _mic_on(p), "Meta isn't listening", 10)
    p.until(lambda f: "bring me to the" in f.all.lower(), "what was said after Hey Meta heard by Meta, from its first word", 15)
    p.shot("phone-hey-meta-after.png")
    p.until(lambda f: "garden chat" in f.all.lower(), "all of what was said after Hey Meta, with Meta", 30)
    _back_till_quiet(p)
    # (the screen off, Baude behind: it comes on, with Meta listening; this emulator has no lock but the swipe)
    p.key("home")
    p.sh("input keyevent KEYCODE_SLEEP")
    _till(lambda: "mWakefulness=Asleep" in p.sh("dumpsys power"), "the screen didn't go off", 10)
    time.sleep(3)
    _wake_say(p, WAKE_SAID / "hey-meta-garden-road.wav")
    _till(lambda: _wake_heard(p) == 2, "Hey Meta not heard with the screen off", 15)
    _till(lambda: "mWakefulness=Awake" in p.sh("dumpsys power"), "the screen stayed off", 10)
    _till(lambda: _mic_on(p) and app in _front(p), "Meta not listening once the screen came on", 15)
    p.shot("phone-hey-meta-dark.png")
    _back_till_quiet(p)
    # (talk without it, under road noise: nothing)
    p.key("home")
    pid = p.sh(f"pidof {app}").strip()
    ticks = lambda: sum(int(x) for x in p.sh(f"cat /proc/{pid}/stat").split(")")[1].split()[11:13])
    t0, c0 = time.time(), ticks()
    _wake_say(p, WAKE_SAID / "talk-road.wav")
    time.sleep(float(os.environ.get("WAKE_TALK", "300")))
    used = (ticks() - c0) / 100 / (time.time() - t0)
    print(f"          Hey Meta waiting: {100 * used:.1f}% of a core on this emulator, {_wake_heard(p) - 2} heard in talk", flush=True)
    if _wake_heard(p) != 2:
        raise Wrong("woken by talk without the phrase")
    # (Baude updated: Android doesn't let it start listening again by itself, so one tap on a notification does)
    p.sh(f"cp {p.sh(f'pm path {app}').strip().split(':', 1)[1]} /data/local/tmp/wake-again.apk")
    if "Success" not in p.sh("pm install -r /data/local/tmp/wake-again.apk"):
        raise Wrong("couldn't install Baude again")
    p.sh("rm /data/local/tmp/wake-again.apk")
    p.sh("cmd statusbar expand-notifications")
    p.until(lambda f: f.find("Tap to listen") or _wake_on(p), "neither listening nor a notification to listen again after an update", 20)
    if not _wake_on(p):
        p.shot("phone-hey-meta-again.png")
        p.press(p.now.find("Tap to listen"))
        _till(lambda: _wake_on(p), "not listening after the tap", 15)
    p.sh("cmd statusbar collapse")
    time.sleep(1)
    # (its notification's Turn Off)
    p.sh("cmd statusbar expand-notifications")
    p.see("Listening for “Hey Meta”")
    if "Turn Off" not in p.now.all:
        row = p.now.find("Listening for").rect
        p.press((p.wide - 38, row.cy + 4))
    p.shot("phone-hey-meta-notification.png")
    p.press(p.until(lambda f: next((c for c in f.controls if (c.name or "").lower() == "turn off"), None), "Turn Off"))
    _till(lambda: not _wake_on(p), "still listening after Turn Off", 10)
    p.sh("cmd statusbar collapse")


def terminal_keys(p):
    "Terminal keeps its keys with large text, brings the keyboard back on tap and takes a command after rotation"
    try:
        _menu(p, "Terminal", low=False)
        p.see("=Ctrl", 15)
        if _up(p):
            p.key("back")
            _keyboard(p, False, "Back did not hide the keyboard")
        p.sh("settings put system font_scale 2.0")
        time.sleep(3)
        p.shot("phone-terminal-tall.png")
        for label in ("Esc", "Tab", "Ctrl"):
            p.see("=" + label, 6)
        p.press((120, 150))
        _keyboard(p, True, "tapping the terminal did not bring the keyboard back")
        p.type("echo road-$((41+1))x")
        p.key("backspace")
        p.key("enter")
        p.until(lambda f: re.search(r"road-42(?!\S)", f.all), "the command without the erased x", 12)
        p.sh("settings put system accelerometer_rotation 0; settings put system user_rotation 1")
        time.sleep(4)
        p.shot("phone-terminal-wide.png")
        p.see("=Ctrl", 8)
        if not _up(p):
            p.press((120, 80))
        p.type("echo lamps-$((40+2))")
        p.key("enter")
        p.see("lamps-42", 12)
    finally:
        p.sh("settings put system font_scale 1.0; settings put system user_rotation 0")
        time.sleep(3)


def more(p):
    "Mesh says who's behind, and Update All asks them; Meta answers and has its foot; a terminal opens with its keys; on its side a chat has its box"
    wrong = []
    def part(name, do):
        try:
            do()
        except Wrong as e:
            wrong.append(f"{name}: {str(e)[:260]}")
        p.shot(f"phone-more-{name}.png")
        p.again()
        p.until(lambda f: f.find("Inbox"), "the list")
    def mesh():
        p.rig.code()
        time.sleep(4)
        _menu(p, "Mesh")
        p.until(lambda f: f.find("=Update All") and "behind" in f.all, "Update All, and who's behind", 30)
        p.shot("phone-more-behind.png")
        p.press("=Update All")
        # (the reference host's Attic lets nobody write over the mesh, and that's said: check:mesh_behind)
        p.until(lambda f: "Attic couldn't update" in f.all or ("Newest" in f.all and "behind" not in f.all), "it asked: Attic on the newest, or why it won't", 60)
    def meta():
        p.press("Meta")
        p.press(p.until(lambda f: next((c for c in f.controls if c.role == "field"), None), "Meta's box"))
        p.type("count the boats")
        p.press(p.until(lambda f: f.find("=Send"), "Send"))
        p.until(lambda f: f.find("=Clear") or f.find("=Rotate"), "Clear or Rotate in its foot", 30)
        time.sleep(3)
    def terminal():
        _menu(p, "Terminal", low=False)
        p.until(lambda f: f.find("=Esc") or f.find("=Ctrl") or f.find("=Tab"), "the keys a phone's keyboard hasn't")
        time.sleep(2)
        p.type("echo oil-$((40+2))")
        p.key("enter")
        time.sleep(2)
    def side():
        try:
            p.go("Repaint the hands")
            p.sh("settings put system accelerometer_rotation 0; settings put system user_rotation 1")
            time.sleep(4)
            p.box
        finally:
            p.shot("phone-more-turned.png")
            p.sh("settings put system user_rotation 0")
            time.sleep(3)
    for name, do in (("mesh", mesh), ("meta", meta), ("terminal", terminal), ("side", side)):
        part(name, do)
    if wrong:
        raise Wrong(" | ".join(wrong))


def _shade(p, x, y):
    """How light the picture is there, 0 to 255."""
    import side
    at = p.shot("phone-look.png")
    w, h = side.png_size(at)
    raw = subprocess.run([side.FFMPEG, "-v", "error", "-i", str(at), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, check=True).stdout
    i = (int(y * p.dp) * w + int(x * p.dp)) * 3
    return sum(raw[i:i + 3]) / 3


def suits(p):
    "Settings' Appearance makes the app dark or light, whatever the phone is, and it's kept; End goes back to the newest messages"
    def pick(name):
        _menu(p, "Settings")
        p.until(lambda f: f.find("Subscriptions"), "Settings")
        p.press("General")          # (it opens on the page it was left on)
        time.sleep(1)
        for _ in range(6):
            if p.until(lambda f: f.all and f, "Settings").find("Appearance"):
                break
            p.sh(f"input swipe {p.px(200, 600)} {p.px(200, 300)} 500")
            time.sleep(1)
        p.press(p.until(lambda f: next((c for c in f.controls if c.name in ("Follow System", "Dark", "Light")), None), "what Appearance is now"))
        p.press(p.until(lambda f: f.find(name), f"{name} in its list"))
        time.sleep(1.5)
        p.shot(f"phone-suits-{name.split()[0].lower()}.png")
    p.until(lambda f: f.find("Inbox"), "the list")
    time.sleep(1.5)                             # (drawn, not only there)
    was = _shade(p, 200, 60)
    pick("Dark" if was > 128 else "Light")
    p.again()
    p.until(lambda f: f.find("Inbox"), "the list")
    if (_shade(p, 200, 60) > 128) == (was > 128):
        raise Wrong("the app is as light as it was")
    pick("Follow System")
    p.again()
    p.go("Repaint the hands")
    p.box
    _send(p, "LONG 8")
    time.sleep(6)
    for _ in range(4):
        p.sh(f"input swipe {p.px(200, 300)} {p.px(200, 650)} 120")
    time.sleep(1.5)
    p.shot("phone-suits-up.png")
    p.press(p.until(lambda f: f.find("End"), "End over the box"))
    p.until(lambda f: f.all and not f.find("End"), "End gone, at the newest message")


def note(p):
    "Settings says which build it is; feedback goes with up to four pictures of what was there, the phone and its Android, and is filed"
    p.rig.filing()
    time.sleep(4)
    p.go("Repaint the hands")
    p.box
    p.again()
    _menu(p, "Settings")
    p.until(lambda f: f.find("Subscriptions"), "Settings")
    p.press("General")
    time.sleep(1)
    for _ in range(10):
        if "Version" in p.until(lambda f: f.all and f, "Settings").all:
            break
        p.sh(f"input swipe {p.px(200, 600)} {p.px(200, 250)} 500")
        time.sleep(1)
    p.shot("phone-note-version.png")
    p.until(lambda f: "Version" in f.all and "1.0" in f.all, "the build it is")
    p.again()
    _menu(p, "Send Feedback")
    p.until(lambda f: f.find("=Add a screen capture: go to it, then press Capture"), "the note, and its Add")
    time.sleep(3)                               # (the keyboard comes, and the note goes up from under it)
    add = lambda: p.press(p.until(lambda f: f.find("=Add a screen capture: go to it, then press Capture"), "the note, and its Add"))
    for n in range(4):
        add()
        p.press(p.until(lambda f: f.find("=Capture"), "the bar along the foot"))
        p.until(lambda f: f.find("Drag over what you mean"), "the picture, to mark", 30)
        if not n: p.shot("phone-note-mark.png")
        p.press("Done")
        p.until(lambda f: f.find("=Save") and "Drag over" not in f.all and f.all.count("Remove this capture") == n + 1, "the note, with a picture of what was there", 30)
        time.sleep(1)
    # (four's the most: there's no adding a fifth)
    p.until(lambda f: f.find("Add a screen capture: go to it, then press Capture, dimmed") and f.all.count("Remove this capture") == 4, "four pictures, and Add dimmed", 10)
    p.press(p.until(lambda f: next((c for c in f.controls if c.role == "field"), None), "its box"))
    p.type("the boats are late")
    time.sleep(1)
    p.shot("phone-note-written.png")
    p.press(p.until(lambda f: f.find("=Save"), "Save"))
    end = time.time() + 60
    while not p.rig.filed():
        if time.time() > end:
            raise Wrong("the note was never filed")
        time.sleep(1)
    body = p.rig.filed()[-1]["body"]
    for want in ("the boats are late", "## Capture 1", "## Capture 4", "for Android 1.0 on Android "):
        if want not in body:
            raise Wrong(f"the note was filed without {want!r}: {body[:600]!r}")


def rests(p):
    "Left alone, on the list or in a chat, the app does next to nothing"
    def busy():
        at = p.sh(f"cat /proc/$(pidof {p.app})/stat").rsplit(")", 1)[1].split()
        return (int(at[11]) + int(at[12])) / 100    # (its processor time, in hundredths of a second)
    wrong = []
    for where in ("the list", "a chat"):
        if where == "a chat":
            p.go("Repaint the hands")
            p.box
        time.sleep(8)                           # (nothing reads the screen: that's work for the app too)
        was = busy()
        time.sleep(15)
        part = (busy() - was) / 15
        print(f"          at rest on {where}: {part * 100:.1f}% of a processor", flush=True)
        if part > 0.1:
            wrong.append(f"{part * 100:.0f}% of a processor on {where}")
    if wrong:
        raise Wrong("; ".join(wrong))


def _up(p): return "mInputShown=true" in p.sh("dumpsys input_method | grep mInputShown")


def _keyboard(p, up, what, s=6):
    end = time.time() + s * rigs.longer()
    while _up(p) != up:
        if time.time() > end:
            raise Wrong(what)
        time.sleep(0.3)


def composition(p):
    """Android's input connection replaces composing spans and commits whole words, emoji and dictated phrases in one message."""
    import ime
    p.go("Repaint the hands")
    p.press(p.box)
    _keyboard(p, True, "the chat has no keyboard")
    with ime.keyboard(p, SDK) as expected:
        p.until(lambda f: _in_box(f, expected), "the composed message", 30)
        p.shot("phone-composed.png")
        _press_send(p)
        if _on_host(p, "the lamp is lit", "user", 30, "the composed message") != 1:
            raise Wrong("the composed message came more than once")
        if not any(expected in json.dumps(r, ensure_ascii=False) for r in p.rig.said("scratch")):
            raise Wrong("the message arrived changed")


def picker_keys(p):
    "The sidebar pickers wait for a tap in Search and leave the sort rows above the keyboard"
    for button, hint in (("All groups", "Search groups"), ("All hosts", "Search hosts"), ("=Attic", "Search hosts")):
        p.press(button)
        field = p.see(hint)
        time.sleep(.5)
        if _up(p):
            raise Wrong(f"{button} opened the keyboard")
        p.press(field)
        _keyboard(p, True, f"no keyboard for {hint}")
        if button == "All groups":
            time.sleep(.6)
            p.see("=Created")
            p.see("=Updated")
            p.shot("phone-picker-keys.png")
        p.key("back")
        _keyboard(p, False, "Back left the keyboard up")
        p.key("back")
        p.see("Inbox")


def back_keys(p):
    "Back keeps Search and a live draft quiet until the next tap, through drags and a picker's focus return"
    def dismiss():
        _keyboard(p, True, "the keyboard did not come on a tap")
        p.key("back")
        _keyboard(p, False, "Back left the keyboard open")

    def quiet(where):
        time.sleep(.6)
        if _up(p):
            raise Wrong("the keyboard came back " + where)

    p.press("Search sessions")
    dismiss()
    p.press("All groups")
    p.press("Search groups")
    dismiss()
    p.key("back")
    p.see("Inbox")
    quiet("as the picker closed")
    for dy in (80, -80):
        p.press("Search sessions")
        dismiss()
        p.fling((165, 520), dy)
        quiet("after dragging the chat list")
    p.go("Repaint the hands")
    _send(p, "SLOW 750")
    p.show("The clock keeps", 20)
    if _up(p):
        dismiss()
    p.press(p.box)
    p.type("kept draft")
    dismiss()
    for n in range(10):
        quiet(f"while receiving lines, pass {n}")
        if n in (2, 6):
            p.fling((155, 340), 65)
            quiet("after dragging the chat")
        p.press((150, p.box.rect.cy))
        dismiss()
    quiet("after the last Back")
    p.until(lambda f: _in_box(f, "kept draft"), "the draft kept")
    p.shot("phone-back-draft.png")


def keyboard(p):
    "The keyboard comes as a box is pressed, also when Back had put it away and the box has the caret still; no page brings it by being opened"
    p.go("Repaint the hands")
    y = p.box.rect.cy
    _keyboard(p, False, "a chat brings the keyboard as it's opened")
    for n in range(3):
        p.press((150, y))
        _keyboard(p, True, f"the box was pressed and no keyboard came, time {n + 1}")
        p.key("back")
        _keyboard(p, False, "Back leaves the keyboard up")
    _home(p)
    for row in ("Shared", "Inbox"):
        p.press("=" + row if row != "Inbox" else p.until(lambda f: f.find("Inbox"), "Inbox"))
        time.sleep(1.5)
        if row == "Inbox":
            p.press(p.until(lambda f: f.find("Claude has a question"), "an ask"))
            p.until(lambda f: f.find("Answer this in words"), "the ask's page")
        time.sleep(2)
        if _up(p):
            p.shot(f"phone-keyboard-{row}.png")
            raise Wrong(f"{row} brings the keyboard as it's opened")
        p.again()
        p.see("Inbox", 20)


def sizes(p):
    "Android's Font size makes all text here larger, and smaller again"
    p.go("Repaint the hands")
    p.key("back")
    wide = lambda: _ink(p, "New session")
    was = wide()
    p.sh("settings put system font_scale 1.5")
    try:
        time.sleep(3)
        now = wide()
        p.shot("phone-sizes.png")
        if now < was * 1.3:
            raise Wrong(f"at one and a half the words are {now / was:.2f} times as wide")
    finally:
        p.sh("settings put system font_scale 1.0")
    time.sleep(3)
    if abs(wide() - was) > was * 0.05:
        raise Wrong("at 1 again they aren't as they were")


def _ink(p, row):
    """How far along a row of the list its words go: from the picture, since a reader's told of the row and not of its letters."""
    r = p.until(lambda f: next((c for c in f.controls if tidy(c.name) == row), None), row).rect
    raw = subprocess.run([ADB, "-s", p.serial, "exec-out", "screencap"], capture_output=True, env=p.env).stdout
    w, at = int.from_bytes(raw[:4], "little"), 16
    lit = [x for x in range(int((r.x + 40) * p.dp), int((r.x + r.w * 0.62) * p.dp)) if any(raw[at + (y * w + x) * 4] > 150 for y in range(int((r.y + 6) * p.dp), int((r.bottom - 6) * p.dp), 2))]
    return (lit[-1] - lit[0]) if lit else 0


def returns(p):
    "Put away in a hurry and ended by Android, the app opens again in the chat it was in"
    for n in range(2):
        p.go("Repaint the hands")
        p.press(p.box)
        p.type("w")
        p.key("home")                           # (at once: the app's still at work on what was typed)
        time.sleep(6)
        p.sh(f"am kill {p.app}")
        if p.sh(f"pidof {p.app}").strip():
            raise Wrong("Android didn't end the app: nothing was tried")
        p.sh(f"am start -W -n {p.app}/.MainActivity")
        p.until(lambda f: not f.find("Inbox") and "Repaint the hands" in f.all, "the chat it was in", 15)
        p.press(p.box)
        p.key("backspace")
        time.sleep(1)
        _home(p)


def sharp(p):
    "Fine lines in a web picture at four times fitted and at maximum zoom"
    from motion.zoom import probe
    there = f"/sdcard/Android/data/{p.app}/files/test-web"
    p.sh(f"mkdir -p {there}")
    p.go("Order bulbs for spring")
    results = []
    try:
        for ext, colour in (("png", (40, 80, 200)), ("jpg", (40, 170, 80))):
            name = "lines." + ext
            path = p.rig.root / name
            side = bytes(colour) * 1400
            bars = side + (b"\x10"*6 + b"\xf0"*6)*300 + side
            plain = bytes(colour) * 4000
            marked = bars[:1992*3] + bytes((255, 0, 255))*16 + bars[2008*3:]
            raw = b"P6\n4000 3000\n255\n" + plain*900 + bars*596 + marked*8 + bars*596 + plain*900
            subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", "-", "-q:v", "1", str(path)], input=raw, check=True)
            p.adb("push", str(path), there + "/" + name)
            p.sh(f"chmod 777 {there}; chmod 666 {there}/{name}")
            _send(p, f"SAY ![Lines](https://pictures.example/{name})")
            hit = p.until(lambda f: _where(p, colour), "the web picture", 40)
            p.press(hit)
            p.see("Close (")
            time.sleep(1)
            p.shot(f"line-{ext}-fit.png")
            results.append((ext, probe(p, SDK, ext)))
            p.press("Close (")
            time.sleep(.6)
    finally:
        p.sh(f"rm -r {there}")
    for ext, data in results:
        rests = data.split("R ")[1:]
        if len(rests) != 2:
            raise Wrong(f"{ext} pinch failed: {data[-180:]}")
        for label, section, limit in zip(("4x", "max"), rests, (25000, 2700)):
            start = int(section.splitlines()[0])
            rows = [list(map(int, row.split()[1:])) for row in section.splitlines() if row.startswith("L ")]
            rows = [r for r in rows if 0 <= r[0]/1e6-start < 1100]
            if not rows or min(r[1] for r in rows) < 20:
                raise Wrong(f"{ext} {label}: missing picture")
            sharp_at = next((r for r in rows if r[2] >= limit), None)
            if not sharp_at:
                raise Wrong(f"{ext} {label}: lines stayed soft, {rows[-1]}")
            before = rows[max(0, rows.index(sharp_at) - 1)]
            shift = ((before[3]-sharp_at[3])**2 + (before[4]-sharp_at[4])**2)**.5
            print(f"{ext} {label}: {sharp_at[0]/1e6-start:.0f} ms to sharp, "
                  f"contrast {before[2]} -> {sharp_at[2]}, shift {shift:.1f}px", flush=True)
            if shift > 2:
                raise Wrong(f"{ext} {label}: moved on sharpening")


def zoom(p):
    "Two fingers on a picture keep its centre under their midpoint"
    from motion.zoom import probe
    p.go("Three hundred pictures")
    p.box
    time.sleep(2)
    p.press((150, 500))
    p.see("Close (")
    time.sleep(1)
    p.shot("zoom-start.png")
    probe(p, SDK)
    p.shot("zoom-end.png")
    p.press("Close (")


def viewer(p):
    "A picture opened large: its buttons are clear of Android's own bar, and its × closes it"
    p.go("Three hundred pictures")
    p.box
    time.sleep(2)
    p.press((150, 500))
    shut = lambda f: next((c for c in f.controls if tidy(c.name).startswith("Close (")), None)
    f = p.until(lambda f: shut(f) and f, "a picture, opened")
    p.shot("phone-viewer.png")
    bar = int(re.search(r"statusBars.*?frame=\[0,0\]\[\d+,(\d+)\]", p.sh("dumpsys window | grep -i 'type=statusBars'"))[1]) / p.dp
    if shut(f).rect.y < bar - 1:
        raise Wrong(f"its × is at {shut(f).rect.y:.0f}, under Android's bar, which goes to {bar:.0f}")
    p.press(shut(f))
    p.until(lambda f: not shut(f), "the picture closed by its ×")


def over(p):
    "What's shared while a menu is open isn't under that menu"
    p.press("=Menu")
    p.until(lambda f: f.find("Wrap long lines"), "the menu")
    p.sh(f"am start -W -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT harbour -n {p.app}/.MainActivity")
    f = p.until(lambda f: f.find("=Share"), "the share's band")
    p.shot("phone-over.png")
    p.until(lambda f: f.find("=Share") and not f.find("Wrap long lines"), "the list with no menu over it")
    p.press("New session")
    p.until(lambda f: _in_box(f, "harbour"), "what was shared, in the new session's box")


def microphone(p):
    "The microphone in an empty box dictates on a chat no phone can call: Android asks whether the app may hear, and after a no the chat is as it was, with no keyboard"
    p.go("Water the seedlings")
    at = p.until(lambda f: f.find(PLUS), "the box's buttons").rect
    # (the microphone is beside it; it isn't among what a reader can press)
    p.press((at.cx + at.w + 4, at.cy))
    end = time.time() + 10 * rigs.longer()
    while "permission" not in _front(p).lower():
        if time.time() > end:
            p.shot("phone-microphone.png")
            raise Wrong("Android never asked about the microphone: " + p.now.all[-300:])
        time.sleep(0.3)
    p.press(p.until(lambda f: next((c for c in f.controls if tidy(c.name).replace("\u2019", "'").startswith("Don't allow")), None), "Android's no"))
    p.until(lambda f: f.find(PLUS), "the chat again", 10)
    time.sleep(2)
    if _up(p):
        raise Wrong("the microphone brings the keyboard")


def held_microphone(p):
    "The microphone held in an empty box grows to say Dictate, and dictates once it's let go of: Android asks whether the app may hear. After a no the chat is as it was"
    p.go("Water the seedlings")
    at = p.until(lambda f: f.find(PLUS), "the box's buttons").rect
    mic = (at.cx + at.w + 4, at.cy)
    t = threading.Thread(target=p.hold, args=(mic, 6.5))
    t.start()
    try:
        p.until(lambda f: f.see("Dictate", kind="text") if hasattr(f, "see") else "Dictate" in f.all, "Dictate beside the finger", 6)
        p.shot("phone-microphone-held.png")
        # (the button itself grows, by its word alone: the ＋ beside it moves by that, not by another button's width too)
        moved = at.x - p.now.find(PLUS).rect.x
        if not 70 <= moved <= 90: raise Wrong(f"the ＋ moved by {moved:g}, not by the word's 80")
        if "permission" in _front(p).lower(): raise Wrong("Android asked before the finger was lifted")
    finally: t.join()
    end = time.time() + 10 * rigs.longer()
    while "permission" not in _front(p).lower():
        if time.time() > end:
            p.shot("phone-microphone-held-after.png")
            raise Wrong("Android never asked about the microphone: " + p.now.all[-300:])
        time.sleep(0.3)
    p.press(p.until(lambda f: next((c for c in f.controls if tidy(c.name).replace("\u2019", "'").startswith("Don't allow")), None), "Android's no"))
    p.until(lambda f: f.find(PLUS), "the chat again", 10)


def _chat_id(p, h, title): return next(i for i, c in h.chats().items() if c.get("title") == title)


def _till(ready, what, s=30):
    end = time.time() + s * rigs.longer()
    while not (got := ready()):
        if time.time() > end:
            raise Wrong(what() if callable(what) else what)
        time.sleep(1)
    return got


def taken_back(p):
    "Once Android has ended the app, what's been seen on another machine is taken back all the same, and what hasn't stays; opened again, the app takes the rest back as it's seen"
    p.sh(f"pm grant {p.app} android.permission.POST_NOTIFICATIONS")
    p.again()
    first, other = "Repaint the hands", "Fix the slow clock"    # (one under a Bot is never unseen)
    for title in (other, first):                # (what's been open here since the app began is told of)
        for _ in range(12):                     # (drawn up to: a search leaves its words in the list)
            f = p.until(lambda f: f.all and not f.find("=Back") and f, "the list")
            if (at := f.find("=" + title)) and at.rect.bottom < 700:
                break
            p.sh(f"input swipe {p.px(200, 640)} {p.px(200, 340)} 500")
            time.sleep(1)
        p.press((at.rect.cx, at.rect.cy))
        p.box
        for _ in range(2):                      # (where the keyboard's up the first puts it away)
            p.key("back")
            time.sleep(1)
            if not p.until(lambda f: f.all and f, "anything on the screen").find("=Back"):
                break
    p.key("home")
    time.sleep(1)
    import uuid
    with contextlib.closing(p.rig.host("workshop")) as h:
        for title in (first, other):
            h.ask("input", session=_chat_id(p, h, title), msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": "WORK 3"}})
    _till(lambda: {first, other} <= set(_notes(p)), lambda: f"not both are told of: {_notes(p)}", 45)
    time.sleep(2)
    p.sh(f"am kill {p.app}")
    _till(lambda: not p.sh(f"pidof {p.app}").strip(), "Android didn't end it", 10)
    with contextlib.closing(p.rig.host("workshop")) as h:
        h.ask("seen", session=_chat_id(p, h, first), upto=10 ** 9)
    if not {first, other} <= set(_notes(p)):
        raise Wrong(f"ended, the app's notifications are gone with it: {_notes(p)}")
    # (Android runs what waits when it likes, a quarter of an hour on: told to run it now)
    p.sh(f"cmd jobscheduler run -f {p.app} {0x5EE0}")
    _till(lambda: first not in _notes(p), lambda: f"it's seen and still told of: {_notes(p)}", 25)
    if other not in _notes(p):
        with contextlib.closing(p.rig.host("workshop")) as h:
            at = {c["title"]: {k: c.get(k) for k in ("state", "ended", "seen", "cut")} for c in h.ask("subscribe")["sessions"] if c.get("title") in (first, other)}
        raise Wrong(f"what nobody has seen was taken back too: {at}")
    p.sh(f"am start -W -n {p.app}/.MainActivity")
    p.go(other)
    _till(lambda: other not in _notes(p), lambda: f"opened, it's still told of: {_notes(p)}", 15)


def _kept_there(p, kind):
    """What the phone's own telemetry has of a kind, its files read as they are."""
    said = p.sh(f"run-as {p.app} sh -c 'cat files/phone/telemetry/{kind}' 2>/dev/null; cat /data/data/{p.app}/files/phone/telemetry/{kind} 2>/dev/null")
    return [json.loads(l) for l in said.splitlines() if l.startswith("{")]


def own_errors(p):
    "The phone keeps its own telemetry: a crash, a stall and a request its host refused, its links up and down with why, and what its caches hold, by kind; This phone's page in Settings shows them"
    p.adb("root")
    time.sleep(3)
    wrong = []
    def has(what, s, ready):
        try: _till(ready, what, s)
        except Wrong as e: wrong.append(str(e))
    p.again()
    p.go("Order bulbs for spring")
    p.box
    p.rig.bounce("server", 3)
    p.until(lambda f: f.all, "the chat")
    has("no link went down and up again, by name", 40, lambda: {"up", "down"} <= {r.get("kind") for r in _kept_there(p, "links/*")})
    has("no snapshot says what the caches hold", 50, lambda: {"chat.lines", "mesh.sessions"} <= {h["name"] for r in _kept_there(p, "memory/*") for h in r.get("held", [])})
    # (its main thread alone gets no turn for eight seconds: kept to one processor, which something more urgent has. All of the app held is no stall)
    pid = p.sh(f"pidof {p.app}").strip()
    was = p.sh("cat /proc/sys/kernel/sched_rt_runtime_us").strip()
    p.sh(f"echo -1 > /proc/sys/kernel/sched_rt_runtime_us; taskset -p 8 {pid}; timeout 8 taskset 8 chrt -f 90 sh -c 'while :; do :; done'; taskset -p f {pid}; echo {was} > /proc/sys/kernel/sched_rt_runtime_us")
    errors = lambda: json.dumps(_kept_there(p, "errors.json"))
    has("no stall", 20, lambda: "stall" in errors())
    p.rig.link("near", "refuse", "a lamp for the shed")
    _send(p, "a lamp for the shed")
    has("no refused request", 60, lambda: "the shed is locked" in errors())
    p.sh(f"am crash {p.app}")
    time.sleep(2)
    p.again()
    has("no crash", 20, lambda: "crash" in errors())
    print("          errors: " + re.sub(r"\s+", " ", errors())[:700], flush=True)
    if wrong:
        raise Wrong(" | ".join(wrong))
    name = p.until(lambda f: f.find("This phone"), "the list") and p.sh("settings get global device_name").strip()
    _menu(p, "Settings")
    p.until(lambda f: f.find("Subscriptions"), "Settings")
    _along(p, "Telemetry")
    time.sleep(2)
    p.press("Attic", kind="control")
    p.press(p.until(lambda f: f.find("=" + name), "this phone, among the hosts"))
    p.until(lambda f: f.find("Collect Telemetry"), "its page")
    for _ in range(12):
        if "main thread stalled" in p.until(lambda f: f.all and f, "the page").all:
            break
        p.sh(f"input swipe {p.px(200, 600)} {p.px(200, 250)} 300")
        time.sleep(1)
    else:
        p.shot("phone-own-telemetry.png")
        raise Wrong(f"this phone's page doesn't show its stall: {p.now.all[:300]}")
    p.shot("phone-own-telemetry.png")
    print(f"          the page ({name}): {p.until(lambda f: f.all and f, 'the page').all[:400]}", flush=True)


def _setting(p, name):
    """A row of Settings' General, drawn up till it's in sight."""
    _menu(p, "Settings")
    p.until(lambda f: f.find("Subscriptions"), "Settings")
    p.press("General")
    time.sleep(1)
    for _ in range(8):
        f = p.until(lambda f: f.all and f, "Settings")
        if (at := f.find(name)) and at.rect.bottom < 640:
            return at
        p.sh(f"input swipe {p.px(200, 600)} {p.px(200, 380)} 500")
        time.sleep(1)
    raise Wrong(f"no {name} in Settings: {f.all[:400]}")


def _row_of(f, name, *kinds):
    """The control on the same row as those words."""
    at = f.find(name).rect
    return next((c for c in f.controls if abs(c.rect.cy - at.cy) < 14 and c.rect.x > at.x + 60), None)


def code_font(p):
    "Settings' Code Font has the desktop's: one picked is there from the next start, which its row says and does; code is drawn in it"
    def code(name):
        """The picture of a line of code in a chat, as rows of light."""
        p.go("Repaint the hands")
        at = p.until(lambda f: next((l for l in reversed(f.lines) if re.fullmatch(r"oil = \d+", l.text.strip())), None) or f.find("oil ="), "a line of code").rect
        time.sleep(1)
        p.shot(name)
        raw = subprocess.run([ADB, "-s", p.serial, "exec-out", "screencap"], capture_output=True, env=p.env).stdout
        w = int.from_bytes(raw[:4], "little")
        x0, x1, y0, y1 = (int(v * p.dp) for v in (24, 90, at.y, at.bottom))
        p.again()
        return [raw[16 + (y * w + x0) * 4:16 + (y * w + x1) * 4] for y in range(y0, y1)]
    was_code = code("phone-font-code-before.png")
    at = _setting(p, "Code Font")
    p.press((p.wide - 60, at.rect.cy))
    f = p.until(lambda f: f.find("Fira Code") and f, "the fonts")
    p.shot("phone-font-list.png")
    lacks = [n for n in ("IBM Plex Mono", "Source Code Pro", "Cascadia Code") if not f.find(n)]
    if lacks:
        raise Wrong(f"the list hasn't {lacks}: {f.all[:300]}")
    p.press("Fira Code")
    p.until(lambda f: f.find("=Restart"), "Restart on its row", 10)
    p.shot("phone-font-picked.png")
    was = p.sh(f"pidof {p.app}").strip()
    p.press("=Restart")
    _till(lambda: (now := p.sh(f"pidof {p.app}").strip()) and now != was, "it never started again", 15)
    _setting(p, "Code Font")
    f = p.until(lambda f: f.find("Fira Code") and f, "the font picked, kept")
    if f.find("=Restart"):
        raise Wrong("started again, it still waits for a start")
    p.shot("phone-font-kept.png")
    p.again()
    now_code = code("phone-font-code-after.png")
    if now_code == was_code:
        raise Wrong("code is drawn as it was")
    # (each letter of every one of them is six tenths as wide as it's tall: where the red "=" stands elsewhere, it's in Android's own letters)
    stands = lambda rows: min((x for r in rows for x in range(len(r) // 4) if r[x * 4] > 200 and r[x * 4 + 1] < 150 and r[x * 4 + 2] < 150), default=-99)
    if stands(was_code) < 0 or abs(stands(now_code) - stands(was_code)) > 5:
        raise Wrong(f"it isn't in a code font: its = stands at {stands(now_code)}, and did at {stands(was_code)}")


def picks_picture(p):
    "Choose Picture in a Bot's settings opens Android's own picker, and the picture picked is the Bot's, on its host"
    _push(p, juniper__png=rigs.png(300, 300, (20, 170, 90)))
    with contextlib.closing(p.rig.host("workshop")) as h:
        said = h.ask("subscribe")
        row = next(c for c in said["sessions"] if (c.get("bot") or {}).get("name") == "Juniper")
        had = json.dumps(row["bot"])
    p.hold(p.until(lambda f: f.find("Juniper"), "Juniper"))
    p.press(p.until(lambda f: f.find("Bot Settings"), "its menu"))
    p.press(p.until(lambda f: f.find("=Choose Picture"), "its settings"))
    p.until(lambda f: p.app not in _front(p), "Android's picker", 10)
    try:
        p.until(lambda f: f.find("juniper.png"), "the picture", 6)
    except Wrong:
        p.press("Show roots")
        p.press("Downloads")
    p.shot("phone-picture-picker.png")
    # (in the middle of one is a button that shows it large)
    at = min((c for c in p.now.controls if "juniper.png" in (c.name or "")), key=lambda c: c.rect.w).rect
    p.press((at.x - 40, at.bottom + 40))
    p.until(lambda f: p.app in _front(p) and f.all, "Baude again")
    time.sleep(3)
    p.shot("phone-picture-picked.png")
    def changed():
        with contextlib.closing(p.rig.host("workshop")) as h:
            return json.dumps(next(c["bot"] for c in h.ask("subscribe")["sessions"] if (c.get("bot") or {}).get("name") == "Juniper")) != had
    if not changed() and p.now.find("=Save"):
        p.press("=Save")
    _till(changed, "its host hasn't the picture", 15)


CARDS = (("meta_model", '"sonnet"', "Model"), ("meta_effort", '"low"', "ffort"), ("full_width", "false", "Full-width text"), ("accent", '"orange"', "Accent"), ("theme", '"baude"', "Theme"),
         ("text_scale", "1.1", "110%"), ("icon_scale", "1.2", "120%"), ("global_scale", "1.0", "100%"), ("group_by", '"created"', ""))
FORMS = (("add_host", "Add"), ("new_group", "Create"), ("spawn_agent", "Start"))


def cards(p):
    "Every kind of card Meta can put under its answer opens on a phone, whole and within its width: each setting's own row, which works there, and each form"
    wrong = []
    p.press("Meta")
    def ask(said):
        p.press(p.until(lambda f: max((c for c in f.controls if c.role == "field"), key=lambda c: c.rect.bottom, default=None), "Meta's box"))
        p.type(said)
        p.press(p.until(lambda f: f.find("=Send"), "Send"))
        time.sleep(3)
        return p.until(lambda f: f.all and f, "Meta")
    def wide(f, what):
        over = [c.name for c in f.controls if c.rect.right > p.wide + 1 or c.rect.x < -1]
        if over:
            wrong.append(f"{what} goes past the edge: {over[:3]}")
    for name, to, says in CARDS:
        f = ask(f'APP set_setting {{"name": "{name}", "value": {to}}}')
        p.shot(f"phone-card-{name}.png")
        if says and says not in f.all:
            wrong.append(f"{name}: no {says!r} on it: {f.all[-160:]}")
        wide(f, name)
    f = p.until(lambda f: f.all and f, "Meta")
    for form, verb in FORMS:
        f = ask(f'APP open_form {{"form": "{form}"}}')
        p.shot(f"phone-card-{form}.png")
        for _ in range(4):                      # (a long one is drawn up with a finger, over the keyboard)
            if f.find("=" + verb):
                break
            at = f.find("=Folder").rect if f.find("=Folder") else f.find("=Group").rect
            p.sh(f"input swipe {p.px(60, at.cy)} {p.px(60, at.cy - 150)} 400")
            time.sleep(1.2)
            f = p.until(lambda f: f.all and f, "Meta")
            p.shot(f"phone-card-{form}-end.png")
        if not f.find("=" + verb) or not f.find("=Cancel"):
            wrong.append(f"{form}: no {verb} and Cancel: {f.all[-200:]}")
            continue
        wide(f, form)
        p.press("=Cancel")
    ask('APP set_setting {"name": "group_by", "value": "folder"}')      # (as the parts after this one know the list)
    if wrong:
        raise Wrong(" | ".join(wrong))


def rows(p):
    "Every menu's rows are one height, a finger's, and a dialog is as wide as the chat's words"
    wrong = []
    def tall(what, f, names):
        got = {n: round(c.rect.h, 1) for n in names if (c := f.find(n, kind="control"))}
        print(f"          {what}: {got}", flush=True)
        if len(got) < 2 or max(got.values()) - min(got.values()) > 1 or min(got.values()) < 33:
            wrong.append(f"{what}: {got}")
    p.press("=Menu")
    f = p.until(lambda f: f.find("Kubernetes") and f, "the menu")
    tall("the main menu", f, ("Search all chats", "Full-width text", "Kubernetes", "Docker", "Inbox"))
    p.key("back")
    p.go("Repaint the hands")
    p.box
    model = p.until(lambda f: next((c for c in f.controls if c.rect.y < 130 and re.match("Opus|Sonnet|Haiku", c.name or "")), None), "the model's button")
    p.press((model.rect.cx, model.rect.cy))
    f = p.until(lambda f: f.find("Haiku 4.5") and f, "the models")
    p.shot("phone-rows-models.png")
    if _up(p): wrong.append("the model list opened the keyboard before a tap in Search")
    search = f.find("Search models")
    if not search or not -1 <= search.rect.y - model.rect.bottom <= 24:
        wrong.append("the model search did not open just under its button")
    tall("the models", f, [c.name for c in f.controls if re.match("Opus|Sonnet|Haiku", c.name or "") and c.rect.y > 130])
    p.again()
    p.hold(p.until(lambda f: f.find("Water the seedlings"), "a chat's row"))
    f = p.until(lambda f: f.find("Rename") and f, "its menu")
    p.shot("phone-rows-chat.png")
    tall("a chat's menu", f, [c.name for c in f.controls if c.name in ("Pin", "Rename", "Rename…", "Archive", "Fork", "Delete", "Delete…", "Copy ID", "Mark as Unread")])
    p.press("Rename")
    f = p.until(lambda f: f.find("=Cancel") and f, "a dialog")
    p.shot("phone-rows-dialog.png")
    raw = _dialog_sides(p)
    print(f"          the dialog's sides: {raw}", flush=True)
    if not raw or abs(raw[0] - 23) > 2.5 or abs(p.wide - raw[1] - 23) > 2.5:
        wrong.append(f"the dialog is from {raw}, on {p.wide:.0f}")
    if wrong:
        raise Wrong(" | ".join(wrong))


def menu_edges(p):
    "At maximum Android text size a held menu stays clear of the bars after rotation, and its bottom row can be tapped"
    old = p.sh("settings get system font_scale").strip()
    night = "yes" if "yes" in p.sh("cmd uimode night") else "no"
    auto = p.sh("settings get system accelerometer_rotation").strip()
    rotation = p.sh("settings get system user_rotation").strip()
    try:
        p.rig.link("near", "slow")
        p.sh("cmd uimode night no; settings put system font_scale 2.0")
        time.sleep(3)
        p.hold(p.see("Water the seedlings", 15))
        p.see("Rename", 10)
        p.shot("phone-menu-large.png")
        p.sh("settings put system accelerometer_rotation 0; settings put system user_rotation 1")
        time.sleep(4)
        f = p.until(lambda f: f.find("Rename") and f, "the menu after turning")
        p.shot("phone-menu-side.png")
        top = min(c.rect.y for c in f.controls if c.name and c.name.startswith(("New session", "Rename", "Promote")))
        if top < 18:
            raise Wrong(f"a held menu starts under the status bar at {top:.1f}")
        row = f.find("Rename").rect
        p.sh(f"input swipe {p.px(row.cx, p.wide - 65)} {p.px(row.cx, 50)} 350")
        trash = p.see("Move to Trash", 6)
        p.shot("phone-menu-side-end.png")
        if trash.rect.bottom > p.wide - 18:
            raise Wrong(f"Move to Trash ends under navigation at {trash.rect.bottom:.1f} on {p.wide:.1f}")
        p.press(trash)
        p.see("=Cancel")
        p.shot("phone-menu-side-confirm.png")
        p.press("=Cancel")
        p.gone("Move to Trash")
    finally:
        p.rig.link("near", "ok")
        p.sh(f"settings put system user_rotation {rotation}; settings put system accelerometer_rotation {auto}; settings put system font_scale {old}; cmd uimode night {night}")
        time.sleep(3)


def _dialog_sides(p):
    """Where the dialog's card starts and ends across, at its heading's height: the first and last change from the shade."""
    raw = subprocess.run([ADB, "-s", p.serial, "exec-out", "screencap"], capture_output=True, env=p.env).stdout
    w, at = int.from_bytes(raw[:4], "little"), 16
    y = int((p.now.find("=Cancel").rect.y - 14) * p.dp)
    line = [raw[at + (y * w + x) * 4:at + (y * w + x) * 4 + 3] for x in range(w)]
    far = lambda a, b: max(abs(i - j) for i, j in zip(a, b)) > 14
    mid = line[int(w * 0.5)]
    inside = [x for x in range(w) if not far(line[x], mid)]
    return (inside[0] / p.dp, inside[-1] / p.dp) if inside else None


def turned(p):
    "On its side a chat has its model in its bar; the button there puts its other pages beside it, with their own row at the foot, and the line between is drawn along; upright again it's one page"
    def turn(on):
        # (as a hand does it: a look at the screen lets go of a rotation that's only been set)
        p.sh("settings put system accelerometer_rotation 1")
        time.sleep(2)
        is_so = lambda: re.search(r"ROTATION_(\d+)", p.sh("dumpsys window displays | grep -m1 mCurrentRotation"))[1] in (("90", "270") if on else ("0",))
        for _ in range(5):
            if is_so() and not time.sleep(2) and is_so():
                return
            p.adb("emu", "rotate")
            time.sleep(3)
        raise Wrong("the phone never turned")
    try:
        p.go("Repaint the hands")
        p.box
        turn(True)
        f = p.until(lambda f: any(c.role == "field" for c in f.controls) and f, "the box, on its side")
        p.shot("phone-side.png")
        wide = max(c.rect.right for c in f.controls)
        model = next((c for c in f.controls if re.match("Opus|Sonnet|Haiku", c.name or "")), None)
        if not model or model.rect.bottom > 62:
            raise Wrong(f"the model isn't in the bar: {model and model.rect}")
        if f.find("Inbox"):
            raise Wrong("the list is beside the chat")
        button = f.find("Toggle side panel") or f.find("side panel") or f.find("Side panel")
        if not button:
            raise Wrong(f"no button for its pages in the bar: {[c.name for c in f.controls if c.rect.y < 62]}")
        p.press(button)
        time.sleep(1.5)
        f = p.until(lambda f: f.find("Browser", kind="control") and any(c.role == "field" for c in f.controls) and f, "its pages beside its box")
        p.shot("phone-side-beside.png")
        box = max((c for c in f.controls if c.role == "field"), key=lambda c: c.rect.w).rect
        foot = f.find("Browser", kind="control").rect
        if box.right > foot.x or foot.x < wide * 0.4:
            raise Wrong(f"they aren't side by side: the box to {box.right:.0f}, they from {foot.x:.0f}")
        p.press("Browser", kind="control")
        time.sleep(1.5)
        line = min(c.rect.x for c in p.until(lambda f: f.all and f, "the page").controls if c.rect.x > box.right)
        p.sh(f"input swipe {p.px(line - 1, 200)} {p.px(line - 121, 200)} 600")
        time.sleep(1.5)
        f = p.until(lambda f: any(c.role == "field" for c in f.controls) and f, "the box")
        p.shot("phone-side-dragged.png")
        now = max((c for c in f.controls if c.role == "field"), key=lambda c: c.rect.w).rect
        if not 80 < box.right - now.right < 160:
            raise Wrong(f"drawn along by 120, the box ends at {now.right:.0f}, and did at {box.right:.0f}")
        p.press(p.until(lambda f: f.find("ide panel"), "the button"))
        time.sleep(1.5)
        f = p.until(lambda f: any(c.role == "field" for c in f.controls) and f, "the chat alone")
        if max(c.rect.right for c in f.controls if c.role == "field") < wide * 0.7:
            raise Wrong("put away, its pages still take their room")
    finally:
        turn(False)
    f = p.until(lambda f: any(c.role == "field" for c in f.controls) and f, "the chat, upright")
    p.shot("phone-side-back.png")


def accounts(p):
    "Where no host was ever picked, Subscriptions shows the first one's, and offers no \"local\", which a phone isn't"
    _menu(p, "Settings")
    p.until(lambda f: f.find("Subscriptions"), "Settings")
    _along(p, "Subscriptions")
    try:
        f = p.until(lambda f: f.find("Add Subscription") and f.find("CLI default") and f, "a host's subscriptions", 12)
    finally:
        p.shot("phone-accounts.png")
    if f.find("=local"):
        raise Wrong("it offers this phone as local")


PARTS = [sign_in, accounts, chat, words, shared_draft, send, allow, deny, back, away, every, find, rename_keys, folder, held, held_box, menu, copy, copy_links, link, attach, restart_send, halfway, pictures, signs, web_picture, films, far_film, far_clip, big_film, film_speed, outlives, told, nothing_standing, share, picker_keys, back_keys, keyboard, sizes, returns, zoom, sharp, viewer, over, microphone, pages, others, more, suits, note, rests, taken_back, own_errors, code_font, picks_picture, cards, rows, menu_edges, turned, this_phone, agents, browser, ssh, updates, hourly, again]


PARTS.extend([queued_buttons, drawer, other_pane, travel_files, travel_git, memory_hold, memory_tap, selection_tap, held_microphone])
PARTS.append(terminal_keys)
PARTS.extend([camera, camera_killed, gallery, meta_camera, meta_camera_killed, inbox_camera, inbox_camera_killed, new_camera, new_camera_killed, gallery_killed])


def put_away(p):
    """Put away and opened again (its process asleep and its connections closed meanwhile, then ended by Android), every chat is as it was, not crossed out; it's connected again within seconds, and says so plainly only once a host has stayed away for half a minute."""
    p.adb("root")
    p.adb("wait-for-device")
    p.sh(f"am force-stop {p.app}; pm clear {p.app}; pm grant {p.app} android.permission.POST_NOTIFICATIONS; am start -W -n {p.app}/.MainActivity")
    crossed, quiet = "No connection", "Reconnecting"

    def ups(): return sum(r.get("kind") == "up" for r in _kept_there(p, "links/*"))

    def watch(name, was, s=20):
        # (the screen over and over from the first moment, by the phone itself: a screen reader waits till it's still)
        there = f"/data/local/tmp/put-away-{name}"
        reel = threading.Thread(target=p.sh, args=(f"rm -rf {there}; mkdir -p {there}; for i in $(seq 10 33); do screencap -p {there}/$i-$(date +%s%3N).png; done",))
        began = int(p.sh("date +%s%3N"))
        reel.start()
        p.sh(f"am unfreeze {p.app}; am start -n {p.app}/.MainActivity")
        start = time.monotonic()
        p.until(lambda f: f.find("Juniper"), "the chats, before there's a network", 20)
        said = p.now.all
        time.sleep(max(0, start + 5 - time.monotonic()))
        server.start()
        start = time.monotonic()
        while ups() <= was:
            if time.monotonic() - start > s * rigs.longer():
                raise Wrong(f"{name}: no host connected in {s} s")
            time.sleep(.1)
        up = time.monotonic() - start
        reel.join()
        kept = HERE.parent / ".tmp/shots" / f"put-away-{name}"
        shutil.rmtree(kept, ignore_errors=True)
        p.adb("pull", there, str(kept))
        for f in kept.glob("*.png"):
            f.rename(kept / f"{int(f.stem.split('-')[1]) - began:05d}.png")
        print(f"          {name}: a host connected {up:.1f} s after the network was back", flush=True)
        return [w for w in (crossed, "Can't connect", "Lost the connection") if w in said]

    with _sshd(p) as (port, keys, fingerprint, server):
        _by_ssh(p, port, keys, fingerprint, fresh=True)
        p.see("Juniper", 45)
        p.see("Willow", 45)
        time.sleep(4)
        bad = []

        def leave(asleep=True):
            p.sh("input keyevent HOME")
            time.sleep(3)
            if asleep:
                p.sh(f"am freeze {p.app}")
            server.stop()

        leave()
        time.sleep(20)
        bad += watch("asleep", ups())

        leave(asleep=False)
        time.sleep(2)
        bad += watch("a-moment", ups())

        leave(asleep=False)
        p.sh(f"am kill {p.app}")
        bad += watch("ended", ups())

        # (a host that stays away: quiet at first, then said)
        p.go("Repaint the hands")
        server.stop()
        p.see(quiet, 25)
        p.shot("phone-put-away-chat.png")
        start = time.monotonic()
        p.until(lambda f: "Can't connect" in f.all or "Lost the connection" in f.all, "the host said to be away", 60)
        print(f"          said to be away {time.monotonic() - start:.0f} s later", flush=True)
        p.shot("phone-put-away-chat-gone.png")
        server.start()
        _home(p)

        if bad:
            raise Wrong("chats were crossed out while it was only connecting again")


def ssh_offline_answers(p):
    """The phone keeps a permission and an Inbox answer across offline process deaths."""
    p.sh(f"pm clear {p.app}; am start -W -n {p.app}/.MainActivity")
    with _sshd(p) as (port, keys, fingerprint, server):
        _by_ssh(p, port, keys, fingerprint, fresh=True)
        p.see("to send you notifications", 40)
        p.press("=Allow")
        p.see("Juniper", 50)

        def disconnect():
            server.stop()
            p.sh("cmd connectivity airplane-mode enable")
            time.sleep(4)

        def restart():
            time.sleep(3)
            p.again()
            p.until(lambda f: f.find("Juniper") and f.find("Willow"), "both kept lists", 30)
            server.start()
            p.sh("cmd connectivity airplane-mode disable")

        p.go("Repaint the hands")
        _send(p, "ASK")
        p.see("Allow", 40)
        disconnect()
        p.until(lambda f: "Lost the connection" in f.all or "Can't connect" in f.all, "Workshop offline", 45)
        p.shot("phone-permission-offline.png")
        p.press("=Allow")
        p.shot("phone-permission-held.png")
        restart()
        done = "Done, one file."
        _on_host(p, done, "assistant", 45, "the permission answer")
        time.sleep(5)
        if _on_host(p, done, "assistant", 1, "the permission answer") != 1:
            raise Wrong("the permission took effect twice")
        print("passed    permission across kill", flush=True)

        session = p.rig.ids["scratch"]
        with contextlib.closing(p.rig.host("workshop")) as h:
            with h.as_(session) as own:
                ask = own.ask("inbox_raise", session=session, title="Which lamp?", body="Pick a lamp", buttons=[{"label": "Blue lamp"}, {"label": "Green lamp"}])["ask"]
                def answer():
                    return own.ask("inbox_wait", session=session, ask=ask, timeout=0)
                p.press("Inbox")
                p.press("Which lamp?")
                p.see("Blue lamp", 25)
                disconnect()
                p.shot("phone-ask-offline.png")
                p.press("Blue lamp")
                if answer()["status"] != "waiting":
                    raise Wrong("answer arrived before reconnect")
                restart()
                p.until(lambda f: answer()["status"] == "answered", "the Inbox answer", 45)
                if answer()["answer"]["button"] != 0:
                    raise Wrong("the wrong lamp")
                print("passed    Inbox button across kill", flush=True)


def cold_starts(p):
    """Twenty process-cold starts on the same clean install, collecting every failure."""
    p.sh(f"pm clear {p.app}")
    failed = []
    for n in range(1, 21):
        try:
            p.sh(f"am force-stop {p.app}")
            if p.sh(f"pidof {p.app}").strip(): raise Wrong("still running")
            report = p.sh(f"getprop sys.boot_completed; uptime; am start -W -n {p.app}/.MainActivity")
            print(f"start {n}: {report.strip()}", flush=True)
            if "Status: ok" not in report or "LaunchState: COLD" not in report:
                raise Wrong("Android didn't report a successful cold launch")
            p.until(lambda f: f.find("Server address") and f.find("=This phone"), "the sign-in screen", 20)
            if not p.sh(f"pidof {p.app}").strip(): raise Wrong("process gone")
            if n in (1, 20): p.shot(f"phone-launch-{n}.png")
        except Exception as e:
            failed.append(n)
            print(f"failed {n}: {str(e)[:250]}", flush=True)
            at = HERE.parent / ".tmp" / f"launch-{os.getpid()}-{n}.log"
            at.write_bytes(p.adb("logcat", "-b", "all", "-d") + p.adb("shell", f"dumpsys activity exit-info {p.app}; uptime"))
            p.shot(f"phone-failed-start-{n}.png")
    print(f"{20 - len(failed)}/20 cold starts passed, failed {failed}", flush=True)
    return int(bool(failed))


ASSISTANT = "android.app.role.ASSISTANT"


def _held_power(p):
    """The power button held, as Android's own long press; it goes to the digital assistant (power_button_long_press 5)."""
    p.sh("input keyevent --longpress KEYCODE_POWER")


def _mic_on(p): return "isForeground=true" in p.sh(f"dumpsys activity services {p.app}/.VoiceService")


def assistant(p):
    "Settings says whether Baude is the digital assistant and opens Android's page for it; then the power button held brings Meta up over the home screen, Android asks for the microphone, and after a no Meta's shell is there with nothing heard; held again it's left"
    before = p.sh(f"cmd role get-role-holders {ASSISTANT}").strip()
    long_press = p.sh("settings get global power_button_long_press").strip()
    try:
        p.sh(f"cmd role remove-role-holder {ASSISTANT} {p.app} 0; pm revoke {p.app} android.permission.RECORD_AUDIO")
        p.again()
        _setting(p, "Digital assistant")
        p.until(lambda f: "Set up" in f.all and "Make Baude the phone's digital assistant" in f.all, "the row saying Baude isn't the assistant, and Set up")
        p.shot("phone-assistant-row.png")
        p.press("Set up")
        _till(lambda: "ManageAssist" in _front(p) or "DefaultApp" in _front(p) or "role" in _front(p).lower(), lambda: "Set up didn't open Android's digital assistant page: " + _front(p), 10)
        p.key("back")
        said = p.sh(f"cmd role add-role-holder {ASSISTANT} {p.app} 0 2>&1; settings put global power_button_long_press 5")
        if p.app not in (holders := p.sh(f"cmd role get-role-holders {ASSISTANT}")): raise Wrong(f"Android didn't make Baude the assistant: {said} {holders}")
        p.key("home")
        _till(lambda: "Launcher" in _front(p), "the home screen")
        p.sh(f"am start -W -n {p.app}/.MainActivity")
        p.until(lambda f: "Baude. Hold the power button and Meta listens" in f.all and "Change" in f.all, "the row saying Baude is the assistant, once back", 10)
        p.key("back")
        p.key("home")
        _till(lambda: "Launcher" in _front(p), "the home screen")
        _held_power(p)
        _till(lambda: "permission" in _front(p).lower(), lambda: "holding power didn't bring Baude up asking for the microphone: " + _front(p), 10)
        p.shot("phone-assistant-asks.png")
        p.press(p.until(lambda f: next((c for c in f.controls if tidy(c.name).replace("\u2019", "'").startswith("Don't allow")), None), "Android's no"))
        f = p.until(lambda f: p.app in _front(p) and any(c.role == "field" and "Ask Meta" in (c.name or "") for c in f.controls) and f, "Meta's shell, its box empty", 10)
        if _mic_on(p): raise Wrong("the microphone is on after it was refused")
        if _up(p): raise Wrong("the keyboard came up with Meta's shell")
        p.shot("phone-assistant-refused.png")
        _held_power(p)
        _till(lambda: "Launcher" in _front(p), lambda: "held again, the home screen isn't back: " + _front(p), 10)
        p.sh(f"am start -W -n {p.app}/.MainActivity")
        p.until(lambda f: f.find("Inbox") and not any(c.role == "field" and "Ask Meta" in (c.name or "") for c in f.controls), "the list, Meta's shell gone", 10)
    finally:
        p.sh(f"settings put global power_button_long_press {long_press if long_press.isdigit() else 1}")
        for holder in before.split():
            p.sh(f"cmd role add-role-holder {ASSISTANT} {holder} 0")
        if not before: p.sh(f"cmd role remove-role-holder {ASSISTANT} {p.app} 0")


def main(argv):
    if "ssh_password" in argv:
        import importlib.util
        if not importlib.util.find_spec("paramiko"):
            print("skipped   ssh_password needs Paramiko 5.1.0 in a test virtualenv")
            argv.remove("ssh_password")
            if not ({f.__name__ for f in PARTS} | {"upgrade", "chat_apk", "composition", "ssh_four"}).intersection(argv):
                return 0
    if "--serial" not in argv:
        one()
    rigs.turn("phone.py " + " ".join(argv))
    rigs.tidy()
    take = lambda flag: argv.pop(argv.index(flag) + 1) if flag in argv else None
    next_apk = take("--next-apk")
    serial, avd, apk = take("--serial"), take("--avd"), take("--apk")
    want = [a for a in argv if not a.startswith("--")]
    apk = pathlib.Path(apk or HERE.parent / "android/baude.apk")
    if not apk.exists():
        sys.exit("no app here: ./android/build.sh")
    rig = rigs.Rig(f"phone{os.getpid()}")
    bad, p, began = 0, None, time.time()
    try:
        if not serial:
            serial = boot(avd or ("blood-chats" if rigs.MAC else room() or apart()), "--software-gpu" in argv)
        rig.up(owner=os.getpid())
        put = run(ADB, "-s", serial, "install", "-r", apk)
        # Trial builds have a key per copy. Only remove the incompatible fixture
        # inside our own disposable read-only emulator, never on a supplied serial.
        if (put.returncode and "INSTALL_FAILED_UPDATE_INCOMPATIBLE" in put.stdout + put.stderr
                and rigs.MAC and GOING and GOING.poll() is None and "-read-only" in GOING.args
                and serial == "emulator-" + GOING.args[GOING.args.index("-port") + 1]
                and apk == HERE.parent / "android/baude.apk" and os.environ.get("OWNER", "0") == "0"):
            if not run(ADB, "-s", serial, "uninstall", "baude.blood").returncode:
                put = run(ADB, "-s", serial, "install", "-r", apk)
        if put.returncode:
            sys.exit("the app can't be installed: " + (put.stdout + put.stderr)[-600:])
        print(f"          the phone is up and the app is on it, {time.time() - began:.0f} s in", flush=True)
        try:
            if want == ["ssh_offline_answers"]:
                p = Phone(rig, serial, sign_in=False)
                ssh_offline_answers(p)
                return 0
            if want == ["cold_starts"]:
                p = Phone(rig, serial, sign_in=False)
                return cold_starts(p)
            if want in (["ssh_edge"], ["put_away"], ["scroll_phone"]):
                {"scroll_phone": scroll_phone, "ssh_edge": ssh_edge, "put_away": put_away}[want[0]](Phone(rig, serial, sign_in=False))
                print(f"passed    {want[0]}")
                return 0
            if want == ["ssh_shortcuts"]:
                ssh_shortcuts(Phone(rig, serial, sign_in=False))
                print("passed    ssh_shortcuts")
                return 0
            if want == ["ssh_notifications"]:
                ssh_notifications(Phone(rig, serial, sign_in=False))
                print("passed    ssh_notifications")
                return 0
            if want == ["kotlin"]:
                kotlin(Phone(rig, serial, sign_in=False))
                print("passed    kotlin")
                return 0
            p = Phone(rig, serial)
            p.next_apk = next_apk
        except Wrong as e:
            step = "ssh_offline_answers" if want == ["ssh_offline_answers"] else "signing in"
            print(f"failed    {step}: {str(e)[:700]}", flush=True)
            kept(serial)
            return 1
        for part in PARTS + [hey_meta, hourly_tap, upgrade, chat_apk, composition, ssh_four, ssh_password, scroll_rate, drag_rows, drag_thumb, butterbench, motion] if want else PARTS:
            if want and part.__name__ not in want:
                continue
            at = time.time()
            try:
                part(p)
                print(f"passed    {part.__name__} ({time.time() - at:.0f} s): {part.__doc__}", flush=True)
            except Exception as e:              # (a slip in a part is a fault of that part's, and the rest go on)
                bad += 1
                print(f"failed    {part.__name__}: {str(e)[:500]}", flush=True)
                try:
                    p.shot(f"phone-{part.__name__}.png")
                    print(p.last_words()[-500:], flush=True)
                except Exception as e:          # (a phone that doesn't answer has no picture either)
                    print(f"          and no picture of it: {str(e)[:200]}", flush=True)
                if part is sign_in:
                    break
            try:
                p.sh("cmd statusbar collapse")
                p.again()                       # (each part begins at the list)
            except Exception as e:
                bad += 1
                print(f"failed    the phone stopped answering after {part.__name__}: {str(e)[:300]}", flush=True)
                break
    finally:
        try:
            if rig.d:
                rig.down()
        finally:
            if GOING and "--keep" in argv:
                print(f"still running: {serial}")
            elif GOING:
                run(ADB, "-s", serial, "emu", "kill") if serial else GOING.terminate()
                with contextlib.suppress(subprocess.TimeoutExpired):
                    GOING.wait(20)
                with contextlib.suppress(ProcessLookupError):
                    os.killpg(GOING.pid, 9)
            if OWN and not (GOING and "--keep" in argv):
                run(ADB, "kill-server")
                rigs.end({pid: born for pid, (born, _) in rigs.marked(f"ANDROID_AVD_HOME={OWN}").items()})
                shutil.rmtree(OWN, ignore_errors=True)
    return 1 if bad else 0


def meta_on_road(p):
    "At Android's largest font Meta keeps a long draft and a tappable Send when turned with the keyboard up"
    try:
        p.sh("settings put system font_scale 2.0; settings put system accelerometer_rotation 0; settings put system user_rotation 0")
        time.sleep(3)
        p.press(p.until(lambda f: f.find("=Meta"), "Meta on Home"))
        p.until(lambda f: f.find("=Rotate"), "Meta's page")
        p.press(p.box)
        words = "Check the clock before the crossing " * 7 + "at noon"
        p.type(words)
        p.until(lambda f: _in_box(f, words), "the full draft upright", 12)
        p.shot("phone-meta-large.png")
        p.sh("settings put system user_rotation 1")
        time.sleep(4)
        p.until(lambda f: _in_box(f, words), "the draft sideways", 10)
        _keyboard(p, True, "Meta turned")
        p.shot("phone-meta-side.png")
        send = p.until(lambda f: f.find("=Send"), "Send above the keyboard", 8)
        p.press(send)
        p.until(lambda f: any(c.role == "field" for c in f.controls) and not _in_box(f, words), "the draft sent by tapping Send", 12)
        if _up(p):
            p.key("back")
        p.until(lambda f: f.find("=Rotate") and "short answer" in f.all, "the reply and status once the keyboard closes", 30)
    finally:
        p.sh("settings put system user_rotation 0; settings put system accelerometer_rotation 1; settings put system font_scale 1.0")
        time.sleep(3)

def reads_back(p):
    "While what came before in a long chat is read, the wheel turns in room of its own over the first line, never on its words; once that's come the words stay where they were"
    import signal, uuid
    sid = p.rig.ids["scratch"]
    at = next(p.rig.root.glob(f"claude/projects/*/{sid}.jsonl"))
    last = next(r for r in reversed(p.rig.said("scratch")) if r.get("type") == "assistant" and any(b.get("type") == "text" for b in r["message"]["content"]))
    with at.open("a") as f:
        for n in range(60):  # (few lines of many bytes: a page of them is soon scrolled through)
            row = json.loads(json.dumps(last))
            row.update(uuid=str(uuid.uuid4()), parentUuid=row["uuid"], padding="-" * 16000)
            row["message"].update(id=f"msg_wheel{n}", content=[{"type": "text", "text": f"Line {n} of the harbour's log. " + "The tide turned and the lamps were lit along the quay. " * 5}])
            f.write(json.dumps(row) + "\n")
    pid, born = p.rig.d["pids"]["server"]
    if rigs.born(pid) != born:
        raise Wrong("the rig's server went away")
    p.go("Repaint the hands")
    p.see("Line 59", 20)
    os.kill(pid, signal.SIGSTOP)
    try:
        p.sh("; ".join([f"input swipe {p.px(150, 200)} {p.px(150, 620)} 60"] * 25))
        time.sleep(1.5)
        p.shot("reads-back.png")
        held = p.until(lambda f: f if any("of the harbour's log" in l.text for l in f.lines) else None, "the log's lines")
        top = min((l for l in held.lines if "of the harbour's log" in l.text), key=lambda l: l.rect.y)
    finally:
        os.kill(pid, signal.SIGCONT)
    time.sleep(3)
    now = p.until(lambda f: next((l for l in f.lines if l.text == top.text), None), "the line that was first")
    p.shot("reads-back-come.png")
    if abs(now.rect.y - top.rect.y) > 1:
        raise Wrong(f"the first line moved from {top.rect.y} to {now.rect.y}")
    before = int(re.search(r"Line (\d+)", top.text)[1]) - 1
    p.sh(f"input swipe {p.px(150, 250)} {p.px(150, 450)} 400")
    p.see(f"Line {before} of", 10)


def handed_over(p):
    "Another program's model picked in a chat opens a new chat on it, told to read this one's transcript"
    p.go("Repaint the hands")
    p.box
    model = p.until(lambda f: next((c for c in f.controls if c.rect.y < 130 and re.match("Opus|Sonnet|Haiku", c.name or "")), None), "the model's button")
    p.press((model.rect.cx, model.rect.cy))
    row = p.until(lambda f: f.find("=GPT 5.4"), "Codex's models")
    p.shot("phone-handover-list.png")
    p.press((row.rect.cx, row.rect.cy))
    p.until(lambda f: "taking this conversation over" in f.all, "the new chat", 20)
    time.sleep(2)
    p.shot("phone-handover.png")
    f = p.until(lambda f: f, "a look")
    if p.rig.ids["scratch"] not in f.all.replace("\n", "").replace(" ", ""):
        raise Wrong(f"it isn't told where the transcript is: {f.all[:600]}")


PARTS.extend([meta_on_road, ssh_edge, put_away, reads_back, assistant, handed_over])


def meta_screen(p):
    "Asked by a misheard name, Meta brings the chat up on the phone, Undo puts the list back; the scratch pad takes a line under a section and shows it"
    def ask(said, gone=True):
        p.press(p.until(lambda f: max((c for c in f.controls if c.role == "field"), key=lambda c: c.rect.bottom, default=None), "Meta's box"))
        p.type(said)
        p.press(p.until(lambda f: f.find("=Send"), "Send"))
        if gone:
            p.until(lambda f: f.all and not f.find("=Rotate") and f, "Meta's page gone", 20)
    p.press("Meta")
    p.see("=Rotate")
    ask('APP go_to {"to": "repaint the hans"}')
    p.until(lambda f: f.find("Repaint the hands") and not f.find("Juniper") and f, "the chat on screen", 10)
    p.shot("phone-meta-brought-up.png")
    p.key("back")
    p.press(p.until(lambda f: f.find("=Meta") or f.find("Meta"), "Meta on the list"))
    p.press(p.see("Undo", 10))
    p.until(lambda f: f.find("Juniper") and not f.find("=Rotate") and f, "the list back", 10)
    p.shot("phone-meta-undone.png")
    p.press("Meta")
    p.see("=Rotate")
    ask('APP scratch_pad {"action": "add", "text": "oat milk and a loaf", "section": "groceries"}', gone=False)
    p.see("Added to Scratch pad under Groceries", 20)
    ask('APP go_to {"to": "the scratch pad"}')
    p.until(lambda f: "oat milk and a loaf" in f.all and "Groceries" in f.all and f, "the pad with its line", 15)
    p.shot("phone-scratch-pad.png")
    p.key("back")


PARTS.extend([meta_screen])


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
