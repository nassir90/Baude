"""The Inbox (schema/ui/Inbox.page.json): what a Bot's task, or a chat's model, asks of a person, kept by its host. A
running script raises an ask (baudetask.inbox: inbox_raise with its run's token), or a chat does with its own tools
(baudelib.chattools' ask_user: inbox_raise with its session, on its own tools' connection): Markdown, its pictures,
its buttons and a form. Every head that may manage the asking Bot (or chat) is told it, and told again as it changes (inbox_changed, as a draft's change is told), so an
ask answered on one device leaves every Inbox. A person answers by pressing one of its buttons (inbox_press, the
form's values with it), has a model of the host answer it for them to confirm (inbox_route model: its proposal), sends
it to a Bot to answer (inbox_route bot: the Bot's answer_ask tool), or writes to the asking task's Bot (inbox_say),
which may propose an answer (its answer_ask: for the person to confirm) or put a new version of it (revise_ask). The
script waits for the answer, or polls it (inbox_wait), and may put a new version of it (inbox_revise: one that's been
pressed is open again, waiting) or withdraw it (inbox_withdraw). A chat's ask is answered back into that chat: the
answer is sent it as a message from the Inbox once it's idle (deliver), as its next turn, unless its model waits for
it (inbox_wait) and is given it so.

Kept in the host's state folder, inbox/: asks.json (the asks), pictures/<sha256's first 16 hex> (each picture's bytes,
once however many versions show it). Asks persist across the host's restarts: one waiting as the host stopped (or as
its run ended) is stopped, shown struck through till it's removed (inbox_remove); a chat's goes on waiting, as its
chat's still there, and is stopped once the chat's archived or deleted (chat_gone). No GTK."""
import base64
import hashlib
import html
import json
import os
import re
import struct
import threading
import time
import uuid

from baudelib import atomicfile, drafts, models, providers, wire, wording
from baudelib.tasks import FIELDS_MAX, _field_said, answered, clean_field

STYLES = tuple(wire.DEFS["InboxButton"]["properties"]["style"]["enum"])
BODY_MAX = 200_000  # (characters of an ask's body)
TITLE_MAX = 200
BUTTONS_MAX = 30
LABEL_MAX = 200
PICTURES_MAX = 24
PICTURE_MAX = wire.CONSTANTS["IMAGE_BYTES_MAX"]  # (one picture's bytes, at most)
ATTACHMENTS_MOST, ATTACHMENT_MAX = 10, 10_000_000  # (what one reply may carry: images and PDFs, #546)
VIDEO_MAX = 20_000_000  # (one short ask video)
FRESH_S = 120  # (seconds a picture just kept is safe from save() while its ask is made)
VERSIONS_MAX = 50  # (an ask's versions kept: the oldest go, its first kept)
TEXT_MAX = 20_000  # (what a person writes to the asking Bot)
REPLY_MAX = 4000  # (the asking chat's reply in an ask's thread: short text, BaudeInternal#478)
WAIT_MAX_S = 600  # (a chat's model waiting on its ask in one call, at most)
DONE_KEEP_S = 7 * 86400  # (a chat's ask answered or withdrawn: kept this long for its model to read, across restarts)
_NAME = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_.-]{0,99}")
_KINDS = (  # (a picture's kind, by how its bytes begin)
    (b"\x89PNG\r\n\x1a\n", "image/png"), (b"\xff\xd8\xff", "image/jpeg"), (b"GIF87a", "image/gif"),
    (b"GIF89a", "image/gif"))
SCRIPT_OPS = ("inbox_raise", "inbox_withdraw", "inbox_wait")  # (a task's script's, on the host's own socket)
OPS = ("inbox", "inbox_press", "inbox_route", "inbox_say", "inbox_dismiss", "inbox_send_now", "inbox_remove", "inbox_picture", "inbox_revise",
       "inbox_thread_reply",
       *SCRIPT_OPS)


def mime_of(data):
    for head, mime in _KINDS:
        if data.startswith(head):
            return mime
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "image/webp"
    if len(data) >= 12 and data[4:8] == b"ftyp":
        return "video/mp4"
    return None


def picture(p):
    """A picture given ({name, mime?, data}: InboxPictureData), checked: (its listing {name, mime, size, width,
    height}, its bytes); ValueError if it isn't one this can show (an ask's, a task's say)."""
    name = p.get("name") if isinstance(p, dict) else None
    if not isinstance(name, str) or not _NAME.fullmatch(name):
        raise ValueError(wording.say("inbox.bad_name", name=str(name)))
    try:
        data = base64.b64decode(p.get("data") or "", validate=True)
    except (ValueError, TypeError):
        raise ValueError(wording.say("inbox.bad_picture", name=name)) from None
    mime = mime_of(data)
    if mime is None:
        raise ValueError(wording.say("inbox.bad_picture", name=name))
    limit = VIDEO_MAX if mime == "video/mp4" else PICTURE_MAX
    if len(data) > limit:
        raise ValueError(wording.say("inbox.too_big", name=name, max=limit))
    w, h = size_of(data, mime)
    return {"name": name, "mime": mime, "size": len(data), "width": w, "height": h}, data


def size_of(data, mime):
    """(width, height) a picture's header says, or (None, None)."""
    try:
        if mime == "image/png" and data[12:16] == b"IHDR":
            return struct.unpack(">II", data[16:24])
        if mime == "image/gif":
            return struct.unpack("<HH", data[6:10])
        if mime == "image/jpeg":
            i = 2
            while i + 9 < len(data):
                if data[i] != 0xFF:
                    i += 1
                    continue
                marker, length = data[i + 1], struct.unpack(">H", data[i + 2:i + 4])[0]
                if 0xC0 <= marker <= 0xCF and marker not in (0xC4, 0xC8, 0xCC):
                    h, w = struct.unpack(">HH", data[i + 5:i + 9])
                    return w, h
                i += 2 + length
        if mime == "image/webp":
            if data[12:16] == b"VP8X":
                return (int.from_bytes(data[24:27], "little") + 1, int.from_bytes(data[27:30], "little") + 1)
            if data[12:16] == b"VP8 ":
                w, h = struct.unpack("<HH", data[26:30])
                return w & 0x3FFF, h & 0x3FFF
            if data[12:16] == b"VP8L":
                b = int.from_bytes(data[21:25], "little")
                return (b & 0x3FFF) + 1, ((b >> 14) & 0x3FFF) + 1
        if mime == "video/mp4":
            return mp4_size(data) or (None, None)
    except (struct.error, IndexError):
        pass
    return None, None


def _boxes(data, start, end):
    """An MP4's boxes from start to end: (type, where its insides start, where it ends)."""
    i = start
    while i + 8 <= end:
        size, kind = struct.unpack(">I4s", data[i:i + 8])
        head = 8
        if size == 1:
            size, head = struct.unpack(">Q", data[i + 8:i + 16])[0], 16
        elif size == 0:
            size = end - i
        if size < head:
            return
        yield kind, i + head, min(i + size, end)
        i += size


def mp4_size(data):
    """(width, height) an MP4's video is shown at (its first track with a size: tkhd's, turned a quarter as its matrix
    has it, as a phone's portrait clip is), or None."""
    for kind, at, end in _boxes(data, 0, len(data)):
        if kind != b"moov":
            continue
        for trak, t_at, t_end in _boxes(data, at, end):
            if trak != b"trak":
                continue
            for box, b_at, _b_end in _boxes(data, t_at, t_end):
                if box != b"tkhd":
                    continue
                m = b_at + (52 if data[b_at] == 1 else 40)  # (its matrix, past version 1's 64-bit times or 0's)
                a, b = struct.unpack(">ii", data[m:m + 8])
                w, h = (v >> 16 for v in struct.unpack(">II", data[m + 36:m + 44]))
                if w and h:
                    return (h, w) if a == 0 and b != 0 else (w, h)
    return None


def shown(ask):
    """An ask as the wire has it: its pictures without where they're kept."""
    return {**{k: v for k, v in ask.items() if not k.startswith("_")},
            "versions": [{**v, "pictures": [{k: p[k] for k in p if k != "sha"} for p in v["pictures"]]}
                         for v in ask["versions"]]}


def drafted(ask, writes):
    """An ask as the wire has it (shown), with its box's draft (InboxAsk's draft) if it's told a head that may write
    back to it (writes), as a chat's is told only one that may write it."""
    return {**shown(ask), "draft": ask.get("_draft")} if writes else shown(ask)


def needs_you(ask):
    """Does an ask wait on its person: waiting, and not written back to since its latest version (replied)?"""
    return ask.get("status") == "waiting" and ask.get("replied") != (ask.get("versions") or [{}])[-1].get("n")


