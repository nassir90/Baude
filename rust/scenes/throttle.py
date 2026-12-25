"""stdin passed on to stdout at most RATE bytes a second, how many it's passed kept in the file COUNT; while there's a
file COUNT.cut, nothing (a link gone quiet). For stream.sh: throttle.py RATE COUNT"""
import os
import sys
import time

rate, count = float(sys.argv[1]), sys.argv[2]
sent, free, kept = 0, time.monotonic(), 0.0
while data := os.read(0, 16384):
    while os.path.exists(count + ".cut") or os.path.exists(count + ".away"):
        time.sleep(0.05)
    # (a sleep that ran over is made up for)
    free = max(free, time.monotonic() - 0.1) + len(data) / rate
    time.sleep(max(0.0, free - time.monotonic()))
    sent += len(data)
    while data:
        data = data[os.write(1, data):]
    if time.monotonic() - kept > 0.02:
        kept = time.monotonic()
        with open(count + ".new", "w") as f:
            f.write(str(sent))
        os.replace(count + ".new", count)
