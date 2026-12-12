# The app's half of app_tools, against a test daemon: starts a Haiku chat with one app tool ("demo", a tool
# "add_numbers"), answers the MCP lines relayed to it, and prints what the chat replied.
import json, socket, sys, time, uuid
VERSION = int(sys.argv[2]) if len(sys.argv) > 2 else 0
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); f = s.makefile("rwb", buffering=0)
def send(m): f.write((json.dumps(m) + "\n").encode())
send({"op": "hello", "req": 1, "client": "baude", "version": VERSION, "here": True})
send({"op": "start", "req": 2, "cwd": "/tmp/apptest", "model": "haiku", "app_tools": ["demo"], "attach": True,
      "prompt": "Use the add_numbers tool from the demo server to add 19 and 23, then say only the result."})
tools = [{"name": "add_numbers", "description": "Adds two numbers", "inputSchema": {"type": "object",
          "properties": {"a": {"type": "number"}, "b": {"type": "number"}}, "required": ["a", "b"]}}]
deadline = time.time() + 150
called = False
while time.time() < deadline:
    line = f.readline()
    if not line: print("closed"); break
    m = json.loads(line); op = m.get("op")
    if op in ("hello_reply", "started", "error") or op == "mcp_open" or op == "mcp_close": print("<-", json.dumps(m)[:300])
    if op == "mcp":
        rpc = json.loads(m["line"]); meth = rpc.get("method")
        print("<- mcp", meth)
        if "id" not in rpc: continue
        if meth == "initialize":
            res = {"protocolVersion": rpc["params"].get("protocolVersion", "2024-11-05"), "capabilities": {"tools": {}},
                   "serverInfo": {"name": "demo", "version": "1"}}
        elif meth == "tools/list": res = {"tools": tools}
        elif meth == "tools/call":
            a = rpc["params"]["arguments"]; called = True
            res = {"content": [{"type": "text", "text": str(a["a"] + a["b"])}]}
        else: res = {}
        send({"op": "mcp", "conn": m["conn"], "line": json.dumps({"jsonrpc": "2.0", "id": rpc["id"], "result": res})})
    if op == "claude":
        inner = m.get("msg") or {}
        if inner.get("type") == "assistant":
            for b in inner.get("message", {}).get("content", []):
                if b.get("type") == "text": print("reply:", b["text"][:200])
        if inner.get("type") == "result":
            print("result; tool called:", called); break
