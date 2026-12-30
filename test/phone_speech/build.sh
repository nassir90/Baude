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
"$bt/d8" --min-api 29 --lib "$jar" --output "$d" "$d"/classes/test/speech/*.class
(cd "$d" && zip -q unsigned.apk classes.dex)
# (the owner's key where it's there, else the trial one a test build was signed with)
ks=android/debug.keystore; [ -f "$ks" ] || ks=.tmp/trial.keystore
"$bt/apksigner" sign --ks "$ks" --ks-key-alias debug --ks-pass pass:android --out "$d/words.apk" "$d/unsigned.apk"
# Another app's dictation through the phone's default recogniser (check.py lone)
c=.tmp/recognizer/client
rm -rf "$c"; mkdir -p "$c/classes"
"$bt/aapt2" link -I "$jar" --manifest test/phone_speech/client/AndroidManifest.xml -o "$c/unsigned.apk"
javac --release 17 -cp "$jar" -d "$c/classes" test/phone_speech/client/Dictate.java
"$bt/d8" --min-api 29 --lib "$jar" --output "$c" "$c"/classes/test/client/*.class
(cd "$c" && zip -q unsigned.apk classes.dex)
"$bt/apksigner" sign --ks "$ks" --ks-key-alias debug --ks-pass pass:android --out .tmp/recognizer/client.apk "$c/unsigned.apk"
