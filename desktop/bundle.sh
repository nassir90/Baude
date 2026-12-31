#!/bin/sh
# Builds the Mac apps: out/Baude Blood.app, and beside it out/Record Blood.app, out/Emission Blood.app and out/Multiplex Blood.app, the same
# program under other names (apps/record/README.md, apps/emission/README.md, apps/multiplex/README.md). Their names, bundle ids and settings are
# their own, so they stand beside Baude, Record and Emission without either touching the other. Baude Blood opens Record and pages in the apps in
# its own folder: put them all in one.
set -eu
cd "$(dirname "$0")/.."
NAME="Baude Blood" ID=dev.baude.Blood
APP="out/$NAME.app" NEW=out/new.app
# (out is a link to a folder Spotlight doesn't look in: the apps made here aren't ones to be listed beside those that are installed)
mkdir -p .tmp/out.noindex
if [ -d out ] && [ ! -L out ]; then
    for f in out/* out/.[!.]*; do if [ -e "$f" ] && [ ! -e ".tmp/out.noindex/${f#out/}" ]; then mv "$f" .tmp/out.noindex/; fi; done
    rmdir out
fi
[ -L out ] || ln -s .tmp/out.noindex out
./sandboxed-blood build desktop --release -o out/baude > .tmp/bundle.out 2>&1 || { cat .tmp/bundle.out; exit 1; }
cat .tmp/bundle.out
# (a store that takes another folder for its checkout builds what's in that one, and only says so: 1.0.54 went out without its fix)
if grep -q "using its checkout root" .tmp/bundle.out; then echo "built from another folder's source"; exit 1; fi
rm -rf "$NEW"
R=$NEW/Contents/Resources
mkdir -p "$NEW/Contents/MacOS" "$NEW/Contents/.tmp" "$R"
mv out/baude "$NEW/Contents/MacOS/$NAME"
strip -x "$NEW/Contents/MacOS/$NAME" 2>/dev/null
codesign --force --sign - "$NEW/Contents/MacOS/$NAME"
# What hears speech, where the library it's made with is on this computer.
rm -f desktop/baude-speech
sh desktop/speech/build.sh
cp desktop/speech/LICENSE-tinyasr "$R/"
if [ -x desktop/baude-speech ]; then cp desktop/baude-speech "$NEW/Contents/MacOS/baude-speech"; fi
# A Bot's browser, which a host finds in the app that's installed there and starts (daemon/tools/companion.blood).
./sandboxed-blood build apps/emission --release -o out/emission-app
mv out/emission-app "$NEW/Contents/MacOS/emission-blood-agent"
strip -x "$NEW/Contents/MacOS/emission-blood-agent" 2>/dev/null
codesign --force --sign - "$NEW/Contents/MacOS/emission-blood-agent"
# (and beside the apps, for the checks that start it themselves: real_page, real_tools, test/emission.py)
cp "$NEW/Contents/MacOS/emission-blood-agent" out/emission
cp -R desktop/fonts "$R/fonts"
cp look/icons.ttf "$R/icons.ttf"
cp -R desktop/logos "$R/logos"
# What it's made of, where it's made from a checkout: Record's Version row says it.
git log -1 --format='%H %ct' > "$R/build" 2>/dev/null && git rev-list --count HEAD >> "$R/build" || rm -f "$R/build"
# (its commits go with it, for ☰ → Changelog where no checkout can be asked: sha, when, its parents, what it says; client/history.blood reads them)
git -C "${BAUDE_HISTORY:-.}" log --format='%h%x1f%ct%x1f%p%x1f%s' "${BAUDE_COMMIT:-HEAD}" > "$R/commits" 2>/dev/null || rm -f "$R/commits"

if [ desktop/icon.png -nt out/icon.icns ]; then
  rm -rf out/icon.iconset && mkdir out/icon.iconset
  for s in 16 32 128 256 512; do
    sips -z $s $s desktop/icon.png --out "out/icon.iconset/icon_${s}x$s.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) desktop/icon.png --out "out/icon.iconset/icon_${s}x$s@2x.png" >/dev/null
  done
  iconutil -c icns out/icon.iconset -o out/icon.icns
  rm -r out/icon.iconset
fi
cp out/icon.icns "$R/icon.icns"

# What it says of itself (client/update.blood): the commit it's from, and for a computer's own build the folder; BAUDE_RELEASE=1.2.0 makes one to give out
# (tools/release.py), BAUDE_COMMIT and BAUDE_MADE the public commit it's of and when that was.
COMMIT=${BAUDE_COMMIT:-$(git rev-parse HEAD 2>/dev/null || true)}
MADE=${BAUDE_MADE:-$(git log -1 --format=%ct 2>/dev/null || true)}
RELEASE=${BAUDE_RELEASE:-}
FROM=$PWD; [ -z "$RELEASE" ] || FROM=
cat > "$NEW/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>BaudeCheckout</key><string>$FROM</string>
  <key>BaudeCommit</key><string>$COMMIT</string>
  <key>BaudeMade</key><string>$MADE</string>
  <key>BaudeRelease</key><string>$RELEASE</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleExecutable</key><string>$NAME</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundleIdentifier</key><string>$ID</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${RELEASE:-0.1}</string>
  <key>CFBundleVersion</key><string>$(date +%Y%m%d.%H%M)</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Talk to the assistant in the selected Baude chat.</string>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSSupportsAutomaticTermination</key><false/>
  <key>NSSupportsSuddenTermination</key><false/>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsArbitraryLoadsInWebContent</key><true/><key>NSAllowsLocalNetworking</key><true/></dict>
</dict></plist>
PLIST
plutil -lint -s "$NEW/Contents/Info.plist"

# How wide the letters are takes half a second to measure: done now, not as it first opens.
HOMES=$(mktemp -d /tmp/bb-bundle.XXXXXX)
BAUDE_RUNTIME_DIR=$HOMES BAUDE_BLOOD_HOME=$HOMES BAUDE_FONTS=$PWD/desktop/fonts BAUDE_DRIVE="rest 1" "$NEW/Contents/MacOS/$NAME" --headless-render "$HOMES/x.png" --frames 100000 >/dev/null
rm -rf "$HOMES"
mv "$NEW"/Contents/.tmp/ruler-*.bin "$R/"
rmdir "$NEW/Contents/.tmp"
chmod 644 "$R"/ruler-*.bin

# (said to be itself by its name, not by its bytes: what it was allowed, the microphone and notifications, stays allowed over a new build)
codesign --force --sign - --identifier "$ID" -r="designated => identifier \"$ID\"" "$NEW"
codesign --verify --strict "$NEW"
rm -rf "$APP"
mv "$NEW" "$APP"
echo "$APP $(du -sh "$APP" | cut -f1)"

# The same again under another name: also NAME ID FOLDER, whose icon is apps/FOLDER/icon.png.
also() {
  ANEW="out/new-$3.app" AAPP="out/$1.app" P="out/new-$3.app/Contents/Info.plist"
  rm -rf "$ANEW"
  cp -Rc "$APP" "$ANEW" 2>/dev/null || cp -R "$APP" "$ANEW"
  mv "$ANEW/Contents/MacOS/$NAME" "$ANEW/Contents/MacOS/$1"
  rm -rf "$ANEW/Contents/_CodeSignature"
  for k in CFBundleDisplayName CFBundleExecutable CFBundleName; do plutil -replace $k -string "$1" "$P"; done
  plutil -replace CFBundleIdentifier -string "$2" "$P"
  plutil -remove NSMicrophoneUsageDescription "$P"
  if [ "$3" = emission ]; then
    # (asked for by a page, and then by Emission itself, before the Mac asks once)
    plutil -insert NSCameraUsageDescription -string "Used by the sites you allow." "$P"
    plutil -insert NSMicrophoneUsageDescription -string "Used by the sites you allow." "$P"
    # (what it can open: it's no computer's own browser till the person says so)
    plutil -insert CFBundleURLTypes -json '[{"CFBundleURLName":"Web page","CFBundleTypeRole":"Viewer","CFBundleURLSchemes":["http","https"]}]' "$P"
    plutil -insert CFBundleDocumentTypes -json '[{"CFBundleTypeName":"Web page","CFBundleTypeRole":"Viewer","LSHandlerRank":"Alternate","LSItemContentTypes":["public.html","public.xhtml"]}]' "$P"
    rm -f "$ANEW/Contents/MacOS/baude-speech"
  fi
  if [ -f "apps/$3/icon.png" ]; then
    rm -rf "out/$3.iconset" && mkdir "out/$3.iconset"
    for s in 16 32 128 256 512; do
      sips -z $s $s "apps/$3/icon.png" --out "out/$3.iconset/icon_${s}x$s.png" >/dev/null
      sips -z $((s * 2)) $((s * 2)) "apps/$3/icon.png" --out "out/$3.iconset/icon_${s}x$s@2x.png" >/dev/null
    done
    iconutil -c icns "out/$3.iconset" -o "$ANEW/Contents/Resources/icon.icns"
    rm -r "out/$3.iconset"
  fi
  codesign --force --sign - --identifier "$2" -r="designated => identifier \"$2\"" "$ANEW"
  codesign --verify --strict "$ANEW"
  rm -rf "$AAPP"
  mv "$ANEW" "$AAPP"
  echo "$AAPP $(du -sh "$AAPP" | cut -f1)"
}
also "Record Blood" dev.baude.Record.Blood record
also "Emission Blood" dev.baude.Emission.Blood emission
also "Multiplex Blood" dev.baude.Multiplex.Blood multiplex
