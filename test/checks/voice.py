"""Speaking into a box. What's said comes from test/speech.py: no microphone, no model, no sound."""
from checks import *
import contextlib, pathlib, re, shutil, subprocess, sys
from voice_host import Provider, Through
from fake_voice import ASKED
from checks.composer import picture as png
from checks.inbox import box_of, inbox, raise_, until_host
from checks.feedback import opened
from checks.meta import open_meta, shell
from checks.settings import general

ON = "Turn microphone off"


def down(p, s, mods=""):
    """Space held in the box, as the keyboard does it, for so long."""
    with p.held(mods):
        p.keep_down("space", s)


def listen(p, mods=""):
    """The box is listened to: what's typed goes on where it ends."""
    p.press(p.box)
    p.key("cmd+down")
    n = len(p.spoken())
    down(p, 0.5, mods)
    p.need(ON, 5)
    p.until(lambda f: any(x["do"] == "dictate" for x in p.spoken()[n:]), "the recogniser asked", 8)


def box_has(p, words, s=4):
    try:
        p.until(lambda f: p.box.value == words, f"{words!r} in the box", s)
    except Wrong:
        raise Wrong(f"{words!r} isn't in the box but {p.box.value!r}; asked of what hears: {json.dumps(p.spoken())[-700:]}")


def quiet(p):
    """Nobody's being listened to."""
    p.until(lambda f: not f.find(ON), "the microphone off")


@check("6-311", "5-41")
def space_is_a_space(p):
    "Space types a space unless it's held, and holding it moves no line"
    p.mine()
    p.press(p.box)
    for w in ("the", "wind", "in", "the", "reeds"):
        p.type(w)
        p._key("space", 0, True)
        time.sleep(0.03)
        p._key("space", 0, False)
    box_has(p, "the wind in the reeds ")
    p.key("cmd+a")
    p.key("backspace")
    p.type("one long line of a draft that goes on and on past the edge of the box so it has to turn, and then turns again further on\nsecond\nthird\nfourth")
    p.rest(0.3)
    text = p.box.value
    where = lambda f: [(l.text, l.rect.x, l.rect.y) for l in f.lines if l.rect.y > p.box.rect.y and l.rect.bottom < p.box.rect.bottom and l.text.strip() in text]
    was = where(p.now)
    w = p.watch()
    p._key("space", 0, True)
    p.see("Dictate", 1.5)
    p.rest(0.2)
    expect(p.box.value == text, f"holding it typed {p.box.value[len(text):]!r}")
    expect(where(p.now) == was, "a line moved")
    p.shot("voice-hold.png")
    p.rest(4)
    p._key("space", 0, False)
    w.stop()
    expect(p.box.value == text and not p.spoken(), "held for four seconds it still did something")
    listen(p)
    expect(where(p.now) == was, "a line moved once it listened")
    p.key("esc")
    quiet(p)
    box_has(p, text)


@check("10-21")
def a_slow_space_is_kept(p):
    "Space let go of only after the next letter is typed is a space, however long it was down"
    p.mine()
    p.press(p.box)
    said, n = "slow", len(p.spoken())
    p.type(said)
    for s, letter in ((0.12, "a"), (0.21, "b"), (0.25, "c"), (0.35, "d"), (0.6, "e")):
        p._key("space", 0, True)
        time.sleep(s)
        p.type(letter)
        time.sleep(0.05)
        p._key("space", 0, False)
        said += " " + letter
        box_has(p, said)
    p.rest(0.5)
    box_has(p, said)
    expect(len(p.spoken()) == n, "it began to listen")


@check("10-23", own=True, s=90)
def mic_comes_back(p):
    "A microphone that goes quiet under a dictation is opened again by itself, and the words go on; one that never comes back is said, with the words kept"
    if not isinstance(p, Desktop) or sys.platform != "darwin": return
    p.more["BAUDE_MIC_STOPS"] = "1"
    p.again()
    p.mine()
    listen(p)
    p.speak("one two")
    box_has(p, "one two")
    p.rest(5)
    p.need(ON)
    p.speak("and three")
    box_has(p, "one two and three")
    p.press(ON)
    quiet(p)
    p.rest(0.5)
    sound = [x for x in p.spoken() if x["do"] == "stop"][-1]["sound"]
    expect(sound > 32000 * 2.5, f"only {sound / 32000:.1f} s of sound came: it was not opened again")
    p.more["BAUDE_MIC_STOPS"] = "99"
    p.again()
    p.mine()
    listen(p)
    p.speak("kept")
    box_has(p, "kept")
    p.show("The microphone stopped", 20)
    quiet(p)
    box_has(p, "kept")


@check("10-23", s=60)
def off_and_on(p):
    "Turned off and on again at once, as often as anybody likes, it listens on"
    p.mine()
    for n in range(4):
        listen(p)
        p.press(ON)
        listen(p)
        p.rest(0.4)
        p.need(ON)
        p.speak(f"word{n}")
        p.until(lambda f: f"word{n}" in p.box.value, "what's said the second time", 5)
        p.press(ON)
        quiet(p)


@check("10-23", own=True, ways=(DARK,), s=120)
def host_away(p):
    "The chat's host goes away in the middle of a dictation and comes back: it listens on all the while, and every word is in the box"
    from checks.proven import attic_lost, attic_back
    p.go_to("Sweep the attic stairs")
    listen(p)
    p.speak("before it went")
    box_has(p, "before it went")
    attic_lost(p)
    p.rest(4)
    p.need(ON)
    p.speak("while away")
    box_has(p, "before it went while away")
    attic_back(p)
    p.rest(5)
    p.need(ON)
    p.speak("and back")
    box_has(p, "before it went while away and back")
    p.press(ON)
    quiet(p)


@check("6-312", "6-313", "5-51", "5-2", "5-1", s=60)
def says_and_sends(p):
    "What's said goes in the box as it's heard; Enter sends it once, its last words with it, and what's said next is another's"
    p.mine()
    listen(p)
    one, two = p.fresh("look at the header"), p.fresh("and the footer")
    p.speak(one + " please")
    p.until(lambda f: one.split()[0] in p.box.value, "words before they're all said", 2)
    box_has(p, one + " please")
    p.rest(1)
    expect(p.host_has(one) == 0, "a pause sent it")
    p.speak(two + " as well")
    # The recogniser gives everything except "well" in its partial.
    # A frame can include " as" too. Send before the final word arrives.
    p.until(lambda f: p.box.value.startswith(f"{one} please {two}") and not p.box.value.endswith(" as well"),
            "the second phrase before its final word", 4)
    p.shot("voice-listens.png")
    p.keep_down("enter", 0.9)
    p.until(lambda f: p.box.value == "", "the box empty", 1)
    p.until(lambda f: p.bubble(two, f), "the message in the chat")
    p.until(lambda f: p.host_has(f"{one} please {two} as well") == 1, "the host to have every word", 8)
    p.speak("something else entirely")
    box_has(p, "something else entirely")
    p.need(ON)
    p.key("shift+enter")
    p.until(lambda f: p.box.value.endswith("entirely\n"), "a new line")
    expect(p.host_has("something else") == 0, "Shift+Enter sent it")
    p.press(ON)
    quiet(p)


@check("6-313", "5-2")
def space_sends(p):
    "Space held while it listens says Send and sends as it's let go; a tap does nothing"
    p.mine()
    listen(p)
    words = p.fresh("held to send")
    p.speak(words)
    box_has(p, words)
    p._key("space", 0, True)
    time.sleep(0.05)
    p._key("space", 0, False)
    p.rest(0.4)
    expect(p.box.value == words and p.host_has(words) == 0, "a tap did something")
    p._key("space", 0, True)
    p.see("Send", 1, kind="text")
    time.sleep(0.6)
    p.shot("voice-send.png")
    p._key("space", 0, False)
    p.until(lambda f: p.host_has(words) == 1, "the host to have it", 8)
    box_has(p, "")
    p.need(ON)


@check("6-314", "5-48", "5-53")
def stops(p):
    "Its button and Esc turn the microphone off, the words stay, and the box is the person's at once"
    p.mine()
    listen(p)
    p.speak(decode=1.2)
    p.speak("first of all the kettle")
    p.until(lambda f: "all the" in p.box.value, "the words so far")
    p.press(ON)
    p.until(lambda f: not f.find(ON), "the microphone off", 1)
    p.type(" and")
    p.key("space")
    p.type("tea")
    box_has(p, "first of all the kettle and tea")
    expect(p.spoken()[-1]["do"] == "stop", "the recogniser wasn't told")
    p.speak(decode=0.05)
    listen(p)
    p.speak("then cups")
    box_has(p, "first of all the kettle and tea then cups")
    p.key("esc")
    quiet(p)
    p.key("space")
    box_has(p, "first of all the kettle and tea then cups ")


@check("5-1", s=60)
def sends_itself(p):
    "Shift+Space: it's sent by itself, five seconds after a sentence"
    p.mine()
    p.press(p.box)
    with p.held("shift"):
        p._key("space", p.mods, True)
        p.see("Dictate \u2192", 1.5)
        p._key("space", p.mods, False)
    p.need(ON, 5)
    p.rest(0.3)
    words = p.fresh("shut the gate") + "."
    p.speak(words)
    box_has(p, words)
    p.rest(2.5)
    expect(p.host_has(words) == 0, "it went too soon")
    p.until(lambda f: p.host_has(words) == 1, "it to be sent", 6)
    p.need(ON)


