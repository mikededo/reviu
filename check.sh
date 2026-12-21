#!/usr/bin/env bash
# The one quality check of this repo. Run it before reporting work as done.
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_PROFILE_DEV_DEBUG=0
cargo fmt --all -- --check
cargo clippy --workspace --lib --bins --locked -- -D warnings -D clippy::unwrap_used
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
if ! command -v cargo-audit >/dev/null; then
    echo "cargo-audit is missing: brew install cargo-audit" >&2
    exit 1
fi
# Offline or stalled, the advisory database fetched last still applies. macOS has no `timeout`.
perl -e 'alarm 60; exec @ARGV' cargo audit --quiet || cargo audit --quiet --no-fetch --stale
