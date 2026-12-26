"""The Android host's text atlas, compiled for this machine with a made-up source of lines: scrolled, it drops what went out of sight longest ago
and never empties itself, and what it has uploaded is always what its quads point at."""
import os, pathlib, subprocess, sys, tempfile
top = pathlib.Path(__file__).resolve().parents[1]
java = pathlib.Path(os.environ.get("JAVA_HOME") or "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home")
if not (java / "include/jni.h").exists():
    java = pathlib.Path(subprocess.run(["/usr/libexec/java_home"], capture_output=True, text=True).stdout.strip() or "/none")
if not (java / "include/jni.h").exists():
    sys.exit("no JDK here for jni.h")
with tempfile.TemporaryDirectory() as out:
    made = subprocess.run(["cc", "-std=c2x", "-O1", "-g", "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined", "-Wall", "-Wextra", "-Wno-unused-parameter",
                           f"-I{java}/include", f"-I{java}/include/darwin", f"-I{java}/include/linux", f"-I{top}/android/c/host", f"-I{top}/android", f"-I{top}/android/c",
                           str(top / "test/atlas_test.c"), str(top / "android/c/host/text_atlas_android.c"), "-lm", "-o", f"{out}/atlas"], capture_output=True, text=True)
    if made.returncode:
        sys.exit(made.stderr[-4000:])
    ran = subprocess.run([f"{out}/atlas"], capture_output=True, text=True)
    print(ran.stdout, end="")
    if ran.returncode:
        sys.exit("failed: " + (ran.stdout.strip().splitlines() or ["nothing said"])[-1] + ran.stderr[-3000:])
