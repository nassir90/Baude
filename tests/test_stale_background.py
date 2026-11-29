"""Stale background tasks/commands are cleared when a session's claude is replaced or the host restarts. (BaudeInternal#391)"""
import threading
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from baudelib.serversessions import ServerSessions
from baudelib.serverstate import Session


class FakeConn:
    def __init__(self):
        self.sent = []

    def send(self, msg):
        self.sent.append(msg)


class FakeServer(ServerSessions):
    def __init__(self):
        self.lock = threading.RLock()
        self.stopped = threading.Event()
        self.sessions = {}
        self.changes = 0
        self.saved = []
        self.dropped_routes = []
        self.dropped_waits = []
        self.tasks = SimpleNamespace(asks_of=lambda _sid: [], chat_over=lambda *a: None, agent_gone=lambda *a: None)
        self.inbox = SimpleNamespace(agent_gone=lambda *a: None)
        self.phones = SimpleNamespace(phone=lambda _sid: None)
        self.telemetry = SimpleNamespace(note=lambda *a, **kw: None)
        self.state_dir = "/tmp"
        self.me = {"name": "test-host"}

    def changed(self):
        self.changes += 1

    def save(self, s):
        self.saved.append(s.id)

    def drop_routes(self, s):
        self.dropped_routes.append(s.id)

    def drop_waits(self, s):
        self.dropped_waits.append(s.id)

    def account_after(self, _s):
        pass


def make_session(server, sid="s1"):
    s = Session(server, {"id": sid, "cwd": "/tmp", "model": "claude-sonnet-4-6", "created": 1000.0})
    server.sessions[sid] = s
    return s


