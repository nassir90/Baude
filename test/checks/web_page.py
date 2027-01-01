"""What only the web page has: signing in and out, and its server going away."""
from checks import *
from checks.reading import word_at
from checks.transcript import wrote

form = "!document.getElementById('sign-in').hidden"


def page(p, code, what, s=6):
    end = time.time() + s * rigs.longer()
    while not p.js(code):
        expect(time.time() < end, f"never came: {what}")
        time.sleep(0.05)


@check("D-31", web="only", own=True)
def web_sign_in(p):
    "Signed out there's only the form, saying nothing is wrong; a wrong password says so; the right one brings the list"
    p.press("Main menu")
    p.press(p.need("Sign out", 6))
    page(p, form, "the form")
    page(p, "fetch('/api/me').then(r => r.status === 204)", "the server to forget this browser")
    p.again()
    page(p, form, "the form again")
    expect(p.js("document.getElementById('wrong').textContent") == "", "a first visit says something's wrong")
    p.js("(() => { const f = document.getElementById('sign-in').elements; f.name.value = 'fixture'; f.password.value = 'no'; document.getElementById('sign-in').requestSubmit() })()")
    page(p, "document.getElementById('wrong').textContent !== ''", "what went wrong")
    p.call("sign_in", name=p.rig.d["account"], password=p.rig.d["password"])
    p.see("Juniper", 8)


@check("D-12", "6-12", "5-12", web="only")
def first_keys(p):
    "The page opens with the keys in the message box, and the first box pressed has them, not the last"
    for box, words in ((None, "first words"), ("Search sessions", "bulb"), ("Search sessions", "lamp")):
        p.again()
        p.see("Juniper", 8)
        p.settle(0.4, 4)
        p.js("localStorage.length")
        if box:
            p.press(box)
        p.type(words)
        p.rest(0.4)
        said = p.box.value
        if box:
            expect(words not in said, f"what was typed in {box!r} went to the message box")
            expect(p.now.field and p.now.field.value == words, f"{box!r} hasn't got {words!r}")
        else:
            expect(words in said, f"typed as the page opened, the message box has {said!r}")
            p.key("cmd+a")
            p.key("backspace")


@check("D-3", "D-16", web="only", own=True, s=60)
def server_away(p):
    "With the server away the chat stays as it is, says so, and is itself again when it's back"
    p.mine()
    words = last = p.now.words(p.pane)[:60]
    away = threading.Thread(target=p.rig.bounce, args=("server", 3))
    away.start()
    p.rest(2)
    expect(last in p.now.words(p.pane), "the chat went with its server")
    away.join()
    p.until(lambda f: "onnect" not in f.words(p.pane), "its host back soon after the server (it dials it again after 1, 2, 4 s)", 12)
    said = p.fresh("back again")
    p.say(said)
    p.show(said, 5)
    p.show("The short answer is", 25)
    expect(p.host_has(said) == 1, "it went twice")



@check("B-42", web="only")
def faded_title(p):
    "A title too long for its row fades into the row, not through black: also where the page draws without WebGPU"
    p.row("A child with a title that goes on")
    p.move((700, 8))
    p.settle()
    r = p.now.find("A child with a title", kind="text").rect
    get = p.pixels()
    ground = get(r.x + 40, r.y - 3)
    for x in range(int(p.side.right) - 90, int(p.side.right) - 40, 2):
        c = get(x, r.y + 0.5)
        expect(all(a >= b - 3 for a, b in zip(c, ground)), f"darker than its row at {x}: {c}, on {ground}")


@check("B-1", ways=(Way(True, (390, 780)),), web="only")
def narrow_search(p):
    "On a page as narrow as a phone the search over the list takes what's typed, as the page opens"
    p.press("Search sessions", role="field")
    p.type("lamp")
    p.until(lambda f: f.field and f.field.value == "lamp", "what's typed")


