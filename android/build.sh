#!/bin/sh
# Builds android/baude.apk.
#   ./android/build.sh              CODE=n (else how many landings there are) and NAME=x: its version
#   CODE=n ./android/build.sh --again FILE    what's built already, under another version, in FILE (test/phone.py updates)
#   LTO=off sh android/build.sh    for trying things: the library is linked in seconds, not optimized as a whole by the linker for minutes (as big)
#   SYMBOLS=1 sh android/build.sh  with the names of its functions, for a profiler (simpleperf)
set -eu
cd "$(dirname "$0")"
. ../tools/package-lock.sh
hold_package .. .
SDK=${ANDROID_HOME:-$HOME/Library/Android/sdk}
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home}
PATH="$JAVA_HOME/bin:$PATH"
# (ssh's, the file Baude's own Android app ships: the owner's word, 26 December 2026)
SSH="$PWD/libs/jsch-0.2.16.jar"
BT="$SDK/build-tools/35.0.0"; JAR="$SDK/platforms/android-35/android.jar"
CODE=${CODE:-$(git rev-list --count HEAD 2>/dev/null || echo 1)} NAME=${NAME:-1.0}
AS="--version-code $CODE --version-name $NAME --replace-version"
key=debug.keystore
sign() {
  "$BT/apksigner" sign --v4-signing-enabled false --ks "$key" --ks-key-alias debug --ks-pass pass:android --out "$1" "$2"
}
if [ "${1-}" = --again ]; then
  "$BT/aapt2" link $AS -A out/assets -I "$JAR" --manifest AndroidManifest.xml -o out/again.apk out/res.zip
  (cd out/apk && zip -q ../again.apk classes.dex && zip -q -0 ../again.apk lib/arm64-v8a/libapp.so)
  "$BT/zipalign" -f -P 16 4 out/again.apk out/again-aligned.apk
  sign "$2" out/again-aligned.apk; rm -f out/again.apk out/again-aligned.apk
  exit
