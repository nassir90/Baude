"""hostreports — messages a chat's host keeps for it from another chat, sent it between its turns: the answer of a
chat it started or messaged without waiting (meshtools' notify: what answer_wait followed for it), and a task's
finished run told its Bot (tasks.notify). Kept in its meta (reports) till it's taken, so a restart of the host sends
them then; each sent once it's idle, with no permission waiting and no ask of its tasks waiting on it, one at a time,
oldest first, as a message from its sender (take_input's: its uuid the report's, taken once). One it can't take
(Elsewhere, its agent not starting): tried again after AGAIN_S.
"""
import time
import uuid

from baudelib import meshtools, wire, wording

AGAIN_S = 5


def add(server, s, text, sender, key=None):
    """(lock held) text kept for s, from sender, and sent if it's idle. key: one kept with the same key replaced
    (a task's newer run's notice)."""
    reports = [r for r in s.meta.get("reports") or [] if key is None or r.get("key") != key]
    s.meta["reports"] = reports + [{"id": str(uuid.uuid4()), "text": text, "sender": wire.clean_sender(sender),
                                    **({"key": key} if key is not None else {})}]
    server.save(s)
    give(server, s)
    if s.meta.get("reports"):
        server.woken.set()  # (the watch comes by again soon: waiting)


def waiting(server):
    """(lock held) Is a report kept for any chat?"""
    return any(s.meta.get("reports") for s in server.sessions.values())


def deliver(server):
    """Each chat's next report sent it, if it can take one now (the watch comes by again for the rest)."""
    with server.lock:
        for s in list(server.sessions.values()):
            if s.meta.get("reports"):
                give(server, s)


def give(server, s):
    """(lock held) s's oldest report sent it, if it's idle and nothing waits on it. Gone, the chat: let go of."""
    reports = s.meta.get("reports") or []
    if not reports or server.stopped.is_set() or s.deleting or s.meta.get("archived") or s.busy or s.asks or server.tasks.asking(s.id):
        return
    r = reports[0]
    if r.get("retry", 0) > time.time():
        return
    try:
        server.take_input(None, s, {"type": "user", "uuid": r["id"], "message": {"role": "user", "content": r["text"]}},
                          r.get("sender"))
    except Exception as e:  # noqa: BLE001 (Elsewhere, or its agent not started: again)
        if not r.get("retry"):
            server.log(f"{s.id}: a message from {wire.sender_name(r.get('sender') or {})} not taken yet: {e}")
        r["retry"], r["id"] = time.time() + AGAIN_S, str(uuid.uuid4())  # (its uuid taken already: another)
        return
    s.meta["reports"] = [x for x in s.meta.get("reports") or [] if x.get("id") != r["id"]] or None
    server.save(s)


def answer_of(got):
    """What a chat's told of another's turn it didn't wait on (meshtools' _answer's got): its answer, the permission
    it waits on, or what became of it."""
    if got.get("asking") is not None:
        return wording.say("held_answer.question") if got["asking"] == "AskUserQuestion" else \
            wording.say("held_answer.permission", tool=got["asking"])
    return meshtools.shown(got)


def over(got):
    """How the turn got says ended (Sender's over), or None if it hasn't."""
    if isinstance(got.get("answer"), str):
        return "failed" if got.get("error") is True else "finished"
    if got.get("interrupted"):
        return "stopped"
    if "exited" in got or got.get("lost") or isinstance(got.get("error"), str):
        return "failed"
    return None
