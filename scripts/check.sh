#!/usr/bin/env bash
set -euo pipefail
cargo fmt --all -- --check
cargo clippy --locked --release --all-targets -- -D warnings
typos src README.md Cargo.toml
host=$(rustc -vV | sed -n 's/^host: //p' | tr -d '\r')
cargo fetch --locked
cargo deny --locked --offline --target "$host" check sources
cargo nextest run --locked --release --status-level fail
cargo build --locked --release
