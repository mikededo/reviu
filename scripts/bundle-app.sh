#!/bin/sh
# Wrap a built binary in Reviu.app and sign it:
# ./scripts/bundle-app.sh <binary> <destination/Reviu.app>
#
#   REVIU_SIGN_IDENTITY  codesigning identity (default: the first Apple
#                  Development one, else ad hoc)
set -eu
binary=$1
app=$2
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)

mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/reviu"
cp "$root/apps/desktop/icon/reviu.icns" "$app/Contents/Resources/reviu.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Reviu</string>
  <key>CFBundleDisplayName</key><string>Reviu</string>
  <key>CFBundleIdentifier</key><string>app.reviu.desktop</string>
  <key>CFBundleExecutable</key><string>reviu</string>
  <key>CFBundleIconFile</key><string>reviu</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
PLIST

# A stable identity keeps the permissions macOS granted (reading ~/Documents)
# across reinstalls; an ad hoc signature makes each build a new app to it.
identity=${REVIU_SIGN_IDENTITY:-$(security find-identity -v -p codesigning 2>/dev/null |
  grep '"Apple Development' | grep -v CSSMERR | head -1 | awk '{print $2}')}
if [ -n "$identity" ] && codesign --force --deep --sign "$identity" "$app" >/dev/null 2>&1; then
  echo "signed with $identity"
else
  codesign --force --deep --sign - "$app" >/dev/null 2>&1 || true
  echo "signed ad hoc: macOS may ask again for its permissions after each install"
fi
