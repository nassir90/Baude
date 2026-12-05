"""The Inbox's scenes (schema/ui/Inbox.page.json, InboxAsk.page.json): lab-mac's Bots' tasks' asks of a person, put on
its host's Inbox as a task's script raises them (baudelib/inbox.py: the pictures kept, every head told), drawn in the
row over Search sessions, the Inbox's tab, and an ask's tab: opened, Route to… open, a model's answer to confirm,
History, and one whose task went away; and a chat's own ask, raised by its model with its chat's tool (the fake claude's
CHAT TOOL ask_user), opened, stopped, and answered back into that chat. Fixture pictures only (tests/inbox_fixture.py)."""
import base64
import json
import os
import shutil
import time
import uuid

import test_baude as T  # noqa: E402
from scenelib import SIDEBAR, scene  # noqa: E402
import scenes_panels as P  # noqa: E402
import inbox_fixture  # noqa: E402
import inboxview  # noqa: E402

SIZE = (1210 + SIDEBAR, 860)
_FIX = []


def fix():
    if not _FIX:
        _FIX.append(inbox_fixture.make(os.path.join(T.TMP, "inbox-fixture")))
    return _FIX[0]


ASKS = {
    "limit": dict(
        bot="Juniper", task="Budget guard", title="Work is at 100%: bill extra usage?", ago=3 * 3600,
        buttons=[("Continue on overage", "orange"), ("Switch these chats to Home", "primary"),
                 ("Switch these chats to Team", "blue"), ("Pause until Work resets on Friday", "slate"),
                 ("Keep the tokenizer chat on overage, pause the rest", "purple"), ("Stop all three chats", "red")],
        form=[{"name": "cap", "type": "number", "label": "Spend cap (£)", "default": 20},
              {"name": "notify", "type": "bool", "label": "Notify me", "default": True}],
        pictures=["meter-work.png", "meter-home.png", "meter-team.png"],
        body="""### Work is at 100% and would bill extra usage

Work's weekly limit ran out at 09:12. Three chats are running on it; they stop at their next message unless you choose.

| Subscription | Used this week | | Resets |
|---|---|---|---|
| Work | **100%** | ![Work, 100%](meter-work.png) | Fri 06:00 (in 21 h) |
| Home | 41% | ![Home, 41%](meter-home.png) | Mon 06:00 |
| Team | 17% | ![Team, 17%](meter-team.png) | Mon 06:00 |

| Chat | Bot | Model |
|---|---|---|
| Speed up the tokenizer's hot loop | Juniper | Opus 5.5 |
| Translate docs | Fern | Sonnet 5.5 |
| Update dependencies | Fern | Sonnet 5.5 |
"""),
    "logo": dict(
        bot="Fern", task="Kestrel logo", title="Kestrel logo: which direction?", ago=60,
        buttons=[("A · Badge with the bird", None, "logo-a.png"), ("B · Bean and wordmark", None, "logo-b.png"),
                 ("C · App-style monogram", None, "logo-c.png"), ("None, try again", None)],
        pictures=["logo-a.png", "logo-b.png", "logo-c.png"],
        body="""### Which logo?

Three directions for Kestrel Coffee's new sign and cups. Pick one and I'll make the full set (cup, sign, favicon).
"""),
    "review": dict(
        bot="Fern", task="Review pull requests", title="Review #128: Add an orders chart", ago=1200,
        versions=["### #128 Add an orders chart to the dashboard\n\nReplaces the Recent orders list on Overview with "
                  "a bar chart of orders per day.\n\n![overview, after](dash-before.png)\n"],
        buttons=[("Merge", "green"), ("Ask Bot to fix", None), ("Close", "red")],
        pictures=["dash-after.png", "dash-before.png"],
        body="""### #128 Add an orders chart to the dashboard

Replaces the Recent orders list on Overview with a bar chart of orders per day, and moves the list to Orders. **v2** fixes the empty-week case from v1. +214 −61 in 7 files.

![overview, after](dash-after.png)

One test still fails:

| Test | Result |
|---|---|
| chart renders 7 days | ✓ passed |
| chart with no orders | ✓ passed |
| **chart in a time zone east of UTC** | **✗ failed**: Sunday counted twice |
| overview loads under 300 ms | ✓ passed (212 ms) |
"""),
    "deploy": dict(
        bot="Juniper", task="Deploy site", title="Deploy site: deploy 2.5 to production?", ago=4 * 3600,
        buttons=[("Approve", "primary"), ("Deny", "red")], pictures=["tea-after.png"],
        body="""### Deploy site to prod?

Staging has run **2.5** since 08:10 with no errors. This is its home page:

![home, staging](tea-after.png)

Approve to put it on production; deny to keep 2.4 there. Changed routes:
- `/` new hero and product cards
- `/subscriptions` new page
- `/about` moved to `/journal/about`
- `/cart` free delivery over £30
"""),
    "digest": dict(
        bot="Juniper", task="Morning digest", title="Morning digest, Thursday", ago=3.5 * 3600,
        buttons=[("Rerun failed", "primary"), ("Snooze to 13:00", "yellow"), ("Dismiss", None)],
        pictures=["week.png", "use-work.png", "use-home.png", "use-team.png"],
        body="""### Morning digest, Thursday

Work ran out this morning; Home and Team have plenty left.

![used this week](week.png)

| Subscription | Used this week | Resets | Last 7 days |
|---|---|---|---|
| Work | **100%** | Fri 06:00 | ![Work, last 7 days](use-work.png) |
| Home | 41% | Mon 06:00 | ![Home, last 7 days](use-home.png) |
| Team | 17% | Mon 06:00 | ![Team, last 7 days](use-team.png) |
"""),
    "screens": dict(
        bot="Fern", task="Store listing", title="Kestrel app: store screenshots ready?", ago=1800,
        buttons=[("Upload these", "primary"), ("Redo them", None)],
        pictures=["app-1.png", "app-2.png", "app-3.png", "app-4.png", "app-5.png"],
        body="""### Store screenshots ready?

Five screens for the Kestrel Coffee app's store listing, at the phone's size.

![Menu](app-1.png)

![Your cup](app-2.png)

![Rewards](app-3.png)

![Shops](app-4.png)

![Account](app-5.png)

Upload them to replace the listing's screenshots, or have me redo them.
"""),
    "tour": dict(
        bot="Fern", task="Store listing", title="Kestrel app: walkthrough video for the listing?", ago=900,
        buttons=[("Lead with the video", None, "app-tour.mp4"), ("Lead with the screenshot", None, "app-1.png"),
                 ("Redo both", None)],
        pictures=["app-1.png", "app-tour.mp4"],
        body="""### Walkthrough for the store listing

The Menu screen, and a short recording of it scrolling, at the phone's size.

![Menu](app-1.png)

![Menu, scrolling](app-tour.mp4)

Which one leads the listing?
"""),
}
ORDER = ("logo", "review", "limit", "digest", "deploy")


