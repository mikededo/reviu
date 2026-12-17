#!/bin/sh
# Build Reviu for release and install it as Reviu.app, with its icon, plus a
# `reviu` command for the terminal: ./scripts/install-app.sh
#
#   REVIU_APP_DIR  where Reviu.app goes (default /Applications)
#   REVIU_BIN_DIR  where the `reviu` command goes (default ~/.cargo/bin, the
#                  place `cargo install` used, so it replaces that binary)
#   REVIU_SIGN_IDENTITY  codesigning identity (default: the first Apple
#                  Development one, else ad hoc)
#
# macOS shows an app's icon only for a bundle. The command is a script that
# execs the binary inside the bundle, not a symlink: through a symlink AppKit
# does not find the bundle, and the Dock shows a generic executable. exec keeps
# the terminal's directory, so `reviu` still opens the repository it runs in.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
app_dir=${REVIU_APP_DIR:-/Applications}
bin_dir=${REVIU_BIN_DIR:-$HOME/.cargo/bin}
cd "$root"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release --locked -p reviu-desktop
target_dir=$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')

app="$app_dir/Reviu.app"
staging_root=$(mktemp -d)
staging="$staging_root/Reviu.app"
mkdir -p "$staging/Contents/MacOS" "$staging/Contents/Resources"
cp "$target_dir/release/reviu" "$staging/Contents/MacOS/reviu"
cp apps/desktop/icon/reviu.icns "$staging/Contents/Resources/reviu.icns"
cat > "$staging/Contents/Info.plist" <<PLIST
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
if [ -n "$identity" ] && codesign --force --deep --sign "$identity" "$staging" >/dev/null 2>&1; then
  echo "signed with $identity"
else
  codesign --force --deep --sign - "$staging" >/dev/null 2>&1 || true
  echo "signed ad hoc: macOS may ask again for its permissions after each install"
fi

rm -rf "$app"
mv "$staging" "$app"
rm -rf "$staging_root"
# Finder and the Dock cache icons by bundle; tell them this one changed, and
# register it so Spotlight finds it at once.
touch "$app"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app" || true

mkdir -p "$bin_dir"
launcher="$bin_dir/reviu"
rm -f "$launcher"
printf '#!/bin/sh\nexec "%s/Contents/MacOS/reviu" "$@"\n' "$app" > "$launcher"
chmod +x "$launcher"

echo "installed $app"
echo "installed $launcher"
