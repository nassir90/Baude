"""Small screens, touch, rotation and the room left when the keyboard opens."""
from checks import *
from checks.phone import Finger, finger, at_home, pick_menu, cut, mend, said, SETTINGS


@finger(own=True, s=90)
def meta_turned_draft(p):
    "A long Meta draft survives losing the link and turning sideways, with Send above the keyboard"
    h = Finger(p)
    h.list()
    h.tap(p.see("=Meta", kind="text"))
    p.see("=Rotate", 6)
    box = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 600), None), "Meta's box", 6)
    h.tap(box)
    words = "Check the clock before the next crossing. " * 44 + "At noon"
    p.call("text", text=words)
    whole = lambda f: any(c.role == "field" and c.value == words for c in f.controls)
    p.until(whole, "the whole draft", 8)
    p.call("net", latency=550, down=200, up=100)
    cut(p)
    try:
        for height in (210, 146):
            p.resize(640, height)
            p.rest(0.6)
            p.shot(f"meta-road-{height}-{p.light}.png")
            send = p.see("=Send", 4, kind="control")
            expect(send.rect.bottom <= p.now.size[1] and send.seen.h >= send.rect.h - 1, f"Send below the keyboard: {send.rect}, visible {send.seen}")
            p.until(whole, "the draft on its side", 4)
            p.until(lambda f: f.has("At noon"), "the last word at the caret above the keyboard", 4)
    finally:
        mend(p)
    p.js("dispatchEvent(new Event('online')); 0")
    p.resize(390, 844)
    p.until(whole, "the draft upright again", 8)
    h.tap(p.see("=Send", kind="control"))
    p.until(lambda f: f.has("The short answer is"), "a reply after reconnect", 30)


@finger(s=90)
def settings_turned(p):
    "All Settings pages can be selected sideways and upright again, then closed with Back"
    h = Finger(p)
    h.list()
    pick_menu(p, h, "Settings")
    p.see("=General", 6)
    p.resize(640, 360)
    for name in SETTINGS:
        p.settle(0.4, 6)
        tab = lambda f: next((c for c in f.controls if said(c) == name and c.rect.bottom >= 350 and c.seen.h > 40), None)
        h.tap(p.until(tab, name, 5))
        p.until(lambda f: tab(f) and tab(f).selected, name + " picked", 5)
        p.settle(0.5, 6)
        p.shot(f"road-{name}-{p.light}.png")
    p.resize(390, 844)
    p.settle(0.5, 6)
    p.shot(f"road-upright-{p.light}.png")
    p.until(lambda f: any(c.selected and said(c) == "Telemetry" and c.seen.w >= c.rect.w - 1 for c in f.controls), "the selected tab in sight after turning", 5)
    h.back()
    p.until(at_home, "Home", 6)


@finger(s=60)
def palette_by_finger(p):
    "With a keyboard attached a phone's command palette has rows tall enough to pick by touch"
    from checks.palette import opened, is_open
    h = Finger(p)
    h.list()
    opened(p)
    p.type("repaint")
    p.until(lambda f: f.find("1 out of", kind="text"), "the matching chat", 8)
    p.settle(0.5, 6)
    row = p.see("=Repaint the hands", kind="control")
    p.shot(f"palette-road-{p.light}.png")
    expect(row.seen.h >= 33, f"only {row.seen.h} points for a finger")
    h.tap(row)
    p.until(lambda f: not is_open(f) and not at_home(f) and f.find("Repaint the hands"), "the chat", 8)
    h.back()
    p.until(at_home, "Home", 6)


@finger(own=True, s=90)
def feedback_turned(p):
    "Send Feedback has a reachable note in landscape with a capture and the keyboard up"
    h = Finger(p)
    h.open("Repaint the hands")
    p.key("cmd+.")
    p.see("Mark regions on this capture", 25)
    p.resize(640, 235)
    p.settle(0.5, 6)
    p.shot(f"feedback-side-{p.light}.png")
    field = lambda f: next((c for c in f.controls if c.role == "field" and "Feedback" in said(c) and c.seen.h >= 32), None)
    if not field(p.now):
        h.stroke(310, 170, 0, -95, 250)
        p.settle(0.5, 6)
    h.tap(p.until(field, "room to tap the note", 4))
    p.shot(f"feedback-scroll-{p.light}.png")
    p.type("At the next crossing")
    p.see("At the next crossing", 6, kind="text")
    p.resize(390, 844)
    p.see("At the next crossing", 6, kind="text")
    h.tap(p.see("=Cancel"))
    p.gone("Attach open chat transcripts", 6)


@finger(own=True, s=90)
def settings_choices_by_finger(p):
    "Pick a Meta model, edit the Operator name and switch machines on Access, Dependencies and Telemetry by touch"
    h = Finger(p)
    h.list()
    pick_menu(p, h, "Settings")
    p.resize(640, 360)
    p.settle(0.6, 8)
    h.tap("=General", 5, kind="control")
    p.settle(0.6, 8)
    h.tap("Model: Haiku", 5)
    p.until(lambda f: f.field, "model search", 5)
    p.type("sonnet")
    p.settle(0.5, 6)
    h.tap("Sonnet", 5, kind="text")
    p.see("Model: Sonnet", 5)
    for name in ("Operator", "Access", "Dependencies", "Telemetry"):
        h.tap(p.until(lambda f: next((c for c in f.controls if said(c) == name and c.rect.bottom >= 350), None), name, 5))
        p.settle(0.6, 8)
        if name == "Operator":
            h.tap("=Name", 5)
            p.type("Tower")
            p.see("Tower", 5, kind="text")
            continue
        if name == "Telemetry":
            p.see("Collect Telemetry", 6)
            p.settle(0.5, 6)
        top = Rect(340, 50, 300, 100)
        current = p.until(lambda f: f.find("=Workshop", inside=top) or f.find("=Attic", inside=top), name + " host", 5)
        other = "=Attic" if p.now.find("=Workshop", inside=top) else "=Workshop"
        if name == "Telemetry":
            current = p.see("Host: ", 5, kind="control", inside=top)
            expect(current.seen.h >= 33, f"host picker only {current.seen.h} points high")
        h.tap(current)
        p.settle(0.5, 6)
        p.shot(f"host-choice-{name}-{p.light}.png")
        h.tap(other, 5, last=True)
        p.settle(0.6, 8)
        p.see(other, 5, inside=top)
    h.back()
    p.until(at_home, "Home", 6)