@check("6-315", s=60)
def follows_the_chat(p):
    "Another chat opened mid-sentence: the first words stay in the first box, the next go in the second; and so after a long silence"
    a = p.mine()
    listen(p)
    p.speak("this is for the first")
    p.until(lambda f: "for the" in p.box.value, "words in the first")
    b = p.mine()
    p.need(ON)
    p.speak("and this the second")
    box_has(p, "and this the second")
    p.rest(4.5)                                 # (long enough that nothing heard is still being shown)
    p.mine()
    p.need(ON, 1.5)
    p.speak("the third")
    box_has(p, "the third")
    p.press(ON)
    p.go_to(a)
    box_has(p, "this is for the first")
    p.go_to(b)
    box_has(p, "and this the second")


@check("6-353", own=True, ways=(DARK,), s=90)
def goes_on_in_the_inbox(p):
    "The Inbox opened while a chat's box is spoken into: it's listened on, on the card, which sends; back in the chat its box has the words; and another chat opened has the next"
    a = p.mine()
    key = p.key_of_chat
    listen(p)
    p.speak("before the inbox")
    p.until(lambda f: "before the" in p.box.value, "words in the box")
    n = len(p.spoken())
    p.press("Inbox", inside=Rect(0, 100, p.side.right, 300))
    p.see("Search the Inbox", 5, role="field")
    card_has(p, a, "send")
    p.speak("and in it")
    card_has(p, "and in it")
    p.shot(f"voice-inbox-{p.name}.png")
    expect(not [x for x in p.spoken()[n:] if x["do"] == "stop"], "the microphone went off")
    p.go_to(a)
    p.until(lambda f: card(p) == "", "the card gone")
    p.need(ON)
    box_has(p, "before the inbox and in it")
    p.press("Inbox", inside=Rect(0, 100, p.side.right, 300))
    p.see("Search the Inbox", 5, role="field")
    card_has(p, a, "send")
    on_card(p, "send")
    p.until(lambda f: p.host_has("before the inbox and in it", chat=key) == 1, "the host to have it", 8)
    p.speak("left for later")
    card_has(p, "left for later")
    b = p.mine()
    p.need(ON)
    p.until(lambda f: card(p) == "", "the card gone")
    p.speak("this is the other")
    box_has(p, "this is the other")
    p.press("Inbox", inside=Rect(0, 100, p.side.right, 300))
    card_has(p, b)
    on_card(p, "end")
    p.until(lambda f: card(p) == "", "the card gone")
    p.go_to(a)
    quiet(p)
    box_has(p, "left for later")


@check("6-318", "5-54", s=60)
def says_why(p):
    "Without its models it says where to install them and nothing's opened; any other failure is said as it is, the words kept"
    p.mine()
    p.press(p.box)
    p.type("typed")
    p.speak(missing="CPU / Whisper Base")
    down(p, 0.45)
    p.see("The default voice settings use", 4)         # (by its name, with a way to install it)
    p.need("=Dependencies")
    quiet(p)
    box_has(p, "typed")
    expect(all(x["sound"] == 0 for x in p.spoken()), "sound was given")
    p.speak(missing="")
    listen(p)
    p.speak("a few words more to come")
    p.until(lambda f: "more to" in p.box.value, "the words")
    p.speak(fail="encoder.onnx couldn't be read")
    p.see("encoder.onnx couldn't be read", 4)
    quiet(p)
    box_has(p, "typed a few words more to")
    listen(p)
    p.speak(die="out of memory")
    p.see("out of memory", 4)
    quiet(p)
    listen(p)
    p.speak("goes on")
    box_has(p, "typed a few words more to goes on")
    expect(not p.now.find("isn't installed"), "it says to install what's there")


@check("6-27", "5-51")
def enter_picks(p):
    "With the / list open Enter picks from it, also while it listens; without it, and not listening, Enter is a new line"
    p.mine()
    listen(p)
    p.type("/")
    p.until(lambda f: f.find("/new", kind="text") or f.find("/clear", kind="text"), "the list")
    p.key("enter")
    p.rest(0.3)
    expect(p.box.value.startswith("/") and len(p.box.value) > 1, f"it picked nothing: {p.box.value!r}")
    p.key("esc")
    p.key("esc")
    quiet(p)
    p.key("cmd+a")
    p.key("backspace")
    p.type("a\nb")
    box_has(p, "a\nb")


@check("6-312", "5-1", s=70)
def while_it_works(p):
    "Spoken while the agent answers: nothing's lost, and what's sent waits in its queue"
    p.mine()
    p.say("WORK 8")
    p.until(p.is_working, "working", 6)
    listen(p)
    words = p.fresh("when you are done")
    for part in words.split() + ["check", "the", "oven"]:
        p.speak(part)
        time.sleep(0.15)
    box_has(p, words + " check the oven")
    p.key("enter")
    p.until(lambda f: p.bubble("check the oven", f), "it's queued in sight")
    box_has(p, "")
    p.until(lambda f: p.host_has(words + " check the oven") == 1, "it's taken once", 30)


START = "Start voice"


def call(p):
    """A press on the microphone: the chat's talked with."""
    n = len(p.spoken())
    p.press(p.need(START))
    p.need(ON, 5)
    p.until(lambda f: any(x["do"] == "call" for x in p.spoken()[n:]), "a call begun", 8)
    return n


def aloud(p, n=0):
    """All that was given to be read aloud since."""
    return " ".join(x["text"] for x in p.spoken()[n:] if x["do"] == "say")


@check("7-94", "6-317", s=60)
def talks(p):
    "The microphone in an empty box starts a call: what's said is sent by itself, its answer's read aloud, a second press ends it"
    p.mine()
    n = call(p)
    words = p.fresh("what does the clock read")
    p.speak(words + " now.")
    p.see(words.split()[0], 3)
    p.shot("voice-call.png")
    p.until(lambda f: p.host_has(words + " now.") == 1, "the turn sent", 12)
    expect(p.box.value == "", f"the box has {p.box.value!r}")
    p.until(lambda f: "The short answer is yes" in aloud(p, n), "the answer read aloud", 12)
    p.done()
    p.rest(1)
    expect(aloud(p, n).count("The short answer") == 1, f"read twice: {aloud(p, n)!r}")
    expect("*" not in aloud(p, n), "its marks were read")
    p.type("typed")
    p.need("Send")
    p.need(ON)
    p.press(ON)
    p.until(lambda f: not f.find(ON), "the call over", 2)
    p.until(lambda f: p.spoken()[-1]["do"] == "stop", "the microphone off", 3)
    box_has(p, "typed")


@check("7-94", s=60)
def talks_over(p):
    "Spoken over, or stopped, the reading aloud ends at once and doesn't come back; the next answer is read"
    p.mine()
    p.speak(spoken=20)
    n = call(p)
    p.speak("SLOW 200 " + p.fresh("tell me all of it") + ".")
    p.until(lambda f: aloud(p, n), "it read aloud", 15)
    p.press(p.need("Stop"))
    p.until(lambda f: any(x["do"] == "hush" for x in p.spoken()[n:]), "it quiet", 3)
    p.done()
    was = len(p.spoken())
    p.rest(1.5)
    expect(aloud(p, was) == "", f"it read on: {aloud(p, was)!r}")
    p.need(ON)
    p.speak(p.fresh("and the other one") + ".")
    p.until(lambda f: "short answer" in aloud(p, was), "the next answer", 15)
    p.speak("wait a moment then")
    p.until(lambda f: p.spoken()[-1]["do"] == "hush", "it quiet as somebody speaks", 3)
    p.press(ON)


@check("6-313", s=60)
def talks_by_hand(p):
    "Space held on to Call: nothing goes till Enter or a held Space sends it"
    p.mine()
    p.press(p.box)
    n = len(p.spoken())
    p._key("space", 0, True)
    p.see("Call", 2.5, kind="text")
    p.shot("voice-hold-call.png")
    p._key("space", 0, False)
    p.until(lambda f: any(x["do"] == "call" for x in p.spoken()[n:]), "a call begun", 8)
    one = p.fresh("first of all")
    p.speak(one + " so")
    p.see(one.split()[0], 3)
    p.rest(2.5)
    expect(p.host_has(one) == 0, "it went by itself")
    p.key("enter")
    p.until(lambda f: p.host_has(one + " so") == 1, "it sent", 8)
    p.done()
    two = p.fresh("then the other")
    p.speak(two + " as well")
    p.see(two.split()[0], 3)
    p._key("space", 0, True)
    p.see("Send", 1.5, kind="text")
    time.sleep(0.6)
    p._key("space", 0, False)
    p.until(lambda f: p.host_has(two + " as well") == 1, "it sent by Space", 8)
    p.done()
    p.speak("never sent at all")
    p.see("never sent", 3)
    p.rest(1)
    p.press(ON)
    box_has(p, "never sent at all")