def put(win, keys=ORDER, stopped=(), proposal=None):
    """lab-mac's Inbox given these asks, as their tasks raise them (and stopped: those whose run went), each head
    told; taken off again as the window goes. Waits till the window's host has them all."""
    server = P.NET["lab"][0]
    ib, folder, made = server.inbox, fix(), []
    for key in keys:
        a = ASKS[key]
        pics = [{"name": n, "data": base64.b64encode(open(os.path.join(folder, n), "rb").read()).decode()}
                for n in a["pictures"]]
        buttons = [{"label": b[0], **({"style": b[1]} if b[1] else {}), **({"picture": b[2]} if len(b) > 2 else {})}
                   for b in a["buttons"]]
        versions = []
        for i, body in enumerate([*a.get("versions", ()), a["body"]]):
            v = ib.version({"title": a["title"], "body": body, "pictures": pics, "buttons": buttons,
                            "form": a.get("form") or []})
            v["at"] = time.time() - a["ago"] + i * 600 - 600 * (len(a.get("versions", ())))
            versions.append(v)
        sid = P.NET["ids"][next(p for p, n in P.BOTS.items() if n == a["bot"])]
        ask = {"id": f"scene{key}", "session": sid, "bot": a["bot"], "task": f"task{key}", "task_name": a["task"],
               "run": f"run{key}", "at": versions[0]["at"], "status": "stopped" if key in stopped else "waiting",
               "versions": versions, "proposal": (proposal or {}).get(key), "sent_to": None, "sent_to_name": None,
               "answer": None}
        with ib.lock:
            ib.asks[ask["id"]] = ask
        made.append(ask)
        ib.tell(ask)

    def gone(*_):
        for ask in made:
            with ib.lock:
                ib.asks.pop(ask["id"], None)
            ib.tell(ask, removed=True)
    win.connect("unrealize", gone)
    r = P.NET["lab"][1]
    T.wait_for(lambda: all(f"scene{k}" in r.inbox for k in keys), "the asks heard", 20)
    T.pump(0.5)


