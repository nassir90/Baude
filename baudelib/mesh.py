"""The mesh: host processes (baude_headless.py) linked to each other, so the hosts the owner has connected are one
network that shares its chats and its models.

A link is made by one host process, when a head asks it to (Add Host… in Baude, `baude_headless.py link DEST`), the
way a head reaches a host (wire.reach: over ssh, mostly). It's kept in links.json in its state folder, and made again
whenever it drops. Once it's made it's used both ways: the host linked to reaches the one that made it over the same
connection, with no way in of its own (no ssh key for it). A host that's linked, whichever end made the link, is a
member, and the mesh is every member reached through links: A linked to B, and C to B, and A, B and C each reach the
other two, C's messages to A passed on by B. A member does on another what a head on that machine does: lists its
chats, starts and steers them, reads their transcripts, and runs its models.

Each member has a key of its own (Ed25519: baudelib/ed25519.py, kept in mesh-key in its state folder), said in its
hello (key) on a link and in its record. A member's key is pinned here as it's first heard of (pins: mesh-pins.json),
by join or joined, whose dialing end ssh vouches for, or else by its record; a link from one saying another key than
its pin is refused (unlink forgets the pin). Every tunnel's open is signed by the member that opens it (signed: to,
from, when, a nonce, sender; sig), so where it's opened to, it's from the member it says, and the hosts it passes
through can carry it but not make one up: one with no from, or signed by another key than from's pin, or made more
than SIGNED_S away from now, or seen before, is closed. One unsigned from a member with no key pinned (older code) is
served as from a member no rule chooses (verified False: baudelib.access).

What goes over a link, after hello and join {host} -> joined {host} (wire.py's lines, each with an "op"):
    mesh {records}          members' records, {id, seq, info, links}: who it is (info: id, name, group, host, version,
                            providers; commit, made, heads: the code it runs, and the apps connected to it by theirs)
                            and the members it's linked to. A host sends its own when it changes (seq
                            higher than any it sent before) and passes each one newer than it had on to its other links;
                            all it has as a link's made. Members are reached through links both ends list (a direct
                            link of its own counts at once), so one that's gone, its links dropped, is gone for all.
    open {t, to, ttl, from, signed, sig}
                            a tunnel to member to, t this end's number for it: passed on to the next host on the way
                            (ttl hosts at most), and at to a connection to its host process, served as if a head had
                            connected to its socket. opened {r} once it's there; close {t | r, error?} from either end
    data {t | r, msg}       a wire message in a tunnel: t, one this end opened; r, one the other end did
    ping

A member learned of through another (reached, but not linked to here) is linked to straight (Found): with what this
machine has already, ssh to the names that member's record gives for its machine (its Bonjour name, its host, its name,
its name.local), this user's own keys and ssh config, its key already in known_hosts, and the member it's said to be
there or nothing. Then the two stay linked when the member between them goes. It's a join, as any link's, said to be
straight (refused by a member that's unlinked this one). Of two members that learn of each other, the one with the
lower id waits
DIAL_WAIT_S first, so the other's link, if it makes one, is mostly the one there is (a slow ssh can still give two,
which the mesh takes as it takes any two links between a pair). It's tried again after FOUND_RETRY_S (each a fifth
either way, at random: backoff.Backoff, kept by member, so a Found made again goes on from where the last left off),
from the start of them when this machine's network changes or it wakes from sleep if it last failed for the network
(not for a refused login, a host key, or what the host process there said), while the member's known. A name that
didn't resolve (a guess, mostly: name.local) isn't tried again till the network changes or the member's record names
its machine otherwise. One that's been linked to straight, by either end, is kept in links.json (found), the name that went
first, and linked to again after a restart, till it's been out of reach for KEEP_FOUND_S. One unlinked here (kept
too, till it's linked to by hand again) isn't linked to this way, nor one that's refused a link from here this run.

A head reaches a member through its own machine's host process: relay {to} on its socket (wire.reach's {"via": "mesh",
"host": id}) -> relayed {to}, and from then on that connection is the tunnel, hello first as ever.

Models: each member's providers (local_providers: Ollama, an OpenAI-compatible server, Apple's on-device model, pi's
MLX models) are in its record. One that serves HTTP (it has a base_url) is run from any member through that member's
own host process's Proxy, on 127.0.0.1 with a key, which carries each request to the member that has the provider
(infer {provider, method, path, headers, body} -> infer_head {status, headers}, infer_data {data}..., infer_end) and
the answer back as it comes: MLX's too, its one server (mlxserver) started there for it if it isn't running. A
program's (apple-claude) runs where it is: a chat started on that member.

A model's files come the same way (files {method, path, headers} -> infer_head, infer_data..., infer_end: what
modelfiles.serve has of them there, read-only): through the Proxy at {url}/files/<member>/... with its key (where a
model's files are, an MLX model's files), and at /v2/<namespace(member)>/... with none, as a registry this machine's
Ollama pulls a member's Ollama model from (ollama pull --insecure 127.0.0.1:<port>/<namespace>/<model>:<tag>), the
namespace the key's own mark for the member: what knows the key knows it, nothing else does.
"""
import base64
import hashlib
import http.server
import itertools
import json
import math
import os
import queue
import re
import secrets
import socket
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

from baudelib import atomicfile, backoff, ed25519, mlxserver, models, selfupdate, wire, wording

RETRY_S = (2, 10, 30, 120, 300)  # a link that's dropped, or couldn't be made, is tried again after these
OFF_S = (30, 60, 120, 300)  # (one the other end's deactivated this host on: tried again after these)
REFUSED = ("unlinked on", "deactivated on")  # (a member that's unlinked or deactivated this one: its join's error)
DIAL_WAIT_S = 5  # (a member learned of through another, by the lower id of the two: Found waits this long first)
FOUND_RETRY_S = (2, 10, 30, 120, 300, 600)  # (a link straight to one, not made or dropped: tried again after these)
KEEP_FOUND_S = 7 * 86400  # (one linked to straight: remembered, and tried, till it's been out of reach this long)
NET_S = 5  # (this machine's network, and whether it's slept, looked at this often)
OPEN_S = wire.OPEN_S  # a tunnel's far end has this long to say it's there
TTL = wire.CONSTANTS["TTL"]  # hosts a tunnel's passed through at most
PROVIDERS_S = 60  # this machine's providers looked at again this often, while it's linked
FORGET_S = 3600  # a record of a member no longer reached is let go after this long
INFER_S = wire.CONSTANTS["INFER_S"]  # a provider has this long to answer
CHUNK = 64 << 10
BACKLOG = wire.CONSTANTS["BACKLOG"]  # (messages a model's files may have waiting to go out, on a link or a
# connection, before more are read: what's read goes no faster than the link takes it, and a ping waits behind no more
# than this)
SIGNED_S = wire.CONSTANTS["SIGNED_S"]  # (a tunnel's open: signed this near now, either way, or it's closed)
LINKS = "links.json"
KEY, PINS = "mesh-key", "mesh-pins.json"  # (this member's own key, the secret half; the others' keys as first heard)
ENDPOINTS = "mesh-endpoints.json"  # (in the runtime folder, the user's own: endpoints(), for what runs here)
FETCH_S = 300  # (a commit git here hasn't, to count how far behind something is: origin fetched at most this often)
_COMMIT = re.compile(r"[0-9a-f]{7,64}")
_PROVIDER = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.:-]{0,63}(/[A-Za-z0-9][A-Za-z0-9_.:-]{0,63})?")


def is_provider_id(value):
    """Is it a provider's id: a word, or two with a slash between (openai/<endpoint>)?"""
    return isinstance(value, str) and bool(_PROVIDER.fullmatch(value)) and ".." not in value


def endpoint_id(member, provider):
    """The id another member's provider has here as an OpenAI-compatible endpoint (endpoints()): the same every run,
    mesh-<the member's id's first 8>-<the provider's>, 31 characters at most, of a-z, 0-9, _ and -."""
    slug = re.sub(r"[^a-z0-9_-]", "-", provider.lower())
    if len(slug) > 17:
        slug = slug[:10] + "-" + hashlib.sha1(provider.encode()).hexdigest()[:6]
    return f"mesh-{re.sub(r'[^a-z0-9]', '', member.lower())[:8]}-{slug}"


def _kept(path=None):
    """What this machine's host process keeps of other members' providers (changed), if it's running: {} if not."""
    try:
        with open(path or os.path.join(wire.runtime_dir(), ENDPOINTS), encoding="utf-8") as f:
            kept = json.load(f)
        os.kill(int(kept["pid"]), 0)
    except (OSError, ValueError, KeyError, TypeError):
        return {}
    return kept if isinstance(kept, dict) else {}


def proxy(path=None):
    """This machine's host process's Proxy, {url, key}, for anything running here: None if it has none."""
    p = _kept(path).get("proxy")
    return p if isinstance(p, dict) and isinstance(p.get("url"), str) and isinstance(p.get("key"), str) else None


def me(path=None):
    """This machine's own {id, name} in the mesh, as its host process says (None if it isn't running)."""
    m = _kept(path).get("me")
    return m if isinstance(m, dict) else None


def this_name(path=None):
    """This machine's name as the mesh's members know it (its host process's), else its hostname's first part."""
    return (me(path) or {}).get("name") or socket.gethostname().split(".")[0]


def namespace(key, member):
    """The namespace a member's Ollama models have at the Proxy's /v2/ (its registry for this machine's Ollama): the
    Proxy's key's mark for the member, so what doesn't know the key can't name one."""
    return "m" + hashlib.sha256(f"{key}/{member}".encode()).hexdigest()[:24]


def agents(path=None):
    """Other members' providers that serve no API (Apple's), whose models run there as agents (agentproxy):
    [{provider, provider_name, host (the member's id), host_name, models: [{value, displayName, window, tools, input,
    thinking}]}], from the file this machine's host process keeps (endpoints'). [] if it isn't running."""
    return [a for a in _kept(path).get("agents") or [] if isinstance(a, dict) and wire.is_id(a.get("host"))]


