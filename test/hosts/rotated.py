"""A Bot rotated: its conversation a past thread or a chat of its own under it, and itself carried on afresh."""
import json

from hosts.chats import NOT_YET, UNREAD, _again, _say, _turn

# (each side's look at the transcripts comes when it comes)
LATE = [k.replace("session.", f"{w}.") for w in ("session", "thread") for k in UNREAD]


def _bot(t, name="juniper"):
    return t.id(name)


def _last(side, bot):
    return json.loads((side.data / f"sessions/{bot}.json").read_text()).get("last_thread")


def _file(t, what, each, but=()):
    """A chat's file, each side's of its own id."""
    got = [json.loads((s.data / f"sessions/{i}.json").read_text()) for s, i in zip(t.sides, each)]
    t.eq(what, *got, but=["path", *but])


def rotated(t):
    "a Bot rotated: refused where it can't be, its conversation archived as its thread, and it goes on afresh"
    s = _bot(t)
    # (a Rust host still at its first read gives the Bot its old conversation back)
    t.settled()
    t.ask("rotate", session=t.id("clock"))
    t.ask("rotate", session="99999999-2222-4333-8444-555555555555")
    t.ask("rotate", session=s, model="  ")
    t.ask("rotate", session=s, but=LATE)
    threads = [_last(side, s) for side in t.sides]
    _file(t, "the Bot's file", [s, s])
    _file(t, "its thread's file", threads)
    t.files(f"senders/{s}.json")
    t.eq("its thread's senders", *((side.data / f"senders/{i}.json").exists() for side, i in zip(t.sides, threads)))
    # (nothing said since)
    t.ask("rotate", session=s)
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "Hello again")
    for c in t.conns:
        _turn(c, s)
    t.ask("attach", session=s, but=NOT_YET)
    # (its thread, read: the whole conversation there was)
    got = [c.ask({"op": "transcript", "session": i}) for c, i in zip(t.conns, threads)]
    t.eq("how long its thread is", *(g.get("size") for g in got))


def demoted(t):
    "a Bot demoted: its conversation a chat of its own under it"
    s = _bot(t)
    t.ask("rotate", session=s, demote=True, but=LATE)
    threads = [_last(side, s) for side in t.sides]
    _file(t, "the chat's file", threads)
    for c, i in zip(t.conns, threads):
        c.ask({"op": "attach", "session": i, "live": True})
        c.ask({"op": "input", "session": i, "msg": {"type": "user", "message": {"role": "user", "content": "Go on"}}})
    for c, i in zip(t.conns, threads):
        _turn(c, i)


def at_a_turn(t):
    "a Bot that's at a turn, or runs something in the background, isn't rotated; let go of anyway where it may be"
    s = _bot(t)
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "SILENT 60")
    for c in t.conns:
        c.told(2)
    t.ask("rotate", session=s)
    t.ask("rotate", session=s, anyway=True)
    t.ask("stop", session=s)
    for c in t.conns:
        c.told(3)
    t.ask("rotate", session=s, but=LATE)


def half_done(t):
    "a rotation a crash cut short: undone as the host starts, or finished if the Bot was kept"
    s = _bot(t)
    old = "77777777-2222-4333-8444-555555555555"

    def change(kept):
        def do(data):
            its = data / f"sessions/{s}.json"
            bot = json.loads(its.read_text())
            (data / f"sessions/{old}.json").write_text(json.dumps({**{k: v for k, v in bot.items() if k != "bot"}, "id": old, "rotating": True, "archived": True, "thread_of": s}))
            if kept:
                its.write_text(json.dumps({**bot, "last_thread": old}))
        return do
    for kept in (False, True):
        got = [_again(side, change(kept)) for side in t.sides]
        t.eq(f"kept {kept}: whether it's there", *((side.data / f"sessions/{old}.json").exists() for side in t.sides))
        if kept:
            _file(t, "its thread's file", [old, old])
        del got
