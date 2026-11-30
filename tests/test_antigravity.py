"""ACP wire compatibility and Baude event translation without an agy installation."""
import json
import os
import tempfile
import threading
import time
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

    def test_subagents_followed_from_agy_records(self):
        """agy's subagent (invoke_subagent: an Agent card) shows as Claude Code's do: task_started, its steps as its
        messages (parent_tool_use_id), and task_notification with its report, read from agy's own records of it, which
        it doesn't send over ACP (BaudeInternal#341)."""
        call = {"title": "Run invoke_subagent", "kind": "other", "rawInput": {
            "Model": "inherit", "Prompt": "Read readme.txt and report its second line.", "Role": "File Reader",
            "TypeName": "self"}}
        hook = '        send({"id": 900, "method": "session/request_permission", "params":'
        fake = FAKE.replace(hook, '        send({"method": "session/update", "params": {"sessionId": "ag-123", "update":'
                            ' {"sessionUpdate": "tool_call", "toolCallId": "sub-1", "status": "completed", **CALL}}})\n'
                            + hook).replace(
            "prompt_id = None", "prompt_id = None\nCALL = json.loads(" + repr(json.dumps(call)) + ")")
        with tempfile.TemporaryDirectory() as folder:
            brain = os.path.join(folder, "antigravity-acp", "brain")
            subs = os.path.join(brain, "ag-123", ".system_generated", "subagents")
            logs = os.path.join(brain, "conv-sub", ".system_generated", "logs")
            os.makedirs(subs)
            os.makedirs(logs)
            with open(os.path.join(subs, "conv-sub.json"), "w") as f:
                json.dump({"conversationId": "conv-sub", "subagentDescriptor": {"typeName": "self",
                           "role": "File Reader"}, "state": "SUBAGENT_STATE_ALIVE", "spawnStepIndex": 4}, f)
            steps = [
                {"step_index": 0, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "content": "<SYSTEM_MESSAGE>..."},
                {"step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "content": "Reading it.",
                 "tool_calls": [{"name": "read_file", "args": {"Path": '"/tmp/readme.txt"'}}]},
                {"step_index": 2, "source": "MODEL", "type": "GENERIC", "status": "DONE",
                 "content": "1: line one\n2: the needle"},
                {"step_index": 3, "source": "MODEL", "type": "PLANNER_RESPONSE", "tool_calls": [
                    {"name": "send_message", "args": {"Message": '"The second line is: the needle"',
                                                      "Recipient": '"ag-123"'}}]},
                {"step_index": 4, "source": "MODEL", "type": "GENERIC", "status": "DONE", "content": "Message sent"},
            ]
            with open(os.path.join(logs, "transcript.jsonl"), "w") as f:
                f.write("".join(json.dumps(x) + "\n" for x in steps))
            executable = os.path.join(folder, "agy")
            with open(executable, "w") as file:
                file.write(fake)
            os.chmod(executable, 0o700)
            events = []
            ready, over = threading.Event(), threading.Event()

            def received(_proc, msg):
                events.append(msg)
                if msg["type"] == "control_request":
                    _proc.send({"type": "control_response", "response": {"request_id": msg["request_id"],
                                "subtype": "success", "response": {"behavior": "allow"}}})
                if msg["type"] == "control_response":
                    ready.set()
                if msg.get("subtype") == "task_notification":
                    over.set()

            with patch.dict(os.environ, {"BAUDE_ANTIGRAVITY_HOME": folder}):
                proc = AntigravityProc(received, lambda _code: None, folder, "antigravity/gemini-3", exe=executable)
            try:
                self.assertTrue(ready.wait(5))
                proc.send({"type": "user", "message": {"role": "user", "content": "Hi"}})
                self.assertTrue(over.wait(10), [e.get("subtype") or e["type"] for e in events])
                started = next(e for e in events if e.get("subtype") == "task_started")
                self.assertEqual((started["tool_use_id"], started["task_type"], started["description"]),
                                 ("sub-1", "local_agent", "File Reader"))
                inside = [e for e in events if e.get("parent_tool_use_id") == "sub-1"]
                uses = [b for e in inside for b in e["message"]["content"] if b.get("type") == "tool_use"]
                self.assertEqual((uses[0]["name"], uses[0]["input"].get("file_path")), ("Read", "/tmp/readme.txt"))
                self.assertIn("Reading it.", json.dumps(inside))
                results = [b for e in inside for b in e["message"]["content"] if b.get("type") == "tool_result"]
                self.assertEqual(results[0]["tool_use_id"], uses[0]["id"])
                self.assertIn("the needle", results[0]["content"])
                note = next(e for e in events if e.get("subtype") == "task_notification")
                self.assertEqual((note["status"], note["summary"]), ("completed", "The second line is: the needle"))
            finally:
                proc.kill()

    def test_quota_notice_ends_turn_as_usage_limit(self):
        """agy's quota notice, said as a reply, ends the turn as a usage limit's (an error, when it resets kept for its
        resume), and auto-disables its subscription where that's on (BaudeInternal#346)."""
        from baudelib.antigravity import quota_reset
        notice = ("⚠ Individual quota reached. Please upgrade your subscription to increase your limits. "
                  "Resets in 3h50m55s.")
        self.assertEqual(quota_reset(notice, now=1000), 1000 + 3 * 3600 + 50 * 60 + 55)
        self.assertEqual(quota_reset("Individual quota reached. Resets in 4m35s.", now=0), 4 * 60 + 35)
        self.assertIsNone(quota_reset("Your quota is fine. Here's the plan."))
        self.assertIsNone(quota_reset("Individual quota reached."))  # (no time said: not taken as one)
        fake = FAKE.replace('"text": "Hello"', '"text": ' + repr(notice).replace("'", '"'))
        with tempfile.TemporaryDirectory() as folder, \
                patch("baudelib.accounts.settings_path", return_value=os.path.join(folder, "settings.json")):
            accounts._cache.clear()
            accounts.set_switch(accounts.usage_key("antigravity", ""), auto_disable=True)
            executable = os.path.join(folder, "agy")
            with open(executable, "w") as file:
                file.write(fake)
            os.chmod(executable, 0o700)
            events, disabled = [], []
            ready, finished = threading.Event(), threading.Event()

            def received(_proc, msg):
                events.append(msg)
                if msg["type"] == "control_request":
                    _proc.send({"type": "control_response", "response": {"request_id": msg["request_id"],
                                "subtype": "success", "response": {"behavior": "allow"}}})
                if msg["type"] == "control_response":
                    ready.set()
                if msg["type"] == "result":
                    finished.set()

            proc = AntigravityProc(received, lambda _code: None, folder, "antigravity/gemini-3", exe=executable)
            proc.on_disabled = lambda key, reset: disabled.append(key)
            try:
                self.assertTrue(ready.wait(5))
                proc.send({"type": "user", "message": {"role": "user", "content": "Hi"}})
                self.assertTrue(finished.wait(5))
                result = next(e for e in events if e["type"] == "result")
                self.assertTrue(result["is_error"])
                self.assertEqual(result["subtype"], "error")
                self.assertIn("quota reached", result["result"])
                self.assertIsNotNone(proc.limit_reset)
                self.assertEqual(disabled, [accounts.usage_key("antigravity", "")])
            finally:
                proc.kill()
                accounts._cache.clear()

    def test_unprompted_output_is_a_turn_that_ends(self):
        """What agy says after its turn's over (it wakes its model as a background command it ran ends, the turn
        cut short by its quota notice) is a turn of its own, over once agy's quiet: never one left going with nothing
        to end it, its chat shown working for good (BaudeInternal#414). A late call's end alone isn't a turn; an
        interrupt ends agy's own at once."""
        late = FAKE.replace('''        send({"id": 900, "method": "session/request_permission", "params":''', '''        send({"method": "session/update", "params": {"sessionId": "ag-123", "update":
              {"sessionUpdate": "tool_call", "toolCallId": "bg-1", "title": "sleep 9", "kind": "execute",
               "rawInput": {"CommandLine": "sleep 9", "WaitMsBeforeAsync": 500}}}})
        send({"id": prompt_id, "result": {"stopReason": "end_turn"}})
        continue
        send({"id": 900, "method": "session/request_permission", "params":''').replace("    elif rid == 900:", '''    elif method == "test/late":
        send({"method": "session/update", "params": {"sessionId": "ag-123", "update":
              {"sessionUpdate": "tool_call_update", "toolCallId": "bg-1", "status": "completed",
               "rawOutput": {"output": "done"}}}})
        if msg["params"]["say"]:
            send({"method": "session/update", "params": {"sessionId": "ag-123", "update":
                  {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "It finished."}}}})
    elif method == "session/cancel":
        pass
    elif rid == 900:''')
        with tempfile.TemporaryDirectory() as folder, patch.object(AntigravityProc, "OWN_TURN_QUIET_S", 0.3):
            executable = os.path.join(folder, "agy")
            with open(executable, "w") as file:
                file.write(late)
            os.chmod(executable, 0o700)
            events, ready = [], threading.Event()

            def received(_proc, msg):
                events.append(msg)
                if msg["type"] == "control_response":
                    ready.set()

            def results(n):
                end = time.monotonic() + 5
                while time.monotonic() < end and sum(e["type"] == "result" for e in events) < n:
                    time.sleep(0.02)
                return [e for e in events if e["type"] == "result"]

            proc = AntigravityProc(received, lambda _code: None, folder, "antigravity/gemini-3", exe=executable)
            try:
                self.assertTrue(ready.wait(5))
                proc.send({"type": "user", "message": {"role": "user", "content": "Start it"}})
                self.assertEqual(len(results(1)), 1)
                proc.write({"method": "test/late", "params": {"say": False}})  # (the call's end alone)
                time.sleep(0.8)
                self.assertFalse(proc.turn)
                self.assertEqual(len(results(2)), 1, "a late call's end isn't a turn")
                proc.write({"method": "test/late", "params": {"say": True}})
                self.assertEqual(len(results(2)), 2, "agy's own turn ended once it was quiet")
                self.assertEqual(results(2)[1]["result"], "It finished.")
                self.assertFalse(proc.turn)
                streamed = [i for i, e in enumerate(events) if e["type"] == "stream_event"]
                self.assertLess(streamed[-1], events.index(results(2)[1]), "said within the turn")
                proc.OWN_TURN_QUIET_S = 30  # (an interrupt ends it, not the quiet)
                proc.write({"method": "test/late", "params": {"say": True}})
                end = time.monotonic() + 5
                while not proc.turn and time.monotonic() < end:
                    time.sleep(0.02)
                proc.request("int", {"subtype": "interrupt"})
                over = results(3)
                self.assertEqual(len(over), 3)
                self.assertEqual(over[2]["subtype"], "error_during_execution")
                self.assertFalse(proc.turn)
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


