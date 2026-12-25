#!/usr/bin/env python3
"""A command run, and what the apps it starts did to this Mac's Dock (BaudeInternal#824): a test's app gets no icon there,
so the Dock has as many after a run as before it, and never comes in front of the one somebody's using.

  python3 rust/scenes/dock_icons.py COMMAND [ARGUMENT…]

Says how many apps it started (Baude, Record, Emission, Multiplex: whatever macOS counts as one), how many icons the Dock
put up for them, and how often one came in front; fails if either isn't none, or if the command did. Only the command's
own are counted, told by a mark in their environment, so other runs at the same time don't matter. Nothing's asked for:
macOS's own lsappinfo tells of apps, the Dock's own log of its icons."""
import re
import subprocess
import sys
import threading
import time
import os
import uuid

MARK = "BAUDE_DOCK_CHECK"


def follow(command, each):
    """The lines of command (started here, till it's stopped) given to each as they come."""
    process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, errors="replace")
    thread = threading.Thread(target=lambda: [each(line) for line in process.stdout], daemon=True)
    thread.start()
    return process, thread


def marked(pid, mark):
    """Whether pid is the command's: it or what started it has the mark, or was started by this (a script may start its
    app with an environment of its own, and macOS shows none of its own programs')."""
    for _ in range(12):
        if pid == os.getpid():
            return True
        said = subprocess.run(["ps", "eww", "-o", "ppid=,command=", "-p", str(pid)], capture_output=True, text=True, errors="replace").stdout
        if f"{MARK}={mark}" in said:
            return True
        parent = said.split(None, 1)
        if not parent or int(parent[0]) <= 1:
            return False
        pid = int(parent[0])
    return False


def main():
    if sys.platform != "darwin" or len(sys.argv) < 2:
        sys.exit(__doc__)
    mark = uuid.uuid4().hex
    ours, icons, shown, front, told_of, handling = {}, [], [], [], set(), [None]

    def app(line):
        about = re.search(r'affectedASN=(?:"[^"]*" )?ASN:0x0-0x([0-9a-f]+)', line)
        if not about:
            return
        asn = about[1]
        if "ApplicationBirth " in line:
            if '"ApplicationType"="Foreground"' in line:
                shown.append(asn)
            pid, program = re.search(r'"pid"=(\d+)', line), re.search(r'"CFBundleExecutablePath"="([^"]*)"', line)
            if pid and marked(pid[1], mark):
                ours[asn] = os.path.basename(program[1]) if program else pid[1]
        elif "ApplicationTypeChanged " in line and '"ApplicationType"="Foreground"' in line:
            shown.append(asn)
        elif "BecameFrontmost" in line or "FrontmostApplication" in line:
            front.append(asn)

    def dock(line):
        # (an icon's put up while the Dock's handling what it was told of the app)
        if told := re.search(r"Handling LSNotificationCode: \S+ for asn: 0x0 0x([0-9a-f]+)", line):
            handling[0] = told[1]
            told_of.add(told[1])
        elif "Inserting tile" in line and handling[0]:
            icons.append(handling[0])

    following = [
        follow(["/usr/bin/lsappinfo", "listen", "+all", "forever"], app),
        follow(["/usr/bin/log", "stream", "--level", "debug", "--style", "compact", "--predicate",
                'process == "Dock" AND subsystem == "com.apple.dock"'], dock),
    ]
    try:
        time.sleep(2)
        code = subprocess.run(sys.argv[1:], env=dict(os.environ, **{MARK: mark})).returncode
        time.sleep(3)
        stopped = [process.args[0] for process, _ in following if process.poll() is not None]
    finally:
        for process, _ in following:
            process.terminate()
        for process, thread in following:
            process.wait()
            thread.join(5)
    # (one that found an icon of its program's there already used that: none's put up, but it's on the Dock)
    put = [ours[asn] for asn in icons + [asn for asn in set(shown) if asn not in icons] if asn in ours]
    came = [ours[asn] for asn in front if asn in ours]
    print(f"dock_icons: {len(ours)} apps started, {len(put)} icons put on the Dock, {len(came)} times in front")
    for what, names in [("on the Dock", put), ("in front", came)]:
        for name in sorted(set(names)):
            print(f"  {what}: {name}, {names.count(name)}")
    if not ours:
        print("  (no app was started: nothing's shown by this)")
    blind = bool(stopped) or bool(ours) and not told_of & set(ours)
    if blind:
        print("  (the Dock's log couldn't be read" + (f": {', '.join(stopped)} ended early" if stopped else "") + ": nothing's shown by this)")
    sys.exit(code or (1 if put or came or blind or not ours else 0))


if __name__ == "__main__":
    main()