def title_of(version):
    """What an ask's called in the list: its title, else its body's first line that says something."""
    if version.get("title"):
        return version["title"]
    for line in version.get("body", "").splitlines():
        line = line.strip().lstrip("#").strip()
        if line and not line.startswith(("![", "|")):
            return line[:TITLE_MAX]
    return ""


def under_title(version):
    """Its body as shown under its title (a card's): its first heading left out where it says the title again."""
    body = version.get("body", "")
    m = re.match(r"\s*#{1,6}[ \t]+(.+?)[ \t#]*(?:\n|$)\s*", body)
    return body[m.end():] if m and m.group(1).strip() == title_of(version).strip() else body


def is_chats(ask):
    """Is it a chat's own ask (its model's, raised with the chat's tools), not a task's run's?"""
    return not ask.get("run")


def _options(q):
    opts = q.get("options") if isinstance(q.get("options"), list) else []
    return [o if isinstance(o, dict) else {"label": str(o)} for o in opts if o]


def question_version(inp):
    """An AskUserQuestion's questions as an Inbox ask (title, body, buttons, form), or None if it has none: one
    question of one answer, its options as buttons; more, or one of several answers, a form (each a choice, or a box
    per option, and Other to write one's own), Answer and Skip (BaudeInternal#477)."""
    qs = [q for q in inp.get("questions") or [] if isinstance(q, dict) and isinstance(q.get("question"), str)
          and q["question"].strip()]
    if not qs:
        return None
    if len(qs) == 1 and not qs[0].get("multiSelect"):  # (the question's its title, not said again under it)
        opts = [o for o in _options(qs[0]) if str(o.get("label") or "").strip()]
        if not opts or len(opts) > 30:  # (nothing to press, or more than an ask's buttons: answered in its chat)
            return None
        body = "\n".join(f"- **{o.get('label', '')}**" + (f": {o['description']}" if o.get("description") else "")
                         for o in opts) or qs[0]["question"]
        return {"title": qs[0]["question"], "body": body, "buttons": [{"label": str(o.get("label") or "?")}
                                                                       for o in opts] or [wording.say("asks.answer")],
                "form": []}
    form, parts = [], []
    for i, q in enumerate(qs):
        opts = _options(q)
        parts.append(f"**{q['question']}**\n\n" + "\n".join(
            f"- **{o.get('label', '')}**" + (f": {o['description']}" if o.get("description") else "") for o in opts))
        label = q.get("header") or q["question"]
        if q.get("multiSelect"):
            form += [{"name": f"q{i}_{j}", "type": "bool", "label": f"{label}: {o.get('label', '')}"}
                     for j, o in enumerate(opts)]
        elif opts:
            form.append({"name": f"q{i}", "type": "choice", "label": label,
                         "choices": [str(o.get("label") or "?") for o in opts]})
        form.append({"name": f"q{i}_other", "type": "text", "label": f"{label}: {wording.say('common.other')}"})
    return {"title": wording.say("asks.has_question", name="Claude") if len(qs) > 1 else qs[0]["question"],
            "body": "\n\n".join(parts), "form": form,
            "buttons": [{"label": wording.say("asks.answer"), "style": "primary"}, {"label": wording.say("asks.skip")}]}


def question_answers(inp, version, button, values):
    """What an AskUserQuestion's call is given for a press of its ask (question_version's): {question: answer}, or
    None for Skip."""
    qs = [q for q in inp.get("questions") or [] if isinstance(q, dict) and isinstance(q.get("question"), str)
          and q["question"].strip()]
    if not version["form"]:  # (its option's own label, as the call gave it, not the button's as cut)
        opts = _options(qs[0]) if qs else []
        return {qs[0]["question"]: str(opts[button].get("label") or "")} if button < len(opts) else {}
    if button == 1:
        return None
    out = {}
    for i, q in enumerate(qs):
        other = str(values.get(f"q{i}_other") or "").strip()
        if q.get("multiSelect"):
            picked = [str(o.get("label") or "") for j, o in enumerate(_options(q)) if values.get(f"q{i}_{j}")]
            said = ", ".join(picked + ([other] if other else []))
        else:
            said = other or str(values.get(f"q{i}") or "")
        if said:
            out[q["question"]] = said
    return out


def chat_of(s):
    """What a chat's called, as an ask from it says: its Bot's name, else its title."""
    if s is None:
        return None
    return (s.meta.get("bot") or {}).get("name") or s.listing().get("title") or None


DISMISSED_S = 2 * 86400  # (an ask answered or withdrawn: listed under Dismissed this long, there to read again)


def dismissed(ask):
    """Answered or withdrawn lately: the Inbox lists it under Dismissed (revised, it's back at its top)."""
    return ask.get("status") in ("answered", "withdrawn") and time.time() - (ask.get("_done") or
                                                                           (ask.get("answer") or {}).get("at") or 0) < DISMISSED_S


def quiet(ask):
    """Dismissed without its asker told: to it, still waiting (it never hears of it)."""
    return bool((ask.get("answer") or {}).get("quiet"))


def asker_sees(ask):
    """An ask's status and answer as its asker's told them (a quiet dismissal: waiting, unanswered)."""
    return ("waiting", None) if quiet(ask) else (ask["status"], ask.get("answer"))


def _x(text):
    return html.escape(str(text), quote=True)


def answer_said(ask, whole=False):
    """An ask's answer as its asker's told it: one <baude-inbox> block (its id, title and version; from a task, its
    name), the button pressed (<pressed>) with the form's values (<field>s), or what the person wrote (<wrote>); whole:
    the ask itself too (<ask>), a task's Bot not told it before. What it means is the asker's tools' to say, not each
    message's (chattools, bot_system)."""
    a, v = ask["answer"], ask["versions"][-1]
    attrs = f'ask="{_x(ask["id"])}" title="{_x(title_of(v))}" version="{v.get("n", len(ask["versions"]))}"'
    if not is_chats(ask):
        attrs += f' task="{_x(ask.get("task_name") or "")}"'
    if a.get("by"):
        attrs += f' by="{_x(a["by"])}"'
    lines = [f"<baude-inbox {attrs}>"]
    if (a.get("button") or 0) >= 0 and a.get("label"):
        lines.append(f'<pressed index="{a["button"]}">{_x(a["label"])}</pressed>')
    labels = {f.get("name"): f.get("label") for f in v.get("form") or []}
    for k, val in (a.get("values") or {}).items():
        label = f' label="{_x(labels[k])}"' if labels.get(k) else ""
        lines.append(f'<field name="{_x(k)}"{label}>{_x(val if isinstance(val, str) else json.dumps(val))}</field>')
    if a.get("text"):
        lines.append(f"<wrote>{_x(a['text'])}</wrote>")
    if a.get("dismissed"):
        lines.append(f"<dismissed>{_x(wording.say('inbox.dismissed_said'))}</dismissed>")
    if whole:
        lines.append(f"<ask>\n{_x(said(ask))}\n</ask>")
    lines.append("</baude-inbox>")
    return "\n".join(lines)


def said(ask, version=None):
    """An ask as a model or a Bot is told it: its title and body, its buttons by index, its form's fields."""
    v = version or ask["versions"][-1]
    lines = [f"## {title_of(v)}", "", v["body"].strip(), "", wording.say("inbox.buttons_said")]
    lines += [f"- {i}: {b['label']}" for i, b in enumerate(v["buttons"])]
    if v["form"]:
        lines += ["", wording.say("inbox.form_said"), *(_field_said(f) for f in v["form"])]
    return "\n".join(lines)


SLOW_S = 1.0  # (an answer taking longer: logged with where its time went)

