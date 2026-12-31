"""The voice card on a Mac is moved from anywhere on it, keeps its place and is still pressed; its screenshot is cut and drawn on; a recording is made of its frames; pictures are made small enough to go: python3 -I test/card.py"""
import pathlib, subprocess, sys, tempfile

top = pathlib.Path(__file__).resolve().parent.parent
bad = 0
with tempfile.TemporaryDirectory() as out:
    for name in ("card", "mark", "picture", "record"):
        subprocess.run(["clang", "-fobjc-arc", "-Wall", "-Wextra", f"-I{top}/desktop/native", str(top / f"test/{name}_test.m"), "-framework", "Cocoa", "-framework", "CoreText", "-framework", "ImageIO", "-framework", "QuartzCore", "-framework", "AVFoundation", "-framework", "ScreenCaptureKit", "-framework", "CoreMedia", "-framework", "CoreVideo", "-o", f"{out}/{name}"], check=True)
        bad |= subprocess.run([f"{out}/{name}"]).returncode
sys.exit(bad)
