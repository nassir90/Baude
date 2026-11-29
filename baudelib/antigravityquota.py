"""Read quota from an Antigravity language server's local Connect RPC (running or disposable)."""
import http.client
import json
import os
import re
import shlex
import signal
import ssl
import subprocess
import tempfile
import time


SERVICE = "/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary"
BUCKETS = {"gemini-5h": "gemini_5_hour", "gemini-weekly": "gemini_7_day",
           "3p-5h": "claude_gpt_5_hour", "3p-weekly": "claude_gpt_7_day"}
_PORT_RE = re.compile(r"(?:127\.0\.0\.1|\[::1\]|\*|localhost):(\d+)\s*\(LISTEN\)")
_SS_PORT_RE = re.compile(r"(?:127\.0\.0\.1|\[::1\]|\*):(\d+)\b")


def _extract_gemini_dir(command):
    """Extract the canonical ``--gemini-dir`` / ``--gemini_dir`` path from a launcher command line, or None."""
    if not command or ("--gemini-dir" not in command and "--gemini_dir" not in command):
        return None
    try:
        tokens = shlex.split(command)
    except ValueError:
        tokens = None
    found = None
    if tokens is not None:
        for i, tok in enumerate(tokens):
            if tok in ("--gemini-dir", "--gemini_dir") and i + 1 < len(tokens):
                found = tokens[i + 1]
            elif tok.startswith(("--gemini-dir=", "--gemini_dir=")):
                found = tok.split("=", 1)[1]
    if found is None:
        match = re.search(r'--gemini[-_]dir(?:=|\s+)("[^"]+"|\S+)', command)
        if match:
            found = match.group(1).strip('"')
    return os.path.realpath(os.path.expanduser(found)) if found else None


def _pid_ports(pid):
    """Local TCP listening ports owned by process ``pid``."""
    ports = set()
    try:
        listening = subprocess.check_output(["lsof", "-nP", "-a", "-p", str(pid), "-iTCP", "-sTCP:LISTEN"],
                                            text=True, timeout=3, stderr=subprocess.DEVNULL)
        ports.update(int(port) for port in _PORT_RE.findall(listening))
        return ports
    except FileNotFoundError:
        pass
    except (OSError, subprocess.SubprocessError):
        return ports
    try:
        listening = subprocess.check_output(["ss", "-ltnp"], text=True, timeout=3, stderr=subprocess.DEVNULL)
        marker = f"pid={pid},"
        for line in listening.splitlines():
            if marker in line:
                ports.update(int(port) for port in _SS_PORT_RE.findall(line))
    except (OSError, subprocess.SubprocessError):
        pass
    return ports


def _servers(profile=""):
    """Yield local RPC ports and CSRF tokens only from Antigravity's language-server processes for ``profile``."""
    try:
        processes = subprocess.check_output(["ps", "-axww", "-o", "pid=,ppid=,command="], text=True, timeout=3)
    except (OSError, subprocess.SubprocessError):
        return
    rows = {}
    for line in processes.splitlines():
        match = re.match(r"\s*(\d+)\s+(\d+)\s+(.*)", line)
        if match:
            pid, parent, command = match.groups()
            rows[pid] = parent, command
    home = profile or os.environ.get("BAUDE_ANTIGRAVITY_HOME") or ""
    target = os.path.realpath(os.path.expanduser(home)) if home else None
    for pid, (parent, command) in rows.items():
        hub = bool(re.search(r"(?:^|/)agy(?:\s|$)", command) and
                   ("--hub" in command or re.search(r"\sacp(?:\s|$)", command)))
        if hub and "--hub" not in command and any(ppid == pid and "language_server" in child.lower()
                                                  for ppid, child in rows.values()):
            continue
        if not hub and ("language_server" not in command.lower() or
                        not re.search(r"antigravity|\bagy\b", command, re.I)):
            continue
        ancestors, seen = [], {pid}
        while parent in rows and parent not in seen:
            seen.add(parent)
            parent, ancestor_command = rows[parent]
            ancestors.append(ancestor_command)
        launcher = command if hub else next((item for item in ancestors
                                              if re.search(r"(?:^|/)agy(?:\s|$)", item)), None)
        if launcher is None:
            continue  # an IDE language server may be signed in to a different Google account
        chosen = _extract_gemini_dir(launcher)
        if target and chosen != target:
            continue
        if not target and chosen:
            continue
        csrf = re.search(r"(?:^|\s)--csrf_token(?:=|\s+)([^\s]+)", command)
        if not csrf and not hub:
            continue
        ports = set()
        explicit = re.search(r"(?:--extension_server_port|--hub-port)(?:=|\s+)(\d+)", command)
        if explicit:
            ports.add(int(explicit.group(1)))
        ports.update(_pid_ports(pid))
        for port in sorted(ports):
            yield port, csrf.group(1) if csrf else None


