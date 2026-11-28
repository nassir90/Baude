"""A hosted terminal's output, replayed to one attaching (baudelib/hostterminal.py)."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib.hostterminal import unasked  # noqa: E402


class ReplayTests(unittest.TestCase):
    def test_questions_to_the_terminal_not_replayed(self):
        """What its program asked the terminal (its version, device attributes, cursor's place, colours) isn't in
        what's replayed, so the terminal attaching doesn't answer it again into what's typed: "❯ >|VTE(8401)"
        (BaudeInternal#248). What's drawn is kept, colours and all."""
        drawn = b"\x1b[1;32m\xe2\x9d\xaf\x1b[0m ls\r\nREADME.md\r\n"
        asked = (b"\x1b[>0q", b"\x1b[c", b"\x1b[>c", b"\x1b[6n", b"\x1b[?2026$p", b"\x1b[18t",
                 b"\x1b]11;?\x1b\\", b"\x1b]10;?\x07", b"\x1bP+q544e\x1b\\")
        for q in asked:
            self.assertEqual(unasked(drawn[:10] + q + drawn[10:]), drawn, q)


if __name__ == "__main__":
    unittest.main()
