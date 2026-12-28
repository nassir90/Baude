"""A film on another host moves on a Mac long before it's all here, and at once from where it's put if that's here: python3 -I test/film.py"""
import json, pathlib, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

top = pathlib.Path(__file__).resolve().parent.parent
ffmpeg = shutil.which("ffmpeg") or "/opt/homebrew/bin/ffmpeg"

def film(to, seconds, size, rate):
    # (a whole picture each ten seconds, as in recordings of screens; its index at its end, as a camera writes it)
    subprocess.run([ffmpeg, "-v", "error", "-y", "-f", "lavfi", "-i", f"testsrc2=s={size}:r=30:d={seconds},noise=alls=18:allf=t", "-f", "lavfi", "-i", f"sine=f=330:d={seconds}",
                    "-c:v", "libx264", "-preset", "veryfast", "-b:v", rate, "-maxrate", rate, "-bufsize", "6M", "-g", "300", "-sc_threshold", "0", "-pix_fmt", "yuv420p", "-c:a", "aac", to], check=True)

# film, MB a second, seconds there and back; how much of it may come first (%), and how long it may take where it's put: seen already, and not here yet
CASES = [("clip", "0.18", "0.08", 20, 0.6, 8), ("clip", "1", "0.08", 27, 0.6, 1), ("long", "0.6", "0.08", 5, 0.6, 7), ("long", "3", "0.08", 6, 0.6, 2)]
with tempfile.TemporaryDirectory() as out:
    kits = [x for k in ("Cocoa", "AVFoundation", "CoreMedia", "CoreVideo", "ImageIO", "WebKit", "QuartzCore") for x in ("-framework", k)]
    subprocess.run(["clang", "-O1", "-fobjc-arc", "-Wall", "-Wextra", f"-I{top}/desktop/native", str(top / "test/film_test.m"), *kits, "-o", f"{out}/film"], check=True)
    with ThreadPoolExecutor() as many:
        list(many.map(lambda a: film(*a), [(f"{out}/clip.mp4", 25, "960x540", "1500k"), (f"{out}/long.mp4", 90, "1280x720", "6M")]))
        said = list(many.map(lambda c: subprocess.run([f"{out}/film", f"{out}/{c[0]}.mp4", c[1], c[2]], capture_output=True, text=True, timeout=120).stdout, CASES))
bad = 0
for (name, rate, _, share, seen, new), s in zip(CASES, said):
    d = json.loads(s.splitlines()[-1])
    ok = not d["failed"] and d["share"] <= share and all(0 < d[k] <= seen for k in ("back", "near", "again")) and 0 < d["far"] <= new and 0 < d["ended"] <= 2
    bad += not ok
    print("ok  " if ok else "FAIL", name, f"{rate} MB/s", d)
sys.exit(bad > 0)
