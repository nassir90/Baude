#!/usr/bin/env python3
"""A chat's own asks driven end to end on a host process of the run's own (its chat the fake claude's), no GTK: the
chat's model raises an ask with its chat's tools (mcp__chat__ask_user: a picture it made, given by its path, a form,
coloured buttons), a head subscribed hears it, fetches its picture, writes to the asking chat and presses a button;
the answer comes back into the chat as a message from the Inbox, its next turn. The model revises an ask, reads it,
withdraws one, waits on one it's answered meanwhile (told it there, not as a message too); the host started again on
the same state keeps a waiting ask waiting and answers it back into the chat; one whose chat is archived is stopped.
Nothing must blow up and the host must still answer.

    python3 tests/test_chat_asks.py
"""
import base64
import json
import os
import shlex
import sys
import tempfile
import threading
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)
TMP = os.path.realpath(tempfile.mkdtemp(prefix="baude-chat-asks-"))
for var, sub in (("HOME", "home"), ("XDG_DATA_HOME", "xdg-data"), ("XDG_CONFIG_HOME", "xdg-config"),
                 ("XDG_CACHE_HOME", "xdg-cache"), ("XDG_STATE_HOME", "xdg-state"), ("CLAUDE_CONFIG_DIR", "claude"),
                 ("BAUDE_LAUNCHERS", "Applications"), ("BAUDE_BINS", "bin")):
    os.environ[var] = os.path.join(TMP, sub)
    os.makedirs(os.environ[var], exist_ok=True)
os.environ["BAUDE_RUNTIME_DIR"] = tempfile.mkdtemp(prefix="bca-", dir="/tmp")
os.environ.update(BAUDE_SSH="false", BAUDE_MENU_BAR="0", BAUDE_UPDATE="0", BAUDE_GH="", FAKE_CLAUDE_SESSION_IDS="1",
                  FAKE_CLAUDE_LOG=os.path.join(TMP, "fake.log"),
                  FAKE_ANSWERS=json.dumps({"hello": "Hi.", "Inbox": "Noted."}))  # (turns that run no tools)
os.environ["PATH"] = os.pathsep.join(p for p in os.environ.get("PATH", "").split(os.pathsep)
                                     if not os.path.exists(os.path.join(p, "claude")))
FAKE = os.path.join(TMP, "fake-claude")
with open(FAKE, "w") as f:
    f.write(f'#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(os.path.join(HERE, "fake_claude.py"))} "$@"\n')
os.chmod(FAKE, 0o755)
os.environ["BAUDE_CLAUDE"] = FAKE

from baudelib import accounts, chattools, wire  # noqa: E402
from baudelib.server import Server  # noqa: E402

PNG = base64.b64decode(  # (a 2×1 picture)
    "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEUlEQVR4nGP4z8DwnwEIGAAa5gP9P6KpqQAAAABJRU5ErkJggg==")
FOLDER = os.path.join(TMP, "project")
os.makedirs(FOLDER)
with open(os.path.join(FOLDER, "chart.png"), "wb") as f:
    f.write(PNG)

ASK = {"title": "Which chart goes in the report?",
       "body": "### Orders per day\n\nI drew the week's orders two ways.\n\n![bars](chart.png)\n\n"
               "| Option | Looks |\n|---|---|\n| Bars | ![bars](chart.png) |\n| Line | (none yet) |",
       "buttons": [{"label": "Bars", "style": "primary", "picture": "chart.png"}, {"label": "Line", "style": "teal"},
                   "Neither"],
       "form": [{"name": "note", "type": "text", "label": "Note"},
                {"name": "weeks", "type": "number", "label": "Weeks shown", "default": 1}],
       "pictures": [{"name": "chart.png", "path": "chart.png"}]}


class Head:
    """A head on a host's socket: requests answered in turn, its events (inbox_changed) kept."""

    def __init__(self, path):
        self.ch, _ = wire.connect_local(path)
        self.req, self.events = 0, []

    def ask(self, msg, timeout=60):
        self.req += 1
        self.ch.sock.settimeout(timeout)
        self.ch.send({**msg, "req": self.req})
        while (r := self.ch.reply()) is not None:
            if r.get("req") == self.req:
                return r
            if r.get("op") == "inbox_changed":
                self.events.append(r)
        raise AssertionError(f"no answer to {msg['op']}")


