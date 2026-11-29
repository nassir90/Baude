"""boxdraft — a text box's draft kept by its host (BoxDraft): a chat's box (draft_save's session: WindowDrafts), or an
Inbox ask's box (its ask: inboxview.AskPage), the same on every head that shows it, on any machine.

What's written here and its host hasn't taken yet is dirty: typed, pasted or put back in the box by hand, till its
host answers a save of that very text. Saved SAVE_MS after typing stops (typed), at once as the box is emptied (a
message sent or queued) and as the box is left (flush); another head's save comes as draft_changed (came). The last
write wins: one that comes while this box is dirty or has a save on its way is held (held), and put in once it's
neither, if its host had it after this box's. Typing its host never took is never replaced by another's write: a save
it refused as too long (DRAFT_CHARS_MAX) stays this box's, not saved again, another's write held as before; one it
couldn't be given is saved again RETRY_MS later, twice as long each time, RETRIES times, another's write held
meanwhile, and as the box's host is back (reattached). Each send that empties the box is one of its own (typed's
enter_id): its save empties its host's draft and starts the draft's next epoch. Nothing written before a send comes
back: its host refuses a save of an earlier epoch (stale_draft), and every box drops a write of one; typing here from
before another head's send keeps only what was typed here, what its host had then (and has sent) taken out of it
(rebase). The phone's HostDraft is this, in Kotlin."""
import uuid

from gi.repository import GLib

from baudelib import wire


def moved_offset(old, new, at):
    """Where offset at in old is in new, the change between them the part neither's start nor end shares."""
    start, most = 0, min(len(old), len(new))
    while start < most and old[start] == new[start]:
        start += 1
    end = 0
    while end < most - start and old[-1 - end] == new[-1 - end]:
        end += 1
    if at <= start:
        return at
    if at >= len(old) - end:
        return at + len(new) - len(old)
    return len(new) - end


def after_send(base, typed, now):
    """(the box written in from base, its host's draft then, as typed; its draft emptied by a send since, now what it
    has) What the box keeps: now, and what was typed here into base (the part base's start and end don't share), not
    base's own text, sent."""
    start, most = 0, min(len(base), len(typed))
    while start < most and base[start] == typed[start]:
        start += 1
    end = 0
    while end < most - start and base[-1 - end] == typed[-1 - end]:
        end += 1
    mine = typed[start:len(typed) - end].strip() if base else typed
    return "\n\n".join(p for p in (now, mine) if p.strip())


def fresh(key, dirty=False):
    """A box's state as it's opened for key (what its draft's kept under): hd's."""
    return {"sid": key, "rev": 0, "text": None, "flight": 0, "held": None, "dirty": dirty, "failed": False,
            "tries": 0, "epoch": 0, "base": "", "typed_in": 0, "sent": None}