MCP_FAKE = '''#!/usr/bin/env python3
import json, os, sys
def send(obj):
    print(json.dumps({"jsonrpc": "2.0", **obj}), flush=True)
prompt_id = None
for line in sys.stdin:
    msg = json.loads(line)
    method, rid = msg.get("method"), msg.get("id")
    if method == "initialize":
        send({"id": rid, "result": {"protocolVersion": 1, "agentCapabilities":
              {"loadSession": True, "sessionCapabilities": {"resume": {}}}}})
    elif method in ("session/new", "session/resume"):
        with open(os.environ["FAKE_MCP_LOG"], "a") as f:
            f.write(json.dumps({"method": method, "mcpServers": msg["params"].get("mcpServers")}) + "\\n")
        send({"id": rid, "result": {"sessionId": "ag-mcp", "modes": {"currentModeId": "default", "availableModes":
              [{"id": "default"}]}, "configOptions": []}})
    elif method == "session/prompt":
        prompt_id = rid
        send({"id": 700, "method": "session/request_permission", "params":
              {"sessionId": "ag-mcp", "toolCall": {"toolCallId": "c-bot", "title": "mcp__mesh__bot_docs",
               "rawInput": {"action": "read", "path": "Home.md"}}, "options":
               [{"optionId": "yes", "kind": "allow_once", "name": "Allow"},
                {"optionId": "no", "kind": "reject_once", "name": "Deny"}]}})
    elif rid == 700:
        assert msg["result"]["outcome"]["optionId"] == "yes"
        send({"id": prompt_id, "result": {"stopReason": "end_turn"}})
'''


