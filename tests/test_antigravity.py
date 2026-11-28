"""ACP wire compatibility and Baude event translation without an agy installation."""
import json
import os
import tempfile
import threading
import unittest
from unittest.mock import patch

from baudelib import accounts, models, toolnames, wire
from baudelib.antigravity import (AntigravityProc, content_blocks, discover, model_options, normalize_tool,
                                  supported_version)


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

SCRIPT = "for i in 1 2 3; do\n  echo \"step $i\"\ndone\ngit status --short"
# (agy's ACP tool calls as it sends them: the title says what the call does, rawInput is its tool's own arguments)
AGY_CALLS = [
    {"title": "gh pr list -R o/r --state merged --limit 30", "kind": "execute",
     "rawInput": {"CommandLine": "gh pr list -R o/r --state merged --limit 30", "WaitMsBeforeAsync": 10000,
                  "BypassSandbox": True, "toolSummary": "List recently merged PRs"}},
    {"title": "File ../notes.txt", "kind": "read", "rawInput": {"Path": "/tmp/notes.txt", "StartLine": 3, "EndLine": 9}},
    {"title": "notes.txt", "kind": "edit", "rawInput": {"Path": "/tmp/notes.txt", "Target": "world", "Replacement": "there"}},
    {"title": "plan.md", "kind": "edit", "rawInput": {"Path": "/tmp/plan.md", "Content": "Tea.\n", "Overwrite": False}},
    {"title": '"tea \\"history\\"" on Web', "kind": "search", "rawInput": {"query": 'tea "history"'}},
    {"title": "Find hello in the folder", "kind": "search", "rawInput": {"Query": "hello", "SearchPath": "/tmp"}},
    {"title": "A paragraph-long title about something agy did " * 6, "kind": "other", "rawInput": {"x": 1}},
    {"title": SCRIPT, "kind": "execute", "rawInput": {"CommandLine": SCRIPT, "toolSummary": "Step through"}},
]

TOOLS_FAKE = FAKE.replace('''        send({"id": 900, "method": "session/request_permission", "params":
              {"sessionId": "ag-123", "toolCall": {"toolCallId": "call-1", "title": "Run command",
               "rawInput": {"CommandLine": "true"}}, "options":''', '''        for i, call in enumerate(CALLS):
            send({"method": "session/update", "params": {"sessionId": "ag-123", "update":
                  {"sessionUpdate": "tool_call", "toolCallId": f"t{i}", "status": "completed", **call}}})
        send({"id": 900, "method": "session/request_permission", "params":
              {"sessionId": "ag-123", "toolCall": {"toolCallId": "call-1", **CALLS[-1]}, "options":''').replace(
    "prompt_id = None", "prompt_id = None\nCALLS = json.loads(" + repr(json.dumps(AGY_CALLS)) + ")")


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

    def test_tool_calls_named_as_tools(self):
        """agy's calls, as it sends them, reach Baude as the tools they are: a one-word name, the command and the
        file in the input, however long the title; its permission prompt names the same tool."""
        with tempfile.TemporaryDirectory() as folder:
            executable = os.path.join(folder, "agy")
            with open(executable, "w") as file:
                file.write(TOOLS_FAKE)
            os.chmod(executable, 0o700)
            events, asked = [], []
            ready, finished = threading.Event(), threading.Event()

            def received(proc, msg):
                events.append(msg)
                if msg["type"] == "control_request":
                    asked.append(msg["request"])
                    proc.send({"type": "control_response", "response": {"request_id": msg["request_id"],
                               "subtype": "success", "response": {"behavior": "allow"}}})
                if msg["type"] == "control_response":
                    ready.set()
                if msg["type"] == "result":
                    finished.set()

            proc = AntigravityProc(received, lambda _code: None, folder, "antigravity/gemini-3", exe=executable)
            try:
                self.assertTrue(ready.wait(5))
                proc.send({"type": "user", "message": {"role": "user", "content": "Hi"}})
                self.assertTrue(finished.wait(5))
            finally:
                proc.kill()
            calls = [b for e in events if e["type"] == "assistant" for b in e["message"]["content"]
                     if b.get("type") == "tool_use"]
            self.assertEqual(len(calls), len(AGY_CALLS))
            for call, sent in zip(calls, AGY_CALLS):
                if sent["kind"] != "other":  # (nothing says which tool: its title, cut, as below)
                    self.assertFalse(toolnames.is_title(call["name"]), call["name"])
                self.assertNotIn("\n", call["name"])
                self.assertLessEqual(len(toolnames.label(call["name"])), toolnames.TITLE_MOST)
            bash = calls[0]
            self.assertEqual(bash["input"]["command"], AGY_CALLS[0]["rawInput"]["CommandLine"])
            self.assertEqual(bash["input"]["description"], AGY_CALLS[0]["rawInput"]["toolSummary"])
            self.assertEqual((calls[1]["input"]["file_path"], calls[1]["input"]["offset"], calls[1]["input"]["limit"]),
                             ("/tmp/notes.txt", 3, 7))
            self.assertEqual((calls[2]["input"]["old_string"], calls[2]["input"]["new_string"]), ("world", "there"))
            self.assertEqual(calls[3]["input"]["content"], "Tea.\n")
            self.assertEqual(calls[4]["input"]["query"], 'tea "history"')
            self.assertEqual(len(asked), 1)
            self.assertEqual(asked[0]["tool_use_id"], "call-1")
            self.assertEqual(asked[0]["tool_name"], calls[-1]["name"])
            self.assertEqual(asked[0]["input"]["command"], SCRIPT)

    def test_kept_titles_read_as_tools(self):
        """A chat kept from before, its calls named by agy's titles, reads as the same tools; names that are tools'
        own (Claude Code's, MCP's) stay as they are."""
        for call in AGY_CALLS:
            live = normalize_tool(call)
            kept = toolnames.normalize_call(call["title"], call["rawInput"])
            self.assertFalse(toolnames.is_title(kept[0]) and len(kept[0]) > toolnames.TITLE_MOST, kept)
            if call["kind"] in ("execute", "read") or "Path" in call["rawInput"]:
                self.assertEqual(kept, live)
        for name, inp in (("Bash", {"command": "ls"}), ("mcp__mesh__tasks", {"Path": "x"}),
                          ("Read", {"file_path": "/a"}), ("AskUserQuestion", {"questions": []})):
            self.assertEqual(toolnames.normalize_call(name, inp), (name, inp))
            self.assertEqual(toolnames.label(name).startswith("Mesh") or toolnames.label(name) == name, True)
        self.assertEqual(toolnames.normalize_call("pwd", {"CommandLine": "pwd"})[0], "Bash")
        steps = {"steps": [{"status": "done", "title": "Read the file"}, {"status": "in_progress", "title": "Edit it"},
                           {"status": "todo", "title": "Check"}]}  # (agy's own step list, as it sent it live)
        self.assertEqual(normalize_tool({"title": "Run update_steps", "kind": "other", "rawInput": steps}),
                         ("TodoWrite", {"todos": [{"content": "Read the file", "status": "completed"},
                                                  {"content": "Edit it", "status": "in_progress"},
                                                  {"content": "Check", "status": "pending"}]}))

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
