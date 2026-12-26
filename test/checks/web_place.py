"""The page's Back and Forward, and loading it again: what the browser does with where the person is."""
from checks import *


def titled(p, title, what):
    p.until(lambda f: p.js("document.title").endswith(title), f"{what}: {title} in the tab", 15)


@check("D-31", "2-53", web="only", s=90)
def back_and_reload(p):
    "The browser's Back and Forward, and the mouse's, go through the chats shown; loaded again, the page shows the one that was open"
    one = p.mine()
    titled(p, one, "opened")
    two = p.mine()
    titled(p, two, "opened")
    p.js("history.back()")
    titled(p, one, "Back")
    p.js("history.forward()")
    titled(p, two, "Forward")
    p.call("mouse", type="mousePressed", x=600, y=300, button=3)
    p.call("mouse", type="mouseReleased", x=600, y=300, button=3)
    titled(p, one, "the mouse's Back")
    # (the browser went back with it: its Forward is there)
    p.js("history.forward()")
    titled(p, two, "Forward after the mouse's Back")
    p.again()
    titled(p, two, "loaded again")
    p.until(lambda f: p.box and f.words(p.pane), "its messages", 8)
    p.js("history.back()")
    titled(p, one, "Back past the reload")
    # (what's no page is kept as the page goes, however soon that is)
    p.press(p.box)
    p.key("ctrl+b")
    p.until(lambda f: not f.has("Search sessions"), "the left bar away", 4)
    p.again()
    titled(p, one, "loaded again")
    expect(not p.now.has("Search sessions"), "the left bar put away just before is back")
