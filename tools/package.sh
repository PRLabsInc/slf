#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ID="si.prlabs.slf"
BUILD=${SLF_BUILD:-$(tr -d '[:space:]' < packaging/BUILD 2>/dev/null || echo 1)}
[[ "$BUILD" =~ ^[0-9]+$ ]] || { echo "SLF_BUILD must be a whole number"; exit 2; }
export SLF_BUILD=$BUILD
DIST=dist
APP="$DIST/slf.app"
DMG="$DIST/slf-$VERSION.dmg"
VOL="slf $VERSION"

export CARGO_TARGET_DIR="$PWD/target/package"
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home"$'\x1f'"--remap-path-prefix=$PWD=/slf"
cargo build --release

rm -rf "$APP" "$DMG" "$DIST/stage-dmg"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$CARGO_TARGET_DIR/release/slf" "$APP/Contents/MacOS/slf"
cp assets/brand/slf.icns "$APP/Contents/Resources/slf.icns"
mkdir -p "$APP/Contents/Resources/tools"
cp tools/train_server.py "$APP/Contents/Resources/tools/train_server.py"
cp tools/train_requirements.txt "$APP/Contents/Resources/tools/train_requirements.txt"
[ -x vendor/ocr/bin/tesseract ] || tools/build_ocr.sh
mkdir -p "$APP/Contents/Resources/ocr/tessdata" "$APP/Contents/Resources/ocr/licenses"
cp vendor/ocr/bin/tesseract "$APP/Contents/Resources/ocr/tesseract"
cp vendor/ocr/tessdata/isl.traineddata vendor/ocr/tessdata/fao.traineddata vendor/ocr/tessdata/Latin.traineddata "$APP/Contents/Resources/ocr/tessdata/"
cp vendor/ocr/licenses/*.txt "$APP/Contents/Resources/ocr/licenses/"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>slf</string>
  <key>CFBundleDisplayName</key><string>slf</string>
  <key>CFBundleExecutable</key><string>slf</string>
  <key>CFBundleIdentifier</key><string>$ID</string>
  <key>CFBundleIconFile</key><string>slf</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$BUILD</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>prlabs, Inc.</string>
  <key>NSSpeechRecognitionUsageDescription</key><string>slf turns your voice memos into text on this Mac so it can learn how you talk. Nothing leaves your Mac.</string>
  <key>NSMicrophoneUsageDescription</key><string>slf listens to your voice locally using Cohere Transcribe 2 so you can speak in chat. Nothing leaves your Mac.</string>
  <key>NSCalendarsFullAccessUsageDescription</key><string>slf shows your coming days on its Life page. Your calendar stays on this Mac.</string>
  <key>NSCalendarsUsageDescription</key><string>slf shows your coming days on its Life page. Your calendar stays on this Mac.</string>
  <key>NSRemindersFullAccessUsageDescription</key><string>slf shows your to-dos on its Life page. Your reminders stay on this Mac.</string>
  <key>NSRemindersUsageDescription</key><string>slf shows your to-dos on its Life page. Your reminders stay on this Mac.</string>
  <key>NSAppleEventsUsageDescription</key><string>slf reads your notes in Notes so it can learn how you write. Nothing leaves your Mac.</string>
</dict>
</plist>
PLIST
plutil -lint -s "$APP/Contents/Info.plist"
ENT="$DIST/slf.entitlements"
cat > "$ENT" <<ENTITLEMENTS
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>com.apple.security.automation.apple-events</key><true/>
  <key>com.apple.security.device.audio-input</key><true/>
  <key>com.apple.security.personal-information.calendars</key><true/>
  <key>com.apple.security.personal-information.reminders</key><true/>
</dict>
</plist>
ENTITLEMENTS
plutil -lint -s "$ENT"
if [ -n "${SLF_SIGN_ID:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$SLF_SIGN_ID" "$APP/Contents/Resources/ocr/tesseract"
  codesign --force --options runtime --timestamp --entitlements "$ENT" --sign "$SLF_SIGN_ID" "$APP"
elif [ -f "$HOME/Library/Application Support/slf-signing/slf-signing.keychain-db" ]; then
  KC="$HOME/Library/Application Support/slf-signing/slf-signing.keychain-db"
  security unlock-keychain -p "$(cat "$HOME/Library/Application Support/slf-signing/pass")" "$KC"
  LOCAL_ID=$(security find-identity -p codesigning "$KC" | awk '/slf local signing/{print $2; exit}')
  codesign --force --keychain "$KC" --sign "$LOCAL_ID" "$APP/Contents/Resources/ocr/tesseract"
  codesign --force --keychain "$KC" --entitlements "$ENT" --sign "$LOCAL_ID" "$APP"
else
  codesign --force --sign - "$APP/Contents/Resources/ocr/tesseract"
  codesign --force --entitlements "$ENT" --sign - "$APP"
fi
codesign --verify --deep --strict "$APP"
echo "Built slf $VERSION (build $BUILD) at $PWD/$APP"

STAGE="$DIST/stage-dmg"
mkdir -p "$STAGE/.background"
ditto "$APP" "$STAGE/slf.app"
ln -s /Applications "$STAGE/Applications"
cp assets/installer/background.tiff "$STAGE/.background/background.tiff"
cp assets/brand/slf.icns "$STAGE/.VolumeIcon.icns"

RWDIR=$(mktemp -d /private/tmp/slf-dmg.XXXXXX)
RW="$RWDIR/rw.dmg"
hdiutil create -quiet -srcfolder "$STAGE" -volname "$VOL" -fs HFS+ -format UDRW -size 200m "$RW"
DEV=$(hdiutil attach -readwrite -noverify -noautoopen "$RW" | awk '/Apple_HFS/ {print $1}')
MNT="/Volumes/$VOL"
SetFile -a C "$MNT" 2>/dev/null || xattr -wx com.apple.FinderInfo "0000000000000000040000000000000000000000000000000000000000000000" "$MNT"
osascript <<OSA
tell application "Finder"
  tell disk "$VOL"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set the bounds of container window to {200, 120, 860, 562}
    set opts to the icon view options of container window
    set arrangement of opts to not arranged
    set icon size of opts to 128
    set text size of opts to 13
    set background picture of opts to file ".background:background.tiff"
    set position of item "slf.app" of container window to {170, 222}
    set position of item "Applications" of container window to {490, 222}
    update without registering applications
    delay 2
    close
  end tell
end tell
OSA
for _ in $(seq 1 60); do
  if [ -f "$MNT/.DS_Store" ] && grep -q pBBk "$MNT/.DS_Store"; then break; fi
  osascript -e 'delay 0.5'
done
grep -q pBBk "$MNT/.DS_Store" || { echo "Finder didn't save the installer layout"; hdiutil detach -quiet "$DEV"; exit 1; }
sync
hdiutil detach -quiet "$DEV"
hdiutil convert -quiet "$RW" -format UDZO -imagekey zlib-level=9 -o "$DMG"
rm -rf "$RWDIR" "$STAGE"
if [ -n "${SLF_SIGN_ID:-}" ]; then
  codesign --force --timestamp --sign "$SLF_SIGN_ID" "$DMG"
  if [ -n "${SLF_NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "$DMG" --keychain-profile "$SLF_NOTARY_PROFILE" --wait
    xcrun stapler staple "$DMG"
  fi
fi
echo "$DMG"