@check("7-94", "D-9", s=60)
def allows_aloud(p):
    "A permission is said aloud, and \"approve request\" allows that one; it isn't sent as a message"
    p.mine()
    n = call(p)
    p.say("ASK")
    p.need("=Allow", 8)
    p.until(lambda f: "needs permission. Review the request on screen." in aloud(p, n), "it said aloud", 5)
    p.speak("Approve request.")
    p.show("Done, one file.", 10)
    p.done()
    expect(p.host_has("Approve request") == 0, "it went as a message")
    p.speak("Approve request.")
    p.see("No single pending request to answer", 6)
    p.press(ON)


@check("6-106", s=60)
def picks_models(p):
    "The microphone held down lists the models and voices; what's picked is used, and kept over a restart"
    a = p.mine()
    p.speak(missing="CPU / Whisper Base")
    p.hold(p.need(START), 0.7)
    p.need("Input Model", 3)
    p.need("CPU / Whisper Base isn't installed", 5)
    p.need("Dependencies")
    p.speak(missing="")
    p.shot("voice-models.png")
    p.press(p.need("CPU / Whisper Base"))
    p.rest(0.3)
    p.gone("isn't installed", 3)
    p.type("cos")
    p.press(p.need("Cosette"))
    p.gone("Input Model", 2)
    expect(not [x for x in p.spoken() if x["do"] == "call"], "the hold started a call")
    n = call(p)
    c = [x for x in p.spoken()[n:] if x["do"] == "call"][0]
    expect((c["input"], c["voice"]) == ("whisper", "cosette"), f"it began with {c}")
    p.press(ON)
    p.rest(0.5)
    p.again()
    p.go_to(a)
    n = call(p)
    c = [x for x in p.spoken()[n:] if x["do"] == "call"][-1]
    expect((c["input"], c["voice"]) == ("whisper", "cosette"), f"after a restart it began with {c}")
    p.press(ON)


@check("6-317", "7-94", "6-315", s=60)
def talks_elsewhere(p):
    "A call goes on in its own chat while another's looked at, a pill there saying where, with a way back and an end"
    a = p.mine()
    there = p.key_of_chat
    n = call(p)
    b = p.mine()
    p.need(f"Voice on {a}", 3)
    p.shot("voice-elsewhere.png")
    words = p.fresh("still for the first")
    p.speak(words + " one.")
    p.until(lambda f: p.host_has(words + " one.", chat=there) == 1, "the turn sent", 12)
    expect(not p.bubble(words), "it went to the chat in front")
    p.until(lambda f: "short answer" in aloud(p, n), "its answer read aloud", 12)
    p.press("Go to Call")
    p.until(lambda f: p.bubble(words, f), "the chat it's in", 5)
    p.need(ON)
    p.go_to(a)
    row = p.now.find(a, kind="text")
    expect([x for x in p.now.texts if x.icon == "audio-volume-high" and abs(x.rect.y - row.rect.y) < 14], "its row has no mark")
    p.shot("voice-row.png")
    p.go_to(b)
    p.press(p.need("End voice"))
    p.gone("Voice on", 2)
    p.until(lambda f: p.spoken()[-1]["do"] == "stop", "the microphone off", 3)
    p.need(START)


def card(p):
    """What the card over other apps says now, "" while there's none. (A test's is never shown.)"""
    all = re.findall(r"! card (.+)$", (p.rig.root / "apps" / p.name / "wire").read_text(errors="replace"), re.M)
    return "" if not all or all[-1] == "off" else all[-1]


def card_has(p, *words, s=4):
    p.until(lambda f: all(w in card(p) for w in words), f"{words} on the card, not {card(p)!r}", s)


def box_like(p, like):
    try:
        p.until(lambda f: re.fullmatch(like, p.box.value or ""), f"the box saying {like}", 8)
    except Wrong:
        raise Wrong(f"the box says {p.box.value!r}, not {like}; the card: {card(p)!r}")


def on_card(p, what):
    p.verb("shell speech " + json.dumps({"what": "card", "press": what}))


@check("6-317", "6-316", "5-50", s=60)
def floats(p):
    "Behind another app what's heard is on a small card, which pauses it, sends it and goes on listening, and ends it; back in the app it's gone"
    a = p.mine()
    listen(p)
    expect(card(p) == "", "a card over its own app")
    p.verb('shell front {"on":false}')
    card_has(p, a, "send")
    fronts = lambda: len(re.findall(r"^.*! front \d+$", (p.rig.root / "apps" / p.name / "wire").read_text(errors="replace"), re.M))
    n = fronts()
    on_card(p, "open")
    p.until(lambda f: fronts() > n, "the window asked forward", 3)
    p.speak("wind the longcase")
    card_has(p, "wind the longcase")
    on_card(p, "pause")
    card_has(p, "paused")
    on_card(p, "pause")
    p.until(lambda f: "paused" not in card(p), "it going on")
    words = p.fresh("from the card")
    p.speak(words)
    card_has(p, words)
    on_card(p, "send")
    p.until(lambda f: p.host_has(words) == 1, "the host to have it", 8)
    card_has(p, a, "send")
    # \u21b5 sent that and went on: what's said next is another message's
    expect(p.spoken()[-1]["do"] != "stop", "the microphone went off as it was sent")
    more = p.fresh("and the footer")
    p.speak(more)
    card_has(p, more)
    on_card(p, "send")
    p.until(lambda f: p.host_has(more) == 1, "the host to have the next too", 8)
    expect(p.host_has(words) == 1, "the first went twice")
    said = [json.dumps(r["message"]["content"]) for r in p.rig.said(p.key_of_chat) if r.get("type") == "user"]
    expect(not [x for x in said if words in x and more in x], f"both are in one message: {said[-3:]}")
    p.verb('shell front {"on":true}')
    p.until(lambda f: card(p) == "", "the card gone")
    p.need(ON)
    p.verb('shell front {"on":false}')
    card_has(p, a)
    on_card(p, "end")
    p.until(lambda f: card(p) == "", "the card gone")
    p.verb('shell front {"on":true}')
    quiet(p)


@check("10-26", own=True, s=90)
def card_screenshot(p):
    "The card's screenshot goes to the box spoken into, named among the words where it was pressed; taken out again its name goes too; sent, it goes with the message; one that can't be taken says why and nothing's named"
    if not isinstance(p, Desktop) or sys.platform != "darwin": return
    a = p.mine()
    listen(p)
    p.verb('shell front {"on":false}')
    card_has(p, a, "shot send")
    p.speak("why is this button")
    box_has(p, "why is this button")
    on_card(p, "shot")
    box_has(p, "why is this button [Image 1]")
    card_has(p, "[Image 1]")
    p.speak("not lit")
    box_has(p, "why is this button [Image 1] not lit")
    on_card(p, "shot")
    box_has(p, "why is this button [Image 1] not lit [Image 2]")
    p.verb('shell front {"on":true}')
    chips = lambda f: [c for c in f.controls if "Remove Screenshot" in (c.value or "")]
    p.until(lambda f: len(chips(f)) >= 2, "both pictures in the box", 6)
    p.settle(0.4, 5)
    p.shot("card-screenshots.png")
    p.press(min(chips(p.now), key=lambda c: c.rect.x))
    box_has(p, "why is this button not lit [Image 1]")
    p.verb('shell front {"on":false}')
    words = p.fresh("sent with it")
    p.speak(words)
    box_has(p, f"why is this button not lit [Image 1] {words}")
    on_card(p, "shot")
    on_card(p, "send")
    p.until(lambda f: p.host_has(words) == 1, "the host to have it", 12)
    said = next(r["message"]["content"] for r in p.rig.said(p.key_of_chat) if r.get("type") == "user" and words in json.dumps(r["message"]["content"]))
    expect("button not lit [Image 1]" in json.dumps(said) and "[Image 2]" in json.dumps(said), f"it says {json.dumps(said)[-500:]}")
    expect(sum(b.get("type") == "image" for b in said) == 2, f"{[b.get('type') for b in said]} went")
    box_has(p, "")
    p.verb('shell front {"on":true}')
    p.rest(1.5)
    p.shot("card-screenshots-sent.png")
    p.verb('shell front {"on":false}')
    p.more["BAUDE_SHOT_LEFT"] = "1"
    p.again()
    p.mine()
    listen(p)
    p.verb('shell front {"on":false}')
    p.speak("left out")
    box_has(p, "left out")
    on_card(p, "shot")
    p.rest(0.5)
    words = p.fresh("goes without")
    p.speak(words)
    on_card(p, "send")
    p.until(lambda f: p.host_has(words) == 1, "it going without the one that was left", 12)
    expect("[Image" not in json.dumps(p.rig.said(p.key_of_chat)[-6:]).split("left out")[-1], "one that was left is named")
    del p.more["BAUDE_SHOT_LEFT"]
    p.more["BAUDE_NO_SCREEN"] = "1"
    p.again()
    p.mine()
    listen(p)
    p.verb('shell front {"on":false}')
    p.speak("nothing here")
    box_has(p, "nothing here")
    on_card(p, "shot")
    card_has(p, "Allow Baude to record the screen")
    p.rest(1)
    box_has(p, "nothing here")


