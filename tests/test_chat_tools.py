"""Which tools a chat's agent gets of its host, and whose browser profile they drive (baudelib/serversessions.py's
agent_tools, Session.browser_as and bot_of)."""
import json
import os
import sys
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import emissiontools, meshtools  # noqa: E402
from baudelib.serversessions import ServerSessions  # noqa: E402
from baudelib.serverstate import SHARED_BROWSER, Session  # noqa: E402


def session(sid, **meta):
    s = object.__new__(Session)
    s.meta, s.app_tools = {"id": sid, **meta}, None
    s.server = types.SimpleNamespace(me={"id": "host-a"})
    return s


class ChatToolsTests(unittest.TestCase):
    def test_whose_browser(self):
        """A Bot drives its own profile; a chat it started, the Bot's; a chat started with a named one, that; any
        other chat, the chats' shared one (BaudeInternal#338, #339)."""
        bot = session("bot-1", bot={"name": "Ada"})
        self.assertEqual(bot.browser_as(), {"id": "bot-1", "name": "Ada"})
        child = session("c-1", bot_of={"id": "bot-1", "name": "Ada", "host": "host-b"})
        self.assertEqual(child.browser_as(), {"id": "bot-1", "name": "Ada"})
        self.assertTrue(child.mesh_tools(), "a Bot's subchat has the mesh's tools, its tasks among them")
        plain = session("p-1")
        self.assertEqual(plain.browser_as(), SHARED_BROWSER)
        self.assertFalse(plain.mesh_tools())
        named = session("n-1", browser_profile="Work  account", bot_of={"id": "bot-1", "name": "Ada"})
        self.assertEqual(named.browser_as(), {"id": "profile:Work account", "name": "Work account"})

    def test_every_chat_has_a_browser(self):
        """Every chat's agent has the browser tools, told whose profile to drive; a Bot's subchat's mesh tools are
        told its Bot too; a side question has none."""
        server = object.__new__(ServerSessions)
        server.socket_path = "/tmp/x.sock"
        servers, _rules = server.agent_tools(session("p-1"), "claude")
        env = servers[emissiontools.NAME]["env"]
        self.assertEqual(json.loads(env["BAUDE_BROWSER_AS"]), SHARED_BROWSER)
        self.assertNotIn(meshtools.NAME, servers)
        child = session("c-1", bot_of={"id": "bot-1", "name": "Ada", "host": "host-b"})
        servers, _rules = server.agent_tools(child, "claude")
        self.assertEqual(json.loads(servers[meshtools.NAME]["env"]["BAUDE_BOT_OF"])["id"], "bot-1")
        servers, _rules = server.agent_tools(session("e-1", ephemeral=True), "claude")
        self.assertNotIn(emissiontools.NAME, servers)

    def test_subagent_carries_its_bot(self):
        """A chat started from a Bot's chat's tools (start_session) says which Bot it's of, so it's that Bot's
        wherever it runs (#339)."""
        os.environ["BAUDE_BOT_OF"] = json.dumps({"id": "bot-1", "name": "Ada", "host": "host-b"})
        try:
            self.assertEqual(meshtools.bot_lineage()["id"], "bot-1")
        finally:
            del os.environ["BAUDE_BOT_OF"]
        self.assertIsNone(meshtools.bot_lineage())

    def test_child_uses_bot_host_for_docs_and_tasks(self):
        """Its Bot's host, not this child's, owns the docs and task store."""
        bot = {"id": "bot-1", "name": "Test Bot", "host": "host-b"}
        with mock.patch.dict(os.environ, {"BAUDE_BOT_OF": json.dumps(bot)}):
            mesh = meshtools.Mesh("child", "/tmp/host.sock")
            calls = []
            mesh.where = lambda host: {"host": host}

            def request(where, msg, **_):
                calls.append((where, msg))
                return {"entries": [], "tasks": []}

            mesh.request = request
            self.assertEqual(mesh.bot_docs({"action": "list"}), {"entries": []})
            self.assertEqual(mesh.tasks({}), [])
            self.assertEqual([msg["session"] for _, msg in calls], ["bot-1", "bot-1"])
            self.assertEqual([where for where, _ in calls], [{"host": "host-b"}] * 2)

    def test_another_bots_docs_and_tasks_by_name(self):
        """A Bot reads another Bot's docs and tasks by its session or its name, on whichever host it is
        (BaudeInternal#435): found across the mesh, its host asked."""
        mesh = meshtools.Mesh("me", "/tmp/host.sock")
        mesh.local = {"host": "here"}
        far = {"via": "mesh", "host": "host-b", **mesh.relay}
        mesh.hosts = lambda: [{"id": "host-b", "here": False, "reachable": True}]
        mesh.sessions = lambda where: [{"id": "me", "bot": {"name": "Ada"}}] if where is mesh.local else [
            {"id": "plain"}, {"id": "bot-2", "bot": {"name": "Juniper"}}]
        calls = []

        def request(where, msg, **_):
            calls.append((where, msg))
            return {"entries": [], "tasks": [], "path": "Home.md", "text": "# Juniper"}

        mesh.request = request
        with mock.patch.object(meshtools, "bot_lineage", return_value=None):
            self.assertEqual(mesh.bot_docs({"session": "juniper", "action": "read", "path": "Home.md"})["text"],
                             "# Juniper")
            mesh.tasks({"session": "bot-2"})
            mesh.bot_docs({"action": "list"})  # (none named: its own, here)
            with self.assertRaises(ValueError):
                mesh.tasks({"session": "Nobody"})
            listed = mesh.sessions
            mesh.sessions = lambda where: listed(where) + ([{"id": "bot-3", "bot": {"name": "juniper"}}]
                                                           if where is mesh.local else [])
            with self.assertRaisesRegex(ValueError, "2 Bots"):  # (two of that name: which isn't guessed)
                mesh.tasks({"session": "Juniper"})
            mesh.sessions = lambda where: listed(where) + ([{"id": "x", "bot": {"name": "bot-2"}}]
                                                           if where is mesh.local else [])
            mesh.tasks({"session": "bot-2"})  # (an id, though a Bot here's called that: the id's)
        self.assertEqual([(w, m["session"]) for w, m in calls], [(far, "bot-2"), (far, "bot-2"), (mesh.local, "me"),
                                                                    (far, "bot-2")])

    def test_new_sessions_asked_about(self):
        """A session an agent starts is asked about (Do Here or New Session) unless the person asked for it: its
        tool's among those asked about, and says whether they did (BaudeInternal#453)."""
        self.assertIn("start_session", meshtools.ASKED)
        self.assertEqual(meshtools.NEW_SESSION, "mcp__mesh__start_session")
        self.assertEqual(meshtools.SCHEMAS["start_session"][1]["asked"]["type"], "boolean")

if __name__ == "__main__":
    unittest.main()