fi
if [ "${BUTTERBENCH:-0}" = 1 ]; then AS="$AS --debug-mode"; fi
rm -rf out; mkdir -p out/gen out/classes out/apk/lib/arm64-v8a
# Resources and Java use separate outputs from Blood. Join both
# before packaging, including on failure. Keep the native build in the
# foreground so the compiler still owns its usual slot and file locks.
resources() (
  set -e
mkdir -p out/assets/fonts
cp fonts/inter.ttf fonts/inter-italic.ttf ../look/icons.ttf out/assets/fonts/
code() { cp "../desktop/fonts/$2" "out/assets/fonts/$1.ttf"; }
code plex IBMPlexMono/IBMPlexMono-Regular.ttf; code plex-italic IBMPlexMono/IBMPlexMono-Italic.ttf; code plex-bold IBMPlexMono/IBMPlexMono-Bold.ttf
code commit CommitMono/CommitMono-400-Regular.otf; code commit-italic CommitMono/CommitMono-400-Italic.otf; code commit-bold CommitMono/CommitMono-700-Regular.otf
code fira "FiraCode/FiraCode[wght].ttf"; code inconsolata "Inconsolata/Inconsolata[wdth,wght].ttf"
code source "SourceCodePro/SourceCodePro[wght].ttf"; code source-italic "SourceCodePro/SourceCodePro-Italic[wght].ttf"
code geist "GeistMono/GeistMono[wght].ttf"; code geist-italic "GeistMono/GeistMono-Italic[wght].ttf"
code cascadia "CascadiaCode/CascadiaCode[wght].ttf"; code cascadia-italic "CascadiaCode/CascadiaCode-Italic[wght].ttf"
cp "../desktop/fonts/JetBrainsMono/JetBrainsMono[wght].ttf" out/assets/fonts/mono.ttf
cp "../desktop/fonts/JetBrainsMono/JetBrainsMono-Italic[wght].ttf" out/assets/fonts/mono-italic.ttf
cp ../desktop/fonts/NerdFontsSymbols/SymbolsNerdFontMono-Regular.ttf out/assets/fonts/signs.ttf
# (the pages' scripts are Emission's own, taken from where it has them)
mkdir -p out/assets/emission
# (one made to be given out looks for newer ones of itself: client/update.blood)
if [ "${GIVEN:-0}" = 1 ]; then : > out/assets/given; fi
cp emission/fill-password.js out/assets/emission/
python3 -I - ../apps/emission/scripts.blood out/assets/emission <<'END'
import re, sys
text = open(sys.argv[1], encoding="utf-8").read()
for const, name in (("PAGE_JS", "page"), ("REPL_RUN", "repl"), ("FRAME_RUN", "frame"), ("FRAME_PAGE", "frame-page")):
    found = re.search(r'^(?:pub )?const %s: str = r#"(.*?)"#' % const, text, re.S | re.M)
    if not found: sys.exit(f"no {const} in {sys.argv[1]}")
    open(f"{sys.argv[2]}/{name}.js", "w", encoding="utf-8").write(found[1])
END
# "Hey Meta"'s library and model (android/wake-files.sh puts them there; Wake.java unpacks them the first time it's turned on): only the
# files that were looked through, by their hashes. Without them the switch says it can't start.
WAKE=${BAUDE_WAKE:-$HOME/.cache/baude-voice/android-wake}
if (cd "$WAKE" 2>/dev/null && shasum -a 256 -c "$OLDPWD/wake.sha256" >/dev/null 2>&1); then
  mkdir -p out/assets/wake
  for f in $(cut -d' ' -f3 wake.sha256); do gzip -9 -n -c "$WAKE/$f" > "out/assets/wake/$f.gz"; done
else echo "no Hey Meta files in $WAKE (android/wake-files.sh): an APK without it" >&2; fi
"$BT/aapt2" compile --dir res -o out/res.zip
"$BT/aapt2" link $AS -A out/assets -I "$JAR" --manifest AndroidManifest.xml --java out/gen -o out/base.apk out/res.zip
speech=java/baude/blood/Speech.java
if [ "${VOICE_RIG:-0}" = 1 ]; then
  python3 -I ../test/phone_speech/trial.py
  speech=out/Speech.java
fi
wake=java/baude/blood/Wake.java
if [ "${WAKE_RIG:-0}" = 1 ]; then
  python3 -I ../test/wake/rig.py
  wake=out/Wake.java
fi
javac -nowarn --release 17 -cp "$JAR:$SSH" -d out/classes "$speech" "$wake" $(find java out/gen -name '*.java' ! -path java/baude/blood/Speech.java ! -path java/baude/blood/Wake.java)
"$BT/d8" --release --min-api 28 --lib "$JAR" --output out/apk "$SSH" $(find out/classes -name '*.class')
)
java_pid=
if [ "$(uname)" = Darwin ]; then
  resources &
  java_pid=$!
fi
native_status=0
(
  cd .. || exit 1
  # Blood 0.0.22 gives ThinLTO the build's worker count. On the M5 Pro
  # with two other builds, 12 beat both 4 and 8 with byte-identical output.
  # Trials use the wrapper default. Honour an explicit JOBSET.
  if [ "$(uname)" = Darwin ] && [ "${LTO:-thin}" = thin ]; then export JOBSET=${JOBSET:-12}; fi
  ./sandboxed-blood build android --emit cdylib --target android-arm64 ${SYMBOLS:+--symbols} -o android/out/apk/lib/arm64-v8a/libapp.so
) || native_status=$?
if [ -n "$java_pid" ]; then wait "$java_pid"; elif [ "$native_status" = 0 ]; then resources; fi
[ "$native_status" = 0 ] || exit "$native_status"
(cd out/apk && zip -q ../base.apk classes.dex && zip -q -0 ../base.apk lib/arm64-v8a/libapp.so)
"$BT/zipalign" -f -P 16 4 out/base.apk out/aligned.apk
[ -f "$key" ] || keytool -genkeypair -keystore "$key" -storepass android -keypass android \
  -alias debug -dname "CN=Android Debug" -keyalg RSA -validity 10000 2>/dev/null
sign baude.apk out/aligned.apk
"$BT/apksigner" verify baude.apk && ls -lh baude.apk
