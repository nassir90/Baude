#!/usr/bin/env python3
"""The display's own pointer moved now and then (XTest), for a GPUI window: it reads X events only as its socket wakes
it, and on an idle Xvfb nothing does, so it never draws. Not anyone's mouse: the scene's display only.

    nudge.py WIDTH HEIGHT SECONDS
"""
import ctypes
import os
import sys
import time

w, h, secs = int(sys.argv[1]), int(sys.argv[2]), float(sys.argv[3])
x11, xtst = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
display = ctypes.c_void_p(x11.XOpenDisplay(os.environ["DISPLAY"].encode()))
end = time.time() + secs
while time.time() < end:
    for x, y in ((w // 2, 8), (w + 200, h + 100)):
        xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
        x11.XFlush(display)
    time.sleep(0.25)
