"""A Bot's right-click → New session (BaudeInternal#413): the chat it starts is the Bot's as one the Bot spawned is
(bot_of: its memory told, the mesh's tools, the Bot's browser, its Memory page), on the Bot's host and on another."""
import os
import sys
import tempfile
import threading
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
TMP = os.path.realpath(tempfile.mkdtemp(prefix="baude-botnew-"))
for var, sub in (("HOME", "home"), ("XDG_DATA_HOME", "xdg-data"), ("XDG_CONFIG_HOME", "xdg-config"),
                 ("XDG_CACHE_HOME", "xdg-cache"), ("XDG_STATE_HOME", "xdg-state"), ("CLAUDE_CONFIG_DIR", "claude")):
    os.environ[var] = os.path.join(TMP, sub)
    os.makedirs(os.environ[var], exist_ok=True)
os.environ["BAUDE_RUNTIME_DIR"] = tempfile.mkdtemp(prefix="bdr-", dir="/tmp")
os.environ.update(BAUDE_SSH="false", BAUDE_MENU_BAR="0", BAUDE_UPDATE="0", BAUDE_GH="")

from baudelib import wire  # noqa: E402
from baudelib.server import Server  # noqa: E402


class Head:
    def __init__(self, path):
        self.ch, _ = wire.connect_local(path)
        self.req = 0

    def ask(self, msg, timeout=30):
        self.req += 1
        self.ch.sock.settimeout(timeout)
        self.ch.send({**msg, "req": self.req})
        while (r := self.ch.reply()) is not None:
            if r.get("req") == self.req:
                return r
        raise AssertionError(f"no answer to {msg['op']}")


class BotNewSession(unittest.TestCase):
    def host(self, name):
        h = Server(state_dir=os.path.join(TMP, self.id().rsplit(".", 1)[-1], name), name=name, log=lambda _t: None,
                   socket_path=os.path.join(os.environ["BAUDE_RUNTIME_DIR"], f"{name}-{len(self.hosts)}.sock"))
        threading.Thread(target=h.serve_forever, daemon=True).start()
        self.hosts.append(h)
        return h, Head(h.socket_path)

    def setUp(self):
        self.hosts = []
        self.folder = os.path.join(TMP, "work")
        os.makedirs(self.folder, exist_ok=True)
        self.studio, self.head = self.host("Studio")
        self.bot = self.head.ask({"op": "start", "prompt": "", "cwd": self.folder, "attach": True})["session"]["id"]
        self.assertEqual(self.head.ask({"op": "bot", "session": self.bot, "bot": {"name": "Fern"}})["op"], "bot_set")
        with open(self.studio.bot_memory(self.studio.sessions[self.bot])["path"], "w") as f:
            f.write("Fern keeps the release notes.\n")

    def tearDown(self):
        for h in self.hosts:
            h.stopped.set()

    def new_session(self, head, **more):
        """What a head's Bot → New session sends: a draft nested under the Bot (desktop's start_agent_draft, the
        phone's SessionMenu)."""
        got = head.ask({"op": "start", "prompt": "", "draft": True, "cwd": self.folder, "mode": "default",
                        "spawned_by": self.bot, "attach": True, **more})
        self.assertEqual(got["op"], "started", got)
        return got["session"]

    def assert_the_bots(self, host, listed, memory_here):
        s = host.sessions[listed["id"]]
        want = {"id": self.bot, "name": "Fern", "host": self.studio.me["id"]}
        self.assertEqual(listed["bot_of"], want, "listed as the Bot's (its Memory page: botmemory.memory_of)")
        self.assertEqual(s.bot_of(), want)
        self.assertTrue(s.mesh_tools(), "the mesh's tools: bot_docs, tasks")
        self.assertEqual(s.browser_as(), {"id": self.bot, "name": "Fern"}, "the Bot's browser profile")
        for prog in ("claude", "antigravity"):
            with host.lock:
                servers, _rules = host.agent_tools(s, prog)
            self.assertIn("mesh", servers, f"{prog} gets mesh MCP tools")
            self.assertIn("chat", servers, f"{prog} gets chat MCP tools")
            self.assertIn("BAUDE_BOT_OF", servers["mesh"]["env"])
        told = host.child_told(s.bot_of(), memory=getattr(s, "remote_bot_memory", None))
        self.assertIn("child of the Bot Fern", told)
        self.assertEqual("Fern keeps the release notes." in told, memory_here)

    def test_on_the_bots_host(self):
        """The phone's, and the desktop's on the Bot's own host: spawned_by alone, or bot_of with it."""
        self.assert_the_bots(self.studio, self.new_session(self.head), True)
        self.assert_the_bots(self.studio, self.new_session(self.head, bot_of={
            "id": self.bot, "name": "Fern", "host": self.studio.me["id"]}), True)

    def test_on_another_host(self):
        """The desktop's with another host picked for it: the Bot's still, as it says (bot_of); unsaid, no Bot's."""
        lab, head = self.host("Lab")
        listed = self.new_session(head, bot_of={"id": self.bot, "name": "Fern", "host": self.studio.me["id"]})
        self.assertEqual(listed["spawned_by"], self.bot, "listed under the Bot")
        self.assert_the_bots(lab, listed, False)
        self.assertIsNone(self.new_session(head).get("bot_of"), "spawned_by alone names no Bot there")

    def test_on_linked_host_fetches_remote_memory(self):
        """When another host is linked to the Bot's host in the mesh, prefetching loads the Bot's Home.md."""
        import time
        lab, head = self.host("Lab")
        self.assertEqual(head.ask({"op": "link", "where": {"via": "unix", "path": self.studio.socket_path}})["op"], "linking")
        end = time.monotonic() + 10
        while time.monotonic() < end:
            if any(m["id"] == self.studio.me["id"] for m in lab.mesh.view()["members"]):
                break
            time.sleep(0.05)
        listed = self.new_session(head, bot_of={"id": self.bot, "name": "Fern", "host": self.studio.me["id"]})
        lab.prefetch_bot_memory(listed["id"])
        self.assert_the_bots(lab, listed, True)