def base(app, keys=ORDER, **kw):
    win = P.network_window(app, None)
    P.lab_bots(win)
    jun = P.NET["ids"]["Write the release notes for 2.4"]
    win.sidebar.on_activate(win.sidebar.list, P.session_row(win, jun))
    T.wait_for(lambda: win.session_id == jun, "Juniper open")
    put(win, keys, **kw)
    return win


def pictures(win):
    T.pump(1.5)


def tall(win, page, col):
    win.tall = (page, col)


@scene("inbox-row", "The Inbox row over Search sessions: how many asks wait, and the waiting dot", size=SIZE)
def _(app):
    win = base(app)
    T.pump(0.5)
    return win


@scene("inbox-list", "The Inbox: each ask a card cut a few lines down with Show more, its form and buttons shown; "
                     "then Pending requests and Running", size=SIZE)
def _(app):
    win = base(app)
    page = win.open_inbox()
    pictures(win)
    tall(win, page, page.col)
    return win


def dismiss(page, opened):
    """Three asks of the Inbox dismissed, on three days, its Dismissed folded or opened."""
    host = P.NET["lab"][1]
    now = time.time()
    for (key, a), ago in zip(list(host.inbox.items())[1:4], (60, 86400 + 60, 3 * 86400 + 60)):
        host.inbox[key] = {**a, "status": "answered", "at": now - ago,
                           "answer": {"button": -2, "label": "", "values": {}, "dismissed": True, "at": now}}
    if opened != page.dismissed_open:
        page.toggle_dismissed()
    page.refresh()
    T.pump(0.3)
    adj = page.get_vadjustment()  # (to its foot: Dismissed in sight, under the asks)
    adj.set_value(adj.get_upper())


@scene("inbox-dismissed", "The Inbox's Dismissed folded, as it is till it's opened", size=SIZE)
def _(app):
    win = base(app)
    page = win.open_inbox()
    pictures(win)
    tall(win, page, page.col)
    dismiss(page, False)
    return win


@scene("inbox-dismissed-open", "The Inbox's Dismissed opened: a heading for each day its asks came, as the sidebar's", size=SIZE)
def _(app):
    win = base(app)
    page = win.open_inbox()
    pictures(win)
    tall(win, page, page.col)
    dismiss(page, True)
    return win


@scene("inbox-markdown-bubble", "A dismissed ask's written answer as a Markdown bubble", size=SIZE)
def _(app):
    win = base(app)
    page = win.open_inbox()
    pictures(win)
    tall(win, page, page.col)
    dismiss(page, True)
    host = P.NET["lab"][1]
    key = list(host.inbox)[1]
    ask = host.inbox[key]
    host.inbox[key] = {**ask, "answer": {**ask["answer"], "text": "**Reviewed** the changes:\n- Added a chart\n- Fixed the empty week"}}
    page.refresh()
    T.pump(0.3)
    page.get_vadjustment().set_value(page.get_vadjustment().get_upper())
    return win


@scene("inbox-stopped", "The Inbox with an ask whose task went away: struck through, Not answered — the task stopped, "
                        "its buttons off", size=SIZE)
def _(app):
    win = base(app, stopped=("deploy",))
    page = win.open_inbox()
    pictures(win)
    tall(win, page, page.col)
    return win


def opened(app, key, whole=True, **kw):
    win = base(app, **kw)
    win.open_inbox()
    page = win.open_ask(P.NET["lab"][1].key, f"scene{key}")
    pictures(win)
    if whole:
        tall(win, page.scroll, page.view)
    return win, page


def at_foot(page):
    """Its page scrolled to its foot: its buttons in sight."""
    adj = page.scroll.get_vadjustment()
    adj.set_value(adj.get_upper() - adj.get_page_size())
    T.pump(0.5)


@scene("inbox-ask", "An ask opened in its own tab: a deploy to approve, its picture as wide as the text", size=SIZE)
def _(app):
    return opened(app, "deploy")[0]


@scene("inbox-ask-logo", "An ask with picture buttons", size=SIZE)
def _(app):
    return opened(app, "logo")[0]


