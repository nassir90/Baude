# Testing

Three commands need nothing but the compiler: `sh tools/check.sh`, `./sandboxed-blood test client`, `./sandboxed-blood test daemon`.

The rest work the apps against real hosts with made-up chats and a fake Claude, all of it in a folder of its own under `/tmp`, in a sandbox that keeps them from
your own Baude. The hosts they make their chats with, and compare ours with, are the Rust Baude's: put `baude-daemon`, `baude-server`, `fake-codex` and
`pi-claude`, built from `rust/` at the tag `rust-v0.1.247`, in `.tmp/reference-bins` (`BAUDE_BINS_FROM` names another folder).

    python3 -I test/rig.py up                 # two hosts in a mesh, and a server
    python3 -I test/rig.py chats clock        # the chats' keys, ids and names
    python3 -I test/day.py                    # a person's day: every check of test/checks, each in an app of its own
    python3 -I test/day.py main_menu --dark   # one, by its name
    python3 -I test/day.py --web              # in the web page
    python3 -I test/speed.py                  # how fast it is; over a limit it fails
    python3 -I test/phone.py                  # the Android app, on an emulator it starts and ends
    python3 -I test/host.py                   # our host beside the Rust one, each answer and file compared
    python3 -I test/rig.py down

A check is a function in `test/checks/`, given a person at an app:

    @check("D-26", web=True)
    def main_menu(p):
        "The main menu's button closes it, and it stays closed"
        p.go_to("Fix the slow clock")
        p.need("open-menu"); p.press("open-menu")
        p.see("Settings")

`person.py` has what a person can do and see, `fake_claude.py` what the words sent to it make it do (`SLOW 80`, `ASK`, `QUESTION`, `FAIL`…), `heavy.py` the made-up chats.
The numbers beside a check's name are of a list that isn't kept here.

## ButterBench

Build a separate debuggable APK with `BUTTERBENCH=1 sh android/build.sh` for the emulator. Keep this option off for distribution.
Run `python3 -I test/butterbench.py phone` with the test rig above and ffmpeg installed. Set `BUTTER_AVD` to choose an emulator.
The rig makes the chats and media. The benchmark writes its measurements to `.tmp/butterbench`.
Use `REPORT_ONLY=1` to score existing results. The scorer in `test/butter_judge.py` comes from Baude's earlier public ButterBench.

The separate `test/finger_scroll` package reproduces a hover issue in Blood UI 0.0.22. To run it, add it to the workspace members
in a test checkout and run `./sandboxed-blood test finger_scroll`. On the stock UI the mouse case passes and the touch case fails.