def wait(cond, what, timeout=60):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if (got := cond()):
            return got
        time.sleep(0.2)
    raise AssertionError(f"timed out waiting for {what}")


def host(name):
    s = Server(state_dir=os.path.join(TMP, "servers", name), name=name, log=lambda t: print(f"  [host] {t}"),
               socket_path=os.path.join(os.environ["BAUDE_RUNTIME_DIR"], f"{name}.sock"))
    threading.Thread(target=s.serve_forever, daemon=True).start()
    return s


def say(head, sid, text):
    got = head.ask({"op": "input", "session": sid, "msg": {"type": "user", "uuid": str(uuid.uuid4()),
                                                            "message": {"role": "user", "content": text}}})
    assert got.get("op") != "error", got


def idle(srv, sid):
    wait(lambda: not srv.sessions[sid].busy, "the chat idle", 60)


def tool(head, srv, sid, name, args):
    """The chat's model calls one of its chat's tools (the fake's CHAT TOOL): what it gave."""
    mark = len(log())
    say(head, sid, f"CHAT TOOL {name} {json.dumps(args)}")
    line = wait(lambda: next((ln for ln in log()[mark:] if ln.startswith(f"CHAT TOOL {name} ")), None),
                f"{name} called")
    idle(srv, sid)
    said = line.split(" ", 3)[3]
    try:
        return json.loads(said)
    except ValueError:
        return {"error": said}


def log():
    try:
        with open(os.environ["FAKE_CLAUDE_LOG"]) as f:
            return f.read().splitlines()
    except OSError:
        return []


def told(mark, words):
    """A message the fake was sent since log line mark, holding words."""
    return next((ln for ln in log()[mark:] if words in ln and '"type": "user"' in ln), None)


def asks(head):
    return head.ask({"op": "inbox"})["asks"]


def stopped_wait(head, srv, sid, how):
    """The chat's model waits on an ask (wait_s); its turn's stopped meanwhile (how: its tools told the call's
    cancelled, or their process killed); then the person presses a button: the answer reaches the chat as a message."""
    body = f"Stopped ({how})?"
    args = {"body": body, "buttons": ["Yes", "No"], "wait_s": 120, **({"_fake": "kill"} if how == "kill" else {})}
    say(head, sid, f"CHAT TOOL ask_user {json.dumps(args)}")
    aid = wait(lambda: next((a["id"] for a in asks(head) if a["versions"][-1]["body"] == body), None), "the ask")
    wait(lambda: srv.inbox.waiters.get(aid), "the model waiting on it")
    if how == "cancelled":  # (written back to: the words answer it, as a button would; sent now, its turn stopped)
        mark = len(log())
        assert head.ask({"op": "inbox_say", "ask": aid, "text": "Please check the latest chart."})["op"] == "inbox_done"
        ask = srv.inbox.asks[aid]
        comment = ask["comments"][-1]
        assert comment["pending"] and ask["status"] == "answered" and ask["answer"]["button"] == -1, ask
        assert all(a["status"] == "answered" for a in asks(head) if a["id"] == aid), "answered in words: Dismissed"
        assert head.ask({"op": "inbox_send_now", "ask": aid, "comment": comment["id"]})["op"] == "inbox_done"
        idle(srv, sid)
        wait(lambda: not srv.inbox.waiters.get(aid), "its wait ended")
        wait(lambda: not srv.inbox.asks[aid].get("_tell"), "the words given its model (its wait's, or a message)")
        print(f"  stopped during a wait ({how}), written back to: answered in words, the words given it", flush=True)
        return
    else:
        with srv.lock:  # (as a head's Stop interrupts it)
            srv.sessions[sid].proc.send({"type": "control_request", "request_id": "int-" + how,
                                         "request": {"subtype": "interrupt"}})
    idle(srv, sid)
    wait(lambda: not srv.inbox.waiters.get(aid), "its wait ended")
    mark = len(log())
    assert head.ask({"op": "inbox_press", "ask": aid, "button": 1})["op"] == "inbox_done"
    wait(lambda: told(mark, aid), "the answer sent into the chat after the stop")
    idle(srv, sid)
    wait(lambda: not srv.inbox.asks[aid].get("_tell"), "the answer marked told")
    print(f"  stopped during a wait ({how}), then pressed: the message arrived", flush=True)


