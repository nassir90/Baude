"""ACP wire compatibility and Baude event translation without an agy installation."""
import json
import os
import tempfile
import threading
import unittest
from unittest.mock import patch

from baudelib import accounts, models, wire
from baudelib.antigravity import AntigravityProc, content_blocks, discover, model_options, supported_version


FAKE = '''#!/usr/bin/env python3
import json, sys
def send(obj):
    print(json.dumps({"jsonrpc": "2.0", **obj}), flush=True)
prompt_id = None
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    rid = msg.get("id")
    if method == "initialize":
        send({"id": rid, "result": {"protocolVersion": 1, "agentCapabilities":
              {"loadSession": True, "sessionCapabilities": {"resume": {}}}}})
    elif method in ("session/new", "session/load", "session/resume"):
        send({"id": rid, "result": {"sessionId": "ag-123", "modes": {"currentModeId": "default", "availableModes":
              [{"id": m} for m in ("default", "accept-edits", "auto", "plan")]},
              "configOptions": [{"id": "model", "type": "select", "options":
                                 [{"value": "gemini-3", "name": "Gemini 3"}]}]}})
    elif method in ("session/set_mode", "session/set_config_option"):
        if method == "session/set_mode" and len(sys.argv) > 2:
            with open(sys.argv[2], "a") as log:
                log.write(msg["params"]["modeId"] + " ")
        send({"id": rid, "result": {}})
    elif method == "session/prompt":
        prompt_id = rid
        send({"id": 900, "method": "session/request_permission", "params":
              {"sessionId": "ag-123", "toolCall": {"toolCallId": "call-1", "title": "Run command",
               "rawInput": {"CommandLine": "true"}}, "options":
               [{"optionId": "yes", "kind": "allow_once", "name": "Allow"},
                {"optionId": "no", "kind": "reject_once", "name": "Deny"}]}})
    elif rid == 900:
        assert msg["result"]["outcome"]["optionId"] == "yes"
        send({"method": "session/update", "params": {"sessionId": "ag-123", "update":
              {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hello"}}}})
        send({"id": prompt_id, "result": {"stopReason": "end_turn"}})
'''


