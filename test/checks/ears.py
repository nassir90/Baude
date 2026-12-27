"""Dictation as today's Baude has it: what's missing said before anything's heard, a send that goes on listening, and the microphone back on after the app
starts itself again. What's said comes from test/speech.py: no microphone, no model, no sound."""
import contextlib, json, shutil, time
from checks import *
from checks.voice import ON, box_has, call, card_has, down, listen, on_card, png, quiet

DEPS = "Dependencies"


def asked(p, *what):
    p.until(lambda f: begins(p) == list(what), f"{what} asked of it", 5) if begins(p) != list(what) else None


def begins(p):
    """What the app has asked its recogniser to begin, stop and send, in order."""
    return [x["do"] for x in p.spoken() if x["do"] in ("dictate", "route", "onward", "stop", "mute")]


@check("9-1", "6-318", "5-54", s=60)
def names_whats_missing(p):
    "A model that isn't here is named before anything's heard, with whose settings pick it; its button opens Settings at Voice, in sight; nothing it says is a file's"
    p.mine()
    p.press(p.box)
    p.type("typed")
    p.speak(missing="CPU / Whisper Base")
    down(p, 0.45)
    p.see("The default voice settings use CPU / Whisper Base, which isn't installed.", 4)
    quiet(p)
    box_has(p, "typed")
    expect(all(x["sound"] == 0 for x in p.spoken()), "sound was given")
    p.press(DEPS)
    voice = p.see("Voice", 4, kind="text")
    p.rest(0.5)
    p.see("Silero VAD", 3)
    p.shot("ears-voice.png")
    p.key("esc")
    p.speak(missing="Silero VAD")
    p.press(p.box)
    down(p, 0.45)
    p.see("Silero VAD isn't installed. Install it in Dependencies, under Voice.", 4)
    p.speak(missing="")
    listen(p)
    p.speak("goes on")
    box_has(p, "typed goes on")
    p.key("esc")


@check("6-313", "6-317", s=60)
def sends_and_goes_on(p):
    "Enter in the middle of a sentence sends what's been said and goes on listening, its sound never cut: what's said next is the next message's, twice in a row too"
    p.mine()
    listen(p)
    one, two, three = p.fresh("water the beds by"), p.fresh("the wall and"), p.fresh("then the pots")
    p.speak(one + " now")
    p.until(lambda f: one in p.box.value, "the first words")
    p.key("enter")
    p.until(lambda f: p.bubble(one, f), "the message in the chat, at once", 1)
    p.need(ON)
    p.speak(two + " again")
    p.until(lambda f: two in p.box.value, "the next words")
    p.key("enter")
    p.need(ON)
    p.speak(three)
    box_has(p, three)
    # (the second may be taken in the middle of the first's turn: the chat's record has it as something else than a message)
    p.until(lambda f: p.bubble(f"{one} now", f) and p.bubble(f"{two} again", f), "each message with every word said for it", 8)
    p.until(lambda f: p.host_has(f"{one} now") == 1, "the host to have it", 8)
    for words in (one, two): expect(len([t for t in p.now.texts if words in t.text]) == 1, f"{words} is there more than once")
    expect(begins(p) == ["dictate", "onward", "onward"], f"it asked for {begins(p)}")
    p.key("esc")
    quiet(p)
    box_has(p, three)


@check("6-316", "6-313", s=60)
def the_cards_return_goes_on(p):
    "The card's \u21b5 in the middle of a sentence sends it whole and goes on, with nothing cut from the sound, a file going with it"
    p.mine()
    listen(p)
    p.verb(f"dropfiles Message <- {png('harbour.png', 640, 400)}")
    p.need("Remove harbour.png", 4)
    p.verb('shell front {"on":false}')
    one, two = p.fresh("look at the lamp"), p.fresh("and the")
    p.speak(one + " there")
    card_has(p, one)
    on_card(p, "send")
    p.until(lambda f: p.host_has(f"{one} there") == 1, "the host to have all of it", 8)
    row = next(r for r in p.rig.said(p.key_of_chat) if r.get("type") == "user" and one in json.dumps(r))
    said = json.dumps(row["message"]["content"])
    expect("image" in said or "harbour.png" in said, f"the picture didn't go with it: {said[:200]}")
    p.speak(two)
    card_has(p, two)
    expect(begins(p) == ["dictate", "onward"], f"it asked for {begins(p)}")
    p.verb('shell front {"on":true}')
    p.key("esc")
    box_has(p, two)


@contextlib.contextmanager
def stood_in(p):
    """The app run from a copy, whose place a stand-in takes before it's asked to start again: that writes a line and ends, where the app would open a
    window on the screen."""
    at = p.rig.root / "apps" / p.name / "again"
    at.mkdir(exist_ok=True)
    real, mine, mark = p.app, at / "baude", at / "started"
    p.quit()
    shutil.copy2(real, mine)
    p.app = mine
    p.start()

    def restarts(does):
        new = at / "new"
        new.write_text(f"#!/bin/sh\necho started >> '{mark}'\n")
        new.chmod(0o755)
        new.replace(mine)
        does()
        code = p.p.wait(15)
        expect(code == 0, f"it ended with {code}: {p.last_words()}")
        end = time.time() + 5
        while not mark.exists() and time.time() < end:
            time.sleep(0.05)
        expect(mark.exists(), "nothing started it again")
        mark.unlink()
        p._shut()
        shutil.copy2(real, at / "new")
        (at / "new").replace(mine)
        p.start()
    try:
        yield restarts
    finally:
        p.app = real