@scene("inbox-ask-limit", "An ask with a form and six coloured buttons wrapping as whole buttons", size=SIZE)
def _(app):
    return opened(app, "limit")[0]


@scene("inbox-ask-history", "An ask's ⋯ → History: its versions and when each came", size=SIZE)
def _(app):
    win, page = opened(app, "review", whole=False)
    page.view.more.popup()
    T.pump(0.8)
    win.keep = page.view.more.get_popover()
    return win


@scene("inbox-ask-route", "Forward…: every Bot in the mesh, searched for, a message with it (BaudeInternal#436)", size=SIZE)
def _(app):
    win, page = opened(app, "deploy", whole=False)
    at_foot(page)
    page.view.route.popup()
    T.pump(0.8)
    win.keep = page.view.route.get_popover()
    return win


@scene("inbox-ask-proposal", "A model's answer for the person to confirm: its button, its reason, the form filled",
       size=SIZE)
def _(app):
    win, _page = opened(app, "limit", proposal={"limit": {
        "model": "opus", "name": "Opus 5.5", "status": "ready", "button": 3, "values": {"cap": 0, "notify": True},
        "text": "Work resets on Friday and nothing running is urgent; Home and Team are kept for the week."}})
    return win


@scene("inbox-ask-stopped", "An ask whose task went away, opened: struck through, greyed, its buttons off", size=SIZE)
def _(app):
    return opened(app, "deploy", stopped=("deploy",))[0]


def viewed(app, key, step=0):
    """The ask's first picture button's picture clicked open in the large view, then stepped on (→) step times."""
    win, page = opened(app, key, whole=False)
    at_foot(page)
    pic = next(w for w in T.walk(page.view) if getattr(w, "image_actions", None) is not None
               and isinstance(w, inboxview.PicturePart))
    pic.image_actions.view()
    T.pump(0.5)
    for _ in range(step):
        win.lightbox.step(1)
        T.pump(0.5)
    return win


@scene("inbox-ask-tour", "An ask with a portrait video in its body and on a picture button, playing", size=SIZE)
def _(app):
    return opened(app, "tour", keys=("tour",))[0]


def tour_viewed(app, step=0):
    """The tour ask's body picture clicked open in the large view, then stepped on (→) step times: its video next."""
    win, page = opened(app, "tour", whole=False, keys=("tour",))
    pic = next(w for w in T.walk(page.view) if getattr(w, "image_actions", None) is not None)
    pic.image_actions.view()
    T.pump(0.5)
    for _ in range(step):
        win.lightbox.step(1)
        T.pump(0.8)
    return win


@scene("inbox-ask-tour-viewer-video", "The large view stepped from an ask's picture on to its video, playing there",
       size=SIZE)
def _(app):
    return tour_viewed(app, 1)


@scene("inbox-ask-logo-viewer", "A picture button's picture clicked: the large view chat pictures open in", size=SIZE)
def _(app):
    return viewed(app, "logo")


@scene("inbox-ask-logo-viewer-next", "The large view stepped on to the ask's next picture", size=SIZE)
def _(app):
    return viewed(app, "logo", 1)


CHAT = "Speed up the tokenizer's hot loop"  # (lab-mac's chat, not a Bot, whose model asks with its own tools)
CHAT_ASK = {
    "title": "Tokenizer: keep the merge rewrite?",
    "body": """### The hot loop is 2.4× faster

I rewrote byte-pair merging to work on one flat array instead of a list of strings, and split on whitespace with a
lookup table. Every test passes; this is 1 GB of the docs corpus, before and after:

![seconds per stage](timings.png)

| Stage | Before | After |
|---|---|---|
| split on whitespace | 3.6 s | **1.1 s** |
| merge byte pairs | 6.8 s | **2.4 s** |
| map to ids | 1.7 s | **0.6 s** |
""",
    "buttons": [{"label": "Keep it and open a pull request", "style": "green"},
                {"label": "Try a SIMD split too", "style": "blue"}, {"label": "Revert", "style": "red"}],
    "form": [{"name": "branch", "type": "text", "label": "Branch", "default": "tokenizer-flat-merge"},
             {"name": "bench", "type": "bool", "label": "Run the full benchmark first", "default": True}],
    "pictures": [{"name": "timings.png", "path": "bench/timings.png"}]}


