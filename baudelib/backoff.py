"""How long something reached over the network waits after it fails, before it's tried again (Backoff): the mesh's
links (mesh.Out, mesh.Found) and Baude's hosts (client.Remote). One place, so every retry loop backs off alike."""
import random
import time

HELD_S = 60  # (linked this long, then dropped: tried again soon, from the start of the waits)

UNRESOLVED = ("could not resolve hostname", "nodename nor servname", "name or service not known",
              "temporary failure in name resolution", "no address associated")  # (ssh's words for a name nobody has)
NETWORK = UNRESOLVED + ("network is unreachable", "no route to host", "host is down", "host is unreachable",
                        "timed out", "connection refused", "connection reset", "connection closed", "broken pipe",
                        "kex_exchange_identification")  # (the network's
# fault, or the machine's not there: what a change of network can mend; not a refused login, a host key that doesn't
# match, or what a host process there said)


def unresolved(error):
    """Is it ssh saying a name didn't resolve (a guess at a name, mostly: <name>.local)?"""
    return any(w in (error or "").lower() for w in UNRESOLVED)


def network(error):
    """Is it an error a change of network can mend (NETWORK)?"""
    return any(w in (error or "").lower() for w in NETWORK)


class Backoff:
    """The waits of one thing that keeps failing: the next of steps after each failure (the last, from then on), each
    spread a fraction either way at random; from the start of them once it's held a while (held), or when this
    machine's network changes, if its last failure was the network's (network_changed). Of one reached by several
    names (Found's): failed (each name's last {name: (error, reached)}), and skip, names that didn't resolve, not tried
    again till the network changes or what it's reached by changes (named); only, the names a network change has it
    try at once (those that failed for the network), when others failed otherwise."""

    def __init__(self, steps, spread=0.2):
        self.steps, self.spread = steps, spread
        self.tries, self.net, self.until = 0, False, 0.0
        self.skip, self.names, self.errors, self.only = {}, None, {}, None
        self.changes, self.resume = 0, 0.0  # (network changes seen; when its waits were due, before one cut them short)

    def failed(self, net, steps=None, errors=None):
        """It failed (net: the network's fault; errors: each name's, {name: (error, reached)}): how long to wait now."""
        steps = steps or self.steps
        wait = steps[min(self.tries, len(steps) - 1)] * random.uniform(1 - self.spread, 1 + self.spread)
        self.tries, self.net, self.until = self.tries + 1, net, time.monotonic() + wait
        self.errors = {**self.errors, **(errors or {})}
        return wait

    def partly(self, errors):
        """A try of only the names a network change had it try (only) failed: their errors kept, and how long's left of
        the waits it was in, the step not counted (the rest of its names wait on as they were)."""
        self.errors = {**self.errors, **errors}
        self.until = self.resume
        return self.left()

    def left(self):
        """How long till it's due, if it's a new try at something that failed a moment ago."""
        return max(0.0, self.until - time.monotonic())

    def held(self, seconds):
        """It was linked seconds, and dropped: from the start of the waits, if that's a while."""
        if seconds > HELD_S:
            self.tries = 0

    def network_changed(self):
        """This machine's network changed: names that didn't resolve tried again; and if its last failure was the
        network's, tried now, from the start of the waits (or, if some of its names failed otherwise, only those that
        failed for the network, at once, the waits going on). Should it be tried now?"""
        self.skip.clear()
        self.changes += 1
        if not self.net:
            return False
        net = {n for n, (e, _r) in self.errors.items() if network(e)}
        if net and len(net) < len(self.errors):
            self.only, self.resume = net, max(self.until, self.resume if self.only else 0.0)
        else:
            self.tries, self.only = 0, None
        self.until = 0.0
        return True

    def named(self, names):
        """What it's reached by now (names: a tuple): names that didn't resolve tried again if that's changed.
        Should it be tried now?"""
        if names == self.names:
            return False
        self.names, was = names, bool(self.skip)
        self.skip.clear()
        self.errors = {n: e for n, e in self.errors.items() if n in names}
        if was:
            self.tries, self.until = 0, 0.0
        return was
