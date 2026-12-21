#!/bin/sh
set -eu
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/bin:/bin"
export GIT_SSH_COMMAND='ssh -o BatchMode=yes -o ConnectTimeout=5'

remote=git@github.com:mikededo/reviu.git
ref=refs/heads/main
. "$(dirname "$0")/install-paths.sh"
build="$HOME/.local/share/reviu/build"
log="$HOME/Library/Logs/reviu-update.log"
build_log="$HOME/Library/Logs/reviu-update-build.log"
summary_log_bytes=65536
build_log_bytes=1048576

mkdir -p "$state"
exec 9>"$state/update.lock"
lockf -s -t 0 9 || exit 0
(
    exec 8>"$state/install.lock"
    lockf 8
    recover_install
)

mkdir -p "$(dirname "$log")"
trim_log() {
    if [ -f "$log" ] && [ "$(wc -c <"$log")" -gt "$summary_log_bytes" ]; then
        tail -c "$summary_log_bytes" "$log" >"$log.tmp"
        mv -f "$log.tmp" "$log"
    fi
}
trap trim_log EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
trim_log

run_git() {
    if git "$@" 2>"$state/git-stderr"; then
        rm -f "$state/git-stderr"
        return 0
    fi
    {
        printf 'Git %s failed\n' "$1"
        tail -c 8192 "$state/git-stderr"
    } >"$state/git-error.tmp"
    rm -f "$state/git-stderr"
    if ! cmp -s "$state/git-error.tmp" "$state/git-error"; then
        printf '%s Git %s failed\n' "$(date -u '+%FT%TZ')" "$1" >>"$log"
        mv -f "$state/git-error.tmp" "$state/git-error"
    fi
    return 1
}

remote_head=$(run_git ls-remote "$remote" "$ref") || exit 0
read -r commit _ <<EOF
$remote_head
EOF
[ -n "$commit" ] || exit 0
attempted=
if [ -r "$state/attempted" ]; then
    read -r attempted <"$state/attempted" || true
fi
if [ "$commit" = "$attempted" ]; then
    rm -f "$state/git-error"
    exit 0
fi

if [ ! -d "$build/.git" ]; then
    mkdir -p "$(dirname "$build")"
    run_git clone --quiet --no-checkout "$remote" "$build" || exit 0
fi
cd "$build"
run_git fetch --quiet origin "$ref" || exit 0
run_git checkout --quiet --detach "$commit" || exit 0
rm -f "$state/git-error" "$state/attempted.tmp"

{
    if lockf -k "$HOME/.local/state/heavy-slot.lock" sh -c '
        result=0
        ./scripts/install-app.sh 3>&- || result=$?
        [ "$result" -lt 128 ] || exit "$result"
        if [ "$result" -eq 0 ]; then
            printf "%s Installed %s\n" "$(date -u +%FT%TZ)" "$1" >&3
        else
            printf "%s Install failed for %s (exit %s)\n" "$(date -u +%FT%TZ)" "$1" "$result" >&3
        fi
        printf "%s\n" "$1" >"$2"
    ' install-result "$commit" "$state/attempted.tmp"; then
        mv -f "$state/attempted.tmp" "$state/attempted"
    else
        result=$?
        printf '%s Install did not complete for %s (exit %s)\n' "$(date -u '+%FT%TZ')" "$commit" "$result" >&3
    fi
} 3>>"$log" 2>&1 | {
    # The build's output is only kept for reading: a log that can't be
    # written must not stop the build, so what isn't kept is drained.
    head -c "$build_log_bytes" >"$build_log" 2>/dev/null || :
    cat >/dev/null
}