def chat_ask(win):
    """The tokenizer chat's model asks the person with its chat's tool (the fake claude's CHAT TOOL ask_user: its
    pictures files it made in its folder); the ask taken off again as the window goes. Its id."""
    server, r = P.NET["lab"]
    sid, folder = P.NET["ids"][CHAT], P.NET["folders"][0]
    os.makedirs(os.path.join(folder, "bench"), exist_ok=True)
    shutil.copy(os.path.join(fix(), "timings.png"), os.path.join(folder, "bench", "timings.png"))
    have = set(r.inbox)
    with server.lock:
        server.take_input(None, server.sessions[sid], {"type": "user", "uuid": str(uuid.uuid4()), "message": {
            "role": "user", "content": "CHAT TOOL ask_user " + json.dumps(CHAT_ASK)}})
    new = lambda: next((a for a in r.inbox if a not in have and not r.inbox[a].get("run")), None)  # noqa: E731
    T.wait_for(new, "the chat's ask heard", 30)
    aid = new()
    T.wait_for(lambda: server.sessions[sid].state() == "idle", "its turn over", 30)

    def gone(*_):
        ib = server.inbox
        with ib.lock:
            ask = ib.asks.pop(aid, None)
        if ask is not None:
            ib.tell(ask, removed=True)
    win.connect("unrealize", gone)
    T.pump(0.5)
    return aid


@scene("inbox-chat-list", "The Inbox with an ask a chat's model raised with its own tool, no task: from the chat",
       size=SIZE)
def _(app):
    win = base(app)
    chat_ask(win)
    page = win.open_inbox()
    pictures(win)
    tall(win, page, page.col)
    return win


def chat_opened(app, stop=False):
    win = base(app, keys=())
    aid = chat_ask(win)
    if stop:
        P.NET["lab"][0].inbox.chat_gone(P.NET["ids"][CHAT])
        T.wait_for(lambda: P.NET["lab"][1].inbox[aid]["status"] == "stopped", "the ask stopped")
    win.open_inbox()
    page = win.open_ask(P.NET["lab"][1].key, aid)
    pictures(win)
    tall(win, page.scroll, page.view)
    return win, aid


@scene("inbox-chat-ask", "A chat's own ask opened: from the chat, its pictures, form and buttons; the box writes to "
                         "that chat", size=SIZE)
def _(app):
    return chat_opened(app)[0]


@scene("inbox-chat-ask-thread", "A chat's own ask with its thread: what the person asked under it, and the chat's "
                                "reply as a normal thread's message (reply_ask: its name over its text, no bubble), "
                                "the ask waiting on their press again (BaudeInternal#478)", size=SIZE)
def _(app):
    win = base(app, keys=())
    aid = chat_ask(win)
    ib = P.NET["lab"][0].inbox
    with ib.lock:
        ask, now = ib.asks[aid], time.time()
        ask.setdefault("comments", []).extend([
            {"id": "q1", "text": "Does the flat array keep the merges' order when two pairs tie?", "at": now,
             "pending": False},
            {"id": "r1", "by": CHAT, "at": now + 1, "pending": False,
             "text": "Yes: ties go to the lower id, as before. `test_merge_ties` covers it, and the ids match the old "
                     "tokenizer's on the whole corpus."}])
    ib.tell(ask)
    win.open_inbox()
    page = win.open_ask(P.NET["lab"][1].key, aid)
    pictures(win)
    tall(win, page.scroll, page.view)
    T.pump(0.5)
    return win


@scene("inbox-chat-stopped", "A chat's own ask whose chat was archived: struck through, its buttons off", size=SIZE)
def _(app):
    return chat_opened(app, stop=True)[0]


@scene("inbox-chat-answered", "A chat's own ask answered: the button and the form's values come into that chat as a "
                              "message from the Inbox, its next turn", size=SIZE)
def _(app):
    win = base(app, keys=())
    aid = chat_ask(win)
    server, r = P.NET["lab"]
    sid = P.NET["ids"][CHAT]
    r.request({"op": "inbox_press", "ask": aid, "button": 0, "values": {"branch": "tokenizer-flat-merge",
                                                                        "bench": True}})
    T.wait_for(lambda: server.inbox.asks.get(aid, {}).get("status") == "answered" and
               not server.inbox.asks[aid].get("_tell"), "the answer sent the chat", 30)
    T.wait_for(lambda: server.sessions[sid].state() == "idle", "its turn over", 30)
    win.sidebar.on_activate(win.sidebar.list, P.session_row(win, sid))
    T.wait_for(lambda: win.session_id == sid, "the chat open")
    T.pump(2)
    return win


