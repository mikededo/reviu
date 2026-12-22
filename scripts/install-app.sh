#!/bin/sh
# Build Reviu for release and install it as Reviu.app, with its icon, plus a
# `reviu` command for the terminal: ./scripts/install-app.sh
#
#   REVIU_APP_DIR  where Reviu.app goes (default /Applications)
#   REVIU_BIN_DIR  where the `reviu` command goes (default ~/.cargo/bin, the
#                  place `cargo install` used, so it replaces that binary)
#   REVIU_SIGN_IDENTITY  codesigning identity (scripts/bundle-app.sh)
#
# macOS shows an app's icon only for a bundle. The command is a script that
# execs the binary inside the bundle, not a symlink: through a symlink AppKit
# does not find the bundle, and the Dock shows a generic executable. exec keeps
# the terminal's directory, so `reviu` still opens the repository it runs in.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. "$root/scripts/install-paths.sh"

mkdir -p "$app_dir" "$bin_dir" "$state"
app_dir=$(cd "$app_dir" && pwd -P)
app="$app_dir/Reviu.app"
launcher="$bin_dir/reviu"
exec 8>"$state/install.lock"
lockf 8

recover_install

replace() (
  destination=$2
  trap 'restore_previous "$destination"' EXIT
  trap 'exit 129' HUP
  trap 'exit 130' INT
  trap 'exit 143' TERM
  rm -rf "$destination.previous"
  if exists "$destination"; then
    mv "$destination" "$destination.previous"
  fi
  mv "$1" "$destination"
  rm -rf "$destination.previous"
)

REVIU_MAIN_COMMIT=$(git merge-base HEAD refs/remotes/origin/main 2>/dev/null || :)
REVIU_INSTALLED_COMMIT=$(git rev-parse --verify HEAD 2>/dev/null || :)
REVIU_UPDATE_ORIGIN=$(git remote get-url origin 2>/dev/null || :)
export REVIU_MAIN_COMMIT REVIU_INSTALLED_COMMIT REVIU_UPDATE_ORIGIN
cargo build --release --locked -p reviu-desktop
target_dir=$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')

staging_root=$(mktemp -d "$app_dir/.reviu-app.XXXXXX")
launcher_root=
trap 'rm -rf "$staging_root"; [ -z "$launcher_root" ] || rm -rf "$launcher_root"' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
launcher_root=$(mktemp -d "$bin_dir/.reviu-launcher.XXXXXX")
staging="$staging_root/Reviu.app"
"$root/scripts/bundle-app.sh" "$target_dir/release/reviu" "$staging"

printf '#!/bin/sh\nexec "%s/Contents/MacOS/reviu" "$@"\n' "$app" > "$launcher_root/reviu"
chmod +x "$launcher_root/reviu"
replace "$staging" "$app"
replace "$launcher_root/reviu" "$launcher"
# Finder and the Dock cache icons by bundle; tell them this one changed, and
# register it so Spotlight finds it at once.
touch "$app"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app" || true

echo "installed $app"
echo "installed $launcher"
"$app/Contents/MacOS/reviu" installed "$(uuidgen)" || true