class Inbox:
    """A host's asks: kept, told every head that may see them as they change, answered, routed and waited for."""

    def __init__(self, server):
        self.server = server
        self.lock = threading.RLock()  # (taken after the server's lock, never before)
        self.cv = threading.Condition(self.lock)  # (an ask changed: inbox_wait's waits look again)
        self.folder = os.path.join(server.state_dir, "inbox")
        self.fresh = {}  # (pictures just kept and not yet in an ask: sha: when, so save() leaves them)
        self.proposing = {}  # (the start_key of a model's session asked to answer an ask: that ask's id)
        self.waiters = {}  # (a chat's ask's id: how many of its model's inbox_waits wait on it, which it's told by)
        self.turns = {}  # (a chat's id: how many of its turns have ended, or its agent gone: a wait ends with its turn)
        self.untold = {}  # (a chat's ask's id: why it couldn't be sent its answer, as last logged)
        kept = atomicfile.read_json(os.path.join(self.folder, "asks.json")) or {}
        self.asks = {}
        for a in kept.get("asks") or []:
            if not isinstance(a, dict) or not wire.is_id(a.get("id") or "") or not a.get("versions"):
                continue
            chat = server.sessions.get(a.get("session") or "") if is_chats(a) else None
            if a.get("status") in ("answered", "withdrawn") and not dismissed(a) and not (  # (its run's gone with
                    chat is not None and (a.get("_tell") or time.time() - (a.get("_done") or 0) < DONE_KEEP_S)):
                continue  # collect it; a chat's, its model may yet read, or be told)
            if a.get("status") == "waiting" and (not is_chats(a) or chat is None or chat.meta.get("archived") or
                                                 a.get("question")):  # (a question's: its call went with the host)
                a["status"] = "stopped"  # (its run ended as the host stopped; its chat's gone meanwhile)
            if a.get("status") == "answered" and a.get("_tell") and chat is not None and chat.meta.get("archived"):
                a.pop("_tell")
                a["status"] = "stopped"  # (written back to, its chat archived before it was told: chat_gone's)
            if (a.get("proposal") or {}).get("status") == "answering":
                a["proposal"] = None
            a["sent_to"] = a["sent_to_name"] = None
            self.asks[a["id"]] = a

    # ---- kept
    def save(self):
        with self.lock:
            atomicfile.write_json(os.path.join(self.folder, "asks.json"), {"asks": list(self.asks.values())}, indent=1)
            now = time.monotonic()
            self.fresh = {k: t for k, t in self.fresh.items() if now - t < FRESH_S}
            used = {p["sha"] for a in self.asks.values() for v in a["versions"] for p in v["pictures"]} | set(self.fresh) | \
                {x["sha"] for a in self.asks.values() for c in a.get("comments") or [] for x in c.get("attachments") or []}
            folder = os.path.join(self.folder, "pictures")
            for n in os.listdir(folder) if os.path.isdir(folder) else ():
                if n not in used:
                    try:
                        os.unlink(os.path.join(folder, n))
                    except OSError:
                        pass

    def _keep(self, data):
        """data kept under pictures/ by its hash (once: the same bytes sent again are the file there): its sha."""
        sha = hashlib.sha256(data).hexdigest()[:16]
        path = os.path.join(self.folder, "pictures", sha)
        with self.lock:
            self.fresh[sha] = time.monotonic()
            if not os.path.exists(path):
                os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
                atomicfile.write(path, data, strict=True)
        return sha

    def _picture(self, p, at=None):
        """A picture given ({name, mime?, data}): its bytes kept, its listing ({name, mime, size, width, height,
        sha}); ValueError if it isn't one this can show."""
        listed, data = picture(p)
        return {**listed, "sha": self._keep(data)}

    def version(self, msg, last=None, by=None):
        """An ask's version from what a request gives (title, body, pictures, buttons, form), each left out taken
        from last (the version before); ValueError for what isn't as an ask takes."""
        last = last or {}
        body = msg.get("body") if msg.get("body") is not None else last.get("body")
        if not isinstance(body, str) or not body.strip():
            raise ValueError("an ask needs a body")
        title = msg.get("title") if "title" in msg and msg.get("title") is not None else last.get("title")
        pictures = last.get("pictures") or []
        if msg.get("pictures") is not None:
            if not isinstance(msg["pictures"], list) or len(msg["pictures"]) > PICTURES_MAX:
                raise ValueError(f"an ask has {PICTURES_MAX} pictures at most")
            pictures = {}
            for p in msg["pictures"]:
                got = self._picture(p)
                pictures[got["name"]] = got
            pictures = list(pictures.values())
        names = {p["name"] for p in pictures}
        buttons = msg.get("buttons") if msg.get("buttons") is not None else last.get("buttons")
        if not isinstance(buttons, list) or not buttons:
            raise ValueError(wording.say("inbox.no_buttons"))
        if len(buttons) > BUTTONS_MAX:
            raise ValueError(f"an ask has {BUTTONS_MAX} buttons at most")
        clean = []
        for b in buttons:
            b = {"label": b} if isinstance(b, str) else b
            if not isinstance(b, dict) or not isinstance(b.get("label"), str) or not b["label"].strip():
                raise ValueError("a button needs a label")
            out = {"label": " ".join(b["label"].split())[:LABEL_MAX],
                   "style": b.get("style") if b.get("style") in STYLES else "secondary"}
            if b.get("picture") is not None:
                if b["picture"] not in names:
                    raise ValueError(f"{out['label']}: no picture named {b['picture']}")
                out["picture"] = b["picture"]
            clean.append(out)
        form = msg.get("form") if msg.get("form") is not None else last.get("form") or []
        if not isinstance(form, list) or len(form) > FIELDS_MAX:
            raise ValueError(f"a form has {FIELDS_MAX} fields at most")
        form = [clean_field(f) for f in form]
        return {"n": (last.get("n") or 0) + 1 if last else 1, "at": time.time(), "by": by, "title": " ".join(title.split())[:TITLE_MAX] if isinstance(title, str)
                and title.strip() else None, "body": body[:BODY_MAX], "pictures": pictures, "buttons": clean,
                "form": form}

    # ---- told
    def tell(self, ask, removed=False):
        """Every subscribed head that may read the asking Bot told the ask as it is (inbox_changed); waits woken."""
        with self.lock:
            self.cv.notify_all()
            out = {True: drafted(ask, True), False: shown(ask)}
        srv = self.server
        with srv.lock:
            s = srv.sessions.get(ask["session"])
            conns = [(c, srv.access.allowed(c, "manage_write", s)) for c in srv.conns
                     if c.subscribed and srv.access.allowed(c, "manage_read", s)]
        for c, writes in conns:
            c.send({"op": "inbox_changed", "ask": out[writes], **({"removed": True} if removed else {})})
        srv.on_change()

    def listing(self, conn):
        """inbox's asks: those of the Bots conn may read, oldest first, their boxes' drafts with those it may write
        back to (drafted)."""
        srv = self.server
        with self.lock:
            asks = [a for a in sorted(self.asks.values(), key=lambda a: a["at"])
                    if a["status"] in ("waiting", "stopped") or dismissed(a)]
        with srv.lock:
            return [drafted(a, srv.access.allowed(conn, "manage_write", s)) for a in asks
                    if srv.access.allowed(conn, "manage_read", s := srv.sessions.get(a["session"]))]

    def waiting(self):
        """How many asks wait (the menu bar's, and a restart's: what it would stop)."""
        with self.lock:
            return sum(needs_you(a) for a in self.asks.values())

    # ---- a script's
    def _run_ask(self, msg):
        """(the ask a script's request names, the run as it's held, its store): ValueError if the run isn't going
        with that token, or the ask isn't its own."""
        got = self.server.tasks.held(msg)
        if got is None:
            raise ValueError(wording.say("host_errors.no_run"))
        with self.lock:
            ask = self.asks.get(msg.get("ask"))
        if ask is None:
            raise ValueError(wording.say("inbox.no_ask", ask=str(msg.get("ask"))))
        if ask["run"] != msg.get("run"):
            raise ValueError(wording.say("inbox.not_yours"))
        return ask, got[0], got[1]

    def raise_(self, conn, msg):
        if msg.get("run") is None:
            return self._chat_raise(conn, msg)
        got = self.server.tasks.held(msg)
        if got is None:
            raise ValueError(wording.say("host_errors.no_run"))
        held, st = got
        version = self.version(st.mask_ask(msg["run"], msg) if st is not None else msg)
        with self.server.lock:
            s = self.server.sessions.get(held["sid"])
            bot = ((s.meta.get("bot") or {}).get("name") if s is not None else None) or None
        ask = {"id": uuid.uuid4().hex[:16], "session": held["sid"], "bot": bot, "task": held["task"],
               "task_name": held.get("name") or "", "run": msg["run"], "at": version["at"], "status": "waiting",
               "versions": [version], "proposal": None, "sent_to": None, "sent_to_name": None, "answer": None}
        with self.lock:
            self.asks[ask["id"]] = ask
        self.save()
        if st is not None:
            st.log(msg["run"], "ask", title_of(version))
        self.tell(ask)
        return {"ask": ask["id"], "version": 1}

    def withdraw(self, conn, msg):
        ask = self._chat_ask(conn, msg) if msg.get("run") is None else self._run_ask(msg)[0]
        with self.lock:
            if ask["status"] == "waiting":
                ask.update(status="withdrawn", proposal=None, _done=time.time())
        self.save()
        self.tell(ask)
        return {"ask": ask["id"]}

    def wait(self, conn, msg):
        """inbox_wait: the ask as it is once it isn't waiting, or timeout's up (the run waiting for input meanwhile,
        its clock stopped), or its run's stopped. A chat's: as its model asks for it (_chat_wait)."""
        if msg.get("run") is None:
            return self._chat_wait(conn, msg)
        ask, held, st = self._run_ask(msg)
        timeout = msg.get("timeout")
        end = None if timeout is None else time.monotonic() + max(0.0, float(timeout))
        tasks = self.server.tasks
        waits = ask["status"] == "waiting" and (end is None or end > time.monotonic())
        if waits:
            tasks._waiting(st, msg["run"], held, True)
        try:
            with self.lock:
                while asker_sees(ask)[0] == "waiting" and not held.get("stop") and \
                        (end is None or time.monotonic() < end):
                    self.cv.wait(0.5 if end is None else max(0.0, min(0.5, end - time.monotonic())))
                status, answer = asker_sees(ask)
                return {"ask": ask["id"], "status": status, "answer": answer}
        finally:
            if waits:
                tasks._waiting(st, msg["run"], held, False)

    # ---- a chat's (its model's, with its own tools: baudelib.chattools)
    def _own(self, conn, sid):
        """(server's lock held) The chat sid, as its own tools ask of it: ValueError if conn isn't its own tools', or
        may not write to it, or it's gone or archived."""
        srv = self.server
        s = srv.sessions.get(sid) if isinstance(sid, str) else None
        if s is None or s.deleting or conn.acting != sid or conn.task is not None or \
                not srv.access.allowed(conn, "manage_write", s):  # (a task's script's: its run's, with its token)
            raise ValueError(wording.say("inbox.not_own"))
        if s.meta.get("archived"):
            raise ValueError(wording.say("inbox.chat_archived"))
        return s

    def _chat_ask(self, conn, msg):
        """The ask a chat's request names: ValueError if it isn't that chat's own, or conn isn't its tools'."""
        with self.lock:
            ask = self.asks.get(msg.get("ask"))
        if ask is None:
            raise ValueError(wording.say("inbox.no_ask", ask=str(msg.get("ask"))))
        if not is_chats(ask) or ask["session"] != msg.get("session"):
            raise ValueError(wording.say("inbox.not_own"))
        with self.server.lock:
            s = self.server.sessions.get(ask["session"])
            if s is None or conn.acting != s.id or conn.task is not None or \
                    not self.server.access.allowed(conn, "manage_read", s):
                raise ValueError(wording.say("inbox.not_own"))
        return ask

    def _chat_raise(self, conn, msg):
        version = self.version(msg)
        with self.server.lock:
            s = self._own(conn, msg.get("session"))
            bot, chat = (s.meta.get("bot") or {}).get("name") or None, chat_of(s)
        ask = {"id": uuid.uuid4().hex[:16], "session": s.id, "bot": bot, "chat": chat, "task": None,
               "task_name": None, "run": None, "at": version["at"], "status": "waiting", "versions": [version],
               "proposal": None, "sent_to": None, "sent_to_name": None, "answer": None}
        with self.lock:
            self.asks[ask["id"]] = ask
        self.save()
        self.tell(ask)
        return {"ask": ask["id"], "version": 1}

    def _chat_wait(self, conn, msg):
        """A chat's ask as it is once it isn't waiting, or timeout's up (WAIT_MAX_S at most; 0: as it is now). Its
        answer given so is its model's: it isn't sent the chat as well."""
        ask = self._chat_ask(conn, msg)
        try:
            timeout = min(WAIT_MAX_S, max(0.0, float(msg.get("timeout") if msg.get("timeout") is not None
                                                     else WAIT_MAX_S)))
        except (TypeError, ValueError):
            timeout = 0.0
        end, told, sid = time.monotonic() + timeout, False, ask["session"]
        with self.lock:
            began = self.turns.get(sid, 0)
            self.waiters[ask["id"]] = self.waiters.get(ask["id"], 0) + 1
            try:
                while asker_sees(ask)[0] == "waiting" and time.monotonic() < end and self._live(conn, sid, began):
                    self.cv.wait(max(0.0, min(0.5, end - time.monotonic())))
                if self._live(conn, sid, began):  # (its call's still there to be answered: told, if it's answered)
                    told = bool(ask.pop("_tell", None))
                status, answer = asker_sees(ask)
                out = {"ask": ask["id"], "status": status, "answer": answer,
                       "version": len(ask["versions"])}
            finally:
                self.waiters[ask["id"]] -= 1
                if not self.waiters[ask["id"]]:
                    del self.waiters[ask["id"]]
        if told:
            self.save()
            self.tell(ask)
        elif ask.get("_tell"):
            self.server.woken.set()  # (its call's gone with its turn: what's still to be told, sent now)
        return out

    def _live(self, conn, sid, began):
        """(lock held) Whether a wait begun at turn began of chat sid still has its model's call to answer: its tools'
        connection's still there and its turn, or its agent, hasn't ended."""
        return not getattr(conn, "gone", False) and self.turns.get(sid, 0) == began

    def _ended(self, sid):
        with self.lock:
            self.turns[sid] = self.turns.get(sid, 0) + 1
            self.cv.notify_all()  # (its waits end)

    def chat_gone(self, sid, deleted=False):
        """A chat archived or deleted: its asks still waiting, stopped; one answered it's not been told of yet (what the
        person wrote back, Pending) stopped too, what they wrote kept in its thread (BaudeInternal#406); those it's
        done with, let go of, unless its box has what was written and not sent (its draft) and the chat's only archived."""
        changed, dropped = [], []
        with self.lock:
            for a in list(self.asks.values()):
                if a["session"] != sid or not is_chats(a):
                    continue
                if a["status"] == "waiting" or a["status"] == "answered" and a.get("_tell"):
                    a.pop("_tell", None)
                    a.update(status="stopped", proposal=None, sent_to=None, sent_to_name=None)
                    changed.append(a)
                elif a["status"] in ("answered", "withdrawn") and (deleted or not (a.get("_draft") or {}).get("text", "").strip()):
                    del self.asks[a["id"]]  # (archived, its box written in and not sent: kept, as what's written to it is)
                    dropped.append(a)
        if changed or dropped:
            self.save()
        for a in changed:
            self.tell(a)
        for a in dropped:
            self.tell(a, removed=True)

    def _deliver_one(self, a, force=False):
        """(server's lock held) Deliver one answered ask's reply to its asking chat. When force=True (Send to model now),
        delivers immediately if idle or on a steering model (taken into its turn), interrupts and marks urgent on a
        non-steering model, and raises on any refusal. Returns True if delivered."""
        srv = self.server
        s = srv.sessions.get(a["session"])
        if s is not None and not s.deleting and s.meta.get("archived"):
            self.chat_gone(s.id)
            if force:
                raise ValueError(wording.say("inbox.chat_archived"))
            return False
        if s is None or s.deleting:
            if force:
                raise ValueError(wording.say("host_errors.no_task"))
            with self.lock:
                return bool(a.pop("_tell", None))
        if s.subscription_off():
            if force:
                raise ValueError(srv.disabled_said(s))
            return False
        was_busy = bool(s.busy)
        if was_busy:
            if not force:
                return False
            if not models.program(s.meta.get("model"))["steers"]:
                with self.lock:
                    a["_urgent"] = True
                if s.proc is not None:
                    s.proc.send({"type": "control_request", "request_id": f"inbox_{uuid.uuid4()}",
                                 "request": {"subtype": "interrupt"}})
                return False
        with self.lock:
            if not isinstance(a.get("answer"), dict):  # (revised since it was answered: nothing to tell)
                a.pop("_tell", None)
                a.pop("_urgent", None)
                return False
            pending_texts = [c["text"] for c in a.get("comments") or [] if c.get("pending") and c.get("text")]
            if pending_texts and (a.get("answer") or {}).get("button") == -1:
                a["answer"]["text"] = "\n\n".join(pending_texts)[:TEXT_MAX]
            said_id = str(uuid.uuid5(uuid.NAMESPACE_OID,
                                     f"{a['id']} {(a.get('answer') or {}).get('at')} {a.get('_comment') or ''}"))
            whole = not is_chats(a) and bool((a.get("answer") or {}).get("text")) and \
                a.get("_said_version") != a["versions"][-1].get("n")  # (a task's Bot: the ask once a version)
            content = answer_said(a, whole)
            sent = [x for c in a.get("comments") or [] if c.get("pending") for x in c.get("attachments") or []]
            if sent:  # (what the person attached, as a chat's are sent: the words, then each image or PDF, #546)
                content = [{"type": "text", "text": content}, *filter(None, (self._block(x) for x in sent))]
        try:  # (its uuid the answer's: one taken already isn't taken twice)
            srv.take_input(None, s, {"type": "user", "uuid": said_id,
                                     "message": {"role": "user", "content": content}},
                           {"kind": "host", "name": wording.say("inbox.title"), "host": srv.me["id"],
                            "host_name": srv.me["name"], "session": s.id})
        except Exception as e:  # noqa: BLE001 (Elsewhere, or its agent not started: kept, tried again)
            if force:
                raise
            if self.untold.get(a["id"]) != str(e):
                self.untold[a["id"]] = str(e)
                srv.log(f"telling {s.id} its ask {a['id']} was answered: {e}")
            return False
        with self.lock:
            self.untold.pop(a["id"], None)
            a.pop("_tell", None)
            a.pop("_urgent", None)
            if whole:
                a["_said_version"] = a["versions"][-1].get("n")
            for c in a.get("comments") or []:  # (what was written: taken now)
                c["pending"] = False
            a.pop("_comment", None)
        return True

    def deliver_for(self, s):
        """(server's lock held) Deliver the next waiting Inbox answer for s now that its turn ended, urgent first,
        before queued turns claim the session."""
        if s.busy or s.deleting or s.meta.get("archived"):
            return
        with self.lock:
            due = [a for a in self.asks.values()
                   if a["session"] == s.id and a.get("_tell") and not self.waiters.get(a["id"])]
        due.sort(key=lambda a: (not a.get("_urgent"), (a.get("answer") or {}).get("at") or 0))
        for a in due:
            if self._deliver_one(a, force=False):
                self.save()
                self.tell(a)
                return

    def deliver(self):
        """Each chat's asks answered and not yet told it (_tell), sent it, one at a time, once it's idle (the host's
        watch comes by again for the rest), as a message from the Inbox: its model's next turn. One its model waits on
        (inbox_wait) is its wait's to give."""
        srv, changed = self.server, []
        with srv.lock:
            with self.lock:
                due = [a for a in self.asks.values() if a.get("_tell") and not self.waiters.get(a["id"])]
            for a in sorted(due, key=lambda a: (not a.get("_urgent"), (a.get("answer") or {}).get("at") or 0)):
                if self._deliver_one(a, force=False):
                    changed.append(a)
        if changed:
            self.save()
            for a in changed:
                self.tell(a)

    def masked(self, rid, st):
        """A run's asks (rid's, its store st) masked again as a secret of it is kept: each version's body, title,
        buttons, form and pictures' names; the heads told."""
        with self.lock:
            mine = [a for a in self.asks.values() if a.get("run") == rid]
            for a in mine:
                a["versions"] = [st.mask_ask(rid, v) for v in a["versions"]]
        if mine:
            self.save()
            for a in mine:
                self.tell(a)

    def run_over(self, rid):
        """A run ended: its asks still waiting, stopped; those it's done with (answered, withdrawn), let go of."""
        changed, dropped = [], False
        with self.lock:
            for a in list(self.asks.values()):
                if a["run"] != rid:
                    continue
                if a["status"] == "waiting":
                    a.update(status="stopped", proposal=None, sent_to=None, sent_to_name=None)
                    changed.append(a)
                elif a["status"] in ("answered", "withdrawn") and not dismissed(a):  # (one lately: kept, Dismissed,
                    del self.asks[a["id"]]                                          # till it's old)
                    dropped = True
        if changed or dropped:
            self.save()
        for a in changed:
            self.tell(a)

    # ---- a head's (or a Bot's)
    def _find(self, conn, msg, write=True):
        """(the ask msg names, its Bot's Session or None): ValueError if there's none, or conn may not manage the
        asking Bot (or, a Bot it's been sent to, that Bot)."""
        with self.lock:
            ask = self.asks.get(msg.get("ask"))
        srv = self.server
        if ask is None:
            raise ValueError(wording.say("inbox.no_ask", ask=str(msg.get("ask"))))
        with srv.lock:
            s = srv.sessions.get(ask["session"])
            sent = srv.sessions.get(ask.get("sent_to") or "")
            rule = "manage_write" if write else "manage_read"
            forwarded = ask.get("sent_to") and msg.get("as") == ask["sent_to"] and ask.get("_sent_to_host") and \
                ask["_sent_to_host"] in (getattr(conn, "origin", None), getattr(conn, "member", None))  # (a Bot on
            # another host it's forwarded to, through its host: its answer, #436)
            if not srv.access.allowed(conn, rule, s) and not (sent is not None and conn.acting == sent.id) and \
                    not forwarded:
                raise ValueError(wording.say("inbox.no_ask", ask=str(msg.get("ask"))))
        return ask, s

    def save_draft(self, conn, msg):
        """draft_save of an ask's box (ask): its draft kept as drafts.save has it (as a chat's is), and told every other
        subscribed head that may write back to it (draft_changed); the reply's op and fields. Gone with its ask."""
        ask, s = self._find(conn, msg)
        with self.lock:
            kind, fields, draft = drafts.save(ask.get("_draft"), msg)
            if draft is not None:
                ask["_draft"] = draft
        if draft is not None:
            self.save()
            srv = self.server
            with srv.lock:
                conns = [c for c in srv.conns if c is not conn and c.subscribed and
                         srv.access.allowed(c, "manage_write", s)]
            for c in conns:
                c.send({"op": "draft_changed", "ask": ask["id"], "draft": draft})
        return kind, ({"ask": ask["id"], **fields} if "draft" in fields else fields)

    def picture(self, conn, msg):
        ask, _s = self._find(conn, msg, write=False)
        n = msg.get("version")
        if not isinstance(n, int) or not 1 <= n <= len(ask["versions"]):
            raise ValueError(f"no version {n}")
        p = next((p for p in ask["versions"][n - 1]["pictures"] if p["name"] == msg.get("name")), None)
        if p is None:
            raise ValueError(f"no picture {msg.get('name')}")
        with open(os.path.join(self.folder, "pictures", p["sha"]), "rb") as f:
            return {"mime": p["mime"], "data": base64.b64encode(f.read()).decode()}

    def question(self, s, rid, inp):
        """(server's lock held) A chat's model asked the person questions (its AskUserQuestion call, waiting as
        permission request rid): an ask of the chat's for them, answered here or in the chat (BaudeInternal#477)."""
        msg = question_version(inp)
        if msg is None:
            return
        version = self.version(msg)
        bot = (s.meta.get("bot") or {}).get("name") or None
        ask = {"id": uuid.uuid4().hex[:16], "session": s.id, "bot": bot, "chat": chat_of(s), "task": None,
               "task_name": None, "run": None, "at": version["at"], "status": "waiting", "versions": [version],
               "proposal": None, "sent_to": None, "sent_to_name": None, "answer": None, "question": rid,
               "_question_input": inp}
        with self.lock:
            self.asks[ask["id"]] = ask
        self.save()
        self.tell(ask)

    def question_closed(self, sid, rid, answered):
        """(server's lock held) A chat's questions answered (answered) in the chat, or gone unanswered (its turn
        over, its agent gone, nobody there in time): its ask so too."""
        with self.lock:
            ask = next((a for a in self.asks.values() if a.get("question") == rid and a["session"] == sid
                        and a["status"] == "waiting"), None)
            if ask is None:
                return
            now = time.time()
            if answered:
                ask["answer"] = {"button": -1, "label": wording.say("asks.answered_in_chat"), "values": {}, "by": None,
                                 "at": now}
            ask.update(status="answered" if answered else "stopped", proposal=None, sent_to=None, sent_to_name=None,
                       _done=now)
        self.save()
        self.tell(ask)

    def _answer_question(self, ask, msg):
        """A press of a question's ask: its chat's call given the answers (Skip: declined), then answered here."""
        with self.lock:
            if ask["status"] != "waiting":
                raise ValueError(wording.say("inbox.not_waiting"))
            v, n, values = self._picked(ask, msg)
        answers = question_answers(ask.get("_question_input") or {}, v, n, values)
        self.server.answer_question(ask["session"], ask["question"], answers)
        with self.lock:
            ask["answer"] = {"button": n, "label": v["buttons"][n]["label"], "values": values, "by": None,
                             "at": time.time()}
            ask.update(status="answered", proposal=None, sent_to=None, sent_to_name=None, _done=ask["answer"]["at"])
        self.save()
        self.tell(ask)
        return {"ask": ask["id"]}

    def _picked(self, ask, msg):
        """(lock held) The version pressed, its button and its form's values, or ValueError."""
        v = ask["versions"][-1]
        if msg.get("version") is not None and msg["version"] != v.get("n", len(ask["versions"])):
            raise ValueError(wording.say("inbox.changed"))
        n = msg.get("button")
        if not isinstance(n, int) or isinstance(n, bool) or not 0 <= n < len(v["buttons"]):
            raise ValueError(wording.say("inbox.no_button", n=str(n)))
        values = {}
        if v["form"]:
            given = {**{f["name"]: f["default"] for f in v["form"] if "default" in f}, **(msg.get("values") or {})}
            values, wrong = answered(given, v["form"])
            if wrong:
                raise ValueError(wrong)
        return v, n, values

    def press(self, conn, msg):
        ask, _s = self._find(conn, msg)
        if ask.get("question"):  # (the person's, or a Bot's it was routed to: its chat's call answered, as one)
            return self._answer_question(ask, msg)
        by = None
        if msg.get("as") is not None:  # (a Bot's answer_ask: the asking task's Bot, or one it's been sent to)
            if msg["as"] not in (ask["session"], ask.get("sent_to")) or \
                    conn.acting is not None and conn.acting != msg["as"]:
                raise ValueError(wording.say("inbox.no_ask", ask=ask["id"]))
            with self.server.lock:
                b = self.server.sessions.get(msg["as"])
                by = ((b.meta.get("bot") or {}).get("name") if b is not None else None) or \
                    (ask.get("sent_to_name") if msg["as"] == ask.get("sent_to") else None) or "Bot"
        with self.lock:
            if ask["status"] != "waiting":
                raise ValueError(wording.say("inbox.not_waiting"))
            v, n, values = self._picked(ask, msg)
            if by is not None and msg["as"] != ask.get("sent_to"):  # (the asking Bot's, after a person wrote to it:
                ask["proposal"] = {"model": by, "name": by, "status": "ready", "button": n,  # a proposal, for the
                                   "values": values, "text": None}  # person to confirm, as a model's is)
                done = None
            else:
                done = ask["answer"] = {"button": n, "label": v["buttons"][n]["label"], "values": values, "by": by,
                                        "at": time.time()}
                ask.update(status="answered", proposal=None, sent_to=None, sent_to_name=None)
                if is_chats(ask):  # (told its chat: its model's wait, or its next turn, deliver)
                    ask.update(_tell=True, _done=done["at"])
        self.save()
        if done is not None and is_chats(ask):
            self.server.woken.set()
        st = self.server.tasks.stores.get(ask["session"])
        if done is not None and st is not None and ask["run"] in st.runs:
            st.log(ask["run"], "answer", done["label"] + (" " + json.dumps(values) if values else ""),
                   values=values or None)
        self.tell(ask)
        return {"ask": ask["id"]}

    def revise(self, conn, msg):
        """A new version: the asking run's script's (run, token), or the asking Bot's own (its revise_ask tool), or
        anyone's who may manage the Bot."""
        if msg.get("run") is not None:
            ask, _held, st = self._run_ask(msg)
            msg, by = st.mask_ask(msg["run"], msg) if st is not None else msg, None
        elif (self.asks.get(msg.get("ask")) or {}).get("question"):
            raise ValueError("a chat's questions are its model's call's: they aren't revised")
        else:
            ask, s = self._find(conn, msg)
            by = ((s.meta.get("bot") or {}).get("name") if s is not None else None) or None
        own = msg.get("run") is not None or is_chats(ask) and conn.acting == ask["session"] and conn.task is None
        with self.lock:
            reopens = own and ask["status"] == "answered"  # (its run, or its chat, asks again: one ask)
            before = ask.get("answer") if reopens and ask.get("_tell") else None  # (an answer it wasn't told yet)
            if ask["status"] != "waiting" and not reopens:
                raise ValueError(wording.say("inbox.not_waiting"))
            version = self.version(msg, ask["versions"][-1], by)
            ask["versions"] = [*ask["versions"], version]
            if len(ask["versions"]) > VERSIONS_MAX:
                ask["versions"] = ask["versions"][:1] + ask["versions"][-(VERSIONS_MAX - 1):]
            ask.update(status="waiting", answer=None, proposal=None)  # (answered for the version before: asked again,
            ask.pop("_tell", None)  # if it's wanted)
            n = len(ask["versions"])
        self.save()
        self.tell(ask)
        return {"ask": ask["id"], "version": n, **({"answered": before} if before else {})}

    def thread_reply(self, conn, msg):
        """The asking chat's answer to what the person wrote under its ask (its reply_ask tool, BaudeInternal#478): a
        short text in the ask's thread, the ask waiting on their press again, as it was. Only the asking chat's own,
        and only to words the person wrote: an agent never starts a thread."""
        ask, s = self._find(conn, msg)
        text = msg.get("text") if isinstance(msg.get("text"), str) else ""
        if not text.strip():
            raise ValueError("nothing to reply")
        if ask.get("question") or not is_chats(ask) or conn.acting != ask["session"] or conn.task is not None:
            raise ValueError(wording.say("inbox.reply_not_yours"))
        with self.server.lock:
            by = ((s.meta.get("bot") or {}).get("name") or s.listing().get("title")) if s is not None else None
        with self.lock:
            if ask["status"] not in ("waiting", "answered") or not any(
                    not c.get("by") for c in ask.get("comments") or []):
                raise ValueError(wording.say("inbox.reply_nothing_written"))
            if any(c.get("pending") for c in ask["comments"]) or ask["status"] == "answered" and \
                    (ask.get("answer") or {}).get("button", -1) != -1:  # (words of theirs it's yet to take, or a press:
                raise ValueError(wording.say("inbox.reply_answered_since"))  # theirs comes first, never lost to it)
            now = time.time()
            ask["comments"].append({"id": str(uuid.uuid4()), "text": text[:REPLY_MAX], "at": now, "pending": False,
                                    "by": by or "?"})
            ask.update(status="waiting", answer=None, proposal=None)  # (theirs to press again)
            for k in ("_tell", "_comment", "replied"):
                ask.pop(k, None)
        self.save()
        self.tell(ask)
        return {"ask": ask["id"]}

    def remove(self, conn, msg):
        ask, _s = self._find(conn, msg)
        with self.lock:
            if ask["status"] != "stopped":
                raise ValueError(wording.say("inbox.not_stopped"))
            del self.asks[ask["id"]]
        self.save()
        self.tell(ask, removed=True)
        return {"ask": ask["id"]}

    def say(self, conn, msg):
        """What a person wrote in an ask's box: sent the asking task's Bot as their message, the ask under it."""
        started = time.monotonic()  # (how long each part took, logged when it's slow: BaudeInternal#560)
        ask, s = self._find(conn, msg)
        text = msg.get("text") if isinstance(msg.get("text"), str) else ""
        if ask.get("question"):  # (its questions answered in words: its chat's call told them, not answered)
            if not text.strip():
                raise ValueError("nothing to send")
            if ask["status"] != "waiting":
                raise ValueError(wording.say("inbox.not_waiting"))
            self.server.answer_question(ask["session"], ask["question"], None, said=text[:TEXT_MAX])
            with self.lock:
                now = time.time()
                ask["answer"] = {"button": -1, "label": "", "values": {}, "text": text[:TEXT_MAX], "by": None,
                                 "at": now}
                ask.update(status="answered", proposal=None, sent_to=None, sent_to_name=None, _done=now)
            self.save()
            self.tell(ask)
            return {"ask": ask["id"]}
        blocks = (msg.get("attachments") or [])[:ATTACHMENTS_MOST]  # (#546)
        if any(isinstance(b, dict) and b.get("type") == "document" for b in blocks):
            with self.server.lock:  # (a PDF only to a chat whose agent reads one: Claude's; Codex's and the rest's
                asking = self.server.sessions.get(ask["session"])  # take images only, the answer stuck otherwise)
            if asking is not None and models.model_program(asking.meta.get("model")) != "claude":
                raise ValueError("this chat's model takes images, not PDFs")
        kept = [self._attachment(b) for b in blocks]
        if not text.strip() and not kept:
            raise ValueError("nothing to send")
        n = ask["versions"][-1].get("n")
        srv = self.server
        waited = time.monotonic()
        with srv.lock:
            waited = time.monotonic() - waited
            s = srv.sessions.get(ask["session"])
            if s is None or s.deleting:
                raise ValueError(wording.say("host_errors.no_task"))
            if is_chats(ask) and s.meta.get("archived"):  # (not started again by it)
                raise ValueError(wording.say("inbox.chat_archived"))
            busy = bool(s.busy)
        now = time.time()
        with self.lock:  # (written back to: answered in words, as a button answers it, out of the Inbox's top: told its
            # asker as a button's answer is (deliver), Pending till it's taken; revised, it's back. A task's script
            # given the words, its Bot told them, the ask itself too the first time it's told of this version)
            if ask["status"] not in ("waiting", "answered"):
                raise ValueError(wording.say("inbox.not_waiting"))
            cid = str(uuid.uuid4())
            comments = ask.setdefault("comments", [])
            comments.append({"id": cid, "text": text[:TEXT_MAX], "at": now, "pending": True,
                             **({"attachments": kept} if kept else {})})
            combined = "\n\n".join(c["text"] for c in comments if c.get("pending") and c.get("text"))[:TEXT_MAX]
            ask["replied"] = n
            ask["answer"] = {"button": -1, "label": "", "values": {}, "text": combined, "by": None, "at": now}
            ask.update(status="answered", proposal=None, sent_to=None, sent_to_name=None, _done=now, _tell=True,
                       _comment=cid)
        st = srv.tasks.stores.get(ask["session"])
        if st is not None and ask.get("run") in st.runs:
            st.log(ask["run"], "answer", text[:200])
        saving = time.monotonic()
        self.save()
        telling = time.monotonic()
        self.tell(ask)
        done = time.monotonic()
        if done - started > SLOW_S:
            srv.log(f"inbox_say {ask['id']}: {done - started:.2f}s (the host's lock waited {waited:.2f}s, saved "
                    f"{telling - saving:.2f}s, heads told {done - telling:.2f}s)")
        srv.woken.set()  # (told once its asker's idle: deliver)
        if not busy:
            self.deliver_soon()
        return {"ask": ask["id"]}

    def deliver_soon(self):
        """deliver, after the request that answered an ask's been answered: a chat started for it (the host's lock
        held while its agent starts) doesn't hold up the person's reply (BaudeInternal#560)."""
        def go():
            try:
                self.deliver()
            except Exception as e:  # noqa: BLE001 (the watch tries again: said in the host's log, not lost)
                self.server.log(f"inbox: delivering answers: {type(e).__name__}: {e}")
        threading.Thread(target=go, daemon=True, name="inbox-deliver").start()

    def _attachment(self, block):
        """An image or PDF a person attached to what they wrote (a chat box's content block, base64): its bytes kept
        with the asks' pictures, {kind, media_type, name, sha, size}; ValueError for anything else, or too big."""
        src = block.get("source") if isinstance(block, dict) else None
        kind = block.get("type") if isinstance(block, dict) else None
        if kind not in ("image", "document") or not isinstance(src, dict) or src.get("type") != "base64":
            raise ValueError("only images and PDFs can be attached here")
        mime = src.get("media_type") or ""
        if kind == "image" and not mime.startswith("image/") or kind == "document" and mime != "application/pdf":
            raise ValueError("only images and PDFs can be attached here")
        if not isinstance(src.get("data"), str) or len(src["data"]) > ATTACHMENT_MAX * 4 // 3 + 4:  # (before it's
            raise ValueError(wording.say("inbox.too_big", name=block.get("title") or kind, max=ATTACHMENT_MAX))  # read)
        try:
            data = base64.b64decode(src.get("data") or "", validate=True)
        except (ValueError, TypeError):
            raise ValueError("an attachment that isn't base64") from None
        if len(data) > ATTACHMENT_MAX:
            raise ValueError(wording.say("inbox.too_big", name=block.get("title") or kind, max=ATTACHMENT_MAX))
        sha = self._keep(data)
        return {"kind": kind, "media_type": src.get("media_type") or "", "name": block.get("title") or "",
                "sha": sha, "size": len(data)}

    def _block(self, kept):
        """A kept attachment as its agent's sent it (a content block), None if its bytes are gone."""
        try:
            with open(os.path.join(self.folder, "pictures", kept["sha"]), "rb") as f:
                data = base64.b64encode(f.read()).decode()
        except OSError:
            return None
        src = {"type": "base64", "media_type": kept.get("media_type") or "", "data": data}
        return {"type": kept["kind"], "source": src, **({"title": kept["name"]} if kept["kind"] == "document" and
                                                            kept.get("name") else {})}

    def dismiss(self, conn, msg):
        """An ask the person's dismissed, unanswered: out of the Inbox's top (Dismissed), its asker told so, and that
        it may raise it again if it's important (answer_said's <dismissed>); a task's script given that (button -2).
        quiet: its asker never told (to it, it's still waiting: asker_sees)."""
        ask, _s = self._find(conn, msg)
        now, hush = time.time(), bool(msg.get("quiet"))
        if ask.get("question"):  # (its chat's questions: declined, as Skip does; nothing to tell it after)
            if ask["status"] != "waiting":
                raise ValueError(wording.say("inbox.not_waiting"))
            self.server.answer_question(ask["session"], ask["question"], None)
            hush = True
        with self.lock:
            if ask["status"] != "waiting":
                raise ValueError(wording.say("inbox.not_waiting"))
            ask["answer"] = {"button": -2, "label": "", "values": {}, "dismissed": True, "by": None, "at": now,
                             **({"quiet": True} if hush else {})}
            ask.update(status="answered", proposal=None, sent_to=None, sent_to_name=None, _done=now, _tell=not hush)
            if hush:
                ask.pop("_tell", None)
        st = self.server.tasks.stores.get(ask["session"])
        if st is not None and ask.get("run") in st.runs:
            st.log(ask["run"], "answer", "dismissed quietly" if hush else "dismissed")
        self.save()
        self.tell(ask)
        self.server.woken.set()
        self.deliver_soon()
        return {"ask": ask["id"]}

    def delivered(self, s, ids=None, before=None):
        """Comments taken into the asking chat's turn, as its messages are taken or its turn ends."""
        changed = []
        with self.lock:
            for ask in self.asks.values():
                if ask["session"] != s.id or ask.get("_tell"):
                    continue
                for comment in ask.get("comments") or []:
                    if comment.get("pending") and (ids is not None and comment["id"] in ids or
                                                   before is not None and comment["at"] < before):
                        comment["pending"] = False
                        changed.append(ask)
        if changed:
            self.save()
            for ask in set(a["id"] for a in changed):
                self.tell(self.asks[ask])

    def send_now(self, conn, msg):
        """Deliver a pending comment to its asking chat immediately: straight into the chat when idle or on a steering
        model (taken into its turn), or interrupting and prioritizing delivery on a
        non-steering model."""
        ask, _s = self._find(conn, msg)
        cid = msg.get("comment")
        with self.lock:
            pending = [c for c in ask.get("comments") or [] if c.get("pending")]
            if not pending or (cid is not None and not any(c["id"] == cid for c in pending)):
                raise ValueError("no pending comment")
            if ask.get("status") != "answered" or not isinstance(ask.get("answer"), dict):
                raise ValueError("the ask isn't answered: it was revised since")
            ask["_tell"] = True
        with self.server.lock:
            sent = self._deliver_one(ask, force=True)
        self.save()
        if sent:
            self.tell(ask)
        else:
            self.server.woken.set()
        return {"ask": ask["id"]}

    def route(self, conn, msg):
        """A model asked to answer (its answer a proposal, for the person to confirm), a Bot sent the ask to answer,
        or (neither) the model's answer let go of."""
        ask, _s = self._find(conn, msg)
        with self.lock:
            if ask["status"] != "waiting":
                raise ValueError(wording.say("inbox.not_waiting"))
        if msg.get("bot") and msg.get("bot_host") and msg["bot_host"] != self.server.me["id"]:
            return self._forwarded(ask, msg)  # (a Bot on another host: the head delivers it there, #436)
        if msg.get("bot"):
            return self._to_bot(conn, ask, msg["bot"], note=msg.get("note"))
        if msg.get("model"):
            return self._to_model(ask, msg["model"], msg.get("effort"))
        with self.lock:
            ask["proposal"] = None
        self.save()
        self.tell(ask)
        return {"ask": ask["id"]}

    def _sent_text(self, ask, note=None, host=None):
        """What a Bot an ask's forwarded to is told: the person's note, the ask, and how to answer it (host: the ask's,
        for a Bot on another)."""
        srv = self.server
        head = wording.say("inbox.chat_sent", chat=ask.get("chat") or "", ask=ask["id"]) if is_chats(ask) else \
            wording.say("inbox.bot_sent", task=ask["task_name"], ask=ask["id"], bot=ask.get("bot") or "Bot")
        if host:
            head += " " + wording.say("inbox.sent_host", host=srv.me["name"], id=srv.me["id"])
        return "\n\n".join([*([wording.say("inbox.forward_note", note=note.strip())] if (note or "").strip() else []),
                              head, said(ask)])

    def _forwarded(self, ask, msg):
        """An ask forwarded to a Bot on another host: kept as sent to it (its answer_ask, with this host, answers it);
        the text it's to be told given back for the head to deliver there."""
        with self.lock:
            ask.update(sent_to=msg["bot"], sent_to_name=msg.get("bot_name") or "Bot", _sent_to_host=msg["bot_host"])
        self.save()
        self.tell(ask)
        return {"ask": ask["id"], "deliver": self._sent_text(ask, msg.get("note"), host=True)}

    def _to_bot(self, conn, ask, sid, note=None):
        srv = self.server
        with srv.lock:
            b = srv.sessions.get(sid)
            if b is None or b.deleting or not b.meta.get("bot") or not srv.access.allowed(conn, "manage_write", b):
                raise ValueError(f"no Bot {sid} here")
            name = (b.meta.get("bot") or {}).get("name") or "Bot"
            text = self._sent_text(ask, note)
            if is_chats(ask):
                sender = {"kind": "bot" if ask.get("bot") else "chat", "name": ask.get("chat") or "",
                          "host": srv.me["id"], "host_name": srv.me["name"], "session": ask["session"]}
            else:
                sender = {"kind": "host", "name": wording.say("tasks.sender", name=ask["task_name"]),
                          "host": srv.me["id"], "host_name": srv.me["name"], "session": ask["session"],
                          "task": ask["task"], "run": ask["run"]}
            srv.take_input(None, b, {"type": "user", "uuid": str(uuid.uuid4()),
                                     "message": {"role": "user", "content": text}}, sender)
        with self.lock:
            ask.update(sent_to=sid, sent_to_name=name)
        self.save()
        self.tell(ask)
        return {"ask": ask["id"]}

    def _to_model(self, ask, model, effort=None):
        srv = self.server
        if not srv.can_run(model):
            raise ValueError(wording.say("host_errors.cant_run", host=srv.me["name"], model=model))
        listed = (srv.info() or {}).get("models") or ()
        name = providers.model_name(model, listed)
        with self.lock:
            ask["proposal"] = {"model": model, "name": name, "status": "answering", "button": None, "values": None,
                               "text": None}
        self.save()
        self.tell(ask)
        prompt = wording.say("inbox.model_prompt") + "\n\n" + said(ask)

        key = uuid.uuid4().hex  # (its session known by it as soon as it's made: its turn may end before start's back)
        with self.lock:
            self.proposing[key] = ask["id"]

        def start():
            try:
                srv.start({"prompt": prompt, "model": model, "effort": effort, "ephemeral": True, "mode": "default",
                           "ask_timeout": 1, "ask_default": "deny", "start_key": key,
                           "title": title_of(ask["versions"][-1])[:60]})
            except Exception as e:  # noqa: BLE001 (said on the ask)
                with self.lock:
                    self.proposing.pop(key, None)
                self._proposed(ask["id"], None, f"{type(e).__name__}: {e}")
        threading.Thread(target=start, daemon=True, name="inbox-model").start()
        return {"ask": ask["id"]}

    def _proposed(self, aid, text, failed=None):
        """A model's answer to the ask aid (what it said), or why it failed: its proposal."""
        with self.lock:
            ask = self.asks.get(aid)
            p = (ask or {}).get("proposal")
            if ask is None or p is None or p["status"] != "answering" or ask["status"] != "waiting":
                return
            v = ask["versions"][-1]
            got = None
            if failed is None:
                start, end = (text or "").find("{"), (text or "").rfind("}")
                try:
                    got = json.loads(text[start:end + 1]) if 0 <= start < end else None
                except ValueError:
                    got = None
            button = got.get("button") if isinstance(got, dict) else None
            if isinstance(button, str):  # (a label for an index)
                button = next((i for i, b in enumerate(v["buttons"]) if b["label"] == button), None)
            if not isinstance(button, int) or isinstance(button, bool) or not 0 <= button < len(v["buttons"]):
                p.update(status="failed", text=failed or (text or "").strip()[:500] or "no answer")
            else:
                values, _wrong = answered((got or {}).get("values") or {}, v["form"]) if v["form"] else ({}, None)
                if values is None:  # (what fits of what it filled)
                    values = {}
                    for f in v["form"]:
                        try:
                            values[f["name"]] = answered({f["name"]: got["values"][f["name"]]}, [f])[0][f["name"]]
                        except (KeyError, TypeError, IndexError):
                            pass
                why = got.get("why") if isinstance(got.get("why"), str) else None
                p.update(status="ready", button=button, values=values, text=(why or "").strip()[:1000] or None)
        self.save()
        self.tell(ask)

    def turn_over(self, s, msg):
        """(server's lock held) A session's turn ended: one asked to answer an ask, its answer taken, and let go of; a
        chat with an answer to be told, told it now it's idle (the watch woken: deliver). Its model's waits end."""
        self._ended(s.id)
        with self.lock:
            aid = self.proposing.pop(s.meta.get("start_key") or "", None)
            if any(a.get("_tell") and a["session"] == s.id for a in self.asks.values()):
                self.server.woken.set()  # (an answer to tell it, now it's idle: deliver)
        if aid is None:
            return
        failed = str(msg.get("result") or "error") if msg.get("is_error") else None
        threading.Thread(target=self._proposed, args=(aid, str(msg.get("result") or ""), failed), daemon=True,
                         name="inbox-proposed").start()
        self.server.drop_ephemeral(s)

    def agent_gone(self, s):
        """(server's lock held) A session asked to answer an ask ended before it answered: failed; its model's waits
        on its own asks end."""
        self._ended(s.id)
        with self.lock:
            aid = self.proposing.pop(s.meta.get("start_key") or "", None)
        if aid is not None:
            threading.Thread(target=self._proposed, args=(aid, None, wording.say("tasks.agent_gone")), daemon=True,
                             name="inbox-proposed").start()

    # ---- the wire
    def op(self, conn, msg, reply):
        """One of the Inbox's ops (OPS): answered with reply; the ones that wait, on a thread of their own."""
        op = msg["op"]

        def run(fn, kind):
            try:
                reply(kind, **fn())
            except Exception as e:  # noqa: BLE001 (what's wrong said to whoever asked: Elsewhere, a disabled
                reply("error", error=str(e) or type(e).__name__)  # subscription, a bad field)

        if op in SCRIPT_OPS and msg.get("run") is not None or op == "inbox_revise" and msg.get("run") is not None:
            if conn.origin is not None or conn.member is not None:  # (a task's script: this machine's socket only)
                return conn.send(self.server.access.refused(msg.get("req"), "shell"))
        if op in SCRIPT_OPS and msg.get("run") is None and conn.origin is not None:  # (a chat's own tools: on its
            return conn.send(self.server.access.refused(msg.get("req"), "manage_write"))  # host's own socket)
        if op == "inbox":
            return reply("inbox_reply", asks=self.listing(conn))
        if op == "draft_save":  # (an ask's box's draft: kept as a chat's is, at once)
            try:
                kind, fields = self.save_draft(conn, msg)
            except ValueError as e:
                return reply("error", error=str(e))
            return reply(kind, **fields)
        table = {"inbox_raise": (lambda: self.raise_(conn, msg), "inbox_raised"),
                 "inbox_revise": (lambda: self.revise(conn, msg), "inbox_raised"),
                 "inbox_thread_reply": (lambda: self.thread_reply(conn, msg), "inbox_done"),
                 "inbox_withdraw": (lambda: self.withdraw(conn, msg), "inbox_done"),
                 "inbox_wait": (lambda: self.wait(conn, msg), "inbox_answered"),
                 "inbox_press": (lambda: self.press(conn, msg), "inbox_done"),
                 "inbox_route": (lambda: self.route(conn, msg), "inbox_done"),
                 "inbox_say": (lambda: self.say(conn, msg), "inbox_done"),
                 "inbox_dismiss": (lambda: self.dismiss(conn, msg), "inbox_done"),
                 "inbox_send_now": (lambda: self.send_now(conn, msg), "inbox_done"),
                 "inbox_remove": (lambda: self.remove(conn, msg), "inbox_done"),
                 "inbox_picture": (lambda: self.picture(conn, msg), "inbox_picture_data")}
        fn, kind = table[op]
        threading.Thread(target=run, args=(fn, kind), daemon=True, name=op).start()
        return None