@check("13-21", own=True, s=120)
def card_records(p):
    "The card's screenshot button, held, records a part of the screen: it's named among the words where it began, dictation goes on, ended it's attached; taken off its name goes too; sent meanwhile the message waits and takes it along; left, nothing's attached"
    if not isinstance(p, Desktop) or sys.platform != "darwin": return
    film = p.rig.root / "a part.mp4"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=320x200:d=1", "-pix_fmt", "yuv420p", str(film)], check=True)
    p.more["BAUDE_FILM_FILE"] = str(film)
    p.again()
    a = p.mine()
    listen(p)
    p.verb('shell front {"on":false}')
    card_has(p, a, "shot send")
    p.speak("watch the menu")
    box_has(p, "watch the menu")
    on_card(p, "record")
    # (it's named after what was heard by then: the press is to be there before the next words)
    p.rest(1)
    p.speak("it opens twice")
    box_has(p, "watch the menu it opens twice")
    on_card(p, "shot")
    named = r"watch the menu \[Recording [-0-9]+ at [.0-9]+\.mp4\] it opens twice"
    box_like(p, named)
    p.verb('shell front {"on":true}')
    chips = lambda f: [c for c in f.controls if "Remove Recording" in (c.value or "")]
    p.until(lambda f: len(chips(f)) == 1, "the recording in the box", 8)
    p.settle(0.4, 5)
    p.shot("card-recording.png")
    p.press(chips(p.now)[0])
    box_has(p, "watch the menu it opens twice")
    p.verb('shell front {"on":false}')
    words = p.fresh("sent with it")
    p.speak(words)
    box_has(p, f"watch the menu it opens twice {words}")
    on_card(p, "record")
    p.rest(0.5)
    on_card(p, "send")
    p.until(lambda f: p.host_has(words) == 1, "the host to have it", 20)
    said = json.dumps(next(r["message"]["content"] for r in p.rig.said(p.key_of_chat) if r.get("type") == "user" and words in json.dumps(r["message"]["content"])))
    expect(re.search(r"\[Recording [^]]+\.mp4\]", said) and "Attached file: [Recording" in said, f"it says {said[-500:]}")
    box_has(p, "")
    p.speak("left out")
    box_has(p, "left out")
    on_card(p, "record")
    p.rest(0.3)
    on_card(p, "end")
    p.rest(0.8)
    p.verb('shell front {"on":true}')
    box_has(p, "left out")
    expect(not chips(p.now), "one that was left is attached")


@check("13-22", own=True, s=120)
def card_records_marks(p):
    "A recording that's ended is played over the screen and marked: what's written on it is in the film while it's there, and follows its name with when; taken off it all goes; sent from the card while it's open, it goes with what's marked"
    if not isinstance(p, Desktop) or sys.platform != "darwin": return
    film = p.rig.root / "a part.mp4"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=640x400:d=6", "-pix_fmt", "yuv420p", str(film)], check=True)
    p.more["BAUDE_FILM_FILE"] = str(film)
    p.more["BAUDE_SHOT_MARK"] = "1"
    p.again()
    p.mine()
    wire = p.rig.root / "apps" / p.name / "wire"
    marks = lambda: (re.findall(r"! marks (.+)$", wire.read_text(errors="replace"), re.M) or [""])[-1]
    def mark(want, **d):
        p.verb("call Speech " + json.dumps({"do": "mark", **d}))
        p.until(lambda f: re.fullmatch(want, marks()), f"{want!r} on the recording, not {marks()!r}", 5)
    listen(p)
    p.verb('shell front {"on":false}')
    p.speak("watch the menu")
    box_has(p, "watch the menu")
    on_card(p, "record")
    p.rest(1)
    on_card(p, "shot")
    p.rest(1)
    mark(r" \|  \| typing", tool="t", click=[200, 100])
    p.speak("it opens twice")
    p.until(lambda f: "it opens twice | typing" in marks(), f"the words in the text, not {marks()!r}", 8)
    mark(r".*it opens twice \| -", key="esc")
    drawn = p.rig.root / "apps" / p.name / "marking.png"
    mark(r".*", picture=str(drawn))
    p.until(lambda f: drawn.exists() and drawn.stat().st_size > 0, "the editor drawn", 5)
    shots = pathlib.Path(__file__).resolve().parents[2] / ".tmp/shots"
    shots.mkdir(parents=True, exist_ok=True)
    shutil.copy(drawn, shots / "card-recording-marked.png")
    mark(r"off", key="enter")
    box_like(p, r"watch the menu \[Recording [-0-9]+ at [.0-9]+\.mp4\] \[0:00\.0 - 0:03\.0, [a-z ]+: it opens twice\]")
    p.verb('shell front {"on":true}')
    chips = lambda f: [c for c in f.controls if "Remove Recording" in (c.value or "")]
    p.until(lambda f: len(chips(f)) == 1, "the recording in the box", 8)
    p.press(chips(p.now)[0])
    box_has(p, "watch the menu")
    p.verb('shell front {"on":false}')
    words = p.fresh("sent with it")
    p.speak(words)
    box_has(p, f"watch the menu {words}")
    on_card(p, "record")
    p.rest(0.5)
    on_card(p, "shot")
    p.rest(1)
    mark(r".* \| typing", tool="t", click=[200, 100])
    mark(r".*look here \| typing", type="look here")
    mark(r".*look here \| -", key="enter")
    # (the card's own press gives what's marked as well: test/card_test.m)
    on_card(p, "send")
    mark(r"off", key="enter")
    p.until(lambda f: p.host_has(words) == 1, "the host to have it", 20)
    said = json.dumps(next(r["message"]["content"] for r in p.rig.said(p.key_of_chat) if r.get("type") == "user" and words in json.dumps(r["message"]["content"])))
    expect("look here]" in said and "Attached file: [Recording" in said and "(marked by the person)" in said, f"it says {said[-500:]}")
    del p.more["BAUDE_SHOT_MARK"], p.more["BAUDE_FILM_FILE"]


@check("10-27", "10-28", own=True, s=120)
def card_shot_notes(p):
    "On the card's screenshot a letter, an arrow and texts are put, one by A and spoken into; they're drawn in the picture and follow its name in the box, and what's said after goes in the box again"
    if not isinstance(p, Desktop) or sys.platform != "darwin": return
    p.more["BAUDE_SHOT_MARK"] = "1"
    p.again()
    p.mine()
    wire = p.rig.root / "apps" / p.name / "wire"
    marks = lambda: (re.findall(r"! marks (.+)$", wire.read_text(errors="replace"), re.M) or [""])[-1]
    def mark(want, **d):
        p.verb("call Speech " + json.dumps({"do": "mark", **d}))
        p.until(lambda f: re.fullmatch(want, marks()), f"{want!r} on the screenshot, not {marks()!r}", 5)
    listen(p)
    p.verb('shell front {"on":false}')
    p.speak("two things wrong")
    box_has(p, "two things wrong")
    on_card(p, "shot")
    p.rest(1)
    mark(r"A \|  \| -", tool="l", click=[300, 200])
    mark(r"A B \|  \| -", drag=[700, 300, 800, 420])
    mark(r"A B \|  \| typing", tool="t", click=[330, 192])
    card_has(p, "two things wrong")
    p.speak("the button is cut off")
    p.until(lambda f: "the button is cut off | typing" in marks(), f"the words in the text, not {marks()!r}", 8)
    expect(p.box.value == "two things wrong", f"the box has {p.box.value!r}")
    mark(r"A B \| the button is cut off badly \| typing", type=" badly")
    mark(r"A B \| the button is cut off badly \| -", key="esc")
    p.speak("and more")
    box_has(p, "two things wrong and more", 8)
    mark(r".* \| typing", tool="t", click=[1200, 760])
    mark(r".*too dark here \| typing", type="too dark here")
    mark(r"A B \| the button is cut off badly / too dark here \| -", key="enter")
    drawn = p.rig.root / "apps" / p.name / "marking.png"
    mark(r".*", picture=str(drawn))
    p.until(lambda f: drawn.exists() and drawn.stat().st_size > 0, "the screenshot drawn on", 5)
    shots = pathlib.Path(__file__).resolve().parents[2] / ".tmp/shots"
    shots.mkdir(parents=True, exist_ok=True)
    shutil.copy(drawn, shots / "card-shot-notes-marking.png")
    mark(r"off", key="enter")
    box_has(p, "two things wrong [Image 1] [Image 1, at A: the button is cut off badly] [Image 1, bottom right: too dark here] and more", 8)
    p.verb('shell front {"on":true}')
    p.until(lambda f: any("Remove Screenshot" in (c.value or "") for c in f.controls), "the picture in the box", 6)
    p.settle(0.4, 5)
    p.shot("card-shot-notes-box.png")
    # (taken out, what's written on it goes with its name)
    p.press(next(c for c in p.now.controls if "Remove Screenshot" in (c.value or "")))
    box_has(p, "two things wrong and more")
    del p.more["BAUDE_SHOT_MARK"]