def endpoints(path=None):
    """Other members' providers that serve HTTP, as OpenAI-compatible endpoints on this machine (its host process's
    Proxy), for anything running here (no GTK, no connection): [{id (endpoint_id), name, provider, provider_name, host
    (the member's id), host_name, url, key, models: [{id, displayName, window, digest, tools, input, thinking}]}], from
    the file this machine's host process keeps in its runtime folder. [] if it isn't running."""
    try:
        with open(path or os.path.join(wire.runtime_dir(), ENDPOINTS), encoding="utf-8") as f:
            kept = json.load(f)
        os.kill(int(kept["pid"]), 0)
    except (OSError, ValueError, KeyError, TypeError):
        return []
    return [e for e in kept.get("endpoints") or [] if isinstance(e, dict)]


def local_providers():
    """This machine's model providers, each {id, kind, name, base_url (an OpenAI-compatible server's base, /v1 and
    all; None for a program's), models: [{value, displayName, id (its name in the server's API), tools, window,
    input, thinking}]}: providers.local_providers' once that's here, else the programs models.runnable_models has."""
    try:
        from baudelib import providers
        found = providers.local_providers()
    except Exception:  # (none here yet, or it failed: what this machine runs as programs)
        found = None
    if not isinstance(found, list):
        found = []
        if models.apple_exe():
            found.append({"id": "apple", "kind": "apple", "name": "Apple on-device", "base_url": None,
                          "models": [models.APPLE_MODEL]})
        if pi := models.local_models():
            found.append({"id": "mlx", "kind": "mlx", "name": "MLX", "base_url": mlxserver.base_url(), "models": pi})
    return [p for p in found if isinstance(p, dict) and is_provider_id(p.get("id"))]


def provider_key(p):
    """(on the host that has it) What a provider's server is asked with: its endpoint's key, if it has one."""
    try:
        from baudelib import providers
        return providers.endpoint_key(p["id"]) or None
    except Exception:  # (none here, or no key for it)
        return None


def _model(m):
    """A model as the mesh is told of it: value, displayName, and what's said of it that's plain (id, tools,
    window, input, thinking)."""
    out = {"value": m["value"][:200], "displayName": str(m.get("displayName") or m["value"])[:200]}
    if isinstance(m.get("id"), str):
        out["id"] = m["id"][:200]
    for k in ("tools", "thinking"):
        if isinstance(m.get(k), bool):
            out[k] = m[k]
    if isinstance(m.get("window"), int) and not isinstance(m.get("window"), bool):
        out["window"] = m["window"]
    if isinstance(m.get("version"), str):
        out["version"] = m["version"][:32]
    if isinstance(m.get("digest"), str):
        out["digest"] = m["digest"][:80]
    if isinstance(m.get("input"), list):
        out["input"] = [x[:32] for x in m["input"][:8] if isinstance(x, str)]
    return out


def published(p, http=None):
    """A provider as the mesh is told of it: what it is and its models (http: it's run through Proxy; as it's said, for
    one another member's told of), no address or key of this machine's."""
    return {"id": p["id"], "kind": str(p.get("kind") or "openai")[:32], "name": str(p.get("name") or p["id"])[:64],
            "http": bool(p.get("base_url")) if http is None else http,
            "models": [_model(m) for m in (p.get("models") or [])[:200]
                       if isinstance(m, dict) and isinstance(m.get("value"), str)]}


def is_key(value):
    """Is it a member's key as hello says it: 32 bytes, in base64?"""
    try:
        return isinstance(value, str) and len(base64.b64decode(value, validate=True)) == 32
    except ValueError:
        return False


def _hello_of(host):
    """A host's hello on a link, if it's one: {id, name, group, host, version, bonjour (its name on the local
    network, if it said one), dial (False: it can't be linked to, only from: a phone, with no sshd), key (its own, if
    it said one)}, cut to size."""
    if not isinstance(host, dict) or not wire.is_id(host.get("id")):
        return None
    out = {"id": host["id"], "name": str(host.get("name") or "")[:64] or host["id"][:8],
           "group": str(host.get("group") or "")[:64], "host": str(host.get("host") or "")[:255],
           "version": host.get("version") if isinstance(host.get("version"), int) else 0}
    if isinstance(host.get("bonjour"), str):
        out["bonjour"] = host["bonjour"][:255]
    if host.get("dial") is False:
        out["dial"] = False
    if is_key(host.get("key")):
        out["key"] = host["key"]
    return out


def versions_of(info):
    """The code a member's record says it runs, cut to size: {commit, made (when that commit was made, in seconds),
    heads: [{client, commit, made}]: the apps connected to it}, None for what it doesn't say (one on older code)."""
    def commit(v):
        return v if isinstance(v, str) and _COMMIT.fullmatch(v) else None

    def made(v):
        return v if isinstance(v, int) and not isinstance(v, bool) and v > 0 else None
    heads = [{"client": h["client"][:32], "commit": commit(h.get("commit")), "made": made(h.get("made"))}
             for h in (info.get("heads") if isinstance(info.get("heads"), list) else [])[:32]
             if isinstance(h, dict) and isinstance(h.get("client"), str) and h["client"]]
    return {"commit": commit(info.get("commit")), "made": made(info.get("made")), "heads": heads}


def _record(r):
    """A member's record as it came, if it's one, cut to size: {id, seq, info, links}."""
    if not isinstance(r, dict) or not wire.is_id(r.get("id")) or not isinstance(r.get("seq"), int):
        return None
    info = _hello_of(r.get("info"))
    if info is None or info["id"] != r["id"]:
        return None
    raw = r["info"].get("providers")
    info["providers"] = [published(p, p.get("http") is True) for p in raw[:32]
                         if isinstance(p, dict) and is_provider_id(p.get("id"))] \
        if isinstance(raw, list) else []
    from baudelib.deciders import from_record
    info["deciders"] = from_record(r["info"].get("deciders"))
    info.update(versions_of(r["info"]))
    links = r.get("links") if isinstance(r.get("links"), list) else []
    return {"id": r["id"], "seq": r["seq"], "info": info, "links": sorted({x for x in links[:256] if wire.is_id(x)})}


def bonjour_name():
    """This machine's name on the local network (macOS's LocalHostName, .local), if it has one: what's reached by
    ssh at home or in an office, where its hostname (as gethostname has it, Mac, say) may be no one's."""
    if sys.platform != "darwin":
        return None
    try:
        name = subprocess.run(["scutil", "--get", "LocalHostName"], capture_output=True, text=True,
                              timeout=3).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return None
    return f"{name}.local" if name and wire.is_dest(name) and "." not in name and "@" not in name else None


def local_address():
    """This machine's address on its network now (what its default route goes out from), or None with no network:
    only the route's looked up, nothing's sent."""
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.connect(("192.0.2.1", 9))
            return s.getsockname()[0]
    except OSError:
        return None


class _Out:
    """What's sent on a channel, from a queue, on a thread of its own: a slow reader holds up nobody else."""

    def __init__(self, ch, name):
        self.ch, self.q = ch, queue.Queue()
        threading.Thread(target=self._run, daemon=True, name=name).start()

    def put(self, msg, passed=False):
        """passed: a message passed on as it came (Channel.send's)."""
        self.q.put(("passed" if passed else "msg", msg))

    def close(self, then=None):
        """No more: then() once what's queued is sent."""
        self.q.put(("end", then))

    def _run(self):
        while True:
            kind, item = self.q.get()
            if kind == "end":
                if item is not None:
                    item()
                return
            if not self.ch.send(item, passed=kind == "passed"):  # (gone: the rest dropped, till the end's put)
                while (got := self.q.get())[0] != "end":
                    pass
                if got[1] is not None:
                    got[1]()
                return


class Link:
    """A link to another member's host process, made by either end: its frames read on the thread that runs it (run),
    sent from a queue, and the tunnels through it, ("out", t) those this end opened and ("in", t) the other end's."""

    def __init__(self, mesh, ch, peer, made):
        self.mesh, self.ch, self.peer, self.made = mesh, ch, peer, made
        self.id = peer["id"]
        self.out = _Out(ch, f"link-{self.id[:8]}")
        self.tunnels = {}
        self.ts = itertools.count(1)
        self.since = time.time()
        self.straight = False  # (made straight, by a Found at either end)

    def send(self, frame):
        self.out.put(frame)

    def tsend(self, key, frame):
        self.send({**frame, ("t" if key[0] == "out" else "r"): key[1]})

    def new_key(self):
        return "out", next(self.ts)

    def run(self):
        """Its frames, till it drops (or it's closed): then the mesh lets go of it."""
        self.ch.sock.settimeout(wire.SILENT_S)
        self.ch.keep_alive()
        try:
            for frame in self.ch:
                try:
                    self.mesh.frame(self, frame)
                except Exception as e:  # (one bad frame doesn't end the link)
                    self.mesh.log(f"mesh: from {self.peer['name']}: {type(e).__name__}: {e}")
        finally:
            self.out.close(self.ch.close)
            self.ch.close()
            self.mesh.dropped(self)

    def close(self):
        self.ch.close()


