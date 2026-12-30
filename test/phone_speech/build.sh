#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
d=.tmp/recognizer
mkdir -p "$d/classes"
export JAVA_HOME=${JAVA_HOME:-/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home}
sdk=${ANDROID_HOME:-$HOME/Library/Android/sdk}
bt=$sdk/build-tools/35.0.0
jar=$sdk/platforms/android-35/android.jar
export PATH="$JAVA_HOME/bin:$PATH"
"$bt/aapt2" link -I "$jar" --manifest test/phone_speech/AndroidManifest.xml -o "$d/unsigned.apk"
javac --release 17 -cp "$jar" -d "$d/classes" test/phone_speech/Words.java
"$bt/d8" --min-api 29 --lib "$jar" --output "$d" "$d/classes/test/speech/Words.class"
(cd "$d" && zip -q unsigned.apk classes.dex)
# (the owner's key where it's there, else the trial one a test build was signed with)
ks=android/debug.keystore; [ -f "$ks" ] || ks=.tmp/trial.keystore
"$bt/apksigner" sign --ks "$ks" --ks-key-alias debug --ks-pass pass:android --out "$d/words.apk" "$d/unsigned.apk"