@check("6-317", "7-94", s=60)
def floats_a_call(p):
    "A call whose chat isn't in sight is on the card, with its end"
    a = p.mine()
    call(p)
    expect(card(p) == "", "a card over its own chat")
    p.mine()
    card_has(p, a)
    expect("send" not in card(p), "a call's sent by its pauses")
    # (pressed anywhere but on its buttons, its chat comes forward)
    on_card(p, "open")
    p.until(lambda f: p.box.value == "" and f.find(a), "the call's chat", 5)
    p.until(lambda f: card(p) == "", "the card gone, its chat in sight", 5)
    p.need(ON, 3)
    p.mine()
    card_has(p, a)
    on_card(p, "end")
    p.until(lambda f: card(p) == "", "the card gone")
    p.until(lambda f: p.spoken()[-1]["do"] == "stop", "the microphone off", 3)
    p.gone(ON, 2)
@contextlib.contextmanager
def with_codex(p, by=Provider):
    """A chat of its own that's on Codex, at a host that's signed in to it."""
    by = by(p.rig.d["sockets"]["workshop"])
    title = p.spare()
    by.on_codex = p.rig.ids[p.key_of_chat]
    p.more["BAUDE_RUNTIME_DIR"] = by.dir
    try:
        p.again()
        p.go_to(title)
        yield by
    finally:
        del p.more["BAUDE_RUNTIME_DIR"]
        p.again()
        by.close()


@check("7-94", "6-106", s=90)
def talks_through_codex(p):
    "A chat on a Codex model is talked with through its host's own voice: connected, handed on, read out, stopped"
    with with_codex(p) as by:
        there = p.key_of_chat
        p.press(p.need(START))
        p.need("Checking Codex auth…", 6)
        p.shot("voice-codex-joining.png")
        c = by.had[0]
        expect(c["op"] == "voice_call" and c["forward"] is True and c["sdp"] == "", f"it asked {c}")
        expect(by.heard == 0, "it was heard before it was connected")
        by.tell("connected", "connected")
        p.until(lambda f: by.heard > 10, "the microphone's sound at the host", 6)
        p.until(lambda f: not f.has("Checking Codex auth…"), "the connection's words gone", 3)
        by.tell("speech_started")
        by.tell("partial", "How long does")
        p.see("How long does", 3)
        words = p.fresh("how long does it run")
        by.tell("said", words)
        by.tell("transcript", words)
        p.until(lambda f: p.host_has(words, chat=there) == 1, "the turn in the chat", 10)
        p.until(lambda f: any("short answer" in x.get("text", "") for x in by.had), "its answer given to be said", 15)
        p.rest(1)
        expect(p.host_has(words, chat=there) == 1, "it was sent twice")
        expect(not p.spoken(), "the models here were asked too")
        by.tell("caption", "Until Thursday.")
        by.tell("transcript", "Thank you")
        p.rest(1.5)
        kept = [(x["role"], x["text"]) for x in by.had if x.get("type") == "realtime_message"]
        expect(kept == [("assistant", "Until Thursday."), ("user", "Thank you")], f"kept of what it said by itself: {kept}")
        p.press(ON)
        p.until(lambda f: by.had[-1].get("stop") is True, "the host told it's over", 4)
        n = by.heard
        p.rest(0.5)
        expect(by.heard - n < 3, "it's still heard")
        # its picker
        p.hold("audio-input-microphone", 0.7)     # (by its icon: its tip is still up, and has its name)
        p.need("Provider", 3)
        p.need("This device")
        p.need("Cove", 4)
        p.shot("voice-codex-models.png")
        p.press("Cove")
        p.until(lambda f: any(x.get("voice") == "cove" for x in by.had), "the account's voice picked", 4)
        p.key("esc")


@check("7-94", own=True, ways=(DARK,), s=150)
def talks_through_our_host(p):
    "The whole way with a stand-in at each end: a note at the microphone goes to the voice's service as sound, comes back and is heard; what's asked there is answered"
    import math, struct, sys
    # (the service's end is our own host's `voice-peer`; the Rust one has none)
    if not os.environ.get("BAUDE_DAEMON"): raise NotBuilt("a host that's a voice's other end (BAUDE_DAEMON)")
    at, log, note = p.rig.root / "bin/codex", p.rig.root / "voice.log", p.rig.root / "note"
    was = at.read_text()
    peer = rigs.DAEMON
    note.write_bytes(b"".join(struct.pack("<h", int(9000 * math.sin(2 * math.pi * 440 * i / 48000))) for i in range(48000)) * 60)
    p.more["BAUDE_MIC"] = str(note)
    served = lambda: [json.loads(x) for x in pathlib.Path(f"{log}.service").read_text().splitlines()] if pathlib.Path(f"{log}.service").exists() else []
    opus = lambda: [m["text"] for m in served() if m["what"] == "opus"]
    asked = lambda what: [json.loads(x) for x in log.read_text().splitlines() if json.loads(x).get("method") == what] if log.exists() else []
    try:
        with with_codex(p, Through):
            there = p.key_of_chat
            at.write_text(f"#!/bin/sh\nexport FAKE_PEER='{peer}' FAKE_VOICE=ECHO\nexec '{sys.executable}' -I -S '{rigs.HERE}/fake_voice.py' '{log}' \"$@\"\n")
            p.press(p.need(START))
            p.until(lambda f: len(opus()) > 25, "the microphone's sound at the service", 40)
            at.write_text(was)
            expect(len(set(opus())) > 5, "it's the same packet over and over")
            p.see("Stop", 5)                   # (nothing's been asked yet: it's there for the voice that's heard)
            p.shot("voice-through.png")
            pathlib.Path(f"{log}.ask").touch()
            p.until(lambda f: p.host_has(ASKED, chat=there) == 1, "what was asked in the chat", 20)
            p.until(lambda f: any("short answer" in x["params"]["text"] for x in asked("thread/realtime/appendSpeech")), "its answer given to be said", 30)
            p.press(ON)
            p.need(START, 5)
            n = len(opus())
            p.rest(1)
            expect(len(opus()) - n < 5, "it's still heard")
            ps = subprocess.run(["ps", "-axo", "args"], capture_output=True, text=True).stdout
            expect(str(p.rig.root) not in "".join(x for x in ps.splitlines() if "voice.log" in x), "Codex still runs")
    finally:
        at.write_text(was)
        p.more.pop("BAUDE_MIC", None)


@check("7-94", s=60)
def codex_gives_up(p):
    "What ends a call at the host is said, and the microphone's off"
    with with_codex(p) as by:
        p.press(p.need(START))
        p.need("Checking Codex auth…", 6)
        by.tell("closed", "Install Codex on the voice provider")
        p.see("Install Codex on the voice provider", 4)
        quiet(p)
        p.need(START)


@check("6-354", own=True, s=90)
def screenshot_in_a_call(p):
    "In a GPT Realtime call the card has the screenshot button too: the voice is told, what's said next takes the picture to the chat, named after the words, and it's in no box after"
    if not isinstance(p, Desktop) or sys.platform != "darwin": return
    with with_codex(p) as by:
        there = p.key_of_chat
        p.press(p.need(START))
        p.need("Checking Codex auth…", 6)
        by.tell("connected", "connected")
        p.until(lambda f: by.heard > 10, "the microphone's sound at the host", 6)
        p.verb('shell front {"on":false}')
        p.until(lambda f: "shot" in card(p) and "send" not in card(p), "the call's card with its camera", 5)
        on_card(p, "shot")
        p.until(lambda f: any(x.get("shown") is True for x in by.had), "the voice told of it", 6)
        card_has(p, "[Image 1]")
        p.verb('shell front {"on":true}')
        chips = lambda f: [c for c in f.controls if "Remove Screenshot" in (c.value or "")]
        p.until(lambda f: len(chips(f)) == 1, "it in the chat's box", 5)
        p.shot("call-screenshot-waits.png")
        words = p.fresh("why is this one grey")
        by.tell("said", words)
        by.tell("transcript", words)
        p.until(lambda f: p.host_has(words, chat=there) == 1, "the turn in the chat", 10)
        said = next(r["message"]["content"] for r in p.rig.said(there) if r.get("type") == "user" and words in json.dumps(r["message"]["content"]))
        expect(f"{words} [Image 1]" in json.dumps(said) and sum(b.get("type") == "image" for b in said) == 1, f"it went as {json.dumps(said)[:400]}")
        p.until(lambda f: not chips(f), "nothing left in the box", 5)
        p.until(lambda f: any("short answer" in x.get("text", "") for x in by.had), "its answer given to be said", 15)
        p.rest(0.5)
        p.shot("call-screenshot-sent.png")
        more = p.fresh("and without one")
        by.tell("said", more)
        p.until(lambda f: p.host_has(more, chat=there) == 1, "the next turn", 12)
        said = next(r["message"]["content"] for r in p.rig.said(there) if r.get("type") == "user" and more in json.dumps(r["message"]["content"]))
        expect("[Image" not in json.dumps(said) and "base64" not in json.dumps(said), "it went twice")
        p.press(ON)


@check("6-312", s=60)
def undoes_a_dictation(p):
    "\u2318Z after dictating takes back all that was said and nothing that was typed; \u21e7\u2318Z puts it back"
    p.mine()
    p.press(p.box)
    p.type("typed first")
    listen(p)
    p.speak("one thing said")
    box_has(p, "typed first one thing said")
    p.speak("and another after it")
    box_has(p, "typed first one thing said and another after it")
    p.key("esc")
    quiet(p)
    p.key("cmd+z")
    box_has(p, "typed first")
    p.key("cmd+shift+z")
    box_has(p, "typed first one thing said and another after it")


