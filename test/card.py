"""The voice card on a Mac is moved from anywhere on it, keeps its place and is still pressed: python3 -I test/card.py"""
import pathlib, subprocess, sys, tempfile

top = pathlib.Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory() as out:
    subprocess.run(["clang", "-fobjc-arc", "-Wall", "-Wextra", f"-I{top}/desktop/native", str(top / "test/card_test.m"), "-framework", "Cocoa", "-framework", "CoreText", "-o", f"{out}/card"], check=True)
    sys.exit(subprocess.run([f"{out}/card"]).returncode)
