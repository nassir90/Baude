"""The Android host's pictures and the copies its frame slots keep of them, compiled for this machine: each picture keeps its place, a slot copies
only the pictures it hasn't, and every copy has every picture's own pixels after any run of comings and goings."""
import pathlib, subprocess, sys, tempfile
top = pathlib.Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory() as out:
    made = subprocess.run(["cc", "-std=c2x", "-O1", "-g", "-fsanitize=address,undefined", "-fno-sanitize-recover=undefined", "-Wall", "-Wextra",
                           f"-I{top}/android/c/host", str(top / "test/pictures_test.c"), "-o", f"{out}/pictures"], capture_output=True, text=True)
    if made.returncode or made.stderr.strip():
        sys.exit(made.stderr[-4000:])
    ran = subprocess.run([f"{out}/pictures"], capture_output=True, text=True)
    print(ran.stdout, end="")
    if ran.returncode:
        sys.exit("failed: " + (ran.stdout.strip().splitlines() or ["nothing said"])[-1] + ran.stderr[-3000:])