def pictured(p, name):
    """The chip of a held Space, as it is by the time a picture's taken; held till it does nothing."""
    p._key("space", 0, True)
    p.see("Dictate", 1.5, kind="text")
    p.shot(name)
    p.rest(4)
    p._key("space", 0, False)
    p.gone("Configure", 2)


def field_has(p, words, s=4):
    p.until(lambda f: f.field and f.field.value == words, f"{words!r} in the box typed in", s)


def hears(p, n):
    p.until(lambda f: any(x["do"] == "dictate" for x in p.spoken()[n:]), "the recogniser asked", 8)


@check("6-312", "6-185", s=90)
def dictates_a_reply(p):
    "An ask's reply is dictated: Space held in it or its microphone, a pause sends nothing, Enter sends it with its last words"
    title, ask, _chat = raise_(p)
    inbox(p, title)
    p.press(box_of(p))
    p.type("so")
    pictured(p, "voice-reply-hold.png")
    n = len(p.spoken())
    down(p, 0.5)
    hears(p, n)
    p.need(ON, 4)
    p.speak("paint it blue")
    field_has(p, "so paint it blue")
    p.shot("voice-reply.png")
    p.rest(1.5)
    expect(until_host(p, ask, lambda a: True, "the ask")["answer"] is None, "a pause sent it")
    p.press(ON)
    quiet(p)
    p.key("cmd+z")
    field_has(p, "so")
    p.key("cmd+a")
    p.key("backspace")
    n = len(p.spoken())
    p.press("audio-input-microphone")
    hears(p, n)
    p.need(ON, 4)
    p.speak(decode=0.6)
    p.speak("green would be better")
    p.until(lambda f: f.field and "would" in f.field.value, "its first words")
    p.key("enter")
    a = until_host(p, ask, lambda a: a["status"] == "answered", "the answer", 8)
    p.speak(decode=0.05)
    expect(a["answer"]["text"] == "green would be better", f"it has {a['answer']}")
    quiet(p)


@check("7-20", "6-312", own=True, s=180)
def dictates_feedback(p):
    "Feedback's note is dictated by its microphone; held, it asks which model hears; the dialog shut, nobody listens"
    opened(p)
    n = len(p.spoken())
    p.hold("audio-input-microphone", 0.7, last=True)
    p.see("Input Model", 3)
    p.see("CPU / Whisper Base")
    p.shot("voice-feedback-models.png")
    p.press("CPU / Whisper Base")
    p.rest(0.4)
    expect(len(p.spoken()) == n, "holding it began to listen")
    p.press("audio-input-microphone", last=True)
    hears(p, n)
    expect([x for x in p.spoken()[n:] if x["do"] == "dictate"][0].get("input") == "whisper", "another model hears")
    p.need(ON, 4)
    p.speak("the list jumps as I scroll")
    field_has(p, "the list jumps as I scroll")
    p.key("enter")
    p.type("every time")
    field_has(p, "the list jumps as I scroll\nevery time")
    p.shot("voice-feedback.png")
    p.press("Cancel", role="button")
    p.gone("Attach open chat transcripts")
    p.until(lambda f: p.spoken()[-1]["do"] == "stop", "the microphone off", 4)


def meta_says(p, words, n=1, s=12):
    p.until(lambda f: f.find(words, kind="text") and not (f.field and words in f.field.value), f"{words!r} said to Meta", s)


@check("6-315", "6-242", own=True, s=120)
def follows_to_meta(p):
    "The microphone is on in a chat's box and goes on in Meta's as that's opened, its shell or its page, and back in the chat's as it's left; each box keeps what was said into it"
    a = p.go_to("Water the seedlings")
    listen(p)
    p.speak("this is for the chat")
    p.until(lambda f: "for the" in p.box.value, "words in the chat's box")
    shell(p)
    p.until(lambda f: f.find(ON), "the microphone on, step 1", 4)
    p.speak("and this for the shell")
    field_has(p, "and this for the shell")
    p.shot("voice-follows-shell.png")
    p.key("ctrl+/")
    p.gone("Ask Meta")
    p.until(lambda f: p.box.value == "this is for the chat", "the chat's box as it was, and not what was said to Meta", 4)
    p.until(lambda f: f.find(ON), "the microphone on, step 2", 4)
    p.speak("then more")
    box_has(p, "this is for the chat then more")
    open_meta(p)
    p.until(lambda f: f.find(ON), "the microphone on, step 3", 4)
    p.speak("on its page")
    field_has(p, "and this for the shell on its page")
    p.shot("voice-follows-page.png")
    p.key("esc")
    quiet(p)
    # (off, it's held anew in Meta's box as in any)
    n = len(p.spoken())
    down(p, 0.5)
    hears(p, n)
    p.until(lambda f: f.find(ON), "the microphone on, step 4", 4)
    p.speak("held here")
    field_has(p, "and this for the shell on its page held here")
    p.key("ctrl+m")
    p.until(lambda f: not f.find("=Rotate"), "the chat again")
    p.until(lambda f: f.find(ON), "the microphone on, step 5", 4)
    p.speak("at last")
    box_has(p, "this is for the chat then more at last")


@check("6-312", "6-242", own=True, s=120)
def dictates_to_meta(p):
    "Meta's box is dictated into as a chat's: Space held, Enter sends it with its last words and goes on listening, Escape ends it"
    open_meta(p)
    p.type("and")
    pictured(p, "voice-meta-hold.png")
    n = len(p.spoken())
    down(p, 0.5)
    hears(p, n)
    p.need(ON, 4)
    p.speak("which chats are waiting")
    field_has(p, "and which chats are waiting")
    p.shot("voice-meta.png")
    p.key("enter")
    meta_says(p, "and which chats are waiting")
    p.see("The short answer is", 15)
    p.need(ON)
    p.speak("one more thing")
    field_has(p, "one more thing")
    p.key("esc")
    quiet(p)
    field_has(p, "one more thing")
    p.need("=Rotate")


@check("6-242", "6-312", own=True, s=120)
def dictates_to_the_shell(p):
    "Meta's shell under the chat is dictated into: what was asked goes over its box, which is there for the next, and the answer over that"
    p.go_to("Water the seedlings")
    shell(p)
    n = len(p.spoken())
    down(p, 0.5)
    hears(p, n)
    p.need(ON, 4)
    p.speak("SLOW 40 tell me of the tower")
    field_has(p, "SLOW 40 tell me of the tower")
    p.shot("voice-shell.png")
    p.key("enter")
    meta_says(p, "SLOW 40 tell me of the tower")
    p.need(ON)
    p.speak("and the clock")
    field_has(p, "and the clock")
    p.shot("voice-shell-next.png")
    p.see("The tower says", 20)
    p.key("esc")
    quiet(p)
    field_has(p, "and the clock")


@check("6-248", "7-94", own=True, s=150, settings={"meta_speaks": True})
def talks_with_meta(p):
    "The microphone in Meta's empty box starts a call with Meta: its answer's read aloud, it goes on elsewhere, a second press ends it"
    open_meta(p)
    n = len(p.spoken())
    p.press("audio-input-microphone")
    p.need(ON, 5)
    p.until(lambda f: any(x["do"] == "call" for x in p.spoken()[n:]), "a call begun", 8)
    p.speak("What does the clock read?")
    p.see("What does the clock", 3)
    p.shot("voice-meta-call.png")
    p.until(lambda f: "short answer is" in aloud(p, n), "Meta's answer read aloud", 20)
    p.rest(1)
    expect(aloud(p, n).count("The short answer") == 1, f"read twice: {aloud(p, n)!r}")
    p.key("ctrl+m")
    p.gone("=Rotate")
    card_has(p, "Meta")
    p.key("ctrl+m")
    p.until(lambda f: card(p) == "", "the card gone")
    p.press(ON)
    p.until(lambda f: p.spoken()[-1]["do"] == "stop", "the microphone off", 3)
    quiet(p)


SHOW = "Show voice controls"