class ServerStaleBackground(unittest.TestCase):
    def test_track_exposes_running_tasks_and_commands(self):
        srv = FakeServer()
        s = make_session(srv)
        # Background Bash via task_started
        self.assertTrue(srv.track(s, {"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "tb1", "name": "Bash", "input": {"command": "sleep 60", "description": "Wait"}}]}}))
        self.assertTrue(srv.track(s, {"type": "system", "subtype": "task_started", "task_id": "bg1",
                                      "tool_use_id": "tb1", "task_type": "local_bash", "description": "Wait"}))
        self.assertTrue(srv.track(s, {"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "tb1", "content": "Command running in background with ID: bg1."}]}}))
        # Background Bash moved mid-flight via tool_result without task_started
        self.assertTrue(srv.track(s, {"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "tb2", "name": "Bash", "input": {"command": "make", "description": "Build"}}]}}))
        self.assertTrue(srv.track(s, {"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "tb2",
             "content": "Command was manually backgrounded by user with ID: bg2. Output is being written to: /tmp/bg2.out"}]}}))
        # Background subagent
        srv.track(s, {"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "ta1", "name": "Agent", "input": {"run_in_background": True}}]}})
        self.assertTrue(srv.track(s, {"type": "system", "subtype": "task_started", "task_id": "ag1",
                                      "tool_use_id": "ta1", "task_type": "local_agent"}))
        # Turn ends: background commands and subagent remain tracked
        srv.track(s, {"type": "result"})
        self.assertEqual(s.running_tasks(), ["ag1", "bg1", "bg2"])
        self.assertEqual([c["id"] for c in s.commands()], ["bg1", "bg2"])
        self.assertEqual(s.listing()["running_tasks"], ["ag1", "bg1", "bg2"])
        # Notifications remove them
        self.assertTrue(srv.track(s, {"type": "system", "subtype": "task_notification", "task_id": "bg1",
                                      "message": "Command finished"}))
        self.assertTrue(srv.track(s, {"type": "system", "subtype": "task_notification", "task_id": "ag1"}))
        self.assertEqual(s.running_tasks(), ["bg2"])

    def test_track_takes_messages_shaped_otherwise(self):
        """A message (or its blocks) a str where a dict was: not the reader thread's end (the host's
        AttributeError: 'str' object has no attribute 'get' at track, from_claude)."""
        srv = FakeServer()
        s = make_session(srv)
        s.tasks["bg1"] = {"id": "bg1", "what": "sleep 60", "since": 1.0, "background": True}
        for kind in ("assistant", "user", "system", "result"):
            srv.track(s, {"type": kind, "message": "Command finished"})
        self.assertTrue(srv.track(s, {"type": "system", "subtype": "task_notification", "task_id": "bg1",
                                      "message": "Command finished"}))
        # ids that aren't strings, a result's parts with no text or another: the rest of it still taken
        self.assertTrue(srv.track(s, {"type": "assistant", "parent_tool_use_id": {"id": "x"}, "message": {"content": [
            "text", {"type": "tool_use", "id": "tb1", "name": "Bash", "input": "sleep 60"},
            {"type": "tool_use", "id": "ta1", "name": "Agent", "input": ["run_in_background"]}]}}))
        self.assertIsNone(s.calls["tb1"]["parent"])
        srv.track(s, {"type": "system", "subtype": "task_started", "task_id": "ag1", "tool_use_id": ["ta1"],
                      "task_type": "local_agent", "is_backgrounded": True})
        srv.track(s, {"type": "system", "subtype": "task_started", "task_id": "bg2", "tool_use_id": {"id": "tb1"}})
        self.assertTrue(srv.track(s, {"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": ["tb1"], "content": "x"},
            {"type": "tool_result", "tool_use_id": "tb1", "content": [
                {"type": "text", "text": None}, {"type": "image", "text": {"a": 1}}, "plain",
                {"type": "text", "text": "Command running in background with ID: bg3. Output is being written to: /tmp/bg3.out"}]}]}}))
        self.assertEqual(s.running_tasks(), ["ag1", "bg2", "bg3"])

    def test_from_claude_goes_on_past_a_tracking_error(self):
        """track failing, however: what else the message says still handled (sent on to those attached)."""
        srv = FakeServer()
        s = make_session(srv)
        logged, conn = [], FakeConn()
        srv.log = logged.append
        srv.track = lambda *_a: {}.get("x").get("y")
        s.proc = SimpleNamespace()
        s.live.add(conn)
        msg = {"type": "system", "subtype": "task_notification", "task_id": "bg1", "message": "Command finished"}
        with patch("baudelib.serversessions.errorbook.caught") as caught:
            srv.from_claude(s, s.proc, msg)
        self.assertEqual(conn.sent, [{"op": "claude", "session": "s1", "msg": msg}])
        self.assertIn("AttributeError", logged[0])
        caught.assert_called_once()

    def test_silent_proc_restart_clears_commands_and_notifies_live_heads(self):
        srv = FakeServer()
        s = make_session(srv)
        conn = FakeConn()
        s.live.add(conn)
        proc = SimpleNamespace(stopping=True, restarting=True)
        s.proc = proc
        s.tasks["bg1"] = {"id": "bg1", "what": "sleep 60", "since": 1.0, "background": True}
        s.agent_tasks["ag1"] = "ta1"
        s.background_agents.add("ta1")

        srv.claude_exited(s, [proc], 0)

        self.assertIsNone(s.proc)
        self.assertEqual(s.commands(), [])
        self.assertEqual(s.running_tasks(), [])
        self.assertEqual(s.background_agents, set())
        self.assertEqual(conn.sent, [{"op": "claude", "session": "s1",
                                      "msg": {"type": "_tasks_ended", "task_ids": ["ag1", "bg1"]}}])
        self.assertGreaterEqual(srv.changes, 1)

    def test_normal_exit_clears_commands_and_sends_exited(self):
        srv = FakeServer()
        s = make_session(srv)
        conn = FakeConn()
        s.live.add(conn)
        proc = SimpleNamespace(stopping=False, restarting=False)
        s.proc = proc
        s.tasks["bg1"] = {"id": "bg1", "what": "sleep 60", "since": 1.0, "background": True}

        srv.claude_exited(s, [proc], 1)

        self.assertEqual(s.commands(), [])
        self.assertEqual(s.running_tasks(), [])
        self.assertEqual(conn.sent, [{"op": "exited", "session": "s1", "code": 1}])

    def test_ensure_proc_drops_stopping_proc_commands_even_if_spawn_fails(self):
        srv = FakeServer()
        s = make_session(srv)
        s.meta["cwd"] = "/nonexistent-baude-test-folder"
        conn = FakeConn()
        s.live.add(conn)
        killed = []
        old = SimpleNamespace(stopping=True, kill=lambda: killed.append(1), p=SimpleNamespace(wait=lambda _t: None))
        s.proc = old
        s.tasks["bg1"] = {"id": "bg1", "what": "make", "since": 1.0, "background": True}

        with self.assertRaises(OSError):
            srv.ensure_proc(s)

        self.assertEqual(killed, [1])
        self.assertIsNone(s.proc)
        self.assertEqual(s.commands(), [])
        self.assertEqual(s.running_tasks(), [])
        self.assertEqual(conn.sent, [{"op": "claude", "session": "s1",
                                      "msg": {"type": "_tasks_ended", "task_ids": ["bg1"]}}])
        self.assertGreaterEqual(srv.changes, 1)

    def test_restored_session_after_host_restart_has_no_running_tasks(self):
        srv = FakeServer()
        s = make_session(srv)
        self.assertEqual(s.commands(), [])
        self.assertEqual(s.running_tasks(), [])
        self.assertEqual(s.listing()["running_tasks"], [])


class WindowReconcileTasks(unittest.TestCase):
    def _fake_win(self, tasks):
        from windowdrafts import WindowDrafts
        from windowview import WindowView

        class Card:
            def __init__(self, state):
                self.state = state

            def set_state(self, state):
                self.state = state

        class FakeWin:
            settle_tasks = WindowView.settle_tasks
            reconcile_tasks = WindowView.reconcile_tasks
            h_tasks_ended = WindowDrafts.h_tasks_ended

            def __init__(self):
                self.tasks = tasks
                self.tool_cards = {t["tool_use_id"]: Card("background") for t in tasks.values() if t.get("tool_use_id")}
                self.panel_updates = []
                self.panel = SimpleNamespace(update_task=lambda t: self.panel_updates.append((t["task_id"], t["status"])))
                self.indicator_updates = 0

            def update_tasks_indicator(self):
                self.indicator_updates += 1

        return FakeWin()

    def test_restart_into_busy_chat_settles_old_tasks_and_keeps_live_ones(self):
        win = self._fake_win({
            "bg_old": {"task_id": "bg_old", "tool_use_id": "tb_old", "task_type": "local_bash",
                       "status": "running", "from_file": True},
            "ag_old": {"task_id": "ag_old", "tool_use_id": "ta_old", "task_type": "local_agent",
                       "status": "running", "from_file": True},
            "bg_live": {"task_id": "bg_live", "tool_use_id": "tb_live", "task_type": "local_bash",
                        "status": "running", "from_file": True},
        })
        win.reconcile_tasks({"state": "working", "commands": [{"id": "bg_live", "background": True}],
                             "running_tasks": ["bg_live"]})
        self.assertEqual(win.tasks["bg_old"]["status"], "interrupted")
        self.assertEqual(win.tasks["ag_old"]["status"], "interrupted")
        self.assertEqual(win.tasks["bg_live"]["status"], "running")
        self.assertEqual(win.tool_cards["tb_old"].state, "interrupted")
        self.assertEqual(win.tool_cards["ta_old"].state, "interrupted")
        self.assertEqual(win.tool_cards["tb_live"].state, "background")

    def test_reattach_after_host_restart_settles_live_tasks(self):
        win = self._fake_win({
            "bg1": {"task_id": "bg1", "tool_use_id": "tb1", "task_type": "local_bash", "status": "running"},
            "ag1": {"task_id": "ag1", "tool_use_id": "ta1", "task_type": "local_agent", "status": "running"},
        })
        # Even if the new host immediately resumed a queued turn (state="working"), old tasks aren't in running_tasks
        win.reconcile_tasks({"state": "working", "commands": [], "running_tasks": []})
        self.assertEqual(win.tasks["bg1"]["status"], "interrupted")
        self.assertEqual(win.tasks["ag1"]["status"], "interrupted")

    def test_reconcile_stopped_state_settles_all_tasks(self):
        win = self._fake_win({
            "bg1": {"task_id": "bg1", "tool_use_id": "tb1", "task_type": "local_bash", "status": "running"},
        })
        win.reconcile_tasks({"state": "stopped", "commands": []})
        self.assertEqual(win.tasks["bg1"]["status"], "interrupted")

    def test_older_host_without_running_tasks_field_still_settles_dead_commands(self):
        win = self._fake_win({
            "bg_old": {"task_id": "bg_old", "tool_use_id": "tb_old", "task_type": "local_bash", "status": "running"},
            "bg_live": {"task_id": "bg_live", "tool_use_id": "tb_live", "task_type": "local_bash", "status": "running"},
        })
        win.reconcile_tasks({"state": "working", "commands": [{"id": "bg_live", "background": True}]})
        self.assertEqual(win.tasks["bg_old"]["status"], "interrupted")
        self.assertEqual(win.tasks["bg_live"]["status"], "running")

    def test_h_tasks_ended_settles_only_named_ids(self):
        win = self._fake_win({
            "bg1": {"task_id": "bg1", "tool_use_id": "tb1", "task_type": "local_bash", "status": "running"},
            "bg2": {"task_id": "bg2", "tool_use_id": "tb2", "task_type": "local_bash", "status": "running"},
        })
        win.h_tasks_ended({"type": "_tasks_ended", "task_ids": ["bg1"]})
        self.assertEqual(win.tasks["bg1"]["status"], "interrupted")
        self.assertEqual(win.tasks["bg2"]["status"], "running")


if __name__ == "__main__":
    unittest.main()