def main():
    alpha = host("alpha")
    head = Head(alpha.socket_path)
    assert head.ask({"op": "subscribe"})["op"] == "sessions"
    sid = head.ask({"op": "start", "prompt": "", "cwd": FOLDER, "draft": True})["session"]["id"]
    assert head.ask({"op": "rename", "session": sid, "title": "Weekly report"})["op"] != "error"
    say(head, sid, "hello")
    idle(alpha, sid)

    got = tool(head, alpha, sid, "ask_user", ASK)
    print(f"  ask_user: {got}", flush=True)
    aid = got["ask"]
    ask = next(a for a in asks(head) if a["id"] == aid)
    assert ask["run"] is None and ask["session"] == sid, ask
    print(f"  listed: from {ask['chat']} · {ask['versions'][-1]['title']} · "
          f"{[b['label'] for b in ask['versions'][-1]['buttons']]} · form {[f['name'] for f in ask['versions'][-1]['form']]}",
          flush=True)
    pic = head.ask({"op": "inbox_picture", "ask": aid, "version": 1, "name": "chart.png"})
    assert base64.b64decode(pic["data"]) == PNG, pic
    print(f"  picture: {pic['mime']}", flush=True)

    mark = len(log())
    assert head.ask({"op": "inbox_say", "ask": aid, "text": "Can the line one have dots?"})["op"] == "inbox_done"
    ask = alpha.inbox.asks[aid]
    comment = ask["comments"][-1]
    assert comment["text"] == "Can the line one have dots?", comment
    wait(lambda: not comment["pending"], "the words taken by the chat (delivered after the answer: #560)")
    assert ask["status"] == "answered" and ask["answer"]["text"] == "Can the line one have dots?", ask["answer"]
    assert all(a["status"] == "answered" for a in asks(head) if a["id"] == aid), "written back to: Dismissed"
    wait(lambda: told(mark, "Can the line one have dots?"), "the person's words in the chat")
    line = told(mark, "Can the line one have dots?")
    assert ASK["title"] in line and "I drew the week's orders two ways" not in line, \
        "its own ask named, not said again whole: it's in its conversation"
    assert "<baude-inbox" in line and "<wrote>" in line, "told as one block: its words, answered"
    idle(alpha, sid)
    print("  written in the box: sent the asking chat", flush=True)
    seen = len(log())  # (an image attached to what's written: the agent's sent it as a chat's are, #546)
    img = {"type": "image", "source": {"type": "base64", "media_type": "image/png",
                                       "data": base64.b64encode(PNG).decode()}}
    assert head.ask({"op": "inbox_say", "ask": aid, "text": "Like this one.", "attachments": [img]})["op"] == \
        "inbox_done"
    wait(lambda: any('"type": "image"' in ln for ln in log()[seen:] if "Like this one." in ln),
         "the words and the image given the chat")
    bad = head.ask({"op": "inbox_say", "ask": aid, "text": "x",
                    "attachments": [{"type": "text", "text": "not a picture"}]})
    assert bad["op"] == "error", bad
    idle(alpha, sid)
    print("  an image attached in the box: sent the asking chat with the words", flush=True)

    got = tool(head, alpha, sid, "revise_ask", {"ask": aid, "body": ASK["body"].replace("(none yet)", "dots")})
    print(f"  revise_ask: {got}", flush=True)
    assert got.get("version") == 2, got
    bad = head.ask({"op": "inbox_press", "ask": aid, "button": 0, "version": 1})
    print(f"  a press on version 1: {wire.said(bad)}", flush=True)

    mark = len(log())
    got = head.ask({"op": "inbox_press", "ask": aid, "button": 1, "version": 2, "values": {"note": "dots, please"}})
    assert got["op"] == "inbox_done", got
    line = wait(lambda: told(mark, aid), "the answer sent into the chat")
    print(f"  answer in the chat: {json.loads(line)['message']['content'][:160]!r}", flush=True)
    idle(alpha, sid)
    assert all(a["status"] == "answered" for a in asks(head) if a["id"] == aid)
    got = tool(head, alpha, sid, "read_ask", {"ask": aid})
    print(f"  read_ask: {got}", flush=True)
    assert got["status"] == "answered" and got["answer"]["label"] == "Line", got

    bot = head.ask({"op": "start", "prompt": "", "cwd": FOLDER, "draft": True})["session"]["id"]
    assert head.ask({"op": "bot", "session": bot, "bot": {"name": "Fern"}})["op"] != "error"
    got = tool(head, alpha, sid, "ask_user", {"body": "Which day?", "buttons": ["Monday", "Friday"]})
    routed = got["ask"]
    assert head.ask({"op": "inbox_route", "ask": routed, "bot": bot})["op"] == "inbox_done"
    print(f"  routed: sent to {next(a for a in asks(head) if a['id'] == routed)['sent_to_name']}", flush=True)
    mark = len(log())
    assert head.ask({"op": "inbox_press", "ask": routed, "button": 1, "as": bot})["op"] == "inbox_done"
    line = wait(lambda: next((ln for ln in log()[mark:] if routed in ln and 'baude-sender name=\\"Inbox' in ln), None),
                "the Bot's answer sent into the chat")
    print(f"  the Bot's answer in the chat: {json.loads(line)['message']['content'].split(chr(10), 2)[2]!r}", flush=True)
    idle(alpha, sid)

    got = tool(head, alpha, sid, "ask_user", {"body": "Archive the old reports?", "buttons": ["Yes", "No"]})
    mark = len(log())
    assert head.ask({"op": "inbox_dismiss", "ask": got["ask"]})["op"] == "inbox_done"
    assert alpha.inbox.asks[got["ask"]]["answer"]["dismissed"], "dismissed: answered, unanswered"
    line = wait(lambda: told(mark, "<dismissed>"), "its chat told it was dismissed")
    assert "raise it again" in line, line
    idle(alpha, sid)
    print("  dismissed: its chat told, and that it may raise it again", flush=True)

    got = tool(head, alpha, sid, "ask_user", {"body": "Rename the folder?", "buttons": ["Yes", "No"]})
    hushed = got["ask"]
    mark = len(log())
    assert head.ask({"op": "inbox_dismiss", "ask": hushed, "quiet": True})["op"] == "inbox_done"
    assert alpha.inbox.asks[hushed]["answer"]["quiet"], "dismissed quietly"
    assert any(a["id"] == hushed and a["status"] == "answered" for a in asks(head)), "out of the top: Dismissed"
    got = tool(head, alpha, sid, "read_ask", {"ask": hushed})
    assert got["status"] == "waiting" and not got.get("answer"), f"to its asker, still waiting: {got}"
    mark = len(log())
    time.sleep(1.5)
    assert not told(mark, hushed), "its chat never told"
    print("  dismissed quietly: its chat not told, the ask still waiting to it", flush=True)

    got = tool(head, alpha, sid, "ask_user", {"body": "Send the report now?", "buttons": ["Send", "Not yet"]})
    gone = got["ask"]
    got = tool(head, alpha, sid, "withdraw_ask", {"ask": gone})
    print(f"  withdraw_ask: {got}", flush=True)
    assert all(a["status"] == "withdrawn" for a in asks(head) if a["id"] == gone), "withdrawn: Dismissed"

    mark = len(log())
    other = Head(alpha.socket_path)

    def press_soon():
        aid2 = wait(lambda: next((a["id"] for a in asks(other) if a["versions"][-1]["body"] == "Quick one?"), None),
                    "the quick ask")
        time.sleep(0.5)
        other.ask({"op": "inbox_press", "ask": aid2, "button": 0})
    threading.Thread(target=press_soon, daemon=True).start()
    got = tool(head, alpha, sid, "ask_user", {"body": "Quick one?", "buttons": ["Yes", "No"], "wait_s": 30})
    print(f"  ask_user, waited: {got['status']} {got.get('answer', {}).get('label')}", flush=True)
    assert got["status"] == "answered", got
    time.sleep(2)
    assert not told(mark, got["ask"]), "a waited answer was sent as a message too"

    stopped_wait(head, alpha, sid, "cancelled")
    stopped_wait(head, alpha, sid, "kill")

    off = [False]
    real_disabled = accounts.disabled
    accounts.disabled = lambda key: off[0] or real_disabled(key)
    try:
        got = tool(head, alpha, sid, "ask_user", {"body": "Subscription off?", "buttons": ["Yes", "No"]})
        held = got["ask"]
        off[0] = True
        mark = len(log())
        assert head.ask({"op": "inbox_press", "ask": held, "button": 0})["op"] == "inbox_done"
        alpha.woken.set()
        time.sleep(3)
        assert alpha.inbox.asks[held].get("_tell") and not told(mark, held), "an answer lost with its subscription off"
        off[0] = False
        alpha.woken.set()
        wait(lambda: told(mark, held), "the answer sent once the subscription's on again")
        idle(alpha, sid)
        assert not alpha.inbox.asks[held].get("_tell")
        print("  subscription off, then pressed: delivered once it was on again", flush=True)

        got = tool(head, alpha, sid, "ask_user", {"body": "Revised before told?", "buttons": ["Yes", "No"]})
        again = got["ask"]
        off[0] = True
        mark = len(log())
        assert head.ask({"op": "inbox_press", "ask": again, "button": 1})["op"] == "inbox_done"
        revised = chattools.Chat(sid, alpha.socket_path).revise_ask({"ask": again, "body": "Revised before told? Now."})
        print(f"  revise of an undelivered answered ask: {revised}", flush=True)
        assert revised["version"] == 2 and revised["answered"]["label"] == "No", revised
        assert not alpha.inbox.asks[again].get("_tell")
        off[0] = False
        alpha.woken.set()
        time.sleep(3)
        assert not told(mark, again), "an answer given in the revise's reply sent as well"
    finally:
        accounts.disabled = real_disabled

    began = time.monotonic()
    fifo = os.path.join(TMP, "pic.fifo")
    os.mkfifo(fifo)
    for path in ("/dev/zero", fifo, FOLDER):
        try:
            chattools._picture({"name": "z.png", "path": path}, lambda: FOLDER)
            raise AssertionError(f"{path} taken as a picture")
        except ValueError as e:
            print(f"  picture {os.path.basename(path)}: {e}", flush=True)
    assert time.monotonic() - began < 5, "a picture path hung"

    got = tool(head, alpha, sid, "ask_user", {"title": "Ship it on Monday?", "body": "### Monday?\n\nOr Tuesday.",
                                              "buttons": [{"label": "Monday", "style": "green"}, "Tuesday"]})
    kept = got["ask"]
    alpha.shutdown()
    time.sleep(1)
    alpha = host("alpha")
    head = Head(alpha.socket_path)
    assert head.ask({"op": "subscribe"})["op"] == "sessions"
    now = next((a for a in asks(head) if a["id"] == kept), None)
    print(f"  after a restart: {now and now['status']}", flush=True)
    assert now and now["status"] == "waiting", now
    mark = len(log())
    assert head.ask({"op": "inbox_press", "ask": kept, "button": 0})["op"] == "inbox_done"
    wait(lambda: told(mark, kept), "the answer sent into the chat after the restart")
    idle(alpha, sid)
    print("  answered after the restart: sent the chat", flush=True)

    got = tool(head, alpha, sid, "ask_user", {"body": "Left open", "buttons": ["OK"]})
    left = got["ask"]
    assert head.ask({"op": "archive", "session": sid})["op"] != "error"
    stopped = wait(lambda: next((a for a in asks(head) if a["id"] == left and a["status"] == "stopped"), None),
                   "the ask stopped")
    print(f"  chat archived: its ask {stopped['status']}", flush=True)
    assert head.ask({"op": "inbox_remove", "ask": left})["op"] == "inbox_done"
    print(f"  events heard: {len(head.events)}", flush=True)
    assert head.ask({"op": "subscribe"})["op"] == "sessions"
    alpha.shutdown()
    print("ok", flush=True)


if __name__ == "__main__":
    main()