@check("6-317", "D-23", "5-49", s=120)
def over_a_picture(p):
    "Over a picture that's open while somebody speaks there's a microphone, which opens the voice card: pause, ↵, an end, and other chats; on a Mac the one there is over other apps, with its screenshot"
    mac = isinstance(p, Desktop) and sys.platform == "darwin"
    other = p.mine()
    a = p.mine()
    begins = a[:8].strip()                      # (the card has room for that much of any name)
    p.press(p.box)
    p.verb(f"dropfiles Message <- {png('harbour.png', 640, 400)}")
    p.need("Remove harbour.png", 4)
    p.press(p.need("=harbour.png"))
    p.need("Close (Esc)", 3)
    p.lack(SHOW, 0.5)
    p.key("esc")
    p.gone("Close (Esc)")
    listen(p)
    p.press(p.need("=harbour.png"))
    mic = p.need(SHOW, 3).rect
    w, h = p.now.size
    expect(mic.w < 80 and mic.h < 60 and mic.right > w - 80 and mic.bottom > h - 80, f"it isn't small, at the lower right: {mic}")
    p.settle(0.3, 5)
    p.shot("voice-over-picture.png")
    p.press(SHOW)
    if mac: return over_a_picture_mac(p, a, other)
    end = p.need("Finish dictation and send", 3).rect
    card = Rect(end.right - 240, end.y - 60, 260, 200)
    p.see(begins, kind="text", inside=card)
    p.speak("wind the longcase clock before the frost comes in and then oil the bearings of the tower one as well")
    p.see("tower one as well", 3)
    p.settle(0.3, 5)
    p.shot("voice-over-picture-card.png")
    p.press("Pause transcription")
    p.need("Resume transcription", 3)
    p.press("Resume transcription")
    p.need("Pause transcription", 3)
    # Esc: the card, then the picture
    p.key("esc")
    p.gone("Finish dictation and send")
    p.need("Close (Esc)")
    # another chat
    p.press(SHOW)
    end = p.need("Finish dictation and send", 3).rect
    card = Rect(end.right - 240, end.y - 60, 260, 200)
    p.press(p.see(begins, kind="text", inside=card))
    p.see("Search sessions", 3, inside=Rect(end.right - 330, 0, 340, 2000))
    p.settle(0.3, 5)
    p.shot("voice-over-picture-chats.png")
    p.type(other)
    n = len(p.spoken())
    p.key("enter")
    p.until(lambda f: any(x["do"] == "route" for x in p.spoken()[n:]), "the recogniser told", 5)
    p.speak("for the other one")
    p.key("esc")
    p.gone("Finish dictation and send")
    p.key("esc")
    p.gone("Close (Esc)")
    box_has(p, "for the other one")
    p.press(ON)
    quiet(p)
    p.go_to(a)
    p.until(lambda f: p.box.value.endswith("tower one as well"), "its words in the first's box", 4)


def over_a_picture_mac(p, a, other):
    card_has(p, a[:8].strip(), "shot send")
    p.gone(SHOW)
    p.lack("Finish dictation and send", 0.5)
    p.speak("wind the clock")
    card_has(p, "wind the clock")
    on_card(p, "pause")
    card_has(p, "paused")
    on_card(p, "pause")
    p.until(lambda f: "paused" not in card(p), "it listening again", 4)
    # a screenshot, of what's open here
    on_card(p, "shot")
    card_has(p, "wind the clock [Image 2]")
    p.speak("before the frost")
    card_has(p, "before the frost")
    p.need("Close (Esc)")
    # Esc: the card, then the picture
    p.key("esc")
    p.until(lambda f: card(p) == "", "the card gone", 4)
    p.need("Close (Esc)")
    # another chat, from its name
    p.press(p.need(SHOW, 3))
    card_has(p, a[:8].strip())
    on_card(p, "open")
    p.see("Search sessions", 3)
    p.settle(0.3, 5)
    p.shot("voice-over-picture-chats.png")
    p.type(other)
    n = len(p.spoken())
    p.key("enter")
    p.until(lambda f: any(x["do"] == "route" for x in p.spoken()[n:]), "the recogniser told", 5)
    card_has(p, other[:8].strip())
    p.speak("for the other one")
    card_has(p, "for the other one")
    p.key("esc")
    p.until(lambda f: card(p) == "", "the card gone", 4)
    p.key("esc")
    p.gone("Close (Esc)")
    box_has(p, "for the other one")
    p.press(ON)
    quiet(p)
    p.go_to(a)
    p.until(lambda f: p.box.value.endswith("before the frost"), "its words in the first's box", 4)
    expect("wind the clock [Image 2] before the frost" in p.box.value, f"the box has {p.box.value!r}")


@check("6-317", s=90)
def ends_over_a_picture(p):
    "The card over a picture sends what's been said, and its end takes both away, the picture staying"
    p.mine()
    p.press(p.box)
    p.verb(f"dropfiles Message <- {png('lamp.png', 300, 420)}")
    p.need("Remove lamp.png", 4)
    listen(p)
    words = p.fresh("what is this")
    p.speak(words)
    box_has(p, words)
    p.press(p.need("=lamp.png"))
    p.press(p.need(SHOW, 3))
    p.rest(0.7)
    if isinstance(p, Desktop) and sys.platform == "darwin":
        on_card(p, "send")
        p.until(lambda f: p.host_has(words) == 1, "the host to have it", 8)
        on_card(p, "end")
        p.until(lambda f: card(p) == "", "the card gone", 4)
    else:
        p.press("Finish dictation and send")
        p.until(lambda f: p.host_has(words) == 1, "the host to have it", 8)
        p.press("Cancel transcription")
        p.gone("Cancel transcription")
    p.gone(SHOW)
    p.need("Close (Esc)")
    p.key("esc")
    quiet(p)


@check("5-52", s=90)
def goes_on_past_files(p):
    "A file attached and looked at while it listens doesn't stop it; what's said meanwhile is in the box, and it's all one message with the file"
    p.mine()
    listen(p)
    p.speak("look at")
    box_has(p, "look at")
    p.verb(f"dropfiles Message <- {png('harbour.png', 640, 400)}")
    p.need("Remove harbour.png", 4)
    p.need(ON)
    p.speak("the harbour")
    box_has(p, "look at the harbour")
    p.press(p.need("=harbour.png"))
    p.need("Close (Esc)", 3)
    p.speak("and its lamp")
    p.rest(0.6)
    p.key("esc")
    p.gone("Close (Esc)")
    p.need(ON)
    box_has(p, "look at the harbour and its lamp")
    expect(p.host_has("the harbour") == 0, "something was sent")
    p.key("esc")
    quiet(p)
    # with a file there from the start
    listen(p)
    last = p.fresh("at noon")
    p.speak(last)
    box_has(p, "look at the harbour and its lamp " + last)
    p.key("enter")
    p.until(lambda f: p.host_has(last) == 1, "the host to have it", 8)
    row = next(r for r in p.rig.said(p.key_of_chat) if r.get("type") == "user" and last in json.dumps(r))
    said = json.dumps(row["message"]["content"])
    expect("look at the harbour and its lamp" in said and ("image" in said or "harbour.png" in said), f"the words and the picture aren't one message: {said[:300]}")


@check("6-319", s=90)
def escape_keeps_a_paste(p):
    "What's pasted or typed while dictation is on is still in the box once Esc stops it, before anything's said, after, and as words are being heard"
    p.mine()
    listen(p)
    p.clips(text="https://example.org/a/long/link")
    p.rest(0.4)
    p.key("cmd+v")
    p.key("esc")
    quiet(p)
    p.rest(0.4)
    box_has(p, "https://example.org/a/long/link")
    listen(p)
    p.speak("and see this")
    box_has(p, "https://example.org/a/long/link and see this")
    p.clips(text=" (two lines\nof notes)")
    p.rest(0.4)
    p.key("cmd+v")
    p.key("esc")
    quiet(p)
    p.rest(0.4)
    expect(p.box.value.startswith("https://example.org/a/long/link and see this") and p.box.value.endswith("of notes)"), f"the paste is gone: {p.box.value!r}")


@check("6-319", s=90, own=True)
def escape_by_turns(p):
    "Esc shuts the picture on top, then pauses a sound that plays, and only then stops dictation, its words kept"
    p.go_to("Pictures, films and sounds by name")
    p.settle(0.4, 5)
    p.verb(f"dropfiles Message <- {png('lamp.png', 300, 420)}")
    p.need("Remove lamp.png", 4)
    listen(p)
    p.speak("the bell first")
    box_has(p, "the bell first")
    p.press(p.need("=lamp.png"))
    p.need("Close (Esc)", 3)
    p.key("esc")
    p.gone("Close (Esc)")
    p.need(ON)
    play = p.need("Play bell.wav")
    p.press(play)
    p.until(lambda f: f.find("=Pause"), "it playing", 1.5)
    p.key("esc")
    p.until(lambda f: f.find("Play bell.wav"), "it paused", 2)
    p.rest(0.3)
    expect(p.now.find(ON), "the same Esc stopped dictation")
    p.key("esc")
    quiet(p)
    box_has(p, "the bell first")


@check("6-320", s=90)
def in_a_window_of_its_own(p):
    "In a chat's own window Space held dictates into that window's box, and Enter sends it in that chat"
    here = p.windows
    p.go_to("Fix the slow clock")
    p.key("cmd+n")
    p.until(lambda f: len(p.windows) == len(here) + 1, "a second window", 6)
    p.window((set(p.windows) - set(here)).pop())
    p.until(lambda f: f.find("Juniper"), "its list", 8)
    p.mine()
    chat = p.key_of_chat
    listen(p)
    words = p.fresh("from its own window")
    p.speak(words)
    box_has(p, words)
    p.key("enter")
    p.until(lambda f: p.host_has(words, chat=chat) == 1, "that chat's host to have it", 8)
    p.until(lambda f: p.box.value == "", "its box empty", 2)
    p.key("esc")
    quiet(p)
    p.window(here[0])
    expect(p.box.value == "" and p.host_has(words, chat="clock") == 0, "it went to the other window's chat too")



