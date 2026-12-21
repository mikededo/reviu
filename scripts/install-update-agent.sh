#!/bin/sh
set -eu

label=app.reviu.update
domain="gui/$(id -u)"
plist="$HOME/Library/LaunchAgents/$label.plist"
agent_dir="$HOME/.local/share/reviu"
agent="$agent_dir/update-agent.sh"
paths="$agent_dir/install-paths.sh"

case "${1:-}" in
    --uninstall)
        launchctl bootout "$domain/$label" 2>/dev/null || true
        rm -f "$plist" "$agent" "$paths"
        exit 0
        ;;
    '') ;;
    *) printf 'Usage: %s [--uninstall]\n' "$0" >&2; exit 2 ;;
esac

scripts=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$(dirname "$plist")" "$agent_dir"
launchctl bootout "$domain/$label" 2>/dev/null || true
install -m 644 "$scripts/install-paths.sh" "$paths"
install -m 755 "$scripts/update-agent.sh" "$agent"

tmp=$(mktemp "$plist.XXXXXX")
trap 'rm -f "$tmp"' EXIT
plutil -create xml1 "$tmp"
plutil -insert Label -string "$label" "$tmp"
plutil -insert ProgramArguments -array "$tmp"
plutil -insert ProgramArguments.0 -string "$agent" "$tmp"
plutil -insert StartInterval -integer 300 "$tmp"
plutil -insert RunAtLoad -bool YES "$tmp"
plutil -insert ProcessType -string Background "$tmp"
plutil -insert LowPriorityIO -bool YES "$tmp"
plutil -insert Nice -integer 10 "$tmp"
install_dir() {
    case "$1" in
        ''|/*) printf '%s\n' "$1" ;;
        *) printf '%s/%s\n' "${scripts%/*}" "$1" ;;
    esac
}
plutil -insert EnvironmentVariables -dictionary "$tmp"
if [ "${REVIU_APP_DIR+x}" ]; then
    plutil -insert EnvironmentVariables.REVIU_APP_DIR -string "$(install_dir "$REVIU_APP_DIR")" "$tmp"
fi
if [ "${REVIU_BIN_DIR+x}" ]; then
    plutil -insert EnvironmentVariables.REVIU_BIN_DIR -string "$(install_dir "$REVIU_BIN_DIR")" "$tmp"
fi
if [ "${REVIU_SIGN_IDENTITY+x}" ]; then
    plutil -insert EnvironmentVariables.REVIU_SIGN_IDENTITY -string "$REVIU_SIGN_IDENTITY" "$tmp"
fi
mv -f "$tmp" "$plist"
launchctl bootstrap "$domain" "$plist"