def _summary(port, csrf, secure, force_refresh=True, timeout=8):
    conn = (http.client.HTTPSConnection("127.0.0.1", port, timeout=timeout,
                                        context=ssl._create_unverified_context()) if secure else
            http.client.HTTPConnection("127.0.0.1", port, timeout=timeout))
    try:
        headers = {"Content-Type": "application/json", "Connect-Protocol-Version": "1"}
        if csrf:
            headers["x-codeium-csrf-token"] = csrf
        payload = '{"forceRefresh":true}' if force_refresh else '{"forceRefresh":false}'
        conn.request("POST", SERVICE, payload, headers)
        response = conn.getresponse()
        if response.status != 200:
            return None
        body = json.load(response)
        for key in ("response", "summary"):
            if isinstance(body, dict) and isinstance(body.get(key), dict):
                body = body[key]
        return body if isinstance(body, dict) and isinstance(body.get("groups"), list) else None
    finally:
        conn.close()


def _parse_buckets(body):
    from baudelib.accounts import _reset_time

    if not isinstance(body, dict) or not isinstance(body.get("groups"), list):
        return None
    found = {}
    for group in body["groups"]:
        if not isinstance(group, dict):
            continue
        for bucket in group.get("buckets") or []:
            if not isinstance(bucket, dict):
                continue
            key, fraction = BUCKETS.get(bucket.get("bucketId")), bucket.get("remainingFraction")
            remaining = bucket.get("remaining")
            if fraction is None and isinstance(remaining, dict):
                fraction = remaining.get("remainingFraction")
                if fraction is None and remaining.get("case") == "remainingFraction":
                    fraction = remaining.get("value")
            if fraction is None and "remainingFraction" not in bucket and bucket.get("resetTime"):
                fraction = 0  # proto3 JSON omits a numeric zero, including an exhausted bucket
            if key and isinstance(fraction, (int, float)) and not isinstance(fraction, bool) and \
                    0 <= fraction <= 1 and not bucket.get("disabled"):
                found[key] = (key, round((1 - fraction) * 100, 1), _reset_time(bucket.get("resetTime")))
    return [found[key] for key in BUCKETS.values() if key in found] if found else None


def _query_servers(servers):
    for port, csrf in servers:
        for secure in (True, False):
            try:
                body = _summary(port, csrf, secure)
            except ssl.SSLError:
                continue
            except (OSError, ValueError, http.client.HTTPException):
                body = None
            parsed = _parse_buckets(body)
            if parsed:
                return parsed
            try:
                body = _summary(port, csrf, secure, False, 3)
            except (OSError, ValueError, http.client.HTTPException, ssl.SSLError, TypeError):
                continue
            parsed = _parse_buckets(body)
            if parsed:
                return parsed
    return None


def _read_rpc_reply(proc, target_id, deadline):
    """Read lines from ``proc.stdout`` until JSON-RPC response ``target_id`` arrives or ``deadline`` expires."""
    import select

    fd = proc.stdout.fileno()
    buf = b""
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return None
        ready, _, _ = select.select([fd], [], [], min(remaining, 0.5))
        if not ready:
            if proc.poll() is not None:
                return None
            continue
        chunk = os.read(fd, 65536)
        if not chunk:
            return None
        buf += chunk
        while b"\n" in buf:
            raw, buf = buf.split(b"\n", 1)
            try:
                msg = json.loads(raw.decode("utf-8", "replace"))
            except ValueError:
                continue
            if isinstance(msg, dict) and msg.get("id") == target_id:
                return msg


def _read_disposable(profile="", timeout=15):
    """Spawn a short-lived isolated ``agy acp`` process to read quota when no server for ``profile`` is running."""
    from baudelib import antigravity
    from baudelib.models import antigravity_exe

    exe = antigravity_exe()
    if not exe:
        return None
    home = profile or os.environ.get("BAUDE_ANTIGRAVITY_HOME") or None
    args, child_env = antigravity.launch_spec(exe, home=home)
    deadline = time.monotonic() + timeout
    with tempfile.TemporaryDirectory(prefix="baude-ag-quota-") as cwd:
        try:
            proc = subprocess.Popen(args, cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                    stderr=subprocess.DEVNULL, start_new_session=True, env=child_env)
        except OSError:
            return None
        try:
            def send(obj):
                proc.stdin.write((json.dumps({"jsonrpc": "2.0", **obj}) + "\n").encode("utf-8"))
                proc.stdin.flush()

            send({"id": 1, "method": "initialize", "params": {"protocolVersion": 1, "clientCapabilities": {}}})
            if _read_rpc_reply(proc, 1, deadline) is None:
                return None
            send({"id": 2, "method": "session/new", "params": {"cwd": cwd, "mcpServers": []}})
            reply = _read_rpc_reply(proc, 2, deadline)
            if not isinstance(reply, dict) or "error" in reply:
                return None
            # Poll briefly until agy binds its local Connect RPC port.
            while time.monotonic() < deadline:
                ports = sorted(_pid_ports(proc.pid))
                if ports:
                    found = _query_servers([(port, None) for port in ports])
                    if found:
                        return found
                time.sleep(0.25)
            return None
        except (OSError, ValueError):
            return None
        finally:
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                except OSError:
                    proc.terminate()
                try:
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    try:
                        os.killpg(proc.pid, signal.SIGKILL)
                    except OSError:
                        proc.kill()
                    try:
                        proc.wait(timeout=1)
                    except subprocess.TimeoutExpired:
                        pass


def read(profile="", allow_spawn=True):
    """Return [(bucket key, percent used, reset time)] from a running or disposable local Antigravity server."""
    found = _query_servers(_servers(profile))
    if found or not allow_spawn:
        return found
    return _read_disposable(profile)