@check("10-20", s=90)
def shows_over_settings(p):
    "With Settings open over the box that's spoken into, the card shows what's heard, pauses it and sends it; it's gone once the box is back. A menu brings none"
    a = p.mine()
    listen(p)
    p.press(p.any("open-menu", "=Menu"))
    p.until(lambda f: f.find("Settings") or f.find("Docker") or f.find("Changelog"), "the menu's rows", 8)
    p.settle(0.3, 3)
    expect(card(p) == "", "a card over a menu")
    p.key("esc")
    general(p)
    card_has(p, a, "shot send")
    p.speak("the rows here are too narrow")
    card_has(p, "the rows here are too narrow")
    p.shot("voice-over-settings.png")
    on_card(p, "pause")
    card_has(p, "paused")
    on_card(p, "pause")
    p.until(lambda f: "paused" not in card(p), "it going on")
    words = p.fresh("from over settings")
    p.speak(words)
    card_has(p, words)
    on_card(p, "send")
    p.until(lambda f: p.host_has(words) == 1, "the host to have it", 8)
    p.key("esc")
    p.until(lambda f: card(p) == "", "the card gone, the box in sight", 5)
    p.need(ON, 3)
    p.press(ON)
    quiet(p)
    general(p)
    p.settle(0.3, 3)
    expect(card(p) == "", "a card with nobody listened to")


def meta_heard(p, words, within=False):
    """How many of the person's messages to Meta have these words, and whether each went with the note that it was spoken. `within`:
    those taken into a turn at work too."""
    n, noted = 0, 0
    for at in (p.rig.root / "claude/projects").glob("*/*.jsonl"):
        for line in at.read_text(errors="replace").splitlines():
            with contextlib.suppress(ValueError):
                r = json.loads(line)
                # (one taken into a turn at work is kept as that turn's, the way Claude Code keeps it)
                into = r.get("type") == "attachment" and r.get("attachment", {}).get("type") == "queued_command"
                if r.get("type") != "user" and not (into and within): continue
                c = r["attachment"]["prompt"] if into else r["message"]["content"]
                text = c if isinstance(c, str) else " ".join(x.get("text", "") for x in c if isinstance(x, dict))
                if words in text:
                    n += 1
                    noted += "Spoken aloud, hands free" in text
    return n, noted


def cues(p, n=0):
    return [x["what"] for x in p.spoken()[n:] if x["do"] == "cue"]


@check("10-91", own=True, s=90)
def meta_kept_quiet(p):
    "Meta's answer to what's said is only shown: nothing's read aloud unless Settings has it speak"
    open_meta(p)
    n = len(p.spoken())
    p.press("audio-input-microphone")
    p.need(ON, 5)
    p.speak("tell me of the tower")
    p.until(lambda f: meta_heard(p, "tell me of the tower")[0] == 1, "it sent", 15)
    p.until(lambda f: "short answer is" in f.all, "Meta's answer on screen", 20)
    p.rest(2)
    expect(aloud(p, n) == "", f"it was read aloud: {aloud(p, n)!r}")
    p.press(ON)
    quiet(p)
    p.key("cmd+,")
    p.need("General", 5)
    p.press("General")
    p.need("Read Meta's Answers Aloud", 5)
    p.rest(0.5)
    p.shot("settings-meta-speaks.png")


@check("10-70", "10-71", "10-72", own=True, s=150, settings={"meta_speaks": True})
def talks_hands_free_with_meta(p):
    "Talking with Meta needs no hands: a whole request goes by itself about a second after its last word, once; a thought stopped in the middle is waited for, with a soft sound, and joined to what comes next; Meta's \"…\" isn't read aloud; what's said while Meta's at the last goes into that turn; a sound says it's listening, sent, waiting"
    open_meta(p)
    n = len(p.spoken())
    p.press("audio-input-microphone")
    p.need(ON, 5)
    p.until(lambda f: any(x["do"] == "call" for x in p.spoken()[n:]), "a call begun", 8)
    p.until(lambda f: cues(p, n)[:1] == ["listen"], "the sound that it's listening", 4)
    # (stopped in the middle: not sent, a soft sound, then joined to what comes next)
    p.speak("open the scratch pad and")
    p.rest(3.5)
    expect(meta_heard(p, "open the scratch pad")[0] == 0, "a thought stopped in the middle was sent")
    expect("waiting" in cues(p, n), f"no soft sound while it waited: {cues(p, n)}")
    p.shot("voice-meta-waits.png")
    p.speak("tell me of the tower")
    said = time.time()
    while "sent" not in cues(p, n) and time.time() - said < 10: time.sleep(0.02)
    took = time.time() - said
    # (the stand-in closes a phrase 0.72 s after it; the rest of 0.9 s after that. The sound that it's gone comes as it goes)
    expect(took < 2.0, f"a whole request took {took:.1f} s to go")
    p.until(lambda f: meta_heard(p, "open the scratch pad and tell me of the tower") == (1, 1), "the two joined, sent once, as spoken", 15)
    p.until(lambda f: "short answer is" in aloud(p, n), "Meta's answer read aloud", 20)
    # (Meta's "…": nothing's read aloud, and it listens on)
    m = len(p.spoken())
    p.speak("hmm SAY \u2026")
    p.until(lambda f: meta_heard(p, "hmm SAY")[0] == 1, "the musing sent", 10)
    p.rest(3)
    expect("\u2026" not in aloud(p, m) and "..." not in aloud(p, m), f"its \u2026 was read aloud: {aloud(p, m)!r}")
    # (said while Meta's at the last: into that turn, never twice)
    p.speak("SLOW 60 describe the clock")
    p.until(lambda f: meta_heard(p, "SLOW 60 describe the clock")[0] == 1, "the request sent", 10)
    p.speak("and the bell too")
    p.until(lambda f: meta_heard(p, "and the bell too", True)[0] == 1, "the addition taken into the turn at work", 10)
    p.rest(4)
    expect(meta_heard(p, "SLOW 60 describe the clock")[0] == 1 and meta_heard(p, "and the bell too", True)[0] == 1, "something was sent twice")
    expect(meta_heard(p, "and the bell too")[0] == 0, "the addition went as a request of its own, after the turn")
    p.press(ON)
    p.until(lambda f: p.spoken()[-1]["do"] == "stop", "the microphone off", 3)
    quiet(p)


@check("6-317", own=True, ways=(DARK,), s=150)
def pause_really_pauses(p):
    "Paused on the card while somebody talks on, nothing more is written, however long; resumed, it's heard again"
    helper, models = rigs.HERE.parent / "desktop/baude-speech", pathlib.Path(os.path.expanduser("~/.cache/baude-voice"))
    if not helper.exists() or not (models / "silero_vad.onnx").exists():
        raise NotBuilt("the real helper and its models")
    note, aiff = p.rig.root / "talk", p.rig.root / "talk.aiff"
    talk = " ".join(f"{n} lanterns stand by the {at}." for n, at in zip("one two three four five six seven eight nine ten eleven twelve".split(), "door gate wall pond mill road bridge church river tower shed well".split()))
    subprocess.run(["say", "-v", "Samantha", "-o", str(aiff), f"{talk} {talk}"], check=True)
    subprocess.run(["afconvert", "-f", "WAVE", "-d", "LEI16@16000", "-c", "1", str(aiff), str(note)], check=True)
    a = p.mine()
    p.more.update(BAUDE_MIC=str(note), BAUDE_SPEECH=str(helper), BAUDE_VOICE_DIR=str(models))
    try:
        p.again()
        p.go_to(a)
        # (Space held, as `listen` does; the real helper writes down nothing of what it's asked)
        p.press(p.box)
        p._key("space", 0, True)
        p.see("Dictate", 2, kind="text")
        p._key("space", 0, False)
        p.until(lambda f: "three" in p.box.value.lower() or "3" in p.box.value, "the talk written down", 40)
        p.verb('shell front {"on":false}')
        p.until(lambda f: card(p), "the card", 3)
        on_card(p, "pause")
        card_has(p, "paused")
        # (what was said by then is still on its way for a moment)
        p.rest(2)
        said = p.box.value
        p.until(lambda f: "Dictation paused" in card(p), f"it saying it's paused, not {card(p)!r}", 12)
        p.rest(2)
        expect(p.box.value == said, f"it wrote on while paused: {said!r}, {p.box.value!r}")
        on_card(p, "pause")
        p.until(lambda f: len(p.box.value) > len(said) + 10, "it heard again", 15)
    finally:
        for k in ("BAUDE_MIC", "BAUDE_SPEECH", "BAUDE_VOICE_DIR"): p.more.pop(k, None)
        p.again()


@check("6-349", s=60)
def picks_tinyasr(p):
    "English dictation with tinyasr, including the last words, and where to get it"
    p.mine()
    name = "CPU / tinyasr (English)"
    p.hold(p.need(START), 0.7)
    p.need(name, 4)
    p.rest(0.3)
    p.shot("tinyasr-picker.png")
    p.press(p.need(name))
    p.rest(0.3)
    p.key("esc")
    listen(p)
    expect([x for x in p.spoken() if x["do"] == "dictate"][-1]["input"] == "tinyasr", "another model heard")
    p.speak("close the door")
    box_has(p, "close the")
    p.press(ON)
    box_has(p, "close the door")
    p.speak(missing=name)
    p.press(p.box)
    down(p, 0.45)
    p.press(p.need("=Dependencies", 5))
    p.see(name, 5)
    p.rest(0.5)
    p.shot("tinyasr-settings.png")
