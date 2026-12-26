"""Verify every native library as shipped, including its position in the signed APK."""
import os, pathlib, re, shutil, struct, subprocess, sys, tempfile, zipfile

PAGE = 16384

def check(apk):
    sdk = pathlib.Path(os.environ.get("ANDROID_HOME", pathlib.Path.home() / "Library/Android/sdk"))
    ndk = pathlib.Path(os.environ.get("ANDROID_NDK_HOME", sdk / "ndk/28.2.13676358"))
    reader = next(ndk.glob("toolchains/llvm/prebuilt/*/bin/llvm-readelf"), None) or shutil.which("llvm-readelf") or shutil.which("readelf")
    if not reader:
        raise SystemExit("need llvm-readelf or readelf")
    subprocess.run([sdk / "build-tools/35.0.0/zipalign", "-c", "-P", "16", "4", apk], check=True)
    with zipfile.ZipFile(apk) as z, open(apk, "rb") as f, tempfile.TemporaryDirectory() as d:
        libs = [i for i in z.infolist() if i.filename.endswith(".so")]
        if not any(i.filename.endswith("/libapp.so") for i in libs):
            raise SystemExit("missing libapp.so")
        for entry in libs:
            f.seek(entry.header_offset + 26)
            offset = entry.header_offset + 30 + sum(struct.unpack("<HH", f.read(4)))
            if entry.compress_type != zipfile.ZIP_STORED or offset % PAGE:
                raise SystemExit(f"{entry.filename} compressed or misaligned at {offset:#x}")
            path = pathlib.Path(d) / "library.so"
            with z.open(entry) as src, path.open("wb") as dst:
                shutil.copyfileobj(src, dst)
            headers = subprocess.check_output([reader, "-lW", path], text=True)
            loads = [line.split() for line in headers.splitlines() if re.match(r"^\s*LOAD\s", line)]
            if not loads or any(int(r[-1], 0) < PAGE or (int(r[1], 0) - int(r[2], 0)) % PAGE for r in loads):
                raise SystemExit(f"{entry.filename} incompatible LOAD headers: {loads}")
            print(f"{entry.filename} stored at {offset:#x}, LOAD alignment", *(r[-1] for r in loads))

if __name__ == "__main__":
    check(sys.argv[1] if len(sys.argv) > 1 else "android/baude.apk")
