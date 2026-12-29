"""Settings' Access, Operator and Usage, and a chat's Share, with several people on the hosts (test/operators.py). Pictures of each step go to .tmp/shots."""
from checks import *
from checks.operators import with_people


def page(p, name):
    p.press(p.any("open-menu", "=Menu"))
    p.settle(0.4, 3)
    p.press(p.any("Settings…", "Settings"))
    p.press(p.need(f"={name}", 5, role="button"))
    p.settle(0.3, 5)


def picture(p, step):
    p.settle(0.3, 5)
    p.shot(f"access-{step}-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")


def down_to(p, words, dy=250):
    """The page turned till it shows them."""
    for _ in range(24):
        at = p.now.find(words)
        if at and 60 < at.seen.cy < p.now.size[1] - 50:
            return at
        p.scroll((p.now.size[0] / 2, p.now.size[1] / 2), dy)
        p.rest(0.4)
    raise Wrong(f"never on the page, however far it's turned: {words}")


def level(p, who, to):
    """The level picked for somebody on the first host."""
    p.press(p.see(who, 5))
    p.press(p.see(f"={to}", 3, last=True))


@with_people("AC-1")
def levels(p, t):
    "A level is tried first and says who gains what; only then is it made, and the log takes it back the same way"
    page(p, "Access")
    p.show("Ada (you)", 10)
    p.see("Sam", 3)
    picture(p, "page")
    level(p, "Their level on Workshop: Baude Read", "Baude Write")
    p.show("Sam could:", 5)
    picture(p, "trying")
    p.press("=Cancel")
    p.lack("Sam could:", 3)
    p.see("Their level on Workshop: Baude Read", 3)
    level(p, "Their level on Workshop: Baude Read", "Baude Write")
    p.show("Sam could:", 5)
    p.press("=Apply")
    p.lack("Sam could:", 5)
    p.see("Their level on Workshop: Baude Write", 5)
    down_to(p, "Ada changed Sam from Baude Read to Baude Write")
    p.press(down_to(p, "=Undo"))
    p.show("Sam could no longer:", 5)
    p.press(down_to(p, "=Apply"))
    p.show("Undone", 5)
    down_to(p, "Their level on Workshop: Baude Read", -400)


@with_people("AC-2")
def share(p, t):
    "Share says what each may do and that an agent without a sandbox is the machine; what it does is said before it's done"
    p.right(p.row("Repaint the hands"))
    p.press(p.see("=Share", 3))
    p.press(p.see("=Add an Operator", 5))
    p.press(p.see("=Sam", 3, last=True))
    p.show("Changes nothing", 5)                     # he reads every chat there as it is
    p.press(p.see("Sam: Read", 3))
    p.press(p.see("=Write", 3, last=True))
    p.show("Sam could:", 5)
    p.show("whoever may write to it has Host Write", 5)
    picture(p, "share")
    p.press("=Apply")
    p.lack("Sam could:", 5)
    p.see("Sam: Write", 5)


@with_people("AC-3")
def operator_page(p, t):
    "A name, a colour, machines, and an invitation to copy; Escape in the name's box closes Settings and keeps what's typed"
    page(p, "Operator")
    p.show("Your Machines", 10)
    picture(p, "operator")
    p.write(p.see("=Name", 5, role="field"), "Ada Reed")
    p.key("esc")
    p.lack("Your Machines", 4)
    page(p, "Operator")
    p.show("Your Machines", 10)
    p.until(lambda f: getattr(f.find("=Name", role="field"), "value", "") == "Ada Reed", "the name kept", 5)
    p.press(down_to(p, "Invite an Operator…"))
    p.press(p.see("=Invitation", 5, role="button"))
    p.show("Works once, until", 5)
    picture(p, "invite")


@with_people("AC-4")
def usage_page(p, t):
    "Everyone's last hour and their week, month and year; a chart pointed at says that minute"
    page(p, "Usage")
    p.show("Tokens a minute", 10)
    p.show("Leaderboard", 5)
    picture(p, "usage")
    p.press(p.see("=This month", 3, role="button"))
    picture(p, "usage-month")
    p.press(p.see("=This year", 3, role="button"))
    picture(p, "usage-year")


@check("AC-11", s=150)
def tokens_as_theyre_used(p):
    "A chat at work counts in Tokens a minute before its turn is over, also on a host that collects no telemetry"
    import time, uuid
    h = p.rig.host()
    h.ask("telemetry_set", on=False)
    def used():
        u = h.ask("telemetry_read", what=["usage"], **{"from": time.time() - 3600, "to": time.time() + 60})["usage"]
        return sum(r["tokens"] for r in u.get("rate") or [])
    title = p.mine()
    was = used()
    p.say("STEPS 200 0.3")
    p.until(lambda f: used() > was, "tokens while it's at work", 40)
    at_work = used()
    expect(p.now.find("Working") or p.any("Stop"), "its turn is over already")
    p.until(lambda f: used() > at_work, "more of them", 30)
    # (nothing's still meanwhile)
    p.press(p.any("open-menu", "=Menu"))
    p.rest(0.5)
    p.press(p.any("Settings…", "Settings"))
    p.press(p.need("=Usage", 5, role="button"))
    p.show("Tokens a minute", 10)
    p.rest(1)
    p.shot("access-usage-live.png")
    p.key("esc")


@check("AC-12", s=60)
def suite_waits(p):
    "Settings' Suite is as wide as its other pages while it waits for its hosts"
    p.press(p.any("open-menu", "=Menu"))
    p.settle(0.4, 3)
    p.press(p.any("Settings…", "Settings"))
    p.press(p.need("=Suite", 5, role="button"))
    said = p.see("Working…", 4, kind="text").rect
    get, right = p.pixels(), p.now.size[0] / 2 + 440
    expect(get(right, said.cy) == get(said.right + 6, said.cy) != get(right, said.y - 32), "what it says is in a box narrower than the page")
    p.shot(f"suite-first-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")


@check("AC-5", s=60)
def before_operators(p):
    "On a host of before there were operators the pages say so, and a chat has no Share"
    page(p, "Access")
    p.show("Older code", 8)
    p.press(p.see("=Operator", 3, role="button"))
    p.show("Older code", 8)
    p.press(p.see("=Usage", 3, role="button"))
    p.show("Leaderboard", 8)
    p.key("esc")
    p.right(p.row("Repaint the hands"))
    p.see("=Rename", 3)
    expect(not p.now.find("=Share"), "Share where nobody could have it")
