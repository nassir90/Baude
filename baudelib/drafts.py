"""A box's draft, as its host keeps it (ChatDraft): what's written in a box and not sent, the same on every head that
shows the box, on any machine. A chat's box keeps its in its session's meta (composer), an Inbox ask's box in the ask
(_draft); both are written with draft_save (session, or ask) and told the other heads as draft_changed, by save here.
The last write wins; one written before the draft's last send (its epoch less) isn't kept (stale_draft); one a send
makes (sent) empties it and starts the next epoch, once for each send. No GTK."""
import time

from baudelib import wire


def save(was, msg):
    """(was: the draft kept now, or None; msg: a draft_save) (kind, fields, draft): the reply's op and fields (its key,
    session or ask, the caller's to add), and the draft to keep in was's place, or None (nothing to keep: was stays)."""
    text = msg.get("text")
    if not isinstance(text, str) or len(text) > wire.CONSTANTS["DRAFT_CHARS_MAX"]:
        return "error", {"error": wire.SAID[wire.INVALID], "code": wire.INVALID}, None
    was = was or {}
    epoch, sent = int(was.get("epoch") or 0), msg.get("sent") if isinstance(msg.get("sent"), str) else None
    if sent is not None and sent == was.get("sent"):  # (that send's own, made again: it's emptied it already)
        return "draft_saved", {"draft": was}, None
    if not isinstance(msg.get("epoch"), int) or msg["epoch"] < epoch:  # (written before the last send: what was sent,
        return "error", {"error": wire.SAID[wire.STALE], "code": wire.STALE, "draft": was}, None  # not to come back)
    epoch = max(epoch, msg["epoch"])  # (a head's own send's, its save not come: it's emptied it there already)
    if sent is not None:
        text, epoch = "", epoch + 1
    draft = {"text": text, "rev": int(was.get("rev") or 0) + 1, "epoch": epoch, "sent": sent or was.get("sent"),
             "head": msg["head"][:64] if isinstance(msg.get("head"), str) else None, "at": time.time()}
    return "draft_saved", {"draft": draft}, draft