class Here:
    """A tunnel's end at a channel on this machine: a head's (relay), or the one this host process serves the tunnel's
    other end on (its far end opened it to here)."""

    def __init__(self, mesh, ch):
        self.mesh, self.ch = mesh, ch
        self.out = _Out(ch, "tunnel-out")
        self.link = self.key = None
        self.origin = self.to = None  # (the member that opened it, to here; the member it's to, from here)
        self.up, self.error, self.pumping = threading.Event(), None, False

    def ready(self):
        self.up.set()

    def deliver(self, msg):
        if isinstance(msg, dict):
            self.out.put(msg, passed=True)

    def closed(self, error=None):
        self.error = error or wording.say("host_status.tunnel_closed")
        self.up.set()
        if self.pumping:  # (else whoever's opening it says why, first)
            self.out.close(self.ch.close)

    def pump(self):
        """What comes in on the channel, through the tunnel, till either end's done."""
        self.pumping = True
        if self.error is not None:  # (closed as it opened)
            self.out.close(self.ch.close)
            return
        try:
            for msg in self.ch:
                while self.link.out.q.qsize() > BACKLOG and self.error is None:  # (a model's files, mostly: read
                    # here no faster than the link sends them)
                    time.sleep(0.01)
                self.link.tsend(self.key, {"op": "data", "msg": msg})
        finally:
            if self.mesh.forget(self.link, self.key) is not None:
                self.link.tsend(self.key, {"op": "close"})
            self.out.close(self.ch.close)


class Passed:
    """A tunnel's end that's passed on, to another link's tunnel: toward the member it goes to, or back toward the
    one that opened it."""

    def __init__(self, mesh, link, key):
        self.mesh, self.link, self.key = mesh, link, key

    def ready(self):
        self.link.tsend(self.key, {"op": "opened"})

    def deliver(self, msg):
        self.link.tsend(self.key, {"op": "data", "msg": msg})

    def closed(self, error=None):
        if self.mesh.forget(self.link, self.key) is not None:
            self.link.tsend(self.key, {"op": "close", **({"error": error} if error else {})})


class Out:
    """A link this host process makes (links.json's): to where (wire.reach's), made again whenever it drops, while
    it's active (deactivated: not made, and let go of if it is, till it's activated again)."""

    def __init__(self, mesh, where, id=None, name=None, active=True):
        self.mesh, self.where = mesh, dict(where)
        self.id, self.name = id, name  # (the member it's to, once it's said)
        self.state, self.error, self.link = "connecting", None, None
        self.stopped, self.wake, self.active = False, threading.Event(), active
        self.expect, self.made = None, 0  # (the member it must be, if it's said: Found's; how many times it's linked)
        self.backoff = backoff.Backoff(RETRY_S)
        self.running = False  # (its thread started: once, whether by link or by the mesh's start)

    def start(self):
        with self.mesh.lock:  # (one made before the mesh started, started again as it starts: one thread still)
            if self.running:
                return self
            self.running = True
        threading.Thread(target=self._run, daemon=True, name=f"link-to-{wire.said_where(self.where)}").start()
        return self

    def stop(self):
        self.stopped = True
        self.wake.set()
        if self.link is not None:
            self.link.close()

    def pause(self):
        """Deactivated: let go of, and not made again till it's resumed."""
        self.active = False
        self.wake.set()
        if self.link is not None:
            self.link.close()

    def resume(self):
        if not self.active:
            self.active = True
            self.wake.set()

    def _run(self):
        while not self.stopped:
            if not self.active:
                self.state, self.error, self.backoff.tries = "inactive", None, 0
                self.mesh.changed()
                self.wake.wait()
                self.wake.clear()
                continue
            net = False
            try:
                ch, info = wire.reach(self.where, timeout=10)
            except OSError as e:
                ch, self.error, self.state, net = None, str(e), "dropped", backoff.network(str(e))
            if ch is not None:
                if self.stopped:
                    ch.close()
                    break
                since, made = time.monotonic(), self.made
                self.take(ch, info)
                net = self.made > made  # (linked, and dropped: mostly the network)
                self.backoff.held(time.monotonic() - since)
            if self.stopped:
                break
            self.mesh.changed()
            off = (self.error or "").startswith("deactivated on")  # (it's left this one out: OFF_S's waits)
            self.wake.wait(self.backoff.failed(net, OFF_S if off else None))
            self.wake.clear()

    def take(self, ch, info):
        """A connection to where: made a link, and run till it drops."""
        peer = _hello_of(info)
        if peer is None or peer["id"] == self.mesh.id:
            self.error = wording.say("host_status.no_id") if peer is None else wording.say("host_status.this_host")
            self.state = "dropped"
            ch.close()
            return
        if self.expect is not None and peer["id"] != self.expect:  # (another host there than the member it's to)
            self.error, self.state = wording.say("host_status.another_host", host=peer["name"]), "dropped"
            ch.close()
            return
        if peer["id"] in self.mesh.inactive:  # (deactivated here by its id: not linked to, wherever it's reached)
            self.id, self.name, self.active = peer["id"], peer["name"], False
            ch.close()
            self.mesh.save()
            return
        ch.sock.settimeout(OPEN_S)
        ch.send({"op": "join", "req": 0, "host": self.mesh.hello(), **({"straight": True} if self.expect else {})})
        reply = ch.reply()
        theirs = _hello_of((reply or {}).get("host"))
        if not reply or reply.get("op") != "joined" or theirs is None or theirs["id"] != peer["id"]:
            self.error, self.state = wire.said(reply) or wording.say("host_status.no_answer"), "dropped"
            ch.close()
            return
        if not self.mesh.pin(theirs):  # (another key than the one it had: not the member it says)
            self.error, self.state = wording.say("host_status.another_key", host=theirs["name"]), "dropped"
            ch.close()
            return
        self.id, self.name, self.error, self.state = peer["id"], peer["name"], None, "linked"
        self.link, self.made = Link(self.mesh, ch, theirs, made=True), self.made + 1
        if self.stopped or not self.active:  # (unlinked or deactivated as it was made: stop or pause saw no link to
            # close, or closed this one)
            self.link, self.state = None, "dropped"
            ch.close()
            return
        self.mesh.save()
        self.mesh.add(self.link)
        self.link.run()
        self.link, self.state = None, "dropped"
        self.error = wording.say("host_status.link_dropped", host=peer["name"])

    def kept(self):
        return {"where": self.where, "id": self.id, "name": self.name, **({} if self.active else {"active": False})}


_SSH_SAID = re.compile(r"^(?:ssh: )?(?:connect to host \S+ port \d+: )?")
unresolved = backoff.unresolved


def telling(failed):
    """Of a pass's failures (failed: [(where, error, reached)], in the order tried; reached: a host process answered,
    and turned it down), the error that says most of why there's no link: a host's own word; else a name that
    resolved and answered (refused, keys, timed out); else that none resolved. Said with the name it was."""
    if not failed:
        return None
    if all(unresolved(e) and not reached for _w, e, reached in failed):
        return wording.say("host_status.none_resolved", names=", ".join(wire.said_where(w) for w, _e, _r in failed))
    where, error, reached = next((f for f in failed if f[2]), None) or \
        next(f for f in failed if not unresolved(f[1]))
    if reached:
        return error
    said = wire.said_where(where)
    if "port 22: connection refused" in error.lower():
        return wording.say("host_status.remote_login_off", where=said)
    return wording.say("host_status.failed_at", where=said, why=_SSH_SAID.sub("", error.strip()))


class Found(Out):
    """A link straight to a member this host learned of through another (Mesh.reroute), or linked to straight before
    (Mesh.remembered), made from what this machine has already: ssh to each name it's known by here (Mesh.wheres),
    with this user's own keys and ssh config and the machine's key already in known_hosts (strict), to that member and
    no other (expect). Tried after delay (or what's left of the last Found's wait), then after FOUND_RETRY_S (the
    member's backoff.Backoff, Mesh.backoff_of: from the start of them once it's been linked a while, or the network's
    changed if it last failed for the network), while it's wanted (Mesh.wants: known, not deactivated or unlinked, not
    linked otherwise). A name that didn't resolve is skipped (Backoff.skip) till the network changes or the member's
    names do."""

    def __init__(self, mesh, member, wheres, delay=0):
        super().__init__(mesh, wheres[0], id=member, name=mesh.name_of(member))
        self.expect, self.wheres, self.delay = member, wheres, delay
        self.backoff = mesh.backoff_of(member)

    def pause(self):  # (deactivated: let go of; activate starts another)
        self.stop()

    def renamed(self):
        """(mesh lock held) Tried again now if the names it's reached by changed and one didn't resolve before."""
        if self.state != "linked" and self.backoff.named(tuple(w["dest"] for w in self.mesh.wheres(self.expect))):
            self.wake.set()

    def _run(self):
        said, waits = None, self.backoff
        if wait := max(self.delay, waits.left()):
            self.state = "waiting"
            self.wake.wait(wait)
            self.wake.clear()
        while not self.stopped and self.mesh.wants(self.expect, self):
            self.state = "connecting"
            with self.mesh.lock:
                self.wheres = self.mesh.wheres(self.expect) or self.wheres
                waits.named(tuple(w["dest"] for w in self.wheres))
            failed, net = [], False  # (this pass's: [(where, error, reached)], the most telling kept: telling; net:
            # one failed for the network)
            only, waits.only, changes = waits.only, None, waits.changes
            for where in self.wheres:
                dest = where["dest"]
                if kept := waits.skip.get(dest) or only is not None and dest not in only and waits.errors.get(dest):
                    # (didn't resolve; or failed other than for the network, and the network's what changed: not
                    # tried this time)
                    (error, reached), self.state = kept, "dropped"
                    failed.append((where, error, reached))
                    net = net or backoff.network(error)
                    continue
                try:
                    ch, info = wire.reach(where, timeout=10)
                except OSError as e:
                    self.error, self.state = str(e), "dropped"
                    failed.append((where, str(e), False))
                    net = net or backoff.network(str(e))
                    if unresolved(str(e)) and dest.endswith(".local") and waits.changes == changes:  # (a .local
                        # name, mostly a guess, that didn't resolve on this network: not again till it changes)
                        waits.skip[dest] = (str(e), False)
                    continue
                if self.stopped or not self.mesh.wants(self.expect, self):
                    self.error, failed = None, []  # (no longer wanted: nothing went wrong)
                    ch.close()
                    break
                self.where, since, made = where, time.monotonic(), self.made
                self.take(ch, info)
                if self.made > made:  # (it was linked, and dropped: mostly the network)
                    said, failed, net, waits.errors = None, [], True, {}
                    waits.held(time.monotonic() - since)
                    break
                if self.error:
                    failed.append((where, self.error, True))
                if (self.error or "").startswith(REFUSED):  # (it's there, and won't: no other name tried)
                    break
            if failed:  # (the last name's error was most often a guess's: <name>.local didn't resolve)
                self.error = telling(failed)
            self.mesh.changed()
            if self.stopped:
                break
            if (self.error or "").startswith(REFUSED):  # (refused there: not tried again this run)
                self.mesh.refused.add(self.expect)
                self.mesh.log(f"mesh: no link straight to {self.name}: {self.error}")
                break
            if self.error and self.error != said and not self.made:  # (said once, not every try)
                said = self.error
                self.mesh.log(f"mesh: no link straight to {self.name} yet: {self.error}")
            errors = {w["dest"]: (e, r) for w, e, r in failed}
            self.wake.wait(waits.partly(errors) if only is not None and failed else
                           waits.failed(net, FOUND_RETRY_S, errors))
            self.wake.clear()
        self.state = "stopped"
        self.mesh.unfound(self)


