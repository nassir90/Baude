"""Each chat of a Bot drives its own tab of the Bot's one browser (BaudeInternal#553): its tools' calls with no tabId
go to the tab it last used, not to whichever another chat brought to the front."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import emissiontools  # noqa: E402


class FakeMesh:
    """One browser shared by two chats: its tabs, the front one, and what each call asked."""

    def __init__(self):
        self.tabs, self.front, self.asked, self.n = [], None, [], 0

    def where(self, host):
        return {"via": "local"}

    def request(self, where, msg, timeout=30):
        call = dict(msg["call"])
        self.asked.append(call)
        op, tab = call["op"], call.get("tab")
        if op == "new_tab":
            self.n += 1
            self.tabs.append(f"t{self.n}")
            self.front = f"t{self.n}"
            return {"result": {"tab": self.front, "url": call.get("url", "")}}
        if op == "close_tab":
            self.tabs.remove(tab)
            self.front = self.tabs[-1] if self.tabs else None
            return {"result": {"tab": tab}}
        if tab and tab not in self.tabs:  # (as a host says it: the emission op's error)
            raise ValueError(f"no tab {tab}: tabs_context lists them")
        self.front = tab or self.front  # (an op on a tab brings it to the front, as Emission's do)
        return {"result": {"tab": self.front}}


def chat(mesh):
    b = emissiontools.Browser.__new__(emissiontools.Browser)
    import threading
    b.me, b.mesh, b.name, b.as_, b.tabs = "chat", mesh, "Juniper", {"id": "bot", "name": "Juniper"}, {}
    b.tabs_lock = threading.Lock()
    return b


class Tabs(unittest.TestCase):
    def test_each_chat_its_own_tab(self):
        mesh = FakeMesh()
        a, b = chat(mesh), chat(mesh)
        a.call("tabs_create", {"url": "https://staging.example"})
        b.call("tabs_create", {"url": "https://one-app.example"})  # (b's now in front)
        self.assertEqual(a.call("screenshot", {})["tabId"], "t1", "a's call: a's tab, not the front one")
        self.assertEqual(b.call("click", {"coordinate": [1, 2]})["tabId"], "t2")
        self.assertEqual(a.call("screenshot", {"tabId": "t2"})["tabId"], "t2", "named: as named")
        self.assertEqual(a.call("read_page", {})["tabId"], "t2", "the one it last used")

    def test_its_tab_closed_the_front_one_again(self):
        mesh = FakeMesh()
        a, b = chat(mesh), chat(mesh)
        a.call("tabs_create", {})
        b.call("tabs_create", {})
        b.call("tabs_close", {"tabId": "t1"})  # (a's, closed by another)
        self.assertEqual(a.call("screenshot", {})["tabId"], "t2")
        self.assertNotIn("error", a.call("screenshot", {}))
        a.call("tabs_close", {"tabId": "t2"})
        self.assertEqual(a.tabs, {}, "its own closed: forgotten")


    def test_a_run_s_tab_ids_apart_from_another_s(self):
        import emissiongtk
        self.assertTrue(emissiongtk.RUN.startswith("-") and len(emissiongtk.RUN) == 5)


if __name__ == "__main__":
    unittest.main()