class BoxDraft:
    """One box's draft, as its host keeps it. field: what its draft_save names it by ("session", "ask"); current():
    the key the box is for now (None: none); host(): what its saves go to (a Remote: request(msg, done)), or None as
    its host can't keep it; read(): the box's markdown; text(): its text, caret(): its caret ([start, end]),
    put(text, caret): text in it, not counted as typed; paused(): typing that's not the box's own (a chat's revert);
    left(key, text): a save of text taken after the box was left for another key."""
    SAVE_MS, RETRY_MS, RETRIES = 400, 1000, 3

    def __init__(self, field, current, host, read, text, caret, put, paused=lambda: False, left=lambda k, t: None):
        self.field, self.current, self.host, self.read, self.text, self.caret = field, current, host, read, text, caret
        self.put, self.paused, self.left = put, paused, left
        self.head = str(uuid.uuid4())  # (this box, as its saves say it: draft_save's head)
        self.hd = {"sid": None}  # ({sid (its key), rev (the last its host's said), text (the markdown it has), dirty,
        # flight (saves on their way), held (another's, held), failed (its last save not given to its host, nothing
        # typed since: saved again), tries (saves made again since one was last taken), epoch (the last its host's
        # said, or this box's own send's, to come), base (what its host had in it as this box's typing began),
        # typed_in (the epoch what's in the box was written in), sent ((id, epoch before it): this box's send, its
        # save not taken yet)})
        self.timer = self.retry = None

    def is_open(self):
        """Is hd the box's own now?"""
        return self.hd.get("sid") is not None and self.hd["sid"] == self.current()

    def open(self, d, dirty=False, epoch=0, base=""):
        """(the box just shown for current(); d: its host's draft, or None; dirty: what's in it was typed here, in
        epoch, from base, and its host hasn't taken it) Its host's draft in the box, unless what's here is dirty:
        that's saved to it instead. Its host with none, what's here is saved to it."""
        self.stop()
        self.hd = fresh(self.current(), dirty)
        if self.host() is None:
            return
        if not isinstance(d, dict):
            if self.read().strip():
                self.hd["dirty"] = True
                self.save()
            return
        now = d.get("epoch") or 0
        self.hd.update(rev=d.get("rev") or 0, text=d.get("text") or "", epoch=now, base=d.get("text") or "",
                       typed_in=now)
        if dirty and epoch < now:  # (typed before a send since: only what was typed here)
            self.put(after_send(base, self.read(), self.hd["text"]), None)
        if dirty and self.read() != self.hd["text"]:
            return self.save()
        self.hd["dirty"] = False
        self.put_text(self.hd["text"])

    def reattached(self, d):
        """(its host back) What's been typed since its host last took it saved to it; else d, what it has, if it's had
        a write since."""
        if not self.is_open() or self.host() is None:
            return
        if self.hd["dirty"]:
            return self.save()
        self.came(d)

    def put_text(self, text):
        """text in the box, the caret and selection carried over the change, unless that's what's there."""
        self.hd["text"] = text
        if self.read() != text:
            old = self.text()
            self.put(text, [moved_offset(old, text, c) for c in self.caret()])

    def stop(self):
        """The save on its way after typing stops, and one to be made again, not made."""
        if self.timer is not None:
            GLib.source_remove(self.timer)
            self.timer = None
        self.stop_retry()

    def stop_retry(self):
        """A save to be made again, not made (also as the box's window is closed)."""
        if self.retry is not None:
            GLib.source_remove(self.retry)
            self.retry = None

    def typed(self, enter_id=None):
        """(the box's text changed by hand; enter_id: the send that emptied it, if one did) Dirty, and saved to its
        host SAVE_MS after typing stops, at once as it's emptied; written back to what its host has, clean."""
        self.stop()
        if self.paused() or not self.is_open():
            return
        text, hd = self.read(), self.hd
        hd.update(failed=False, tries=0)
        if text.strip():
            hd.update(sent=None, typed_in=hd["epoch"])
        elif enter_id and (hd["sent"] or (None,))[0] != enter_id:  # (emptied by a send: the next epoch's, and
            hd.update(sent=(enter_id, hd["epoch"]), epoch=hd["epoch"] + 1, base="")  # nothing from before it
            hd["typed_in"] = hd["epoch"]  # written back)
        else:
            hd["typed_in"] = hd["epoch"]
        if text == hd["text"] and not hd["sent"]:
            hd["dirty"] = False
            return self.release_held()
        hd["dirty"] = True
        if self.host() is None:
            return
        self.timer = GLib.timeout_add(0 if not text.strip() else self.SAVE_MS, self.due)  # (emptied: on the main
        # loop's next turn, so text put in its place at once, as set_text does, goes instead)

    def due(self):
        self.timer = None
        self.save()
        return False

    def flush(self):
        """(the box being left, or the app restarting) Dirty typing saved to its host now; whether it's still dirty
        (its host's answer not come yet, or it can't be told: saved again as it's opened)."""
        self.stop()
        if not self.is_open() or self.paused():
            return False
        if self.hd["dirty"] and self.host() is not None:
            self.save()
        return bool(self.hd["dirty"])

    def save(self):
        """The box's text saved to its host (draft_save): clean once its host's taken that very text and nothing's
        been typed since."""
        self.stop()
        r = self.host()
        if r is None:
            return
        hd, key, text = self.hd, self.current(), self.read()
        hd["text"], hd["failed"] = text, False
        hd["flight"] += 1
        sent = hd["sent"] if not text.strip() else None
        msg = {"op": "draft_save", self.field: key, "text": text, "head": self.head,
               "epoch": sent[1] if sent else hd["typed_in"], **({"sent": sent[0]} if sent else {})}

        def done(reply):
            hd["flight"] -= 1
            took = reply.get("op") == "draft_saved"
            stale = reply.get("code") == wire.STALE and isinstance(reply.get("draft"), dict)
            again = took and sent and reply["draft"].get("head") != self.head  # (that send's own, made again: its
            if took and not again:  # host's draft now, which another head may have written: that's come in below)
                d = reply["draft"]
                hd["rev"] = max(hd["rev"], d["rev"])
                if (d.get("epoch") or 0) >= hd.get("epoch", 0):
                    hd.update(epoch=d.get("epoch") or 0, base=d.get("text") or "")
            if (took or stale) and sent and hd.get("sent") == sent:
                hd["sent"] = None
            if self.hd is not hd:  # (left: what was kept of it clean, if this was what it had)
                if took:
                    self.left(key, text)
                return
            if again:
                if not hd["flight"] and self.timer is None and self.read() == text:
                    hd["dirty"] = False
                return self.came(reply["draft"])
            if stale:  # (written before a send since: its host's draft in, and only what was typed here: rebase)
                if (reply["draft"].get("epoch") or 0) >= hd["epoch"] and (reply["draft"].get("rev") or 0) >= hd["rev"]:
                    self.rebase(reply["draft"])
                return
            if not took:  # (not kept there: still dirty, this box's, and held against others'. Too long: stays so, as
                hd["text"] = None  # its host will never take it. Else saved again soon, and as it's opened or attached)
                if not hd["flight"] and self.timer is None and self.read() == text and \
                        reply.get("code") != wire.INVALID:
                    hd["failed"] = True
                    self.retry_save(text)
                return
            hd["tries"] = 0
            if not hd["flight"] and self.timer is None and self.read() == text:
                hd["dirty"] = False
                self.release_held()
        r.request(msg, done)

    def retry_save(self, text):
        """(a save of text its host didn't take) Saved again in a while, unless it's been tried RETRIES times, or the
        box has changed, another's write come or the box's been left meanwhile."""
        hd = self.hd
        if hd["tries"] >= self.RETRIES or self.retry is not None:
            return

        def again():
            self.retry = None
            if self.hd is hd and hd["failed"] and not hd["flight"] and self.timer is None and self.read() == text:
                self.save()
            return False
        self.retry = GLib.timeout_add(self.RETRY_MS << hd["tries"], again)
        hd["tries"] += 1

    def release_held(self):
        """Another head's write held while this box was dirty or saving, put in now it's neither."""
        hd = self.hd
        if (held := hd.get("held")) is not None and not hd["flight"] and not hd["dirty"] and self.timer is None:
            hd["held"] = None
            self.came(held)

    def came(self, d):
        """Its host's draft (another head's write, or as it's attached again) in the box, unless it's from before a
        send this box knows of. One of a later epoch than this box's typing: its own typing kept, and only that
        (rebase); else held while this box is dirty or saving."""
        hd = self.hd
        if not isinstance(d, dict) or not self.is_open() or (d.get("epoch") or 0) < hd["epoch"]:
            return  # (from before a send: what was sent, never back)
        if (d.get("rev") or 0) <= hd["rev"]:
            return  # (one seen already, or older than one that has been)
        epoch = d.get("epoch") or 0
        if d.get("head") == self.head:  # (this box's own save, back)
            hd.update(rev=d["rev"], epoch=epoch)
            return
        if epoch > hd["typed_in"] and (hd["dirty"] or self.timer is not None) and not self.paused():
            return self.rebase(d)
        if hd["flight"] or hd["dirty"] or self.timer is not None or self.paused():
            if hd["held"] is None or d["rev"] > hd["held"]["rev"]:  # (this box's own goes after, unless its host had
                hd["held"] = d                                      # this after it)
            return
        hd.update(rev=max(hd["rev"], d["rev"]), epoch=epoch, base=d.get("text") or "", typed_in=epoch)
        self.put_text(d.get("text") or "")

    def rebase(self, d):
        """(d: its host's draft, of an epoch after this box's typing: a send emptied it since) The box: d's text, and
        what was typed here (after_send); saved a moment later if that's more than d's."""
        hd, text = self.hd, d.get("text") or ""
        keep = after_send(hd["base"], self.read(), text)
        self.stop()
        epoch = d.get("epoch") or 0
        hd.update(rev=max(hd["rev"], d["rev"]), epoch=epoch, base=text, typed_in=epoch, text=text, held=None,
                  failed=False, tries=0)
        if self.read() != keep:
            self.put(keep, [len(keep)] * 2)
        hd["dirty"] = keep != text
        if hd["dirty"] and self.host() is not None:
            self.timer = GLib.timeout_add(self.SAVE_MS, self.due)
