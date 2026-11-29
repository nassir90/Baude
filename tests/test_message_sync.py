"""User messages sent during a hosted turn reach the other attached heads."""
import os
import sys
import unittest
import uuid
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib.serversessions import ServerSessions  # noqa: E402


class Head:
    def __init__(self):
        self.messages = []

    def send(self, message):
        self.messages.append(message)


class Chat:
    id = "11111111-1111-4111-8111-111111111111"

    def __init__(self, heads):
        self.meta = {"model": "claude", "taken": []}
        self.live = set(heads)
        self.busy = True
        self.sent_at_turn = False
        self.queued = []

    def subscription_off(self):
        return False

    def kept(self):
        return False


class Host(ServerSessions):
    def __init__(self):
        self.inputs = []

    def saw(self, _chat):
        pass

    def ensure_proc(self, _chat):
        return self

    def bot_told(self, _chat, msg):
        return msg

    def send(self, msg):
        self.inputs.append(msg)

    def senders(self, _chat):
        return {}

    def save(self, _chat):
        pass

    def changed(self):
        pass


class MessageSyncTests(unittest.TestCase):
    def test_mid_turn_message_reaches_other_head_once(self):
        host, sender, other = Host(), Head(), Head()
        chat = Chat([sender, other])
        said = str(uuid.uuid4())
        msg = {"type": "user", "uuid": said, "message": {"role": "user", "content": "Check the build"}}
        with patch("baudelib.serversessions.desktopchats.refuse_or_resync"):
            host.take_input(sender, chat, msg)
            host.take_input(sender, chat, msg)  # a reconnect may resend the same uuid
        self.assertEqual(host.inputs, [msg])
        self.assertEqual(sender.messages, [])
        self.assertEqual(other.messages, [{"op": "claude", "session": chat.id, "msg": {
            "type": "_said", "uuid": said, "message": msg["message"]}}])


if __name__ == "__main__":
    unittest.main()