AGY_SCRIPT = ("for i in 1 2 3; do\n  echo \"step $i: checking that the upload retries back off before the next attempt\"\n"
              "  sleep 1\ndone\ngit status --short && git diff --stat")


@scene("inbox-pending-antigravity", "The Inbox's Pending requests: a chat whose call asks by its ACP title, a whole "
                                    "multi-line script, as Antigravity names one", size=SIZE)
def _(app):
    win = base(app, keys=("review",))
    server = P.NET["lab"][0]
    with server.lock:
        sid = P.NET["ids"]["Write the release notes for 2.4"]
        s = server.sessions[sid]
        s.asks["perm-agy"] = {"request": {"subtype": "can_use_tool", "tool_name": AGY_SCRIPT,
                                          "input": {"CommandLine": AGY_SCRIPT, "toolSummary": "Step through the retry checks"}}}
        server.changed()

    def gone(*_):
        with server.lock:
            s.asks.pop("perm-agy", None)
            server.changed()
    win.connect("unrealize", gone)
    from sessionlist import network
    T.wait_for(lambda: any(x.get("asks") for x in network().sessions()), "the ask listed", 20)
    page = win.open_inbox()
    T.pump(1.5)
    tall(win, page, page.col)
    return win


@scene("inbox-running", "The Inbox's Running: each chat at a turn with its model and host, what it's doing under it "
                       "(its latest tool calls, the older dimmed) and what it looks at (its browser's page, its "
                       "terminal: #492), a Bot's task's run under it, and the hosts "
                       "filter beside the heading", size=SIZE)
def _(app):
    win = base(app, keys=())
    server = P.NET["lab"][0]
    bot = server.sessions[P.NET["ids"]["Write the release notes for 2.4"]]
    busy = server.sessions[P.NET["ids"]["Speed up the tokenizer's hot loop"]]
    with server.lock:
        was = busy.busy
        busy.busy = True
        busy.doing = [{"text": "Ran cargo bench --bench tokenize", "at": time.time() - 20},
                      {"text": "Edit fast.rs", "at": time.time()}]
        busy.turn_began = time.time() - 60
        busy.peeks = {"browser": {"at": time.time()}, "terminal": {"at": time.time(), "id": "1.1"}}
        with open(os.path.join(fix(), "tea-after.png"), "rb") as f:  # (its browser's page and its terminal, as
            page = base64.b64encode(f.read()).decode()                # peek finds them: #492)
        server.peek = lambda _peeks, _browser: {"browser": {"jpeg": page, "w": 240, "h": 150}, "terminal": [
            "$ cargo bench --bench tokenize", "tokenize  time: [2.12 s 2.14 s 2.17 s]",
            "          change: -29.1% (p = 0.00 < 0.05)"]}
        server.tasks.running["run-scene"] = {"sid": bot.id, "task": "t-scene", "name": "Nightly deploy check",
                                             "proc": None, "token": "x", "stop": None, "started": time.time()}
        server.changed()

    def gone(*_):
        with server.lock:
            busy.busy, busy.doing, busy.peeks = was, [], {}
            del server.peek
            server.tasks.running.pop("run-scene", None)
            server.changed()
    win.connect("unrealize", gone)
    T.wait_for(lambda: any(s.get("task_runs") for s in inboxview.network().sessions()), "the run listed", 20)
    page = win.open_inbox()
    T.pump(1)
    tall(win, page, page.col)
    return win


@scene("inbox-waiting", "The Inbox's titled permission and a chat cut short by a restart", size=SIZE)
def _(app):
    win = base(app, keys=())
    server = P.NET["lab"][0]
    with server.lock:
        permission = server.sessions[P.NET["ids"]["Write the release notes for 2.4"]]
        cut = server.sessions[P.NET["ids"]["List the files in the build folder"]]
        old_asks = dict(cut.asks)
        cut.asks.clear()
        permission.asks["perm-inbox"] = {"request": {"subtype": "can_use_tool", "tool_name": "Bash",
                                                        "input": {"description": "Merge PR into main",
                                                                  "command": "git merge --ff-only"}}}
        cut.meta["cut"] = time.time()
        server.changed()

    def gone(*_):
        with server.lock:
            permission.asks.pop("perm-inbox", None)
            cut.meta.pop("cut", None)
            cut.asks.update(old_asks)
            server.changed()
    win.connect("unrealize", gone)
    T.wait_for(lambda: any(s.get("cut") for s in inboxview.network().sessions()), "cut listed", 20)
    page = win.open_inbox()
    T.pump(1)
    tall(win, page, page.col)
    return win


