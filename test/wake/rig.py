"""Only in a disposable, non-owner build (android/build.sh with WAKE_RIG=1): "Hey Meta" hears files pushed to the app's own folder on the
emulator, /sdcard/Android/data/baude.blood/files/wake/say.wav, in place of the microphone."""
from pathlib import Path
src = Path("java/baude/blood/Wake.java").read_text()
start = "        try {\n            ears = spotter(this);"
assert start in src
src = src.replace(start, '        rig = new File(getExternalFilesDir(null), "wake").getAbsolutePath();\n        new File(rig).mkdirs();\n' + start)
Path("out/Wake.java").write_text(src)
