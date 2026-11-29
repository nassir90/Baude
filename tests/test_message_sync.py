"""User messages sent during a hosted turn reach the other attached heads."""
import os
import sys
import unittest
import uuid
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib.serversessions import ServerSessions  # noqa: E402
from baudelib.toolnames import permission_title  # noqa: E402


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
    def test_permission_title_prefers_description(self):
        self.assertEqual(permission_title("Bash", {"description": "  Merge PR into main  ", "command": "git merge"}),
                         "Merge PR into main")
        self.assertEqual(permission_title("Bash", {"command": "git merge"}), "Bash")
        self.assertEqual(permission_title("Merge PR into main", {"CommandLine": "git merge",
                                                         "toolSummary": "Merge PR into main"}), "Merge PR into main")

    def test_listed_permission_uses_original_input(self):
        host = Host()
        chat = Chat([])
        chat.asks = {"ask1": {"request": {"input": {"description": "Merge PR into main",
                                                      "command": "git merge --long-original-command"}}}}
        chat.proc = host
        host.take_input(None, chat, {"type": "control_response", "response": {
            "subtype": "success", "request_id": "ask1", "response": {"behavior": "allow"}}})
        self.assertEqual(host.inputs[0]["response"]["response"]["updatedInput"]["command"],
                         "git merge --long-original-command")
        self.assertFalse(chat.asks)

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
