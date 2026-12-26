"""What a browser gives the page: files dropped and pasted, formatting, notifications, the tab's count."""
from checks import *

PNG = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP8z8DAwMDAxMDAwMDAAAANHQEDasKb6QAAAABJRU5ErkJggg=="
MADE = """const bytes = Uint8Array.from(atob(%r), c => c.charCodeAt(0)), t = new DataTransfer()
const png = n => t.items.add(new File([bytes], n, { type: 'image/png' })), text = (n, w) => t.items.add(new File([w], n, { type: 'text/plain' }))
""" % PNG


def paste(p, what):
    p.js("(() => { %s; %s; document.activeElement.dispatchEvent(new ClipboardEvent('paste', { clipboardData: t, bubbles: true, cancelable: true })) })()" % (MADE, what))


def drop(p, what, at):
    p.js("""(() => { %s; %s; for (const k of ['dragover', 'drop']) document.elementFromPoint(%d, %d).dispatchEvent(new DragEvent(k, { dataTransfer: t, clientX: %d, clientY: %d, bubbles: true, cancelable: true })) })()""" % (MADE, what, *at, *at))


@check("6-22", "6-21", "D-23", web="only", s=90)
def given_files(p):
    "In the page a pasted picture is attached, a dropped one too, a text file's words go in the box, and a list copied as HTML keeps its marks"
    p.mine()
    p.press(p.box)
    paste(p, "png('image.png')")
    p.until(lambda f: f.find("Remove"), "the pasted picture", 8)
    p.shot("web-pasted.png")
    p.press(p.need("Remove"))
    p.until(lambda f: not f.find("Remove"), "it gone", 5)
    c = p.box.rect
    drop(p, "png('harbour.png')", (int(c.cx), int(c.y - 80)))
    p.need("Remove harbour.png", 8)
    p.press(p.need("Remove harbour.png"))
    drop(p, "text('notes.txt', 'lamp oil\\nmatches')", (int(c.cx), int(c.y - 80)))
    p.until(lambda f: "lamp oil" in (p.box.value or ""), "the text file's words", 8)
    p.key("cmd+a"); p.key("backspace")
    paste(p, "t.setData('text/plain', 'one two'); t.setData('text/html', '<ul><li>one <b>two</b></li></ul>')")
    p.until(lambda f: "two" in (p.box.value or ""), "the list", 5)
    expect("one" in p.box.value and p.box.value.strip() != "one two", f"its marks are gone: {p.box.value!r}")
    p.key("cmd+a"); p.key("backspace")


@check("3-56", "5-63", web="only", s=130)
def told(p):
    "A chat that's done while another is looked at is notified, once, and pressing that opens it; the tab counts what waits in the Inbox"
    p.js("""(() => { globalThis.told = []; globalThis.Notification = class { static permission = 'granted'; constructor(title, o) { this.title = title; Object.assign(this, o); told.push(this) } close() { this.closed = true; this.onclose?.() } } })()""")
    title = p.mine()
    p.say("SLOW 400")                             # (longer than the way to another chat takes on a slow machine)
    p.until(lambda f: p.is_working(f), "it to work", 8)
    p.mine()
    end = time.time() + 60 * p.slow
    while not p.js("told.length"):
        expect(time.time() < end, "never notified"); time.sleep(0.2)
    expect(title in p.js("told[0].title + ' ' + told[0].body"), f"it doesn't say which chat: {p.js('told[0].title')!r}")
    p.js("told[0].onclick()")
    p.until(lambda f: p.js("document.title").endswith(title), "the chat it's about", 8)
    waits = p.js("document.title")
    expect(re.match(r"\(\d+\) ", waits), f"no count on the tab: {waits!r}")
    expect(p.js("document.querySelector('link[rel=icon]').href.startsWith('data:')"), "none on its icon")


