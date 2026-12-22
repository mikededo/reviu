#!/usr/bin/env bash
# The one quality check of this repo. Run it before reporting work as done.
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_PROFILE_DEV_DEBUG=0
# Without them the tests against real repositories return early and still pass.
for tool in git jj; do
    if ! command -v "$tool" >/dev/null; then
        echo "$tool is missing: the tests need it" >&2
        exit 1
    fi
done
cargo fmt --all -- --check
cargo clippy --workspace --lib --bins --locked -- -D warnings -D clippy::unwrap_used
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# Real patches stay out of the repository, in the main checkout. Every workspace shares its .git.
if git_dir=$(git rev-parse --git-common-dir 2>/dev/null) && patches="$(cd "$git_dir/.." && pwd)/.refs/patches" && [ -d "$patches" ]; then
    REVIU_PATCHES="$patches" cargo test -p reviu-core --locked --test real_patches --test diff_rows -- --ignored
else
    echo "skipped: no .refs/patches beside this repository's .git" >&2
fi
if ! command -v cargo-audit >/dev/null; then
    echo "cargo-audit is missing: brew install cargo-audit" >&2
    exit 1
fi
# Offline or stalled, the advisory database fetched last still applies. macOS has no `timeout`.
perl -e 'alarm 60; exec @ARGV' cargo audit --quiet || cargo audit --quiet --no-fetch --stale