@check("P509-1", web="only")
def menu_unringed(p):
    "A row's menu opened by the mouse just after a key was pressed draws no ring round the whole page"
    p.press(p.box)
    p.key("esc")
    p.right(p.row("Repaint the hands"))
    p.see("Move to Trash", 3)
    p.rest(0.5)                             # (never still: the dots of chats at work go on in the list)
    get = p.pixels()
    ground = get(550, 6)
    expect(all(get(x, y) == ground for x in range(1, 6) for y in range(1, 6)), "a ring at the page's corner")


@check("P178-1", web="only")
def turning_in_its_place(p):
    "While a command runs, its card has the turning mark at its right, and nothing's drawn across the chat (also without WebGPU)"
    p.go_to("Working away")
    p.see("Background", 8)
    p.rest(0.4)
    get = p.pixels()
    left = p.box.rect.x - 3
    ground = get(left, p.pane.cy)
    stray = [y for y in range(int(p.pane.y) + 8, int(p.box.rect.y) - 14) if get(left, y) != ground]
    expect(not stray, f"something in the chat's empty margin, {left:.0f} across, at {stray[:4]}")


@check("D-16", web="only", own=True, s=90)
def asleep(p):
    "A page that slept while its server went away and came back is itself again as it wakes, without waiting for its next try; what was sent goes once"
    p.mine()
    p.call("sleep", on=True)
    p.rig.bounce("server", 12)
    time.sleep(3)
    p.call("sleep", on=False)
    end = time.time()
    p.until(lambda f: "onnect" not in f.words(p.pane), "its host back as it wakes", 6)
    said = p.fresh("awake again")
    p.say(said)
    p.show("The short answer is", 25)
    expect(p.host_has(said) == 1, "it went twice, or not at all")


KEPT = """(async () => {
  const d = await new Promise((ok, no) => { const r = indexedDB.open('baude', 1); r.onsuccess = () => ok(r.result); r.onerror = () => no(r.error) })
  const names = await new Promise((ok, no) => { const r = d.transaction('files').objectStore('files').getAllKeys(); r.onsuccess = () => ok(r.result); r.onerror = () => no(r.error) })
  d.close()
  return [...names, ...Object.keys(localStorage), ...Object.keys(sessionStorage)].join('\\n')
})()"""


@check("D-29", "D-31", "D-16", web="only", s=60)
def loaded_again(p):
    "Loaded again, the page has the chat's name, what it runs on and the list where it was from its first frame on, and never another state on the way"
    title = p.mine()
    p.settle(0.3, 6)
    top = Rect(p.edge, 0, 2000, 46)
    side, pane, at = p.side, p.pane, p.now.scrolled(p.side)
    expect(at > 100, f"the chat's row is near the list's top ({at}): nothing to see")
    name, listed = p.now.words(top), title in p.now.words(side)
    expect(listed, "the chat's row isn't in sight before")
    # (told by its row: others speak meanwhile, and their groups go over it)
    row = lambda f: next((l.rect.y for l in f.lines if title in l.text and side.holds(l.rect.x, l.rect.cy)), None)
    was = row(p.now)
    for turn in range(2):
        n = p.now.n
        p.again()
        p.until(lambda f: f.words(pane) and title in f.words(side), "the chat and its row", 8)
        p.rest(0.6)
        all_ = list(p.frames)
        since = max((i for i in range(1, len(all_)) if all_[i].n < all_[i - 1].n), default=None)      # (a page counts its frames from 1)
        expect(since is not None, "it wasn't loaded again")
        seen = [f for f in all_[since:] if f.words(top)]
        expect(seen, "no frame since it was loaded again")
        for f in seen:
            expect("Can't connect" not in f.all, "it says a host can't be reached before it's been tried")
            expect("New session" not in f.words(top), f"the header says New session on the way: {f.words(top)!r}")
            hexed = re.search(r"\b[0-9a-f]{16}\b", f.all)
            expect(not hexed, f"a host's id is shown: {hexed and hexed.group(0)}")
        # (what isn't known till its host is back comes with it: a busy machine takes longer)
        p.until(lambda f: f.words(top) == name and "Looking for" not in f.all, "its host back, and the header as it was", 8)
        expect(p.now.words(top) == name, f"the header said {name!r}, now {p.now.words(top)!r}")
        now = row(p.now)
        expect(now is not None and abs(now - was) < 40, f"the open chat's row was at {was}, now at {now}")