def own_key(folder):
    """This member's key (the secret half, 32 bytes), kept in folder (made the first time, for its user alone)."""
    path = os.path.join(folder, KEY)
    try:
        with open(path, encoding="utf-8") as f:
            secret = bytes.fromhex(f.read().strip())
        if len(secret) == 32:
            return secret
    except (OSError, ValueError):
        pass
    secret = ed25519.new_secret()
    atomicfile.write(path, secret.hex(), mode=0o600, strict=True)
    return secret


def same_place(a, b):
    """Do two wheres go to the same place?"""
    return wire.place(a) == wire.place(b)


class Mesh:
    """The mesh as this host process sees it (server: the Server it's in): the links it's made (outs) and those made to
    it, every member's record, the way to each member (routes: the member each one's reached through, linked to
    here), and Proxy for other members' models."""

    def __init__(self, server):
        self.server = server
        self.id = server.me["id"]
        self.log = server.log
        self.lock = threading.RLock()
        self.links = {}  # member id -> [Link] (both ends may have made one)
        self.records = {}  # member id -> {"rec": its record, "got": when it came}
        self.routes, self.hops = {}, {}  # member id -> the linked member it's reached through; how many links away
        self.seq = time.time_ns()  # (higher than any this host sent before it started, clocks allowing)
        self.local = local_providers()
        self.deciders = []  # (this host's deciders, as the mesh is told of them: refresh)
        self.proxy = None
        self.outs = []
        self.found, self.refused = {}, set()  # (member id -> Found; those that refused a link straight, this run)
        self.backoffs = {}  # (member id -> its Found's backoff.Backoff: kept past one Found, for the next)
        self.bonjour = bonjour_name()
        self.stopped, self.linked = threading.Event(), threading.Event()  # (linked: set while there's a link)
        self.told = None  # (the endpoints what runs here was last told of: endpoints())
        # (how many commits each commit in the mesh lacks of the newest, by (commit, newest), as git here counts them:
        # None, it can't; counted off the lock, on a thread of its own, as they're first asked for: behind)
        self.counted, self.counting, self.retry = {}, queue.Queue(), {}
        threading.Thread(target=self._count, daemon=True, name="mesh-versions").start()
        self.secret = own_key(server.state_dir)  # (this member's key: what it signs its tunnels' opens with)
        self.key = base64.b64encode(ed25519.public(self.secret)).decode()
        pins = atomicfile.read_json(os.path.join(server.state_dir, PINS), {})
        self.pins = {k: v for k, v in (pins if isinstance(pins, dict) else {}).items() if wire.is_id(k) and is_key(v)}
        self.nonces = {}  # (the opens' nonces seen lately, and when: one seen again is closed)
        self.records[self.id] = {"rec": self.mine(), "got": time.time()}
        saved = atomicfile.read_json(os.path.join(server.state_dir, LINKS))
        saved = saved if isinstance(saved, dict) else {}
        kept, off, found, unlinked = (v if isinstance(v := saved.get(k), list) else []
                                      for k in ("links", "inactive", "found", "unlinked"))
        self.inactive = {x for x in off if wire.is_id(x)}  # (members deactivated here: deactivate)
        self.unlinked = {x for x in unlinked if wire.is_id(x)}  # (members unlinked here: not linked to straight)
        self.remembered = {}  # (member id -> {name, names, seen}: those linked to straight, Found's)
        for k in found:
            if isinstance(k, dict) and wire.is_id(k.get("id")) and isinstance(k.get("seen"), (int, float)) and \
                    math.isfinite(k["seen"]) and isinstance(k.get("names"), list):
                self.remembered[k["id"]] = {"name": str(k.get("name") or k["id"][:8])[:64], "seen": k["seen"],
                                            "names": [n for n in k["names"][:4] if wire.is_dest(n) and "@" not in n]}
        for k in kept:
            if isinstance(k, dict) and wire.is_where(k.get("where")) and k["where"].get("via") != "mesh":
                self.outs.append(Out(self, wire.place(k["where"]), k.get("id") if wire.is_id(k.get("id")) else None,
                                     k.get("name") if isinstance(k.get("name"), str) else None,
                                     k.get("active") is not False))

    def start(self):
        for o in self.outs:
            o.start()
        threading.Thread(target=lambda: self.deciders_changed(self.server.deciders.listing()), daemon=True,
                         name="deciders").start()  # (this host's deciders looked at, for its record)
        with self.lock:
            self.reroute()  # (those linked to straight before: linked to again)
        threading.Thread(target=self._providers, daemon=True, name="mesh-providers").start()
        threading.Thread(target=self._network, daemon=True, name="mesh-network").start()

    def _network(self):
        """This machine's network changed (its address), or it's woken from sleep (the wall clock jumped past the
        monotonic one): every link that's down tried again now (network_changed). And every minute, members
        remembered too long out of reach let go of (reroute), when nothing else has."""
        address, gap = local_address(), time.time() - time.monotonic()
        for n in itertools.count(1):
            if self.stopped.wait(NET_S):
                return
            if n % 12 == 0:
                with self.lock:
                    self.reroute()
            now, was = local_address(), address
            woke = abs((time.time() - time.monotonic()) - gap) > 30
            address, gap = now, time.time() - time.monotonic()
            if now != was or woke:
                self.network_changed("woke" if woke else "the network changed")

    def network_changed(self, why):
        """Links that are down for the network tried again now (backoff.Backoff.network_changed): those made from
        here, and those straight to members found; names that didn't resolve, tried again."""
        with self.lock:  # (one waiting on the other end's link first: left to)
            down = [o for o in self.outs if o.state == "dropped"] + \
                [f for f in self.found.values() if f.state not in ("linked", "waiting")]
            for k, b in self.backoffs.items():  # (a member with no Found down: its names that didn't resolve, tried
                if self.found.get(k) not in down:  # again by the next)
                    b.network_changed()
        again = [o for o in down if o.backoff.network_changed()]
        if again:
            self.log(f"mesh: {why}: {len(again)} link{'s' if len(again) > 1 else ''} tried again")
        for o in again:
            o.wake.set()

    def backoff_of(self, member):
        """member's Found's waits (backoff.Backoff), kept for the next Found made to it."""
        with self.lock:
            return self.backoffs.setdefault(member, backoff.Backoff(FOUND_RETRY_S))

    def stop(self):
        self.stopped.set()
        self.linked.set()
        with self.lock:
            outs, links = list(self.outs) + list(self.found.values()), [x for ls in self.links.values() for x in ls]
        for o in outs:
            o.stop()
        for x in links:
            x.close()
        if self.proxy:
            self.proxy.stop()
        try:
            os.unlink(self.endpoints_path())
        except OSError:
            pass

    # ---- what this host is
    def hello(self):
        me = self.server.me
        return {"id": self.id, "name": me["name"], "group": me["group"], "host": socket.gethostname(),
                "version": wire.VERSION, "key": self.key, **({"bonjour": self.bonjour} if self.bonjour else {})}

    def mine(self):
        """(lock held) This host's record."""
        return {"id": self.id, "seq": self.seq,
                "info": {**self.hello(), "providers": [published(p) for p in self.local], "deciders": self.deciders,
                         **self.server.versions()},
                "links": sorted(self.links)}

    def publish(self):
        """(lock held) This host's record, anew (its links, or what it is, changed), to every link."""
        self.seq = max(self.seq + 1, time.time_ns())
        rec = self.mine()
        self.records[self.id] = {"rec": rec, "got": time.time()}
        for ls in self.links.values():
            for x in ls:
                x.send({"op": "mesh", "records": [rec]})
        self.reroute()

    def republish(self):
        """This host's record, anew, as what it is has changed (the apps connected to it), and heads here told."""
        with self.lock:
            self.publish()
        self.changed()

    def _providers(self):
        """This machine's providers looked at again every PROVIDERS_S while it's linked (refresh), and not at all while
        it isn't."""
        while not self.stopped.is_set():
            if not self.links:
                self.linked.wait()
                continue
            if not self.stopped.wait(PROVIDERS_S):
                self.refresh()

    def refresh(self):
        """This machine's providers, and this host's deciders, looked at now: the mesh told if they've changed, and
        heads here."""
        found = local_providers()
        decs = self.server.deciders.published(self.server.deciders.listing(fresh=True))
        with self.lock:
            if [published(p) for p in found] != [published(p) for p in self.local] or decs != self.deciders:
                self.local, self.deciders = found, decs
                self.publish()
            else:
                self.local = found
        self.changed()

    def deciders_changed(self, listed):
        """This host's deciders as they are now (deciders.Deciders.listing's): the mesh told if that's news."""
        decs = self.server.deciders.published(listed)
        with self.lock:
            if decs != self.deciders:
                self.deciders = decs
                self.publish()

    def member_deciders(self):
        """The deciders of the members reached, as their records say them: [(member id, its name, [decider])]."""
        with self.lock:
            out = []
            for k in sorted(self.hops, key=lambda k: self.name_of(k).lower()):
                rec = (self.records.get(k) or {}).get("rec")
                if rec is not None and rec["info"].get("deciders"):
                    out.append((k, rec["info"]["name"], list(rec["info"]["deciders"])))
            return out

    def member_named(self, name):
        """A member reached, by its id or its name (any case): its id, or None."""
        with self.lock:
            if name in self.hops:
                return name
            low = name.lower()
            return next((k for k in self.hops if self.name_of(k).lower() == low), None)

    # ---- links
    def link(self, where):
        """A link made from here to where (a head asked), kept in links.json: the one there already, if there's one."""
        if not wire.is_where(where) or where.get("via") in ("local", "mesh"):
            raise ValueError(f"nowhere to link to: {where!r}")
        with self.lock:
            out = next((o for o in self.outs if same_place(o.where, where)), None)
            if out is not None:
                if out.state != "linked":
                    out.wake.set()
            else:
                out = Out(self, wire.place(where))
                self.outs.append(out)
                out.start()
        self.save()
        self.changed()
        return out

    def unlink(self, where=None, id=None):
        """The links made from here to where, or to member id, let go of and forgotten, those straight to it too (one
        found: Found, or remembered, by its id or a name it was reached by); and it's not linked to straight again,
        from here or from there, till it's linked to by hand: True if there were any."""
        id = id if wire.is_id(id) else None
        dest = where.get("dest") if isinstance(where, dict) and where.get("via") == "ssh" else None
        with self.lock:
            gone = [o for o in self.outs if where is not None and same_place(o.where, where) or id and o.id == id]
            self.outs = [o for o in self.outs if o not in gone]
            ids = {o.id for o in gone if o.id} | ({id} if id else set())
            ids |= {f.expect for f in self.found.values()
                    if where is not None and any(same_place(w, where) for w in [f.where, *f.wheres])}
            ids |= {k for k, r in self.remembered.items() if dest and dest in r["names"]}
            self.unlinked |= ids  # (never linked to straight, till it's linked to by hand again)
            for i in ids:
                self.remembered.pop(i, None)
                self.pins.pop(i, None)  # (its key forgotten: linked to by hand again, the key it has then pinned)
                if (f := self.found.pop(i, None)) is not None:
                    gone.append(f)
            links = [x for i in ids for x in self.links.get(i) or [] if getattr(x, "straight", False)]
        for o in gone:
            o.stop()
        for x in links:  # (a link straight from there, too)
            x.close()
        if gone or ids:
            self.save()
            self.save_pins()
            self.changed()
        return bool(gone or ids)

    def deactivate(self, id=None, where=None):
        """A member deactivated here (by its id, or by where a link from here goes): its links let go of, those made
        from here not made again, and its joins and tunnels refused, till it's activated. Kept in links.json. True if
        there was one to deactivate."""
        id = id if wire.is_id(id) else None
        with self.lock:
            outs = [o for o in self.outs if where is not None and same_place(o.where, where) or id and o.id == id]
            found = [f for f in self.found.values() if f.id == id or f.id in {o.id for o in outs}]
            for f in found:  # (let go of now: activate's free to start another)
                del self.found[f.expect]
            # (an id given is taken as one, unless it's only what a link's said to be where it goes: an alias)
            ids = {o.id for o in outs if o.id} | ({id} if id and (self.known(id) or not outs) else set())
            self.inactive |= ids
            links = [x for i in ids for x in self.links.get(i) or []]
            tunnels = [(x, key, end) for ls in self.links.values() for x in ls for key, end in x.tunnels.items()
                       if isinstance(end, Here) and (end.origin in ids or end.to in ids)]
        for o in outs + found:
            o.pause()
        for x in links:
            x.close()
        for x, key, end in tunnels:  # (those it opened to here through others, and those from here to it)
            if self.forget(x, key) is not None:
                x.tsend(key, {"op": "close", "error": f"deactivated on {self.server.me['name']}"})
                end.closed(f"deactivated on {self.server.me['name']}")
        if outs or ids:
            self.save()
            with self.lock:
                self.reroute()
            self.changed()
        return bool(outs or ids)

    def activate(self, id=None, where=None):
        """A member deactivated here activated again: its links made again, its joins taken. True if there was one."""
        id = id if wire.is_id(id) else None
        with self.lock:
            outs = [o for o in self.outs if where is not None and same_place(o.where, where) or id and o.id == id]
            ids = ({id} | {o.id for o in outs}) & self.inactive
            self.inactive -= ids
            self.refused -= ids
            self.reroute()  # (reached again through others at once, its record kept meanwhile)
        for o in outs:
            o.resume()
        if outs or ids:
            self.save()
            self.changed()
        return bool(outs or ids)

    def pin(self, hello):
        """A member's key (as its hello says it: hello's key) pinned as it's first heard of: False if another's pinned
        for it. One that says none (on older code) is nothing to pin."""
        if not is_key(hello.get("key")):
            return True
        with self.lock:
            have = self.pins.get(hello["id"])
            if have is not None:
                return have == hello["key"]
            self.pins[hello["id"]] = hello["key"]
        self.save_pins()
        return True

    def save_pins(self):
        """mesh-pins.json: the members' keys as first heard of."""
        path = os.path.join(self.server.state_dir, PINS)
        with self.lock:
            try:
                atomicfile.write_json(path, self.pins)
            except OSError as e:
                self.log(f"mesh: {path}: {e}")

    def seal(self, to, sender=None):
        """An open's signed and sig from here to member to (sender: open's)."""
        signed = json.dumps({"to": to, "from": self.id, "time": int(time.time()), "nonce": secrets.token_hex(16),
                             **({"sender": sender} if sender else {})}, separators=(",", ":"))
        return {"signed": signed, "sig": base64.b64encode(ed25519.sign(self.secret, signed.encode())).decode()}

    def opener(self, f):
        """Who an open to here is from, as it can be told: (member, verified, sender), or None if it's to be closed
        (no from, signed by another key than from's pin, made too far from now, or seen before). Unsigned from a
        member with no key pinned: (member, False, sender as it came)."""
        origin = f.get("from")
        if not wire.is_id(origin):
            return None
        with self.lock:
            key = self.pins.get(origin)
        came = wire.clean_sender(f.get("sender")) if isinstance(f.get("sender"), dict) else None
        if f.get("signed") is None and f.get("sig") is None:
            return None if key is not None else (origin, False, came)
        try:
            signed = f["signed"].encode()
            body = json.loads(signed)
            sig = base64.b64decode(f["sig"], validate=True)
        except (KeyError, AttributeError, TypeError, ValueError):
            return None
        if not isinstance(body, dict) or body.get("from") != origin or body.get("to") != self.id:
            return None
        if key is None:  # (signed by a member whose key isn't known here yet: as one with none)
            return origin, False, came
        when, nonce, now = body.get("time"), body.get("nonce"), time.time()
        if not isinstance(when, int) or abs(now - when) > SIGNED_S or not isinstance(nonce, str) or \
                not 16 <= len(nonce) <= 64 or not ed25519.verify(base64.b64decode(key), signed, sig):
            return None
        with self.lock:
            if nonce in self.nonces:
                return None
            self.nonces = {k: t for k, t in self.nonces.items() if now - t <= SIGNED_S}
            self.nonces[nonce] = now
        return origin, True, wire.clean_sender(body["sender"]) if isinstance(body.get("sender"), dict) else None

    def known(self, member):
        """(lock held) Is it a member's id this host has heard of?"""
        return member in self.records or member in self.links or any(o.id == member for o in self.outs)

    def save(self):
        """links.json: the links made from here (one save at a time)."""
        path = os.path.join(self.server.state_dir, LINKS)
        with self.lock:
            try:
                atomicfile.write_json(path, {"links": [o.kept() for o in self.outs], "inactive": sorted(self.inactive),
                                             "found": [{"id": k, **r} for k, r in sorted(self.remembered.items())],
                                             "unlinked": sorted(self.unlinked)})
            except OSError as e:
                self.log(f"mesh: {path}: {e}")

    def take(self, ch, msg):
        """A link made to here (join {host}, on a connection to this host process's socket): run on this thread, till
        it drops."""
        peer = _hello_of(msg.get("host"))
        straight = msg.get("straight") is True  # (a link straight from a member found through others: Found's)
        if peer is None or peer["id"] == self.id or peer["id"] in self.inactive or \
                straight and peer["id"] in self.unlinked:
            ch.send({"op": "error", "req": msg.get("req"), "error": "no host given" if peer is None else
                     wording.say("host_status.this_host") if peer["id"] == self.id else
                     f"deactivated on {self.server.me['name']}" if peer["id"] in self.inactive else f"unlinked on {self.server.me['name']}"})
            return
        if not self.pin(peer):  # (another key than the one it had: not the member it says)
            ch.send({"op": "error", "req": msg.get("req"), "error": wording.say("host_status.another_key",
                                                                                 host=peer["name"])})
            return
        if not ch.send({"op": "joined", "req": msg.get("req"), "host": self.hello()}):
            return
        self.log(f"mesh: {peer['name']} linked to here")
        link = Link(self, ch, peer, made=False)
        link.straight = straight
        self.add(link)
        link.run()

    def add(self, link):
        """A link up: it's told every record there is, and the mesh this host's new record."""
        with self.lock:
            if link.id in self.inactive:  # (deactivated as it joined)
                link.close()
                return
            self.links.setdefault(link.id, []).append(link)
            self.linked.set()
            remember = False
            if (f := self.found.get(link.id)) is not None and f.link is link:  # (straight: remembered, that way first)
                link.straight = True
                was = (self.remembered.get(link.id) or {}).get("names") or []
                self.remembered[link.id] = {"name": link.peer["name"], "seen": time.time(),
                                            "names": [f.where["dest"]] + [n for n in was if n != f.where["dest"]][:3]}
                remember = True
            elif getattr(link, "straight", False):  # (straight from there: remembered, as its record names it)
                self.remembered[link.id] = {"name": link.peer["name"], "seen": time.time(),
                                            "names": [w["dest"] for w in self.wheres(link.id)][:4]}
                remember = True
            if any(o.link is link for o in self.outs) and link.id in self.unlinked:  # (linked to by hand again)
                self.unlinked.discard(link.id)
                remember = True
            link.send({"op": "mesh", "records": [r["rec"] for k, r in self.records.items() if k != self.id]})
            self.publish()
        if remember:
            self.save()
        self.changed()

    def dropped(self, link):
        """A link down: its tunnels closed, and the mesh told."""
        with self.lock:
            ls = self.links.get(link.id) or []
            if link in ls:
                ls.remove(link)
            if not ls:
                self.links.pop(link.id, None)
            if not self.links:
                self.linked.clear()
            tunnels, link.tunnels = link.tunnels, {}
            if link.id in self.remembered:  # (in reach till now)
                self.remembered[link.id]["seen"] = time.time()
            self.publish()
        if link.id in self.remembered:
            self.save()
        for end in tunnels.values():
            end.closed(wording.say("host_status.link_dropped", host=link.peer["name"]))
        if not self.stopped.is_set():
            self.log(f"mesh: the link {'to' if link.made else 'from'} {link.peer['name']} dropped")
        self.changed()

    def learn(self, link, records):
        """Records from a link: those newer than what's here kept, and passed on to every other link."""
        new = []
        with self.lock:
            for r in records if isinstance(records, list) else []:
                if (r := _record(r)) is None:
                    continue
                if r["id"] == self.id:  # (one of this host's: only one from before a restart that's newer than
                    if r["seq"] > self.seq:  # this run's is published over; its own, come back, is nothing new)
                        self.seq = r["seq"]
                        new.append(None)
                    continue
                have = self.records.get(r["id"])
                if have is None or r["seq"] > have["rec"]["seq"]:
                    self.records[r["id"]] = {"rec": r, "got": time.time()}
                    new.append(r)
            for r in new:  # (a member's key as its record first says it, if neither it nor a link's said one)
                if r is not None and r["id"] not in self.pins and is_key(r["info"].get("key")):
                    self.pin(r["info"])
            if None in new:
                self.publish()
            if new := [r for r in new if r is not None]:
                for peer, ls in self.links.items():
                    for x in ls if peer != link.id else ():  # (not back to the member they came from, by any link)
                        x.send({"op": "mesh", "records": new})
                self.reroute()
        if new:
            self.changed()

    def reroute(self):
        """(lock held) Who's reached, and through which link: breadth first through links both ends list, this host's
        own counted at once. Records of members not reached for FORGET_S since let go of."""
        def linked(u):
            mine = (self.records.get(u) or {}).get("rec", {}).get("links") or []
            return [v for v in mine if u in ((self.records.get(v) or {}).get("rec", {}).get("links") or [])]
        hops, via, frontier = {self.id: 0}, {}, []
        for v in sorted(self.links):
            if v not in self.inactive:
                hops[v], via[v] = 1, v
                frontier.append(v)
        while frontier:
            ahead = []
            for u in frontier:
                for v in linked(u):
                    if v not in hops and v not in self.inactive:  # (one deactivated here: neither reached nor through)
                        hops[v], via[v] = hops[u] + 1, via[u]
                        ahead.append(v)
            frontier = ahead
        self.routes, self.hops = via, {k: n for k, n in hops.items() if k != self.id}
        now = time.time()
        for k, r in list(self.records.items()):
            if k in hops or k in self.inactive:  # (one deactivated here: kept, for when it's activated)
                r.pop("lost", None)
            elif now - r.setdefault("lost", now) > FORGET_S:
                del self.records[k]
        old = False
        for k, r in list(self.remembered.items()):
            if k in hops and now - r["seen"] > 3600:  # (in reach: said so, an hour at a time)
                r["seen"], old = now, True
            elif k not in hops and now - r["seen"] > KEEP_FOUND_S:
                del self.remembered[k]
                old = True
        if old:
            self.save()
        if self.stopped.is_set():
            return
        for k, f in self.found.items():  # (a member whose names changed: tried again, if one didn't resolve)
            f.renamed()
        # (reached through another, or linked to straight before, and no link straight to it being made: one made)
        for k in sorted({k for k, n in self.hops.items() if n > 1} | (set(self.remembered) - set(self.hops))):
            if self.wants(k) and (wheres := self.wheres(k)):
                self.found[k] = Found(self, k, wheres, 0 if self.id > k else DIAL_WAIT_S).start()

    def wheres(self, member):
        """(lock held) Where a link straight to member could go, from what's here: ssh to the name that went last time
        (remembered), then those its record gives for its machine (its Bonjour name, its host, its name, its
        name.local), strict (its key in known_hosts already)."""
        info = ((self.records.get(member) or {}).get("rec") or {}).get("info") or {}
        if info.get("dial") is False:  # (a member that only links out: a phone)
            return []
        name = info.get("name")
        names = []
        for n in [*(self.remembered.get(member) or {}).get("names", []), info.get("bonjour"), info.get("host"), name,
                  f"{name}.local" if isinstance(name, str) and "." not in name else None]:
            if wire.is_dest(n) and "@" not in n and n not in names:  # (a name, not user@: this user's, or ssh config's)
                names.append(n)
        return [{"via": "ssh", "dest": n, "strict": True} for n in names]

    def wants(self, member, found=None):
        """Is a link straight to member (by found, if it's given) still wanted: it's known (its record here, or it's
        remembered, and not out of reach too long), not deactivated or unlinked here, hasn't refused one, not this host,
        and not linked to otherwise (a link of another's, or one made from here)?"""
        with self.lock:
            mine = found.link if found is not None else None
            kept = self.remembered.get(member)
            return member != self.id and (member in self.records or kept is not None and
                                          time.time() - kept["seen"] <= KEEP_FOUND_S) and \
                member not in self.inactive and member not in self.unlinked and member not in self.refused and \
                not any(x is not mine for x in self.links.get(member) or []) and \
                not any(o.id == member for o in self.outs) and self.found.get(member, found) is found

    def unfound(self, found):
        with self.lock:
            if self.found.get(found.expect) is found:
                del self.found[found.expect]
        self.changed()

    def next_link(self, to):
        with self.lock:
            ls = self.links.get(self.routes.get(to)) or []
            return ls[0] if ls else None

    def name_of(self, member):
        with self.lock:
            if member == self.id:
                return self.server.me["name"]
            rec = (self.records.get(member) or {}).get("rec")
            if rec is not None:
                return rec["info"]["name"]
            if member in self.remembered:
                return self.remembered[member]["name"]
            ls = self.links.get(member) or []
            return ls[0].peer["name"] if ls else str(member)[:8]

    def changed(self):
        """Heads hear: the host process's info (its mesh) has changed. And what runs here (endpoints()) is told of other
        members' providers, if they've changed."""
        self.server.mesh_changed()
        view = self.view()
        proxy = view["proxy"]
        eps = [{"id": endpoint_id(m["id"], p["id"]), "name": f"{p['name']} on {m['name']}", "provider": p["id"],
                "provider_name": p["name"], "host": m["id"], "host_name": m["name"],
                "url": f"{proxy['url']}/{m['id']}/{urllib.parse.quote(p['id'], safe='')}", "key": proxy["key"],
                "models": [{k: x[k] for k in ("id", "displayName", "window", "digest", "tools", "input", "thinking")
                            if k in x}
                           for x in p["models"]]}
               for m in view["members"] for p in m["providers"] if p.get("http") and proxy]
        agents = [{"provider": p["id"], "provider_name": p["name"], "host": m["id"], "host_name": m["name"],
                   "models": [{k: x[k] for k in ("value", "displayName", "id", "window", "version", "digest", "tools",
                                                 "input", "thinking") if k in x} for x in p["models"]]}
                  for m in view["members"] for p in m["providers"] if not p.get("http")]
        with self.lock:
            if (eps, agents, proxy) == self.told:
                return
            self.told = (eps, agents, proxy)
            path = self.endpoints_path()
            try:
                atomicfile.write_json(path, {"pid": os.getpid(), "endpoints": eps, "agents": agents, "proxy": proxy,
                                             "me": {"id": self.id, "name": self.server.me.get("name")}}, mode=0o600)
            except OSError as e:
                self.log(f"mesh: {path}: {e}")

    def endpoints_path(self):
        return os.path.join(os.path.dirname(self.server.socket_path), ENDPOINTS)

    # ---- tunnels
    def frame(self, link, f):
        op = f.get("op")
        if op == "ping":
            return
        if op == "mesh":
            return self.learn(link, f.get("records"))
        if op == "open":
            return self.open_here(link, f)
        key = ("in", f["t"]) if isinstance(f.get("t"), int) else \
            ("out", f["r"]) if isinstance(f.get("r"), int) else None
        if key is None:
            return
        if op == "close":
            if (end := self.forget(link, key)) is not None:
                end.closed(f.get("error") if isinstance(f.get("error"), str) else None)
            return
        with self.lock:
            end = link.tunnels.get(key)
        if end is None:
            return
        if op == "opened":
            end.ready()
        elif op == "data":
            end.deliver(f.get("msg"))

    def forget(self, link, key):
        """A tunnel let go of on a link: its end here, if it was still there."""
        with self.lock:
            return link.tunnels.pop(key, None)

    def open_here(self, link, f):
        """open from a link: served here, if it's to here (as from the member that signed it: opener); else passed on
        toward the member it's to, as it came."""
        t, to, ttl, origin = f.get("t"), f.get("to"), f.get("ttl"), f.get("from")
        sender = wire.clean_sender(f.get("sender")) if isinstance(f.get("sender"), dict) else None  # (who what's
        # sent through it is from: the chat on origin its relay named, as origin has it)
        if not isinstance(t, int):
            return
        key = ("in", t)
        if to == self.id and origin in self.inactive:  # (from a member deactivated here)
            link.tsend(key, {"op": "close", "error": f"deactivated on {self.server.me['name']}"})
            return
        if to == self.id:
            if (said := self.opener(f)) is None:  # (not from the member it says, as far as can be told)
                self.log(f"mesh: an open from {self.name_of(origin) if wire.is_id(origin) else 'no member'} through "
                         f"{link.peer['name']} closed: {wording.say('host_status.unsigned')}")
                link.tsend(key, {"op": "close", "error": wording.say("host_status.unsigned")})
                return
            origin, verified, sender = said
            mine, theirs = socket.socketpair()
            end = Here(self, wire.Channel.over(mine))
            end.link, end.key, end.origin = link, key, origin
            with self.lock:
                link.tunnels[key] = end
            threading.Thread(target=self.server.serve, args=(theirs, origin, sender, verified), daemon=True,
                             name="tunnel-served").start()
            link.tsend(key, {"op": "opened"})
            threading.Thread(target=end.pump, daemon=True, name="tunnel-in").start()
            return
        ahead = self.next_link(to) if wire.is_id(to) else None
        if ahead is None or ahead is link or not isinstance(ttl, int) or ttl <= 1:
            link.tsend(key, {"op": "close", "error": wording.say("host_status.no_way", host=self.server.me["name"],
                                                                 to=self.name_of(to))})
            return
        okey = ahead.new_key()
        with self.lock:
            link.tunnels[key] = Passed(self, ahead, okey)
            ahead.tunnels[okey] = Passed(self, link, key)
        ahead.tsend(okey, {"op": "open", "to": to, "ttl": ttl - 1, **({"from": origin} if wire.is_id(origin) else {}),
                           **({"sender": sender} if sender else {}),
                           **{k: f[k] for k in ("signed", "sig") if isinstance(f.get(k), str)}})

    def connect(self, end, to, sender=None):
        """A tunnel opened from here to member to, for end (a Here): None once it's there, else what's wrong. sender:
        who what's sent through it is from (a chat here: Server.chat_sender)."""
        if not wire.is_id(to):
            return wording.say("host_status.no_such_host")
        if to == self.id:
            return wording.say("host_status.this_host")
        if to in self.inactive:
            return wording.say("host_status.deactivated_here", host=self.name_of(to))
        ahead = self.next_link(to)
        if ahead is None:
            return wording.say("host_status.not_in_mesh", host=self.name_of(to))
        key = ahead.new_key()
        end.link, end.key, end.to = ahead, key, to
        with self.lock:
            ahead.tunnels[key] = end
        ahead.tsend(key, {"op": "open", "to": to, "ttl": TTL, "from": self.id,
                          **({"sender": sender} if sender else {}), **self.seal(to, sender)})
        if not end.up.wait(OPEN_S):
            if self.forget(ahead, key) is not None:
                ahead.tsend(key, {"op": "close"})
            return f"{self.name_of(to)} didn't answer"
        return end.error

    def relay(self, ch, msg):
        """relay {to, as?} on a connection to this host process's socket: that connection, from now on, a tunnel to the
        member to (once relayed's said), run on this thread till either end's done; as: what's sent through it is from
        that chat here, as this host has it (as_meta: from a head's Meta; as_agent: from an agent outside the apps)."""
        end = Here(self, ch)
        with self.server.lock:
            sender = self.server.chat_sender(msg.get("as"), msg.get("as_meta"), msg.get("as_agent"))
        if (error := self.connect(end, msg.get("to"), sender)) is not None:
            end.out.close()
            ch.send({"op": "error", "req": msg.get("req"), "error": error})
            return
        end.out.put({"op": "relayed", "req": msg.get("req"), "to": msg.get("to")})
        end.pump()

    def channel(self, to, timeout=OPEN_S):
        """(channel, info) to member to's host process, from in this one, as a head's relay has it. OSError if it
        can't be had."""
        mine, theirs = socket.socketpair()
        threading.Thread(target=self.server.serve, args=(theirs,), daemon=True, name="relay-here").start()
        return wire.through(wire.Channel.over(mine), to, timeout)

    # ---- what heads are told
    def view(self):
        """info's mesh: {members: [{id, name, group, host, version, providers, hops, through (the member it's reached
        through, by name; None for one linked to here)}], links: [{where, id, name, state ("linked", "connecting",
        "dropped", "inactive"), error, active}] (those made from here), found: [{id, name, state ("waiting",
        "connecting", "linked", "dropped"), error}] (links straight to members learned of through others: Found),
        proxy: {url, key} (Proxy's: None till a member has a provider), inactive: [the ids of members
        deactivated here], gone: [{id, name}] (members reached lately, not now: restarting, say; FORGET_S; not one
        deactivated here)}."""
        with self.lock:
            newest = self.newest()
            members = []
            for k, n in sorted(self.hops.items(), key=lambda kv: (kv[1], self.name_of(kv[0]).lower())):
                rec = (self.records.get(k) or {}).get("rec")
                info = rec["info"] if rec else {**(self.links.get(k) or [None])[0].peer, "providers": []}
                members.append({**info, "hops": n, "through": None if n == 1 else self.name_of(self.routes.get(k)),
                                **self.counted_behind(info, newest)})
            links = [{"where": o.where, "id": o.id, "name": o.name, "state": o.state, "error": o.error,
                      "active": o.active} for o in self.outs]
            inactive = sorted(self.inactive)
            found = [{"id": f.expect, "name": f.name, "state": f.state, "error": f.error} for f in self.found.values()]
            gone = [{"id": k, "name": r["rec"]["info"]["name"]} for k, r in self.records.items()
                    if k != self.id and k not in self.hops and k not in self.inactive]
            if self.proxy is None and any(m["providers"] for m in members):  # (their models run, or come, here)
                try:
                    self.proxy = Proxy(self).start()
                except OSError as e:
                    self.log(f"mesh: no proxy for other members' models: {e}")
                    self.proxy = False
            proxy = {"url": self.proxy.url, "key": self.proxy.key} if self.proxy else None
        return {"members": members, "links": links, "proxy": proxy, "inactive": inactive, "found": found,
                "gone": gone, "newest": newest}

    # ---- the code each member runs, and the apps connected to it
    def newest(self):
        """(lock held) The commit of the newest code in the mesh: the latest made of every reached member's, and of
        the apps connected to each (this host's own among them), or None if none's known."""
        best = None
        for k in (self.id, *self.hops):
            info = ((self.records.get(k) or {}).get("rec") or {}).get("info") or {}
            for c, made in [(info.get("commit"), info.get("made"))] + [(h.get("commit"), h.get("made"))
                                                                      for h in info.get("heads") or ()]:
                if c and made and (best is None or made > best[1]):
                    best = (c, made)
        return best[0] if best else None

    def behind(self, commit, newest):
        """(lock held) How many commits commit lacks of newest, if git here has counted them; None if it can't (or
        hasn't yet: asked for, and heads told once it has)."""
        if not commit or not newest:
            return None
        if commit == newest:
            return 0
        if (commit, newest) not in self.counted or time.monotonic() >= self.retry.get((commit, newest), math.inf):
            self.retry.pop((commit, newest), None)
            self.counted[(commit, newest)] = None
            self.counting.put((commit, newest))
        return self.counted[(commit, newest)]

    def counted_behind(self, info, newest):
        """(lock held) A member's (or this host's) info's behind, and its heads with theirs."""
        return {"behind": self.behind(info.get("commit"), newest),
                "heads": [{**h, "behind": self.behind(h.get("commit"), newest)} for h in info.get("heads") or ()]}

    def here_behind(self):
        """This host's info's behind, and its heads with theirs (Server._info)."""
        with self.lock:
            return self.counted_behind(self.records[self.id]["rec"]["info"], self.newest())

    def _count(self):
        """What behind asks for, counted by git here, one at a time: heads told of each it can count. One git here
        can't count (it hasn't one of the commits: this checkout's never fetched them) is counted again once origin's
        fetched, at most every FETCH_S; the checkout itself isn't moved."""
        fetched = 0.0
        while not self.stopped.is_set():
            commit, newest = self.counting.get()
            n = selfupdate.git(selfupdate.HERE, "rev-list", "--count", f"{commit}..{newest}", timeout=10)
            if n is None and time.monotonic() - fetched >= FETCH_S:
                fetched = time.monotonic()
                selfupdate.git(selfupdate.HERE, "fetch", "-q", "origin", timeout=120)
                n = selfupdate.git(selfupdate.HERE, "rev-list", "--count", f"{commit}..{newest}", timeout=10)
            if n is None:
                with self.lock:  # (asked for again once origin can be fetched again)
                    self.retry[(commit, newest)] = time.monotonic() + FETCH_S
                continue
            if n is not None and n.isdigit():
                with self.lock:
                    self.counted[(commit, newest)] = int(n)
                self.changed()

    def providers_here(self):
        """This machine's providers, for its info: as local_providers has them, with no key."""
        return [{**published(p), "base_url": p.get("base_url")} for p in self.local]

    # ---- models
    def infer(self, conn, msg):
        """infer from a member (or a head here): an HTTP request to one of this machine's providers, its answer sent
        back as it comes. On a thread of its own."""
        threading.Thread(target=self._infer, args=(conn, msg), daemon=True, name="infer").start()

    def files(self, conn, msg):
        """files from a member (or a head here): one of this machine's models' files, or where they are
        (modelfiles.serve), sent back as it comes. On a thread of its own."""
        threading.Thread(target=self._files, args=(conn, msg), daemon=True, name="files").start()

    def _files(self, conn, msg):
        from baudelib import modelfiles
        req, path = msg.get("req"), msg.get("path")
        reply = lambda kind, **kw: conn.send({"op": kind, "req": req, **kw})  # noqa: E731
        if not isinstance(path, str) or not path.startswith("/") or ".." in path.split("/") or "\\" in path:
            return reply("error", error="not a model's file")
        heads = msg.get("headers") if isinstance(msg.get("headers"), dict) else {}
        status, headers, chunks = modelfiles.serve(path, heads)
        reply("infer_head", status=status, headers=headers)
        gone = lambda: getattr(getattr(conn, "channel", None), "closed", False)  # noqa: E731
        queued = getattr(conn, "out", None)  # (serverstate.Conn's: what's waiting to go out to whoever asked)
        try:
            for chunk in (() if msg.get("method") == "HEAD" else chunks):
                while queued is not None and queued.qsize() > BACKLOG and not gone():
                    time.sleep(0.01)
                if gone():
                    return
                reply("infer_data", data=base64.b64encode(chunk).decode())
        except OSError as e:
            return reply("error", error=f"{self.server.me['name']}: {e}")
        reply("infer_end")

    def _infer(self, conn, msg):
        req = msg.get("req")
        reply = lambda kind, **kw: conn.send({"op": kind, "req": req, **kw})  # noqa: E731
        p = next((p for p in self.local if p["id"] == msg.get("provider") and p.get("base_url")), None)
        path, method = msg.get("path") or "/", str(msg.get("method") or "POST").upper()
        if p is None:
            return reply("error", error=f"no provider {msg.get('provider')!r} on {self.server.me['name']}")
        if not isinstance(path, str) or not path.startswith("/") or ".." in path or "\\" in path or "://" in path \
                or method not in ("GET", "POST"):
            return reply("error", error="not a request for a provider")
        heads = msg.get("headers") if isinstance(msg.get("headers"), dict) else {}
        headers = {k: str(v) for k, v in heads.items() if str(k).lower() in ("content-type", "accept")}
        if key := p.get("api_key") or provider_key(p):
            headers["Authorization"] = f"Bearer {key}"
        try:
            body = base64.b64decode(msg.get("body") or "") if method == "POST" else None
        except ValueError:
            return reply("error", error="its body isn't base64")
        user = None
        if p.get("kind") == "mlx" and method == "POST":  # (its one server, started for a request to it if no chat
            # here has: it stops once it's idle. A look, GET, doesn't start it)
            try:
                want = json.loads(body or b"{}").get("model")
            except (ValueError, AttributeError):
                want = None
            if want not in {m.get("id") for m in p.get("models") or []}:  # (only a model it has told the mesh of)
                return reply("error", error=f"{p['name']} on {self.server.me['name']} has no model {want!r}")
            user = f"mesh{secrets.token_hex(6)}"
            gone = lambda: getattr(getattr(conn, "channel", None), "closed", False)  # noqa: E731
            try:
                mlxserver.join(user, cancelled=gone)
            except (RuntimeError, OSError) as e:
                mlxserver.leave(user)
                return reply("error", error=f"{p['name']} on {self.server.me['name']}: {e}")
        try:
            self._forward(p, reply, conn, method, path, body, headers)
        finally:
            if user:
                mlxserver.leave(user)

    def _forward(self, p, reply, conn, method, path, body, headers):
        """An infer's request to its provider's server here, its answer sent back as it comes."""
        request = urllib.request.Request(p["base_url"].rstrip("/") + path, data=body, method=method, headers=headers)
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))  # (straight to it, no proxy between)
        try:
            resp = opener.open(request, timeout=INFER_S)
        except urllib.error.HTTPError as e:
            resp = e
        except OSError as e:
            return reply("error", error=f"{p['name']} on {self.server.me['name']}: {e}")
        with resp:
            reply("infer_head", status=resp.getcode(),
                  headers={k: v for k in ("Content-Type",) if (v := resp.headers.get(k))})
            gone = lambda: getattr(getattr(conn, "channel", None), "closed", False)  # noqa: E731
            try:
                while chunk := (resp.read1(CHUNK) if hasattr(resp, "read1") else resp.read(CHUNK)):
                    if gone():  # (whoever asked has gone: the provider's let go of, so it stops)
                        return
                    reply("infer_data", data=base64.b64encode(chunk).decode())
            except OSError as e:
                return reply("error", error=f"{p['name']} on {self.server.me['name']}: {e}")
        reply("infer_end")


