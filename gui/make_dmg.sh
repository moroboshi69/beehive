#!/bin/sh
# Builds Beehive.app and wraps it in a plain disk image (app + Applications link).
# Tauri's own DMG step lays the window out by asking Finder through AppleScript, which
# fails when that isn't allowed; this one needs nothing but hdiutil.
set -e
cd "$(dirname "$0")"
cargo tauri build
version=$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' tauri.conf.json | head -n 1)
bundle=../target/release/bundle
stage=$bundle/dmg/stage
rm -rf "$bundle/dmg"
mkdir -p "$stage"
cp -R "$bundle/macos/Beehive.app" "$stage/"
# Seal the whole bundle with an ad-hoc signature. The build leaves only the binary
# linker-signed, so the bundle's signature is incomplete, and a Mac that downloads it
# says Beehive "is damaged". Sealed, it says the developer can't be verified and
# offers Open Anyway (System Settings > Privacy & Security). No Developer ID here, so
# it can't be notarized.
codesign --force --deep --sign - "$stage/Beehive.app"
codesign --verify --deep --strict "$stage/Beehive.app"
ln -s /Applications "$stage/Applications"
hdiutil create -volname Beehive -srcfolder "$stage" -fs HFS+ -format UDZO -ov \
  "$bundle/dmg/Beehive_${version}_$(uname -m).dmg"
rm -rf "$stage"
echo "Made $bundle/dmg/Beehive_${version}_$(uname -m).dmg"
