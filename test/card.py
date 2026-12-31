"""The voice card on a Mac is moved from anywhere on it, keeps its place and is still pressed; its screenshot is cut and drawn on; a recording is made of its frames, played and marked; pictures are made small enough to go: python3 -I test/card.py"""
import pathlib, shutil, subprocess, sys, tempfile

top = pathlib.Path(__file__).resolve().parent.parent
bad = 0
with tempfile.TemporaryDirectory() as out:
    film = f"{out}/ten.mp4" if shutil.which("ffmpeg") else ""
    if film: subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=0x24324a:s=1200x700:d=10:r=30", "-pix_fmt", "yuv420p", film], check=True)
    for name in ("card", "mark", "picture", "record", "reel"):
        subprocess.run(["clang", "-fobjc-arc", "-Wall", "-Wextra", f"-I{top}/desktop/native", str(top / f"test/{name}_test.m"), "-framework", "Cocoa", "-framework", "CoreText", "-framework", "ImageIO", "-framework", "QuartzCore", "-framework", "AVFoundation", "-framework", "ScreenCaptureKit", "-framework", "CoreMedia", "-framework", "CoreVideo", "-framework", "CoreImage", "-o", f"{out}/{name}"], check=True)
        bad |= subprocess.run([f"{out}/{name}"] + ([film] if name == "reel" and film else [])).returncode
sys.exit(bad)