def previews(app, keys, opened=False):
    """The Inbox's list of just these asks: cut, a taste of each one's pictures by its Show more (opened: Show more
    pressed on each)."""
    win = base(app, keys)
    page = win.open_inbox()
    pictures(win)
    for card in page.cards.values():
        if opened and hasattr(card.view, "set_opened"):
            card.view.set_opened(True)
    pictures(win)
    tall(win, page, page.col)
    return win


for _key in ("digest", "screens", "logo"):
    for _how, _kw in (("", {}), ("-opened", {"opened": True})):
        scene(f"inbox-previews-{_key}{_how}", f"The {_key} ask in the Inbox's list, "
              + ("Show more pressed" if _how else "cut, a taste of its pictures"), size=SIZE)(
            lambda app, k=_key, kw=_kw: previews(app, (k,), **kw))



@scene("inbox-pending-finished", "Pending: a chat whose last turn ended unseen, with its blue dot at the right (gone "
                                 "once it's opened and read), under a permission waiting", size=SIZE)
def _(app):
    import baudelib.client
    win = base(app, keys=("logo",))
    sid = P.NET["ids"]["Write the release notes for 2.4"]
    was = baudelib.client.unseen
    unseen = lambda s: s.get("id") == sid or was(s)  # noqa: E731  (its turn's end not seen on any head yet)
    baudelib.client.unseen = unseen
    if hasattr(inboxview, "turn_unseen"):
        inboxview.turn_unseen = unseen
    win.connect("unrealize", lambda *_: (setattr(baudelib.client, "unseen", was),
                                         hasattr(inboxview, "turn_unseen") and setattr(inboxview, "turn_unseen", was)))
    win.open_inbox()
    T.pump(1.5)
    return win


@scene("inbox-warnings", "Warnings over Pending: subscriptions at 95% or more of a limit, with how many chats are on "
                         "each and Dismiss; a new one said in a toast too", size=SIZE)
def _(app):
    import time
    from sessionlist import network
    win = base(app, keys=("logo",))
    r = next(r for r in network().remotes() if getattr(r, "state", None) == "alive")
    r.info = {**(r.info or {}), "usage_alerts": [
        {"key": "acct-work", "provider": "claude", "name": "Work", "window": "seven_day", "percent": 95,
         "resets": time.time() + 3 * 86400, "chats": 2},
        {"key": "acct-team", "provider": "claude", "name": "Team", "window": "five_hour", "percent": 97,
         "resets": time.time() + 3600, "chats": 1}]}
    win.open_inbox()
    T.pump(1.5)
    return win


def ask_reply(app, replying):
    """A chat's own ask in it, Reply at its top right; replying: pressed, the box says so over it, quietly (#499)."""
    from test_baude import Gtk
    win = base(app, keys=())
    chat_ask(win)
    sid = P.NET["ids"][CHAT]
    win.sidebar.on_activate(win.sidebar.list, P.session_row(win, sid))
    T.wait_for(lambda: win.session_id == sid, "the chat open")
    T.pump(1.5)
    if replying:
        go = next((b for b in T.find(win.transcript, Gtk.Button) if b.has_css_class("ask-reply")), None)
        if go is not None:
            go.emit("clicked")
        win.input.get_buffer().set_text("Keep it, but call the branch tokenizer-flat and skip the full benchmark")
    T.pump(1.0)
    adj = win.scroller.get_vadjustment()
    adj.set_value(adj.get_upper())
    T.pump(0.5)
    return win


@scene("chat-ask-reply", "A chat's own ask in it: Reply at its top right, quiet", size=SIZE)
def _(app):
    return ask_reply(app, False)


@scene("chat-ask-replying", "Reply pressed: over the box, the reply sign and the ask's subject, and ×; what's sent "
                            "answers the ask", size=SIZE)
def _(app):
    return ask_reply(app, True)


@scene("inbox-search", "The Inbox's search and its Bots and Hosts filters at its top left: \"logo\" searched for, its "
                       "asks and chats narrowed to those that say it, the word shaded where it's found", size=SIZE)
