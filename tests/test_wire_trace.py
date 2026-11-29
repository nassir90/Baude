"""Traces on the wire: who sent a request a host refused kept with its error, a request passed on keeping its trace's
id with a new span, and a request without one taken as before."""
import os
import socket
import tempfile
import unittest

from baudelib import serverstate, telemetry, wire
from baudelib.serverrun import ServerRunning

HOST = "host-a"


class _Ch:
    def send(self, msg, passed=False):
        return True


def _host(state_dir):
    """A host as far as its wire errors go: its telemetry on, kept in state_dir."""
    host = object.__new__(ServerRunning)
    host.telemetry = telemetry.Telemetry(state_dir, HOST)
    host.telemetry.book = False
    host.telemetry.on = True
    return host


def _conn(host):
    conn = serverstate.Conn(_Ch())
    conn.errored, conn.host_id = host.wire_errored, HOST
    return conn


def _refused(host, conn, msg):
    """msg asked on conn and refused as the host refuses it: its error's row, as kept."""
    conn.asking(msg)
    refusal = wire.refusal(msg)
    assert refusal is not None
    conn.send(refusal)
    conn.close()
    rows = host.telemetry.error_rows(0, 1e12)
    return next(r for r in rows if r["wire_op"] == msg["op"])


class TraceTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="baude-trace-")

    def test_refused_request_names_its_sender(self):
        host = _host(self.dir)
        conn = _conn(host)
        trace = {"id": "4bf92f3577b34da6a3ce929d0e0e4736", "span": "00f067aa0ba902b7", "parent": None,
                 "from": {"app": "baude-android", "host": "phone-1", "pid": 4321, "commit": "abcdef123456"}}
        for _ in range(3):
            row = _refused(host, conn, {"op": "feedback", "req": 7, "trace": trace, "text": 5})
        self.assertEqual(row["fingerprint"], "wire:feedback:invalid_data_type")
        self.assertEqual(row["count"], 3)
        self.assertEqual(row["trace"]["id"], trace["id"])
        self.assertEqual(row["trace"]["from"]["app"], "baude-android")
        self.assertEqual(len(row["senders"]), 1)
        s = row["senders"][0]
        self.assertEqual((s["app"], s["host"], s["pid"], s["commit"], s["trace"], s["count"]),
                         ("baude-android", "phone-1", 4321, "abcdef123456", trace["id"], 3))
        other = _conn(host)  # (another sender: kept beside it, the latest first)
        other.asking({"op": "hello", "client": "record", "commit": "0123456789ab", "here": True})
        row = _refused(host, other, {"op": "feedback", "req": 1, "text": 5})
        self.assertEqual([s["app"] for s in row["senders"]], ["record", "baude-android"])
        self.assertEqual(row["senders"][0]["host"], HOST)
        self.assertIsNone(row["senders"][0]["trace"])
        self.assertEqual(row["count"], 4)

    def test_exception_in_an_op_keeps_its_trace(self):
        host = _host(self.dir)
        conn = _conn(host)
        trace = wire.new_trace()
        conn.asking({"op": "senders", "req": 3, "trace": trace})
        try:
            raise RuntimeError("boom")
        except RuntimeError as e:
            conn.send({"op": "error", "req": 3, "error": str(e)})
        conn.close()
        row = next(r for r in host.telemetry.error_rows(0, 1e12) if r["kind"] == "exception")
        self.assertEqual((row["wire_op"], row["trace"]["id"], row["trace"]["span"]), ("senders", trace["id"], trace["span"]))

    def test_passed_on_keeps_the_trace_id_with_a_new_span(self):
        a, b = socket.socketpair()
        ch, far = wire.Channel.over(a), wire.Channel.over(b)
        try:
            ch.traces = True
            incoming = wire.new_trace()
            with wire.within(incoming):
                ch.send({"op": "decide", "req": 1, "decider": "d", "state": "", "questions": {}})
            got = far.read()["trace"]
            self.assertEqual(got["id"], incoming["id"])
            self.assertEqual(got["parent"], incoming["span"])
            self.assertNotEqual(got["span"], incoming["span"])
            self.assertTrue(wire.is_trace(got))
            ch.send({"op": "senders", "req": 2, "session": "s"})  # (outside any: a trace of its own)
            own = far.read()["trace"]
            self.assertNotEqual(own["id"], incoming["id"])
            self.assertIsNone(own["parent"])
            self.assertEqual(own["from"]["pid"], os.getpid())
        finally:
            ch.close()
            far.close()

    def test_untraced_host_is_sent_none(self):
        a, b = socket.socketpair()
        ch, far = wire.Channel.over(a), wire.Channel.over(b)
        try:
            ch.send({"op": "senders", "req": 1, "session": "s", "trace": wire.new_trace()})  # (its hello didn't say traces)
            self.assertNotIn("trace", far.read())
        finally:
            ch.close()
            far.close()

    def test_request_without_a_trace_works(self):
        self.assertIsNone(wire.refusal({"op": "attach", "req": 1, "session": "s"}))
        self.assertIsNone(wire.refusal({"op": "attach", "req": 1, "session": "s", "trace": wire.new_trace()}))
        host = _host(self.dir)
        conn = _conn(host)
        row = _refused(host, conn, {"op": "attach", "req": 2, "session": 5})
        self.assertIsNone(row["trace"])
        self.assertEqual(row["senders"][0]["app"], "?")


if __name__ == "__main__":
    unittest.main()
