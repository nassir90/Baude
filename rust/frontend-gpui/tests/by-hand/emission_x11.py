"""emission.py's hand on Linux: real key and pointer events from the X server (XTEST), and pictures of the window with its
page in it. In a display and session of its own, never the person's:
    xvfb-run -a dbus-run-session -- python3 emission.py EMISSION - OUT CASE…
Needs python-xlib, xclip and ImageMagick. A page can't be asked from outside there, so it asks what's wanted of it."""
import itertools
import json
import os
import queue
import subprocess
import time

from Xlib import XK, X, display
from Xlib.ext import xtest

import __main__ as emission

ASKS = b"""<script>const me=new Date().getTime()+Math.random();(async()=>{let said='';for(;;){let r;try{r=await fetch('/ask?'+me+' '+location,{method:'POST',body:said})}
catch{return}const code=await r.text();said='';if(code)try{said=JSON.stringify(eval(code))??'null'}catch(e){said=JSON.stringify('threw: '+e)}else await new Promise(r=>setTimeout(r,50))}})()</script>"""


class Site(emission.Site):
    pages, asked, said = {}, queue.Queue(), queue.Queue()

    def do_GET(self):
        super().do_GET()
        if self.path != "/notes.zip":
            self.wfile.write(ASKS)

    def do_POST(self):
        me, url = self.path.split("?")[1].split("%20", 1)
        self.pages.setdefault(me, url)
        body = self.rfile.read(int(self.headers["Content-Length"]))
        if body:
            self.said.put(json.loads(body))
        code = b""
        if me == next(iter(self.pages)) and not self.asked.empty():
            code = self.asked.get().encode()
        self.send_response(200)
        self.end_headers()
        self.wfile.write(code)


class App(emission.App):
    MENU, NEW, COPY, SITE, DO = (682, 23), (710, 213), (710, 248), (321, 267), (651, 307)
    PIXELS, SHOWS = 1, False
    KEYS = {"cmd": "Control_L", "ctrl": "Control_L", "shift": "Shift_L", "escape": "Escape", "enter": "Return", " ": "space",
            "!": "exclam", "&": "ampersand", ":": "colon", "/": "slash", ".": "period"}

    def __init__(self, root, binary, hand, url, name):
        assert os.environ.get("DISPLAY", ":0") != ":0" and "WAYLAND_DISPLAY" not in os.environ, "a display of its own is needed"
        self.x = display.Display()
        Site.pages.clear()
        super().__init__(root, binary, hand, url, name)

    def hand(self, line):
        op, _, rest = line.partition(" ")
        return getattr(self, "do_" + op)(rest)

    def window(self):
        for w in self.x.screen().root.query_tree().children:
            if w.get_geometry().width > 300 and w.get_attributes().map_state == X.IsViewable:
                return w

    def do_views(self, _):
        w = self.window()
        if w is None:
            return None
        if self.x.get_input_focus().focus != w:
            w.set_input_focus(X.RevertToParent, X.CurrentTime)
        pages = []
        for page, url in itertools.zip_longest(w.query_tree().children, Site.pages.values(), fillvalue=""):
            if page:
                at = page.get_geometry()
                hidden = page.get_attributes().map_state != X.IsViewable
                pages.append({"url": url.replace("%20", " "), "at": [at.x, at.y, at.width, at.height], "hidden": hidden})
        return {"pages": pages}

    def do_js(self, code):
        Site.asked.put(code)
        return Site.said.get(timeout=10)

    def point(self, x, y):
        at = self.window().get_geometry()
        xtest.fake_input(self.x, X.MotionNotify, x=int(at.x + x), y=int(at.y + y))
        self.x.sync()
        time.sleep(0.15)

    def do_click(self, at):
        self.point(*map(float, at.split()))
        for press in (X.ButtonPress, X.ButtonRelease):
            xtest.fake_input(self.x, press, 1)
            self.x.sync()
            time.sleep(0.05)

    def press(self, keys):
        codes = []
        for key in keys:
            sym = XK.string_to_keysym(self.KEYS.get(key, key))
            code = self.x.keysym_to_keycode(sym)
            if self.x.keycode_to_keysym(code, 0) != sym:
                codes.append(self.x.keysym_to_keycode(XK.XK_Shift_L))
            codes.append(code)
        for code in codes:
            xtest.fake_input(self.x, X.KeyPress, code)
        for code in reversed(codes):
            xtest.fake_input(self.x, X.KeyRelease, code)
        self.x.sync()
        time.sleep(0.05)

    def do_key(self, keys):
        self.press(keys.split("+"))

    def do_text(self, words):
        for letter in words:
            self.press([letter])

    def do_layout(self, layout):
        XK.load_keysym_group("xkb")  # (the dead keys' names)
        subprocess.run(["setxkbmap", *layout.split()], check=True)
        self.x = display.Display()
        time.sleep(1)

    def do_clip(self, words):
        xclip = ["xclip", "-selection", "clipboard"]
        if not words:
            return subprocess.run([*xclip, "-o"], capture_output=True, text=True, timeout=10).stdout
        quiet = subprocess.DEVNULL
        subprocess.run([*xclip, "-i"], input=words, text=True, stdout=quiet, stderr=quiet, check=True)

    def do_shot(self, path):
        subprocess.run(["import", "-window", hex(self.window().id), path], check=True)
        return path

    def do_press(self, _):
        self.bar(500, 375)  # (a message's OK, in the middle of the window)

    def bmp(self, png, bmp):
        subprocess.run(["magick", png, "-type", "TrueColor", "BMP3:" + bmp], check=True)