class AntigravityMcpTests(unittest.TestCase):
    def test_passes_mcp_servers_and_auto_allows_rules(self):
        with tempfile.TemporaryDirectory() as folder:
            exe = os.path.join(folder, "agy")
            log = os.path.join(folder, "mcp.log")
            with open(exe, "w") as f:
                f.write(MCP_FAKE)
            os.chmod(exe, 0o700)
            asked = []
            ready, done = threading.Event(), threading.Event()

            def received(_proc, msg):
                if msg["type"] == "control_request":
                    asked.append(msg)
                if msg["type"] == "control_response":
                    ready.set()
                if msg["type"] == "result":
                    done.set()

            servers = {"mesh": {"command": "/usr/bin/python3", "args": ["headless.py", "mesh-tools"],
                                "env": {"BAUDE_SESSION": "s1"}}}
            proc = AntigravityProc(received, lambda _c: None, folder, "antigravity/default", exe=exe,
                                   env={"FAKE_MCP_LOG": log}, servers=servers,
                                   allowed_tools=("mcp__mesh__bot_docs",))
            try:
                self.assertTrue(ready.wait(10))
                proc.send({"type": "user", "message": {"role": "user", "content": "read docs"}})
                self.assertTrue(done.wait(10))
            finally:
                proc.kill()
            self.assertEqual(asked, [], "auto-allowed MCP tool did not prompt")
            with open(log) as f:
                seen = json.loads(f.readline())
            self.assertEqual(seen["mcpServers"], [{
                "name": "mesh",
                "command": "/usr/bin/python3",
                "args": ["headless.py", "mesh-tools"],
                "env": [{"name": "BAUDE_SESSION", "value": "s1"}],
            }])


if __name__ == "__main__":
    unittest.main()
