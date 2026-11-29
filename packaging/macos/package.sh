#!/usr/bin/env bash
# Bundles a built Hermit binary as Hermit.app and puts it in a disk image.
#
#   packaging/macos/package.sh <binary> <version> <out-dir>
#
# Run from the repository root, on macOS (needs sips, iconutil, codesign, hdiutil).
# MACOSX_DEPLOYMENT_TARGET, the same one the binary was built for, sets the
# minimum macOS version.
set -euo pipefail

binary=$1 version=$2 out=$3
minimum_macos=${MACOSX_DEPLOYMENT_TARGET:-11.0}
# macOS reads its short version as <major>.<minor>.<patch>; a nightly's whole
# version, like 1.2.4-nightly29853462, goes in the build version Finder shows next to it.
short_version=${version%%-*}

staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
app=$staging/dmg/Hermit.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m755 "$binary" "$app/Contents/MacOS/hermit"

# The app icon, in every size Finder and the Dock draw it at.
iconset=$staging/Hermit.iconset
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
  sips -z $size $size packaging/macos/icon-1024.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z $double $double packaging/macos/icon-1024.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil --convert icns --output "$app/Contents/Resources/Hermit.icns" "$iconset"

# LSUIElement: Hermit lives in the menu bar, with no Dock icon.
cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Hermit</string>
  <key>CFBundleExecutable</key>
  <string>hermit</string>
  <key>CFBundleIconFile</key>
  <string>Hermit</string>
  <key>CFBundleIdentifier</key>
  <string>dev.hermit.Hermit</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Hermit</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$short_version</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.productivity</string>
  <key>LSMinimumSystemVersion</key>
  <string>$minimum_macos</string>
  <key>LSUIElement</key>
  <true/>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

# Ad-hoc signature: Apple silicon runs only signed code. It is not a Developer ID
# signature, so Gatekeeper still asks the user to allow Hermit on first launch.
codesign --force --sign - "$app"

ln -s /Applications "$staging/dmg/Applications"
mkdir -p "$out"
hdiutil create -volname Hermit -srcfolder "$staging/dmg" -ov -format UDZO \
  "$out/Hermit-$version-macos-universal.dmg"
