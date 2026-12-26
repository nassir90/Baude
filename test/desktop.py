"""The desktop app against this copy's rig, with no window on the screen, worked by lines of desktop/drive.blood's verbs.

  python3 -I test/desktop.py 'press Repaint the hands' 'show lamp' …    runs the lines; its last frame is .tmp/shots/desktop.png
  python3 -I test/desktop.py -f lines.txt [--light] [--as NAME] [--near] [--size 1100,760]
  python3 -I test/desktop.py --record FOLDER 'see Pages' …              as Record, on the notebooks in FOLDER
"""
import json, os, pathlib, signal, subprocess, sys
HERE = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE / "test"))
import rig

def start(lines, name="desktop", light=False, near=False, size=None, record=None):
    r = rig.running()
    own = r.root / "apps" / name
    own.mkdir(parents=True, exist_ok=True)
    shot = HERE / f".tmp/shots/{name}.png"
    shot.parent.mkdir(parents=True, exist_ok=True)
    ours = {k: os.environ[k] for k in ("BAUDE_WIRE_LOG", "BAUDE_PICK", "BAUDE_SAVE", "BAUDE_BLOOD_HOME") if k in os.environ}
    env = {**ours, **r.env("near" if near else "workshop"), "BAUDE_DRIVE": "\n".join(([f"resize {size}"] if size else []) + lines), "BAUDE_LOOK": "light" if light else "dark", "BAUDE_RIG_APP": str(own)}
    if record:
        env.update(BAUDE_APP="record", RECORD_BLOOD_DATA=str(pathlib.Path(record).resolve()))
    p = subprocess.Popen(rig.boxed(r.root, [HERE / "desktop/baude", "--headless-render", shot, "--frames", "100000"]), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True)
    (own / "pid").write_text(str(p.pid))
    p.left = lambda: r.end_of(name)
    return p


def finish(p, lines, s=60):
    try:
        out = p.communicate(timeout=s)[0]
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        out = p.communicate()[0] + f"\nFAILED: still running after {s} s"
    out += "".join(f"\nFAILED: it left running: {what[:200]}" for _, _, what in p.left())
    return "FAILED" not in out and not p.returncode and out.count("ok ") >= len(lines), out


def main(argv):
    take = lambda flag, d=None: argv.pop(argv.index(flag) + 1) if flag in argv else d
    name, size, f = take("--as", "desktop"), take("--size"), take("-f")
    record = take("--record")
    lines = [a for a in argv if a not in ("--as", "--size", "-f", "--light", "--near", "--record")]
    if f:
        lines = [x for x in pathlib.Path(f).read_text().splitlines() if x.strip()]
    if not lines:
        print(__doc__)
        return 2
    ok, out = finish(start(lines, name, "--light" in argv, "--near" in argv, size, record), lines)
    print(out)
    print(f"{HERE}/.tmp/shots/{name}.png")
    return not ok


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
