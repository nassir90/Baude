"""An MCP server on stdin and stdout, as Claude Code runs one: a JSON-RPC message a line in, its answers a line out, till
stdin ends. A server gives its name and title, its tools (tools/list) and how one's called (tools/call); initialize is
answered here, and any other request with -32601. Standard library only: run as a script, it's the relay a session's
tools of an app's come through (relay)."""
import json
import socket
import sys
import threading

PROTOCOL = "2025-06-18"  # (the version said when the client's initialize names none)


def failed(e):
    """A call that raised, as its result: said to the model, which may try again."""
    return {"content": [{"type": "text", "text": f"{type(e).__name__}: {e}"}], "isError": True}


def image(data, mime):
    """A picture (data: its base64) as MCP content (and ACP's, which is MCP's)."""
    return {"type": "image", "data": data, "mimeType": mime}


def serve(name, title, tools, call, rfile=None, wfile=None, threads=False, started=None):
    """tools(): the tools it lists; call(tool, args, cancel): a call's result (None: nothing said), cancel the event a
    notifications/cancelled for it sets (a call cancelled isn't answered). threads: each call on a thread of its own
    (one can take a while: another meanwhile is answered). started(params): initialize's params, as it's asked."""
    rfile, wfile, lock = rfile or sys.stdin, wfile or sys.stdout, threading.Lock()
    cancels = {}  # (the calls going, by their request id's JSON: any id a key)

    def send(msg):
        with lock:
            wfile.write(json.dumps({"jsonrpc": "2.0", **msg}) + "\n")
            wfile.flush()

    def run(mid, tool, args, cancel):
        try:
            result = call(tool, args, cancel)
        except Exception as e:  # noqa: BLE001
            result = failed(e)
        finally:
            cancels.pop(json.dumps(mid, sort_keys=True), None)
        if result is not None and not cancel.is_set():
            send({"id": mid, "result": result})
    for line in rfile:
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        if not isinstance(msg, dict):
            continue
        method, mid = msg.get("method"), msg.get("id")
        params = msg.get("params") if isinstance(msg.get("params"), dict) else {}
        if method == "notifications/cancelled":
            if (c := cancels.get(json.dumps(params.get("requestId"), sort_keys=True))) is not None:
                c.set()
            continue
        if mid is None:
            continue  # (notifications)
        try:
            if method == "initialize":
                if started is not None:
                    started(params)
                send({"id": mid, "result": {"protocolVersion": params.get("protocolVersion") or PROTOCOL,
                                            "capabilities": {"tools": {}},
                                            "serverInfo": {"name": name, "title": title, "version": "1"}}})
            elif method == "tools/list":
                send({"id": mid, "result": {"tools": tools()}})
            elif method == "tools/call":
                args = params.get("arguments") if isinstance(params.get("arguments"), dict) else {}
                cancel = cancels[json.dumps(mid, sort_keys=True)] = threading.Event()
                if threads:
                    threading.Thread(target=run, args=(mid, params.get("name"), args, cancel), daemon=True).start()
                else:
                    run(mid, params.get("name"), args, cancel)
            else:
                send({"id": mid, "error": {"code": -32601, "message": "unknown method"}})
        except Exception as e:  # noqa: BLE001 (a request that couldn't be answered: said, and the next one read)
            send({"id": mid, "error": {"code": -32000, "message": f"{type(e).__name__}: {e}"}})


def relay(name, title, said, sock, token=None):
    """(python -I mcpserver.py name title said socket [token]) An app's tools for a session of its, through its Unix
    socket: a call a line ({tool, args, agent: token}), its answer a line ({"text"} or {"error"}, or anything); "_tools"
    the tools it lists. said: what a call's answer is to the model, "text" (its text or error) or "json" (all of it)."""
    def ask(tool, args):
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.connect(sock)
        s.sendall((json.dumps({"tool": tool, "args": args, **({"agent": token} if token else {})}) + "\n").encode())
        data = b""
        while not data.endswith(b"\n"):
            chunk = s.recv(1 << 16)
            if not chunk:
                break
            data += chunk
        s.close()
        return json.loads(data or b"{}")

    def call(tool, args, _cancel):
        res = ask(tool, args)
        text = res.get("error") or res.get("text") or json.dumps(res) if said == "text" else \
            json.dumps(res, ensure_ascii=False)
        return {"content": [{"type": "text", "text": text}], "isError": bool(res.get("error"))}
    serve(name, title, lambda: ask("_tools", {}).get("tools", []), call)


if __name__ == "__main__":
    relay(*sys.argv[1:])
