#!/usr/bin/env bash
# The one quality check of this repo. Run it before reporting work as done.
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_PROFILE_DEV_DEBUG=0
cargo fmt --all -- --check
cargo clippy --workspace --lib --bins --locked -- -D warnings -D clippy::unwrap_used
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