class Proxy:
    """Other members' HTTP providers on 127.0.0.1, at {url}/{member}/{provider}, each an OpenAI-compatible server's
    address for what's on this machine (their models, run there): a request, with key (Authorization: Bearer, or
    x-api-key), carried to the member through the mesh and its answer back, as it comes."""

    def __init__(self, mesh):
        self.mesh, self.key = mesh, secrets.token_urlsafe(24)
        proxy = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self):
                proxy.carry(self)

            do_POST = do_HEAD = do_GET

            def log_message(self, *args):
                pass
        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.httpd.daemon_threads = True
        self.url = f"http://127.0.0.1:{self.httpd.server_address[1]}/mesh"

    def start(self):
        threading.Thread(target=self.httpd.serve_forever, daemon=True, name="mesh-proxy").start()
        return self

    def stop(self):
        threading.Thread(target=self.httpd.shutdown, daemon=True).start()

    def carry(self, h):
        fail = lambda status, error: self.fail(h, status, error)  # noqa: E731
        given = h.headers.get("Authorization", "").removeprefix("Bearer ").strip() or h.headers.get("x-api-key", "")
        parts = h.path.split("/", 4)
        if parts[1:2] == ["v2"] and h.command in ("GET", "HEAD"):  # (this machine's Ollama pulling a member's model)
            member = next((m for m in self.members() if secrets.compare_digest(
                namespace(self.key, m).encode(), (parts[2] if len(parts) > 2 else "").encode())), None)
            if member is None:
                return fail(404, "not a member's models")
            return self.relay(h, member, {"op": "files", "method": h.command,
                                          "path": "/v2/library/" + (parts[3] if len(parts) > 3 else "") +
                                                  ("/" + parts[4] if len(parts) > 4 else ""),
                                          "headers": {k: v for k in ("Range", "Accept") if (v := h.headers.get(k))}},
                              moved=lambda to: f"http://[::ffff:127.0.0.1]:{self.httpd.server_address[1]}" +
                              to.replace("/v2/library/", f"/v2/{parts[2]}/", 1))  # (127.0.0.1 by another name: Ollama
            # follows a redirect to the host it asked, and stops only at one elsewhere, a CDN's)
        if not secrets.compare_digest(given.encode(), self.key.encode()):
            return fail(401, "not this proxy's key")
        if parts[1:2] == ["files"] and len(parts) >= 4 and wire.is_id(parts[2]) and h.command in ("GET", "HEAD"):
            return self.relay(h, parts[2], {"op": "files", "method": h.command,
                                            "path": "/" + "/".join(parts[3:]),
                                            "headers": {k: v for k in ("Range",) if (v := h.headers.get(k))}})
        provider = urllib.parse.unquote(parts[3]) if len(parts) >= 4 else None
        if len(parts) < 4 or parts[1] != "mesh" or not wire.is_id(parts[2]) or not is_provider_id(provider):
            return fail(404, "not a member's provider: /mesh/<member>/<provider>/...")
        member, rest = parts[2], "/" + (parts[4] if len(parts) > 4 else "")
        try:
            body = h.rfile.read(int(h.headers.get("Content-Length") or 0)) if h.command == "POST" else b""
        except ValueError:
            return fail(400, "no Content-Length")
        self.relay(h, member, {"op": "infer", "provider": provider, "method": h.command, "path": rest,
                               "headers": {k: v for k in ("Content-Type", "Accept") if (v := h.headers.get(k))},
                               "body": base64.b64encode(body).decode()})

    def members(self):
        with self.mesh.lock:
            return list(self.mesh.hops)

    @staticmethod
    def fail(h, status, error):
        body = json.dumps({"error": {"message": error}}).encode()
        h.send_response(status)
        h.send_header("Content-Type", "application/json")
        h.send_header("Content-Length", str(len(body)))
        h.send_header("Connection", "close")
        h.end_headers()
        if h.command != "HEAD":
            h.wfile.write(body)

    def relay(self, h, member, ask, moved=lambda to: to):
        """A request (ask: infer's, or files') carried to the member, and its answer back to h as it comes (a Location
        it gives as moved has it here)."""
        fail = lambda status, error: self.fail(h, status, error)  # noqa: E731
        head = h.command == "HEAD"
        try:
            ch, _info = self.mesh.channel(member)
        except OSError as e:
            return fail(502, str(e))
        try:
            ch.sock.settimeout(wire.SILENT_S)
            ch.keep_alive()
            ch.send({**ask, "req": 1})
            started = False
            while (msg := ch.reply()) is not None:
                op = msg.get("op")
                if op == "infer_head" and not started:
                    started = True
                    h.send_response(int(msg.get("status") or 502))
                    heads = msg.get("headers") or {}
                    for k, v in heads.items():
                        if k in ("Content-Type", "Content-Range", "Accept-Ranges") or (head and k == "Content-Length"):
                            h.send_header(k, v)
                        elif k == "Location":
                            h.send_header(k, moved(str(v)))
                    if not head:
                        h.send_header("Transfer-Encoding", "chunked")
                    h.send_header("Connection", "close")
                    h.end_headers()
                    if head:
                        return
                elif op == "infer_data" and started:
                    data = base64.b64decode(msg.get("data") or "")
                    if data:
                        h.wfile.write(b"%x\r\n%s\r\n" % (len(data), data))
                        h.wfile.flush()
                elif op == "infer_end" and started:
                    h.wfile.write(b"0\r\n\r\n")
                    return
                elif op == "error":
                    if not started:
                        return fail(502, wire.said(msg))
                    return  # (cut short: the client sees the answer end with no last chunk)
            if not started:
                fail(502, f"{self.mesh.name_of(member)} went")
        except OSError:
            pass  # (the client's gone)
        finally:
            h.close_connection = True
            ch.close()