def by_menu(p):
    p.press("open-menu")
    p.press("Restart Baude")
    p.see("Restart Baude?")
    p.press("Restart")


@check("9-2", "6-314", s=120, own=True)
def on_after_a_restart(p):
    "Restarted partway through a sentence, the app comes back in that chat with every word in its box and the microphone on; paused or by itself if it was so"
    with stood_in(p) as restarts:
        chat = p.mine()
        p.press(p.box)
        p.type("Notes for the garden:")
        listen(p)
        p.speak(decode=0.8)
        p.speak("please move the three pots")
        p.until(lambda f: "the three" in p.box.value, "the words so far")
        restarts(lambda: by_menu(p))
        p.need(ON, 8)
        box_has(p, "Notes for the garden: please move the three pots")
        asked(p, "dictate")
        p.speak("to the wall")
        box_has(p, "Notes for the garden: please move the three pots to the wall")
        p.shot("ears-again.png")
        # stopped just before: the words are there, the microphone's off
        p.speak(decode=0.8)
        p.speak("and rest")
        p.until(lambda f: p.box.value.endswith("and"), "the words so far")
        p.press(ON)
        restarts(lambda: by_menu(p))
        box_has(p, "Notes for the garden: please move the three pots to the wall and rest", 8)
        p.rest(1)
        quiet(p)
        expect(begins(p) == [], f"it listened: {begins(p)}")
        # quit, and opened again: off, whatever it was
        listen(p)
        p.speak("then sleep well")
        p.until(lambda f: p.box.value.endswith("sleep"), "the words so far")
        p.again()
        p.until(lambda f: p.box.value.endswith("then sleep"), "the words that were in the box", 8)
        p.rest(1)
        expect(begins(p) == [], f"it listened: {begins(p)}")


@check("6-314", s=60)
def quits_while_it_listens(p):
    "Quit partway through a sentence, however often, it ends as it should and its words are in the box"
    for n in range(3):
        p.mine()
        listen(p)
        p.speak(f"sentence {'one two three'.split()[n]} goes on")
        p.until(lambda f: p.box.value.endswith("goes"), "the words so far")
        app = p.p
        p.quit()
        expect(app.returncode == 0, f"it ended with {app.returncode}")
        p.start()
        # (the last word may still have been heard before it quit)
        p.until(lambda f: p.box.value.endswith(("goes", "goes on")), "its words", 8)
        quiet(p)
        p.press(p.box)
        p.key("cmd+a")
        p.key("backspace")


@check("9-3", s=60, own=True)
def the_phones_box_keeps_still(p):
    "On a phone's screen the box and the words in it are where they are with voice off, whatever voice is doing: listening, sent by its button, stopped, failed, in a call with a long sentence heard, which is one quiet line; nothing comes over or under it"
    p.mine()
    p.resize(390, 760)
    p.verb('shell touch {"on":true}')
    draft = "Put the sync fixes first, then settings, and the rest of them after that"
    def place(f):
        r = p.box.rect
        # (its words, line by line, and the two buttons at its end)
        return [tuple(round(x) for x in (r.x, r.y, r.w, r.h))] + sorted((round(t.rect.x), round(t.rect.y), t.text) for t in f.texts if t.text.strip() and len(t.text) > 1 and r.y <= t.rect.cy <= r.bottom and t.rect.x < r.x + r.w - 70)
    def same(was, when):
        p.rest(0.4)
        expect(place(p.now) == was, f"{when} it moved: {was} became {place(p.now)}")
    p.press(p.box)
    p.settle(0.3, 2)
    empty = place(p.now)
    p.type(draft)
    box_has(p, draft)
    p.rest(0.4)
    full = place(p.now)
    expect(full[0][3] > empty[0][3], f"the draft doesn't reach its second line: {empty} {full}")
    listen(p)
    same(full, "listening")
    p.shot("ears-phone.png")
    p.need("Send")
    p.press(ON)
    quiet(p)
    same(full, "stopped")
    listen(p)
    p.speak(fail="No microphone")
    p.see("No microphone", 4)
    same(full, "failed")
    p.key("esc")
    p.speak(fail="")
    if not p.now.find(ON): listen(p)
    p.press("Send")
    p.until(lambda f: p.bubble(draft[:20], f), "the message in the chat", 5)
    p.need(ON)
    p.done()
    same(empty, "sent and listening")
    p.press(ON)
    quiet(p)
    # a call
    p.speak(spoken=1)
    call(p)
    same(empty, "in a call")
    p.type(draft)
    box_has(p, draft)
    same(full, "in a call with a draft")
    p.key("cmd+a")
    p.key("backspace")
    p.speak("could you also group the fixes by area and then put the ones about sync at the very top of the list please")
    p.see("…", 8)
    p.until(lambda f: any(t.text.startswith("…") and len(t.text) > 9 for t in f.texts), "the end of what's heard", 8)
    expect(place(p.now)[0] == empty[0], f"what's heard moved the box: {empty[0]} became {place(p.now)[0]}")
    p.shot("ears-phone-call.png")
    p.press(ON)
