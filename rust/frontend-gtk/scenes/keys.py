#!/usr/bin/env python3
"""Keys pressed on the scene's display (XTest), for a GPUI window's keyboard checks: each argument a key by its X
keysym name, "+" joining modifiers ("Tab", "shift+Tab", "Return"). The scene's display only, never anyone's.

    keys.py KEY [KEY ...]
"""
import ctypes
import os
import sys
import time

x11, xtst = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XStringToKeysym.restype = ctypes.c_ulong
x11.XStringToKeysym.argtypes = [ctypes.c_char_p]
x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
display = ctypes.c_void_p(x11.XOpenDisplay(os.environ["DISPLAY"].encode()))
MODS = {"shift": "Shift_L", "ctrl": "Control_L", "alt": "Alt_L"}


def code(name):
    return x11.XKeysymToKeycode(display, x11.XStringToKeysym(MODS.get(name.lower(), name).encode()))


def press(codes, down):
    for c in codes:
        xtst.XTestFakeKeyEvent(display, c, down, 0)
        x11.XFlush(display)


# (the pointer on the window first: with no window manager the keys go where it is)
xtst.XTestFakeMotionEvent(display, -1, 5, 5, 0)
x11.XFlush(display)
time.sleep(0.4)
for key in sys.argv[1:]:
    codes = [code(part) for part in key.split("+")]
    press(codes, True)
    time.sleep(0.05)
    press(reversed(codes), False)
    # (the pointer moved too: GPUI reads X events only as its socket wakes it, as nudge.py)
    xtst.XTestFakeMotionEvent(display, -1, 5, 5, 0)
    x11.XFlush(display)
    time.sleep(0.4)
