"""Only for harness_test.py: a check that has a program started, which stays or ends as the rig's stand-in is told."""
import subprocess
from checks import *


@check(ways=(DARK,), web=True)
def starts_a_program(p):
    "A program is started, as an app does an editor or a tool"
    if isinstance(p, Desktop):
        p.verb('call Run {"argv":["record"],"cwd":"","stdin":""}')
    else:
        env = {**p.rig.env(), "HOME": f"{p.rig.root}/apps/{p.name}", "BAUDE_RIG_APP": f"{p.rig.root}/apps/{p.name}"}
        subprocess.run(["/bin/sh", "-c", "record >/dev/null 2>&1 &"], env=env, check=True)
    ran = p.rig.root / "ran"
    end = time.time() + 4
    while not (ran.exists() and p.name in ran.read_text()):
        expect(time.time() < end, "it wasn't started")
        time.sleep(0.05)
    p.rest(0.2)
