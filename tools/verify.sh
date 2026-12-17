#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
python3 tools/boundaries.py --self-test
cargo fmt --all -- --check
cargo clippy --workspace --locked --offline --all-targets --all-features -- -D warnings
cargo test --workspace --offline --locked --all-features
cargo build --offline --locked -p rr-node
python3 tools/live.py