class AntigravityTests(unittest.TestCase):
    def test_account_usage_is_isolated_and_valid_on_wire(self):
        with tempfile.TemporaryDirectory() as folder, \
                patch("baudelib.accounts.settings_path", return_value=os.path.join(folder, "settings.json")):
            accounts._cache.clear()
            one = accounts.add("antigravity", "Work", os.path.join(folder, "work"))
            two = accounts.add("antigravity", "Personal", os.path.join(folder, "personal"))
            accounts.note_antigravity_usage(one, "same-native-id", 120, 1000, 0.02, "USD")
            accounts.note_antigravity_usage(two, "same-native-id", 40, 1000, 0.01, "USD")
            tracked = accounts.antigravity_usage(one)
            self.assertEqual((tracked["context_used"], tracked["cost_usd"]), (120, 0.02))
            self.assertEqual(accounts.antigravity_usage(two)["context_used"], 40)
            self.assertFalse(wire.problems({"op": "accounts", "accounts": accounts.listing(),
                                            "antigravity_usage": {one: tracked}}, ("reply",)))
            accounts.remove(one)
            self.assertIsNone(accounts.antigravity_usage(one))
            accounts._cache.clear()

    def test_model_and_content_translation(self):
        self.assertEqual(model_options([{"id": "model", "type": "select", "options": [
            {"group": "g", "options": [{"value": "gemini-3", "name": "Gemini 3"}]}]}])[1]["value"],
                         "antigravity/gemini-3")
        self.assertEqual(content_blocks("hello"), [{"type": "text", "text": "hello"}])
        self.assertFalse(supported_version("1.5.0"))
        self.assertTrue(supported_version("agy_acp_server_1.5.1"))

    def test_session_turn_and_resume(self):
        with tempfile.TemporaryDirectory() as folder:
            executable = os.path.join(folder, "agy")
            with open(executable, "w") as file:
                file.write(FAKE)
            os.chmod(executable, 0o700)
            self.assertEqual(discover(executable, folder)[1]["value"], "antigravity/gemini-3")
            events = []
            ready = threading.Event()
            finished = threading.Event()

            def received(_proc, msg):
                events.append(msg)
                if msg["type"] == "control_request":
                    _proc.send({"type": "control_response", "response": {"request_id": msg["request_id"],
                                "subtype": "success", "response": {"behavior": "allow"}}})
                if msg["type"] == "control_response":
                    ready.set()
                if msg["type"] == "result":
                    finished.set()

            proc = AntigravityProc(received, lambda _code: None, folder, "antigravity/gemini-3",
                                   resume="ag-123", exe=executable)
            try:
                self.assertTrue(ready.wait(5))
                proc.send({"type": "user", "message": {"role": "user", "content": "Hi"}})
                self.assertTrue(finished.wait(5))
                self.assertTrue(any(e.get("message", {}).get("content") ==
                                    [{"type": "text", "text": "Hello"}] for e in events))
                self.assertEqual(next(e for e in events if e["type"] == "result")["subtype"], "success")
            finally:
                proc.kill()

    def test_permission_modes(self):
        """Each of Baude's modes reaches agy as its own session mode; Bypass allows agy's asks without asking."""
        self.assertEqual(models.program_mode("antigravity", "dontAsk"), "default")
        self.assertEqual(models.program_mode("antigravity", "auto"), "auto")
        with tempfile.TemporaryDirectory() as folder:
            executable, log = os.path.join(folder, "agy"), os.path.join(folder, "modes.log")
            with open(executable, "w") as file:
                file.write(FAKE.replace("#!/usr/bin/env python3", "#!/usr/bin/env python3\nimport sys\n"
                                        f"sys.argv[1:] = ['acp', {log!r}]"))
            os.chmod(executable, 0o700)
            events, answered, finished = [], threading.Event(), threading.Event()
            replies = {}

            def received(_proc, msg):
                events.append(msg)
                if msg["type"] == "control_response":
                    replies[msg["response"]["request_id"]] = msg["response"]
                    answered.set()
                if msg["type"] == "result":
                    finished.set()

            proc = AntigravityProc(received, lambda _code: None, folder, "antigravity/gemini-3", exe=executable,
                                   mode="acceptEdits")
            try:
                self.assertTrue(answered.wait(5))
                self.assertEqual(replies[proc.init_rid]["response"]["current_permission_mode"], "acceptEdits")
                for rid, mode in (("m1", "plan"), ("m2", "dontAsk"), ("m3", "bypassPermissions")):
                    answered.clear()
                    proc.send({"type": "control_request", "request_id": rid,
                               "request": {"subtype": "set_permission_mode", "mode": mode}})
                    self.assertTrue(answered.wait(5))
                self.assertEqual([replies[r]["subtype"] for r in ("m1", "m2", "m3")], ["success", "error", "success"])
                self.assertEqual(proc.mode, "bypassPermissions")
                proc.send({"type": "user", "message": {"role": "user", "content": "Hi"}})
                self.assertTrue(finished.wait(5))
                self.assertFalse(any(e["type"] == "control_request" for e in events))
                self.assertEqual(next(e for e in events if e["type"] == "result")["subtype"], "success")
                with open(log) as file:
                    self.assertEqual(file.read().split(), ["accept-edits", "plan", "default"])
            finally:
                proc.kill()