def _(app):
    win = base(app, keys=ORDER)
    win.open_inbox()
    T.pump(1.5)
    page = next(w for w in T.walk(win) if isinstance(w, inboxview.InboxPage))
    if hasattr(page, "search"):
        n = sum(c.get_visible() for c in page.cards.values())
        page.search.set_text("logo")
        T.pump(1.0)
        print(f"INBOX-SEARCH cards {n} -> {sum(c.get_visible() for c in page.cards.values())}; heights {page.search.get_height()} "
              f"{page.bots_filter().get_height()} {page.running_hosts().get_height()}", flush=True)
    return win


@scene("inbox-pictures", "The Inbox's Pictures: every picture in its asks, newest first, under a heading for each day, "
                         "its ask's title and who asked and when under each (BaudeInternal#491)", size=SIZE)
def _(app):
    win = base(app, keys=ORDER)
    win.open_inbox()
    T.pump(1.5)
    page = next(w for w in T.walk(win) if isinstance(w, inboxview.InboxPage))
    if hasattr(page, "view_pictures"):
        page.view_pictures.set_active(True)
        T.pump(1.5)
        tiles = [w for w in T.walk(page.gallery) if isinstance(w, inboxview.GalleryTile)]
        print(f"INBOX-PICTURES tiles {len(tiles)}", flush=True)
    return win


@scene("inbox-ask-attached", "An ask's box with an image attached (+, pasted or dropped), sent with what's written",
       size=SIZE)
def _(app):
    win, page = opened(app, "deploy", whole=False)
    if hasattr(page, "tray"):
        from chatinput import Attachment
        from scenelib import png_bytes
        page.tray.add(Attachment("chart.png", "image", "image/png", png_bytes(160, 100, 0x3b82f6ff)))
        page.writing.input.get_buffer().set_text("Here's the chart from staging, for comparison.")
    at_foot(page)
    T.pump(0.6)
    return win


@scene("inbox-bots-filter", "The Inbox's Bots filter open: drawn as the model picker is, a search, each Bot's picture, "
                            "the ones picked first and a rule (BaudeInternal#565)", size=SIZE)
def _(app):
    win = base(app, keys=ORDER)
    win.open_inbox()
    T.pump(1.5)
    page = next(w for w in T.walk(win) if isinstance(w, inboxview.InboxPage))
    f = page.bots_filter()
    first = f.items(win)[0][0] if f.items(win) else None
    if first is not None:
        f.pick([first])
    f.popup()
    T.pump(1.0)
    win.keep = f.get_popover()
    return win


def mock_569(app, which):
    """BaudeInternal#569's mock which (BAUDE_INBOX_BOTS) for the Inbox's page made, then let go of as the window goes."""
    os.environ["BAUDE_INBOX_BOTS"] = which
    win = base(app, keys=ORDER)
    win.open_inbox()
    T.pump(1.5)
    os.environ.pop("BAUDE_INBOX_BOTS", None)
    return win, next(w for w in T.walk(win) if isinstance(w, inboxview.InboxPage))


@scene("inbox-bots-mock-a", "BaudeInternal#569 A: the Bots button lists only the Bots with something in the Inbox, "
                            "each with how many, the most first; any other found by its search", size=SIZE)
def _(app):
    win, page = mock_569(app, "a")
    f = page.bots_filter()
    f.popup()
    T.pump(1.0)
    win.keep = f.get_popover()
    return win


@scene("inbox-bots-mock-b", "BaudeInternal#569 B: no Bots button; the asks under a heading for each Bot (its picture, "
                            "name and how many), foldable; Fern's folded", size=SIZE)
def _(app):
    import widgets
    widgets.save_settings(inbox_folded_bots=["Fern"])  # (Fern's folded: both headings in view)
    win, _page = mock_569(app, "b")
    win.connect("unrealize", lambda *_: widgets.save_settings(inbox_folded_bots=[]))
    return win


@scene("inbox-bots-mock-c", "BaudeInternal#569 C: a rail of the Bots with something in the Inbox at its left, each "
                            "with how many; Fern picked", size=SIZE)
def _(app):
    import widgets
    win, page = mock_569(app, "c")
    widgets.save_settings(inbox_rail_bots=["Fern"])
    win.connect("unrealize", lambda *_: widgets.save_settings(inbox_rail_bots=[]))
    page.refilter()
    T.pump(1.0)
    return win