@check("6-74", web="only", s=60)
def sound_plays(p):
    "In the page a sound a reply names plays in its card, pauses, goes where its line is pressed, comes to its end and plays again"
    p.go_to("Pictures, films and sounds by name")
    p.press(p.need("Play bell.wav", 8))
    far = lambda f: next((l.text for l in f.lines if "/ 0:0" in l.text or re.match(r"0:0\d", l.text)), "")
    p.until(lambda f: f.find("=Pause") and "0:06" in far(f), "the bell to play", 8)
    p.until(lambda f: re.search(r"0:0[1-3]", far(f)), "a second of it", 6)
    p.shot("web-sound.png")
    p.press(p.need("=Pause"))
    play = p.need("Play bell.wav", 4).rect
    p.rest(0.5)                                     # (where it stopped is told after it has)
    stood = far(p.now)
    p.rest(1.2)
    expect(far(p.now) == stood, f"it goes on while paused: {stood}, then {far(p.now)}")
    p.press(p.need("Play bell.wav"))
    p.need("=Pause", 4)
    # (nine tenths along its line, which begins 12 past the button)
    p.press((play.right + 12 + 0.9 * 150, play.bottom - 2))
    p.need("Play bell.wav", 12)
    p.press(p.need("Play bell.wav"))
    p.until(lambda f: f.find("=Pause") and re.search(r"0:0[1-3]", far(f)), "it to play again", 8)


@check("3-56", "5-63", web="only", s=130)
def told_by_worker(p):
    "Where a browser shows notifications only through a worker, as a phone's does, one comes that way, and pressing it opens the chat"
    p.js("""(() => {
      globalThis.told = []
      globalThis.Notification = class { static permission = 'granted'; constructor() { throw new TypeError('Illegal constructor') } }
      ServiceWorkerRegistration.prototype.showNotification = async function (title, o) { told.push({ title, ...o, by: this.active?.scriptURL }) }
    })()""")
    title = p.mine()
    p.say("SLOW 400")                             # (longer than the way to another chat takes on a slow machine)
    p.until(lambda f: p.is_working(f), "it to work", 8)
    p.mine()
    end = time.time() + 60 * p.slow
    while not p.js("told.length"):
        expect(time.time() < end, "never notified"); time.sleep(0.2)
    expect(p.js("told[0].by").endswith("/worker.js"), "not by the page's worker")
    expect(title in p.js("told[0].title + ' ' + told[0].body"), f"it doesn't say which chat: {p.js('told[0].title')!r}")
    p.js("navigator.serviceWorker.dispatchEvent(new MessageEvent('message', { data: { opened: told[0].data } }))")
    p.until(lambda f: p.js("document.title").endswith(title), "the chat it's about", 8)


@check("4-15", web="only", s=60)
def copies_over_http(p):
    "On a page from plain http, which has no clipboard of its own, Copy still copies"
    p.go_to("Files by their names")
    p.js("""(() => {
      globalThis.took = []
      Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true })
      addEventListener('copy', e => setTimeout(() => took.push(e.clipboardData.getData('text/plain'))))
      const had = DataTransfer.prototype.setData
      DataTransfer.prototype.setData = function (k, v) { took.push(v); return had.call(this, k, v) }
    })()""")
    p.press((p.pane.x + 6, p.pane.y + 30))
    p.key("cmd+a")
    p.key("cmd+c")
    p.rest(0.5)
    expect(any(len(t) > 40 for t in p.js("took")), f"nothing was copied: {p.js('took')}")


@check("6-346", web="only", own=True, s=110)
def no_errors(p):
    "The page signs in, lists chats, sends, allows from the Inbox and is loaded again with a message on its way, which is there once; nothing's said wrong in the console"
    from checks.inbox import inbox, right
    title = p.mine()
    a, b = p.fresh("sent from the page"), p.fresh("sent as it goes")
    w = p.watch()
    p.say(a)
    p.until(lambda f: p.bubble(a, f), "it at once", 2)
    p.show("The short answer is", 15)
    p.done()
    w.stop().never_twice(a, inside=p.pane)
    inbox(p, "May I list the files?")
    p.press("Allow", kind="control", inside=right(p))
    p.lack("Deny", 8, inside=right(p))
    p.go_to(title)
    p.say(b)
    p.again()
    p.go_to(title)
    p.until(lambda f: p.bubble(b, f), "it after the page is loaded again", 15)
    p.settle(0.5, 8)
    expect(p.now.words(p.pane).count(b) == 1, f"it's there {p.now.words(p.pane).count(b)} times")
    wrong = [x for x in p.call("said") if x.startswith(("ERROR", "EXCEPTION"))]
    expect(not wrong, f"the console has {wrong[:3]}")