STEERED = """#!/usr/bin/env python3
import json, os, sys
def send(obj):
    print(json.dumps({"jsonrpc": "2.0", **obj}), flush=True)
def say(text):
    send({"method": "session/update", "params": {"sessionId": "ag-1", "update":
          {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}})
log = open(os.environ["FAKE_AGY_LOG"], "a")
REFUSE = os.environ.get("FAKE_AGY_REFUSE") == "1"
turn = None  # (the session/prompt whose turn is going: it asks a question in the chat and waits for a steer)
for line in sys.stdin:
    msg = json.loads(line)
    method, rid = msg.get("method"), msg.get("id")
    if method == "initialize":
        send({"id": rid, "result": {"protocolVersion": 1, "agentInfo": {"version": "1.5.1"},
              "agentCapabilities": {"sessionCapabilities": {}}}})
    elif method == "session/new":
        send({"id": rid, "result": {"sessionId": "ag-1"}})
    elif method == "session/prompt":
        text = msg["params"]["prompt"][-1]["text"]
        log.write(json.dumps({"prompt": text, "during": turn is not None}) + "\\n"); log.flush()
        if turn is None and text != "Pick a colour":  # (any other turn: answered, over)
            say("Noted.")
            send({"id": rid, "result": {"stopReason": "end_turn"}})
        elif turn is None:
            turn = rid
            say("Which one? [1] red [2] blue")
        elif REFUSE:
            send({"id": rid, "error": {"code": -32000, "message": "a turn is going"}})
        else:  # (a steer: taken into the turn going, its answer read, the turn ended)
            say(" You said: " + text)
            send({"id": rid, "result": {"stopReason": "end_turn"}})
            send({"id": turn, "result": {"stopReason": "end_turn"}}); turn = None
    elif method == "session/cancel" and turn is not None:
        send({"id": turn, "result": {"stopReason": "cancelled"}}); turn = None
    elif rid is not None:
        send({"id": rid, "error": {"code": -32601, "message": "Method not supported"}})
"""


class AntigravitySteerTests(unittest.TestCase):
    """A message sent while an agy turn is going (Send now, or the answer to a question it asked in the chat and
    waits on) is given to that turn at once as a session/prompt, not held till the turn's end, which never comes."""

    def run_fake(self, refuse):
        with tempfile.TemporaryDirectory() as folder:
            exe, log = os.path.join(folder, "agy"), os.path.join(folder, "prompts.log")
            with open(exe, "w") as f:
                f.write(STEERED)
            os.chmod(exe, 0o700)
            events, results = [], []
            ready, asked, over = threading.Event(), threading.Event(), threading.Event()

            def received(_proc, msg):
                events.append(msg)
                if msg["type"] == "control_response":
                    ready.set()
                if msg["type"] == "stream_event" and "Which one?" in json.dumps(msg):
                    asked.set()
                if msg["type"] == "result":
                    results.append(msg)
                    if len(results) == (2 if refuse else 1):
                        over.set()

            env = {"FAKE_AGY_LOG": log, "FAKE_AGY_REFUSE": "1" if refuse else "0"}
            proc = AntigravityProc(received, lambda _code: None, folder, "antigravity/default", exe=exe, env=env)
            try:
                self.assertTrue(ready.wait(10))
                proc.send({"type": "user", "message": {"role": "user", "content": "Pick a colour"}})
                self.assertTrue(asked.wait(10), "the question asked")
                proc.send({"type": "user", "message": {"role": "user", "content": "blue"}})
                if refuse:  # (agy won't take it into the turn: kept for a turn of its own, once this one's over)
                    self.assertFalse(over.wait(1))
                    proc.request("int", {"subtype": "interrupt"})
                self.assertTrue(over.wait(10), "the turn ended")
            finally:
                proc.kill()
            with open(log) as f:
                return [json.loads(line) for line in f], events, results

    def test_message_sent_at_turn_steers_it(self):
        prompts, events, results = self.run_fake(refuse=False)
        self.assertEqual(prompts, [{"prompt": "Pick a colour", "during": False}, {"prompt": "blue", "during": True}])
        said = "".join(((e.get("event") or {}).get("delta") or {}).get("text", "") for e in events
                       if e["type"] == "stream_event")
        self.assertIn("You said: blue", said)
        self.assertEqual(len(results), 1)  # (one turn: both of its prompts answered, then over)
        self.assertEqual(results[0]["subtype"], "success")

    def test_refused_steer_runs_as_its_own_turn(self):
        prompts, _events, results = self.run_fake(refuse=True)
        self.assertEqual([p["prompt"] for p in prompts], ["Pick a colour", "blue", "blue"])
        self.assertEqual(prompts[2]["during"], False)
        self.assertEqual([r["subtype"] for r in results], ["error_during_execution", "success"])


if __name__ == "__main__":
    unittest.main()
