"""A host's restart that waits, on a real host with chats at work: the line at the foot of the left bar, what runs, Force Restart, and nothing said
of another host's. python3 -I test/waits_shown.py (its own rig; BAUDE_DAEMON names our host)."""
import json, os, pathlib, sys, time
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
os.environ["BAUDE_RIG"] = f"waits{os.getpid()}"
import rig as rigs
from person import *

r = rigs.Rig()
try:
    r.up(owner=os.getpid())
    def pid(): h = r.host(); x = h.ask("subscribe", archived=True)["server"]["pid"]; h.close(); return x
    was = pid()
    with Desktop(name="waits") as p:
        p.patience = 12.0
        p.show("Juniper"); assert not p.now.has("Host restart waiting")
        h = r.host(); said = h.ask("restart", **{"do": "free"}); h.close()
        print("asked:", json.dumps(said)[:300])
        p.show("Host restart waiting"); p.show("running · See or force restart"); time.sleep(11); p.settle(0.3, 4); p.shot("waits-foot.png")
        p.press("Host restart waiting"); p.show("Force Restart stops"); p.see("Force Restart"); p.see("See Thread"); p.settle(0.3, 4); p.shot("waits-open.png")
        p.key("esc"); p.lack("Force Restart stops"); p.show("Host restart waiting")
        assert pid() == was, "it restarted by itself with chats at work"
        p.press("Host restart waiting"); p.see("Force Restart"); p.settle(0.3, 4); p.press("Force Restart")
        p.until(lambda f: not f.has("Host restart waiting") and not f.has("Host restarting"), "the line gone", 40)
        p.shot("waits-after.png")
    print("ok: shown for as long as it waited, listed, closed, forced")
finally:
    r.down()
