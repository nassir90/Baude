"""The GPUI app's window grabbed off this Xvfb once it's up: it reads X events only when its socket is readable, so on
an idle Xvfb it never draws what came in after its first frame. This display's own pointer is moved (XTest) every
quarter second, each move a frame, till it's ready and SETTLE seconds more; then the screen's top-left SIZE is saved.

    python3 gpui_grab.py OUT.png WxH READY_FILE PID [SETTLE]
"""
import ctypes
import os
import sys
import time

from PIL import ImageGrab

out, size, ready, pid = sys.argv[1], tuple(map(int, sys.argv[2].split("x"))), sys.argv[3], int(sys.argv[4])
settle = float(sys.argv[5]) if len(sys.argv) > 5 else 4.0
x11, xtst = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
display = ctypes.c_void_p(x11.XOpenDisplay(os.environ["DISPLAY"].encode()))


def alive():
    try:
        os.kill(pid, 0)
        return True
    except OSError:
        return False


def nudge():
    for x, y in ((size[0] // 2, 8), (size[0] + 100, size[1] + 100)):
        xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
        x11.XFlush(display)


deadline = time.time() + 60
while not os.path.exists(ready) and alive() and time.time() < deadline:
    nudge()
    time.sleep(0.25)
end = time.time() + settle
while time.time() < end and alive():
    nudge()
    time.sleep(0.25)
ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).crop((0, 0, *size)).save(out)