class DesktopSends(unittest.TestCase):
    """The desktop's Bot → New session (windowremote's new_agent_session, start_agent_draft): its start says whose
    Bot's chat it is (bot_of, with the Bot's host), on the Bot's host and with another picked for it."""
    def test_start_names_the_bot(self):
        from types import SimpleNamespace as NS
        from windowremote import WindowRemote

        class Host:
            def __init__(self, key, sessions):
                self.key, self.sessions, self.info = key, sessions, {"id": key, "home": "/tmp"}
                self.state, self.deactivated, self.mine, self.label, self.sent = "alive", False, False, key[:4], []

            def request(self, msg, reply=None):
                self.sent.append(msg)

        bot_id = "22222222-2222-4222-8222-222222222222"
        studio = Host("33333333-3333-4333-8333-333333333333",
                      {bot_id: {"id": bot_id, "bot": {"name": "Fern"}, "cwd": "/srv/fern", "model": "opus"}})
        lab = Host("44444444-4444-4444-8444-444444444444", {})
        win = NS(model="opus", effort="high", mode="default", agent_starting=False, new_session=lambda **_k: None,
                 composer_box=NS(gate=lambda *_a: None), input=NS(get_buffer=lambda: NS(set_text=lambda _t: None)),
                 effort_dd=NS(get_sensitive=lambda: True))
        win.agent_folder = lambda: win.agent_draft["cwd"] or "~"
        want = {"id": bot_id, "name": "Fern", "host": studio.key}
        for picked in (studio, lab):
            win.agent_starting = False
            WindowRemote.new_agent_session(win, {"id": bot_id, "bot": {"name": "Fern"}, "remote": studio})
            win.agent_draft.update(host=picked, host_key=picked.key)  # (the host picked beside New session)
            self.assertTrue(WindowRemote.start_agent_draft(win, "hello"))
            sent = picked.sent[-1]
            self.assertEqual((sent["op"], sent["spawned_by"], sent["bot_of"]), ("start", bot_id, want))


if __name__ == "__main__":
    unittest.main()
