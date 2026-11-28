"""ACP wire compatibility and Baude event translation without an agy installation."""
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


if __name__ == "__main__":
    unittest.main()
