"""The machine's disks and battery in telemetry (BaudeInternal#549), and Sample the Machine (#473): the machine alone
sampled each minute while telemetry's off, switched apart from it and kept."""
import json
import os
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import telemetry, wire  # noqa: E402


class Machine(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.t = telemetry.Telemetry(self.tmp.name, "h1")

    def tearDown(self):
        self.t.stop()
        self.tmp.cleanup()

    def test_a_sample_has_its_disk_and_battery(self):
        with mock.patch.object(telemetry, "_disk_bytes", side_effect=[(1000, 2000), (6000, 4000)]), \
                mock.patch.object(telemetry, "battery", return_value={"battery": 84, "battery_charging": True}):
            first = self.t.sample(now=100.0, procs=False)
            second = self.t.sample(now=105.0, procs=False)
        self.assertIsNone(first["disk_read"], "no sample before: no rate yet")
        self.assertEqual((second["disk_read"], second["disk_write"]), (1000, 400), "bytes a second since the last")
        self.assertEqual((second["battery"], second["battery_charging"]), (84, True))
        self.assertGreater(second["disk_total"], 0)
        self.assertGreater(second["disk_used"], 0)
        self.assertLessEqual(set(second), set(wire.DEFS["TelemetrySample"]["properties"]), "as the wire has a sample")

    def test_battery_read_as_this_machine_says_it(self):
        mac = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t84%; charging; 1:02 remaining present: true\n"
        with mock.patch.object(telemetry.sys, "platform", "darwin"), \
                mock.patch.object(telemetry.subprocess, "run", return_value=mock.Mock(stdout=mac)):
            self.assertEqual(telemetry.battery(), {"battery": 84, "battery_charging": True})
        with mock.patch.object(telemetry.sys, "platform", "darwin"), mock.patch.object(
                telemetry.subprocess, "run", return_value=mock.Mock(stdout=" -InternalBattery-0\t40%; discharging; 3:10 remaining\n")):
            self.assertEqual(telemetry.battery(), {"battery": 40, "battery_charging": False})
        with mock.patch.object(telemetry.sys, "platform", "darwin"), \
                mock.patch.object(telemetry.subprocess, "run", return_value=mock.Mock(stdout="Now drawing from 'AC Power'\n")):
            self.assertEqual(telemetry.battery(), {"battery": None, "battery_charging": None}, "a desktop: none")

    def test_sample_the_machine_apart_from_telemetry_and_kept(self):
        self.assertTrue(self.t.state()["machine"], "on unless switched off")
        self.t.set({"on": False})
        self.assertTrue(self.t.thread.is_alive(), "telemetry off: the machine alone still sampled")
        with mock.patch.object(telemetry, "MACHINE_S", 0.05):
            self.t.set({"machine": False})
            self.t.set({"machine": True})  # (its loop again, at the patched pace)
            time.sleep(0.4)
            rows = self.t.rows("metrics", time.time() - 60, time.time() + 1)
        self.assertTrue(rows and all("procs" not in r for r in rows), "the machine alone: no processes")
        self.t.set({"machine": False})
        time.sleep(0.15)
        self.assertFalse(self.t.thread.is_alive(), "both off: nothing sampled")
        with open(os.path.join(telemetry.folder(self.tmp.name), "state.json")) as f:
            kept = json.load(f)
        self.assertEqual((kept["on"], kept["machine"]), (False, False))
        self.assertFalse(telemetry.Telemetry(self.tmp.name, "h1").machine, "kept")


if __name__ == "__main__":
    unittest.main()