@check("D-26", "D-53", web="only")
def back_shuts(p):
    "The browser's Back closes what's open over the page and leaves the page, wide or narrow; the next one goes back"
    first = p.go_to("Repaint the hands")
    second = p.go_to("Fix the slow clock")
    top = Rect(p.edge, 0, 2000, 46)
    for open_it, sign in ((lambda: p.press("open-menu"), "Changelog"), (lambda: p.key("cmd+k"), "out of ")):
        open_it()
        p.see(sign)
        p.settle(0.2, 3)
        p.js("history.back()")
        p.gone(sign)
        p.rest(0.3)
        p.chat_shown(second)
    p.js("history.back()")
    p.chat_shown(first)


@check("D-31", web="only", own=True, s=60)
def signed_in_again(p):
    "Signed out, nothing read of the chats stays in the browser; signed in again, the open chat is there without being opened anew"
    p.mine()
    words = p.now.words(p.pane)[:60]
    expect(words, "the chat has nothing in it")
    page(p, KEPT + ".then(k => k.includes('chats/'))", "the chat kept in the browser")
    p.press("Main menu")
    p.press(p.need("Sign out", 6))
    page(p, form, "the form")
    page(p, KEPT + ".then(k => !k.includes('chats/') && !k.includes('hosts.json'))", "the browser to let go of what was read")
    p.call("sign_in", name=p.rig.d["account"], password=p.rig.d["password"])
    p.see("Juniper", 8)
    p.until(lambda f: words in f.words(p.pane), "the chat that was open", 6)


@check("D-29", web="only")
def notice_centred(p):
    "A notice's words are in its middle, as they're drawn: as much room before them as after"
    wrote(p, lambda c: (c.user("Where is it"), c.says("It's at [the harbour notes](https://harbour.example/notes) now.")))
    p.show("the harbour notes", 8)
    p.settle(0.4, 4)
    p.right(word_at(p, "harbour"))
    p.press(p.see("Copy Link", 3))
    said = p.see("Link copied", 4, kind="text").rect
    p.settle(0.3, 3)
    pill = min((Rect(*q[:4]) for q in p.now.raw["fill"] if Rect(*q[:4]).holds(said.cx, said.cy) and q[2] < 600), key=lambda r: r.w)
    get = p.pixels()
    lit = [x / 2 for x in range(int(pill.x * 2) + 12, int(pill.right * 2) - 12) if any(min(get(x / 2, y / 2)) > 150 for y in range(int(said.y * 2), int(said.bottom * 2)))]
    expect(lit, "none of its words are drawn")
    before, after = lit[0] - pill.x, pill.right - lit[-1]
    expect(abs(before - after) <= 4, f"{before} before the words and {after} after them")


@check("2-8", web=True)
def new_session_keeps_folder(p):
    "A new session in a chat's folder leaves that folder's group first in the list, lit"
    p.go_to("Repaint the hands")
    lit = p.now.find("clock on Workshop", kind="text", inside=p.side)
    expect(lit, "the open chat's group isn't in sight")
    y, ink = lit.rect.y, lit.words[0].ink
    p.press("=New session")
    p.chat_shown("New session")
    p.settle(0.3, 3)
    now = p.now.find("clock on Workshop", kind="text", inside=p.side)
    expect(now and abs(now.rect.y - y) < 40, f"the group was at {y}, now {now and now.rect.y}")
    expect(now.words[0].ink == ink, "the group isn't lit any more")
