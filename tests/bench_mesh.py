#!/usr/bin/env python3
"""The mesh at scale: N host processes of this checkout (or of --repo's), each its own process on a Unix socket of the
run's own, with fake sessions (the first, the hub, many more than the rest), every pair linked, and a head on every
host subscribed to every member through its own host's relay, as Baude is. Nothing real is read or written: temp HOME
and XDG folders, ssh false, no claude.

    python3 tests/bench_mesh.py [--hosts 8] [--sessions 200] [--hub-sessions 2000] [--events 5] [--repo DIR]

Phases, each with the CPU seconds the hub and all the host processes used, and what the heads were sent (full
listings, info alone, megabytes):
  link       every pair linked, till every host reaches all the others;
  subscribe  the heads subscribed, till they've heard nothing for 2 s;
  events     an app window opened and closed on another host, --events times (its record changes: every member hears);
  churn      a host restarted, till every host reaches it again.
Run it against another checkout (--repo) to compare: the same fake mesh, that code."""
import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import uuid

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def node(repo, state, sock, name, count, out):
    """One host process (--node): count fake sessions in its state folder, then served till it's killed; its CPU
    seconds written to out on SIGUSR1."""
    sys.path.insert(0, repo)
    os.makedirs(os.path.join(state, "sessions"), exist_ok=True)
    for i in range(len(os.listdir(os.path.join(state, "sessions"))), count):
        sid = str(uuid.uuid4())
        with open(os.path.join(state, "sessions", sid + ".json"), "w") as f:
            json.dump({"id": sid, "cwd": "/tmp", "prompt": f"chat {i} on {name}", "created": time.time() - i * 60,
                       "title": f"Chat {i}", "model": "claude-sonnet-4-5", "group": "bench"}, f)
    from baudelib.server import Server
    s = Server(state_dir=state, name=name, socket_path=sock, log=lambda _t: None, exit_s=0)
    threading.Thread(target=s.serve_forever, daemon=True).start()

    def said(*_):
        t = os.times()
        with open(out + ".tmp", "w") as f:
            json.dump({"cpu": t.user + t.system}, f)
        os.replace(out + ".tmp", out)
    signal.signal(signal.SIGUSR1, said)
    signal.signal(signal.SIGTERM, lambda *_: os._exit(0))
    print("up", s.me["id"], os.getpid(), flush=True)
    while True:
        time.sleep(3600)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--hosts", type=int, default=8)
    ap.add_argument("--sessions", type=int, default=200)
    ap.add_argument("--hub-sessions", type=int, default=2000)
    ap.add_argument("--events", type=int, default=5)
    ap.add_argument("--repo", default=ROOT)
    args = ap.parse_args()
    repo = os.path.realpath(args.repo)
    tmp = os.path.realpath(tempfile.mkdtemp(prefix="baude-mesh-bench-"))
    run = tempfile.mkdtemp(prefix="bmb-", dir="/tmp")  # (short: a socket's path has a limit)
    env = dict(os.environ)
    for var, sub in (("HOME", "home"), ("XDG_DATA_HOME", "xdg-data"), ("XDG_CONFIG_HOME", "xdg-config"),
                     ("XDG_CACHE_HOME", "xdg-cache"), ("XDG_STATE_HOME", "xdg-state"), ("CLAUDE_CONFIG_DIR", "claude"),
                     ("BAUDE_LAUNCHERS", "Applications"), ("BAUDE_BINS", "bin")):
        env[var] = os.path.join(tmp, sub)
        os.makedirs(env[var], exist_ok=True)
    env.update(BAUDE_SSH="false", BAUDE_MENU_BAR="0", BAUDE_UPDATE="0", BAUDE_GH="", BAUDE_RUNTIME_DIR=run,
               BAUDE_CLAUDE="/usr/bin/false", KUBECONFIG=os.path.join(tmp, "no-kubeconfig"),
               DOCKER_HOST="unix://" + os.path.join(tmp, "no-docker.sock"))
    env["PATH"] = os.pathsep.join(p for p in env.get("PATH", "").split(os.pathsep)
                                  if not os.path.exists(os.path.join(p, "claude")))
    os.environ.update(env)
    sys.path.insert(0, repo)
    from baudelib import wire

    procs, ids, socks, pids = {}, {}, {}, {}
    heard, heard_lock, heads = {"sessions": 0, "info": 0, "bytes": 0}, threading.Lock(), []

    def start(i):
        sock = os.path.join(run, f"h{i}.sock")
        p = subprocess.Popen([sys.executable, os.path.abspath(__file__), "--node", repo, os.path.join(tmp, f"s{i}"),
                              sock, f"host{i}", str(args.hub_sessions if i == 0 else args.sessions),
                              os.path.join(tmp, f"cpu{i}.json")], env=env, stdout=subprocess.PIPE, text=True)
        _up, ids[i], pid = p.stdout.readline().split()
        procs[i], socks[i], pids[i] = p, sock, int(pid)

    def cpu(i):
        path = os.path.join(tmp, f"cpu{i}.json")
        if os.path.exists(path):
            os.unlink(path)
        os.kill(pids[i], signal.SIGUSR1)
        for _ in range(250):
            time.sleep(0.02)
            try:
                with open(path) as f:
                    return json.load(f)["cpu"]
            except (OSError, ValueError):
                continue
        return float("nan")

    def reached(i):
        ch, info = wire.reach({"via": "unix", "path": socks[i]}, timeout=10)
        ch.close()
        return {m["id"] for m in (info.get("mesh") or {}).get("members") or []}

    def converged():
        return all(set(ids.values()) - {ids[i]} <= reached(i) for i in procs)

    def wait(cond, limit=120):
        t0 = time.monotonic()
        while not cond():
            if time.monotonic() - t0 > limit:
                return float("nan")
            time.sleep(0.05)
        return time.monotonic() - t0

    def head(i, j, client="tool"):
        wire.HEAD_CLIENT = client  # ("record": an app, listed in its host's record, so every member hears)
        ch, _ = wire.reach({"via": "mesh", "host": ids[j], "path": socks[i]} if i != j else
                           {"via": "unix", "path": socks[i]}, timeout=20)
        wire.HEAD_CLIENT = "tool"
        ch.send({"op": "subscribe", "req": 1, "archived": True})
        got = threading.Event()

        def read():
            for msg in ch:
                if msg.get("op") == "sessions":
                    with heard_lock:
                        heard["sessions" if "sessions" in msg else "info"] += 1
                        heard["bytes"] += len(json.dumps(msg))
                    got.set()
        threading.Thread(target=read, daemon=True).start()
        return ch, got

    def settle(quiet=2.0, limit=120):
        t0, last, seen = time.monotonic(), time.monotonic(), dict(heard)
        while time.monotonic() - last < quiet and time.monotonic() - t0 < limit:
            time.sleep(0.1)
            if heard != seen:
                seen, last = dict(heard), time.monotonic()

    def phase(name, before, h0, said=""):
        after = {i: cpu(i) for i in procs}
        used = {i: after[i] - before.get(i, after[i]) for i in after}
        print(f"{name:10} hub {used[0]:6.2f} s  all {sum(used.values()):6.2f} s  "
              f"heads sent {heard['sessions'] - h0['sessions']:5} listings {heard['info'] - h0['info']:5} info alone "
              f"{(heard['bytes'] - h0['bytes']) / 1e6:7.1f} MB  {said}", flush=True)
        return after, dict(heard)

    try:
        threads = [threading.Thread(target=start, args=(i,)) for i in range(args.hosts)]
        [t.start() for t in threads]
        [t.join() for t in threads]
        print(f"{args.hosts} hosts, the hub with {args.hub_sessions} sessions, the rest {args.sessions}; "
              f"{os.path.basename(repo)}", flush=True)
        base, h0 = {i: cpu(i) for i in procs}, dict(heard)
        for i in procs:
            for j in procs:
                if i < j:
                    ch, _ = wire.reach({"via": "unix", "path": socks[i]}, timeout=10)
                    ch.send({"op": "link", "req": 1, "where": {"via": "unix", "path": socks[j]}})
                    ch.reply()
                    ch.close()
        took = wait(converged)
        time.sleep(2)
        base, h0 = phase("link", base, h0, f"all reach all in {took:.2f} s")
        for i in procs:
            for j in procs:
                heads.append(head(i, j)[0])
        settle()
        base, h0 = phase("subscribe", base, h0, f"{len(heads)} heads")
        for k in range(args.events):
            at = 1 + k % (args.hosts - 1)
            ch, got = head(at, at, client="record")
            got.wait(10)
            time.sleep(0.5)
            ch.close()
            time.sleep(0.5)
        settle()
        base, h0 = phase("events", base, h0)
        leaf = args.hosts - 1
        os.kill(pids[leaf], signal.SIGTERM)
        procs[leaf].wait()
        wait(lambda: all(ids[leaf] not in reached(i) for i in procs if i != leaf), 60)
        t0 = time.monotonic()
        start(leaf)
        base[leaf] = cpu(leaf)
        wait(converged)
        took = time.monotonic() - t0
        settle()
        phase("churn", base, h0, f"all reach it again in {took:.2f} s")
    finally:
        for ch in heads:
            ch.close()
        for p in procs.values():
            p.kill()
            p.wait()
        shutil.rmtree(tmp, ignore_errors=True)
        shutil.rmtree(run, ignore_errors=True)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--node"]:
        node(*sys.argv[2:6], int(sys.argv[6]), sys.argv[7])
    else:
        main()
